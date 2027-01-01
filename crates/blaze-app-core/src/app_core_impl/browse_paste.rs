//! Copy and Paste for files and folders in Browse (task #360), as in Finder and Explorer: what's copied here can be pasted there, and the other
//! way round. The core says which files and what happens to them. The host has the clipboard, and nobody reads that before somebody pastes.

use super::*;
use crate::browse::Place;
use crate::quick_sort::SortMode;

impl AppCore {
    /// The selected files and folders, for Paste. `cut`: Explorer's Cut, so that Paste moves them. Until then nothing happens to them.
    pub fn browse_copy_picked(&mut self, cut: bool) {
        if !self.browse.rows_match() {
            return; // nobody has seen yet what's selected now
        }
        let files = self.browse_picked();
        if files.is_empty() {
            let some = self.browse_view().selected > 0;
            return self.show_toast(match some {
                true => "What's in an archive or a library can't be copied from here yet",
                false => crate::command_target::NOTHING_SELECTED,
            });
        }
        self.copy_files(files, cut);
    }

    /// Put these on the clipboard.
    pub(super) fn copy_files(&mut self, files: Vec<PathBuf>, cut: bool) {
        // Pasted in File Explorer, what was cut leaves its folder. Nothing leaves a photo library by way of Blaze.
        if cut && !Self::may_be_moved_away(&files) {
            return self.show_toast(crate::delete::IN_PHOTO_LIBRARY);
        }
        let what = match &files[..] {
            [one] => crate::browse_picks::short(&crate::fs_tree::display_name(one)),
            all => crate::batch::count(all.len(), all.iter().all(|f| crate::batch::is_picture(f))),
        };
        // A folder has no ending, so it would pass for a picture.
        let folders = files.iter().any(|f| self.is_listed_folder(f));
        let what = match folders && files.len() > 1 {
            true => crate::batch::count(files.len(), false),
            false => what,
        };
        // Whoever pastes them, here or elsewhere, knows a folder by the slash at its end.
        let marked = |f: PathBuf| match self.is_listed_folder(&f) {
            true => f.join(""),
            false => f,
        };
        let files: Vec<PathBuf> = files.into_iter().map(marked).collect();
        self.browse.copied = files.clone();
        // What belongs to them is decided now. The viewer and the list can show something else by the time they're pasted.
        let these: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
        self.browse.copied_along = self.along(self.sees_all_files(), &these);
        self.forget_other_copies();
        let toast = format!("{} {what}", if cut { "Cut" } else { "Copied" });
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Files { files, cut, toast },
        ));
    }

    /// Somebody wants to paste. The host has the files, and brings them to [`browse_paste`](Self::browse_paste).
    pub(super) fn browse_wants_paste(&mut self, moving: bool) {
        self.effects
            .push(contract::CoreEffect::PasteFiles { moving });
    }

    /// The clipboard's files go into the listed folder. A folder has a slash at its end. `moving`: they were cut, or somebody wants them to
    /// leave where they are (Option-Command-V). A copy into the folder they're in is a second one beside the first.
    ///
    /// Whether they're what Blaze itself has copied is told by the paths, for a host that can't tell.
    pub fn browse_paste(&mut self, files: Vec<PathBuf>, moving: bool) -> bool {
        self.browse_paste_from(files, moving, true)
    }

    /// `ours`: nobody has put anything on the clipboard since Blaze did. Another program can have copied the very same files after that, and then it's about exactly
    /// those (Armin, 2026-12-30).
    pub fn browse_paste_from(&mut self, files: Vec<PathBuf>, moving: bool, ours: bool) -> bool {
        if self.dialog_open || self.quitting() {
            return false;
        }
        let Place::Folder(folder) = self.browse.place.clone() else {
            self.show_toast("Go to a folder to paste files there");
            return false;
        };
        self.paste_into(folder, files, moving, ours)
    }

    /// The rest of a paste, into the folder it was asked in, whichever is listed now: files on another computer come when it
    /// has said which of them are folders, and the window doesn't wait for that (Rowan, 2026-12-31). Not Blaze's own copy.
    pub fn browse_paste_to(&mut self, folder: PathBuf, files: Vec<PathBuf>, moving: bool) -> bool {
        if self.dialog_open || self.quitting() {
            return false;
        }
        self.paste_into(folder, files, moving, false)
    }

    fn paste_into(
        &mut self,
        folder: PathBuf,
        files: Vec<PathBuf>,
        moving: bool,
        ours: bool,
    ) -> bool {
        // Some hosts bring them without the slash at a folder's end.
        let plain = |files: &[PathBuf]| -> Vec<PathBuf> {
            files.iter().map(|f| f.components().collect()).collect()
        };
        let ours = ours && plain(&files) == plain(&self.browse.copied);
        let (mut files, mut folders) = self.sort_out_folders(files);
        let library = |p: &PathBuf| blaze_source::photo_library_of(p).is_some();
        if self.is_in_the_archive(&folder) {
            self.show_toast("What's in an archive can't be changed.");
            return false;
        }
        if blaze_source::photo_library_of(&folder).is_some() {
            self.show_toast("What's in a photo library can't be changed.");
            return false;
        }
        files.retain(|f| !library(f));
        folders.retain(|f| !library(f) && !folder.starts_with(f));
        if files.is_empty() && folders.is_empty() {
            self.show_toast("There are no files to paste here");
            return false;
        }
        let mode = match moving {
            true => SortMode::Move,
            false => SortMode::Copy,
        };
        let before = self.selection.batches.len();
        self.selection.twins = true;
        self.selection.exact = Some(!ours || self.browse.copied_along.exactly);
        self.selection.along = ours.then(|| self.browse.copied_along.clone());
        self.sort_all(files, folders, folder, mode);
        (self.selection.twins, self.selection.exact) = (false, None);
        self.selection.along = None;
        self.selection.batches.len() > before
    }
}

#[cfg(test)]
#[path = "browse_paste_tests.rs"]
mod tests;
