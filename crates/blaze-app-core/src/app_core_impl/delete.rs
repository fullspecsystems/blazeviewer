//! **Delete** — the `AppCore` half of [`crate::delete`] and [`crate::retry`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `delete.rs` performs the trash/permanent removal; this file holds the `impl AppCore`
//! methods that confirm it, apply the result to the deck, and drive the retry path when the
//! file is locked.
//!
//! ⚠ Deleting is an **explicit user edit** — one of the few places the app writes to the
//! user's disk at all, and allowed precisely because it is never a byproduct of viewing.
//! See the privacy guarantee in the root `CLAUDE.md`.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::batch::{is_picture, Batch, What};
use crate::file_stamp::{Asked, FileStamp, Was};
use crate::quick_sort::{
    SortWork, TrashJob, CHANGED, DRIVE_GONE, GONE as NOT_THERE, NOT_BINNED, NO_TRASH, SOURCE_GONE,
};
use crate::selection::Then;
use std::collections::HashSet;

const GONE: &str = "This file isn't in its folder anymore";

impl AppCore {
    /// After a move or deletion the old frame stays up through the feedback delay
    /// and the next decode. The rebuilt deck can already use the same index for a
    /// different file. Ignore extra commands until that file has been shown.
    pub(super) fn displayed_item_for_file_action(&self) -> Option<usize> {
        let leaving = self.pending_delete.is_some() || self.deleting_photo();
        if leaving || self.redraw_pending || self.renaming() {
            return None;
        }
        // A resize or a pending navigation can leave a perfectly usable older frame visible, so
        // don't require target_caught_up().
        if self.next_not_shown_yet() || self.text_is_unseen() {
            return None;
        }
        // An archive's card from memory may describe a file that has gone. Nothing is done with the one that's there until a worker has
        // asked the disk, which is a moment on a drive that answers.
        if self.archive_card_is_unconfirmed() {
            return None;
        }
        self.displayed_item
    }

    /// Something has gone to the Trash, or has come back from there. A Mac has a sound for each, as in Finder (the owner, 2026-12-29): once for a command,
    /// and not for what's deleted for good. Somebody who has muted Blaze wants it quiet.
    pub(super) fn trash_sounds(&mut self, undone: bool) {
        if !self.effective_mute() {
            self.effects
                .push(contract::CoreEffect::TrashSound { undone });
        }
    }

    /// Whether `path` is a photo library or a file in one, which Blaze never changes (task #256).
    /// Its app keeps a database of those files, and would lose track of the photo. Says so.
    pub(super) fn keeps_photo_library(&mut self, path: &Path) -> bool {
        // By its path. Whoever does the work looks at the drive as well, for a link into one.
        let kept = blaze_source::photo_library_of(path).is_some();
        if kept {
            self.show_toast(crate::delete::IN_PHOTO_LIBRARY);
        }
        kept
    }

    /// The deck was rebuilt, as after a delete, and nothing of it has been shown: the picture on
    /// screen is still the one that left. (A rebuild clears both. The synchronous launch image
    /// has metadata before the ring first presents it.)
    pub(super) fn next_not_shown_yet(&self) -> bool {
        self.presented_epoch.is_none() && self.current.is_none()
    }

    /// Ask whether the displayed photo may be deleted for good (`Shift+Del`, or a drive without a Trash). It never deletes here: it waits for a displayed file and refuses
    /// what has none on disk. The question comes up as soon as somebody has looked which file that is, and whether it has a Live Photo's movie, which is done on a
    /// thread. Yes comes back through `ConfirmAnswered(true)`.
    pub fn request_delete_confirm(&mut self) {
        // A Yes to what's asked already mustn't be for this one.
        if self.dialog_open || self.quitting() {
            return;
        }
        let Some(item) = self.displayed_item_for_file_action() else {
            return;
        };
        let Some(path) = self.source.path(item).map(Path::to_path_buf) else {
            self.show_toast("Can't delete this"); // archive entry — no file
            return;
        };
        if self.keeps_photo_library(&path) {
            return;
        }
        self.forget_delete_question(); // it's about this photo now
        self.stand_still();
        let asked = Asked::about_photo(path.clone(), self.listed());
        self.ask_once_known(asked, Then::AskAboutPhoto(path));
    }

    /// Space or an arrow may still be down when the command comes from the mouse, and the photos go on.
    fn stand_still(&mut self) {
        self.held.clear();
        self.pointer_nav = None;
        self.end_hold();
    }

    /// The question about a photo stands over that photo. The next one could be up by then: one was named, and another one was behind it (Fabio, 2026-12-31).
    fn back_to(&mut self, path: &Path) {
        let item = self.index_of_path(path);
        let Some(item) = item.filter(|_| item != self.playlist.current()) else {
            return;
        };
        self.stop_playback();
        self.playlist.jump_to(item);
        self.target_item = self.playlist.current();
        self.try_present_target();
        self.request_prefetch();
    }

