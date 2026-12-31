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

use super::still_there::is_gone;
use super::*;
use crate::file_stamp::FileStamp;
use crate::live_pair::live_photo_movie;
use std::collections::HashSet;

const GONE: &str = "This file isn't in its folder anymore";

/// Trash `path`, or remove it for good (`None`: nothing to restore).
fn remove(path: &Path, permanent: bool) -> Result<Option<crate::delete::RecycleOutcome>, String> {
    if cfg!(test) && path.to_string_lossy().contains("stuck") {
        return Err("the Trash won't take it".into());
    }
    if permanent {
        crate::delete::delete_permanently(path).map(|()| None)
    } else {
        crate::delete::recycle(path).map(Some)
    }
}

impl AppCore {
    /// After a move or deletion the old frame stays up through the feedback delay
    /// and the next decode. The rebuilt deck can already use the same index for a
    /// different file. Ignore extra commands until that file has been shown.
    pub(super) fn displayed_item_for_file_action(&self) -> Option<usize> {
        if self.pending_delete.is_some() || self.redraw_pending || self.renaming() {
            return None;
        }
        // A resize or a pending navigation can leave a perfectly usable older frame visible, so
        // don't require target_caught_up().
        if self.next_not_shown_yet() {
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
        let kept = crate::delete::in_a_photo_library(path);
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

    /// Request the permanent-delete confirmation for the displayed photo (`Shift+Del`, or the
    /// trash-fallback paths in [`delete_to_trash`](Self::delete_to_trash) / [`do_delete`](Self::do_delete)).
    /// Irreversible, so it never deletes here: it waits for a displayed file, refuses an
    /// archive entry (no file on disk → toast), **arms `pending_confirm_delete`**, and asks the
    /// shell to render the confirm dialog. The Yes answer routes back through
    /// `ConfirmAnswered(true)` → `do_delete(.., true)` (unchanged). The guard + arm were
    /// duplicated in both shells' `confirm_delete_permanent` (#131 A.3 — inverted off
    /// `ShellFlowAction`).
    ///
    /// Both shells render the confirm from the snapshotted-name effect (#131 A.3): the core
    /// arms `pending_confirm_delete` and emits `ShowDeleteConfirm { name }`; each shell composes
    /// its own wording (winit's `open_confirm_delete`, the macOS `ShowDeleteConfirm` render arm)
    /// and answers back through `ConfirmAnswered(true)`. The macOS cross-machine lever (which
    /// emitted the legacy `ShellFlowAction(DeletePermanent)` until the native `ShowDeleteConfirm`
    /// handler landed) was removed once the Mac wired the effect + a green delete test.
    pub fn request_delete_confirm(&mut self) {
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
        let mut name = crate::engine::file_name_of(self.source.name(item));
        let stamp = FileStamp::of(&path);
        let movie = live_photo_movie(&path);
        if let Some((movie, _)) = &movie {
            // Both files go, so the question names both.
            name = format!(
                "{name} + {}",
                crate::engine::file_name_of(&movie.to_string_lossy())
            );
        }
        self.forget_delete_question(); // it's about this photo now
        self.pending_confirm_delete = Some(crate::app_core::PendingDelete { stamp, path, movie });
        self.effects.push(contract::CoreEffect::ShowDeleteConfirm {
            name,
            many: false,
            to_trash: false,
        });
    }

    /// Whatever the last question about deleting was about: a photo, the selected ones, or files in Browse. Before every such
    /// question and after Esc, so that no Yes is ever for the files of another one.
    pub(super) fn forget_delete_question(&mut self) {
        self.pending_confirm_delete = None;
        self.selection.question = None;
        self.browse.to_trash = None;
        self.selection.to_trash = None;
        self.selection.refused.clear();
        self.selection.asked = None;
        self.selection.recycle_after.clear();
    }

    /// Yes or No to the permanent-delete question. Yes deletes the files the question named,
    /// wherever the photo now sits in the deck. If it has left the deck, nothing is deleted. A
    /// movie that turned up or was edited since, or no longer belongs to the photo, stays.
    pub(super) fn answer_delete_confirm(&mut self, confirmed: bool) {
        if self.answer_browse_trash(confirmed)
            || self.answer_trash_checked(confirmed)
            || self.answer_batch_confirm(confirmed)
        {
            return;
        }
        let Some(named) = self.pending_confirm_delete.take().filter(|_| confirmed) else {
            return;
        };
        let path = named.path;
        if path.exists() && !FileStamp::is_surely(&path, named.stamp) {
            self.show_toast("That file has changed. Nothing was deleted.");
            return;
        }
        match self.index_of_path(&path) {
            Some(item) => {
                let same = |(movie, stamp): &(PathBuf, _)| {
                    FileStamp::is_surely(movie, *stamp)
                        && live_photo_movie(&path).is_some_and(|(now, _)| now == *movie)
                };
                let movie = named.movie.filter(same);
                self.delete_files(item, &path, named.stamp, movie, true);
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
        // On a drive configured to bypass the Recycle Bin, a "recycle" would silently permanently
        // delete (the shell honors the per-volume NukeOnDelete policy) — no undo, and (via the
        // trash crate's FOF_NO_UI) no warning. Route Del through the permanent-delete confirmation
        // instead: the shell opens the themed confirm dialog, whose Yes calls do_delete(.., true).
        if !crate::delete::will_recycle(&path) {
            self.request_delete_confirm(); // #131 A.3 (re-derives the displayed item, same as before)
            return;
        }
        self.do_delete(item, &path, false);
    }

    /// Perform the actual deletion of `item` (`path`) — recoverable (Recycle Bin) or permanent —
    /// then flash an icon-only pill on the still-shown photo and defer the playlist advance a beat
    /// (`DELETE_ADVANCE_DELAY`) so the feedback registers first. The permanent path reaches here
    /// only after the shell's confirm dialog answers Yes (`do_delete(.., true)`). An explicit,
    /// user-initiated file removal — never the passive view path (privacy #2). The trash / remove
    /// I/O is cross-platform (`crate::delete`), so this is a pure core method.
    pub fn do_delete(&mut self, item: usize, path: &Path, permanent: bool) {
        // Found while both files are still there to compare.
        let stamp = FileStamp::of(path);
        let movie = live_photo_movie(path);
        self.delete_files(item, path, stamp, movie, permanent);
    }

    /// Delete a photo and its movie, each only while it's still the file that was stamped.
    fn delete_files(
        &mut self,
        item: usize,
        path: &Path,
        stamp: Option<FileStamp>,
        movie: Option<(PathBuf, Option<FileStamp>)>,
        permanent: bool,
    ) {
        // Release media handles FIRST (task #79 action matrix): a playing video's
        // reader holds the file open; stopping starts its (async) retirement so
        // the delete — or its brief retry below — can succeed.
        self.drop_prepared_live();
        if self.video.as_ref().is_some_and(|v| v.item() == item) {
            if self.video.as_ref().is_some_and(|v| v.is_live_photo()) {
                self.end_live_session(item);
            } else {
                self.stop_video();
            }
        }
        // Reading a Live Photo's pair from a slow share takes a while, so look again.
        // Not a folder either, that another program put in its place.
        if FileStamp::changed(path, stamp) || path.is_dir() {
            self.show_toast("That file has changed. Nothing was deleted.");
            return;
        }
        match remove(path, permanent) {
            Ok(outcome) => {
                self.finish_delete(Some(item), path, permanent, outcome);
                if let Some(movie) = movie {
                    self.delete_movie_of(path, movie, permanent, DELETE_RETRY_MAX);
                }
            }
            // Deleted or moved by another program. It's what they wanted, so on to the next photo.
            Err(_) if is_gone(path) => self.finish_gone(Some(item)),
            Err(e) => {
                // A video's decoder can still be retiring (~1 s on HEVC) — the handle
                // clears momentarily, so retry off the event loop instead of failing.
                if self.item_is_video(item) {
                    eprintln!(
                        "delete blocked (retrying while the reader retires): {}: {}",
                        crate::console::file(&path),
                        crate::console::reason(&e)
                    );
                    self.pending_delete_retry = Some(crate::app_core::DeleteRetry {
                        at: self.now + DELETE_RETRY_INTERVAL,
                        path: path.to_path_buf(),
                        permanent,
                        tries_left: DELETE_RETRY_MAX,
                        movie_of: None,
                        stamp,
                    });
                    return;
                }
                // A recoverable delete the OS refused (a read-only / no-Trash volume — common on
                // macOS network shares) would otherwise dead-end on "Delete failed". Offer the
                // permanent-delete confirmation instead (the same themed dialog Shift+Del uses),
                // so the user can still remove the file deliberately. A *permanent* delete that
                // fails is a genuine error with nowhere left to escalate.
                if !permanent {
                    eprintln!(
                        "trash refused, offering permanent delete: {}: {}",
                        crate::console::file(&path),
                        crate::console::reason(&e)
                    );
                    self.request_delete_confirm(); // #131 A.3
                    return;
                }
                eprintln!(
                    "delete failed: {}: {}",
                    crate::console::file(&path),
                    crate::console::reason(&e)
                );
                self.show_toast("Delete failed");
            }
        }
    }

    /// The post-I/O half of a successful delete: freeze playback, flash the icon
    /// pill, defer the playlist advance a beat. `outcome` is `None` for a permanent delete;
    /// for the recoverable path it carries whether the file actually reached a restorable Recycle
    /// Bin / Trash (from [`crate::delete::recycle`]) — captured at delete time because macOS can't
    /// re-derive the Trash location from the original path afterward. When restorable, records the
    /// Edit ▸ Undo entry. `item` is the file's place in the deck, `None` if it has left the deck.
    fn finish_delete(
        &mut self,
        item: Option<usize>,
        path: &Path,
        permanent: bool,
        outcome: Option<crate::delete::RecycleOutcome>,
    ) {
        self.ours_went([&path.to_path_buf()]);
        // Deleting a playing animation stops playback so the doomed photo freezes on its current
        // frame under the trash icon (rather than animating until removal).
        self.stop_playback();
        debug_assert_eq!(
            permanent,
            outcome.is_none(),
            "a permanent delete carries no recycle outcome; a recoverable one always does"
        );
        let _ = permanent;
        let icon = match outcome {
            // Explicit Shift+Del / confirmed permanent delete: trash icon, no undo.
            None => ToastIcon::Delete,
            // Recoverable delete that reached a restorable bin: record an undo entry
            // (Ctrl+Z / Edit ▸ Undo) and show the recycle icon.
            Some(crate::delete::RecycleOutcome::Recycled(handle)) => {
                let name = crate::engine::file_name_of(&path.to_string_lossy());
                self.undo_stack.push(UndoAction::Deletion {
                    index: item,
                    path: path.to_path_buf(),
                    name,
                    handle,
                    movie: None,
                });
                self.trash_sounds(false);
                ToastIcon::Recycle
            }
            // A bypass-the-bin volume slipped past `will_recycle` and nuked it (Windows/Linux):
            // show the permanent icon rather than a misleading recycle one, and record no undo.
            Some(crate::delete::RecycleOutcome::Unfound) => ToastIcon::Recycle,
            Some(crate::delete::RecycleOutcome::Permanent) => ToastIcon::Delete,
        };
        self.show_toast_icon("", icon);
        self.rename_window_looks_again();
        self.pending_delete = item.map(|item| (self.now + DELETE_ADVANCE_DELAY, item));
    }

    /// There was nothing left to delete: the photo leaves the deck, and nothing can be undone.
    fn finish_gone(&mut self, item: Option<usize>) {
        self.stop_playback();
        self.show_toast(GONE);
        self.pending_delete = item.map(|item| (self.now + DELETE_ADVANCE_DELAY, item));
    }

    /// Delete a Live Photo's movie after its still, and let the still's Undo bring both back. The
    /// motion may have been playing, and its reader can hold the file for a moment, so a failure
    /// is tried again.
    fn delete_movie_of(
        &mut self,
        still: &Path,
        (movie, stamp): (PathBuf, Option<FileStamp>),
        permanent: bool,
        tries_left: u32,
    ) {
        if FileStamp::changed(&movie, stamp) {
            eprintln!(
                "a Live Photo's movie has changed: {}",
                crate::console::file(&movie)
            );
            return;
        }
        match remove(&movie, permanent) {
            Ok(Some(crate::delete::RecycleOutcome::Recycled(handle))) => {
                let entry = self
                    .undo_stack
                    .iter_mut()
                    .rev()
                    .find_map(|entry| match entry {
                        UndoAction::Deletion { path, movie, .. } if path == still => Some(movie),
                        _ => None,
                    });
                if let Some(slot) = entry {
                    *slot = Some(handle);
                }
            }
            Ok(_) => {}
            Err(e) if tries_left == 0 => {
                eprintln!(
                    "a Live Photo's movie stayed: {}: {}",
                    crate::console::file(&movie),
                    crate::console::reason(&e)
                );
                self.show_toast("The Live Photo's movie couldn't be deleted");
            }
            Err(_) => {
                self.pending_delete_retry = Some(crate::app_core::DeleteRetry {
                    at: self.now + DELETE_RETRY_INTERVAL,
                    stamp,
                    path: movie,
                    permanent,
                    tries_left,
                    movie_of: Some(still.to_path_buf()),
                });
            }
        }
    }

    /// `still` is back, so its movie stays: it may still be waiting for a player to let go of it.
    pub(super) fn call_off_movie_of(&mut self, still: &Path) {
        self.pending_delete_retry
            .take_if(|r| r.movie_of.as_deref() == Some(still));
    }

    /// Drive a scheduled delete retry (a video whose reader was still retiring).
    /// Called from `tick`; bounded — after the tries run out it reports honestly.
    pub fn poll_delete_retry(&mut self) {
        let due = self
            .pending_delete_retry
            .as_ref()
            .is_some_and(|r| self.now >= r.at);
        if !due {
            return;
        }
        let mut retry = self.pending_delete_retry.take().expect("checked above");
        if FileStamp::changed(&retry.path, retry.stamp) {
            eprintln!(
                "delete given up, another file is there: {}",
                crate::console::file(&retry.path)
            );
            self.show_toast("Delete failed");
            return;
        }
        if let Some(still) = retry.movie_of {
            let movie = (retry.path, retry.stamp);
            return self.delete_movie_of(&still, movie, retry.permanent, retry.tries_left - 1);
        }
        match remove(&retry.path, retry.permanent) {
            Ok(outcome) => {
                // Looked up now: the deck can have changed while the retry waited.
                let item = self.index_of_path(&retry.path);
                self.finish_delete(item, &retry.path, retry.permanent, outcome);
            }
            Err(_) if is_gone(&retry.path) => {
                let item = self.index_of_path(&retry.path);
                self.finish_gone(item);
            }
            Err(e) => {
                retry.tries_left = retry.tries_left.saturating_sub(1);
                if retry.tries_left == 0 {
                    eprintln!(
                        "delete failed: {}: {}",
                        crate::console::file(&retry.path),
                        crate::console::reason(&e)
                    );
                    self.show_toast("Delete failed");
                } else {
                    retry.at = self.now + DELETE_RETRY_INTERVAL;
                    self.pending_delete_retry = Some(retry);
                }
            }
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
            self.core.handle(contract::CoreEvent::DialogResolved(
                contract::DialogResult::ConfirmAnswered(true),
            ));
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
        assert_eq!(deck.core.pending_delete.map(|(_, item)| item), Some(2));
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

    /// A retry waits for a video's reader, and the deck can change while it does.
    #[test]
    fn a_retried_delete_retires_the_file_it_named() {
        let mut deck = FolderDeck::new("retry", &["a.jpg", "film.mp4"]);
        let film = deck.paths[1].clone();
        deck.core.pending_delete_retry = Some(crate::app_core::DeleteRetry {
            at: deck.core.now,
            path: film.clone(),
            permanent: true,
            tries_left: 1,
            movie_of: None,
            stamp: FileStamp::of(&film),
        });
        deck.core.source = Arc::new(FsSource::new(vec![film.clone(), deck.paths[0].clone()]));
        deck.core.poll_delete_retry();
        assert!(!film.exists());
        assert_eq!(deck.core.pending_delete.map(|(_, item)| item), Some(0));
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

        // Or after the answer, while a Live Photo's pair was read from a slow share.
        let mut deck = FolderDeck::new("rereading", &["a.jpg", "a.mov"]);
        let [a, movie] = [0, 1].map(|i| deck.paths[i].clone());
        let stamp = FileStamp::of(&a);
        let named = Some((movie.clone(), FileStamp::of(&movie)));
        std::fs::write(&a, b"another photo").unwrap();
        deck.core.delete_files(0, &a, stamp, named.clone(), true);
        assert!(a.exists() && movie.exists());
        std::fs::write(&movie, b"another movie").unwrap();
        deck.core
            .delete_files(0, &a, FileStamp::of(&a), named, true);
        assert!(!a.exists() && movie.exists());
    }

    /// Undo brings the photo back, so its movie, still waiting to follow it, stays too.
    #[test]
    fn undoing_a_live_photo_delete_calls_off_its_movie() {
        let mut deck = FolderDeck::new("calloff", &["IMG_1.JPG", "IMG_1.MOV", "c.mp4"]);
        let [still, movie, other] = [0, 1, 2].map(|i| deck.paths[i].clone());
        for (of, called_off) in [(&still, true), (&other, false)] {
            deck.core.pending_delete_retry = Some(crate::app_core::DeleteRetry {
                at: deck.core.now,
                path: movie.clone(),
                permanent: true,
                tries_left: 1,
                movie_of: Some(of.clone()),
                stamp: None,
            });
            deck.core.photo_restored(0, &still, "IMG_1.JPG");
            assert_eq!(deck.core.pending_delete_retry.is_none(), called_off);
        }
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

    /// Undo right after Delete, while the photo is still on its way out of the deck.
    #[test]
    fn undoing_at_once_puts_the_photo_back_once() {
        let mut deck = FolderDeck::new("at_once", &["a.jpg", "b.jpg", "c.jpg"]);
        let paths = deck.paths.clone();
        let core = &mut deck.core;
        for already_gone in [false, true] {
            core.mark_resolved(1);
            core.pending_delete = Some((core.now, 1));
            if already_gone {
                core.flush_pending_delete();
                assert_eq!(core.source.len(), 2);
            }
            core.photo_restored(1, &paths[1], "b.jpg");
            let listed: Vec<_> = (0..core.source.len())
                .filter_map(|i| core.source.path(i).map(Path::to_path_buf))
                .collect();
            assert_eq!(listed, paths, "{already_gone}");
            assert_eq!(core.pending_delete, None);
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

    /// The `do_delete` trash-refused fallback (delete.rs:90) re-offers permanent delete via
    /// `request_delete_confirm` → `ShowDeleteConfirm`, not the old `ShellFlowAction(DeletePermanent)`.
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
            core.do_delete(1, &paths[1], permanent);
            let asks = |e: &contract::CoreEffect| {
                matches!(e, contract::CoreEffect::ShowDeleteConfirm { .. })
            };
            assert!(!core.effects.iter().any(asks), "nothing to delete for good");
            assert!(core.pending_delete_retry.is_none() && core.undo_stack.is_empty());
            let said = core.toast_native.as_ref().map(|t| t.message.as_str());
            assert_eq!(said, Some(GONE));
            core.flush_pending_delete();
            assert_eq!(core.source.len(), 2);
            assert!(paths[0].is_file() && paths[2].is_file());
            // The whole folder is away, as with a drive that's been unplugged: that says nothing about the file.
            drop(dir);
            assert!(!is_gone(&paths[0]));
        }
    }

    /// In tests, a file with "stuck" in its name is one that the Trash won't take.
    #[test]
    fn do_delete_trash_refused_reoffers_via_show_delete_confirm() {
        let mut core = test_core();
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("stuck.jpg");
        std::fs::write(&stuck, "x").unwrap();
        core.source = Arc::new(FsSource::new(vec![stuck.clone()]));
        core.mark_resolved(0);

        core.do_delete(0, &stuck, false);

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
