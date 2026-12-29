//! One command for many files (task #259): move, copy or trash everything that's selected, and undo
//! that in one go. The files go through the Quick Sort worker one by one
//! ([`crate::quick_sort::SortQueue`]), so they can't get in each other's way. This keeps the books
//! until the last one is done. The `AppCore` half is `app_core_impl/batch.rs`.

use crate::file_stamp::FileStamp;
use crate::quick_sort::SortMode;
use crate::undo::UndoAction;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Tells which batch a file belongs to. `None` = a command for one photo.
pub type BatchId = Option<u64>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Trash,
    /// For good.
    Delete,
    File {
        to: String,
        mode: SortMode,
    },
    Undo,
}

/// A file that can't go to the Trash, with its Live Photo's movie, as they were when that was found
/// out. The question is about these, and no others that may be there by the time it's answered.
#[derive(Clone)]
pub(crate) struct Refused {
    pub path: PathBuf,
    pub seen: Option<FileStamp>,
    pub movie: Option<(PathBuf, Option<FileStamp>)>,
}

/// A file and its place in the deck when the command was given.
pub(crate) type Placed = (usize, PathBuf);

pub(crate) struct Batch {
    pub id: u64,
    pub what: What,
    pub total: usize,
    pub left: usize,
    /// All of them are pictures.
    pub photos: bool,
    /// The places in the deck that were taken out for this. None for a copy.
    pub taken: Vec<usize>,
    /// How to take each one back.
    pub undo: Vec<UndoAction>,
    /// A file of each folder it has changed something in.
    pub touched: Vec<PathBuf>,
    /// Files that are in their old place again, after an undo.
    pub returned: Vec<Placed>,
    /// The ones that stayed, and why.
    pub failed: Vec<(Placed, String)>,
    /// The ones among them that can't go to the Trash, as they were then.
    pub refused: Vec<Refused>,
    /// How many Live Photos went, or came back, without their movie.
    pub movies_left: usize,
    /// Photos that are back from a sort and couldn't be removed where they had been.
    pub copies_left: usize,
    /// Files that belong with a photo, such as its edits, and couldn't go along.
    pub companions_left: usize,
    /// Photos whose copies were taken back: they're selected again.
    pub kept: Vec<PathBuf>,
    /// Where its undo goes ([`crate::undo::UndoStack::reserve`]).
    pub undo_place: u64,
    /// Someone has gone to another folder since.
    pub elsewhere: bool,
    pub since: Instant,
    /// It takes long enough that something was said.
    pub said: bool,
}

/// "1 photo", "12 photos", or "12 items" when there are others among them.
pub(crate) fn count(n: usize, photos: bool) -> String {
    let word = if photos { "photo" } else { "item" };
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {word}{s}")
}

/// What this system calls it.
pub(crate) const TRASH: &str = if cfg!(target_os = "windows") {
    "Recycle Bin"
} else {
    "Trash"
};

impl Batch {
    pub fn done(&self) -> usize {
        self.total - self.failed.len()
    }

    /// The files that stayed, with their places in the deck as it is without the ones that left.
    pub fn stayed(&self) -> Vec<Placed> {
        let stays = |i: &usize| self.failed.iter().any(|((at, _), _)| at == i);
        let left: Vec<usize> = self.taken.iter().copied().filter(|i| !stays(i)).collect();
        let place = |i: usize| i - left.iter().filter(|&&l| l < i).count();
        let files = self.failed.iter().map(|(file, _)| file);
        files.map(|(i, path)| (place(*i), path.clone())).collect()
    }

    pub fn touches(&mut self, path: &Path) {
        if !self.touched.iter().any(|t| t.parent() == path.parent()) {
            self.touched.push(path.to_path_buf());
        }
    }

    /// While it takes a moment.
    pub fn working(&self) -> String {
        let n = count(self.total, self.photos);
        match &self.what {
            What::Trash => format!("Moving {n} to the {TRASH}…"),
            What::Delete => format!("Deleting {n}…"),
            What::File { to, mode } => match mode {
                SortMode::Move => format!("Moving {n} to {to}…"),
                SortMode::Copy => format!("Copying {n} to {to}…"),
            },
            What::Undo => format!("Bringing back {n}…"),
        }
    }

    /// When some of it worked.
    pub fn finished(&self) -> String {
        let n = count(self.done(), self.photos);
        match &self.what {
            What::Trash => format!("{n} moved to the {TRASH}"),
            What::Delete => format!("{n} deleted"),
            What::File { to, mode } => match mode {
                SortMode::Move => format!("{n} moved to {to}"),
                SortMode::Copy => format!("{n} copied to {to}"),
            },
            What::Undo => {
                let was = match self.done() {
                    1 => "it was",
                    _ => "they were",
                };
                format!("{n} back where {was}")
            }
        }
    }

