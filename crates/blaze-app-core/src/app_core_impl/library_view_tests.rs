//! Moving through a photo library's albums (task #88), with a library that can be slow, stuck or
//! empty. Its answers come from real threads, so the tests hold them back with a gate instead of
//! guessing at times.

use super::*;
use crate::app_core_impl::library_fetch::tests::{Recorder, Seen};
use crate::app_core_impl::test_support::{
    clipboard_text_effects, five_photos, rgba_full, test_core, Window,
};
use crate::library_fetch::Size;
use crate::library_fetch::{
    Connection, DiskSpace, Downloads, Event, PhotoProvider, Reach, Sink, Want,
};
use crate::library_view::Opening;
use blaze_core::RepKind;
use blaze_source::library::{Collection, LibraryItem, LibraryKind};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

/// All: a to f. Album 1: b, d. Folder { album 2: empty and doesn't say so, album 3: f, a }.
#[derive(Default)]
pub(in crate::app_core_impl) struct Fake {
    shut: Mutex<HashSet<CollectionId>>,
    opened: Condvar,
    asked: Mutex<Vec<(CollectionId, LibraryOrder)>>,
    /// Every request for a picture: its token, and whether it may use the internet.
    pictures: Mutex<Vec<(u64, Want, bool)>>,
    cancelled: Mutex<Vec<u64>>,
    /// Hidden or deleted since, and how often that was said.
    gone: Mutex<Vec<Arc<str>>>,
    changes: AtomicU64,
    /// The photos that pictures were asked for.
    whose: Mutex<Vec<String>>,
    /// Someone has made one more album.
    one_more: std::sync::atomic::AtomicBool,
    /// There's hardly any room on the disk.
    pub(in crate::app_core_impl) full: std::sync::atomic::AtomicBool,
    connection: Mutex<Connection>,
    /// A photo that wasn't there when the library was opened.
    arrived: std::sync::atomic::AtomicBool,
    /// How many photos it can tell at once. 0 = it has to read them all.
    quick: std::sync::atomic::AtomicUsize,
    /// How often it was asked where a photo was taken.
    spots_asked: std::sync::atomic::AtomicUsize,
    /// Every photo has a date, not only the second.
    dated: std::sync::atomic::AtomicBool,
    /// The oldest one is gone.
    shorter: std::sync::atomic::AtomicBool,
    /// And `a` is the newest, `n` aside.
    in_order: std::sync::atomic::AtomicBool,
    /// The second and third photo have changed places.
    swapped: std::sync::atomic::AtomicBool,
    /// The second photo is in the Shared Library, and how often it was asked about one.
    shared: std::sync::atomic::AtomicBool,
    shared_asked: std::sync::atomic::AtomicUsize,
    /// Someone has put the second photo's time right (1), and then its place (2).
    corrected: std::sync::atomic::AtomicUsize,
}

pub(in crate::app_core_impl) fn album(n: &str) -> CollectionId {
    CollectionId::Album(n.into())
}

impl Fake {
    fn shut(&self, which: CollectionId) {
        self.shut.lock().unwrap().insert(which);
    }

    fn open(&self, which: &CollectionId) {
        self.shut.lock().unwrap().remove(which);
        self.opened.notify_all();
    }

    /// What was asked for, and whether it may use the internet.
    pub(in crate::app_core_impl) fn pictures(&self) -> Vec<(Want, bool)> {
        let all = self.pictures.lock().unwrap();
        all.iter().map(|p| (p.1, p.2)).collect()
    }

    fn times_asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    /// These photos go, in every album. One letter each.
    pub(in crate::app_core_impl) fn lose(&self, ids: &str) {
        let ids = ids.chars().map(|c| Arc::from(c.to_string()));
        self.gone.lock().unwrap().extend(ids);
        self.changes.fetch_add(1, Ordering::Relaxed);
    }
}

impl PhotoProvider for Fake {
    fn start(&self, token: u64, id: &str, want: Want, reach: Reach, sink: &Sink) {
        let away = reach != Reach::Here;
        self.pictures.lock().unwrap().push((token, want, away));
        self.whose.lock().unwrap().push(id.to_owned());
        if matches!(want, Want::Quick | Want::Tile) {
            let picture = rgba_full(256, 192, 4032, 3024);
            sink.send(token, Event::Picture(Box::new(picture)));
        }
        if matches!(want, Want::Here | Want::Local) {
            sink.send(token, Event::Failed); // it's all in the cloud
        }
    }

    fn disk_space(&self) -> DiskSpace {
        match self.full.load(Ordering::Relaxed) {
            true => DiskSpace::Low,
            false => DiskSpace::Fair,
        }
    }

    fn connection(&self) -> Connection {
        *self.connection.lock().unwrap()
    }

    fn cancel(&self, token: u64) {
        self.cancelled.lock().unwrap().push(token);
    }
}

impl Fake {
    /// What's in an album, without waiting for anyone.
    fn list(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        let ids = match which {
            CollectionId::All if self.arrived.load(Ordering::Relaxed) => match order {
                LibraryOrder::NewestFirst => "nabcdef",
                LibraryOrder::OldestFirst => "fedcban",
            },
            CollectionId::All if self.swapped.load(Ordering::Relaxed) => "acbdef",
            CollectionId::All if order == LibraryOrder::NewestFirst => "abcdef",
            CollectionId::All if self.shorter.load(Ordering::Relaxed) => "edcba",
            CollectionId::All => "fedcba",
            c if *c == album("1") => "bd",
            c if *c == album("3") => "fa",
            _ => "",
        };
        let photo = |c: char| LibraryItem {
            id: c.to_string().into(),
            width: 4032,
            height: 3024,
            taken: match c {
                'n' if self.in_order.load(Ordering::Relaxed) => Some(86_400 * 300),
                c if self.in_order.load(Ordering::Relaxed) => Some(86_400 * (200 - c as i64)),
                'b' if self.corrected.load(Ordering::Relaxed) > 0 => Some(9),
                'b' => Some(5),
                c if self.dated.load(Ordering::Relaxed) => Some(86_400 * i64::from(c as u32)),
                _ => None,
            },
            kind: match c {
                'b' => LibraryKind::LivePhoto,
                'c' => LibraryKind::Video { seconds: 75 },
                _ => LibraryKind::Photo,
            },
            favorite: c == 'b',
            name: None,
        };
        ids.chars().map(photo).collect()
    }
}

impl PhotoLibrary for Fake {
    fn date_text(&self, taken: i64, _: Option<&str>) -> Option<String> {
        Some(format!("day {taken}"))
    }

    fn utc_offset(&self, _: i64, _: Option<&str>) -> i64 {
        -7 * 3600
    }

    fn taken_at(&self, id: &str) -> Option<(f64, f64)> {
        self.spots_asked.fetch_add(1, Ordering::Relaxed);
        (id == "b").then_some(match self.corrected.load(Ordering::Relaxed) {
            2 => (41.9028, 12.4964),
            _ => (49.3017, -123.1417),
        })
    }

    fn is_shared(&self, id: &str) -> bool {
        self.shared_asked.fetch_add(1, Ordering::Relaxed);
        id == "b" && self.shared.load(Ordering::Relaxed)
    }

    fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}

    fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    fn gone(&self, _: &CollectionId) -> Vec<Arc<str>> {
        self.gone.lock().unwrap().clone()
    }

    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection> {
        let c = |id, title: &str| Collection {
            id,
            title: title.into(),
            count: None,
            takes_photos: false,
        };
        match parent {
            None => vec![
                c(CollectionId::All, ""),
                c(album("1"), "2025/26"),
                c(CollectionId::Folder("f".into()), "Folder"),
            ],
            Some(_) => {
                let mut all = vec![c(album("2"), "Same name"), c(album("3"), "Same name")];
                if self.one_more.load(Ordering::Relaxed) {
                    all.push(c(album("4"), "New"));
                }
                all
            }
        }
    }

    fn opening(&self, which: &CollectionId, order: LibraryOrder, _: usize) -> Option<Opening> {
        let quick = self.quick.load(Ordering::Relaxed);
        let mut items = self.list(which, order);
        let others = items.len().saturating_sub(quick);
        let newest_last = order == LibraryOrder::OldestFirst && which.goes_by_date();
        (quick > 0).then(|| match newest_last {
            true => Opening {
                before: others,
                items: items.split_off(others),
                after: 0,
            },
            false => Opening {
                before: 0,
                items: items.drain(..quick.min(items.len())).collect(),
                after: others,
            },
        })
    }

    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        self.asked.lock().unwrap().push((which.clone(), order));
        let mut shut = self.shut.lock().unwrap();
        while shut.contains(which) {
            shut = self.opened.wait(shut).unwrap();
        }
        drop(shut);
        self.list(which, order)
    }
}

pub(in crate::app_core_impl) struct Rig {
    pub(in crate::app_core_impl) core: AppCore,
    pub(in crate::app_core_impl) fake: Arc<Fake>,
    seen: Arc<Mutex<Seen>>,
}

/// A folder is on screen, and the library is being opened over it.
fn opening() -> Rig {
    opening_with(|_| {})
}

fn opening_with(set: impl FnOnce(&Fake)) -> Rig {
    let fake = Arc::new(Fake::default());
    set(&fake);
    let mut core = test_core();
    core.source = five_photos();
    core.playlist = Playlist::new(5, 0).with_cursor(0);
    core.root = PathBuf::from("folder");
    core.ring = ResidentRing::new(24);
    core.fit = Some(FitBox {
        max_width: 2560,
        max_height: 1664,
    });
    let seen = Arc::new(Mutex::new(Seen::default()));
    core.renderer = Some(Box::new(Recorder(seen.clone())));
    core.open_library(
        fake.clone(),
        LibraryOptions::newest_first(),
        Arc::new(|| {}),
    );
    Rig { core, fake, seen }
}

pub(in crate::app_core_impl) fn opened() -> Rig {
    let mut r = opening();
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
    r
}

/// A library whose first `n` photos are up while the others are still being read.
pub(in crate::app_core_impl) fn opening_quickly(n: usize) -> Rig {
    let mut r = opening_with(|fake| {
        fake.quick.store(n, Ordering::Relaxed);
        fake.shut(CollectionId::All);
    });
    r.until(|r| r.at().0.is_some());
    r.pass(50);
    r
}

impl Rig {
    pub(in crate::app_core_impl) fn jump(&mut self, id: &str) {
        let core = &mut self.core;
        let at = (0..core.source.len()).find(|&i| core.source.stable_id(i) == Some(id));
        core.thumb_jump(at.unwrap());
    }