    /// The question itself. Both files of a Live Photo go, so it names both. `no_trash`: it was only to go to the Trash.
    pub(super) fn ask_about_photo(
        &mut self,
        path: PathBuf,
        stamp: Option<FileStamp>,
        movie: Option<(PathBuf, Option<FileStamp>)>,
        no_trash: bool,
    ) {
        let name = super::batch::refused_name(&path, movie.as_ref().map(|m| &*m.0));
        self.forget_delete_question();
        self.stand_still();
        self.back_to(&path);
        self.pending_confirm_delete = Some(crate::app_core::PendingDelete { stamp, path, movie });
        // At once, and not only when the host shows it: another one in the same tick would take this one's place, and the Yes to the first would delete the second's files (a review,
        // 2026-12-31).
        self.dialog_open = true;
        self.effects.push(contract::CoreEffect::ShowDeleteConfirm {
            name,
            many: false,
            to_trash: false,
            no_trash,
        });
    }

    /// Whatever the last question about deleting was about: a photo, the selected ones, or files in Browse. Before every such
    /// question and after Esc, so that no Yes is ever for the files of another one.
    pub(super) fn forget_delete_question(&mut self) {
        self.pending_confirm_delete = None;
        self.selection.question = None;
        self.browse.to_trash = None;
        self.trashed.asked = None;
        self.selection.to_trash = None;
        self.selection.refused.clear();
        self.selection.asked = None;
        self.selection.recycle_after.clear();
    }

    /// Yes or No to the permanent-delete question. Yes deletes the files the question named,
    /// wherever the photo now sits in the deck. If it has left the deck, nothing is deleted. A
    /// movie that turned up or was edited since, or no longer belongs to the photo, stays.
    pub(super) fn answer_delete_confirm(&mut self, confirmed: bool) {
        if self.answer_trashed(confirmed)
            || self.answer_browse_trash(confirmed)
            || self.answer_trash_checked(confirmed)
            || self.answer_batch_confirm(confirmed)
        {
            return;
        }
        let Some(named) = self.pending_confirm_delete.take().filter(|_| confirmed) else {
            return;
        };
        match self.index_of_path(&named.path) {
            Some(item) => {
                let was = Was {
                    seen: named.stamp,
                    movie: named.movie,
                    ..Default::default()
                };
                let asked = Asked::known([(named.path.clone(), was)]);
                self.delete_photo(item, &named.path, true, Some(asked));
            }
            None => self.show_toast("That file is no longer open. Nothing was deleted."),
        }
    }

    /// **Delete to Trash** (`Del`): send the displayed photo to the OS Recycle Bin / Trash
    /// (recoverable, no prompt). Archive entries have no file on disk → a toast, no-op. The
    /// playlist advance is deferred a beat by [`do_delete`](Self::do_delete).
    pub fn delete_to_trash(&mut self) {
        let Some(item) = self.displayed_item_for_file_action() else {
            return;
        };
        let Some(path) = self.source.path(item).map(Path::to_path_buf) else {
            self.show_toast("Can't delete this"); // archive entry — no file
            return;
        };
        if self.keeps_photo_library(&path) {
            return;
        }
        self.delete_photo(item, &path, false, None);
    }

    /// Delete the photo at `item`, and nothing else: to the Trash, or for good after a question (`asked`: what it was then). **The queue's thread does it**, and looks right
    /// before whether it's still that file, so a drive that has stopped answering keeps nobody waiting (the owner, 2026-12-30). The photo stays on screen until it's
    /// gone, which is mostly the same moment, and [`photo_went`](Self::photo_went) goes on from there. An explicit command, never a part of viewing (privacy #2).
    pub(super) fn delete_photo(
        &mut self,
        item: usize,
        path: &Path,
        permanent: bool,
        asked: Option<Asked>,
    ) {
        // Whatever plays holds the file open. Stopping it begins that it lets go, and the queue tries again for a moment.
        self.drop_prepared_live();
        let plays = self.video.as_ref().filter(|v| v.item() == item);
        if let Some(live) = plays.map(|v| v.is_live_photo()) {
            match live {
                true => self.end_live_session(item),
                false => self.stop_video(),
            }
        }
        let what = if permanent { What::Delete } else { What::Trash };
        let id = self.next_batch();
        self.open_batch(id, what, 1, is_picture(path));
        let checked = self.is_checked(path).then(|| path.to_path_buf());
        if let Some(b) = self.selection.batches.last_mut() {
            b.photo = true;
            b.checked = checked.into_iter().collect();
        }
        let job = TrashJob {
            index: Some(item),
            path: path.to_path_buf(),
            permanent,
            held: self.item_is_video(item)
                || self
                    .live_motion_cache
                    .get(&item)
                    .is_some_and(Option::is_some),
            seen: None,
            movie: None,
            along: Default::default(),
            asked,
            batch: id,
        };
        self.submit_for(id, SortWork::Trash(job));
        self.batch_ended(id); // when it couldn't be handed over
    }

