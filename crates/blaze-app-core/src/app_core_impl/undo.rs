//! **Undo** — the `AppCore` half of [`crate::undo`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `undo.rs` owns the undo stack; this file holds the `impl AppCore` methods that pop it and
//! put a restored item back where it belonged in the deck.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::quick_sort::SortWork;

impl AppCore {
    /// **Undo** (`Ctrl+Z` / Edit menu) the last reversible edit. Today that's a saved rotation:
    /// restore the file's previous EXIF Orientation and refresh the caches like the save did. On
    /// an I/O failure the file is untouched, so the entry is pushed back for a retry.
    pub fn undo(&mut self) {
        let sorting = self.quick_sort_queue.as_ref().is_some_and(|q| q.busy());
        let sorting = sorting && self.undo_stack.newest_is_at_work();
        // On Windows somebody first looks whether there's a Recycle Bin, and Undo in that moment took back the command before it (Armin, 2026-12-31).
        let looking = self.selection.question.is_some();
        if self.batch_running() || self.library_change_due() || sorting || looking {
            // Its own undo doesn't exist yet, and undoing something older instead would surprise.
            self.show_toast("Still working on the last command");
            return;
        }
        // A photo that's still on its way back can't be turned back yet. Several sorts can be undone in a row.
        let returning = self.quick_sort_queue.as_ref().is_some_and(|q| q.busy());
        let turned = matches!(
            self.undo_stack.last(),
            Some(UndoAction::SaveRotation { .. })
        );
        if returning && turned {
            self.show_toast("Still working on the last command");
            return;
        }
        let Some(action) = self.undo_stack.pop() else {
            self.show_toast("Nothing to undo");
            return;
        };
        if let UndoAction::Again(action) = action {
            let (photos, checked, show, rows, entries) = match *action {
                UndoAction::Batch {
                    photos,
                    checked,
                    show,
                    rows,
                    entries,
                    ..
                } => (photos, checked, show, rows, entries),
                one => (
                    false,
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    vec![one],
                ),
            };
            return self.undo_batch(photos, checked, show, rows, entries, true);
        }
        match action {
            UndoAction::SaveRotation {
                path,
                prev,
                was,
                saved,
            } => self.turn_back(path, prev, was, saved),
            // Undo a delete: the file comes back from the Trash and into the deck at its old place, where it's shown. Its drive may be asleep or gone by now, so
            // that's done on the queue's thread, whichever folder is open.
            deleted @ UndoAction::Deletion { .. } => {
                let checked = match &deleted {
                    UndoAction::Deletion {
                        path,
                        checked: true,
                        ..
                    } => [path.clone()].into(),
                    _ => Default::default(),
                };
                // Undone at once, the photo is still on its way out of the deck. It leaves first, or nobody would put it back.
                self.flush_pending_delete();
                let one = vec![deleted];
                let (show, rows) = Default::default();
                self.undo_batch(false, checked, show, rows, one, false);
                if let Some(b) = self.selection.batches.last_mut() {
                    b.one = true; // it's called by its name
                }
            }
            // Undo a Quick Sort: return the file (and its sidecars) and put it back in the
            // deck — or, for a Copy, take back the copy we made. See `UndoAction::Sorted`.
            UndoAction::Sorted {
                index,
                from,
                to,
                sidecars,
                files,
                name,
                mode,
                checked,
            } => {
                if checked {
                    self.selection.check_again.insert(from.clone());
                }
                let undo = SortWork::Undo {
                    index,
                    from,
                    to,
                    sidecars,
                    files,
                    name,
                    mode,
                    batch: None,
                };
                if !self.quick_sort_queue().submit(undo) {
                    self.show_toast("Couldn't undo the sort");
                }
            }
            UndoAction::Batch {
                photos,
                checked,
                show,
                rows,
                entries,
                ..
            } => self.undo_batch(photos, checked, show, rows, entries, false),
            UndoAction::Renames {
                units,
                made,
                again,
                are,
                ..
            } => self.undo_renames(units, made, again, are),
            UndoAction::Again(_) => unreachable!("it's been taken out"),
            one @ UndoAction::Folder(_) => {
                self.undo_batch(
                    false,
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    vec![one],
                    false,
                );
            }
            UndoAction::Deselected { place, ids, words } => self.select_again(place, ids, &words),
            UndoAction::LibraryDelete(photos) => {
                let what = if photos == 1 { "it" } else { "them" };
                self.show_toast(&format!(
                    "Blaze can't undo this. Recover {what} in Photos, under Recently Deleted."
                ));
            }
            UndoAction::Library {
                library,
                title,
                change,
                album,
                photos,
                again,
                wake,
            } => {
                let place = self.undo_stack.reserve();
                self.ask_library(library, change, album, photos, None, wake);
                if let Some(asked) = self.library_changes.last_mut() {
                    asked.undoing = Some(crate::library_view::Undoing {
                        place,
                        title,
                        again,
                    });
                }
            }
        }
    }

    /// These files are in their folder again, or never left it, and the deck has been another one since. The viewer
    /// doesn't go to them. If they belong to what's open, it's read again, and so is the folder that Browse lists.
    pub(super) fn files_came_back(&mut self, paths: &[PathBuf]) {
        self.browse_hears_of(paths);
        let root = self.scan_root.as_deref();
        let in_deck = |path: &PathBuf| match root {
            Some(root) if self.recursive => path.starts_with(root),
            Some(root) => path.parent() == Some(root),
            None => false, // an archive, a library, or files somebody has picked
        };
        if paths.iter().any(in_deck) {
            self.rescan_current_folder();
        }
    }