    /// The rest of the album comes, and there's one more than when it was opened.
    pub(in crate::app_core_impl) fn rest_comes_with_another(&mut self) {
        self.fake.arrived.store(true, Ordering::Relaxed);
        self.fake.open(&CollectionId::All);
        self.settle();
    }

    fn lists_albums(&self) -> bool {
        let rows = self.core.album_rows();
        rows.iter().any(|row| row.title == "2025/26")
    }

    fn until(&mut self, done: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            self.pass(1);
            assert!(Instant::now() < end, "it never came");
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Until nothing is being read any more, and the photo is up.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.reading() {
            self.pass(1);
            assert!(Instant::now() < end, "the album never came");
            std::thread::sleep(Duration::from_micros(200));
        }
        self.pass(50);
    }

    fn reading(&self) -> bool {
        let v = self.core.library_view.as_ref();
        v.is_some_and(|v| v.loading.is_some() || v.rest.is_some())
    }

    pub(in crate::app_core_impl) fn pass(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(8) {
            self.core.now += Duration::from_millis(8);
            self.core.tick();
        }
    }

    /// The album that's open, and the photo on screen: whose picture is really there.
    pub(in crate::app_core_impl) fn at(&self) -> (Option<CollectionId>, Option<String>) {
        let photo = self.seen.lock().unwrap().bound.map(|(id, _, _)| {
            assert_eq!(
                id.content_gen, self.core.content_gen,
                "another album's picture"
            );
            id.item
        });
        assert_eq!(photo, self.core.displayed_item);
        (
            self.core
                .library_view
                .as_ref()
                .and_then(|v| v.current.clone()),
            photo.and_then(|i| self.core.source.stable_id(i).map(str::to_owned)),
        )
    }

    fn step(&mut self, dir: i32) {
        self.core.open_sibling_cmd(dir);
        self.settle();
    }

    /// Every message that comes up in the next while.
    fn all_said(&mut self, ms: u64) -> Vec<String> {
        let mut all = Vec::new();
        for _ in 0..ms / 250 {
            self.pass(250);
            all.extend(self.core.toast_native.take().map(|t| t.message));
        }
        all
    }

    pub(in crate::app_core_impl) fn said(&self) -> Option<&str> {
        Some(self.core.toast_native.as_ref()?.message.as_str())
    }

    pub(in crate::app_core_impl) fn forward(&mut self) {
        self.core.advance(Nav::Forward);
        self.pass(50);
    }
}

#[test]
fn a_library_opens_at_its_first_photo_and_leaves_no_trace() {
    let mut r = opening();
    let before = r.core.settings.last_folder.clone();
    assert_eq!(r.core.source.len(), 5, "the folder stays until it's read");
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
    assert_eq!(r.core.source.len(), 6);
    assert!(r.core.library.is_some());
    assert_eq!(r.core.scan_root, None);
    assert_eq!(r.core.settings.last_folder, before);
    assert_eq!(r.fake.times_asked(), 1);
}

#[test]
fn next_folder_goes_through_the_albums_and_each_keeps_its_place() {
    let mut r = opened();
    r.forward();
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("c"));
    r.step(1);
    assert_eq!(r.at(), (Some(album("1")), Some("b".into())));
    r.forward();
    r.step(-1);
    assert_eq!(r.at(), (Some(CollectionId::All), Some("c".into())));
    r.step(1);
    assert_eq!(r.at(), (Some(album("1")), Some("d".into())));
    // An empty album is a place like any other: nothing on screen, and the keys go on.
    r.step(1);
    assert_eq!(r.at(), (Some(album("2")), None));
    assert!(r.core.source.is_empty());
    r.step(1);
    assert_eq!(r.at(), (Some(album("3")), Some("f".into())));
    // The end.
    r.step(1);
    assert_eq!(r.at(), (Some(album("3")), Some("f".into())));
}

#[test]
fn open_parent_goes_to_all_photos_at_the_photo_on_screen() {
    let mut r = opened();
    r.step(1);
    r.forward();
    r.core.open_parent_cmd();
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("d".into())));
    let asked = r.fake.times_asked();
    r.core.open_parent_cmd();
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("d".into())));
    assert_eq!(r.fake.times_asked(), asked, "there's nothing above it");
}

#[test]
fn quick_presses_add_up_and_only_the_last_album_shows() {
    let mut r = opened();
    r.fake.shut(album("1"));
    r.fake.shut(album("2"));
    r.core.open_sibling_cmd(1);
    r.core.open_sibling_cmd(1);
    r.core.open_sibling_cmd(1);
    r.settle();
    assert_eq!(r.at(), (Some(album("3")), Some("f".into())));
    r.fake.open(&album("1"));
    r.fake.open(&album("2"));
    std::thread::sleep(Duration::from_millis(20));
    r.pass(100);
    assert_eq!(r.at(), (Some(album("3")), Some("f".into())), "too late");
}

#[test]
fn whatever_was_opened_last_wins() {
    // A folder over an album that's still being read.
    let mut r = opened();
    r.fake.shut(album("1"));
    r.core.open_sibling_cmd(1);
    let (tx, rx) = std::sync::mpsc::channel();
    let progress = crate::scan::ScanProgress::new();
    r.core.arm_dir_scan(1, rx, progress, "x".into());
    r.pass(16);
    assert!(!r.reading());
    r.fake.open(&album("1"));
    std::thread::sleep(Duration::from_millis(20));
    r.pass(100);
    assert_eq!(
        r.at().0,
        Some(CollectionId::All),
        "the folder isn't here yet"
    );
    // And the folder takes over.
    drop(tx);
    r.core
        .rebuild_playlist(five_photos(), PathBuf::from("folder"), None, false, 0);
    r.pass(16);
    assert!(r.core.library_view.is_none());
    assert!(r.core.library.is_none(), "its fetcher is gone as well");

    // An album over a folder that's still being read.
    let mut r = opened();
    let (_tx, rx) = std::sync::mpsc::channel();
    let progress = crate::scan::ScanProgress::new();
    r.core.arm_dir_scan(1, rx, progress.clone(), "x".into());
    r.step(1);
    assert!(r.core.dir_scan.is_none());
    assert_eq!(r.at().0, Some(album("1")));
}

#[test]
fn a_library_that_never_opens_leaves_the_folder_alone() {
    let mut r = opening();
    r.fake.shut(CollectionId::All);
    // The first read may have got through before the gate shut: start over.
    r.core.open_library(
        r.fake.clone(),
        LibraryOptions::newest_first(),
        Arc::new(|| {}),
    );
    r.pass(20_000);
    assert!(r.reading());
    assert!(!r.core.source.remote());
    r.core.advance(Nav::Forward);
    assert_eq!(r.core.target_item, Some(1), "the keys work");
    let now = r.core.now;
    assert!(
        !r.core.album_loading(now),
        "nobody watches a pie for that long"
    );
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().0, Some(CollectionId::All), "late is fine");
}

#[test]
fn a_stuck_library_gets_no_more_than_a_few_threads() {
    let mut r = opened();
    for a in ["1", "2", "3"] {
        r.fake.shut(album(a));
    }
    let asked = r.fake.times_asked();
    for _ in 0..20 {
        r.core.open_collection(album("1"));
        r.core.open_collection(album("3"));
        r.pass(16);
    }
    assert!(Arc::strong_count(&r.core.library_readers) <= MAX_READERS + 1);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    // Opening the library once more is no way around it.
    for _ in 0..20 {
        r.core.open_library(
            r.fake.clone(),
            LibraryOptions::newest_first(),
            Arc::new(|| {}),
        );
        r.core.open_collection(album("1"));
        r.pass(16);
    }
    assert!(Arc::strong_count(&r.core.library_readers) <= MAX_READERS + 1);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    for a in ["1", "2", "3"] {
        r.fake.open(&album(a));
    }
    r.settle();
    assert!(r.fake.times_asked() <= asked + MAX_READERS);
    r.core.open_collection(CollectionId::All);
    r.settle();
    r.step(1);
    assert_eq!(r.at().1.as_deref(), Some("b"), "and it works again");
}

#[test]
fn turning_the_library_around_keeps_the_photo() {
    let mut r = opened();
    r.forward();
    r.core.set_library_order(LibraryOrder::OldestFirst);
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("b".into())));
    assert_eq!(r.core.displayed_item, Some(4));
    // An album has its own order, and nothing to read again.
    r.step(1);
    let asked = r.fake.times_asked();
    r.core.set_library_order(LibraryOrder::NewestFirst);
    r.settle();
    assert_eq!(r.fake.times_asked(), asked);
}

#[test]
fn turning_back_before_the_next_album_came_changes_nothing() {
    let mut r = opened();
    r.forward();
    r.forward();
    let (asked, deck) = (r.fake.times_asked(), r.core.content_gen);
    r.fake.shut(album("1"));
    r.core.open_sibling_cmd(1);
    r.core.open_sibling_cmd(-1);
    assert!(!r.reading());
    r.settle();
    r.fake.open(&album("1"));
    assert_eq!(r.at(), (Some(CollectionId::All), Some("c".into())));
    assert_eq!(r.core.content_gen, deck);
    assert!(r.fake.times_asked() <= asked + 1);
    // The same with Open Parent, and the next album still opens.
    r.fake.shut(album("1"));
    r.core.open_sibling_cmd(1);
    r.core.open_parent_cmd();
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("c".into())));
    r.fake.open(&album("1"));
    r.step(1);
    assert_eq!(r.at().0, Some(album("1")));
}

/// Albums share one provider, which knows a request by its token alone.
#[test]
fn no_two_requests_share_a_token() {
    let mut r = opened();
    for dir in [1, -1, 1, 1, 1] {
        r.step(dir);
        r.pass(400);
    }
    let pictures = r.fake.pictures.lock().unwrap();
    let tokens: HashSet<u64> = pictures.iter().map(|p| p.0).collect();
    assert!(pictures.len() > 10);
    assert_eq!(tokens.len(), pictures.len());
}

#[test]
fn how_much_is_downloaded_holds_for_every_album() {
    for (to, whole) in [(Downloads::Conserve, false), (Downloads::Automatic, true)] {
        let mut r = opened();
        r.core.set_library_downloads(to);
        r.fake.pictures.lock().unwrap().clear();
        for dir in [1, 1, 1, -1, -1] {
            r.step(dir);
            r.pass(1200);
        }
        r.core.open_parent_cmd();
        r.settle();
        r.pass(1200);
        let pictures = r.fake.pictures.lock().unwrap();
        assert_eq!(pictures.iter().any(|p| p.1 == Want::Full), whole, "{to:?}");
        assert_ne!(
            pictures.iter().any(|p| p.1 == Want::Middle),
            whole,
            "{to:?}"
        );
    }
}

