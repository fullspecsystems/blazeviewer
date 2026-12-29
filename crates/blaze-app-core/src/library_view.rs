//! An open photo library: which album is on screen, the tree around it, and the photo to come back
//! to in each (task #88). The `AppCore` half is `app_core_impl/library_view.rs`; the pictures are
//! [`library_fetch`](crate::library_fetch)'s job.
//!
//! **In memory only, and gone when the library closes.** No album, photo or place in one is ever
//! written down.

use crate::background::OpId;
use crate::library_change::{Answer, Change, PhotoId, Reply};
use crate::library_fetch::{Downloads, PhotoProvider, Trouble};
use crate::library_tree::LibraryTree;
use blaze_source::library::{Collection, CollectionId, LibraryItem, LibraryOrder};
use std::cell::{Cell, RefCell};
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
    /// The part of [`items`](Self::items) that people see first, some `most` photos, when the library
    /// can tell without reading them all.
    fn opening(
        &self,
        _which: &CollectionId,
        _order: LibraryOrder,
        _most: usize,
    ) -> Option<Opening> {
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
    /// Whether it's in the iCloud Shared Photo Library, for everyone who's in that, as far as the system
    /// tells. Asked on the main thread.
    fn is_shared(&self, _id: &str) -> bool {
        false
    }
    /// Call `wake`, from any thread, when [`changes`](Self::changes) has gone up. The last one
    /// given counts.
    fn watch(&self, wake: Arc<dyn Fn() + Send + Sync>);
    /// Goes up when [`gone`](Self::gone), [`came`](Self::came) or
    /// [`albums_changed`](Self::albums_changed) has something new. Asked on every tick.
    fn changes(&self) -> u64;
    /// `which` holds photos that weren't there when it was last read, or its photos are in another
    /// order. Asked on the main thread, like [`gone`](Self::gone).
    fn came(&self, _which: &CollectionId) -> bool {
        false
    }
    /// Goes up when the albums aren't what [`collections`](Self::collections) said: their names, their
    /// order, or how many photos they have.
    fn albums_changed(&self) -> u64 {
        0
    }
    /// The photos that were in `which` when it was read, and aren't any more: deleted, hidden, or
    /// taken out of the album. All of them since then, not only the latest. `which` is the one on
    /// screen now, so the library goes on watching that one. Asked on the main thread: it's only what
    /// the library has already said.
    fn gone(&self, which: &CollectionId) -> Vec<Arc<str>>;
    /// Whether any of these is still in the library, also a hidden one. May take a moment, so this
    /// belongs on a worker.
    fn has_any(&self, _photos: &[PhotoId]) -> bool {
        true
    }
    /// How many photos each burst has, by the photo that's shown for it. Takes about a millisecond for
    /// each, so this belongs on a worker.
    fn bursts(&self) -> crate::bursts::BurstSizes {
        Default::default()
    }
    /// Whether it does any changes at all. Until it does, no command offers them.
    fn can_change(&self) -> bool {
        false
    }
    /// Someone has turned this photo on screen, so they may save it that way next. Have here what that
    /// needs, from iCloud if it has to be. Never waits.
    fn may_be_turned(&self, _photo: &str) {}
    /// Do this, and say what came of it. Never waits: the library may ask someone first. It may also
    /// never answer.
    fn change(&self, _change: Change, reply: Reply) {
        reply(Answer::NotAllowed);
    }
}

/// A change on its way (`app_core_impl/library_change.rs`).
pub struct Asked {
    pub(crate) library: Arc<dyn PhotoLibrary>,
    pub(crate) change: Change,
    /// What people call the album it's about.
    pub(crate) album: String,
    /// They're all photos, and can be called that.
    pub(crate) photos: bool,
    /// Not given to the library yet: another change to the same album comes first.
    pub(crate) unsent: Option<Reply>,
    pub(crate) answer: Receiver<Answer>,
    /// Whether the photos to be deleted are gone from the library, on its way from a worker.
    pub(crate) gone: Option<Receiver<bool>>,
    pub(crate) since: Instant,
    /// When somebody asked to quit while it was under way. Quitting waits a few seconds from then, and no longer.
    pub(crate) quit_asked: Option<Instant>,
    /// The number key that the new album is for.
    pub(crate) slot: Option<(u8, String)>,
    /// Made in the list of albums, so that's where people look for it.
    pub(crate) reveal: bool,
    /// Its place among the commands that can be undone. `None`: it takes one back itself.
    pub(crate) undo_place: Option<u64>,
    pub(crate) undoing: Option<Undoing>,
    /// Calls the host when there's an answer. Kept, because Undo may ask once more from another folder.
    pub(crate) wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// The command that a change takes back. It stays undoable if nothing comes of it.
pub(crate) struct Undoing {
    pub place: u64,
    pub title: String,
    /// It has failed before.
    pub again: bool,
}

/// The part of a long list that people see first: its newest photos, or where an album begins. With how
/// many there are around it, so that nothing has to move when the others come.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Opening {
    pub before: usize,
    pub items: Vec<LibraryItem>,
    pub after: usize,
}

