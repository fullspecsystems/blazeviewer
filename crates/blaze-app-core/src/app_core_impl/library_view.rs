//! Opening a photo library and moving between its albums (task #88): the `AppCore` half of
//! [`crate::library_view`].
//!
//! Reading an album happens on a worker, and the deck on screen stays until it's done. It shares
//! [`BackgroundOps`](crate::background::BackgroundOps) with folder scans and archive opens, so
//! whatever someone opened last is what they get.

use super::*;
use crate::background::OpKind;
use crate::library_fetch::{Connection, DiskSpace, Downloads, Errand, LibraryFetch, PIE_FOR};
use crate::library_tree::{LibraryRow, LibraryTree};
use crate::library_view::{
    Going, LibraryOptions, LibraryView, Loaded, Loading, PhotoLibrary, Rest, Timed, FIRST,
    MAX_READERS,
};
use blaze_core::Direction;
use blaze_source::library::{CollectionId, LibraryItem, LibraryOrder, LibrarySource};
use std::collections::HashSet;

/// As long as a Mac waits at most for the second click.
const DOUBLE_CLICK: Duration = Duration::from_millis(900);

impl AppCore {
    /// Open a photo library at all of its photos. `wake` gets the window's attention from any
    /// thread. There's one library, so if it's open already, that one is read again.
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
        self.opening = None;
        self.climb_anchor = None;
        // What's on screen needs its view for as long as it's up.
        if let Some(mut view) = self.library_view.take_if(|v| v.current.is_some()) {
            view.tree_due = true;
            self.remember_place(&mut view);
            let at = view.places.get(&CollectionId::All).cloned();
            return self.load_collection(view, CollectionId::All, at);
        }
        // The first photos already say when they were taken, on the clock where that was.
        std::thread::spawn(crate::places::load);
        let view = LibraryView::new(library, options, wake);
        self.load_collection(view, CollectionId::All, None);
    }

    /// Whether a photo library is what's open: the left panel shows its albums then.
    pub fn library_open(&self) -> bool {
        self.library_view
            .as_ref()
            .is_some_and(|v| v.current.is_some())
    }

    /// The albums, as the left panel shows them.
    pub fn album_rows(&self) -> Vec<LibraryRow> {
        let view = self.library_view.as_ref();
        view.map_or_else(Vec::new, |v| v.tree.rows(v.listed(v.current.as_ref())))
    }

    /// Open or close a folder of albums in the panel.
    pub fn library_toggle(&mut self, folder: &CollectionId) {
        if let Some(view) = &mut self.library_view {
            view.tree.toggle(folder);
            self.emit_panels_changed();
        }
    }

    /// What to say about an album without photos, while one is open.
    pub fn empty_album(&self) -> Option<&'static str> {
        let view = self.library_view.as_ref()?;
        let album = view.current.as_ref().filter(|_| self.source.is_empty())?;
        Some(match album {
            CollectionId::All => "No Photos in This Library",
            _ => "No Photos in This Album",
        })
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
        if view.in_burst() && view.listed(view.current.as_ref()) == Some(&what) {
            self.library_view = Some(view);
            self.leave_burst();
            return;
        }
        self.opening = None; // the album is what somebody wants now
        self.remember_place(&mut view);
        let at = view.places.get(&what).cloned();
        self.load_collection(view, what, at);
    }

    /// A click on one of the albums in the panel. When that one is up already, it's the way back to
    /// its newest photo, wherever that is in the album's own order.
    pub fn click_collection(&mut self, what: CollectionId) {
        let up = |v: &LibraryView| {
            let long = |since| self.now.saturating_duration_since(since) >= DOUBLE_CLICK;
            let here = v.loading.is_none() && v.current.as_ref() == Some(&what);
            // Not for the second half of a double click that has just opened it.
            here && v.up_since.is_none_or(long)
        };
        if self.library_view.as_ref().is_some_and(up) {
            self.go_to_newest();
        } else {
            self.open_collection(what);
        }
    }

    /// What browsing the open library may fetch from the internet, from now on and in every album.
    pub fn set_library_downloads(&mut self, to: Downloads) {
        if let Some(view) = &mut self.library_view {
            view.options.downloads = to;
        }
        if let Some(fetch) = &mut self.library {
            fetch.downloads = to;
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
        if matches!(what, CollectionId::Album(_) | CollectionId::Burst(_)) {
            // Albums keep their own order.
            self.library_view = Some(view);
            return;
        }
        self.remember_place(&mut view);
        let at = view.places.get(&what).cloned();
        self.load_collection(view, what, at);
    }

    /// Read the album on screen again, and the tree with it. Returns whether a library is open.
    pub(super) fn refresh_library(&mut self) -> bool {
        let Some(mut view) = self.library_view.take() else {
            return false;
        };
        let reading = view.loading.is_some() || view.rest.as_ref().is_some_and(|r| r.items_due);
        let what = view.current.clone().filter(|_| !reading);
        let Some(what) = what else {
            // One is being read as it is.
            self.library_view = Some(view);
            return true;
        };
        view.tree_due = true;
        view.bursts.forget();
        // They may have been put somewhere else in Photos.
        view.zones.borrow_mut().clear();
        *view.spot.borrow_mut() = None;
        *view.shared.borrow_mut() = None;
        self.remember_place(&mut view);
        let at = view.places.get(&what).cloned();
        self.load_collection(view, what, at);
        true
    }

    /// Read `what` on a worker. `view` moves back in, so a library that's being opened over another
    /// one takes its place at once.
    pub(super) fn load_collection(
        &mut self,
        view: LibraryView,
        what: CollectionId,
        at: Option<Arc<str>>,
    ) {
        self.load_collection_with(view, what, at, None);
    }

    /// The same. `ready` = its photos, when they're here already.
    pub(super) fn load_collection_with(
        &mut self,
        mut view: LibraryView,
        what: CollectionId,
        at: Option<Arc<str>>,
        ready: Option<Vec<LibraryItem>>,
    ) {
        let on_screen = view.current.as_ref() == Some(&what) && view.read_as == view.options.order;
        if let Some(loading) = view.loading.take_if(|_| on_screen) {
            // Back before the next album came: this one never left.
            self.bg.finish(loading.id);
            if loading.missed {
                view.news.photos.set();
            }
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
        let (first, want_tree, asked) = (view.current.is_none(), view.tree_due, what.clone());
        // The one on screen is only read again, and stays up until all of it is here.
        let quickly = view.current.as_ref() != Some(&what);
        let reader = self.library_readers.clone();
        let timed = self.perf.enabled().then(Instant::now);
        std::thread::spawn(move || {
            let _reader = reader;
            let tell = |loaded| {
                if tx.send(loaded).is_ok() {
                    wake();
                }
            };
            let took = |what: &str| {
                if let Some(t) = timed {
                    let (kind, ms) = (asked.kind(), t.elapsed().as_millis());
                    eprintln!("[perf] library: {kind}: {what} after {ms} ms");
                }
            };
            if first {
                // Before the reading, so that nothing can leave unnoticed in between. It takes a tenth of a
                // second when the library opens. Asking for the first photos at the same time doesn't bring
                // them any sooner: PhotoKit does one after the other (measured 2026-12-24).
                library.watch(wake.clone());
                took("watching");
            }
            let start = (quickly && ready.is_none())
                .then(|| library.opening(&asked, order, FIRST))
                .flatten();
            if let Some(start) = start.filter(|s| !s.items.is_empty()) {
                let known = start.items.len();
                tell(Loaded::First(start.list(), known));
                took("passed the first ones on");
            }
            // Also when that was all: a library only watches what it has listed in full.
            tell(Loaded::All(match ready {
                Some(items) => items,
                None => library.items(&asked, order),
            }));
            // For the line at the foot of the window. The tree is news enough to draw it again.
            crate::places::load();
            if want_tree {
                tell(Loaded::Tree(LibraryTree::read(|p| library.collections(p))));
            }
        });
        let missed = view.news.waiting() || view.loading.as_ref().is_some_and(|l| l.missed);
        view.news.forget_photos();
        view.loading = Some(Loading {
            missed,
            id,
            what,
            order,
            at,
            answer,
            since: self.now,
            said: false,
            turns: view.turns,
        });
        self.library_view = Some(view);
    }

    /// Put an album that has been read on screen.
    pub(super) fn poll_library_view(&mut self) {
        let trouble = self.library_trouble(self.now);
        let slide = self.slideshow.on.then_some(self.slideshow.interval);
        if let Some(lib) = &mut self.library {
            let saving = lib.saving_space(slide, self.now);
            if saving != std::mem::replace(&mut lib.said_saving, saving) && saving {
                self.show_toast("Saving disk space: move the mouse for full-quality photos");
            }
        }
        let reached = self
            .library
            .as_mut()
            .is_some_and(|l| std::mem::take(&mut l.reached));
        if let Some(view) = &mut self.library_view {
            if reached {
                view.said_trouble = None;
            }
            if !view.said_low_data && view.library.connection() == Connection::LowData {
                view.said_low_data = true;
                self.show_toast("Low Data Mode: photos aren't downloaded in full quality");
            } else if !view.said_low_space && view.library.disk_space() == DiskSpace::Low {
                view.said_low_space = true;
                self.show_toast("Low disk space: photos aren't downloaded in full quality");
            } else if let Some(trouble) = trouble.filter(|t| Some(*t) > view.said_trouble) {
                view.said_trouble = Some(trouble);
                self.show_toast(trouble.text());
            }
        }
        self.poll_library_rest();
        self.poll_bursts();
        self.poll_library_changes();
        self.poll_library_news();
        self.poll_library_answers();
        self.tick_newest_arrow();
        let Some(loading) = self.library_view.as_mut().and_then(|v| v.loading.as_mut()) else {
            return;
        };
        if !self.bg.is_current(loading.id) {
            // Something else was opened since. A library that never got to show anything goes, and
            // one that's on screen keeps its album until the other thing takes over.
            self.drop_library_load();
            return;
        }
        let (items, count, all) = match loading.answer.try_recv() {
            Ok(Loaded::All(items)) => {
                let count = items.len();
                (items, count, true)
            }
            // Someone who comes back to a photo further off waits for that one.
            Ok(Loaded::First(items, known))
                if loading
                    .at
                    .as_ref()
                    .is_none_or(|at| items.iter().any(|i| i.id == *at)) =>
            {
                (items, known, false)
            }
            Ok(_) => return self.poll_library_view(),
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
        let (since, clock) = (loading.since, self.perf.enabled().then(Instant::now));
        let kind = what.kind();
        // A list by date opens at its newest photo, wherever that is.
        let newest_last = read_as == LibraryOrder::OldestFirst && what.goes_by_date();
        let last = items.len().saturating_sub(1);
        let how = match &view.current {
            None => "the library opens",
            Some(current) if *current == what => "read again",
            Some(_) => "opened",
        };
        view.turns_here = loading.turns;
        view.rest = Some(Rest {
            answer: loading.answer,
            items_due: !all,
        });
        self.bg.finish(id);
        let first = view.current.is_none();
        let into_burst = !view.in_burst() && matches!(what, CollectionId::Burst(_));
        self.remember_place(&mut view);
        view.tree.reveal(&what);
        view.current = Some(what);
        view.read_as = read_as;
        view.going_to = None;
        view.leaving.clear();
        view.favorites.clear();
        view.up_since = Some(self.now);
        // All of the last album, that was. To a selection the whole library is one place.
        self.selection.all = None;

        let start = at
            .and_then(|at| items.iter().position(|i| i.id == at))
            .unwrap_or(if newest_last { last } else { 0 });
        let waiting = self.library.as_ref().map_or(0, |l| l.errands.len());
        self.show_album(view, items, start, Vec::new());
        if newest_last && start == last && start > 0 {
            // From there, there's only one way to go.
            self.playlist.step_to(start, Direction::Backward);
            self.request_prefetch();
        }
        self.scroll_thumbs_here();
        self.give_up_errands(waiting);
        if let Some(clock) = clock {
            let after = self.now.saturating_duration_since(since).as_millis();
            let held = clock.elapsed().as_millis();
            let part = if all { "all" } else { "first" };
            eprintln!(
                "[perf] library: {kind}, {how}: {part} {count} after {after} ms, \
                 {held} ms to put them in"
            );
            if let Some(view) = self.library_view.as_mut().filter(|_| !all) {
                view.timed = Some(Timed {
                    what: kind,
                    since,
                    first: (count, after),
                });
            }
        }
        if into_burst {
            self.say_how_to_leave_the_burst();
        }
        if first && self.windowed {
            // The way to everything else in the library, so it doesn't have to be looked for.
            self.panels.reveal();
            self.folder_tree_open = true;
            self.left_tab = crate::overlay::LeftTab::Folders;
            self.emit_panels_changed();
        }
    }

    /// What comes after the first photos: the others, in their places, and the tree.
    fn poll_library_rest(&mut self) {
        loop {
            let Some(view) = &mut self.library_view else {
                return;
            };
            let Some(rest) = &mut view.rest else {
                return;
            };
            match rest.answer.try_recv() {
                Ok(Loaded::Tree(mut tree)) => {
                    tree.keep_open(&view.tree);
                    if let Some(new) = &view.reveal {
                        tree.reveal(new);
                    }
                    if let Some(current) = &view.current {
                        tree.reveal(current);
                    }
                    let same = tree == view.tree;
                    view.tree = tree;
                    view.tree_due = view.again.is_some();
                    if !same {
                        self.emit_panels_changed();
                    }
                    self.count_bursts();
                }
                Ok(Loaded::All(items)) if rest.items_due && self.source.remote() => {
                    rest.items_due = false;
                    let going_to = view.going_to.take();
                    let timed = view.timed.take().map(|t| (t, items.len(), Instant::now()));
                    self.grow_album(items, going_to.is_none());
                    if let Some((t, count, clock)) = timed {
                        let after = self.now.saturating_duration_since(t.since).as_millis();
                        let held = clock.elapsed().as_millis();
                        eprintln!(
                            "[perf] library: {}: first {} after {} ms, all {count} after {after} ms, \
                             {held} ms to put them in",
                            t.what, t.first.0, t.first.1
                        );
                    }
                    match going_to {
                        Some(Going::To(when)) => self.go_to_date(self.content_gen, when),
                        Some(Going::Newest) => self.go_to_newest(),
                        None => {}
                    }
                }
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let lost = rest.items_due;
                    view.rest = None;
                    if lost {
                        self.only_whats_known();
                        self.show_toast("Couldn't list the whole album");
                    }
                    return self.read_once_more();
                }
            }
        }
    }

    /// The whole album, for a deck that has only the photos people see first. Those keep their places, so
    /// nothing on screen changes. When they don't, because something has changed in between, the deck starts
    /// over at the photo on screen, or (`may_wait`) with the next step when a video is playing.
    fn grow_album(&mut self, items: Vec<LibraryItem>, may_wait: bool) {
        let len = self.source.len();
        let known = |i: usize| self.source.stable_id(i);
        let same =
            items.len() == len && (0..len).all(|i| known(i).is_none_or(|id| *id == *items[i].id));
        let Some(view) = &mut self.library_view else {
            return;
        };
        // Something may have left between the two readings.
        view.changes_seen = None;
        if let (false, true, Some(of)) = (same, may_wait && self.video.is_some(), &view.current) {
            view.news.here = Some(crate::library_news::Fresh {
                of: of.clone(),
                turns: view.turns_here,
                what: items,
            });
            return;
        }
        if !same {
            let Some(mut view) = self.library_view.take() else {
                return;
            };
            self.remember_place(&mut view);
            let at = view.current.as_ref().and_then(|c| view.places.get(c));
            let start = at.and_then(|at| items.iter().position(|i| i.id == *at));
            let waiting = self.library.as_ref().map_or(0, |l| l.errands.len());
            let start = start.unwrap_or(0);
            self.with_descriptions_kept(|core| core.show_album(view, items, start, Vec::new()));
            self.give_up_errands(waiting);
            return;
        }
        let Some(files) = self.library.as_ref().map(|l| l.files.clone()) else {
            return;
        };
        view.newest.set(None);
        let first = (0..len).find(|&i| known(i).is_some()).unwrap_or(len);
        let end = (first..len).find(|&i| known(i).is_none()).unwrap_or(len);
        self.source = Arc::new(LibrarySource::new(items, files));
        self.selection_learns(0..first);
        self.selection_learns(end..len);
        // Someone may be waiting for one of them already.
        self.request_prefetch();
        self.refresh_title();
        self.emit_panels_changed();
    }

    /// The others never came. A place without a photo would wait for one forever.
    fn only_whats_known(&mut self) {
        let Some(view) = self.library_view.take() else {
            return;
        };
        let known = |i: &usize| self.source.stable_id(*i).is_some();
        let at = self.displayed_item.filter(known).unwrap_or(0);
        let start = (0..at).filter(known).count();
        let items = (0..self.source.len()).filter_map(|i| self.source.library_item(i).cloned());
        let items = items.collect();
        self.put_up_again(view, items, start, Vec::new(), None);
    }

    /// Put `items` on screen as the open album, at `start`. `errands` go on, for the photos at
    /// those places.
    fn show_album(
        &mut self,
        mut view: LibraryView,
        items: Vec<LibraryItem>,
        start: usize,
        errands: Vec<(usize, Errand)>,
    ) {
        if items.is_empty() {
            // An empty album is an album. Leaving the last one up would say it holds those photos.
            // Like any other album, it's not under a folder, and nothing in it is missing.
            (self.root, self.scan_root, self.recursive) = (PathBuf::new(), None, false);
            self.disc_fallback = None;
            self.library = None;
            self.empty_deck(Arc::new(LibrarySource::new(items, Arc::default())));
            let title = view.current.as_ref().and_then(|c| view.tree.get(c));
            if let Some(title) = title.map(crate::library_tree::title) {
                self.effects.push(contract::CoreEffect::SetTitle(title));
            }
            // A host with a native blank window says it there, for as long as the album is open.
            if !self.native_open {
                self.show_toast(match view.current {
                    Some(CollectionId::All) => "No photos in this library",
                    _ => "No photos in this album",
                });
            }
        } else {
            let files = Arc::default();
            let deck = Arc::new(LibrarySource::new(items, Arc::clone(&files)));
            let mut fetch = LibraryFetch::new(view.library.clone(), files, view.wake.clone());
            fetch.downloads = view.options.downloads;
            if let Some(before) = &self.library {
                // Photos that come by themselves say nothing about whether anyone is there.
                (fetch.touched, fetch.said_saving) = (before.touched, before.said_saving);
            }
            self.library = Some(fetch);
            // Their new pictures are turned already.
            let has = view.turns_here;
            for t in view.turned.extract_if(.., |t| t.number <= has) {
                let there = |&i: &usize| self.source.stable_id(i) == Some(&*t.photo);
                if let Some(item) = (0..self.source.len()).find(there) {
                    let was = self.rotations.remove(&item).unwrap_or_default();
                    let now = (0..t.turns).fold(was, |r, _| r.ccw());
                    if now != Rotation::default() {
                        self.rotations.insert(item, now);
                    }
                }
            }
            // Not under a folder, and nothing to remember: a library leaves no trace.
            self.install_playlist(deck, PathBuf::new(), None, false, start, false);
            if let Some(fetch) = &mut self.library {
                (fetch.deck, fetch.errands) = (Some(self.content_gen), errands);
            }
        }
        view.gone.clear();
        // Something may have left between the reading and now.
        view.changes_seen = None;
        self.library_view = Some(view);
        self.emit_panels_changed();
    }

    /// Look whether photos of the album on screen have left the library: someone deleted or hid
    /// them in Photos, or on their phone. The one on screen makes way for the next. Any other is
    /// only skipped for now, because taking it out starts the deck over: the picture on screen
    /// would go soft for a moment, and a video would stop. The next step does it
    /// ([`close_gaps`](Self::close_gaps)).
    fn poll_library_changes(&mut self) {
        let Some(view) = &mut self.library_view else {
            return;
        };
        let changes = Some(view.library.changes());
        let Some(album) = view.current.as_ref().filter(|_| self.source.remote()) else {
            return;
        };
        if std::mem::replace(&mut view.changes_seen, changes) == changes {
            return;
        }
        let left: HashSet<_> = view.library.gone(album).into_iter().collect();
        // One that was hidden may be back before anyone took a step.
        let gone = view.gone.len();
        let source = &self.source;
        let still = |&i: &usize| source.stable_id(i).is_some_and(|id| left.contains(id));
        let back: Vec<_> = view.gone.iter().copied().filter(|i| !still(i)).collect();
        view.gone.retain(still);
        if view.gone.len() < gone {
            self.selection_looks_again();
            for item in back {
                self.thumbs.failed.remove(&item); // its thumbnail may be made again
            }
            self.thumbs.forget_plan();
            self.request_prefetch();
            self.emit_panels_changed();
        }
        if left.is_empty() {
            return;
        }
        let Some(view) = &mut self.library_view else {
            return;
        };
        // Some changes are never answered. The photos that are gone say it as well.
        for asked in &mut self.library_changes {
            asked.note_gone(&left, &view.wake);
        }
        let new: Vec<usize> = (0..self.source.len())
            .filter(|&i| self.source.stable_id(i).is_some_and(|id| left.contains(id)))
            .filter(|&i| view.gone.insert(i))
            .collect();
        if new.is_empty() {
            return;
        }
        let gone = view.gone.clone();
        if new.iter().any(|&i| self.selection.contains(i)) {
            self.selection_looks_again();
        }
        let among = self.among_selected();
        let Some(view) = &self.library_view else {
            return;
        };
        let at = self.playlist.current();
        let is_gone = |i: Option<usize>| i.is_some_and(|i| gone.contains(&i));
        let shown = is_gone(self.displayed_item);
        let id = self.displayed_item.and_then(|i| self.source.stable_id(i));
        let ours = id.is_some_and(|id| view.leaving.contains(id));
        // The next one the way someone is going, or else the closest: people open a library at its newest
        // photo and walk back from there.
        let back = self.playlist.last_direction() == Direction::Backward;
        let to = (shown || is_gone(at)).then(|| {
            let at = at.unwrap_or(0);
            let (on, before) = (at..self.source.len(), (0..at).rev());
            let left = |i: &usize| match among {
                true => self.selection.contains(*i),
                false => !is_gone(Some(*i)),
            };
            match back {
                true => before.chain(on).find(left),
                false => on.chain(before).find(left),
            }
        });
        let mut lost = 0;
        if let Some(lib) = &mut self.library {
            lost = new.iter().map(|&i| lib.errands_for(i).len()).sum();
            // Its pictures may be here already, unread. They'd come up in the Thumbnails panel.
            lib.cancel_unless(|r| !gone.contains(&r.item));
            // Nor may the decoder go on with a file that's here.
            lib.staged.retain(|(i, _), _| !gone.contains(i));
            lib.files.keep(|i| !gone.contains(&i));
        }
        self.pending_uploads.retain(|o| !gone.contains(&o.key.item));
        for &item in &new {
            self.thumbs.forget(item);
        }
        if self.compare_pin.is_some_and(|pin| new.contains(&pin)) {
            self.clear_compare_pin();
        }
        self.emit_panels_changed();
        if let Some(to) = to {
            self.drop_gone(to);
            if shown && to.is_some() && !ours {
                self.show_toast("That photo is no longer here");
            }
        }
        self.give_up_errands(lost);
    }

    /// Whether this photo of the deck was deleted or hidden, so that nothing of it may show up.
    pub(super) fn left_the_library(&self, item: usize) -> bool {
        let view = self.library_view.as_ref();
        view.is_some_and(|v| v.gone.contains(&item))
    }

    /// The playlist has moved. If photos have left the library, this is the moment to take them out
    /// of the deck. Returns true when that has put the new photo up already.
    pub(super) fn close_gaps(&mut self, nav: Nav) -> bool {
        let Some(view) = self.library_view.as_ref().filter(|v| !v.gone.is_empty()) else {
            return false;
        };
        let Some(at) = self.playlist.current() else {
            return false;
        };
        let (len, here) = (self.source.len(), self.displayed_item);
        let ahead = (at..len).chain(0..at);
        let back = (0..=at).rev().chain((at + 1..len).rev());
        let only = self.among_selected();
        let other = |&i: &usize| {
            !view.gone.contains(&i) && Some(i) != here && (!only || self.selection.contains(i))
        };
        let to = match nav {
            Nav::Backward => back.into_iter().find(other),
            _ => ahead.into_iter().find(other),
        };
        match (to, here) {
            (Some(_), _) if here == Some(at) => false, // it didn't move
            (Some(_), _) => {
                self.drop_gone(to);
                true
            }
            (None, Some(here)) => {
                self.playlist.jump_to(here);
                false
            }
            (None, None) => false,
        }
    }

    /// Build the deck again without the photos that have left the library, at `to` (or empty).
    fn drop_gone(&mut self, to: Option<usize>) {
        let Some(view) = self.library_view.take() else {
            return;
        };
        let stays = |i: &usize| !view.gone.contains(i);
        let place = |i: usize| (0..i).filter(stays).count();
        let items = (0..self.source.len())
            .filter(stays)
            .map(|i| self.source.library_item(i).cloned().unwrap_or_default())
            .collect();
        // A copy of a photo that stays goes on.
        let errands = self
            .library
            .as_mut()
            .map(|l| std::mem::take(&mut l.errands));
        let errands = errands.into_iter().flatten();
        let errands = errands.map(|(i, e)| (place(i), e)).collect();
        let start = to.map_or(0, place);
        // The photo that comparing goes back to. The pinned one is found again by its id.
        let back = self.compare_return.filter(stays).map(place);
        self.put_up_again(view, items, start, errands, back);
    }

    /// The album on screen, with other photos in it.
    pub(super) fn put_up_again(
        &mut self,
        view: LibraryView,
        items: Vec<LibraryItem>,
        start: usize,
        errands: Vec<(usize, Errand)>,
        back: Option<usize>,
    ) {
        self.with_descriptions_kept(|core| core.show_album(view, items, start, errands));
        self.compare_return = back.filter(|_| self.compare_pin.is_some());
        self.scroll_thumbs_here();
    }

    /// The deck is another one, and the Thumbnails panel shows the photo on screen in it.
    fn scroll_thumbs_here(&mut self) {
        if self.thumbs_visible() {
            let at = self.playlist.current();
            if let Some(cmd) = at.and_then(|at| self.thumbs.follow.panel_opened(at)) {
                self.thumbs.pending_scroll = Some(cmd);
            }
        }
    }

    /// Whether an album is on its way, for the loading pie. Not for longer than people would watch
    /// one: a library can take its time, or never answer.
    pub(super) fn album_loading(&self, now: Instant) -> bool {
        self.library_view
            .as_ref()
            .and_then(|v| v.loading.as_ref())
            .is_some_and(|l| now.saturating_duration_since(l.since) < PIE_FOR)
    }

    /// What the window is called with `item` on screen. A library's photo often has no name. Then
    /// it's when it was taken, as Photos has it, or its album.
    pub(super) fn window_title(&self, item: usize) -> String {
        let name = self.source.name(item);
        if !name.is_empty() || !self.source.remote() {
            return title_for(name, item, self.source.len());
        }
        // Not a file name: a slash in it is just a slash.
        let date = self.library_date(item);
        let title = date.or_else(|| self.album_title()).unwrap_or_default();
        format!("{title} ({}/{})", item + 1, self.source.len())
    }

    /// The album that's open, for the line under the title. `None` outside of a library.
    pub fn album_title(&self) -> Option<String> {
        let view = self.library_view.as_ref()?;
        if view.in_burst() {
            return Some("Burst".into());
        }
        let album = view.tree.get(view.current.as_ref()?)?;
        Some(crate::library_tree::title(album))
    }

    /// Note the photo on screen as where its album was left.
    pub(super) fn remember_place(&self, view: &mut LibraryView) {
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
            .listed(view.heading_for())
            .and_then(|at| view.tree.step(at, dir))
            .cloned();
        match next {
            Some(next) => self.open_collection(next),
            None => self.show_toast("No more albums"),
        }
        true
    }

    /// Open Parent in a library: from an album to all photos, at the photo on screen. Returns false
    /// outside of one. From a burst it's back to the album.
    pub(super) fn climb_collection(&mut self) -> bool {
        if self.leave_burst() {
            return true;
        }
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
pub(super) mod tests;
