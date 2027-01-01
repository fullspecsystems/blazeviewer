//! **Save rotation** — the `AppCore` half of [`crate::save_rotation`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `save_rotation.rs` writes the EXIF Orientation (or a sidecar); this file holds the
//! `impl AppCore` methods that decide whether the displayed item can be saved and invoke it.
//!
//! ⚠ Per-image `rotations` stay RAM-only until the user explicitly chooses Save — that
//! boundary is the privacy guarantee, not an implementation detail.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::file_stamp::FileStamp;
use crate::quick_sort::{Again, NotTurned, OnScreen, SortWork, Turn, TurnJob, Turned};

impl AppCore {
    /// Whether **Save Rotation** is available for the displayed photo: it has a pending in-RAM
    /// rotation *and* its source is a writable-orientation file (JPEG on disk, not an archive
    /// entry). Drives the Edit-menu item's enabled state (`apply_menu_state`).
    pub fn can_save_rotation(&self) -> bool {
        let Some(item) = self.displayed_item_for_file_action() else {
            return false;
        };
        let rotated = self.unsaved_rotation(item) != Rotation::default();
        if self.source.remote() {
            return rotated && self.can_turn_in_library(item);
        }
        rotated
            && self.source.path(item).is_some_and(|p| {
                crate::save_rotation::is_orientation_writable(p)
                    && blaze_source::photo_library_of(p).is_none()
            })
    }

    /// **Save Rotation** (`Ctrl+S` / Edit menu): bake the displayed photo's pending in-RAM
    /// rotation into its file's EXIF Orientation, then drop the RAM override + caches and re-read
    /// from disk so the pixels are re-oriented from the file (else a later re-decode would
    /// double-rotate). Records an undo entry. A deliberate, user-initiated write to the user's own
    /// file — never the passive view path (privacy #2). The EXIF write is platform-neutral
    /// `std::fs` (`crate::save_rotation`), so this is a pure core arm.
    pub fn save_rotation(&mut self) {
        let Some(item) = self.displayed_item_for_file_action() else {
            return;
        };
        let rot = self.unsaved_rotation(item);
        if rot == Rotation::default() {
            let saving = self
                .saving_rotation_until()
                .is_some_and(|until| self.now < until)
                || self.selection.turning.is_some();
            self.show_toast(match saving {
                true => library_change::SAVING_ROTATION,
                false => "No rotation to save",
            });
            return;
        }
        if self.source.remote() {
            return self.turn_in_library(item, rot);
        }
        let Some(path) = self.source.path(item).map(Path::to_path_buf) else {
            // Archive entry — no file on disk to write back to.
            self.show_toast("Can't save rotation here");
            return;
        };
        if self.keeps_photo_library(&path) {
            return;
        }
        // Videos never persist a rotation (task #79 action matrix): footage can rotate
        // mid-clip, so there is no single correct value to write. The in-memory display
        // rotation stays available (and stays live during playback).
        match crate::video::item_kind(self.source.as_ref(), item) {
            crate::video::LibraryItemKind::Video(_) => {
                self.show_toast("Can't save rotation for video");
                return;
            }
            // A door is a place, not a picture — there is no orientation to write.
            crate::video::LibraryItemKind::Archive(_) => {
                self.show_toast("Can't save rotation for an archive");
                return;
            }
            // A track's cover belongs to the file's tags, not to an orientation tag.
            crate::video::LibraryItemKind::Audio(_) => {
                self.show_toast("Can't save rotation for audio");
                return;
            }
            crate::video::LibraryItemKind::Text(_) => {
                self.show_toast("Can't save rotation for a text file");
                return;
            }
            // Refused above, like everything in one.
            crate::video::LibraryItemKind::PhotoLibrary => return,
            // Exhaustive so a new kind states its own answer: what follows assumes a
            // rotatable image file on disk.
            crate::video::LibraryItemKind::Image => {}
        }
        if !crate::save_rotation::is_orientation_writable(&path) {
            self.show_toast("Save rotation: JPEG only");
            return;
        }
        // Written and read again on the queue's thread: it's the whole file, twice, and its drive may be slow or gone (the owner, 2026-12-30). What's on screen stays
        // turned as it is until then.
        let undo_place = self.undo_stack.reserve();
        self.selection.turning = Some((path.clone(), rot));
        let job = TurnJob {
            on_screen: self.photo_on_screen(item),
            path,
            how: Turn::By(rot),
            undo_place,
        };
        if !self.quick_sort_queue().submit(SortWork::Turn(job)) {
            self.selection.turning = None;
            self.undo_stack.settle(undo_place, None);
            self.show_toast("Save failed");
        }
    }

    /// For reading it again on a thread, with the size it has here.
    fn photo_on_screen(&self, item: usize) -> Option<OnScreen> {
        let pdf = blaze_decode::pdf::is_pdf(self.source.name(item));
        (self.displayed_item == Some(item) && !pdf).then(|| OnScreen {
            source: Arc::clone(&self.source),
            item,
            fit: self.decode_fit(),
        })
    }

