//! An open photo library: which album is on screen, the tree around it, and the photo to come back
//! to in each (task #88). The `AppCore` half is `app_core_impl/library_view.rs`; the pictures are
//! [`library_fetch`](crate::library_fetch)'s job.
//!
//! **In memory only, and gone when the library closes.** No album, photo or place in one is ever
//! written down.

use crate::background::OpId;
use crate::library_fetch::{Downloads, PhotoProvider, Trouble};
use crate::library_tree::LibraryTree;
use blaze_source::library::{Collection, CollectionId, LibraryItem, LibraryOrder};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

/// Albums being read at a time. More means the library has stopped answering, and every key press
/// would leave one more thread waiting.
pub(crate) const MAX_READERS: usize = 4;

/// A photo library to look at: what's in it, and (as a [`PhotoProvider`]) its pictures. Asked from
/// a worker, because the answers can take a moment, or not come.
pub trait PhotoLibrary: PhotoProvider {
    /// What's directly in `parent`, in the library's own order. `None` = the top.
    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection>;
    /// The photos in `which`. `order` is for the library's own collections. Albums have theirs.
    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem>;
    /// The first `most` of [`items`](Self::items), when the library can tell without reading them
    /// all. Fewer than `most` means that's everything.
    fn first_items(
        &self,
        _which: &CollectionId,
        _order: LibraryOrder,
        _most: usize,
    ) -> Option<Vec<LibraryItem>> {
        None
    }
    /// A time in seconds since 1970, the way people here write dates. Asked on the main thread.
    fn date_text(&self, taken: i64) -> Option<String>;
    /// How many seconds this computer's clock was ahead of UTC at that time. Asked on the main thread.
    fn utc_offset(&self, _at: i64) -> i64 {
        0
    }
    /// Where a photo was taken: latitude and longitude, in degrees. Asked on the main thread.
    fn taken_at(&self, _id: &str) -> Option<(f64, f64)> {
        None
    }
    /// Call `wake`, from any thread, when [`changes`](Self::changes) has gone up. The last one
    /// given counts.
    fn watch(&self, wake: Arc<dyn Fn() + Send + Sync>);
    /// Goes up when [`gone`](Self::gone) has something new. Asked on every tick.
    fn changes(&self) -> u64;
    /// The photos that were in `which` when it was read, and aren't any more: deleted, hidden, or
    /// taken out of the album. All of them since then, not only the latest. `which` is the one on
    /// screen now, so the library goes on watching that one. Asked on the main thread: it's only what
    /// the library has already said.
    fn gone(&self, which: &CollectionId) -> Vec<Arc<str>>;
}

/// What someone chose for their library. Kept by the host, and good for every album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibraryOptions {
    pub order: LibraryOrder,
    pub downloads: Downloads,
}

/// An album a worker is reading.
pub(crate) struct Loading {
    pub id: OpId,
    pub what: CollectionId,
    pub order: LibraryOrder,
    /// The photo to start at, when it's there.
    pub at: Option<Arc<str>>,
    pub answer: Receiver<Loaded>,
    pub since: Instant,
    /// Someone has been told it's taking long.
    pub said: bool,
}

/// What a worker finds, in this order. Listing a large library takes half a second, and nobody should
/// wait for that to see the first photo.
pub(crate) enum Loaded {
    /// The first photos. The others come behind them.
    First(Vec<LibraryItem>),
    All(Vec<LibraryItem>),
    /// The whole tree, with the first album, and when the library is read again.
    Tree(LibraryTree),
}

/// What's still to come for the album on screen.
pub(crate) struct Rest {
    pub answer: Receiver<Loaded>,
    /// Only its first photos are here.
    pub items_due: bool,
}

/// How many photos an album opens with. Enough for a few seconds of a held key. Measured: 100 take
/// 3 ms, all of them some 500.
pub(crate) const FIRST: usize = 400;

pub struct LibraryView {
    pub(crate) library: Arc<dyn PhotoLibrary>,
    pub(crate) wake: Arc<dyn Fn() + Send + Sync>,
    pub tree: LibraryTree,
    /// The tree is still to be read, or read again.
    pub(crate) tree_due: bool,
    /// Someone has been told why pictures stay small.
    pub(crate) said_low_space: bool,
    pub(crate) said_low_data: bool,
    /// Until something comes from iCloud again.
    pub(crate) said_trouble: Option<Trouble>,
    /// The album on screen. `None` until the first one is read: the last deck is still up.
    pub current: Option<CollectionId>,
    pub options: LibraryOptions,
    /// The order the deck on screen was read in.
    pub(crate) read_as: LibraryOrder,
    /// The photo someone left each album at.
    pub(crate) places: HashMap<CollectionId, Arc<str>>,
    pub(crate) loading: Option<Loading>,
    pub(crate) rest: Option<Rest>,
    /// The library's count of changes when we last looked. `None` = look.
    pub(crate) changes_seen: Option<u64>,
    /// Photos in the deck on screen that the library doesn't have any more. They're skipped from
    /// now on, and leave the deck with the next step.
    pub(crate) gone: HashSet<usize>,
    /// The name of the spot the last photo was taken at. The window asks several times a second.
    pub(crate) spot: RefCell<Option<(Arc<str>, Option<String>)>>,
}

/// "2025-08-07 08:12", from the seconds since 1970 on the local clock. Short enough for the label of a
/// thumbnail, and it reads the same everywhere.
pub(crate) fn stamp(local: i64) -> String {
    let (days, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days: years start in March, so a leap day comes last.
    let z = days + 719_468;
    let (era, day) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let d = day - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = year + era * 400 + i64::from(m <= 2);
    let (hours, minutes) = (secs / 3600, secs / 60 % 60);
    format!("{y:04}-{m:02}-{d:02} {hours:02}:{minutes:02}")
}

fn own(id: CollectionId) -> Collection {
    Collection {
        id,
        title: String::new(),
        count: None,
    }
}

impl LibraryView {
    pub fn new(
        library: Arc<dyn PhotoLibrary>,
        options: LibraryOptions,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            library,
            wake,
            // These two are always there, so the panel has something to show at once.
            tree: LibraryTree::read(|parent| match parent {
                None => vec![own(CollectionId::All), own(CollectionId::Favorites)],
                Some(_) => Vec::new(),
            }),
            tree_due: true,
            said_low_space: false,
            said_low_data: false,
            said_trouble: None,
            current: None,
            options,
            read_as: options.order,
            places: HashMap::new(),
            loading: None,
            rest: None,
            spot: RefCell::default(),
            changes_seen: None,
            gone: HashSet::new(),
        }
    }

    /// What Next Folder counts from: the album that's coming, if one is. Pressing it twice quickly
    /// goes two albums on.
    pub(crate) fn heading_for(&self) -> Option<&CollectionId> {
        self.loading
            .as_ref()
            .map(|l| &l.what)
            .or(self.current.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::stamp;

    #[test]
    fn a_stamp_is_the_date_and_time_in_short() {
        for (at, text) in [
            (0, "1970-01-01 00:00"),
            (-1, "1969-12-31 23:59"),
            (951_782_399, "2000-02-28 23:59"),
            (951_782_400, "2000-02-29 00:00"),
            (1_709_251_199, "2024-02-29 23:59"),
            (1_754_554_320, "2025-08-07 08:12"),
            (4_107_542_400, "2100-03-01 00:00"),
            (-2_208_988_800, "1900-01-01 00:00"),
        ] {
            assert_eq!(stamp(at), text);
        }
    }
}
