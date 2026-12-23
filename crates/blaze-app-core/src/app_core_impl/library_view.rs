//! Opening a photo library and moving between its albums (task #88): the `AppCore` half of
//! [`crate::library_view`].
//!
//! Reading an album happens on a worker, and the deck on screen stays until it's done. It shares
//! [`BackgroundOps`](crate::background::BackgroundOps) with folder scans and archive opens, so
//! whatever someone opened last is what they get.

use super::*;
use crate::background::OpKind;
use crate::library_fetch::{LibraryFetch, PIE_FOR};
use crate::library_tree::LibraryTree;
use crate::library_view::{
    LibraryOptions, LibraryView, Loaded, Loading, PhotoLibrary, MAX_READERS,
};
use blaze_source::library::{CollectionId, LibraryOrder, LibrarySource};

impl AppCore {
    /// Open a photo library at all of its photos. `wake` gets the window's attention from any
    /// thread.
    pub fn open_library(
        &mut self,
        library: Arc<dyn PhotoLibrary>,
        options: LibraryOptions,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        if self.library_stuck() {
            return;
        }
        self.stay_open();
        self.climb_anchor = None;
        let view = LibraryView::new(library, options, wake);
        self.load_collection(view, CollectionId::All, None);
    }

    /// Open one of the open library's albums, at the photo it was left at.
    pub fn open_collection(&mut self, what: CollectionId) {
        let Some(mut view) = self.library_view.take() else {
            return;
        };
        if !what.holds_photos() || view.heading_for() == Some(&what) {
            self.library_view = Some(view);
            return;
        }
        self.remember_place(&mut view);
        let at = view.places.get(&what).cloned();
        self.load_collection(view, what, at);
    }

    /// Whether browsing the open library may use the internet, from now on and in every album.
    pub fn set_library_downloads(&mut self, on: bool) {
        if let Some(view) = &mut self.library_view {
            view.options.downloads = on;
        }
        if let Some(fetch) = &mut self.library {
            fetch.set_downloads(on);
        }
    }

    /// Whether so many albums are still being read that asking for one more is pointless. Counted
    /// for the app, not for each opened library: the threads outlive it.
    fn library_stuck(&mut self) -> bool {
        let stuck = Arc::strong_count(&self.library_readers) > MAX_READERS;
        if stuck {
            self.show_toast("The photo library isn't answering");
        }
        stuck
    }

    /// Which end of the whole library comes first. The photo on screen stays.
    pub fn set_library_order(&mut self, order: LibraryOrder) {
        let Some(mut view) = self.library_view.take() else {
            return;
        };
        let changed = std::mem::replace(&mut view.options.order, order) != order;
        let Some(what) = view.heading_for().filter(|_| changed).cloned() else {
            self.library_view = Some(view);
            return;
        };
        if matches!(what, CollectionId::Album(_)) {
            // Albums keep their own order.
            self.library_view = Some(view);
            return;
        }
        self.remember_place(&mut view);
        let at = view.places.get(&what).cloned();
        self.load_collection(view, what, at);
    }

    /// Read `what` on a worker. `view` moves back in, so a library that's being opened over another
    /// one takes its place at once.
    fn load_collection(&mut self, mut view: LibraryView, what: CollectionId, at: Option<Arc<str>>) {
        let on_screen = view.current.as_ref() == Some(&what) && view.read_as == view.options.order;
        if let Some(loading) = view.loading.take_if(|_| on_screen) {
            // Back before the next album came: this one never left.
            self.bg.finish(loading.id);
            self.library_view = Some(view);
            return;
        }
        if self.library_stuck() {
            self.library_view = Some(view);
            return;
        }
        // A deleted photo's deck is rebuilt a moment later, and that would count as opening it.
        self.flush_pending_delete();
        self.perf.open_begin(self.now);
        let (id, superseded) = self.bg.begin(OpKind::Library, self.now);
        self.supersede(superseded);
        let (tx, answer) = std::sync::mpsc::channel();
        let (library, order, wake) = (view.library.clone(), view.options.order, view.wake.clone());
        let (want_tree, asked) = (view.current.is_none(), what.clone());
        let reader = self.library_readers.clone();
        std::thread::spawn(move || {
            let _reader = reader;
            let items = library.items(&asked, order);
            let tree = want_tree.then(|| LibraryTree::read(|p| library.collections(p)));
            if tx.send(Loaded { tree, items }).is_ok() {
                wake();
            }
        });
        view.loading = Some(Loading {
            id,
            what,
            order,
            at,
            answer,
            since: self.now,
            said: false,
        });
        self.library_view = Some(view);
    }

