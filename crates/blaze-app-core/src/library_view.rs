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
use std::time::{Duration, Instant};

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
    /// `zone` is a name like `Europe/Rome`, for the clock there. `None` is this computer's.
    fn date_text(&self, taken: i64, zone: Option<&str>) -> Option<String>;
    /// How many seconds that clock was ahead of UTC at that time. Asked on the main thread.
    fn utc_offset(&self, _at: i64, _zone: Option<&str>) -> i64 {
        0
    }
    /// What that clock is called in short at that time: `MDT` or `GMT+9`.
    fn clock_code(&self, _at: i64, _zone: &str) -> Option<String> {
        None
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

/// A photo's date as it's written, with the clock that was used.
pub(crate) struct Written {
    pub id: Arc<str>,
    pub zone: Option<&'static str>,
    pub text: Option<String>,
}

/// Whether someone is moving fast, for the dates going by (task #268).
#[derive(Default)]
pub(crate) struct Passing {
    seen: Option<usize>,
    /// When the last few photos came up, latest first.
    changes: [Option<Instant>; 4],
    /// The date stays up until then.
    pub until: Option<Instant>,
}

impl Passing {
    /// How long the date stays after the last fast step.
    const LINGER: Duration = Duration::from_secs(1);

    /// `item` is on screen. `fast` while a key is held, or slides rush by. Tapping a key quickly is as
    /// good: four photos in a second.
    pub fn look(&mut self, item: Option<usize>, fast: bool, now: Instant) {
        let changed = self.seen != item;
        if changed {
            self.seen = item;
            self.changes.rotate_right(1);
            self.changes[0] = Some(now);
        }
        let since = |t: Instant| now.saturating_duration_since(t);
        let tapped = changed && self.changes[3].is_some_and(|t| since(t) <= Duration::from_secs(1));
        if fast || tapped {
            self.until = Some(now + Self::LINGER);
        }
    }

    pub fn is_up(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
}

/// A photo to go to that isn't here yet.
pub(crate) enum Going {
    To(crate::dates::When),
    Newest,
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
    /// Where someone wants to go as soon as the whole album is here.
    pub(crate) going_to: Option<Going>,
    pub(crate) passing: Passing,
    /// When the album on screen came up.
    pub(crate) up_since: Option<Instant>,
    /// The library's count of changes when we last looked. `None` = look.
    pub(crate) changes_seen: Option<u64>,
    /// Photos in the deck on screen that the library doesn't have any more. They're skipped from
    /// now on, and leave the deck with the next step.
    pub(crate) gone: HashSet<usize>,
    /// The name of the spot the last photo was taken at. The window asks several times a second.
    pub(crate) spot: RefCell<Option<(Arc<str>, Option<String>)>>,
    /// And its date.
    pub(crate) date: RefCell<Option<Written>>,
    /// The time zones of the photos someone has seen, by their ids.
    pub(crate) zones: RefCell<HashMap<Arc<str>, Option<&'static str>>>,
    /// And of each spot of a kilometer or so. Many photos share one.
    pub(crate) spots: RefCell<HashMap<(i32, i32), Option<&'static str>>>,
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
            going_to: None,
            passing: Passing::default(),
            up_since: None,
            spot: RefCell::default(),
            date: RefCell::default(),
            zones: RefCell::default(),
            spots: RefCell::default(),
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
    use super::*;

    #[test]
    fn fast_is_a_held_key_or_four_photos_in_a_second() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // One photo a third of a second.
        let mut p = Passing::default();
        for (i, ms) in [0, 400, 800, 1200, 1600].into_iter().enumerate() {
            p.look(Some(i), false, at(ms));
            assert!(!p.is_up(at(ms)), "{ms}");
        }
        // Four a second. It goes one second after the last.
        let mut p = Passing::default();
        for (i, ms) in [0, 300, 600].into_iter().enumerate() {
            p.look(Some(i), false, at(ms));
            assert!(!p.is_up(at(ms)), "{ms}");
        }
        p.look(Some(3), false, at(900));
        p.look(Some(3), false, at(950));
        assert!(p.is_up(at(1899)) && !p.is_up(at(1900)));
        // A held key.
        let mut p = Passing::default();
        p.look(Some(0), true, at(0));
        assert!(p.is_up(at(999)) && !p.is_up(at(1000)));
    }
}