/// Settings apply to the library that's open.
#[test]
fn the_setting_reaches_the_open_library() {
    let mut r = opened();
    let to = Downloads::Full;
    r.core.set_library_downloads(to);
    assert_eq!(r.core.library_view.as_ref().unwrap().options.downloads, to);
    assert_eq!(r.core.library.as_ref().unwrap().downloads, to);
}

#[test]
fn a_photo_just_deleted_doesnt_call_off_opening_the_library() {
    let mut r = opened();
    r.core
        .rebuild_playlist(five_photos(), PathBuf::from("folder"), None, false, 0);
    r.fake.shut(CollectionId::All);
    r.core.pending_delete = Some((r.core.now + Duration::from_millis(300), 0));
    r.core.open_library(
        r.fake.clone(),
        LibraryOptions::newest_first(),
        Arc::new(|| {}),
    );
    r.pass(1000);
    assert_eq!(
        r.core.source.len(),
        4,
        "the deleted photo is gone from its folder"
    );
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
}

/// The order was changed on the way to an album that never came. The deck to go back to is still in
/// the old one.
#[test]
fn turning_the_library_around_counts_when_going_back_to_it() {
    let mut r = opened();
    r.forward();
    r.core.set_library_order(LibraryOrder::OldestFirst);
    r.settle();
    r.core.advance(Nav::Backward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("c"));
    r.fake.shut(album("1"));
    r.core.open_sibling_cmd(1);
    r.core.set_library_order(LibraryOrder::NewestFirst);
    r.core.open_sibling_cmd(-1);
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("c".into())));
    assert_eq!(r.core.source.stable_id(0), Some("a"), "newest first");
    r.fake.open(&album("1"));
}

#[test]
fn a_photo_without_a_name_goes_by_its_date_or_its_album() {
    let mut r = opened();
    let title = |r: &mut Rig| {
        let mut titles = r.core.effects.drain(..).filter_map(|e| match e {
            contract::CoreEffect::SetTitle(t) => Some(t),
            _ => None,
        });
        titles.next_back()
    };
    r.forward();
    assert_eq!(title(&mut r).as_deref(), Some("day 5 (2/6)"));
    assert_eq!(r.core.album_title().as_deref(), Some("All Photos"));
    r.forward();
    assert_eq!(title(&mut r).as_deref(), Some("All Photos (3/6)"));
    r.step(1);
    assert_eq!(title(&mut r).as_deref(), Some("day 5 (1/2)"));
    assert_eq!(r.core.album_title().as_deref(), Some("2025/26"));
}

#[test]
fn a_copy_that_another_album_calls_off_is_said() {
    let mut r = opened();
    r.core.native_toast = true;
    r.core.copy_image();
    r.pass(50);
    r.step(1);
    let toast = r.core.toast_native.as_ref().map(|t| t.message.as_str());
    assert_eq!(toast, Some("Couldn't get the original photo"));
}

#[test]
fn choosing_to_conserve_space_stops_the_download_under_way() {
    let mut r = opened();
    r.pass(1000);
    let whole = |r: &Rig| {
        let all = r.fake.pictures.lock().unwrap();
        let whole = all.iter().filter(|p| p.1 == Want::Full);
        whole.map(|p| p.0).collect::<Vec<_>>()
    };
    let before = whole(&r);
    assert_eq!(before.len(), 1);
    r.core.set_library_downloads(Downloads::Conserve);
    r.pass(1000);
    assert_eq!(whole(&r), before, "no more of them");
    assert!(r.fake.cancelled.lock().unwrap().contains(&before[0]));
    let all = r.fake.pictures.lock().unwrap();
    assert!(
        all.iter().any(|p| p.1 == Want::Middle),
        "the one in between"
    );
}

#[test]
fn details_say_what_the_library_knows_without_the_file() {
    let mut r = opened();
    let rows = |r: &Rig| {
        let rows = r.core.exif_rows();
        let text = |row| match row {
            DetailRow::Pair { label, value } => format!("{label}: {value}"),
            DetailRow::Span { text, .. } => text,
            _ => "?".into(),
        };
        rows.into_iter().map(text).collect::<Vec<_>>()
    };
    r.forward();
    let live = [
        "Kind: Live Photo",
        "Taken: day 5",
        "Place: Coal Harbour, Vancouver",
        "Favorite: Yes",
    ];
    assert_eq!(rows(&r)[..4], live);
    assert!(rows(&r).contains(&"Dimensions: 4032 × 3024".into()));
    r.forward();
    assert_eq!(rows(&r)[..2], ["Kind: Video", "Length: 1:15"]);
}

/// Its file is no picture, and fetching it could mean gigabytes. Until videos play, their still has
/// to do, and only from what's on the computer.
#[test]
fn a_video_brings_nothing_from_the_internet() {
    let mut r = opened();
    r.forward();
    r.forward();
    r.fake.pictures.lock().unwrap().clear();
    r.pass(400);
    r.core.view.zoom = 2.0;
    r.pass(400);
    r.core.copy_image();
    r.pass(400);
    let pictures = r.fake.pictures.lock().unwrap();
    assert!(pictures.iter().any(|p| p.1 == Want::Middle), "{pictures:?}");
    assert!(!pictures.iter().any(|p| p.2), "{pictures:?}");
}

#[test]
fn copied_details_say_what_the_panel_says() {
    let mut r = opened();
    r.forward();
    r.core.dispatch_action(Action::CopyImageDetails);
    let copied = clipboard_text_effects(&r.core)
        .pop()
        .expect("it's copied")
        .0;
    let lines: Vec<_> = copied.lines().collect();
    let live = [
        "Kind: Live Photo",
        "Taken: day 5",
        "Place: Coal Harbour, Vancouver",
        "Favorite: Yes",
    ];
    assert_eq!(lines[..4], live, "{copied}");
}

/// A video refuses to be copied, and what was asked for before is still wanted.
#[test]
fn a_copy_thats_refused_calls_nothing_off() {
    let mut r = opened();
    r.forward();
    r.core.dispatch_action(Action::Copy);
    r.pass(50);
    r.forward();
    r.core.dispatch_action(Action::Copy);
    r.core.dispatch_action(Action::CopyImageText);
    assert_eq!(r.core.library.as_ref().unwrap().errands.len(), 1);
}

/// Someone deletes a photo on their phone while another one is on screen here.
#[test]
fn a_photo_that_goes_elsewhere_leaves_the_one_on_screen_alone() {
    let mut r = opened();
    let (deck, up) = (r.core.content_gen, r.seen.lock().unwrap().bound);
    r.fake.whose.lock().unwrap().clear();
    r.fake.lose("bf");
    r.pass(2000);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    assert_eq!(r.core.content_gen, deck, "nothing started over");
    assert_eq!(r.seen.lock().unwrap().bound, up);
    // Another window size needs every picture again.
    r.core.fit = Some(FitBox {
        max_width: 1280,
        max_height: 800,
    });
    r.core.invalidate_geometry();
    r.core.request_prefetch();
    r.pass(500);
    let whose = r.fake.whose.lock().unwrap().concat();
    assert!(whose.contains('c'), "asked for {whose}");
    assert!(!whose.contains(['b', 'f']), "asked for {whose}");
    // The next step passes it, and the count is right again.
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("c"));
    assert_eq!(r.core.source.len(), 4);
    r.forward();
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("e"));
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("a"));
}

#[test]
fn the_photo_on_screen_makes_way_for_the_next_one() {
    let mut r = opened();
    r.core.native_toast = true;
    r.forward();
    r.fake.lose("b");
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("c"));
    assert_eq!(r.said(), Some("That photo is no longer here"));
    // The last one has no next.
    for _ in 0..3 {
        r.forward();
    }
    assert_eq!(r.at().1.as_deref(), Some("f"));
    r.fake.lose("f");
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("e"));
    // And with none left, the album is empty, and still an album.
    r.fake.lose("acde");
    r.pass(50);
    assert_eq!(r.at(), (Some(CollectionId::All), None));
    assert!(r.core.source.is_empty());
    assert_eq!(r.said(), Some("No photos in this library"));
    r.fake.gone.lock().unwrap().clear();
    r.step(1);
    assert_eq!(r.at(), (Some(album("1")), Some("b".into())));
}

/// Every set of photos that can go, every way to move on, from every photo that's left.
#[test]
fn no_way_of_moving_shows_a_photo_thats_gone() {
    for gone in 1..63u32 {
        let left: Vec<usize> = (0..6).filter(|i| gone & (1 << i) == 0).collect();
        let name = |i: usize| char::from(b'a' + i as u8).to_string();
        let ids: String = (0..6).filter(|i| gone & (1 << i) != 0).map(name).collect();
        for (n, &from) in left.iter().enumerate() {
            for nav in [Nav::Forward, Nav::Backward, Nav::Random, Nav::RandomPrev] {
                let mut r = opened();
                r.core.thumb_jump(from);
                r.pass(16);
                r.fake.lose(&ids);
                r.pass(16);
                let deck = r.core.content_gen;
                assert_eq!(r.at().1, Some(name(from)), "{ids} went");
                let about = format!("{ids} went, {nav:?} from {}", name(from));
                r.core.advance(nav);
                r.pass(50);
                let to = r.at().1.unwrap();
                assert!(left.iter().any(|&i| name(i) == to), "{about}: {to}");
                let step = match nav {
                    Nav::Forward => Some(1),
                    Nav::Backward => Some(left.len() - 1),
                    _ => None,
                };
                if let Some(step) = step {
                    assert_eq!(to, name(left[(n + step) % left.len()]), "{about}");
                } else if left.len() > 1 {
                    assert_ne!(to, name(from), "{about}: a key that does nothing");
                }
                if left.len() == 1 {
                    assert_eq!(r.core.content_gen, deck, "{about}: nowhere to go");
                } else {
                    assert_eq!(r.core.source.len(), left.len(), "{about}");
                }
            }
        }
    }
}

