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

/// Where the viewer's files are from.
#[derive(Clone)]
pub(crate) struct DeckFrom {
    /// For which deck that was, and how much of it.
    deck: (u64, usize),
    /// How many folders they're in, and the first of those.
    folders: usize,
    first: PathBuf,
    /// How many of them somebody has chosen themselves, among the folders.
    chosen_files: usize,
}

impl AppCore {
    /// What's being viewed together. `None`: the viewer has a folder open, an archive or an album.
    pub fn browse_viewing(&self) -> Option<Viewing> {
        let files = self.viewed_files()?;
        let from = self.deck_from();
        let count = |n: usize, what: &str| match n {
            1 => format!("1 {what}"),
            n => format!("{} {what}s", number(n)),
        };
        // Without those that aren't there any more, as far as the list has seen.
        let chosen = self.browse.together.len();
        let chosen = chosen
            .saturating_sub(self.browse.nested_gone)
            .max(chosen.min(1));
        let (name, place) = match (chosen, from.chosen_files) {
            (0, _) => (
                count(files, "File"),
                match from.folders {
                    1 => crate::fs_tree::display_name(&from.first),
                    n => count(n, "folder"),
                },
            ),
            (n, 0) => (count(n, "Folder"), count(n, "folder")),
            (n, _) => (count(n, "Item"), count(n, "item")),
        };
        let back = self.browse.viewed_from.as_ref();
        let back = back.and_then(|stop| match &stop.place {
            Place::Folder(folder) => Some(crate::fs_tree::display_name(folder)),
            Place::Packed(folder) => Some(crate::packed_folder::shown_name(folder)),
            Place::Checked => Some("Checked".into()),
            Place::Deck => None,
        });
        Some(Viewing {
            name,
            here: self.browse.place == Place::Deck,
            // Nested in their folders, no file needs a column that says which one.
            folders: if self.browse.is_nested() {
                1
            } else {
                from.folders
            },
            says: format!("{} from {place}", count(files, "file")),
            from: back,
        })
    }

    /// How many files on disk somebody has opened together. The last one that's left is still that.
    fn viewed_files(&self) -> Option<usize> {
        let on_disk = self.scan_root.is_none() && self.source.path(0).is_some();
        let files = self.source.len();
        let chosen = !self.browse.together.is_empty() || self.browse.viewed_from.is_some();
        let some = files > 1 || files == 1 && chosen;
        let plain = self.source.container().is_none() && !self.source.remote();
        (on_disk && plain && some).then_some(files)
    }

    /// Looked up once for each deck, and again when more of it has come.
    fn deck_from(&self) -> DeckFrom {
        let mut known = self.browse.deck_from.borrow_mut();
        let deck = (self.content_gen, self.source.len());
        if let Some(from) = known.as_ref().filter(|from| from.deck == deck) {
            return from.clone();
        }
        let paths = || (0..self.source.len()).filter_map(|i| self.source.path(i));
        let chosen: HashSet<&Path> = self.browse.together.iter().map(PathBuf::as_path).collect();
        let first = paths().next().and_then(Path::parent);
        let from = DeckFrom {
            deck,
            folders: paths()
                .filter_map(Path::parent)
                .collect::<HashSet<_>>()
                .len(),
            first: first.map(Path::to_path_buf).unwrap_or_default(),
            chosen_files: match chosen.is_empty() {
                true => 0,
                false => paths().filter(|p| chosen.contains(p)).count(),
            },
        };
        known.insert(from).clone()
    }

    /// Open these together. Browse goes along, and Back leads here again.
    pub(super) fn view_together(&mut self, files: Vec<PathBuf>) {
        self.browse_views();
        self.open_paths(files, None);
    }

    /// The same for a single file, and without the others in its folder.
    pub(super) fn view_one(&mut self, file: Vec<PathBuf>) {
        self.browse_views();
        let plan = blaze_core::open::OpenPlan {
            source: blaze_core::open::Source::Explicit(file),
            cursor: blaze_core::open::Cursor::First,
        };
        self.open_asked_for(plan, false);
    }

    fn browse_views(&mut self) {
        if self.browse.place != Place::Deck {
            self.browse.viewed_from = Some(self.browse.stop());
        }
        self.browse.viewed = true;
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
