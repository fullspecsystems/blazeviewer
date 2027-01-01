//! **Quick Sort** — the `AppCore` half of [`crate::quick_sort`] (task #136; the two-halves
//! rule in `docs/where-code-goes.md`).
//!
//! `quick_sort.rs` owns the slot model, the naming rules, and the file I/O. This file holds the
//! `impl AppCore` methods that turn a keypress into a filed photo: validate the slot, guard the
//! things that cannot be sorted, retire the item from the deck, hand the job to the worker, and
//! apply the result when it comes back.
//!
//! ⚠ Sorting is an **explicit user edit** — like delete and save-rotation, one of the few
//! places the app writes to the user's disk at all, and allowed precisely because it is never a
//! byproduct of viewing. See the privacy guarantee in the root `CLAUDE.md`.
//!
//! **The shape to preserve:** the keypress does no I/O. It checks the displayed item
//! and schedules the advance — then returns. Everything that can block (a rename onto an SMB
//! share, a cross-volume copy) happens on the worker and lands back through
//! [`poll_quick_sort`](AppCore::poll_quick_sort). This is the difference between a key you can
//! hammer and one that stutters, and it is why quick sort does *not* simply copy `do_delete`'s
//! synchronous shape.

use super::*;
use crate::quick_sort::{SortDone, SortJob, SortMode, SortQueue, SortWork, UndoError};

impl AppCore {
    /// **Quick Sort** (`Shift+1`–`Shift+9`, `Shift+0`): file the displayed photo into slot
    /// `index`'s folder (0-based — the user-facing number is one more).
    ///
    /// Refuses, with an honest toast, everything that has no file to move: an unconfigured
    /// slot, an archive entry, an empty deck. A [`SortMode::Move`] retires the item and
    /// advances; a [`SortMode::Copy`] leaves the deck alone, because the photo is still there.
    pub fn quick_sort_to_slot(&mut self, index: u8) {
        if self.library_can_change() {
            return self.add_to_album_slot(index, false);
        }
        let slot_number = index as usize + 1;
        let Some(slot) = self.settings.quick_sort.get(index as usize).cloned() else {
            // Only reachable from a hand-built action; `Settings::clamp` normalizes the list.
            self.show_toast(&format!("No folder set for Quick Sort {slot_number}"));
            return;
        };
        let Some(dest_dir) = slot.folder.clone() else {
            // The digit keys did nothing before this feature existed, so a press with no
            // destination has to say what it *would* have done. Naming the feature is also the
            // breadcrumb to the fix: "Quick Sort" is the Settings tab's name.
            self.show_toast(&format!("No folder set for Quick Sort {slot_number}"));
            return;
        };
        let Some(item) = self.displayed_item_for_file_action() else {
            return; // Never queue a command for a photo the user hasn't seen.
        };
        let Some(src) = self.source.path(item).map(Path::to_path_buf) else {
            self.show_toast("Can't sort this"); // archive entry — no file on disk
            return;
        };
        // A copy of one photo leaves its library as it was. The library itself isn't a photo.
        let copies_a_photo = slot.mode == SortMode::Copy && !blaze_source::is_photo_library(&src);
        if !copies_a_photo && self.keeps_photo_library(&src) {
            return;
        }

        let label = slot.display_label();
        // Already there: a no-op that must not remove the item from the deck, and must not
        // read as a failure either.
        if src.parent() == Some(dest_dir.as_path()) {
            self.show_toast(&format!("Already in “{label}”"));
            return;
        }

        // A playing video's reader holds the file open (task #79 action matrix) — stop it
        // before the worker tries to rename underneath it.
        self.drop_prepared_live();
        if self.video.as_ref().is_some_and(|v| v.item() == item) {
            // A copy keeps the item on screen: a Live Photo's still comes back.
            if self.video.as_ref().is_some_and(|v| v.is_live_photo()) {
                self.end_live_session(item);
            } else {
                self.stop_video();
            }
        }

        let job = SortJob {
            along: self.along(self.sees_all_beside(&src), &[&src]),
            batch: None,
            undo_place: self.undo_stack.reserve(),
            index: Some(item),
            src,
            dest_dir,
            mode: slot.mode,
            makes_folder: true,
            name: None,
            slot_label: label.clone(),
            seen: None,
            asked: None,
        };
        let undo_place = job.undo_place;
        // It loses its check on the way, and gets it back if it stays, or with Undo.
        match slot.mode == SortMode::Move && self.is_checked(&job.src) {
            true => _ = self.selection.check_again.insert(job.src.clone()),
            false => _ = self.selection.check_again.remove(&job.src),
        }
        if !self.quick_sort_queue().submit(SortWork::File(job)) {
            self.undo_stack.settle(undo_place, None);
            self.show_toast("Sort failed");
            return;
        }

        // The folder-with-a-down-arrow glyph carries the "filed into" sense, so the text is
        // just the destination name — an arrow in both would be saying it twice.
        self.show_toast_icon(&label, ToastIcon::Sorted);
        if slot.mode == SortMode::Move {
            // The item is leaving. Freeze any animation on the doomed photo and defer the
            // advance a beat so the pill registers first — exactly `finish_delete`'s timing,
            // deliberately, so Del and a sort key feel like the same class of operation.
            self.stop_playback();
            self.pending_delete = Some((self.now + DELETE_ADVANCE_DELAY, item));
        }
    }

    /// The worker, spawned on first use so a session that never sorts (and every headless
    /// test that only exercises the guards) starts no thread.
    pub(super) fn quick_sort_queue(&mut self) -> &mut SortQueue {
        self.quick_sort_queue.get_or_insert_with(SortQueue::new)
    }