    /// Whether the photo on screen, or the one that was, is being deleted.
    pub(super) fn deleting_photo(&self) -> bool {
        self.selection.batches.iter().any(|b| b.photo)
    }

    /// The photo is gone, or it couldn't be deleted. An icon says so on the picture, and the next one comes a beat later.
    pub(super) fn photo_went(&mut self, mut b: Batch) {
        self.browse_hears_of(&b.touched);
        let undo = b.undo.pop();
        let failed = b.failed.pop();
        if let Some(((_, path), why)) = failed {
            self.undo_stack.settle(b.undo_place, None);
            return self.photo_stayed(&path, &why, b.refused.pop());
        }
        let Some(path) = b.gone.pop() else {
            self.undo_stack.settle(b.undo_place, None);
            return self.show_toast("Delete failed"); // the queue is gone
        };
        self.ours_went([&path]);
        let item = self.index_of_path(&path);
        let undo = undo.map(|mut undo| {
            if let UndoAction::Deletion { index, checked, .. } = &mut undo {
                (*index, *checked) = (item, b.checked.contains(&path));
            }
            undo
        });
        let binned = b.what == What::Trash && b.for_good == 0;
        if undo.is_some() {
            self.trash_sounds(false);
        }
        self.undo_stack.settle(b.undo_place, undo);
        self.photo_leaves(item, &path);
        match b.movies_left {
            // Without a sign of the bin where it went for good after all.
            0 if binned => self.show_toast_icon("", ToastIcon::Recycle),
            0 => self.show_toast_icon("", ToastIcon::Delete),
            _ if path.to_str().is_some_and(crate::karaoke::is_song) => {
                self.show_toast("The song's karaoke graphics couldn't be deleted");
            }
            _ => self.show_toast("The Live Photo's movie couldn't be deleted"),
        }
        self.rename_window_looks_again();
    }

    fn photo_stayed(&mut self, path: &Path, why: &str, refused: Option<crate::batch::Refused>) {
        if why.starts_with(NOT_THERE) {
            // Deleted or moved by another program. It's what they wanted, so on to the next photo, and there's nothing to undo.
            let item = self.index_of_path(path);
            self.photo_leaves(item, path);
            return self.show_toast(GONE);
        }
        if why.starts_with(CHANGED) {
            return self.show_toast("That file has changed. Nothing was deleted.");
        }
        if why.starts_with(crate::delete::IN_PHOTO_LIBRARY) {
            return self.show_toast(crate::delete::IN_PHOTO_LIBRARY);
        }
        // A drive without a Trash, as most shares have none on a Mac. Offer the only thing that's left, but never on top of something else.
        if let Some(it) = refused.filter(|_| why.starts_with(NO_TRASH)) {
            if !self.dialog_open && !self.quitting() {
                return self.ask_about_photo(it.path, it.seen, it.movie, true);
            }
            return self.show_toast(&format!("{NO_TRASH} Nothing was deleted."));
        }
        if why.starts_with(NOT_BINNED) {
            return self.show_toast(&format!("{NOT_BINNED} Nothing was deleted."));
        }
        use crate::quick_sort::{LOCKED, READ_ONLY};
        let away = [SOURCE_GONE, DRIVE_GONE, LOCKED, READ_ONLY];
        let away = away.into_iter().find(|w| why.starts_with(w));
        self.show_toast(away.unwrap_or("Delete failed"));
    }

    /// The deleted photo leaves the deck: after a beat if it's still the one on screen, so that the icon is seen on it. Whoever has gone on meanwhile stays where they are.
    fn photo_leaves(&mut self, item: Option<usize>, path: &Path) {
        if item.is_some() && item == self.playlist.current() {
            // A picture that moves stops at this frame.
            self.stop_playback();
            self.pending_delete = item.map(|item| (self.now + DELETE_ADVANCE_DELAY, item));
        } else {
            self.take_out_paths(&[path.to_path_buf()]);
        }
    }

    /// Perform a deferred delete's playlist advance: drop the removed item, rebuild the
    /// source from the remaining paths (indices shift, so index-keyed state resets —
    /// fine for an explicit, infrequent command), and advance to the next photo (the
    /// previous if it was the last; the empty state if none remain). Idempotent — a
    /// no-op when nothing is pending.
    pub fn flush_pending_delete(&mut self) {
        let Some((_, removed)) = self.pending_delete.take() else {
            return;
        };
        let start = cursor_after_removal(self.source.len(), removed);
        self.leave_deck(&[removed].into(), start);
    }