#[test]
fn a_thumbnail_of_a_photo_thats_gone_goes_too() {
    let mut r = opened();
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.core.thumbs.viewport = Some(((0, 5), (0, 5)));
    let end = Instant::now() + Duration::from_secs(10);
    while r.core.thumbs.cache.len() < 6 {
        r.pass(8);
        std::thread::sleep(Duration::from_micros(200));
        assert!(Instant::now() < end, "the strip never filled");
    }
    r.fake.whose.lock().unwrap().clear();
    r.fake.lose("d");
    r.pass(3000);
    assert!(r.core.thumbs.cache.get(3).is_none(), "its picture is gone");
    assert!(r.core.thumbs.failed.contains(&3), "and it isn't loading");
    assert!(r.core.thumbs.cache.get(4).is_some(), "the others stay");
    let whose = r.fake.whose.lock().unwrap().concat();
    assert!(!whose.contains('d'), "and nobody asks for another");
    // It's back for a moment, and so is its thumbnail.
    r.fake.gone.lock().unwrap().clear();
    r.fake.changes.fetch_add(1, Ordering::Relaxed);
    let end = Instant::now() + Duration::from_secs(10);
    while r.core.thumbs.cache.get(3).is_none() {
        r.pass(8);
        std::thread::sleep(Duration::from_micros(200));
        assert!(Instant::now() < end, "it never came back");
    }
    r.fake.lose("d");
    r.pass(50);
    // Clicking the empty place shows the photo after it.
    r.core.thumb_jump(3);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("e"));
    assert_eq!(r.core.source.len(), 5);
    assert!(
        r.core.thumbs.pending_scroll.is_some(),
        "the strip comes along"
    );
}

#[test]
fn a_copy_goes_on_when_other_photos_leave() {
    let mut r = opened();
    r.forward();
    r.forward();
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("d"));
    r.core.dispatch_action(Action::Copy);
    r.pass(50);
    r.fake.lose("a");
    r.pass(50);
    r.forward();
    let waiting = |r: &Rig| {
        let lib = r.core.library.as_ref().unwrap();
        let ids = lib.errands.iter().map(|e| r.core.source.stable_id(e.0));
        ids.flatten().collect::<String>()
    };
    assert_eq!(waiting(&r), "d", "in its new place");
    assert_eq!(r.core.source.len(), 5);
    // Its own photo can't be copied any more once it's gone, and that's said right away.
    r.core.native_toast = true;
    r.fake.lose("d");
    r.pass(50);
    assert_eq!(waiting(&r), "");
    assert_eq!(r.said(), Some("Couldn't get the original photo"));
}

#[test]
fn comparing_with_a_photo_thats_gone_ends() {
    let mut r = opened();
    r.core.compare_pin = Some(1);
    r.core.compare_pin_id = Some(r.core.item_id(1));
    r.fake.lose("b");
    r.pass(50);
    assert_eq!(r.core.compare_pin, None);
    assert_eq!(r.at().1.as_deref(), Some("a"));
}

/// An album that was read just before the photo went.
#[test]
fn an_album_that_comes_late_doesnt_bring_it_back() {
    let mut r = opened();
    r.fake.lose("b");
    r.step(1);
    assert_eq!(r.at(), (Some(album("1")), Some("d".into())));
}

/// A change that says nothing new costs nothing more than a look.
#[test]
fn a_change_elsewhere_doesnt_touch_the_deck() {
    let mut r = opened();
    let deck = r.core.content_gen;
    r.fake.lose("z");
    r.pass(50);
    r.forward();
    assert_eq!(r.core.content_gen, deck);
    assert_eq!(r.core.source.len(), 6);
}

/// Its tile was on its way, and is here when the photo goes.
#[test]
fn a_thumbnail_thats_already_here_goes_with_its_photo() {
    let mut r = opened();
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    r.core.thumbs.viewport = Some(((0, 5), (0, 5)));
    r.core.thumbs.plan_again(6, true, |_| false);
    r.pass(8);
    let tiles = r.fake.pictures.lock().unwrap();
    assert!(tiles.iter().any(|p| p.1 == Want::Tile), "it was asked for");
    drop(tiles);
    r.fake.lose("d");
    let end = Instant::now() + Duration::from_secs(10);
    while r.core.thumbs.cache.len() < 5 {
        r.pass(8);
        std::thread::sleep(Duration::from_micros(200));
        assert!(Instant::now() < end, "the others came");
    }
    std::thread::sleep(Duration::from_millis(20));
    r.pass(100);
    assert!(r.core.thumbs.cache.get(3).is_none());
}

/// Someone hides the next photo while its original, already here, is still being decoded.
#[test]
fn a_photo_that_was_being_decoded_doesnt_come_back() {
    let mut r = opened();
    r.core.thumbs.enable();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    let whole = |r: &Rig, item| {
        let (epoch, deck) = (r.core.epoch, r.core.content_gen);
        let img = rgba_full(256, 192, 4032, 3024);
        Outcome::synthetic(item, epoch, deck, RepKind::Original, Ok(img))
    };
    r.core.library.as_mut().unwrap().staged = [((3, RepKind::Original), Size::Full)].into();
    r.fake.lose("d");
    r.pass(8);
    let lib = r.core.library.as_ref().unwrap();
    assert!(!lib.staged.contains_key(&(3, RepKind::Original)));
    for item in [3, 4] {
        let whole = whole(&r, item);
        r.core.pending_uploads.push(whole);
    }
    r.pass(8);
    let end = Instant::now() + Duration::from_secs(10);
    while r.core.thumbs.cache.get(4).is_none() {
        r.pass(8);
        std::thread::sleep(Duration::from_micros(200));
        assert!(Instant::now() < end, "the other one came");
    }
    std::thread::sleep(Duration::from_millis(20));
    r.pass(50);
    assert!(r.core.thumbs.cache.get(3).is_none());
    assert!(r.core.ring.original_slot(3).is_none());
}

/// Hidden photos don't count, and what's selected stays among itself.
#[test]
fn a_selected_photo_thats_gone_doesnt_count() {
    let mut r = opened();
    for item in [0, 3] {
        r.core.click_selected(item, false);
    }
    r.fake.lose("d");
    r.pass(8);
    assert_eq!(*r.core.selection.items(), [0]);
    r.core.select_all();
    assert_eq!(*r.core.selection.items(), [0, 1, 2, 4, 5]);
    for item in [1, 2, 4, 5] {
        r.core.click_selected(item, false);
    }
    r.core.click_selected(0, false);
    assert!(!r.core.selection_state().files && r.core.selection.is_empty());
    // It's back before anyone has moved on, selected as before.
    r.fake.gone.lock().unwrap().clear();
    r.fake.changes.fetch_add(1, Ordering::Relaxed);
    r.pass(8);
    assert_eq!(*r.core.selection.items(), [3]);
    // The selected ones only, and the one on screen goes: on to the other, past those between.
    let mut r = opened();
    r.core.native_thumbs = true;
    for item in [0, 3] {
        r.core.click_selected(item, false);
    }
    r.core.dispatch_action(Action::ShowSelected);
    assert!(r.core.among_selected());
    r.fake.lose("a");
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("d"));
}

#[test]
fn comparing_goes_back_and_forth_while_another_photo_goes() {
    let mut r = opened();
    r.core.compare_pin = Some(1);
    r.core.compare_pin_id = Some(r.core.item_id(1));
    r.core.thumb_jump(4);
    r.pass(50);
    r.fake.lose("ac");
    r.pass(50);
    for photo in ["b", "e", "b", "e"] {
        r.core.dispatch_action(Action::CompareToggle);
        r.pass(50);
        assert_eq!(r.at().1.as_deref(), Some(photo));
    }
}

/// The left panel lists the albums, and clicking around in it works like in a list of folders.
#[test]
fn the_panel_shows_the_albums() {
    let mut r = opened();
    r.core.native_tree = true;
    r.core.native_open = true;
    assert!(r.core.library_open() && r.core.empty_album().is_none());
    let shown = |r: &Rig| -> Vec<(String, bool)> {
        let rows = r.core.album_rows();
        rows.into_iter().map(|l| (l.title, l.current)).collect()
    };
    let row = |name: &str, here| (name.to_string(), here);
    let closed = [
        row("All Photos", true),
        row("2025/26", false),
        row("Folder", false),
    ];
    assert_eq!(shown(&r), closed);
    let folder = r.core.album_rows()[2].id.clone();
    r.core.library_toggle(&folder);
    assert_eq!(shown(&r).len(), 5);
    r.core.library_toggle(&folder);
    assert_eq!(shown(&r), closed);
    r.core.open_collection(album("1"));
    r.settle();
    assert_eq!(shown(&r)[1], row("2025/26", true));
    // An empty album says so. It isn't the blank window with its Open buttons.
    r.core.open_collection(album("2"));
    r.settle();
    assert_eq!(r.core.empty_album(), Some("No Photos in This Album"));
    assert!(r.core.library_open());
    assert!(!r.core.open_panel_visible());
    // Another place takes over, and its folders are back.
    r.core
        .rebuild_playlist(five_photos(), PathBuf::from("photos"), None, false, 0);
    assert!(!r.core.library_open() && r.core.album_rows().is_empty());
}

#[test]
fn the_window_hears_of_every_panel_that_comes_or_goes_in_a_library() {
    let mut r = opened();
    let mut window = Window::of(&mut r.core);
    window.tab_works_with_any_panels(&mut r.core);
    window.any_order_works(&mut r.core);
}

/// Opening the library again reads it again, and goes on watching the one that's open meanwhile.
#[test]
fn opening_the_library_again_keeps_what_is_open() {
    let mut r = opened();
    r.step(1);
    let again = |r: &mut Rig| {
        let (fake, options) = (r.fake.clone(), LibraryOptions::newest_first());
        r.core.open_library(fake, options, Arc::new(|| {}));
    };
    r.fake.shut(CollectionId::All);
    again(&mut r);
    let end = Instant::now() + Duration::from_secs(10);
    while r.fake.times_asked() < 3 {
        assert!(Instant::now() < end, "nobody read it again");
        std::thread::yield_now();
    }
    r.pass(100);
    assert!(r.core.library_open(), "the panel keeps its albums");
    assert_eq!(r.at(), (Some(album("1")), Some("b".into())));
    // Something else is opened, and turns out to have nothing in it.
    let (id, _) = r.core.bg.begin(OpKind::DirScan, r.core.now);
    r.pass(100);
    r.core.bg.finish(id);
    r.fake.lose("b");
    r.pass(100);
    assert_eq!(r.at(), (Some(album("1")), Some("d".into())), "b was hidden");
    r.fake.open(&CollectionId::All);
    let folder = CollectionId::Folder("f".into());
    r.core.library_toggle(&folder);
    r.fake.one_more.store(true, Ordering::Relaxed);
    again(&mut r);
    r.settle();
    assert_eq!(r.at().0, Some(CollectionId::All));
    assert_eq!(r.fake.times_asked(), 4);
    let rows = r.core.album_rows();
    assert_eq!(rows.len(), 6, "an open folder stays open: {rows:?}");
    assert_eq!(rows[5].title, "New", "the list of albums is new too");
}

