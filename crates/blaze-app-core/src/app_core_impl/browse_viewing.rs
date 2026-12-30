//! The files that somebody views together, as a place in Browse of its own (the owner, 2026-12-29: "that sounds perfect"). After View with
//! several of them, the sidebar has a section "Viewing" at its top with "6 Files", and Browse lists just those. Back leads to the folder as it
//! was left, with the same rows selected. The files stay where they are, and nothing about it is written to the disk.
//!
//! It's the viewer's own deck, so it lasts as long as that is open.

use super::*;
use crate::browse::Place;
use crate::words::number;

/// The row in the sidebar.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Viewing {
    /// "6 Files".
    pub name: String,
    /// Browse is in it.
    pub here: bool,
    /// From how many folders they are. With one, a column that names it says nothing.
    pub folders: usize,
    /// "6 files from 2 folders", or "6 files from Holiday".
    pub says: String,
    /// Where Back and the row's x lead: the folder that somebody was in before.
    pub from: Option<String>,
}

impl AppCore {
    /// What's being viewed together. `None`: the viewer has a folder open, an archive or an album.
    pub fn browse_viewing(&self) -> Option<Viewing> {
        let files = self.viewed_files()?;
        let (folders, first) = self.folders_of_deck();
        let (word, words) = match files {
            1 => ("File", "file"),
            _ => ("Files", "files"),
        };
        let place = match folders {
            1 => crate::fs_tree::display_name(&first),
            n => format!("{} folders", number(n)),
        };
        let from = self.browse.viewed_from.as_ref();
        let from = from.and_then(|stop| match &stop.place {
            Place::Folder(folder) => Some(crate::fs_tree::display_name(folder)),
            Place::Checked => Some("Checked".into()),
            Place::Deck => None,
        });
        Some(Viewing {
            name: format!("{} {word}", number(files)),
            here: self.browse.place == Place::Deck,
            folders,
            says: format!("{} {words} from {place}", number(files)),
            from,
        })
    }

    /// How many files on disk somebody has opened together. The last one that's left is still that.
    fn viewed_files(&self) -> Option<usize> {
        let on_disk = self.scan_root.is_none() && self.source.path(0).is_some();
        let files = self.source.len();
        let some = files > 1 || files == 1 && self.browse.viewed_from.is_some();
        let plain = self.source.container().is_none() && !self.source.remote();
        (on_disk && plain && some).then_some(files)
    }

    /// How many folders the open files are in, and the first of those. Counted once for each deck.
    fn folders_of_deck(&self) -> (usize, PathBuf) {
        let mut known = self.browse.deck_folders.borrow_mut();
        if let Some((deck, folders, first)) = &*known {
            if *deck == self.content_gen {
                return (*folders, first.clone());
            }
        }
        let paths = (0..self.source.len()).filter_map(|i| self.source.path(i)?.parent());
        let first = self.source.path(0).and_then(Path::parent);
        let first = first.map(Path::to_path_buf).unwrap_or_default();
        let folders = paths.collect::<HashSet<_>>().len();
        *known = Some((self.content_gen, folders, first.clone()));
        (folders, first)
    }

    /// Open these together. Browse goes along, and Back leads here again.
    pub(super) fn view_together(&mut self, files: Vec<PathBuf>) {
        if self.browse.place != Place::Deck {
            self.browse.viewed_from = Some(self.browse.stop());
        }
        self.browse.viewed = true;
        self.open_paths(files, None);
    }

    /// The viewer has another deck. Whether Browse went to it because somebody had asked for that.
    pub(super) fn browse_goes_to_viewed(&mut self) -> bool {
        if self.viewed_files().is_none() {
            // They may still be on their way.
            self.browse.viewed_from.take_if(|_| !self.browse.viewed);
            return false;
        }
        if !std::mem::take(&mut self.browse.viewed) {
            return false;
        }
        if self.browse.place != Place::Deck {
            self.browse.leave_a_trail();
        }
        self.browse.go(Default::default());
        self.browse.strayed = false;
        true
    }

    /// The row's x: back to the folder somebody was in before, for Browse and the viewer. The photo on screen stays if it's in there.
    pub fn browse_close_viewing(&mut self) {
        if self.viewed_files().is_none() {
            return;
        }
        let photo = self.displayed_item.and_then(|i| self.source.path(i));
        let photo = photo.map(Path::to_path_buf);
        let from = self.browse.viewed_from.take();
        let folder = match from.as_ref().map(|stop| &stop.place) {
            Some(Place::Folder(folder)) => Some(folder.clone()),
            _ => photo.as_ref().and_then(|p| Some(p.parent()?.to_path_buf())),
        };
        let Some(folder) = folder else {
            return;
        };
        let stays = photo.filter(|p| p.parent() == Some(&folder));
        if self.browse.place == Place::Deck {
            let place = Place::Folder(folder.clone());
            let back = self.browse.back.last().is_some_and(|s| s.place == place);
            if back {
                self.browse.back.pop();
            }
            self.browse.forward.clear();
            self.step_in_browse(from.unwrap_or(crate::browse::Stop {
                place,
                ..Default::default()
            }));
        }
        self.open_paths(vec![stays.unwrap_or(folder)], None);
    }
}

#[cfg(test)]
#[path = "browse_viewing_tests.rs"]
mod tests;