    /// Apply every sort that finished since the last tick. Called from `tick`; a no-op when the
    /// worker was never started or nothing has completed.
    pub fn poll_quick_sort(&mut self) {
        while let Some((current, done)) = self.quick_sort_queue.as_mut().and_then(SortQueue::poll) {
            let Some(done) = self.batch_took(current, done) else {
                continue; // one of many
            };
            match done {
                SortDone::Filed(job, result) => {
                    self.finish_quick_sort(current, job, result);
                }
                SortDone::Turned(job, result, again) => self.photo_turned(job, result, again),
                SortDone::Undone {
                    index,
                    from,
                    to,
                    name,
                    mode,
                    result,
                    stayed,
                    came: _,
                    again,
                    ..
                } => {
                    self.browse_hears_of(&[from.clone(), to.clone()]);
                    // The folder that's open now may be the one it had been sorted into, or have that below it.
                    self.browse.ours = None;
                    if result == Ok(mode) {
                        self.ours_went([&to]);
                        self.take_out_paths(std::slice::from_ref(&to));
                    }
                    if let Some(mut again) = again {
                        if !current {
                            again.leave_deck();
                        }
                        self.undo_stack.push(UndoAction::Again(again));
                        self.file_failed(&match result {
                            Err(UndoError::Away) => crate::batch::couldnt_bring_back(&name),
                            _ => crate::batch::couldnt_take_back(&name),
                        });
                    } else if let Err(e) = result {
                        let why = format!("{e:?}");
                        let why = crate::console::reason(&why);
                        eprintln!(
                            "quick sort undo failed: {}: {why}",
                            crate::console::file(&from)
                        );
                        self.file_failed(&match (e, mode) {
                            (UndoError::Changed, SortMode::Copy) => {
                                "The copy has changed since, so it was kept".to_string()
                            }
                            (UndoError::OnlyOne, _) => {
                                "The original has changed since, so the copy was kept".to_string()
                            }
                            (UndoError::Changed, SortMode::Move) => {
                                "That file has changed since, so it stays there".to_string()
                            }
                            (_, SortMode::Move) => format!("Couldn't bring back {name}"),
                            (_, SortMode::Copy) => format!("Couldn't remove the copy of {name}"),
                        });
                    } else if let Some(index) = index.filter(|_| current) {
                        if mode == SortMode::Move {
                            self.restore_sorted_photo(index, &from);
                            self.has_its_check_again(&from);
                        }
                        if let (Ok(_), Some(left)) = (&result, stayed_there(stayed)) {
                            self.file_failed(&format!("Returned {name}, but {left}"));
                        } else if result == Ok(mode) {
                            self.show_toast_icon(&format!("Returned {name}"), ToastIcon::Undo);
                        } else {
                            self.file_failed(&format!(
                                "Returned {name}, but the sorted copy couldn't be removed"
                            ));
                        }
                    } else {
                        // Another folder is open, so it says where.
                        self.files_came_back(std::slice::from_ref(&from));
                        self.has_its_check_again(&from);
                        let back = crate::undo::back_in(&from);
                        match result {
                            Ok(SortMode::Copy) if mode == SortMode::Move => {
                                self.file_failed(&format!(
                                    "Returned {back}, but the sorted copy couldn't be removed"
                                ));
                            }
                            Ok(SortMode::Copy) => {
                                let said = format!("Removed the copy of {name}");
                                self.show_toast_icon(&said, ToastIcon::Undo);
                            }
                            _ => match stayed_there(stayed) {
                                Some(left) => {
                                    self.file_failed(&format!("Returned {back}, but {left}"));
                                }
                                None => {
                                    let said = format!("Returned {back}");
                                    self.show_toast_icon(&said, ToastIcon::Undo);
                                }
                            },
                        }
                    }
                }
                SortDone::Purged(..)
                | SortDone::Trashed(..)
                | SortDone::Restored { .. }
                | SortDone::Folder(..) => {} // only ever in a batch
            }
        }
        self.batch_takes_long();
        self.poll_quit();
    }

    /// A film on its way to another drive says how far it is, and that Esc stops it. `true`: one is on its way now, so no other command has anything to say.
    pub(super) fn one_file_takes_long(&mut self) -> bool {
        let now = self.now;
        let Some(queue) = &mut self.quick_sort_queue else {
            return false;
        };
        let Some((command, bytes, of)) = queue.meter.large_file() else {
            return false;
        };
        let Some(one) = queue.alone.iter_mut().find(|one| one.command == command) else {
            return false;
        };
        let since = *one.since.get_or_insert(now);
        let due = match one.said {
            None => now.saturating_duration_since(since) > super::batch::SAY_AFTER,
            Some(said) => now >= said + Duration::from_secs(1),
        };
        if due {
            one.said = Some(now);
            let words = match one.stopping {
                true => "Stopping…".to_string(),
                false => crate::batch::one_is_at(&one.to, one.mode, bytes, of),
            };
            self.show_toast(&words);
        }
        true
    }

    fn restore_sorted_photo(&mut self, index: usize, path: &Path) {
        // An immediate Undo can beat the delayed advance. Finish retiring the
        // old item before putting it back, and don't duplicate a rescanned path.
        self.flush_pending_delete();
        self.deleted.remove(path);
        if !(0..self.source.len()).any(|i| self.source.path(i) == Some(path)) {
            self.reinsert_after_restore(index, path);
        }
    }

    /// It couldn't leave its folder. The deck had let go of it, or there's another one by now.
    fn sorted_photo_stays(&mut self, current: bool, index: Option<usize>, path: &Path) {
        match index.filter(|_| current) {
            Some(index) => self.restore_sorted_photo(index, path),
            None => self.files_came_back(&[path.to_path_buf()]),
        }
        self.has_its_check_again(path);
    }

    /// A file is where it was, and was checked there.
    fn has_its_check_again(&mut self, path: &Path) {
        if !self.selection.check_again.remove(path) {
            return;
        }
        match self.index_of_path(path) {
            Some(item) => {
                let id = std::iter::once((item, super::compare::path_id(path)));
                self.selection.set(id, true);
            }
            None => {
                self.check_file(path, true);
                self.selection_looks_again();
            }
        }
        self.selection_changed();
    }