#[test]
fn an_empty_album_leaves_the_computer_alone_and_the_selection_as_it_was() {
    let mut r = opened();
    r.core.toggle_selected();
    assert_eq!(r.core.selection.len(), 1);
    assert!(!r.core.targets.is_empty());
    r.core.open_collection(album("2"));
    r.settle();
    assert_eq!(r.core.empty_album(), Some("No Photos in This Album"));
    r.pass(1000);
    assert!(!r.core.work_pending(), "nothing to wait for");
    r.core.open_collection(CollectionId::All);
    r.settle();
    assert_eq!(r.core.selection.len(), 1, "still selected");
}

#[test]
fn an_empty_library_has_nothing_to_do_with_the_folder_before_it() {
    let mut r = opening();
    r.core.scan_root = Some(PathBuf::from("folder"));
    r.core.recursive = true;
    // The first album is one without photos.
    let v = r.core.library_view.take().unwrap();
    let (library, options, wake) = (v.library.clone(), v.options, v.wake.clone());
    drop(v);
    let v = LibraryView::new(library, options, wake);
    r.core.load_collection(v, album("2"), None);
    r.settle();
    assert!(r.core.empty_album().is_some());
    assert_eq!((&r.core.scan_root, r.core.recursive), (&None, false));
    assert_eq!(r.core.root, PathBuf::new());
    r.core.effects.clear();
    r.core.toggle_recursive();
    let scans = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    assert!(!r.core.effects.iter().any(scans));
}

/// Listing a large library takes half a second. Its first photo is up long before that, and nothing on
/// screen changes when the others come.
#[test]
fn a_library_opens_with_its_first_photos_and_the_others_follow() {
    let mut r = opening_quickly(3);
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
    assert_eq!(
        r.core.source.len(),
        6,
        "it knows how many before it knows which"
    );
    assert_eq!(r.core.source.stable_id(3), None);
    let rows = r.core.album_rows();
    let titles: Vec<_> = rows.iter().map(|row| &*row.title).collect();
    assert_eq!(
        titles,
        ["All Photos", "Favorites"],
        "the others are still being read"
    );
    r.forward();
    r.core.toggle_selected();
    let (deck, slot) = (r.core.content_gen, r.core.ring.slot_for(1));
    assert!(slot.is_some());
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("b"));
    assert_eq!((r.core.source.len(), r.core.playlist.len()), (6, 6));
    assert_eq!(r.core.content_gen, deck, "it grew in place");
    assert_eq!(r.core.ring.slot_for(1), slot);
    assert!(r.core.is_selected(1));
    assert!(r.lists_albums());
    r.fake.lose("e");
    r.pass(50);
    let gone = &r.core.library_view.as_ref().unwrap().gone;
    assert_eq!(gone.len(), 1, "the ones that followed are watched too");
}

/// A photo has come in between, so the others don't fit behind the first ones.
#[test]
fn first_photos_that_dont_match_any_more_leave_someone_where_they_are() {
    let mut r = opening_quickly(3);
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("b"));
    r.fake.arrived.store(true, Ordering::Relaxed);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("b"));
    assert_eq!(r.core.source.len(), 7);
    assert_eq!(r.core.displayed_item, Some(2));
}

/// Two in the middle have changed places. Their pictures are in memory under their old numbers.
#[test]
fn first_photos_in_another_order_start_over() {
    let mut r = opening_quickly(4);
    let deck = r.core.content_gen;
    r.fake.swapped.store(true, Ordering::Relaxed);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_ne!(r.core.content_gen, deck);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("c"));
}

#[test]
fn a_refresh_never_makes_an_album_shorter_for_a_moment() {
    let mut r = opened();
    r.fake.quick.store(3, Ordering::Relaxed);
    r.fake.shut(CollectionId::All);
    r.core.dispatch_action(Action::Refresh);
    for _ in 0..50 {
        r.pass(10);
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(r.core.source.len(), 6);
    }
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!((r.core.source.len(), r.fake.times_asked()), (6, 2));
    // One that's still coming in needs no refreshing.
    let mut r = opening_quickly(3);
    r.core.dispatch_action(Action::Refresh);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!((r.core.source.len(), r.fake.times_asked()), (6, 1));
}

/// Coming back to a photo further down: the first ones are no use then.
#[test]
fn a_photo_further_down_is_waited_for() {
    let mut r = opened();
    for _ in 0..4 {
        r.forward();
    }
    assert_eq!(r.at().1.as_deref(), Some("e"));
    r.fake.quick.store(3, Ordering::Relaxed);
    r.step(1);
    assert_eq!(r.at(), (Some(album("1")), Some("b".into())));
    r.fake.shut(CollectionId::All);
    r.core.open_sibling_cmd(-1);
    for _ in 0..50 {
        r.pass(10);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(r.at().0, Some(album("1")), "not the wrong photo first");
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("e".into())));
}

/// Someone has a quick look at another album, or thinks better of it, while the rest is on its way.
#[test]
fn an_album_gets_its_rest_whatever_happens_in_between() {
    // They never got to the other one.
    let mut r = opening_quickly(3);
    r.fake.shut(album("1"));
    r.core.open_collection(album("1"));
    r.pass(20);
    r.core.open_collection(CollectionId::All);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(
        (r.at().0, r.core.source.len()),
        (Some(CollectionId::All), 6)
    );
    // They did. Its deck gets nothing from the first one.
    let mut r = opening_quickly(3);
    r.core.open_collection(album("1"));
    r.until(|r| r.at().0 == Some(album("1")));
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!((r.at().0, r.core.source.len()), (Some(album("1")), 2));
    assert!(r.lists_albums());
    // Something else altogether.
    let mut r = opening_quickly(3);
    r.core
        .rebuild_playlist(five_photos(), PathBuf::from("folder"), None, false, 0);
    r.fake.open(&CollectionId::All);
    for _ in 0..50 {
        r.core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(r.core.source.len(), 5);
}

/// The owner's wish: photos without a name have their date under the thumbnail, in short.
#[test]
fn thumbnails_say_when_a_photo_was_taken() {
    let r = opened();
    assert_eq!(
        r.core.thumbnail_name(1),
        "1969-12-31 17:00",
        "on the local clock"
    );
    assert_eq!(r.core.thumbnail_day(1).as_deref(), Some("1969-12-31"));
    assert_eq!(r.core.thumbnail_name(0), "", "nobody knows when");
    assert_eq!(r.core.thumbnail_day(0), None);
}

/// The owner's idea (task #268): the dates go by in one place while someone moves fast.
#[test]
fn the_date_goes_by_while_a_key_is_held() {
    use crate::settings::PassingDate;
    // To and fro: there are only six, and it stops at the ends.
    let held = |r: &mut Rig, ms: u64| {
        r.core.hold_start = Some(r.core.now);
        for _ in 0..ms / 8 {
            let at = r.core.playlist.current().unwrap();
            let key = match r.core.held.values().next() {
                Some(Action::Next) if at + 1 == r.core.source.len() => Some(Action::Prev),
                Some(Action::Prev) if at == 0 => Some(Action::Next),
                None => Some(Action::Next),
                _ => None,
            };
            if let Some(action) = key {
                r.core.held.insert(crate::BlazeKey::Space, action);
            }
            r.pass(8);
        }
    };
    let mut r = opening_with(|fake| fake.dated.store(true, Ordering::Relaxed));
    r.settle();
    r.core.shows_dates = true;
    r.pass(1000);
    assert_eq!(r.core.date_passing(), None, "nobody is moving");
    r.forward();
    assert_eq!(r.core.date_passing(), None, "one step isn't fast");
    r.core.info_line = true;
    r.pass(50);
    assert!(r.core.info_line_visible());
    held(&mut r, 1500);
    assert!(!r.core.info_line_visible(), "the date takes its place");
    let here = r.core.displayed_item.unwrap();
    let date = r.core.date_passing().unwrap();
    assert_eq!((date.len(), Some(date)), (16, r.core.library_stamp(here)));
    r.core.settings.passing_date = PassingDate::Off;
    assert_eq!(r.core.date_passing(), None, "switched off");
    r.core.settings.passing_date = PassingDate::Iso;
    r.core.panels.hidden = true;
    assert_eq!(r.core.date_passing(), None, "everything is hidden");
    r.core.panels.hidden = false;
    // It stays for a second after letting go, and comes down by itself.
    r.core.held.clear();
    r.pass(900);
    assert!(r.core.date_passing().is_some());
    assert!(!r.core.info_line_visible());
    r.pass(200);
    assert_eq!(r.core.date_passing(), None);
    assert!(r.core.info_line_visible());
    // An album has its own order, so its dates would jump about.
    r.core.open_collection(album("1"));
    r.settle();
    held(&mut r, 1500);
    assert_eq!(r.at().0, Some(album("1")));
    assert_eq!(r.core.date_passing(), None);
}

/// Photos has only coordinates for a Mac app. The name comes from a list in Blaze.
#[test]
fn the_info_line_and_details_say_where_a_photo_was_taken() {
    let mut r = opened();
    let line = r.core.info_line_content().unwrap();
    assert!(!line.contains(','), "{line}");
    r.forward();
    let line = r.core.info_line_content().unwrap();
    assert!(
        line.starts_with("day 5 · Coal Harbour, Vancouver · "),
        "{line}"
    );
    let has_place = |row: &DetailRow| match row {
        DetailRow::Pair { label, value } => label == "Place" && value == "Coal Harbour, Vancouver",
        _ => false,
    };
    assert!(r.core.exif_rows().iter().any(has_place));
    let asked = r.fake.spots_asked.load(Ordering::Relaxed);
    for _ in 0..100 {
        r.core.info_line_content();
    }
    assert_eq!(r.fake.spots_asked.load(Ordering::Relaxed), asked);
    r.core.settings.info_show_filename = false;
    let line = r.core.info_line_content().unwrap();
    assert!(!line.contains("Vancouver"), "{line}");
}

/// The owner, 2026-12-25: a way to see that a photo is shared, in the info line and in Details.
#[test]
fn a_photo_in_the_shared_library_says_so() {
    let mut r = opened();
    let row = |r: &Rig| {
        let rows = r.core.exif_rows();
        rows.into_iter().find_map(|row| match row {
            DetailRow::Pair { label, value } if label == "Library" => Some(value),
            _ => None,
        })
    };
    r.fake.shared.store(true, Ordering::Relaxed);
    assert!(
        !r.core.info_line_is_shared() && row(&r).is_none(),
        "its neighbor is"
    );
    r.forward();
    assert!(r.core.info_line_is_shared());
    assert_eq!(row(&r).as_deref(), Some("Shared"));
    // The window asks several times a second, and Photos only once.
    let asked = r.fake.shared_asked.load(Ordering::Relaxed);
    (0..100).for_each(|_| assert!(r.core.info_line_is_shared()));
    assert_eq!(r.fake.shared_asked.load(Ordering::Relaxed), asked);
    // Moved to the person's own library, and read again.
    r.fake.shared.store(false, Ordering::Relaxed);
    r.core.dispatch_action(Action::Refresh);
    r.settle();
    assert!(!r.core.info_line_is_shared() && row(&r).is_none());
}

#[test]
fn refresh_brings_a_corrected_time_and_place() {
    let mut r = opened();
    r.forward();
    let line = |r: &Rig| r.core.info_line_content().unwrap();
    assert!(line(&r).starts_with("day 5 · Coal Harbour, Vancouver · "));
    r.fake.corrected.store(1, Ordering::Relaxed);
    r.core.dispatch_action(Action::Refresh);
    r.settle();
    assert!(line(&r).starts_with("day 9 · Coal Harbour, Vancouver · "));
    r.fake.corrected.store(2, Ordering::Relaxed);
    r.core.dispatch_action(Action::Refresh);
    r.settle();
    let now = line(&r);
    assert!(now.starts_with("day 9 · ") && now.contains("Rom"), "{now}");
}

/// Going through the selected photos only, when one of them leaves the library.
#[test]
fn the_next_selected_photo_is_a_selected_one() {
    let mut r = opened();
    r.core.native_thumbs = true;
    for i in [0, 1, 3] {
        r.core.click_selected(i, false);
    }
    r.core.dispatch_action(Action::ShowSelected);
    r.pass(50);
    assert!(r.core.among_selected());
    r.fake.lose("b");
    r.pass(50);
    r.forward();
    assert_eq!(r.at().1.as_deref(), Some("d"));
    r.core.advance(Nav::Backward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("a"));
}

/// Photos that come by themselves say nothing about whether anyone is watching.
#[test]
fn a_new_photo_doesnt_start_the_slideshows_hour_over() {
    let mut r = opened();
    r.pass(50);
    let touched = |r: &Rig| r.core.library.as_ref().unwrap().touched;
    let since = touched(&r);
    assert!(since.is_some());
    r.core.slideshow.on = true;
    r.pass(5000);
    r.fake.lose("d");
    r.pass(5000);
    r.forward();
    assert_eq!(r.core.source.len(), 5, "the deck was built again");
    assert_eq!(touched(&r), since);
}

/// The whole album is here, and doesn't fit behind its first photos. A video goes on, and the album
/// joins with the next step.
#[cfg(target_os = "macos")]
#[test]
fn an_album_that_comes_late_doesnt_stop_a_video() {
    let mut r = opening_quickly(3);
    r.jump("c");
    r.pass(50);
    films(&mut r);
    r.core.toggle_play_pause();
    let id = films(&mut r)[0].2;
    r.core.native_video_opened(id, 75_000, true);
    r.core.native_video_state_changed(id, 2);
    r.fake.arrived.store(true, Ordering::Relaxed);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert!(r.core.video.is_some());
    assert_eq!(r.at().1.as_deref(), Some("c"));
    r.forward();
    assert_eq!((r.at().1.as_deref(), r.core.source.len()), (Some("d"), 7));
}

/// The owner's wish: a click on All Photos, when it's open already, leads back to the newest photo.
#[test]
fn a_click_on_all_photos_leads_back_to_the_newest() {
    let mut r = opened();
    for order in [LibraryOrder::NewestFirst, LibraryOrder::OldestFirst] {
        r.core.set_library_order(order);
        r.settle();
        r.pass(1000);
        r.jump("e");
        r.pass(50);
        r.core.click_collection(CollectionId::All);
        r.pass(50);
        assert_eq!(r.at().1.as_deref(), Some("b"), "the only one with a date");
        // On it already.
        let asked = r.fake.times_asked();
        r.core.click_collection(CollectionId::All);
        r.pass(50);
        assert_eq!(
            (r.at().1.as_deref(), r.fake.times_asked()),
            (Some("b"), asked)
        );
    }
    // From an album it leads to where someone left off, with a double click too.
    r.jump("e");
    r.pass(50);
    for _ in 0..2 {
        r.core.click_collection(album("3"));
        r.settle();
    }
    assert_eq!(r.at(), (Some(album("3")), Some("f".into())));
    r.core.click_collection(CollectionId::All);
    r.settle();
    r.core.click_collection(CollectionId::All);
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("e".into())));
}

