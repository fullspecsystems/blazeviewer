use super::library_change::tests::{album, rig, Rig};
use super::*;
use crate::blaze_key::BlazeKey;
use blaze_source::library::{CollectionId, LibraryItem};

fn photo(id: &str) -> LibraryItem {
    LibraryItem {
        id: id.into(),
        width: 4032,
        height: 3024,
        ..Default::default()
    }
}

impl Rig {
    fn arrive(&mut self, id: &str, into: Option<&str>) {
        self.elsewhere(|m| m.arrive(photo(id), into));
    }

    /// Until what's new has been read, and nothing more is going on.
    fn hear(&mut self) {
        self.pass(2500);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while self.news().reading.is_some() {
            self.pass(8);
            assert!(std::time::Instant::now() < end, "it never came");
            std::thread::sleep(Duration::from_micros(200));
        }
        self.settle();
    }

    /// Until a reading that has begun is over, while the clock stands still. Or a busy computer gets less
    /// done in a minute that isn't a real one.
    fn let_it_read(&mut self) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let reads = |r: &Rig| {
            let view = r.core.library_view.as_ref().unwrap();
            view.news.reading.is_some() || view.rest.is_some()
        };
        while reads(self) {
            assert!(std::time::Instant::now() < end, "it never came");
            std::thread::sleep(Duration::from_micros(200));
            self.core.tick();
        }
    }

    fn news(&self) -> &crate::library_news::News {
        &self.core.library_view.as_ref().unwrap().news
    }

    fn shown(&self) -> String {
        let at = self.core.displayed_item.unwrap();
        self.core.source.stable_id(at).unwrap().into()
    }

    fn step(&mut self, nav: Nav) -> (String, String) {
        self.core.advance(nav);
        self.pass(200);
        (self.shown(), self.deck())
    }
}

#[test]
fn a_new_photo_joins_with_the_next_step() {
    let to = |s: &str, deck: &str| (s.to_string(), deck.to_string());
    let mut r = rig();
    r.go("c");
    r.pass(200);
    let deck = r.core.content_gen;
    r.arrive("z", None);
    r.hear();
    // The photo on screen stays as sharp as it is, and a film goes on.
    assert_eq!((r.shown(), r.deck()), to("c", "abcdefgh"));
    assert_eq!(r.core.content_gen, deck);
    assert_eq!(r.step(Nav::Forward), to("d", "zabcdefgh"));
    assert_eq!(r.step(Nav::Backward), to("c", "zabcdefgh"));
    // Someone at the newest photo who goes back to see what came.
    let mut r = rig();
    r.arrive("z", None);
    r.hear();
    assert_eq!(r.step(Nav::Backward), to("z", "zabcdefgh"));
    // And someone at the end of an album, with one more behind it.
    let mut r = rig();
    r.open(album("p"));
    r.go("f");
    r.pass(200);
    r.arrive("z", Some("p"));
    r.hear();
    assert_eq!(r.step(Nav::Forward), to("z", "bdfz"));
    // A click on a thumbnail leads to that photo.
    let mut r = rig();
    r.arrive("z", None);
    r.hear();
    r.core.thumb_jump(4);
    r.pass(200);
    assert_eq!((r.shown(), r.deck()), to("e", "zabcdefgh"));
    // So does a random photo.
    let mut r = rig();
    r.arrive("z", None);
    r.hear();
    let (here, deck) = r.step(Nav::Random);
    assert!(here != "a" && deck == "zabcdefgh", "{here} {deck}");
}

/// It has been read and waits for the next step. A click on another album, and back at once.
#[test]
fn a_new_photo_isnt_lost_on_the_way_to_another_album_and_back() {
    let mut r = rig();
    r.go("c");
    r.arrive("z", None);
    r.hear();
    r.core.open_collection(album("p"));
    r.core.open_collection(CollectionId::All);
    r.hear();
    assert_eq!(r.step(Nav::Forward), ("d".into(), "zabcdefgh".into()));
}

/// Someone hides the next photo in Photos, and thinks better of it before anyone gets there.
#[test]
fn a_photo_thats_back_before_the_next_step_stays() {
    let mut r = rig();
    r.go("c");
    let mut hidden = None;
    r.elsewhere(|m| hidden = m.hide("d"));
    r.hear();
    assert_eq!(r.deck(), "abcefgh");
    r.elsewhere(|m| m.show(hidden.unwrap()));
    r.hear();
    assert_eq!(r.deck(), "abcdefgh");
    assert_eq!(r.step(Nav::Forward), ("d".into(), "abcdefgh".into()));
}

/// The library is slow, and there's more news. The window sleeps until it answers.
#[test]
fn news_that_has_to_wait_keeps_nobody_awake() {
    let mut r = rig();
    r.pass(3000);
    let lib = r.lib.clone();
    let slow = lib.hold();
    r.arrive("y", None);
    r.pass(100);
    r.arrive("z", None);
    r.pass(5000);
    assert!(r.news().reading.is_some());
    let wake = r.core.effects.iter().rev().find_map(|e| match e {
        contract::CoreEffect::SetWake(at) => Some(*at),
        _ => None,
    });
    let wake = wake.unwrap();
    assert!(wake.is_none_or(|at| at > r.core.now), "{wake:?}");
    drop(slow);
    r.hear();
    r.hear();
    assert_eq!(r.step(Nav::Forward).1, "zyabcdefgh");
}

