//! Whole folders on their way somewhere (task #360): what a command with folders in it starts with, and what the viewer, the checks, Browse and
//! the trees do once a folder is gone, or there again. Another name or another place is `folder_was_renamed`'s (`rename.rs`).

use super::*;
use crate::browse::Place;
use crate::folder_work::is_needed;

pub(super) const OPEN_IN_THERE: &str =
    "Something in that folder is open. Go to another folder first.";

impl AppCore {
    /// Why this folder can't be moved, deleted or renamed. `None`: it can. No drive is asked.
    pub(super) fn folder_stays(&self, folder: &Path) -> Option<String> {
        if blaze_source::photo_library_of(folder).is_some() {
            return Some("What's in a photo library can't be changed.".into());
        }
        if is_needed(folder) {
            let name = crate::fs_tree::display_name(folder);
            return Some(format!("“{name}” is a folder that this computer needs."));
        }
        // An archive, a PDF or a disc is read by its path again and again.
        let disc = self.scan_root.as_deref();
        let disc = disc.filter(|_| self.disc_title_count() > 0);
        let packed = self.disk_container().or(disc);
        let inside = packed.is_some_and(|p| p.starts_with(folder));
        inside.then(|| OPEN_IN_THERE.into())
    }

    /// A film that's read holds its folder on Windows, so it's let go of before anything happens to that.
    pub(super) fn let_go_of(&mut self, folder: &Path) {
        let playing = self.video.as_ref().map(|v| v.item());
        let film = playing.and_then(|i| self.source.path(i));
        if film.is_some_and(|p| p.starts_with(folder)) {
            self.drop_prepared_live();
            self.stop_video();
        }
    }

    /// The checked files in that folder. If it's gone, so are their checks, and an Undo needs to know them.
    pub(super) fn checked_below(&mut self, folder: &Path) -> Vec<PathBuf> {
        let here = (0..self.source.len()).filter(|&i| self.is_selected(i));
        let here = here.filter_map(|i| self.source.path(i));
        let here: Vec<_> = here.filter(|p| p.starts_with(folder)).collect();
        let mut all: Vec<PathBuf> = here.into_iter().map(Path::to_path_buf).collect();
        all.extend(self.selection.take_below(folder));
        all
    }

    /// The folder isn't there any more, and nor is what was in it.
    pub(super) fn folder_is_gone(&mut self, folder: &Path) {
        let inside = |i: &usize| self.source.path(*i).is_some_and(|p| p.starts_with(folder));
        let items: HashSet<usize> = (0..self.source.len()).filter(inside).collect();
        if !items.is_empty() {
            self.flush_pending_delete();
            self.stop_playback();
            self.take_out(items);
        }
        let above = |root: &PathBuf| folder.starts_with(root);
        if self.scanning && self.scan_root.as_ref().is_some_and(above) {
            self.rescan_current_folder(); // what was found so far has the folder in it
        }
        self.trees_lose(folder);
        self.browse.open.retain(|f| !f.starts_with(folder));
        self.browse_hears_of(&[folder.to_path_buf()]);
        let within = matches!(&self.browse.place, Place::Folder(f) if f.starts_with(folder));
        if let Some(parent) = folder.parent().filter(|_| within) {
            self.browse_to(parent.to_path_buf());
        }
        self.emit_panels_changed();
    }

    /// The folder is there, again or for the first time. The viewer may have been in it, or have everything below another one.
    pub(super) fn folder_is_there(&mut self, folder: &Path, checked: &HashSet<PathBuf>) {
        let mine =
            |root: &PathBuf| root.starts_with(folder) || self.recursive && folder.starts_with(root);
        // One folder is open, or several are viewed together and it's one of them, or in one, or has one in it.
        let several = self.scan_root.is_none() && self.browse.together.iter().any(mine);
        if self.scan_root.as_ref().is_some_and(mine) || several {
            self.rescan_current_folder();
        }
        if self.browse.is_nested() {
            // As when somebody comes to them. While it was gone nobody could have it open.
            let back = self.browse.together.iter();
            let back: Vec<PathBuf> = back.filter(|f| f.starts_with(folder)).cloned().collect();
            self.browse.open.extend(back);
        }
        let checked = checked.iter().filter(|p| p.starts_with(folder));
        for path in checked {
            self.check_file(path, true);
        }
        self.browse_hears_of(&[folder.to_path_buf()]);
        self.emit_panels_changed();
    }
}

#[cfg(test)]
#[path = "folders_tests.rs"]
pub(super) mod tests;
