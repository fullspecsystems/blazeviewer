//! Moving through a photo library's albums (task #88), with a library that can be slow, stuck or
//! empty. Its answers come from real threads, so the tests hold them back with a gate instead of
//! guessing at times.

use super::*;
use crate::app_core_impl::library_fetch::tests::Recorder;
use crate::app_core_impl::test_support::{five_photos, rgba_full, test_core};
use crate::library_fetch::{Event, PhotoProvider, Sink, Want};
use blaze_source::library::{Collection, LibraryItem};
use std::collections::HashSet;
use std::sync::{Condvar, Mutex};

/// All: a to f. Album 1: b, d. Folder { album 2: empty and doesn't say so, album 3: f, a }.
#[derive(Default)]
struct Fake {
    shut: Mutex<HashSet<CollectionId>>,
    opened: Condvar,
    asked: Mutex<Vec<(CollectionId, LibraryOrder)>>,
}

fn album(n: &str) -> CollectionId {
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

    fn times_asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl PhotoProvider for Fake {
    fn start(&self, token: u64, _: &str, want: Want, _: bool, sink: &Sink) {
        if matches!(want, Want::Quick | Want::Tile) {
            let picture = rgba_full(256, 192, 4032, 3024);
            sink.send(token, Event::Picture(Box::new(picture)));
        }
    }

    fn cancel(&self, _: u64) {}
}

impl PhotoLibrary for Fake {
    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection> {
        let c = |id, title: &str| Collection {
            id,
            title: title.into(),
            count: None,
        };
        match parent {
            None => vec![
                c(CollectionId::All, ""),
                c(album("1"), "Same name"),
                c(CollectionId::Folder("f".into()), "Folder"),
            ],
            Some(_) => vec![c(album("2"), "Same name"), c(album("3"), "Same name")],
        }
    }

    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        self.asked.lock().unwrap().push((which.clone(), order));
        let mut shut = self.shut.lock().unwrap();
        while shut.contains(which) {
            shut = self.opened.wait(shut).unwrap();
        }
        drop(shut);
        let ids = match which {
            CollectionId::All if order == LibraryOrder::NewestFirst => "abcdef",
            CollectionId::All => "fedcba",
            c if *c == album("1") => "bd",
            c if *c == album("3") => "fa",
            _ => "",
        };
        let photo = |c: char| LibraryItem {
            id: c.to_string().into(),
            width: 4032,
            height: 3024,
            taken: None,
            name: None,
        };
        ids.chars().map(photo).collect()
    }
}

struct Rig {
    core: AppCore,
    fake: Arc<Fake>,
}

/// A folder is on screen, and the library is being opened over it.
fn opening() -> Rig {
    let fake = Arc::new(Fake::default());
    let mut core = test_core();
    core.source = five_photos();
    core.playlist = Playlist::new(5, 0).with_cursor(0);
    core.root = PathBuf::from("folder");
    core.ring = ResidentRing::new(24);
    core.fit = Some(FitBox {
        max_width: 2560,
        max_height: 1664,
    });
    core.renderer = Some(Box::new(Recorder(Arc::default())));
    core.open_library(fake.clone(), LibraryOrder::default(), Arc::new(|| {}));
    Rig { core, fake }
}

fn opened() -> Rig {
    let mut r = opening();
    r.settle();
    assert_eq!(r.at(), (Some(CollectionId::All), Some("a".into())));
    r
}

impl Rig {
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
        v.is_some_and(|v| v.loading.is_some())
    }

    fn pass(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(8) {
            self.core.now += Duration::from_millis(8);
            self.core.tick();
        }
    }

    /// The album that's open, and the photo on screen.
    fn at(&self) -> (Option<CollectionId>, Option<String>) {
        let photo = self.core.displayed_item;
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

    fn forward(&mut self) {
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
    r.core
        .open_library(r.fake.clone(), LibraryOrder::default(), Arc::new(|| {}));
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
    let v = r.core.library_view.as_ref().unwrap();
    assert!(Arc::strong_count(&v.readers) <= MAX_READERS + 1);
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
