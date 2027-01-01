//! Files put into a folder from Browse (task #360): dragged onto a row, a folder in the sidebar or the list itself, from Browse or from
//! another program. As in Finder and Explorer, what's on the same drive is moved, and what comes from another one is copied. The person can
//! ask for either with a key. Undo takes it back, like every command here.

use super::*;
use crate::quick_sort::{Along, SortMode};
use crate::readers::Place as Drive;

/// What somebody wants done with the files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Put {
    /// Whatever is usual: moved on the same drive, copied from another.
    Usual,
    Move,
    Copy,
}

impl AppCore {
    /// What dropping these there would do, and `None` when that's nothing. For the sign at the pointer, so it's asked with every move
    /// of the mouse, and goes by the paths alone: no drive is asked.
    pub fn browse_put_does(&self, files: &[PathBuf], folder: &Path, how: Put) -> Option<SortMode> {
        let library = |p: &Path| blaze_source::photo_library_of(p).is_some();
        if self.dialog_open || self.quitting() || !folder.is_absolute() || library(folder) {
            return None;
        }
        if self.is_in_the_archive(folder) || files.iter().any(|f| self.is_only_in_the_archive(f)) {
            return None;
        }
        // Not into where it is already, and no folder into itself.
        let moves = |f: &PathBuf| f.parent() != Some(folder) && !folder.starts_with(f);
        if !files.iter().any(|f| !library(f) && moves(f)) {
            return None;
        }
        Some(match how {
            Put::Move => SortMode::Move,
            Put::Copy => SortMode::Copy,
            Put::Usual => {
                let there = Drive::of(folder);
                match files.iter().all(|f| Drive::of(f) == there) {
                    true => SortMode::Move,
                    false => SortMode::Copy,
                }
            }
        })
    }

    /// Whether whoever takes these files out of Blaze may move them: Finder or File Explorer after a drag, or after Cut and a paste there. Not when one of them
    /// is in a photo library, whose app would lose track of it. Then they're only copied, as Blaze itself moves nothing out of one (task #256). It goes by the
    /// paths alone, as a drag asks when it begins: no drive is asked, so a link into a library isn't seen here.
    pub fn may_be_moved_away<P: AsRef<Path>>(files: &[P]) -> bool {
        let library = |f: &P| blaze_source::photo_library_of(f.as_ref()).is_some();
        !files.iter().any(library)
    }

    /// The same with files from another program, such as Finder or Explorer: exactly those.
    pub fn browse_put_from_outside(
        &mut self,
        files: Vec<PathBuf>,
        folder: &Path,
        how: Put,
    ) -> bool {
        self.selection.along = Some(Along::only(&files));
        let begun = self.browse_put(files, folder, how);
        self.selection.along = None;
        begun
    }

    /// Put these files, which somebody has dragged from here, into this folder. Whether that has begun. What can't be done is said in a message.
    pub fn browse_put(&mut self, files: Vec<PathBuf>, folder: &Path, how: Put) -> bool {
        let Some(mode) = self.browse_put_does(&files, folder, how) else {
            return false;
        };
        let (files, mut folders) = self.sort_out_folders(files);
        folders.retain(|f| !folder.starts_with(f));
        let before = self.selection.batches.len();
        self.sort_all(files, folders, folder.to_path_buf(), mode);
        self.selection.batches.len() > before
    }

    /// Which of these are files, and which are folders. Those that Browse lists are known, and another program says so with a slash at the
    /// end. No drive is asked.
    pub(super) fn sort_out_folders(&self, all: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let listed = self.listed_folders();
        let marked = |p: &Path| p.to_string_lossy().ends_with(std::path::is_separator);
        let is_folder = |p: &PathBuf| listed.contains(p) || marked(p);
        let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = all.into_iter().partition(is_folder);
        (
            files,
            folders.iter().map(|f| f.components().collect()).collect(),
        )
    }

    pub(super) fn is_listed_folder(&self, path: &PathBuf) -> bool {
        self.listed_folders().contains(path)
    }

    fn listed_folders(&self) -> HashSet<PathBuf> {
        let listing = self.browse_rows().and_then(|r| r.listing());
        let folders = listing.into_iter().flat_map(|l| l.folders.iter());
        folders
            .filter_map(|f| f.on_disk().map(Path::to_path_buf))
            .collect()
    }
}

#[cfg(test)]
#[path = "browse_put_tests.rs"]
mod tests;