    /// What didn't. `None` when everything did.
    pub fn problem(&self) -> Option<String> {
        let mut parts: Vec<String> = self.failures().into_iter().collect();
        let undoing = self.what == What::Undo;
        parts.extend(match self.movies_left {
            0 => None,
            1 if undoing => Some(format!("1 Live Photo video is still in the {TRASH}")),
            n if undoing => Some(format!("{n} Live Photo videos are still in the {TRASH}")),
            1 => Some("1 Live Photo video couldn't be deleted".to_string()),
            n => Some(format!("{n} Live Photo videos couldn't be deleted")),
        });
        parts.extend(match self.copies_left {
            0 => None,
            1 => Some("1 sorted copy couldn't be removed".to_string()),
            n => Some(format!("{n} sorted copies couldn't be removed")),
        });
        parts.extend(match self.companions_left {
            0 => None,
            1 => Some("1 file that belongs with them stayed behind".to_string()),
            n => Some(format!("{n} files that belong with them stayed behind")),
        });
        if parts.is_empty() {
            return None;
        }
        // Without a photo that failed, the good news goes first.
        if self.failed.is_empty() {
            parts.insert(0, self.finished());
        }
        Some(parts.join(". "))
    }

    fn failures(&self) -> Option<String> {
        let (_, first) = self.failed.first()?;
        let of = count(self.total, self.photos);
        let n = match self.failed.len() {
            all if all == self.total => of,
            some => format!("{some} of {of}"),
        };
        let what = match &self.what {
            What::Trash => format!("moved to the {TRASH}"),
            What::Delete => "deleted".into(),
            What::File { to, mode } => match mode {
                SortMode::Move => format!("moved to {to}"),
                SortMode::Copy => format!("copied to {to}"),
            },
            What::Undo => "brought back".into(),
        };
        // One reason for all of them is worth saying.
        let same = self.failed.iter().all(|(_, why)| why == first);
        let why = crate::quick_sort::reason(first).filter(|_| same);
        let why = why.map_or(String::new(), |why| format!(". {why}"));
        Some(format!("{n} couldn't be {what}{why}"))
    }

    /// For the Edit menu, after "Undo".
    pub fn title(&self) -> String {
        let n = count(self.done(), self.photos);
        let n = n.replace("photo", "Photo").replace("item", "Item");
        match &self.what {
            What::Trash | What::Delete => format!("Delete {n}"),
            What::File { mode, .. } => match mode {
                SortMode::Move => format!("Move {n}"),
                SortMode::Copy => format!("Copy {n}"),
            },
            What::Undo => n,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(what: What, total: usize, failed: &[&str]) -> Batch {
        Batch {
            id: 1,
            what,
            total,
            left: 0,
            photos: true,
            taken: Vec::new(),
            undo: Vec::new(),
            touched: Vec::new(),
            returned: Vec::new(),
            refused: Vec::new(),
            movies_left: 0,
            copies_left: 0,
            companions_left: 0,
            kept: Vec::new(),
            undo_place: 0,
            failed: failed
                .iter()
                .map(|w| ((0, PathBuf::new()), w.to_string()))
                .collect(),
            elsewhere: false,
            since: Instant::now(),
            said: false,
        }
    }

    #[test]
    fn it_says_how_many_and_what() {
        let keepers = |mode| What::File {
            to: "Keepers".into(),
            mode,
        };
        let b = batch(keepers(SortMode::Move), 12, &[]);
        assert_eq!(b.working(), "Moving 12 photos to Keepers…");
        assert_eq!(b.finished(), "12 photos moved to Keepers");
        assert_eq!(b.title(), "Move 12 Photos");
        assert_eq!(b.problem(), None);
        let b = batch(keepers(SortMode::Copy), 3, &["x", "y"]);
        assert_eq!(b.finished(), "1 photo copied to Keepers");
        assert_eq!(
            b.problem().unwrap(),
            "2 of 3 photos couldn't be copied to Keepers"
        );
        let mut b = batch(What::Trash, 2, &["x", "x"]);
        b.photos = false;
        assert_eq!(
            b.problem().unwrap(),
            format!("2 items couldn't be moved to the {TRASH}")
        );
        let mut b = batch(What::Trash, 3, &[]);
        b.movies_left = 1;
        assert_eq!(
            b.problem().unwrap(),
            format!("3 photos moved to the {TRASH}. 1 Live Photo video couldn't be deleted")
        );
        let mut b = batch(What::Undo, 3, &[]);
        (b.movies_left, b.copies_left) = (2, 1);
        assert_eq!(
            b.problem().unwrap(),
            format!(
                "3 photos back where they were. 2 Live Photo videos are still in the {TRASH}. \
                 1 sorted copy couldn't be removed"
            )
        );
        assert_eq!(
            batch(What::Undo, 1, &[]).finished(),
            "1 photo back where it was"
        );
        assert_eq!(
            batch(What::Undo, 2, &[]).finished(),
            "2 photos back where they were"
        );
    }
}