/// People have albums with thousands of photos too.
#[test]
fn a_click_on_an_open_album_leads_to_its_newest() {
    let mut r = opened();
    for (which, from, to) in [("1", "d", "b"), ("3", "a", "a")] {
        r.core.click_collection(album(which));
        r.settle();
        r.pass(1000);
        r.jump(from);
        r.pass(50);
        r.core.click_collection(album(which));
        r.pass(50);
        assert_eq!(r.at(), (Some(album(which)), Some(to.into())));
    }
}

/// Oldest first, and the newest is still being read.
#[test]
fn the_newest_photo_is_waited_for_when_its_at_the_end() {
    let mut r = opening_quickly(1);
    r.fake.open(&CollectionId::All);
    r.settle();
    r.fake.shut(CollectionId::All);
    r.core.set_library_order(LibraryOrder::OldestFirst);
    r.pass(1000);
    let shown = r.at();
    r.core.click_collection(CollectionId::All);
    r.pass(50);
    assert_eq!(r.at(), shown, "it's being read again");
    r.fake.open(&CollectionId::All);
    r.settle();
    r.pass(1000);
    r.core.click_collection(CollectionId::All);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("b"));
}

/// Someone types a date right after opening the library, when only its first photos are here.
#[test]
fn a_date_further_down_is_gone_to_as_soon_as_its_photo_is_there() {
    let mut r = opening_quickly(1);
    let when = crate::dates::When::parse("1969", 1_798_032_600, None).unwrap();
    r.core.go_to_date(r.core.content_gen, when.clone());
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("a"), "not the closest of a few");
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("b"));
    // Another album has nothing to do with it.
    let mut r = opening_quickly(1);
    r.core.go_to_date(r.core.content_gen, when);
    r.core.open_collection(album("3"));
    r.until(|r| r.at().0 == Some(album("3")));
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("f"));
}

/// The arrow in the row of the open album, and the Home key.
#[test]
fn an_arrow_leads_to_the_newest_photo() {
    let mut r = opened();
    let to = |r: &Rig| r.core.library_view.as_ref().unwrap().arrow;
    // Only b has a date.
    assert_eq!((r.at().1.as_deref(), to(&r)), (Some("a"), 2));
    for (at, arrow) in [("b", 0), ("c", 1), ("f", 1), ("a", 2)] {
        r.jump(at);
        r.core.effects.clear();
        r.pass(50);
        assert_eq!(to(&r), arrow, "at {at}");
        r.core.dispatch_action(Action::GoToFirst);
        r.pass(50);
        assert_eq!((r.at().1.as_deref(), to(&r)), (Some("b"), 0));
    }
    // It's the oldest one, too.
    r.jump("f");
    r.core.dispatch_action(Action::GoToLast);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("b"));
    // An album without dates has no newest photo.
    r.core.click_collection(album("3"));
    r.settle();
    assert_eq!(to(&r), 0);
    // While only the selected photos are shown, it's the first of those.
    r.core.click_collection(CollectionId::All);
    r.settle();
    for at in [2, 4] {
        r.core.click_selected(at, false);
    }
    r.jump("e");
    r.core.native_thumbs = true;
    r.core.dispatch_action(Action::ShowSelected);
    r.pass(50);
    assert!(r.core.among_selected() && to(&r) == 0);
    r.core.dispatch_action(Action::GoToFirst);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("c"));
    r.core.dispatch_action(Action::GoToLast);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("e"));
}

/// The panel draws all its rows anew, so it mustn't hear of every photo that flies by.
#[test]
fn the_panel_only_hears_when_the_arrow_changes() {
    let mut r = opened();
    r.jump("b");
    r.pass(200);
    let mut heard = 0;
    for _ in 0..4 {
        r.core.effects.clear();
        r.core.advance(Nav::Forward);
        r.pass(50);
        let effects = r.core.effects.iter();
        heard += effects
            .filter(|e| matches!(e, contract::CoreEffect::PanelsChanged))
            .count();
    }
    assert_eq!(heard, 1);
}

/// In a folder it's the first photo, and End goes to the last.
#[test]
fn home_and_end_go_to_the_first_and_the_last_photo_of_a_folder() {
    let mut core = test_core();
    core.source = five_photos();
    core.playlist = Playlist::new(5, 0).with_cursor(3);
    core.displayed_item = Some(3);
    core.dispatch_action(Action::GoToFirst);
    assert_eq!(core.playlist.current(), Some(0));
    assert_eq!(core.newest_arrow(), 0);
    core.dispatch_action(Action::GoToLast);
    assert_eq!(core.playlist.current(), Some(4));
    let mut empty = test_core();
    empty.dispatch_action(Action::GoToLast);
    assert_eq!(empty.playlist.current(), None);
}

/// What has come since joins by itself. A Refresh doesn't wait for the next step.
#[test]
fn a_refresh_brings_what_is_new_and_stays_at_the_photo() {
    let mut r = opened();
    r.forward();
    r.forward();
    let at = r.at();
    assert_eq!(at.1.as_deref(), Some("c"));
    r.core.library_toggle(&CollectionId::Folder("f".into()));
    r.core.dispatch_action(Action::ToggleSelected);
    r.fake.arrived.store(true, Ordering::Relaxed);
    r.fake.one_more.store(true, Ordering::Relaxed);
    r.fake.shut(CollectionId::All);
    r.core.dispatch_action(Action::Refresh);
    // Someone who presses it twice doesn't call the first one off, or start another.
    r.core.dispatch_action(Action::Refresh);
    r.pass(50);
    assert!(r.reading() && r.at() == at, "the old deck stays until then");
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.fake.times_asked(), 2, "opening it, and once more");
    assert_eq!(r.at(), at);
    assert_eq!(r.core.source.len(), 7);
    assert!(r.core.is_selected(3), "still c");
    let rows = r.core.album_rows();
    assert!(rows.iter().any(|row| row.title == "New"), "{rows:?}");
}

#[test]
fn an_album_that_was_empty_can_be_refreshed_too() {
    let mut r = opened();
    r.core.open_collection(album("4"));
    r.settle();
    assert!(r.core.source.is_empty() && r.core.empty_album().is_some());
    let asked = r.fake.asked.lock().unwrap().len();
    r.core.dispatch_action(Action::Refresh);
    r.settle();
    assert_eq!(r.fake.asked.lock().unwrap().len(), asked + 1);
    assert!(r.core.empty_album().is_some());
}