#[test]
fn an_album_that_was_empty_fills_by_itself() {
    let mut r = rig();
    r.open(album("p"));
    for _ in 0..3 {
        r.core.remove_from_album(false);
        r.settle();
    }
    assert_eq!(r.deck(), "");
    r.arrive("z", Some("p"));
    r.hear();
    assert_eq!((r.shown(), r.deck()), ("z".into(), "z".into()));
}

#[test]
fn a_photo_that_was_recovered_comes_back() {
    let mut r = rig();
    r.go("c");
    r.elsewhere(|m| {
        let photos = vec!["d".into()];
        m.apply(&crate::library_change::Change::Delete { photos });
    });
    r.hear();
    assert_eq!(r.step(Nav::Forward).0, "e", "d has left");
    assert_eq!(r.deck(), "abcefgh");
    r.arrive("d", None);
    r.hear();
    assert_eq!(r.step(Nav::Forward), ("f".into(), "dabcefgh".into()));
    // One that comes and goes again before anyone moves on.
    r.arrive("z", None);
    r.hear();
    r.elsewhere(|m| {
        let photos = vec!["z".into()];
        m.apply(&crate::library_change::Change::Delete { photos });
    });
    r.pass(16);
    r.core.advance(Nav::Forward);
    assert_eq!(r.deck(), "dabcefgh", "not even for a moment");
    r.pass(200);
    assert_eq!(r.shown(), "g");
}

#[test]
fn the_list_of_albums_keeps_up_by_itself() {
    let mut r = rig();
    let deck = r.core.content_gen;
    r.elsewhere(|m| {
        m.arrive(photo("z"), Some("s"));
        m.albums[0].title = "Puffins 2026".into();
        m.albums.swap(0, 1);
    });
    r.hear();
    let rows = r.core.album_rows();
    let rows: Vec<_> = rows.iter().map(|r| (r.title.as_str(), r.count)).collect();
    assert_eq!(rows[2..], [("Shared", Some(2)), ("Puffins 2026", Some(3))]);
    assert_eq!(r.core.content_gen, deck);
}

/// Whoever holds a key wants the photos to fly by, and nothing else.
#[test]
fn nothing_joins_while_a_key_is_held() {
    let mut r = rig();
    r.arrive("y", None);
    r.hear();
    let read = r.lists_read();
    r.core.hold_start = Some(r.core.now);
    r.core.held.insert(BlazeKey::Space, Action::Next);
    r.pass(1000);
    r.arrive("z", None);
    r.pass(4000);
    assert_eq!((r.deck().len(), r.lists_read()), (8, read));
    r.core.held.clear();
    r.core.hold_start = None;
    r.hear();
    assert_eq!(r.step(Nav::Backward).1, "zyabcdefgh");
}

/// A phone that syncs a holiday: something new several times a second, for a minute.
#[test]
fn a_flood_of_photos_is_read_now_and_then() {
    let mut r = rig();
    r.hear();
    let read = r.lists_read();
    for i in 0..300 {
        r.arrive(&format!("{i:03}"), Some("p"));
        r.pass(200);
        r.let_it_read();
    }
    r.hear();
    let read = r.lists_read() - read;
    assert!((20..=66).contains(&read), "{read} lists in a minute");
    r.step(Nav::Forward);
    assert_eq!(r.core.source.len(), 308);
    let row = &r.core.album_rows()[2];
    assert_eq!((row.title.as_str(), row.count), ("Puffins", Some(303)));
}

/// News about what the album shows already, which can come late.
#[test]
fn old_news_starts_nothing_over() {
    let mut r = rig();
    r.arrive("z", None);
    r.hear();
    r.step(Nav::Forward);
    let deck = r.core.content_gen;
    r.core.library_view.as_mut().unwrap().news.photos.set();
    r.hear();
    assert!(r.news().here.is_none());
    r.step(Nav::Forward);
    assert_eq!(r.core.content_gen, deck);
}

/// It came, and was read. It went, and the next reading was just what the album shows.
#[test]
fn the_latest_reading_counts() {
    let mut r = rig();
    r.arrive("z", None);
    r.hear();
    r.elsewhere(|m| {
        let photos = vec!["z".into()];
        m.apply(&crate::library_change::Change::Delete { photos });
    });
    r.core.library_view.as_mut().unwrap().news.photos.set();
    r.hear();
    assert!(r.news().here.is_none());
    assert_eq!(r.step(Nav::Forward), ("b".into(), "abcdefgh".into()));
}

/// Our own commands come back as news as well. That mustn't start anything over.
#[test]
fn what_someone_does_here_isnt_news() {
    let mut r = rig();
    r.open(album("p"));
    r.core.remove_from_album(false);
    r.settle();
    r.core.undo();
    r.settle();
    r.hear();
    assert!(r.news().here.is_none());
    let deck = r.core.content_gen;
    r.step(Nav::Forward);
    assert_eq!((r.core.content_gen, r.deck()), (deck, "bdf".into()));
}
