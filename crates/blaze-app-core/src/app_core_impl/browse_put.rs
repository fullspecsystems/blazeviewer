//! Files put into a folder from Browse (task #360): dragged onto a row, a folder in the sidebar or the list itself, from Browse or from
//! another program. As in Finder and Explorer, what's on the same drive is moved, and what comes from another one is copied. The person can
//! ask for either with a key. Undo takes it back, like every command here.

use super::*;
use crate::quick_sort::SortMode;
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

    /// Put these files into this folder. Whether that has begun. What can't be done is said in a message.
    pub fn browse_put(&mut self, files: Vec<PathBuf>, folder: &Path, how: Put) -> bool {
        let Some(mode) = self.browse_put_does(&files, folder, how) else {
            return false;
        };
        // Folders come later. Those that Browse lists are known to be some.
        let folders = self.listed_folders();
        let files: Vec<PathBuf> = files.into_iter().filter(|f| !folders.contains(f)).collect();
        if files.is_empty() {
            self.show_toast("Only files can be moved or copied");
            return false;
        }
        let before = self.selection.batches.len();
        self.sort_files(files, folder.to_path_buf(), mode);
        self.selection.batches.len() > before
    }

    fn listed_folders(&self) -> HashSet<PathBuf> {
        let listing = self.browse_rows().and_then(|r| r.listing());
        let folders = listing.into_iter().flat_map(|l| l.folders.iter());
        folders.map(|f| f.path.clone()).collect()
    }
}

#[cfg(test)]
#[path = "browse_put_tests.rs"]
mod tests;