    /// Take these photos out of the deck, and show `start` of what's left (`None`: nothing is).
    pub(super) fn leave_deck(&mut self, gone: &HashSet<usize>, start: Option<usize>) {
        // If a scan is still streaming in, tombstone the deleted paths so a later batch (whose
        // cumulative list still has them) can't bring them back. (No-op once the scan finishes.)
        if self.scanning {
            let paths = gone.iter().filter_map(|&i| self.source.path(i));
            self.deleted.extend(paths.map(Path::to_path_buf));
        }
        self.selection_leaves(gone);
        match start {
            None => self.enter_empty_state(),
            Some(start) => {
                let remaining: Vec<PathBuf> = (0..self.source.len())
                    .filter(|i| !gone.contains(i))
                    .filter_map(|i| self.source.path(i).map(Path::to_path_buf))
                    .collect();
                let src: Arc<dyn ItemSource> =
                    Arc::new(FsSource::with_discs_of(self.source.as_ref(), remaining));
                let root = self.root.clone();
                let scan_root = self.scan_root.clone();
                let recursive = self.recursive;
                self.install_playlist(src, root, scan_root, recursive, start, false);
            }
        }
    }
}

#[cfg(test)]
// A.3 asserts the shared `ShowDeleteConfirm` path — now taken on every platform (the macOS
// `ShellFlowAction` lever was removed once the native shell wired the effect), so these run
// everywhere.
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{photos_named, test_core, FakeArchive};
    use std::collections::HashMap;

    /// Real files in a folder of their own, open as a deck with the first one on screen.
    struct FolderDeck {
        core: AppCore,
        paths: Vec<PathBuf>,
        dir: PathBuf,
    }

    impl FolderDeck {
        fn new(test: &str, names: &[&str]) -> Self {
            let dir = std::env::temp_dir().join(format!("blaze_del_{test}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let paths: Vec<_> = names.iter().map(|n| dir.join(n)).collect();
            for path in &paths {
                std::fs::write(path, b"x").unwrap();
            }
            let mut core = test_core();
            core.source = Arc::new(FsSource::new(paths.clone()));
            core.playlist = Playlist::new(paths.len(), 0);
            core.root.clone_from(&dir);
            core.scan_root = Some(dir.clone());
            core.mark_resolved(0);
            Self { core, paths, dir }
        }

        fn answer_yes(&mut self) {
            self.core.dialog_open = false; // the host closes it
            self.core.handle(contract::CoreEvent::DialogResolved(
                contract::DialogResult::ConfirmAnswered(true),
            ));
            finish(&mut self.core);
        }
    }

    /// The queue's thread does the deleting. In a test somebody waits for it.
    fn finish(core: &mut AppCore) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while core.batch_running() {
            assert!(std::time::Instant::now() < end, "it never came back");
            core.poll_quick_sort();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    impl Drop for FolderDeck {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// The question names a file, so the answer is about that file, wherever it is by then.
    #[test]
    fn a_confirmed_delete_follows_the_file_it_named() {
        let mut deck = FolderDeck::new("follows", &["a.jpg", "b.jpg", "c.jpg"]);
        let [a, b, c] = [0, 1, 2].map(|i| deck.paths[i].clone());
        deck.core.mark_resolved(1);
        deck.core.request_delete_confirm();
        // Behind the question, another photo joins the deck in front of the named one.
        let grown = vec![deck.dir.join("0.jpg"), a.clone(), b.clone(), c.clone()];
        let root = deck.dir.clone();
        deck.core.rebuild_playlist(
            Arc::new(FsSource::new(grown)),
            root.clone(),
            Some(root),
            false,
            0,
        );
        deck.answer_yes();
        assert_eq!((a.exists(), b.exists(), c.exists()), (true, false, true));
        // Another photo is on screen by then, and stays there.
        assert_eq!(deck.core.source.len(), 3);
        assert!(deck.core.index_of_path(&b).is_none());
        assert_eq!(deck.core.playlist.current(), Some(0));
    }

    #[test]
    fn a_confirmed_delete_does_nothing_once_its_file_has_left_the_deck() {
        let mut deck = FolderDeck::new("left", &["asked.jpg", "other.jpg"]);
        let [asked, other] = [0, 1].map(|i| deck.paths[i].clone());
        deck.core.native_toast = true;
        deck.core.source = Arc::new(FsSource::new(vec![asked.clone()]));
        deck.core.request_delete_confirm();
        let root = deck.dir.clone();
        deck.core.rebuild_playlist(
            Arc::new(FsSource::new(vec![other.clone()])),
            root,
            None,
            false,
            0,
        );
        deck.answer_yes();
        assert!(asked.exists() && other.exists());
        assert_eq!(deck.core.pending_delete, None);
        let toast = deck.core.toast_native.as_ref().expect("a message");
        assert!(toast.message.contains("Nothing was deleted"));
    }

    /// It can take a while, and the deck can change while it does, or somebody goes on to another photo and stays there.
    #[test]
    fn a_photo_leaves_wherever_it_is_by_then() {
        let mut deck = FolderDeck::new("meanwhile", &["a.jpg", "film.mp4", "c.jpg"]);
        let [a, film, c] = [0, 1, 2].map(|i| deck.paths[i].clone());
        deck.core.mark_resolved(1);
        deck.core.delete_photo(1, &film, true, None);
        assert!(deck.core.deleting_photo());
        let on_screen = deck.core.displayed_item_for_file_action();
        assert_eq!(on_screen, None, "one at a time");
        let root = deck.dir.clone();
        let other = Arc::new(FsSource::new(vec![film.clone(), a.clone(), c]));
        deck.core.rebuild_playlist(other, root, None, false, 0);
        finish(&mut deck.core);
        assert!(!film.exists());
        assert_eq!(deck.core.pending_delete.map(|(_, item)| item), Some(0));

        let mut deck = FolderDeck::new("gone_on", &["a.jpg", "b.jpg", "c.jpg"]);
        let a = deck.paths[0].clone();
        deck.core.delete_photo(0, &a, true, None);
        deck.core.playlist.jump_to(2);
        deck.core.mark_resolved(2);
        finish(&mut deck.core);
        assert_eq!(
            (deck.core.pending_delete, deck.core.source.len()),
            (None, 2)
        );
        let now = deck.core.playlist.current().unwrap();
        assert!(deck.core.source.name(now).ends_with("c.jpg"));
    }

    /// The movie goes with its Live Photo, and the question names both. A video that only shares
    /// the name stays.
    #[test]
    fn deleting_a_live_photo_takes_its_movie_and_no_other() {
        use crate::live_pair::tests::{pair, ID};
        let other = "FFFFFFFF-89AB-CDEF-0123-456789ABCDEF";
        for (movie_id, goes) in [(ID, true), (other, false)] {
            let mut deck = FolderDeck::new("live", &["IMG_1.JPG", "IMG_1.MOV", "IMG_1.xmp"]);
            let [still, movie, edits] = [0, 1, 2].map(|i| deck.paths[i].clone());
            std::fs::write(&still, pair(ID).0).unwrap();
            std::fs::write(&movie, pair(movie_id).1).unwrap();
            deck.core.request_delete_confirm();
            let asked = deck.core.effects.iter().find_map(|e| match e {
                contract::CoreEffect::ShowDeleteConfirm { name, .. } => Some(name.clone()),
                _ => None,
            });
            let both = "IMG_1.JPG + IMG_1.MOV";
            assert_eq!(
                asked.as_deref(),
                Some(if goes { both } else { "IMG_1.JPG" })
            );
            deck.answer_yes();
            assert!(!still.exists() && edits.exists());
            assert_eq!(movie.exists(), !goes);
        }
    }

    /// Another program put a different photo there while the question was open.
    #[test]
    fn a_photo_replaced_during_the_question_stays() {
        let mut deck = FolderDeck::new("replaced", &["a.jpg", "b.jpg"]);
        let a = deck.paths[0].clone();
        deck.core.native_toast = true;
        deck.core.request_delete_confirm();
        std::fs::write(&a, b"another photo").unwrap();
        deck.answer_yes();
        assert_eq!(std::fs::read(&a).unwrap(), b"another photo");
        assert_eq!(deck.core.pending_delete, None);
        let toast = deck.core.toast_native.as_ref().expect("a message");
        assert!(toast.message.contains("Nothing was deleted"));
        // Asked again, about the new one, it goes.
        deck.core.request_delete_confirm();
        deck.answer_yes();
        assert!(!a.exists());

        // Already gone when the question came up: whatever arrives there wasn't in it.
        let mut deck = FolderDeck::new("arrived", &["a.jpg", "b.jpg"]);
        let a = deck.paths[0].clone();
        std::fs::remove_file(&a).unwrap();
        deck.core.request_delete_confirm();
        std::fs::write(&a, b"another photo").unwrap();
        deck.answer_yes();
        assert_eq!(std::fs::read(&a).unwrap(), b"another photo");

        // The movie alone was replaced, so it stays.
        let mut deck = FolderDeck::new("rereading", &["a.jpg", "a.mov"]);
        let [a, movie] = [0, 1].map(|i| deck.paths[i].clone());
        let was = Was {
            seen: FileStamp::of(&a),
            movie: Some((movie.clone(), FileStamp::of(&movie))),
            ..Default::default()
        };
        std::fs::write(&movie, b"another movie").unwrap();
        let asked = Asked::known([(a.clone(), was)]);
        deck.core.delete_photo(0, &a, true, Some(asked));
        finish(&mut deck.core);
        assert!(!a.exists() && movie.exists());
    }

    /// While a folder loads, a photo that comes back can land out of place. The next batch puts
    /// everything in order, and every photo keeps its own number.
    #[test]
    fn a_photo_that_came_back_out_of_place_is_put_in_order_by_the_next_batch() {
        let mut deck = FolderDeck::new("reordered", &["b.jpg", "c.jpg", "d.jpg", "e.jpg"]);
        let batch = deck.paths.clone();
        let core = &mut deck.core;
        core.scanning = true;
        // B went to be sorted, and a photo before it was deleted. The sort failed, so B is back,
        // under its old number.
        core.source = Arc::new(FsSource::new(batch[1..3].to_vec()));
        core.playlist = Playlist::new(2, 0);
        core.reinsert_after_restore(1, &batch[0]);
        assert_eq!(core.source.path(1), Some(&*batch[0]), "out of place");
        core.compare_pin = Some(1);
        core.compare_pin_id = Some(core.item_id(1));
        core.mark_resolved(2); // on screen, and also the last one
        core.extend_playlist(Arc::new(FsSource::new(batch.clone())));
        assert_eq!(core.source.len(), 4);
        assert_eq!(
            core.source.path(core.compare_pin.unwrap()),
            Some(&*batch[0])
        );
        assert_eq!(
            core.source.path(core.displayed_item.unwrap()),
            Some(&*batch[2])
        );
    }

    fn batch(deck: &FolderDeck, paths: &[PathBuf]) -> crate::scan::Resolved {
        crate::scan::Resolved {
            source: Arc::new(FsSource::new(paths.to_vec())),
            root: deck.dir.clone(),
            scan_root: Some(deck.dir.clone()),
            recursive: false,
            start: 0,
        }
    }

    /// A folder is still loading when a photo that came back once is deleted again. The next
    /// batch, listed before that, doesn't bring it back.
    #[test]
    fn a_batch_never_brings_back_a_photo_that_is_leaving() {
        let mut deck = FolderDeck::new("leaving", &["a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
        let all = deck.paths.clone();
        let next = batch(&deck, &all);
        let core = &mut deck.core;
        core.source = Arc::new(FsSource::new(all[..3].to_vec()));
        core.playlist = Playlist::new(3, 0);
        core.scanning = true;
        core.scan_bootstrapped = true;
        core.deck_reordered = true;
        std::fs::remove_file(&all[0]).unwrap();
        core.pending_delete = Some((core.now, 0));
        core.apply_scan_batch(next);
        assert_eq!(core.index_of_path(&all[0]), None);
        assert_eq!(core.source.len(), 3);
        assert_eq!(core.pending_delete, None);
    }

    /// Everything that had loaded was deleted. What comes in next is shown.
    #[test]
    fn a_batch_after_an_emptied_deck_starts_again() {
        let mut deck = FolderDeck::new("emptied", &["a.jpg", "b.jpg"]);
        let all = deck.paths.clone();
        let next = batch(&deck, &all);
        let core = &mut deck.core;
        core.source = Arc::new(FsSource::new(all[..1].to_vec()));
        core.playlist = Playlist::new(1, 0);
        core.scanning = true;
        core.scan_bootstrapped = true;
        core.pending_delete = Some((core.now, 0));
        core.flush_pending_delete();
        assert_eq!(core.displayed_item, None);
        core.apply_scan_batch(next);
        assert_eq!(core.source.len(), 1);
        assert_eq!(
            core.source.path(core.displayed_item.unwrap()),
            Some(&*all[1])
        );
    }

    /// Undo right after Delete, while the photo is still on its way out of the deck. (Elsewhere a test has no Trash that gives anything back.)
    #[cfg(target_os = "macos")]
    #[test]
    fn undoing_at_once_puts_the_photo_back_once() {
        let mut deck = FolderDeck::new("at_once", &["a.jpg", "b.jpg", "c.jpg"]);
        let paths = deck.paths.clone();
        let core = &mut deck.core;
        core.native_toast = true;
        for already_gone in [false, true] {
            core.playlist.jump_to(1);
            core.mark_resolved(1);
            core.delete_photo(1, &paths[1], false, None);
            core.undo();
            let said = |core: &AppCore| core.toast_native.as_ref().map(|t| t.message.clone());
            assert_eq!(
                said(core).as_deref(),
                Some("Still working on the last command"),
                "never the command before this one"
            );
            finish(core);
            assert!(core.pending_delete.is_some() && !paths[1].exists());
            if already_gone {
                core.flush_pending_delete();
                assert_eq!(core.source.len(), 2);
            }
            core.undo();
            finish(core);
            let listed: Vec<_> = (0..core.source.len())
                .filter_map(|i| core.source.path(i).map(Path::to_path_buf))
                .collect();
            assert_eq!(listed, paths, "{already_gone}");
            assert!(core.pending_delete.is_none() && paths[1].is_file());
            assert_eq!(core.playlist.current(), Some(1), "it's the one on screen");
            assert_eq!(said(core).as_deref(), Some("Restored b.jpg"));
        }
    }

    /// Yes applies to what the question named. A movie that turns up while it's open, from a
    /// sync say, wasn't in it and stays; so does one swapped for another.
    #[test]
    fn a_movie_that_arrives_during_the_question_stays() {
        use crate::live_pair::tests::{pair, ID};
        let mut deck = FolderDeck::new("late", &["IMG_1.JPG", "IMG_1.MOV"]);
        let [still, movie] = [0, 1].map(|i| deck.paths[i].clone());
        std::fs::write(&still, pair(ID).0).unwrap();
        std::fs::remove_file(&movie).unwrap();
        deck.core.request_delete_confirm();
        std::fs::write(&movie, pair(ID).1).unwrap();
        deck.answer_yes();
        assert!(!still.exists(), "the file the question named goes");
        assert!(movie.exists(), "the one it didn't name stays");

        let mut deck = FolderDeck::new("swapped", &["IMG_1.JPG", "IMG_1.MOV"]);
        let [still, movie] = [0, 1].map(|i| deck.paths[i].clone());
        std::fs::write(&still, pair(ID).0).unwrap();
        std::fs::write(&movie, pair(ID).1).unwrap();
        deck.core.request_delete_confirm();
        std::fs::write(&movie, pair("FFFFFFFF-89AB-CDEF-0123-456789ABCDEF").1).unwrap();
        deck.answer_yes();
        assert!(!still.exists() && movie.exists());

        // Edited, and still the same Live Photo's movie.
        let mut deck = FolderDeck::new("edited", &["IMG_1.JPG", "IMG_1.MOV"]);
        let [still, movie] = [0, 1].map(|i| deck.paths[i].clone());
        std::fs::write(&still, pair(ID).0).unwrap();
        std::fs::write(&movie, pair(ID).1).unwrap();
        deck.core.request_delete_confirm();
        std::fs::write(&movie, [pair(ID).1, b"trimmed".to_vec()].concat()).unwrap();
        deck.answer_yes();
        assert!(!still.exists() && movie.exists());
    }

    /// Undo puts the photo back while its folder is still loading. The next batch must agree.
    #[test]
    fn undoing_a_delete_during_a_scan_keeps_the_deck_in_step() {
        let mut deck = FolderDeck::new("scan", &["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]);
        let paths = deck.paths.clone();
        let core = &mut deck.core;
        core.source = Arc::new(FsSource::new(paths[..3].to_vec()));
        core.playlist = Playlist::new(3, 0).with_cursor(1);
        core.scanning = true;
        core.scan_bootstrapped = true;
        core.mark_resolved(1);
        core.pending_delete = Some((core.now, 1));
        core.flush_pending_delete();
        core.reinsert_after_restore(1, &paths[1]);
        core.handle(contract::CoreEvent::ScanBatch(crate::scan::Resolved {
            source: Arc::new(FsSource::new(paths.clone())),
            root: core.root.clone(),
            scan_root: core.scan_root.clone(),
            recursive: core.recursive,
            start: 0,
        }));
        assert_eq!(core.source.len(), 5);
        assert_eq!(core.source.path(1), Some(paths[1].as_path()));
    }

    /// Rotations not yet saved, and places kept in videos, belong to files, not positions.
    #[test]
    fn deleting_one_photo_keeps_what_the_others_had() {
        let mut deck = FolderDeck::new("others", &["a.jpg", "b.jpg", "c.mp4"]);
        let paths = deck.paths.clone();
        let core = &mut deck.core;
        core.rotations.insert(0, Rotation::R180);
        core.rotations.insert(1, Rotation::R90);
        core.keep_place(2, Duration::from_secs(40));
        core.pending_delete = Some((core.now, 0));
        core.flush_pending_delete();
        assert_eq!(core.rotations, HashMap::from([(0, Rotation::R90)]));
        let forty = Some(Duration::from_secs(40));
        assert_eq!((core.place_of(1), core.place_of(0)), (forty, None));
        // Undo moves everything along again. The deleted photo's own rotation is gone.
        core.reinsert_after_restore(0, &paths[0]);
        assert_eq!(core.rotations, HashMap::from([(1, Rotation::R90)]));
        assert_eq!((core.place_of(2), core.place_of(1)), (forty, None));
        // Another folder starts clean, but the film is still left where it was.
        let other = PathBuf::from("/elsewhere");
        core.rebuild_playlist(Arc::new(FsSource::new(paths)), other, None, false, 0);
        assert!(core.rotations.is_empty() && core.place_of(2) == forty);
    }

    #[test]
    fn delete_after_a_move_waits_until_the_replacement_is_shown() {
        let mut core = test_core();
        core.source = photos_named(&["first.jpg", "second.jpg"]);
        core.mark_resolved(0);
        core.pending_delete = Some((core.now + DELETE_ADVANCE_DELAY, 0));

        core.request_delete_confirm();
        assert_eq!(core.pending_confirm_delete, None);
        assert!(core.pending_delete.is_some());
        core.flush_pending_delete();
        core.request_delete_confirm();
        assert_eq!(core.pending_confirm_delete, None);

        core.mark_resolved(0);
        core.request_delete_confirm();
        assert!(core.effects.iter().any(|effect| matches!(
            effect, contract::CoreEffect::ShowDeleteConfirm { name, .. } if name == "second.jpg"
        )));
    }

    /// #131 A.3 — `request_delete_confirm` on a real file arms `pending_confirm_delete`
    /// and emits `ShowDeleteConfirm { name }` with the name **snapshotted** into the effect — never
    /// a `ShellFlowAction`. The Yes answer routes back through `ConfirmAnswered(true)` (unchanged).
    #[test]
    fn request_delete_confirm_arms_and_emits_show_delete_confirm() {
        let mut core = test_core();
        core.source = photos_named(&["holiday.jpg"]);
        core.mark_resolved(0);

        core.request_delete_confirm();

        assert_eq!(
            core.pending_confirm_delete
                .as_ref()
                .map(|d| d.path.as_path()),
            core.source.path(0),
            "the file is armed for the Yes answer"
        );
        let name = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::ShowDeleteConfirm { name, .. } => Some(name.clone()),
            _ => None,
        });
        assert_eq!(
            name.as_deref(),
            Some("holiday.jpg"),
            "the file name is snapshotted into the effect"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))),
            "no flow round-trip"
        );
    }

    /// An archive entry has no file on disk → a toast, nothing armed, no confirm.
    #[test]
    fn request_delete_confirm_refuses_an_archive_entry() {
        let mut core = test_core();
        core.native_toast = true;
        core.source = Arc::new(FakeArchive {
            names: vec!["a/photo.jpg".to_string()],
            container: std::env::temp_dir().join("deck.zip"),
        });
        core.mark_resolved(0);

        core.request_delete_confirm();

        assert_eq!(core.pending_confirm_delete, None, "nothing armed");
        assert_eq!(
            core.toast_native.as_ref().map(|t| t.message.as_str()),
            Some("Can't delete this")
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })),
            "no confirm for a file-less entry"
        );
    }

    /// The dispatch arm routes `Action::DeletePermanent` through `request_delete_confirm`.
    #[test]
    fn delete_permanent_action_emits_show_delete_confirm() {
        let mut core = test_core();
        core.source = photos_named(&["a.jpg"]);
        core.mark_resolved(0);

        core.handle(contract::CoreEvent::MenuAction(
            crate::action::Action::DeletePermanent,
        ));

        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })));
        assert!(!core
            .effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))));
    }

    /// Somebody has deleted the photo with the Finder already (the owner, 2026-12-29). There's nothing to ask, and nothing has failed.
    #[test]
    fn a_file_that_is_gone_already_only_leaves_the_deck() {
        for permanent in [false, true] {
            let mut core = test_core();
            core.native_toast = true;
            let dir = tempfile::tempdir().unwrap();
            let paths = ["a.jpg", "b.mp4", "c.jpg"].map(|n| dir.path().join(n));
            for p in &paths {
                std::fs::write(p, "x").unwrap();
            }
            core.source = Arc::new(FsSource::new(paths.to_vec()));
            core.mark_resolved(1);
            std::fs::remove_file(&paths[1]).unwrap();
            core.delete_photo(1, &paths[1], permanent, None);
            finish(&mut core);
            let asks = |e: &contract::CoreEffect| {
                matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })
            };
            assert!(!core.effects.iter().any(asks), "nothing to delete for good");
            assert!(!core.batch_running() && core.undo_stack.is_empty());
            let said = core.toast_native.as_ref().map(|t| t.message.as_str());
            assert_eq!(said, Some(GONE));
            core.flush_pending_delete();
            assert_eq!(core.source.len(), 2);
            assert!(paths[0].is_file() && paths[2].is_file());
            // The whole folder is away, as with a drive that's been unplugged: that says nothing about the file, and it stays.
            core.mark_resolved(0);
            drop(dir);
            core.delete_photo(0, &paths[0], true, None);
            finish(&mut core);
            assert_eq!((core.source.len(), core.pending_delete), (2, None));
        }
    }

    /// A drive without a Trash, as most shares have none on a Mac: somebody is asked whether it may go for good, by the same dialog as with `Shift+Del`.
    #[test]
    fn a_photo_the_trash_wont_take_is_asked_about() {
        let mut core = test_core();
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("stuck.jpg");
        std::fs::write(&stuck, "x").unwrap();
        core.source = Arc::new(FsSource::new(vec![stuck.clone()]));
        core.mark_resolved(0);

        core.delete_photo(0, &stuck, false, None);
        finish(&mut core);
        assert!(stuck.is_file());

        assert!(
            core.effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })),
            "the trash-refused fallback re-offers permanent delete"
        );
        assert!(
            !core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(_))),
            "via the new effect, not the legacy flow action"
        );
    }
}
