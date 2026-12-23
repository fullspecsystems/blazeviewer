//! An open photo library: which album is on screen, the tree around it, and the photo to come back
//! to in each (task #88). The `AppCore` half is `app_core_impl/library_view.rs`; the pictures are
//! [`library_fetch`](crate::library_fetch)'s job.
//!
//! **In memory only, and gone when the library closes.** No album, photo or place in one is ever
//! written down.

use crate::background::OpId;
use crate::library_fetch::PhotoProvider;
use crate::library_tree::LibraryTree;
use blaze_source::library::{Collection, CollectionId, LibraryItem, LibraryOrder};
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
    /// A time in seconds since 1970, the way people here write dates. Asked on the main thread.
    fn date_text(&self, taken: i64) -> Option<String>;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LibraryOptions {
    pub order: LibraryOrder,
    /// Whether browsing may fetch sharper pictures from the internet.
    pub downloads: bool,
}

impl Default for LibraryOptions {
    fn default() -> Self {
        Self {
            order: LibraryOrder::default(),
            downloads: true,
        }
    }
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

pub(crate) struct Loaded {
    /// With the first album comes the whole tree, and when the library is opened again.
    pub tree: Option<LibraryTree>,
    pub items: Vec<LibraryItem>,
}

pub struct LibraryView {
    pub(crate) library: Arc<dyn PhotoLibrary>,
    pub(crate) wake: Arc<dyn Fn() + Send + Sync>,
    pub tree: LibraryTree,
    /// The tree is still to be read, or read again.
    pub(crate) tree_due: bool,
    /// Someone has been told why pictures stay small.
    pub(crate) said_low_space: bool,
    /// The album on screen. `None` until the first one is read: the last deck is still up.
    pub current: Option<CollectionId>,
    pub options: LibraryOptions,
    /// The order the deck on screen was read in.
    pub(crate) read_as: LibraryOrder,
    /// The photo someone left each album at.
    pub(crate) places: HashMap<CollectionId, Arc<str>>,
    pub(crate) loading: Option<Loading>,
    /// The library's count of changes when we last looked. `None` = look.
    pub(crate) changes_seen: Option<u64>,
    /// Photos in the deck on screen that the library doesn't have any more. They're skipped from
    /// now on, and leave the deck with the next step.
    pub(crate) gone: HashSet<usize>,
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
            tree: LibraryTree::default(),
            tree_due: true,
            said_low_space: false,
            current: None,
            options,
            read_as: options.order,
            places: HashMap::new(),
            loading: None,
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
