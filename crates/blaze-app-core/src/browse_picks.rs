//! Several rows of Browse selected at once, as in Finder and in Explorer (task #361).
//!
//! **One selected row is the focus**, and most of Browse knows nothing else. Only when somebody has selected more than that is
//! there a set of them here ([`Picks::many`]). Any step that's about one row ends it.
//!
//! These aren't the checked files. A check stays until somebody takes it away, whatever they do in between. This is about the
//! next command (the owner, 2026-12-29).

use crate::browse::{Rows, Spot};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// The files and folders that a menu's Delete is about, from when it was opened.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToTrash {
    pub(crate) files: Vec<std::path::PathBuf>,
    pub(crate) folders: Vec<std::path::PathBuf>,
    /// Which ones they were then. A menu can be open for a long time.
    pub(crate) asked: crate::file_stamp::Asked,
}

impl ToTrash {
    /// How many that is. What's in a folder goes along and doesn't count.
    pub fn count(&self) -> usize {
        self.files.len() + self.folders.len()
    }
}

/// How a click on a row counts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    /// With Command, or Ctrl: this one, too, or not any more.
    Toggle,
    /// With Shift: from the last one that was clicked to this one. `keep`: what else was selected stays, as in Finder, and in
    /// Explorer with Ctrl held as well.
    Through { keep: bool },
}

/// Entries of the listing that the rows are from.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Many {
    pub set: BTreeSet<usize>,
    /// How many of them are folders.
    pub folders: usize,
    /// How many are files that Blaze can't show.
    pub others: usize,
}

impl Many {
    pub fn of(set: BTreeSet<usize>, rows: &Rows) -> Self {
        let first_file = rows.listing().map_or(0, |l| l.folders.len());
        let folders = set.range(..first_file).count();
        let other = |e: &&usize| rows.listing().is_some_and(|l| l.is_other(**e));
        let others = set.iter().filter(other).count();
        Many {
            set,
            folders,
            others,
        }
    }

    pub fn files(&self) -> usize {
        self.set.len() - self.folders
    }
}

#[derive(Default)]
pub(crate) struct Picks {
    /// More than one, or `None`: then it's the focus, if there's one.
    pub many: Option<Arc<Many>>,
    /// The row that Shift goes on from, and what was selected before it did.
    pub anchor: Option<Spot>,
    pub base: BTreeSet<usize>,
    /// Another number with every change.
    pub changes: u64,
    /// Somebody has seen to it that nothing is selected. Otherwise the photo on screen is, to begin with.
    pub none: bool,
}

impl Picks {
    /// Only this row, or none.
    pub fn one(&mut self, spot: Option<Spot>) {
        self.changes += u64::from(self.many.is_some() || self.anchor != spot);
        self.none = false;
        (self.many, self.anchor) = (None, spot);
        self.base.clear();
    }

    pub fn count(&self, focus: bool) -> usize {
        self.many
            .as_ref()
            .map_or(usize::from(focus), |m| m.set.len())
    }
}

/// The same files and folders among other rows. One that isn't listed any more isn't selected, so no command is ever about
/// something that nobody sees.
pub(crate) fn carry(
    set: &BTreeSet<usize>,
    before: Option<&Rows>,
    rows: &Rows,
    fits: impl Fn(usize) -> bool,
) -> BTreeSet<usize> {
    let Some((before, listing)) = before.zip(rows.listing()) else {
        return BTreeSet::new();
    };
    if before.from(&listing.files) {
        let there = set.iter().copied().filter(|&e| rows.has(e) && fits(e));
        return there.collect();
    }
    let Some(was) = before.listing() else {
        return BTreeSet::new();
    };
    // A folder with the name that a file had is something else.
    let one = |l: &crate::browse_folder::Listing, e| (l.id(e), l.folder(e).is_some());
    let ids: HashSet<(String, bool)> = set.iter().map(|&e| one(was, e)).collect();
    let there = rows.entries.iter().copied().filter(|&e| fits(e));
    let same = |e: &usize| {
        let it = one(listing, *e);
        !it.0.is_empty() && ids.contains(&it)
    };
    there.filter(same).collect()
}

/// A name for a button that shouldn't get too wide.
pub(crate) fn short(name: &str) -> String {
    short_to(name, 24)
}

/// At most so many letters, with the middle left out: what it begins with and its ending say the most.
pub(crate) fn short_to(name: &str, most: usize) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= most {
        return name.to_string();
    }
    let (start, end) = (
        &letters[..most / 2],
        &letters[letters.len() - most / 2 + 1..],
    );
    format!(
        "{}…{}",
        start.iter().collect::<String>(),
        end.iter().collect::<String>()
    )
}
