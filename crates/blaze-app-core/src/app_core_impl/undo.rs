//! **Undo** — the `AppCore` half of [`crate::undo`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `undo.rs` owns the undo stack; this file holds the `impl AppCore` methods that pop it and
//! put a restored item back where it belonged in the deck.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::file_stamp::FileStamp;
use crate::quick_sort::SortWork;

impl AppCore {
    /// **Undo** (`Ctrl+Z` / Edit menu) the last reversible edit. Today that's a saved rotation:
    /// restore the file's previous EXIF Orientation and refresh the caches like the save did. On
    /// an I/O failure the file is untouched, so the entry is pushed back for a retry.
    pub fn undo(&mut self) {
        let sorting = self.quick_sort_queue.as_ref().is_some_and(|q| q.busy());
        let sorting = sorting && self.undo_stack.newest_is_at_work();
        if self.batch_running() || self.library_change_due() || sorting {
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
            let (photos, checked, show, entries) = match *action {
                UndoAction::Batch {
                    photos,
                    checked,
                    show,
                    entries,
                    ..
                } => (photos, checked, show, entries),
                one => (false, Default::default(), Default::default(), vec![one]),
            };
            return self.undo_batch(photos, checked, show, entries, true);
        }
        match action {
            UndoAction::SaveRotation {
                path,
                prev,
                was,
                saved,
            } => {
                if FileStamp::changed(&path, saved) {
                    self.show_toast("That photo has changed since, so it was left alone");
                    return;
                }
                match crate::save_rotation::set_orientation(&path, prev) {
                    Ok(now) => {
                        // An earlier save of the same photo finds the file it left, back again.
                        for earlier in self.undo_stack.iter_mut() {
                            match earlier {
                                UndoAction::SaveRotation { path: p, saved, .. }
                                    if *p == path && *saved == was =>
                                {
                                    *saved = now;
                                }
                                _ => {}
                            }
                        }
                        // Re-resolve the photo's *current* index by path — an intervening delete
                        // may have reshaped the deck since the save — to drop its stale cached
                        // decode so it re-reads the reverted orientation.
                        let idx = self.index_of_path(&path);
                        if let Some(idx) = idx {
                            self.rotations.remove(&idx);
                            self.meta_cache.remove(&idx);
                            self.forget_details(idx); // EXIF Orientation reverted on disk
                            self.failed.remove(&idx);
                            self.failed_reason.remove(&idx);
                            self.preview_resident.remove(&idx);
                            self.upgrade_done.remove(&idx);
                        }
                        // The reverted orientation rewrote the file's pixels → content change,
                        // REGARDLESS of whether the photo is on screen (item-6 spec Part B): the
                        // ring retains Originals across geometry changes now, so a navigated-away
                        // neighbour's resident Original would otherwise keep the stale
                        // orientation. (The pre-item-6 code only invalidated when displayed — a
                        // latent hole that retention would have promoted to a visible bug.) The
                        // purge + re-prefetch run for any in-deck photo; the synchronous reload
                        // stays displayed-only.
                        if idx.is_some() {
                            self.invalidate_content();
                            if idx == self.displayed_item {
                                self.stop_playback();
                                self.load_current_sync();
                            }
                            self.target_item = self.playlist.current();
                            self.request_prefetch();
                        }
                        let said = match idx {
                            Some(_) => "Rotation undone".to_string(),
                            // Nobody sees it turn back.
                            None => {
                                self.browse_hears_of(std::slice::from_ref(&path));
                                let name = crate::engine::file_name_of(&path.to_string_lossy());
                                format!("Rotation of {name} undone")
                            }
                        };
                        self.show_toast_icon(&said, ToastIcon::Undo);
                    }
                    Err(e) => {
                        eprintln!("undo rotation failed: {}: {e}", crate::console::file(&path));
                        self.show_toast("Undo failed");
                        // A transient I/O error leaves the file unchanged, so keep the entry for a
                        // retry. But a *vanished* file (e.g. permanently deleted after the
                        // rotation) is unrecoverable — drop it rather than jam the stack.
                        if path.exists() {
                            self.undo_stack.push(UndoAction::SaveRotation {
                                path,
                                prev,
                                was,
                                saved,
                            });
                        }
                    }
                }
            }
            // Another folder is open. This one's drive may be asleep or gone by now, so it's asked on the worker.
            elsewhere @ UndoAction::Deletion { index: None, .. } => {
                self.undo_batch(
                    false,
                    Default::default(),
                    Default::default(),
                    vec![elsewhere],
                    false,
                );
            }
            // Undo a delete: restore the file from the Recycle Bin and re-insert it into the
            // playlist at its old position, navigating to it so the "Restored …" toast lands on
            // the recovered photo.
            UndoAction::Deletion {
                index,
                path,
                name,
                handle,
                movie,
            } => match crate::delete::restore(handle.clone()) {
                Ok(()) => {
                    if let Some(Err(e)) = movie.map(crate::delete::restore) {
                        let why = crate::console::reason(&e);
                        eprintln!("undo delete: a Live Photo's movie stayed in the bin: {why}");
                    }
                    self.trash_sounds(true);
                    self.photo_restored(index.unwrap_or(0), &path, &name);
                }
                Err(e) => {
                    let why = crate::console::reason(&e);
                    eprintln!("undo delete failed: {}: {why}", crate::console::file(&path));
                    if !crate::undo::folder_is_there(&path) {
                        self.show_toast(&crate::batch::couldnt_bring_back(&name));
                        let again = UndoAction::Deletion {
                            index,
                            path,
                            name,
                            handle,
                            movie,
                        };
                        self.undo_stack.push(UndoAction::Again(Box::new(again)));
                        return;
                    }
                    // A collision (a file already occupies the original path) is the usual
                    // failure; either way the file stays recoverable in the Recycle Bin, so the
                    // entry is spent and we just report it.
                    self.show_toast("Couldn't restore");
                }
            },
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
            } => {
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
                entries,
                ..
            } => self.undo_batch(photos, checked, show, entries, false),
            UndoAction::Renames {
                units, made, again, ..
            } => self.undo_renames(units, made, again),
            UndoAction::Again(_) => unreachable!("it's been taken out"),
            one @ UndoAction::Folder(_) => {
                self.undo_batch(
                    false,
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

    /// A deleted photo is back on disk: put it back in the deck, at `index`.
    /// Finder has emptied the Trash for Blaze. Undo is about what was done before that and can still be undone.
    pub fn trash_was_emptied(&mut self) {
        self.undo_stack.trash_is_empty();
        self.show_toast_icon("Trash emptied", ToastIcon::Delete);
    }

    pub(super) fn photo_restored(&mut self, index: usize, path: &Path, name: &str) {
        self.call_off_movie_of(path);
        // Undone at once, the photo is still on its way out of the deck. Let it leave first, or
        // it would be listed twice.
        self.flush_pending_delete();
        if self.index_of_path(path).is_none() {
            self.reinsert_after_restore(index, path);
        }
        self.show_toast_icon(&format!("Restored {name}"), ToastIcon::Undo);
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
            facing()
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
        assert_eq!(facing(), third);
        core.rotations.clear();
        core.undo();
        assert_eq!(facing(), second);
        core.undo();
        assert_eq!(facing(), first);

        turn(&mut core);
        let other = [FIXTURE, b"another photo"].concat();
        std::fs::write(&photo, &other).unwrap();
        core.undo();
        assert_eq!(std::fs::read(&photo).unwrap(), other);
        assert!(core.undo_stack.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