impl Opening {
    /// The start of a list of `total` photos that has an order of its own.
    pub fn first_of(items: Vec<LibraryItem>, total: usize) -> Option<Self> {
        Some(Self {
            before: 0,
            after: total.checked_sub(items.len())?,
            items,
        })
    }

    /// The newest photos of a list by date. `items` are those, in any order.
    pub fn newest_of(
        mut items: Vec<LibraryItem>,
        total: usize,
        order: LibraryOrder,
    ) -> Option<Self> {
        if items.len() < total {
            // Photos of the same second come in our own order, and these may not be all of that one.
            let edge = items.iter().map(|i| i.taken).min()?;
            items.retain(|i| i.taken > edge);
        }
        blaze_source::library::sort_by_date(&mut items, order);
        let others = total.checked_sub(items.len())?;
        let (before, after) = match order {
            LibraryOrder::NewestFirst => (0, others),
            LibraryOrder::OldestFirst => (others, 0),
        };
        (!items.is_empty()).then_some(Self {
            before,
            items,
            after,
        })
    }

    /// The whole list, with places for the photos that aren't known yet.
    pub(crate) fn list(self) -> Vec<LibraryItem> {
        let mut all = vec![LibraryItem::default(); self.before];
        all.extend(self.items);
        all.resize(all.len() + self.after, LibraryItem::default());
        all
    }
}

/// What someone chose for their library. Kept by the host, and good for every album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibraryOptions {
    pub order: LibraryOrder,
    pub downloads: Downloads,
}

#[cfg(test)]
impl LibraryOptions {
    /// For tests from before the owner's choice of 2026-12-24, whose subject isn't the order.
    pub fn newest_first() -> Self {
        Self {
            order: LibraryOrder::NewestFirst,
            ..Default::default()
        }
    }
}

/// An album a worker is reading.
pub(crate) struct Loading {
    /// What's new in the album on screen had been read, or was about to be, and was dropped for this one.
    /// To be read again if someone turns back.
    pub missed: bool,
    pub id: OpId,
    pub what: CollectionId,
    pub order: LibraryOrder,
    /// The photo to start at, when it's there.
    pub at: Option<Arc<str>>,
    pub answer: Receiver<Loaded>,
    pub since: Instant,
    /// Someone has been told it's taking long.
    pub said: bool,
    /// [`LibraryView::turns`] when the reading started.
    pub turns: u64,
}

/// A photo whose rotation has been saved. Its picture on screen is still the old one, turned by us.
/// When the new one comes, that has to stop.
pub(crate) struct Turned {
    pub photo: Arc<str>,
    pub turns: u8,
    /// Which one it was, in [`LibraryView::turns`].
    pub number: u64,
}

/// What a worker finds, in this order. Listing a large library takes half a second, and nobody should
/// wait for that to see the first photo.
pub(crate) enum Loaded {
    /// The photos that people see first, this many, in their places. The other places are empty.
    First(Vec<LibraryItem>, usize),
    All(Vec<LibraryItem>),
    /// The whole tree, with the first album, and when the library is read again.
    Tree(LibraryTree),
}

/// For `PB_PERF=1`: how the reading of an album went so far. It says what kind of album, never which.
pub(crate) struct Timed {
    pub what: &'static str,
    pub since: Instant,
    /// How many photos came first, and when, in milliseconds.
    pub first: (usize, u128),
}

/// What's still to come for the album on screen.
pub(crate) struct Rest {
    pub answer: Receiver<Loaded>,
    /// Only the ones people see first are here.
    pub items_due: bool,
}

/// A photo's date as it's written, with the clock that was used.
pub(crate) struct Written {
    pub id: Arc<str>,
    pub zone: Option<&'static str>,
    /// Someone can put the date right in Photos.
    pub taken: i64,
    pub text: Option<String>,
}

/// A photo to go to that isn't here yet.
pub(crate) enum Going {
    To(crate::dates::When),
    Newest,
}

/// How many photos an album opens with. Enough for a few seconds of a held key. Measured: 100 take
/// 3 ms, all of them some 500.
pub(crate) const FIRST: usize = 400;