    /// Undo: the file gets its old orientation back.
    pub(super) fn turn_back(
        &mut self,
        path: PathBuf,
        to: u8,
        was: Option<FileStamp>,
        saved: Option<FileStamp>,
    ) {
        let item = self.index_of_path(&path);
        let job = TurnJob {
            on_screen: item.and_then(|i| self.photo_on_screen(i)),
            path,
            how: Turn::Back { to, was, saved },
            undo_place: self.undo_stack.reserve(),
        };
        let place = job.undo_place;
        if !self.quick_sort_queue().submit(SortWork::Turn(job)) {
            self.undo_stack.settle(place, None);
            self.show_toast("Undo failed");
        }
    }

    /// The file has its rotation, or its old one back, or it couldn't be written.
    pub(super) fn photo_turned(
        &mut self,
        job: TurnJob,
        result: Result<Turned, NotTurned>,
        again: Option<Box<Again>>,
    ) {
        let TurnJob { path, how, .. } = job;
        // The deck may have changed since.
        let item = self.index_of_path(&path);
        if matches!(how, Turn::By(_)) {
            self.selection.turning = None;
        }
        let turned = match result {
            Ok(turned) => turned,
            Err(e) => return self.photo_not_turned(path, how, job.undo_place, item, e),
        };
        let undo = match how {
            Turn::By(_) => Some(UndoAction::SaveRotation {
                path: path.clone(),
                prev: turned.before,
                was: turned.was,
                saved: turned.now,
            }),
            Turn::Back { .. } => {
                // An earlier save of the same photo finds the file it left, back again.
                for earlier in self.undo_stack.iter_mut() {
                    earlier.restamp(&path, turned.was, turned.now);
                }
                None
            }
        };
        self.undo_stack.settle(job.undo_place, undo);
        if let Some(item) = item {
            // It's in the file now, so what's turned here is only what somebody has turned since.
            let left = match how {
                Turn::By(rot) => {
                    let now = self.rotations.get(&item).copied().unwrap_or_default();
                    now.without(rot)
                }
                Turn::Back { .. } => Rotation::default(),
            };
            match left == Rotation::default() {
                true => _ = self.rotations.remove(&item),
                false => _ = self.rotations.insert(item, left),
            }
            self.meta_cache.remove(&item);
            self.forget_details(item); // the file's EXIF (Orientation) just changed
            self.failed.remove(&item);
            self.failed_reason.remove(&item);
            self.preview_resident.remove(&item);
            self.upgrade_done.remove(&item);
            // Always, and not only for the photo on screen: a neighbour's full picture stays in the ring, and it would keep the old orientation.
            self.invalidate_content();
            if self.displayed_item == Some(item) {
                // Motion on screen shows the old orientation: stop it before the reload.
                self.stop_playback();
                if let Some(again) = again {
                    self.show_decoded(item, *again);
                }
            }
            self.target_item = self.playlist.current();
            self.request_prefetch();
        } else {
            self.browse_hears_of(std::slice::from_ref(&path)); // nobody sees it turn
        }
        match how {
            Turn::By(_) => self.show_toast_icon("Saved rotation", ToastIcon::Save),
            Turn::Back { .. } => {
                let said = match item {
                    Some(_) => "Rotation undone".to_string(),
                    None => {
                        let name = crate::engine::file_name_of(&path.to_string_lossy());
                        format!("Rotation of {name} undone")
                    }
                };
                self.show_toast_icon(&said, ToastIcon::Undo);
            }
        }
    }

    fn photo_not_turned(
        &mut self,
        path: PathBuf,
        how: Turn,
        undo_place: u64,
        item: Option<usize>,
        e: NotTurned,
    ) {
        let (why, there) = match e {
            NotTurned::Changed => {
                self.undo_stack.settle(undo_place, None);
                return self.show_toast("That photo has changed since, so it was left alone");
            }
            NotTurned::Failed { why, there } => (why, there),
        };
        let file = crate::console::file(&path);
        match how {
            Turn::By(_) => {
                eprintln!("save rotation failed: {file}: {why}");
                self.undo_stack.settle(undo_place, None);
                if why.to_string().starts_with(crate::delete::IN_PHOTO_LIBRARY) {
                    self.show_toast(crate::delete::IN_PHOTO_LIBRARY); // by way of a link
                } else if why.kind() == std::io::ErrorKind::InvalidData {
                    self.show_toast("Can't save rotation: this photo's metadata couldn't be read");
                } else if let Some(item) = item {
                    self.say_why_it_wont_play(item, "Save failed", "Save failed");
                } else {
                    self.show_toast("Save failed");
                }
            }
            Turn::Back { to, was, saved } => {
                eprintln!("undo rotation failed: {file}: {why}");
                // It can be tried again, unless the file is gone: then it would only be in the way.
                let again = there.then_some(UndoAction::SaveRotation {
                    path,
                    prev: to,
                    was,
                    saved,
                });
                self.undo_stack.settle(undo_place, again);
                self.show_toast("Undo failed");
            }
        }
    }
}