    fn finish_quick_sort(
        &mut self,
        current: bool,
        job: SortJob,
        result: Result<crate::quick_sort::SortOutcome, String>,
    ) {
        let name = crate::engine::file_name_of(&job.src.to_string_lossy());
        if result.is_err() {
            self.undo_stack.settle(job.undo_place, None);
        }
        match result {
            Ok(outcome) => {
                if outcome.mode == SortMode::Move {
                    self.ours_went([&job.src]);
                    // A Live Photo's film that somebody had opened by itself has a place in the viewer, and it isn't there any more.
                    let along: Vec<PathBuf> =
                        outcome.sidecars.iter().map(|s| s.0.clone()).collect();
                    if current {
                        self.take_out_paths(&along);
                    }
                }
                self.browse_hears_of(&[job.src.clone(), outcome.dest.clone()]);
                if outcome.sidecar_failures > 0 {
                    // The image is filed — that is the operation — but a label file left
                    // behind is exactly the silent corruption this feature must not cause,
                    // so it is said out loud rather than buried in stderr.
                    let left = match outcome.sidecar_failures {
                        1 => "a file that belongs with it".to_string(),
                        n => format!("{n} files that belong with it"),
                    };
                    self.file_failed(&format!("Sorted {name}, but {left} stayed behind"));
                }
                // A locked card or a file open elsewhere: the copy is safe, but the photo is still
                // here, so it goes back into the deck.
                let original_left = job.mode == SortMode::Move && outcome.mode == SortMode::Copy;
                if original_left {
                    self.file_failed(&format!(
                        "Copied {name} to “{}”, but the original couldn't be removed",
                        job.slot_label
                    ));
                }
                let checked = !original_left && self.selection.check_again.remove(&job.src);
                if original_left {
                    self.sorted_photo_stays(current, job.index, &job.src);
                }
                let undo = UndoAction::Sorted {
                    checked,
                    index: job.index.filter(|_| current),
                    from: job.src,
                    to: outcome.dest,
                    sidecars: outcome.sidecars,
                    files: outcome.files,
                    name,
                    mode: outcome.mode,
                };
                self.undo_stack.settle(job.undo_place, Some(undo));
            }
            // Esc. Nothing went wrong.
            Err(e) if crate::batch::is_stop(&e) => {
                let words = match job.mode {
                    SortMode::Move => format!("Stopped. {name} stays where it is"),
                    SortMode::Copy => format!("Stopped. {name} wasn\'t copied"),
                };
                self.show_toast(&words);
                if job.mode == SortMode::Move {
                    self.sorted_photo_stays(current, job.index, &job.src);
                }
            }
            Err(e) => {
                let why = crate::console::reason(&e);
                eprintln!(
                    "quick sort failed: {}: {why}",
                    crate::console::file(&job.src)
                );
                let verb = match job.mode {
                    SortMode::Move => "move",
                    SortMode::Copy => "copy",
                };
                let why = crate::quick_sort::reason(&e).map_or(String::new(), |r| format!(". {r}"));
                self.file_failed(&format!(
                    "Couldn\'t {verb} {name} to “{}”{why}",
                    job.slot_label
                ));
                // A Move already retired the item from the deck on the keypress. The file is
                // still on disk, so put it back where it was rather than leaving the user with
                // a photo that silently vanished from the deck but not from the folder.
                if job.mode == SortMode::Move {
                    self.sorted_photo_stays(current, job.index, &job.src);
                }
            }
        }
    }

    /// A bare digit, which filed a photo until 0.12. Somebody who goes through hundreds of them has to hear that nothing is filed any more. Only where there's a
    /// folder for it, and only while the digit does nothing else.
    pub(super) fn quick_sort_has_moved(&mut self, key: crate::blaze_key::BlazeKey) {
        use crate::blaze_key::BlazeKey::*;
        let digits = [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7];
        let Some(slot) = digits.iter().position(|&d| d == key) else {
            return;
        };
        let set = match self.library_can_change() {
            true => self
                .settings
                .album_slots
                .get(slot)
                .is_some_and(|a| !a.is_empty()),
            false => self
                .settings
                .quick_sort
                .get(slot)
                .is_some_and(|s| s.folder.is_some()),
        };
        // Somebody's own key for it isn't news to them.
        let action = Action::QuickSort(slot as u8);
        let ours =
            self.keymap.bindings_for(action) == crate::Keymap::defaults().bindings_for(action);
        let keys = self.shortcut_for(action);
        if set && ours && !keys.is_empty() {
            self.show_toast(&format!("Quick Sort is {keys} now"));
        } else if set && keys.is_empty() {
            // Its new key is used for something else, so it has none (Fabio, 2026-12-31).
            let n = slot + 1;
            self.show_toast(&format!(
                "Quick Sort {n} has no key. You can set one in Settings."
            ));
        }
    }

    // ── A folder's right-click menu in the Folders panel (task #286) ─────────────────────────
    // The Mac has the same four through its bridge (`key_of_place` / `set_key_of_place`).

    /// The Quick Sort Key rows for a folder on disk.
    pub fn folder_keys(&self, folder: &Path) -> Vec<crate::quick_sort::FolderKey> {
        crate::quick_sort::folder_keys(&self.settings.quick_sort, folder, |i| {
            self.shortcut_for(Action::QuickSort(i as u8))
        })
    }

    /// Give `folder` that key, or with `None` take its key away. Saved like an edit in Settings.
    pub fn set_folder_key(&mut self, folder: &Path, slot: Option<usize>) {
        let mut s = self.settings.clone();
        match slot {
            Some(slot) => s.give_folder_key(slot, folder),
            None => s.take_folder_key(folder),
        }
        if s != self.settings {
            self.apply_settings(s);
        }
    }

    pub fn copy_folder_path(&mut self, folder: &Path) {
        self.forget_other_copies();
        let text = folder.to_string_lossy().into_owned();
        let toast = Some("Copied folder path".to_string());
        let copy = contract::ClipboardPayload::Text { text, toast };
        self.effects
            .push(contract::CoreEffect::WriteClipboard(copy));
    }

    /// Show the folder in its parent, selected.
    pub fn reveal_folder(&mut self, folder: &Path) {
        let path = folder.to_path_buf();
        self.effects.push(contract::CoreEffect::RevealPath(path));
    }
}