/// The fake never answers, like an iCloud that's stuck.
#[test]
fn a_stuck_icloud_is_said_once_until_it_works_again() {
    let (waiting, failed) = (
        "Waiting for iCloud…",
        "Couldn't load the full photo from iCloud",
    );
    let mut r = opened();
    r.core.native_toast = true;
    assert_eq!(r.all_said(4000), [""; 0], "it's only slow");
    assert_eq!(r.all_said(30_000), [waiting, failed]);
    // The same trouble with the next photos, and in the next album, is no news.
    r.forward();
    assert_eq!(r.all_said(30_000), [""; 0]);
    r.step(1);
    assert_eq!(r.all_said(30_000), [""; 0]);
    // One arrives. Then it's news again.
    r.core.advance(Nav::Forward);
    r.pass(1000);
    let whole = {
        let all = r.fake.pictures.lock().unwrap();
        all.iter().rfind(|p| p.1 == Want::Full).unwrap().0
    };
    let sink = r.core.library.as_ref().unwrap().sink.clone();
    let picture = Box::new(rgba_full(4032, 3024, 4032, 3024));
    sink.send(whole, Event::Picture(picture));
    assert_eq!(r.all_said(30_000), [""; 0]);
    r.core.advance(Nav::Backward);
    assert_eq!(r.all_said(30_000), [waiting, failed]);
}

/// Nobody asked for more than there is.
#[test]
fn what_isnt_downloaded_on_purpose_is_no_trouble() {
    for low_data in [false, true] {
        let mut r = opened();
        match low_data {
            true => *r.fake.connection.lock().unwrap() = Connection::LowData,
            false => r.fake.full.store(true, Ordering::Relaxed),
        }
        r.pass(100);
        r.core.native_toast = true;
        r.pass(60_000);
        assert_eq!(r.said(), None);
        // Zooming in is asking.
        r.core.view.zoom = 2.0;
        r.pass(6000);
        assert_eq!(r.said(), Some("Waiting for iCloud…"));
    }
}

#[test]
fn low_data_mode_is_said_once() {
    let mut r = opened();
    r.core.native_toast = true;
    *r.fake.connection.lock().unwrap() = Connection::LowData;
    r.pass(50);
    let said = "Low Data Mode: photos aren't downloaded in full quality";
    assert_eq!(r.said(), Some(said));
    r.core.toast_native = None;
    r.step(1);
    assert_eq!(r.said(), None);
}

#[test]
fn a_full_disk_is_said_once() {
    let mut r = opened();
    r.core.native_toast = true;
    assert_eq!(r.said(), None);
    r.fake.full.store(true, Ordering::Relaxed);
    r.pass(50);
    let said = "Low disk space: photos aren't downloaded in full quality";
    assert_eq!(r.said(), Some(said));
    r.core.toast_native = None;
    r.step(1);
    assert_eq!(r.said(), None);
}

/// What `P` has asked the Mac's player for: whose film, and whether it's a Live Photo's.
#[cfg(target_os = "macos")]
pub(in crate::app_core_impl) fn films(r: &mut Rig) -> Vec<(String, bool, u64)> {
    let effects = std::mem::take(&mut r.core.effects);
    let film = |e| match e {
        contract::CoreEffect::PlayLibraryVideo {
            id,
            motion,
            session_id,
            ..
        } => Some((id, motion, session_id.0)),
        contract::CoreEffect::PlayVideo { .. } | contract::CoreEffect::PlayVideoBytes { .. } => {
            panic!("there's no file to play")
        }
        _ => None,
    };
    effects.into_iter().filter_map(film).collect()
}

#[cfg(target_os = "macos")]
#[test]
fn a_video_plays_from_the_library_and_nothing_else_reads_it() {
    let mut r = opened();
    r.core.native_toast = true;
    r.forward();
    r.forward();
    r.pass(5400); // until the pie for its still, which never comes, has stopped
    assert!(!r.core.library_loading(r.core.now));
    assert_eq!(r.core.play_hint_kind(), 2, "it says it can be played");
    assert!(r.core.current_has_motion() && r.core.poster_inflight.is_empty());
    films(&mut r);
    r.core.toggle_play_pause();
    let asked = films(&mut r);
    assert_eq!(asked[..], [("c".into(), false, asked[0].2)]);
    let id = asked[0].2;
    // The pie turns until the first picture.
    assert!(r.core.library_loading(r.core.now));
    r.core.native_video_opened(id, 75_000, true);
    r.core.native_video_state_changed(id, 2);
    assert!(!r.core.library_loading(r.core.now));
    assert!(r.core.video_showing(), "with the controls of a video");
    // Whatever goes wrong, there's no file for another decoder.
    r.core
        .native_video_failed(id, "Couldn't load it".into(), true);
    assert!(r.core.video.is_none());
    assert_eq!(r.said(), Some("Couldn't load it"));
    assert!(films(&mut r).is_empty());
    // And again, then on to the next photo while it's still coming.
    r.core.toggle_play_pause();
    let id = films(&mut r)[0].2;
    r.core.advance(Nav::Forward);
    let stopped =
        r.core.effects.iter().any(
            |e| matches!(e, contract::CoreEffect::StopVideo { session_id } if session_id.0 == id),
        );
    assert!(stopped && r.core.video.is_none());
}

/// One that iCloud never sends would otherwise hold on to the keys that lead away from it.
#[cfg(target_os = "macos")]
#[test]
fn the_keys_go_on_while_a_video_is_still_coming() {
    use crate::BlazeKey;
    let press = |r: &mut Rig, key| {
        let mods = crate::contract::Modifiers::NONE;
        let repeat = false;
        r.core
            .handle(contract::CoreEvent::KeyDown { key, mods, repeat });
        r.core.handle(contract::CoreEvent::KeyUp { key });
        r.pass(50);
    };
    let at = |r: &Rig| r.at().1.unwrap();
    for (key, to) in [
        (BlazeKey::ArrowLeft, "b"),
        (BlazeKey::ArrowRight, "d"),
        (BlazeKey::Space, "d"),
    ] {
        let mut r = opened();
        r.jump("c");
        r.pass(50);
        r.core.toggle_play_pause();
        assert!(r.core.video.is_some());
        press(&mut r, key);
        assert_eq!(at(&r), to, "{key:?}");
        assert!(r.core.video.is_none());
        // Once there's a picture, they're the video's.
        r.jump("c");
        r.pass(50);
        films(&mut r);
        r.core.toggle_play_pause();
        let id = films(&mut r)[0].2;
        r.core.native_video_opened(id, 75_000, true);
        r.core.native_video_state_changed(id, 2);
        press(&mut r, key);
        assert_eq!(at(&r), "c", "{key:?}");
        assert!(r.core.video.is_some());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_live_photo_plays_once_and_is_a_photo_again() {
    let mut r = opened();
    r.forward();
    r.pass(400);
    assert_eq!(r.core.play_hint_kind(), 1);
    assert!(r.core.current_has_motion());
    films(&mut r);
    r.core.toggle_play_pause();
    let asked = films(&mut r);
    assert_eq!(asked[..], [("b".into(), true, asked[0].2)]);
    let id = asked[0].2;
    r.core.native_video_opened(id, 2_500, true);
    r.core.native_video_state_changed(id, 2);
    assert!(r.core.live_session_shown());
    assert!(r.core.motion_playing() && !r.core.wants_display_awake());
    assert!(!r.core.video_showing(), "no movie controls");
    assert!(!r.core.space_toggles_video(), "Space goes on to the next");
    r.core.native_video_ended(id);
    assert!(r.core.video.is_none(), "back to the photo");
    assert_eq!(r.at().1.as_deref(), Some("b"));
}

#[test]
fn a_library_photo_is_shown_in_photos_and_not_in_the_finder() {
    let mut r = opened();
    assert!(r.core.can_reveal());
    r.core.effects.clear();
    r.core.dispatch_action(Action::RevealInFileManager);
    let photo = r.core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::ShowInPhotos(id) => Some(id.as_str()),
        contract::CoreEffect::RevealPath(_) => panic!("it has no file"),
        _ => None,
    });
    assert_eq!(photo, Some("a"));
}

/// 100,000 photos, for the measurement below.
#[derive(Default)]
struct Huge(Mutex<Vec<Arc<str>>>, AtomicU64);

impl Huge {
    fn id(i: usize) -> Arc<str> {
        format!("{i:08X}-7C1D-4E2B-9F00-0123456789AB/L0/001").into()
    }
}

impl PhotoProvider for Huge {
    fn start(&self, _: u64, _: &str, _: Want, _: Reach, _: &Sink) {}
    fn cancel(&self, _: u64) {}
}

impl PhotoLibrary for Huge {
    fn collections(&self, _: Option<&CollectionId>) -> Vec<Collection> {
        Vec::new()
    }
    fn items(&self, _: &CollectionId, _: LibraryOrder) -> Vec<LibraryItem> {
        let photo = |i| LibraryItem {
            id: Self::id(i),
            width: 4032,
            height: 3024,
            taken: Some(1_700_000_000 - i as i64),
            ..Default::default()
        };
        (0..100_000).map(photo).collect()
    }
    fn date_text(&self, _: i64, _: Option<&str>) -> Option<String> {
        None
    }
    fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}
    fn changes(&self) -> u64 {
        self.1.load(Ordering::Relaxed)
    }
    fn gone(&self, _: &CollectionId) -> Vec<Arc<str>> {
        self.0.lock().unwrap().clone()
    }
}