    /// Restore a just-undeleted file to the playlist: rebuild the `FsSource` from the current
    /// paths with `path` re-inserted at `index` (its position when deleted, clamped to the current
    /// length), and navigate to it. A same-deck rebuild — the root is unchanged — so any *other*
    /// pending Deletion undo entries survive.
    pub(super) fn reinsert_after_restore(&mut self, index: usize, path: &Path) {
        self.reinsert(vec![(index, path.to_path_buf())], Some(path));
    }

    /// Put files back into the deck, each where it was, and go to `show`. Without that, the photo on
    /// screen stays.
    pub(super) fn reinsert(&mut self, mut files: Vec<(usize, PathBuf)>, show: Option<&Path>) {
        let here = self.playlist.current().and_then(|i| self.source.path(i));
        let show = show.or(here).map(Path::to_path_buf);
        let mut paths: Vec<PathBuf> = (0..self.source.len())
            .filter_map(|i| self.source.path(i).map(Path::to_path_buf))
            .collect();
        let known: std::collections::HashSet<_> = paths.iter().cloned().collect();
        files.retain(|(_, path)| !known.contains(path));
        let ids = files.iter().map(|(_, path)| super::compare::path_id(path));
        self.selection.come_back(ids);
        // In the order they had, so each finds the ones before it back in place.
        files.sort();
        let first = self.source.disc_titles().len();
        for (index, path) in files {
            // A folder still loading must list it again, or its next batch would shift the deck.
            self.deleted.remove(&path);
            let at = index.clamp(first, paths.len() + first);
            paths.insert(at - first, path);
        }
        let start = show.and_then(|show| paths.iter().position(|p| *p == show));
        let start = start.map_or(0, |i| i + first);
        let src: Arc<dyn ItemSource> =
            Arc::new(FsSource::with_discs_of(self.source.as_ref(), paths));
        let root = self.root.clone();
        let scan_root = self.scan_root.clone();
        let recursive = self.recursive;
        self.install_playlist(src, root, scan_root, recursive, start, false);
        self.deck_reordered = self.scanning;
    }

    /// The current playlist index of the photo at `path`, if it's still in the deck. Undo entries
    /// are keyed by stable path (see [`crate::undo`]); this re-resolves the transient index they
    /// need at apply time, since a rebuild between record and undo reassigns indices.
    pub(super) fn index_of_path(&self, path: &Path) -> Option<usize> {
        (0..self.source.len()).find(|&i| self.source.path(i) == Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/orient6.jpg");

    /// Two saves of one photo undo in turn, and a photo put there by another program is never
    /// given the old one's orientation.
    #[test]
    fn undoing_a_saved_rotation_only_touches_the_photo_it_saved() {
        let dir = std::env::temp_dir().join(format!("blaze_undo_rot_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("a.jpg");
        let facing = || blaze_decode::exif_orientation(&std::fs::read(&photo).unwrap());
        let mut core = test_core();
        core.native_toast = true;
        core.source = Arc::new(FsSource::new(vec![photo.clone()]));
        core.displayed_item = Some(0);
        let turn = |core: &mut AppCore| {
            core.rotations.insert(0, Rotation::R90);
            core.mark_resolved(0);
            core.save_rotation();
            finish(core);
            facing()
        };
        let undo = |core: &mut AppCore| {
            core.undo();
            finish(core);
        };

        std::fs::write(&photo, FIXTURE).unwrap();
        let first = facing();
        let second = turn(&mut core);
        let third = turn(&mut core);
        assert!(first != second && second != third);
        // After a delete the photo that left is still on screen while this one loads.
        core.rotations.insert(0, Rotation::R90);
        core.current = None;
        core.presented_epoch = None;
        assert!(!core.can_save_rotation());
        core.save_rotation();
        assert!(!core.quick_sort_queue().busy());
        assert_eq!(facing(), third);
        core.rotations.clear();
        undo(&mut core);
        assert_eq!(facing(), second);
        undo(&mut core);
        assert_eq!(facing(), first);

        turn(&mut core);
        let other = [FIXTURE, b"another photo"].concat();
        std::fs::write(&photo, &other).unwrap();
        undo(&mut core);
        assert_eq!(std::fs::read(&photo).unwrap(), other);
        assert!(core.undo_stack.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn finish(core: &mut AppCore) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while core.quick_sort_queue().busy() {
            assert!(std::time::Instant::now() < end, "it never came back");
            core.poll_quick_sort();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The file is written on a thread. Saving twice doesn't turn it twice, and what somebody turns meanwhile is still there to be saved.
    #[test]
    fn a_photo_can_be_turned_while_its_file_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.jpg");
        std::fs::write(&photo, FIXTURE).unwrap();
        let facing = || blaze_decode::exif_orientation(&std::fs::read(&photo).unwrap());
        let mut core = test_core();
        core.native_toast = true;
        core.source = Arc::new(FsSource::new(vec![photo.clone()]));
        core.playlist = Playlist::new(1, 0);
        core.mark_resolved(0);
        let said = |core: &AppCore| core.toast_native.as_ref().map(|t| t.message.clone());
        core.rotations.insert(0, Rotation::R90);
        core.save_rotation();
        assert!(!core.can_save_rotation(), "it's being saved");
        core.save_rotation();
        assert_eq!(
            said(&core).as_deref(),
            Some(library_change::SAVING_ROTATION)
        );
        core.rotations.insert(0, Rotation::R180); // once more
        assert!(core.can_save_rotation());
        finish(&mut core);
        assert_eq!(facing(), 6, "from 1, one quarter on");
        assert_eq!(core.rotations.get(&0), Some(&Rotation::R90));
        assert!(core.can_save_rotation());
        core.save_rotation();
        finish(&mut core);
        assert_eq!((facing(), core.rotations.get(&0)), (3, None));
        core.undo();
        finish(&mut core);
        core.undo();
        finish(&mut core);
        assert_eq!(facing(), 1);
    }
}