/// Where the newest photo is, for as long as the deck is this one.
#[derive(Clone, Copy)]
pub(crate) struct Newest {
    /// Its number and its length.
    pub deck: (u64, usize),
    /// `None`: no photo here has a date.
    pub at: Option<usize>,
}

/// What [`LibraryView::again`] is about.
pub(crate) enum Again {
    /// The names and numbers of the albums.
    Tree,
    /// This album, to open at that photo. The tree comes with it.
    Album(CollectionId, Option<Arc<str>>),
}

pub struct LibraryView {
    pub(crate) library: Arc<dyn PhotoLibrary>,
    pub(crate) wake: Arc<dyn Fn() + Send + Sync>,
    pub tree: LibraryTree,
    /// The tree is still to be read, or read again.
    pub(crate) tree_due: bool,
    /// Something changed while a list was on its way, so it may not be in there. To be read once more.
    pub(crate) again: Option<Again>,
    /// What's new in the library since the album on screen was read.
    pub(crate) news: crate::library_news::News,
    pub(crate) bursts: crate::bursts::Bursts,
    /// While a burst is open: where it was opened.
    pub(crate) before_burst: Option<crate::bursts::Before>,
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
    pub(crate) timed: Option<Timed>,
    /// Where someone wants to go as soon as the whole album is here.
    pub(crate) going_to: Option<Going>,
    /// When the album on screen came up.
    pub(crate) up_since: Option<Instant>,
    /// The library's count of changes when we last looked. `None` = look.
    pub(crate) changes_seen: Option<u64>,
    /// Photos in the deck on screen that the library doesn't have any more. They're skipped from
    /// now on, and leave the deck with the next step.
    pub(crate) gone: HashSet<usize>,
    /// Photos that leave because someone here said so. No need to say it again.
    pub(crate) leaving: HashSet<Arc<str>>,
    pub(crate) choosing: Option<crate::library_change::Choosing>,
    /// Someone is asked for the name of an album: this one, or a new one's.
    pub(crate) naming: Option<Option<Arc<str>>>,
    /// The panel scrolls to this album as soon as it's in the list.
    pub(crate) reveal: Option<CollectionId>,
    /// The Live Photo whose film was asked for, because someone turned it.
    pub(crate) turning: Option<Arc<str>>,
    /// Rotations that were saved since the deck on screen was read.
    pub(crate) turned: Vec<Turned>,
    /// How many have been saved, and how many of them the deck on screen has.
    pub(crate) turns: u64,
    pub(crate) turns_here: u64,
    /// Favorites that were changed since the deck on screen was read.
    pub(crate) favorites: HashMap<Arc<str>, bool>,
    /// The name of the spot the last photo was taken at. The window asks several times a second.
    pub(crate) spot: RefCell<Option<(Arc<str>, Option<String>)>>,
    /// Whether the last photo is shared, likewise.
    pub(crate) shared: RefCell<Option<(Arc<str>, bool)>>,
    /// And its date.
    pub(crate) date: RefCell<Option<Written>>,
    pub(crate) newest: Cell<Option<Newest>>,
    /// The way to it that the panel shows (`AppCore::newest_arrow`).
    pub(crate) arrow: u8,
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
        takes_photos: false,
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
            again: None,
            news: Default::default(),
            bursts: Default::default(),
            before_burst: None,
            said_low_space: false,
            said_low_data: false,
            said_trouble: None,
            current: None,
            options,
            read_as: options.order,
            places: HashMap::new(),
            loading: None,
            rest: None,
            timed: None,
            going_to: None,
            up_since: None,
            spot: RefCell::default(),
            shared: RefCell::default(),
            date: RefCell::default(),
            newest: Cell::default(),
            arrow: 0,
            zones: RefCell::default(),
            spots: RefCell::default(),
            changes_seen: None,
            gone: HashSet::new(),
            leaving: HashSet::new(),
            choosing: None,
            naming: None,
            reveal: None,
            turning: None,
            turned: Vec::new(),
            turns: 0,
            turns_here: 0,
            favorites: HashMap::new(),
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

    /// The place in the list that `what` belongs to: a burst isn't in it, but its album is.
    pub(crate) fn listed<'a>(&'a self, what: Option<&'a CollectionId>) -> Option<&'a CollectionId> {
        match what {
            Some(CollectionId::Burst(_)) => self.before_burst.as_ref().map(|b| &b.album),
            what => what,
        }
    }

    /// What's on screen are the photos of a burst.
    pub(crate) fn in_burst(&self) -> bool {
        matches!(self.current, Some(CollectionId::Burst(_)))
    }
}