#[test]
#[ignore = "a measurement: cargo test --release -p blaze-app-core huge_library -- --ignored --nocapture"]
fn how_long_it_takes_with_a_huge_library() {
    let huge = Arc::new(Huge::default());
    let mut core = test_core();
    core.open_library(
        huge.clone(),
        LibraryOptions::newest_first(),
        Arc::new(|| {}),
    );
    while core.source.len() < 100_000 {
        core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut time = |what: &str, act: &dyn Fn(&mut AppCore)| {
        let start = Instant::now();
        act(&mut core);
        println!("{what}: {:?}", start.elapsed());
    };
    for round in 0..3 {
        time("a tick", &|c| c.tick());
        huge.0.lock().unwrap().push(Huge::id(50_000 + round));
        huge.1.fetch_add(1, Ordering::Relaxed);
        time("one photo leaves", &|c| c.tick());
        time("the next step", &|c| {
            c.displayed_item = c.playlist.current();
            c.advance(Nav::Forward);
        });
        time("the step after", &|c| {
            c.displayed_item = c.playlist.current();
            c.advance(Nav::Forward);
        });
        time("select all", &|c| c.select_all());
        time("take one out", &|c| c.toggle_selected());
        time("deselect all", &|c| c.deselect_all());
    }
}

/// The owner, 2026-12-24: "we need some affordance to show that you wrapped around", and "don't prevent
/// the key from doing its job".
#[test]
fn a_library_goes_round_at_once_and_says_how_to_get_back() {
    let mut r = opened();
    r.core.native_toast = true;
    let key = |a| r.core.keymap.menu_hint(a, false).unwrap().shortcut_label();
    let (next, prev) = (key(Action::Next), key(Action::Prev));
    let here = |r: &Rig| r.at().1.unwrap();
    let step = |r: &mut Rig, nav, ms| {
        r.core.advance(nav);
        r.pass(ms);
    };
    step(&mut r, Nav::Backward, 50);
    let oldest = format!("Now at the oldest photo. {next} goes back to the newest.");
    assert_eq!((here(&r), r.said()), ("f".into(), Some(&*oldest)));
    // Someone who taps along quickly can still read it, and it goes with the next step after that.
    step(&mut r, Nav::Backward, 100);
    assert_eq!((here(&r), r.said()), ("e".into(), Some(&*oldest)));
    r.pass(1500);
    step(&mut r, Nav::Backward, 50);
    assert_eq!((here(&r), r.said()), ("d".into(), None));
    // The way back works.
    r.jump("f");
    r.pass(50);
    step(&mut r, Nav::Forward, 50);
    let newest = format!("Now at the newest photo. {prev} goes back to the oldest.");
    assert_eq!((here(&r), r.said()), ("a".into(), Some(&*newest)));
}

#[test]
fn a_held_key_goes_round_a_library_too() {
    let mut r = opened();
    r.core.native_toast = true;
    r.jump("e");
    r.core.held.insert(crate::BlazeKey::Space, Action::Next);
    r.core.hold_start = Some(r.core.now);
    let mut said = Vec::new();
    for _ in 0..40 {
        r.pass(50);
        said.extend(r.said().map(String::from));
    }
    assert!(said[0].starts_with("Now at the newest photo."), "{said:?}");
}

/// What's new joins with the step that goes round, and moves all the others.
#[test]
fn going_round_is_noticed_when_something_new_joins_with_it() {
    let mut r = opened_at_the_newest(0);
    r.fake.shorter.store(true, Ordering::Relaxed);
    let what = r.fake.list(&CollectionId::All, LibraryOrder::OldestFirst);
    let view = r.core.library_view.as_mut().unwrap();
    view.news.here = Some(crate::library_news::Fresh {
        of: CollectionId::All,
        turns: 0,
        what,
    });
    r.core.advance(Nav::Forward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("e"), "the oldest one now");
    assert!(r.said().unwrap().starts_with("Now at the oldest photo."));
}

/// Albums keep the order someone gave them, and are mostly small.
#[test]
fn an_album_goes_round_like_a_folder() {
    let mut r = opened();
    r.core.open_collection(album("1"));
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("b"));
    r.core.advance(Nav::Backward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("d"));
}

#[test]
fn a_slideshow_goes_round_a_library_and_says_so() {
    let mut r = opened();
    r.jump("f");
    r.pass(50);
    r.core.native_toast = true;
    r.core.dispatch_action(Action::SlideshowToggle);
    let mut said = Vec::new();
    for _ in 0..80 {
        r.pass(100);
        said.extend(r.said().map(String::from));
    }
    assert!(r.core.slideshow.on);
    assert_ne!(r.at().1.as_deref(), Some("f"));
    let round = |s: &String| s.starts_with("Now at the newest photo.");
    assert!(said.iter().any(round), "{said:?}");
}

/// What the owner chose on 2026-12-24, and what every library opens with. `n`: this many of the newest
/// photos come at once, and the others when the library opens up. 0 = all at once.
fn opened_at_the_newest(n: usize) -> Rig {
    let fake = Arc::new(Fake::default());
    fake.in_order.store(true, Ordering::Relaxed);
    fake.quick.store(n, Ordering::Relaxed);
    if n > 0 {
        fake.shut(CollectionId::All);
    }
    let mut r = opening();
    r.core.library_view = None;
    r.fake = fake;
    r.core.native_toast = true;
    let options = LibraryOptions::default();
    r.core
        .open_library(r.fake.clone(), options, Arc::new(|| {}));
    if n > 0 {
        r.until(|r| r.at().0.is_some());
        r.pass(50);
    } else {
        r.settle();
    }
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
    r
}

#[test]
fn a_library_opens_at_its_newest_photo_and_next_goes_forward_in_time() {
    let mut r = opened_at_the_newest(0);
    assert_eq!(r.core.playlist.current(), Some(5));
    let step = |r: &mut Rig, nav| {
        r.core.advance(nav);
        r.pass(50);
        r.at().1.unwrap()
    };
    assert_eq!(step(&mut r, Nav::Backward), "b");
    assert_eq!(step(&mut r, Nav::Backward), "c");
    assert_eq!(step(&mut r, Nav::Forward), "b");
    // Home and the arrow go by date, not by place.
    assert_eq!(r.core.newest_arrow(), 2);
    r.core.dispatch_action(Action::GoToFirst);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    assert_eq!(r.core.newest_arrow(), 0);
    // An album is as someone arranged it, and begins at the beginning.
    r.core.open_collection(album("3"));
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("f"));
}

/// The others go in front of it, and nothing moves.
#[test]
fn the_older_photos_take_their_places_while_the_newest_is_up() {
    let mut r = opened_at_the_newest(2);
    let (deck, up) = (r.core.content_gen, r.seen.lock().unwrap().bound);
    assert_eq!(
        (r.core.source.len(), r.core.playlist.current()),
        (6, Some(5))
    );
    assert_eq!(r.core.source.stable_id(4), Some("b"));
    assert_eq!(r.core.source.stable_id(3), None);
    assert_eq!(r.core.newest_arrow(), 0, "it's the newest, whatever comes");
    // Nobody asks a library for a photo that isn't known.
    assert!(r.fake.whose.lock().unwrap().iter().all(|id| !id.is_empty()));
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.core.content_gen, deck, "nothing started over");
    assert_eq!(r.seen.lock().unwrap().bound, up);
    let ids: String = (0..6).filter_map(|i| r.core.source.stable_id(i)).collect();
    assert_eq!(ids, "fedcba");
    let whose = r.fake.whose.lock().unwrap().concat();
    assert!(whose.contains('c'), "the next one is on its way: {whose}");
}

#[test]
fn someone_who_is_faster_than_the_list_waits_for_their_photo() {
    let mut r = opened_at_the_newest(1);
    r.core.advance(Nav::Backward);
    r.pass(300);
    assert_eq!(r.core.target_item, Some(4));
    assert!(r.seen.lock().unwrap().bound.is_none(), "b isn't known yet");
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("b"));
}

#[test]
fn everything_is_selected_with_the_photos_still_to_come() {
    let mut r = opened_at_the_newest(2);
    r.core.select_all();
    assert_eq!(r.core.selection.len(), 2);
    r.core.click_selected(5, false); // but not that one
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(*r.core.selection.items(), [0, 1, 2, 3, 4]);
    // One that was selected before the list came, and nothing else.
    let mut r = opened_at_the_newest(2);
    r.core.click_selected(4, false);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(*r.core.selection.items(), [4]);
}

/// Something has changed while the list was on its way, so the places are others.
#[test]
fn a_list_that_doesnt_fit_starts_over_at_the_photo_on_screen() {
    let mut r = opened_at_the_newest(2);
    r.fake.arrived.store(true, Ordering::Relaxed);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("a"));
    assert_eq!(r.core.source.len(), 7);
    assert!((0..7).all(|i| r.core.source.stable_id(i).is_some()));
    // The same when it's shorter than the library said, because one has left.
    let mut r = opened_at_the_newest(2);
    r.fake.shorter.store(true, Ordering::Relaxed);
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1.as_deref(), Some("a"));
    let ids: String = (0..5).filter_map(|i| r.core.source.stable_id(i)).collect();
    assert_eq!((r.core.source.len(), &*ids), (5, "edcba"));
}

#[test]
fn a_list_that_never_comes_leaves_no_empty_places() {
    let mut r = opened_at_the_newest(2);
    r.core.only_whats_known();
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("a"));
    let ids: Vec<_> = (0..2).map(|i| r.core.source.stable_id(i)).collect();
    assert_eq!((r.core.source.len(), ids), (2, vec![Some("b"), Some("a")]));
    r.fake.open(&CollectionId::All);
}

/// Next at the newest photo, a moment after someone has taken another one.
#[test]
fn the_newest_photo_isnt_the_end_when_a_newer_one_has_come() {
    let mut r = opened_at_the_newest(0);
    r.fake.arrived.store(true, Ordering::Relaxed);
    let what = r.fake.list(&CollectionId::All, LibraryOrder::OldestFirst);
    let view = r.core.library_view.as_mut().unwrap();
    view.news.here = Some(crate::library_news::Fresh {
        of: CollectionId::All,
        turns: 0,
        what,
    });
    r.core.advance(Nav::Forward);
    r.pass(50);
    assert_eq!((r.at().1.as_deref(), r.said()), (Some("n"), None));
}

/// People walk back from the newest photo. After deleting one, they don't want to see the last one again.
#[test]
fn after_a_deletion_it_goes_on_the_way_someone_was_going() {
    let mut r = opened_at_the_newest(0);
    r.core.advance(Nav::Backward);
    r.pass(50);
    r.core.advance(Nav::Backward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("c"));
    r.fake.lose("c");
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("d"));
    r.core.advance(Nav::Forward);
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("b"));
    r.fake.lose("b");
    r.pass(50);
    assert_eq!(r.at().1.as_deref(), Some("a"));
}

/// The month someone asks for may begin among the photos that aren't known yet.
#[test]
fn a_date_waits_for_the_photos_before_it() {
    let april = |r: &mut Rig| {
        let when = r.core.date_typed("april 1970", 1_798_032_600).unwrap();
        r.core.go_to_date(r.core.content_gen, when);
        r.pass(50);
    };
    let mut r = opened_at_the_newest(0);
    april(&mut r);
    let first = r.at().1;
    // c, b and a are from later in the same month than d.
    let mut r = opened_at_the_newest(3);
    april(&mut r);
    assert_eq!(
        r.at().1.as_deref(),
        Some("a"),
        "c isn't the first one, as far as anyone knows"
    );
    r.fake.open(&CollectionId::All);
    r.settle();
    assert_eq!(r.at().1, first);
}