/// What belongs to a photo and didn't come back with it, because another program has changed it since, or because there's a new one in its old place.
fn stayed_there(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 file that belongs with it stayed there".into()),
        n => Some(format!(
            "{} files that belong with it stayed there",
            crate::words::number(n)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{test_core, FakeArchive};
    use crate::quick_sort::QuickSortSlot;

    /// A folder's menu (task #286): its own key is checked, a key another folder has says whose
    /// it is, giving one moves it, and choosing the checked one takes it away.
    #[test]
    fn a_folder_menu_gives_and_takes_quick_sort_keys() {
        let mut core = test_core();
        let (mine, other) = (Path::new("/p/Mine"), Path::new("/p/Portraits"));
        configure(&mut core, 3, other, SortMode::Move);
        let rows = core.folder_keys(mine);
        let key = |i| core.shortcut_for(Action::QuickSort(i));
        let titles: Vec<_> = rows.iter().map(|r| r.title.clone()).collect();
        let mut keys: Vec<_> = (0..10).map(key).collect();
        keys[3] += " (Portraits)";
        assert_eq!(titles, keys);
        let second = key(1);
        assert!(rows.iter().all(|r| !r.on));

        core.set_folder_key(mine, Some(1));
        let rows = core.folder_keys(mine);
        assert!(rows[1].on && rows[1].title == second, "{rows:?}");
        assert_eq!(core.settings.quick_sort[1].folder.as_deref(), Some(mine));

        // Another key moves it, and it leaves what that slot did with a photo alone.
        core.settings.quick_sort[5].mode = SortMode::Copy;
        core.set_folder_key(mine, Some(5));
        assert_eq!(core.settings.quick_sort[1].folder, None);
        assert_eq!(core.settings.quick_sort[5].folder.as_deref(), Some(mine));
        assert_eq!(core.settings.quick_sort[5].mode, SortMode::Copy);

        // Taking Portraits' key gives it to this folder, and Portraits has none.
        core.set_folder_key(mine, Some(3));
        assert_eq!(core.settings.quick_sort[3].folder.as_deref(), Some(mine));
        assert!(core.folder_keys(other).iter().all(|r| !r.on));

        core.set_folder_key(mine, None);
        assert!(core.settings.quick_sort.iter().all(|s| s.folder.is_none()));
    }

    #[test]
    fn a_folder_menu_copies_and_shows_the_folder_itself() {
        let mut core = test_core();
        let folder = Path::new("/p/Holiday");
        // Text from the photo is still being read for the clipboard. It mustn't replace the folder.
        core.text_scan = Some(crate::image_text::TextScan {
            gen: core.text_gen,
            item: 0,
            frame: crate::frame_capture::FrameKey::Still,
            copy_when_done: true,
            rx: std::sync::mpsc::channel().1,
        });
        core.copy_folder_path(folder);
        assert!(!core.text_scan.as_ref().unwrap().copy_when_done);
        core.reveal_folder(folder);
        let reveal = core.effects.pop();
        assert!(matches!(reveal, Some(contract::CoreEffect::RevealPath(p)) if p == folder));
        let copy = core.effects.pop();
        assert!(matches!(
            copy,
            Some(contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text {
                text, toast
            })) if Path::new(&text) == folder && toast.as_deref() == Some("Copied folder path")
        ));
    }

    /// A throwaway directory tree, removed on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "blaze_qs_core_{tag}_{}_{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("mkdir");
            TempTree(dir)
        }
        fn write(&self, rel: &str, body: &str) -> PathBuf {
            let p = self.0.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("mkdir parent");
            }
            std::fs::write(&p, body).expect("write");
            p
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }

    /// A failed sort names the file and the folder, and says why when it knows.
    #[test]
    fn a_failed_sort_says_which_file_where_and_why() {
        use crate::quick_sort::{file_photo, perform};
        let t = TempTree::new("why");
        let a = t.write("a.jpg", "x");
        let blocked = t.write("blocked", "a file where the folder should be");
        let said = |mode, result| {
            let mut core = test_core();
            core.native_toast = true;
            core.source = Arc::new(FsSource::new(vec![a.clone()]));
            let job = SortJob {
                along: Default::default(),
                makes_folder: true,
                name: None,
                batch: None,
                undo_place: 0,
                index: Some(0),
                src: a.clone(),
                dest_dir: t.path("out"),
                mode,
                slot_label: "Keepers".into(),
                seen: None,
                asked: None,
            };
            core.finish_quick_sort(false, job, result);
            toast_of(&core).unwrap()
        };
        let (moving, copying) = (SortMode::Move, SortMode::Copy);
        assert_eq!(
            said(copying, perform(&a, &blocked, copying)),
            "Couldn't copy a.jpg to “Keepers”. That folder can't be opened."
        );
        assert_eq!(
            said(
                moving,
                file_photo(&a, &t.path("out"), moving, None, None, &Default::default())
            ),
            "Couldn't move a.jpg to “Keepers”. Another program has changed it."
        );
        assert_eq!(
            said(moving, perform(&t.path("gone.jpg"), &t.path("out"), moving)),
            "Couldn't move a.jpg to “Keepers”. It's no longer there."
        );
        assert_eq!(
            said(copying, Err("os error 5".into())),
            "Couldn't copy a.jpg to “Keepers”"
        );
    }

    /// A locked card: the copy landed but the original is still there, so the photo stays in the
    /// deck, and Undo takes back the copy.
    #[test]
    fn a_move_that_leaves_the_original_keeps_the_photo_in_the_deck() {
        let t = TempTree::new("left");
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.write(n, "x"));
        let mut core = test_core();
        core.native_toast = true;
        core.source = Arc::new(FsSource::new(vec![a.clone(), b]));
        core.playlist = Playlist::new(2, 0);
        core.root.clone_from(&t.0);
        core.mark_resolved(0);
        core.pending_delete = Some((core.now, 0)); // the keypress retired it
        let job = SortJob {
            along: Default::default(),
            makes_folder: true,
            name: None,
            batch: None,
            undo_place: 0,
            index: Some(0),
            src: a.clone(),
            dest_dir: t.path("out"),
            mode: SortMode::Move,
            slot_label: "Keepers".into(),
            seen: None,
            asked: None,
        };
        let outcome = crate::quick_sort::perform(&a, &job.dest_dir, SortMode::Copy);
        core.finish_quick_sort(true, job, outcome);

        assert_eq!(core.source.path(0), Some(a.as_path()));
        assert_eq!(core.source.len(), 2);
        assert!(toast_of(&core).is_some_and(|m| m.contains("couldn't be removed")));
        assert!(matches!(
            core.undo_stack.last(),
            Some(UndoAction::Sorted { mode: SortMode::Copy, files, .. }) if files.len() == 1
        ));
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn toast_of(core: &AppCore) -> Option<String> {
        core.toast_native.as_ref().map(|t| t.message.clone())
    }

    /// Point slot `index` at `dir` and make the core use it.
    fn configure(core: &mut AppCore, index: usize, dir: &Path, mode: SortMode) {
        core.native_toast = true;
        core.settings.quick_sort[index] = QuickSortSlot {
            folder: Some(dir.to_path_buf()),
            label: String::new(),
            mode,
        };
    }

    /// Wait for the worker to report, then apply it. Bounded so a hang fails the test rather
    /// than wedging the suite, but not tightly: a copy is flushed to disk, which can wait
    /// seconds behind the rest of the suite's writes.
    fn settle(core: &mut AppCore) {
        settle_sorts(core, 1);
    }

    fn settle_sorts(core: &mut AppCore, count: usize) {
        for _ in 0..2000 {
            core.poll_quick_sort();
            if core
                .undo_stack
                .iter()
                .filter(|a| matches!(a, UndoAction::Sorted { .. }))
                .count()
                >= count
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the quick-sort worker never reported");
    }

    fn drain_worker(core: &mut AppCore) {
        for _ in 0..4000 {
            core.poll_quick_sort();
            if !core.quick_sort_queue.as_ref().unwrap().busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("worker did not finish");
    }

    #[test]
    fn a_slow_sort_cannot_edit_a_different_folder_but_can_be_undone_there() {
        for fails in [false, true] {
            let t = TempTree::new(if fails { "old_failed" } else { "old_ok" });
            let src = t.write("src/a.jpg", "old");
            let dest = if fails {
                t.write("blocked", "file")
            } else {
                t.path("out")
            };
            let mut core = test_core();
            configure(&mut core, 0, &dest, SortMode::Move);
            core.source = Arc::new(FsSource::new(vec![src.clone()]));
            core.mark_resolved(0);
            core.quick_sort_to_slot(0);
            let other = t.write("new/b.jpg", "new");
            core.rebuild_playlist(
                Arc::new(FsSource::new(vec![other.clone()])),
                t.path("new"),
                None,
                false,
                0,
            );
            // Hold delivery until the replacement folder is installed, even on a fast disk.
            drain_worker(&mut core);
            assert_eq!(src.exists(), fails);
            assert_eq!(core.undo_stack.is_empty(), fails);
            let undisturbed = |core: &AppCore| {
                assert_eq!(core.source.len(), 1);
                assert_eq!(core.source.path(0), Some(other.as_path()));
            };
            undisturbed(&core);
            core.undo();
            drain_worker(&mut core);
            assert!(src.exists());
            undisturbed(&core);
            let said = toast_of(&core).unwrap();
            assert_eq!(
                said,
                if fails {
                    "Nothing to undo"
                } else {
                    "Returned a.jpg to “src”"
                }
            );
        }
    }

    fn asked_to_quit(core: &AppCore) -> bool {
        core.effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit)))
    }

    /// Ten photos, each already sorted from the deck's point of view.
    fn sort_ten(t: &TempTree) -> (AppCore, Vec<PathBuf>) {
        let mut core = test_core();
        core.native_toast = true;
        configure(&mut core, 0, &t.path("out"), SortMode::Move);
        let photos: Vec<_> = (0..10)
            .map(|i| t.write(&format!("src/{i}.jpg"), "pixels"))
            .collect();
        for photo in &photos {
            core.source = Arc::new(FsSource::new(vec![photo.clone()]));
            core.pending_delete = None;
            core.mark_resolved(0);
            core.quick_sort_to_slot(0);
        }
        (core, photos)
    }

    #[test]
    fn quitting_waits_for_the_files_still_being_sorted() {
        let t = TempTree::new("quit");
        let (mut core, photos) = sort_ten(&t);
        core.handle(contract::CoreEvent::MenuAction(Action::Quit));
        assert!(!asked_to_quit(&core));
        assert_eq!(
            toast_of(&core).as_deref(),
            Some("Finishing 10 files, then quitting. Quit again to stop.")
        );
        drain_worker(&mut core);
        assert!(
            asked_to_quit(&core),
            "it closes by itself once they are done"
        );
        assert!(core.may_quit());
        assert!(photos.iter().all(|p| !p.exists()));
        assert_eq!(std::fs::read_dir(t.path("out")).unwrap().count(), 10);
    }

    /// A film goes to one folder, on a drive that never gets there, and a photo to another one after it.
    fn film_on_its_way(t: &TempTree) -> (AppCore, PathBuf, PathBuf) {
        let film = t.write("src/film.slow.mp4", &"x".repeat(17 << 20));
        let photo = t.write("src/photo.jpg", "pixels");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("Films"), SortMode::Copy);
        configure(&mut core, 1, &t.path("Keep"), SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![film.clone(), photo.clone()]));
        core.mark_resolved(0);
        core.quick_sort_to_slot(0);
        let end = Instant::now() + Duration::from_secs(10);
        while (core.quick_sort_queue().meter.large_file()).is_none_or(|(_, bytes, _)| bytes == 0) {
            assert!(Instant::now() < end, "it never began");
            std::thread::sleep(Duration::from_millis(1));
        }
        (core, film, photo)
    }

    /// Esc went past a single file and quit Blaze, or did nothing at all, while 50 GB were on their way (Ember, on Windows, 2026-12-30).
    #[test]
    fn esc_stops_a_film_on_its_way() {
        let t = TempTree::new("film");
        let (mut core, film, photo) = film_on_its_way(&t);
        core.mark_resolved(1);
        core.quick_sort_to_slot(1);
        let after = |core: &mut AppCore, millis: u64| {
            core.now += Duration::from_millis(millis);
            core.poll_quick_sort();
            toast_of(core).unwrap_or_default()
        };
        let far = |words: String| {
            words.starts_with("Copying to Films: ") && words.ends_with("%. Esc stops.")
        };
        assert!(!far(after(&mut core, 0)));
        assert!(!far(after(&mut core, 300)), "most files are there by then");
        assert!(far(after(&mut core, 300)));
        core.toast_native = None;
        assert!(!far(after(&mut core, 300)));
        assert!(far(after(&mut core, 800)), "and every second from then on");
        for _ in 0..2 {
            let (key, mods) = (crate::BlazeKey::Escape, contract::Modifiers::NONE);
            let repeat = false;
            core.handle(contract::CoreEvent::KeyDown { key, mods, repeat });
            assert_eq!(toast_of(&core).as_deref(), Some("Stopping…"));
        }
        drain_worker(&mut core);
        assert!(!asked_to_quit(&core));
        assert_eq!(
            std::fs::read_dir(t.path("Films")).unwrap().count(),
            0,
            "nor half of it"
        );
        assert!(film.exists() && photo.exists() && !t.path("Keep/photo.jpg").exists());
        assert_eq!(
            toast_of(&core).as_deref(),
            Some("Stopped. photo.jpg stays where it is")
        );
        assert!((0..core.source.len()).any(|i| core.source.path(i) == Some(&photo)));
        // The next one goes as always.
        core.source = Arc::new(FsSource::new(vec![photo.clone()]));
        core.pending_delete = None;
        core.mark_resolved(0);
        core.quick_sort_to_slot(1);
        drain_worker(&mut core);
        assert!(t.path("Keep/photo.jpg").exists());
    }

    /// The same with a real second drive, whose folder is in `BLAZE_OTHER_DRIVE`, and a film of 6 GB beside the temporary folder. On the Mac a disk image will do.
    #[test]
    #[ignore = "needs a folder on another drive, and 6 GB on both"]
    fn esc_stops_a_film_on_its_way_to_another_drive() {
        let other = PathBuf::from(std::env::var("BLAZE_OTHER_DRIVE").unwrap());
        let t = TempTree::new("other_drive");
        let film = t.write("film.mp4", "");
        let piece = vec![7u8; 64 << 20];
        let mut file = std::fs::File::create(&film).unwrap();
        (0..96).for_each(|_| std::io::Write::write_all(&mut file, &piece).unwrap());
        drop(file);
        let there = other.join("Films");
        for (mode, quits) in [
            (SortMode::Copy, false),
            (SortMode::Move, false),
            (SortMode::Copy, true),
        ] {
            let mut core = test_core();
            configure(&mut core, 0, &there, mode);
            core.source = Arc::new(FsSource::new(vec![film.clone()]));
            core.mark_resolved(0);
            core.quick_sort_to_slot(0);
            let far = |c: &AppCore| toast_of(c).is_some_and(|t| t.ends_with("%. Esc stops."));
            let end = Instant::now() + Duration::from_secs(20);
            while !far(&core) {
                assert!(Instant::now() < end, "{:?}", toast_of(&core));
                core.now = Instant::now();
                core.poll_quick_sort();
                std::thread::sleep(Duration::from_millis(5));
            }
            let half = std::fs::read_dir(&there).unwrap().count();
            let (said, began) = (toast_of(&core).unwrap(), Instant::now());
            if quits {
                core.finish_file_work_for_exit(Duration::from_millis(50));
            } else {
                assert!(core.esc_stops_files());
                drain_worker(&mut core);
            }
            eprintln!(
                "{mode:?}: {said:?}, then {:?} after {:?}",
                toast_of(&core),
                began.elapsed()
            );
            assert_eq!(half, 1, "it was in the middle of it");
            assert_eq!(std::fs::read_dir(&there).unwrap().count(), 0);
            assert_eq!(std::fs::metadata(&film).unwrap().len(), 96 * (64 << 20));
        }
    }

    /// "Quit again to stop." It ended in the middle, and what was there of the film stayed, as a file of the full size.
    #[test]
    fn quitting_twice_leaves_no_half_film() {
        let t = TempTree::new("half");
        let (mut core, film, _) = film_on_its_way(&t);
        assert_eq!(
            std::fs::read_dir(t.path("Films")).unwrap().count(),
            1,
            "half of it"
        );
        core.finish_file_work_for_exit(Duration::from_millis(20));
        assert_eq!(std::fs::read_dir(t.path("Films")).unwrap().count(), 0);
        assert!(film.exists());
    }

    /// Opening something while the last files are being sorted means Blaze is still wanted.
    #[test]
    fn opening_something_while_quitting_keeps_it_open() {
        let t = TempTree::new("quit_stay");
        let (mut core, photos) = sort_ten(&t);
        core.handle(contract::CoreEvent::MenuAction(Action::Quit));
        // The way a drop, the picker and a second launch all come in.
        let photo = t.write("other/new.jpg", "pixels");
        core.open_plan(
            blaze_core::open::Source::Explicit(vec![photo]),
            blaze_core::open::Cursor::First,
        );
        drain_worker(&mut core);
        assert!(!asked_to_quit(&core));
        assert!(photos.iter().all(|p| !p.exists()), "the files still land");
    }

    #[test]
    fn quitting_twice_leaves_the_rest_where_they_are() {
        let t = TempTree::new("quit_twice");
        let (mut core, photos) = sort_ten(&t);
        core.handle(contract::CoreEvent::MenuAction(Action::Quit));
        core.handle(contract::CoreEvent::MenuAction(Action::Quit));
        assert!(asked_to_quit(&core));
        core.finish_file_work_for_exit(Duration::from_secs(10));
        // Every photo is in exactly one of the two folders, with nothing half done.
        let kept = photos.iter().filter(|p| p.exists()).count();
        let moved = std::fs::read_dir(t.path("out")).map_or(0, Iterator::count);
        assert_eq!(kept + moved, 10);
        for photo in photos {
            let sorted = t.path("out").join(photo.file_name().unwrap());
            assert!(photo.exists() != sorted.exists(), "{}", photo.display());
        }
    }

    #[test]
    fn undo_finishes_on_disk_without_inserting_into_a_reopened_folder() {
        let t = TempTree::new("undo_reopen");
        let src = t.write("src/a.jpg", "pixels");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Move);
        core.root = t.path("src");
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);
        core.quick_sort_to_slot(0);
        core.flush_pending_delete();
        settle(&mut core);
        core.undo();
        assert!(core.quick_sort_queue.as_ref().unwrap().busy());
        for folder in ["new", "src"] {
            let other = t.write(&format!("{folder}/b.jpg"), "other");
            core.rebuild_playlist(
                Arc::new(FsSource::new(vec![other])),
                t.path(folder),
                None,
                false,
                0,
            );
        }
        drain_worker(&mut core);
        assert_eq!(std::fs::read(&src).unwrap(), b"pixels");
        assert_eq!(core.source.len(), 1);
        assert_eq!(core.source.path(0), Some(t.path("src/b.jpg").as_path()));
    }

    #[test]
    fn a_sort_keeps_an_idle_host_polling_until_delivery() {
        let t = TempTree::new("poll");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![t.write("src/a.jpg", "pixels")]));
        core.mark_resolved(0);
        assert!(!core.work_pending());
        core.quick_sort_to_slot(0);
        assert!(core.work_pending());
        settle(&mut core);
        assert!(!core.work_pending());
    }

    fn press_with(core: &mut AppCore, key: BlazeKey, shift: bool) {
        let mods = contract::Modifiers {
            shift,
            ..contract::Modifiers::NONE
        };
        core.handle(contract::CoreEvent::KeyDown {
            key,
            mods,
            repeat: false,
        });
        core.handle(contract::CoreEvent::KeyUp { key });
    }

    /// Somebody types "2026" for a name while the photo has the keys. Nothing is filed, and whoever sorted with the bare digits hears which keys it is now.
    #[test]
    fn a_bare_digit_files_nothing_and_says_which_keys_do() {
        let t = TempTree::new("bare");
        let a = t.write("src/a.jpg", "a");
        let mut core = test_core();
        configure(&mut core, 1, &t.path("out"), SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![a.clone()]));
        core.mark_resolved(0);
        let said = |core: &mut AppCore| core.toast_native.take().map(|t| t.message);
        // Three has no folder, and 9 is Fit.
        for key in [BlazeKey::Digit3, BlazeKey::Digit9] {
            press_with(&mut core, key, false);
            let said = said(&mut core).unwrap_or_default();
            assert!(!said.contains("Quick Sort"), "{said}");
        }
        press_with(&mut core, BlazeKey::Digit2, false);
        let keys = core.shortcut_for(Action::QuickSort(1));
        assert_eq!(said(&mut core), Some(format!("Quick Sort is {keys} now")));
        assert!(core.quick_sort_queue.is_none() && a.exists());
        press_with(&mut core, BlazeKey::Digit2, true);
        settle(&mut core);
        assert!(t.path("out/a.jpg").exists());
        // Their own key for the slot isn't news to them.
        let f3 = crate::KeyChord::parse("F3").unwrap();
        core.keymap.set_slot(Action::QuickSort(1), 0, f3);
        said(&mut core);
        press_with(&mut core, BlazeKey::Digit2, false);
        assert!(!said(&mut core).unwrap_or_default().contains("Quick Sort"));
        // The slot's new key is somebody's own for something else, so it has none.
        core.keymap.reset_to_defaults();
        let new = core.keymap.bindings_for(Action::QuickSort(1)).to_vec();
        core.keymap.set_slot(Action::MuteLiveAudio, 1, new[0]);
        assert!(core.keymap.bindings_for(Action::QuickSort(1)).is_empty());
        said(&mut core);
        press_with(&mut core, BlazeKey::Digit2, false);
        let now = said(&mut core).unwrap_or_default();
        assert!(now.starts_with("Quick Sort 2 has no key."), "{now}");
        core.keymap.reset_to_defaults();
        // And a bare digit that does something else says nothing.
        let own = crate::KeyChord::parse("2").unwrap();
        core.keymap.set_slot(Action::MuteLiveAudio, 1, own);
        said(&mut core);
        press_with(&mut core, BlazeKey::Digit2, false);
        assert!(!said(&mut core).unwrap_or_default().contains("Quick Sort"));
    }

    #[test]
    fn rapid_sort_keys_cannot_file_the_next_photo_before_it_appears() {
        let t = TempTree::new("rapid");
        let a = t.write("src/a.jpg", "a");
        let b = t.write("src/b.jpg", "b");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("first"), SortMode::Move);
        configure(&mut core, 1, &t.path("second"), SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![a, b.clone()]));
        core.mark_resolved(0);

        let press = |core: &mut AppCore, key| press_with(core, key, true);
        press(&mut core, BlazeKey::Digit1);
        press(&mut core, BlazeKey::Digit1);
        settle(&mut core);
        assert!(t.path("first/a.jpg").exists());
        assert_eq!(core.source.len(), 2, "keep the scheduled advance");
        assert!(b.exists());

        // The advance reuses index 0 for B. A is still on screen while B decodes.
        core.flush_pending_delete();
        assert_eq!(core.source.path(0), Some(b.as_path()));
        assert_eq!(core.displayed_item, Some(0));
        assert_eq!(core.presented_epoch, None);
        core.handle(contract::CoreEvent::MenuAction(Action::QuickSort(0)));
        assert!(core.pending_delete.is_none(), "no move before presentation");

        // No timeout to wait out. The next key can sort B as soon as it appears.
        core.mark_resolved(0);
        press(&mut core, BlazeKey::Digit2);
        settle_sorts(&mut core, 2);
        assert!(t.path("second/b.jpg").exists());
        assert!(!t.path("first/b.jpg").exists());
    }

    #[test]
    fn a_copy_waits_for_the_new_deck_even_after_the_advance_delay() {
        let t = TempTree::new("pending_copy");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![t.path("a.jpg"), t.write("b.jpg", "b")]));
        core.mark_resolved(0);
        core.pending_delete = Some((core.now, 0));
        core.flush_pending_delete();

        core.quick_sort_to_slot(0);
        assert!(core.quick_sort_queue.is_none(), "no job while decoding");
        core.mark_resolved(0);
        core.redraw_pending = true;
        core.quick_sort_to_slot(0);
        assert!(
            core.quick_sort_queue.is_none(),
            "no job after a dropped draw"
        );
        core.draw();
        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert!(t.path("out/b.jpg").exists());
    }

    #[test]
    fn sorting_uses_the_visible_photo_while_another_is_loading() {
        let t = TempTree::new("held");
        let a = t.write("a.jpg", "a");
        let b = t.write("b.jpg", "b");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![a, b]));
        core.mark_resolved(0);
        core.target_item = Some(1);
        core.epoch += 1; // a resize also leaves the displayed photo in place
        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert!(t.path("out/a.jpg").exists());
        assert!(!t.path("out/b.jpg").exists());
    }

    #[test]
    fn the_synchronous_launch_image_is_sortable_before_prefetch_catches_up() {
        let t = TempTree::new("launch");
        let src = t.write("first.ppm", "P3\n1 1\n255\n255 0 0\n");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![src, t.path("second.jpg")]));
        core.playlist = Playlist::new(2, 0);
        core.initial_image();
        core.displayed_item = core.playlist.current();
        assert!(core.current.is_some());
        assert_eq!(core.presented_epoch, None);

        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert!(t.path("out/first.ppm").exists());
    }

    /// The **menu route** (task #136): File ▸ Quick Sort and the photo context menu carry the
    /// stable Action id (`quick_sort_6`) on each row, which the host hands straight to
    /// `Action::from_id` → `CoreEvent::MenuAction`. This pins that a menu-invoked sort is the
    /// *same operation* as the keypress, right down to the slot it picks — an off-by-one
    /// between the row's 1-based name and the action's 0-based payload would silently file
    /// photos into the neighbouring folder, which is the worst possible failure here.
    #[test]
    fn a_menu_row_files_into_the_slot_its_id_names() {
        let t = TempTree::new("menu");
        let src = t.write("src/a.jpg", "pixels");
        let dest = t.path("out");
        let mut core = test_core();
        // Slot 6 for the user, index 5 for the code.
        configure(&mut core, 5, &dest, SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        let action = crate::action::Action::from_id("quick_sort_6").expect("the menu row's id");
        assert_eq!(
            action,
            crate::action::Action::QuickSort(5),
            "the 1-based row name maps to the 0-based slot index"
        );
        core.handle(contract::CoreEvent::MenuAction(action));

        settle(&mut core);
        assert!(
            dest.join("a.jpg").exists(),
            "the menu route files into slot 6's folder, not a neighbour's"
        );
    }

    #[test]
    fn an_unconfigured_slot_says_so_and_does_nothing() {
        let mut core = test_core();
        core.native_toast = true;
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("/p/a.jpg")]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(2); // 0-based → the user's "Quick Sort 3"

        assert_eq!(
            toast_of(&core).as_deref(),
            Some("No folder set for Quick Sort 3"),
            "names the slot the way the user counts it"
        );
        assert!(core.pending_delete.is_none(), "nothing was retired");
        assert!(
            core.quick_sort_queue.is_none(),
            "and no worker thread was spawned"
        );
    }

    #[test]
    fn an_archive_entry_cannot_be_sorted() {
        let t = TempTree::new("archive");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Move);
        core.source = Arc::new(FakeArchive {
            names: vec!["a/photo.jpg".to_string()],
            container: std::env::temp_dir().join("deck.zip"),
        });
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);

        assert_eq!(toast_of(&core).as_deref(), Some("Can't sort this"));
        assert!(core.pending_delete.is_none(), "nothing was retired");
    }

    #[test]
    fn sorting_into_the_photos_own_folder_is_a_no_op() {
        let t = TempTree::new("noop");
        let src = t.write("src/a.jpg", "pixels");
        let mut core = test_core();
        configure(&mut core, 0, &t.path("src"), SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);

        assert_eq!(toast_of(&core).as_deref(), Some("Already in “src”"));
        assert!(
            core.pending_delete.is_none(),
            "an already-there photo must not leave the deck"
        );
        assert!(src.exists());
    }

    #[test]
    fn a_move_retires_the_item_immediately_and_files_it_off_thread() {
        let t = TempTree::new("move");
        let src = t.write("src/a.jpg", "pixels");
        let dest = t.path("out");
        let mut core = test_core();
        configure(&mut core, 0, &dest, SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone(), t.path("src/b.jpg")]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);

        // The keypress half is synchronous and does no I/O: the item is already retiring.
        assert_eq!(
            core.pending_delete.map(|(_, item)| item),
            Some(0),
            "the advance is scheduled on the keypress, not on the I/O"
        );
        assert_eq!(
            toast_of(&core).as_deref(),
            Some("out"),
            "the pill names the destination"
        );

        settle(&mut core);
        assert!(!src.exists(), "the file left the source folder");
        assert_eq!(
            std::fs::read_to_string(dest.join("a.jpg")).expect("read"),
            "pixels"
        );
    }

    #[test]
    fn a_copy_leaves_the_deck_alone() {
        let t = TempTree::new("copy");
        let src = t.write("src/a.jpg", "pixels");
        let dest = t.path("out");
        let mut core = test_core();
        configure(&mut core, 0, &dest, SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);

        assert!(
            core.pending_delete.is_none(),
            "a copy does not retire the item — the photo is still on screen"
        );
        settle(&mut core);
        assert!(src.exists(), "the original stayed put");
        assert!(dest.join("a.jpg").exists());
    }

    #[test]
    fn a_completed_move_can_be_undone_file_and_deck() {
        let t = TempTree::new("undo");
        let src = t.write("src/a.jpg", "pixels");
        t.write("src/a.txt", "label"); // a sidecar must come back too
        let dest = t.path("out");
        let mut core = test_core();
        configure(&mut core, 0, &dest, SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert!(!src.exists());

        core.undo();
        assert!(
            core.work_pending(),
            "Undo returns before the worker result is applied"
        );
        drain_worker(&mut core);
        assert_eq!(
            core.source.len(),
            1,
            "no duplicate before the advance delay"
        );
        assert_eq!(
            std::fs::read_to_string(&src).expect("restored"),
            "pixels",
            "the image came home"
        );
        assert_eq!(
            std::fs::read_to_string(t.path("src/a.txt")).expect("restored"),
            "label",
            "and so did its label file"
        );
        assert!(
            !dest.join("a.jpg").exists(),
            "nothing left at the destination"
        );
    }

    /// A slow one isn't in the list yet, and Undo would take back what came before it (#253).
    #[test]
    fn undo_waits_for_a_sort_thats_still_at_work() {
        let t = TempTree::new("undoslow");
        let files = ["src/a.jpg", "src/b.jpg"].map(|f| t.write(f, "pixels"));
        let dest = t.path("out");
        let mut core = test_core();
        configure(&mut core, 0, &dest, SortMode::Copy);
        core.source = Arc::new(FsSource::new(files.to_vec()));
        core.mark_resolved(0);
        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert_eq!(core.undo_stack.len(), 1);
        core.mark_resolved(1);
        core.quick_sort_to_slot(0);
        core.undo(); // nobody has looked at the worker's answer yet
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        assert_eq!(said.as_deref(), Some("Still working on the last command"));
        assert_eq!(core.undo_stack.len(), 1);
        drain_worker(&mut core);
        core.undo();
        drain_worker(&mut core);
        assert!(dest.join("a.jpg").exists() && !dest.join("b.jpg").exists());
    }

    /// Undo twice in a row: the photo is still on its way back when it's to be turned back.
    #[test]
    fn a_saved_rotation_waits_for_the_photo_to_come_back() {
        let t = TempTree::new("undotwice");
        let src = t.path("src/a.jpg");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, include_bytes!("../../tests/fixtures/orient6.jpg")).unwrap();
        let was = crate::file_stamp::FileStamp::of(&src);
        let saved = crate::save_rotation::set_orientation(&src, 1).unwrap();
        let mut core = test_core();
        configure(&mut core, 0, &t.path("out"), SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.undo_stack.push(crate::undo::UndoAction::SaveRotation {
            path: src.clone(),
            prev: 6,
            was,
            saved,
        });
        core.mark_resolved(0);
        core.quick_sort_to_slot(0);
        settle(&mut core);
        assert_eq!(core.undo_stack.len(), 2);
        core.undo();
        core.undo();
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        assert_eq!(said.as_deref(), Some("Still working on the last command"));
        assert_eq!(core.undo_stack.len(), 1, "it can still be turned back");
        drain_worker(&mut core);
        core.undo();
        drain_worker(&mut core);
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        assert_eq!(
            (said.as_deref(), src.exists()),
            (Some("Rotation undone"), true)
        );
    }

    #[test]
    fn undoing_a_copy_removes_the_copy_rather_than_moving_it_back() {
        let t = TempTree::new("undocopy");
        let src = t.write("src/a.jpg", "pixels");
        let dest = t.path("out");
        let mut core = test_core();
        configure(&mut core, 0, &dest, SortMode::Copy);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);
        settle(&mut core);

        core.undo();
        drain_worker(&mut core);
        assert!(src.exists(), "the original was never ours to move");
        assert!(!dest.join("a.jpg").exists(), "the copy we made is gone");
    }

    #[test]
    fn a_failed_move_puts_the_item_back_in_the_deck() {
        let t = TempTree::new("fail");
        // A *file* stands where the destination folder would go, so `create_dir_all` fails.
        let blocker = t.write("blocked", "not a folder");
        let src = t.write("src/a.jpg", "pixels");
        let mut core = test_core();
        configure(&mut core, 0, &blocker, SortMode::Move);
        core.source = Arc::new(FsSource::new(vec![src.clone()]));
        core.mark_resolved(0);

        core.quick_sort_to_slot(0);
        assert!(core.pending_delete.is_some(), "optimistically retired");

        // Drain until the failure lands (no undo entry is ever pushed for a failure).
        for _ in 0..200 {
            core.poll_quick_sort();
            if core.pending_delete.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(src.exists(), "the user's file never moved");
        assert!(
            core.undo_stack.is_empty(),
            "a failure records nothing to undo"
        );
        assert!(
            (0..core.source.len()).any(|i| core.source.path(i) == Some(src.as_path())),
            "and the photo is back in the deck"
        );
    }
}