    /// Put an album that has been read on screen.
    pub(super) fn poll_library_view(&mut self) {
        let Some(loading) = self.library_view.as_mut().and_then(|v| v.loading.as_mut()) else {
            return;
        };
        if !self.bg.is_current(loading.id) {
            // Something else was opened since. A library that never got to show anything goes, and
            // one that's on screen keeps its album until the other thing takes over.
            self.drop_library_load();
            return;
        }
        let loaded = match loading.answer.try_recv() {
            Ok(loaded) => loaded,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // It may still come, so nothing is given up. The keys work meanwhile.
                let long = self.now.saturating_duration_since(loading.since) >= PIE_FOR;
                if long && !std::mem::replace(&mut loading.said, true) {
                    self.show_toast("Still waiting for the photo library");
                }
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let id = loading.id;
                self.bg.finish(id);
                self.drop_library_load();
                self.show_toast("Couldn't open this album");
                return;
            }
        };
        let Some(mut view) = self.library_view.take() else {
            return;
        };
        let Some(loading) = view.loading.take() else {
            return;
        };
        let (id, what, at, read_as) = (loading.id, loading.what, loading.at, loading.order);
        self.bg.finish(id);
        if let Some(tree) = loaded.tree {
            view.tree = tree;
        }
        self.remember_place(&mut view);
        view.tree.reveal(&what);
        let nothing = match what {
            CollectionId::All => "No photos in this library",
            _ => "No photos in this album",
        };
        view.current = Some(what);
        view.read_as = read_as;

        let start = at
            .and_then(|at| loaded.items.iter().position(|i| i.id == at))
            .unwrap_or(0);
        if loaded.items.is_empty() {
            // An empty album is an album. Leaving the last one up would say it holds those photos.
            self.enter_empty_state();
            self.show_toast(nothing);
        } else {
            let files = Arc::default();
            let deck = Arc::new(LibrarySource::new(loaded.items, Arc::clone(&files)));
            let mut fetch = LibraryFetch::new(view.library.clone(), files, view.wake.clone());
            fetch.downloads = view.options.downloads;
            let waiting = self.library.replace(fetch).map_or(0, |l| l.errands.len());
            self.give_up_errands(waiting);
            // Not under a folder, and nothing to remember: a library leaves no trace.
            self.install_playlist(deck, PathBuf::new(), None, false, start, false);
        }
        self.library_view = Some(view);
        self.emit_panels_changed();
    }

    /// Whether an album is on its way, for the loading pie. Not for longer than people would watch
    /// one: a library can take its time, or never answer.
    pub(super) fn album_loading(&self, now: Instant) -> bool {
        self.library_view
            .as_ref()
            .and_then(|v| v.loading.as_ref())
            .is_some_and(|l| now.saturating_duration_since(l.since) < PIE_FOR)
    }

    /// What the window is called with `item` on screen. A library's photo often has no name, and then
    /// its album's says more than nothing.
    pub(super) fn window_title(&self, item: usize) -> String {
        let name = self.source.name(item);
        let album = self
            .library_view
            .as_ref()
            .filter(|_| name.is_empty() && self.source.remote())
            .and_then(|v| v.tree.get(v.current.as_ref()?))
            .map(crate::library_tree::title);
        match album {
            // Not a file name: a slash in it is just a slash.
            Some(album) => format!("{album} ({}/{})", item + 1, self.source.len()),
            None => title_for(name, item, self.source.len()),
        }
    }

    /// Note the photo on screen as where its album was left.
    fn remember_place(&self, view: &mut LibraryView) {
        let photo = self
            .displayed_item
            .filter(|_| self.source.remote())
            .and_then(|i| self.source.stable_id(i));
        if let (Some(album), Some(photo)) = (&view.current, photo) {
            view.places.insert(album.clone(), photo.into());
        }
    }

    /// Stop waiting for an album. The worker may still be reading: nobody hears its answer.
    pub(super) fn drop_library_load(&mut self) {
        if let Some(view) = &mut self.library_view {
            view.loading = None;
            if view.current.is_none() {
                self.library_view = None;
            }
        }
    }

    /// Next Folder and Previous Folder in a library. Returns false outside of one.
    pub(super) fn step_collection(&mut self, dir: i32) -> bool {
        let Some(view) = self.library_view.as_ref().filter(|v| v.current.is_some()) else {
            return false;
        };
        let next = view
            .heading_for()
            .and_then(|at| view.tree.step(at, dir))
            .cloned();
        match next {
            Some(next) => self.open_collection(next),
            None => self.show_toast("No more albums"),
        }
        true
    }

    /// Open Parent in a library: from an album to all photos, at the photo on screen. Returns false
    /// outside of one.
    pub(super) fn climb_collection(&mut self) -> bool {
        let Some(view) = self.library_view.take_if(|v| v.current.is_some()) else {
            return false;
        };
        if view.heading_for() == Some(&CollectionId::All) {
            self.library_view = Some(view);
            return true;
        }
        let at = self
            .displayed_item
            .and_then(|i| self.source.stable_id(i))
            .map(Arc::from)
            .or_else(|| view.places.get(&CollectionId::All).cloned());
        self.load_collection(view, CollectionId::All, at);
        true
    }
}

#[cfg(test)]
#[path = "library_view_tests.rs"]
mod tests;
