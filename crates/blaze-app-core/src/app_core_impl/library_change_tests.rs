//! Changing a photo library (task #258), with one in memory that does what it's told, refuses, fails or
//! never answers.

use super::*;
use crate::app_core_impl::library_fetch::tests::{Recorder, Seen};
use crate::app_core_impl::test_support::{rgba_full, test_core};
use crate::library_change::Reply;
use crate::library_fetch::{Event, PhotoProvider, Reach, Sink, Want};
use crate::library_model::{Album, LibraryModel};
use crate::library_view::LibraryOptions;
use blaze_source::library::{Collection, LibraryItem, LibraryOrder};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mood {
    Willing,
    Refuses,
    Fails,
    /// Does it, and never says so.
    Silent,
    /// Does it, and says so only when `late` is let go.
    Slow,
    /// Has asked whoever sits there, and does nothing until they answer: `late` holds their no.
    Asking,
    /// Changes nothing for anyone.
    ReadOnly,
}

pub(crate) struct Lib(
    Mutex<(LibraryModel, Mood)>,
    Mutex<Vec<(Answer, Reply)>>,
    /// Lists of albums that were read, and what holds them up on their way.
    (AtomicUsize, Mutex<()>),
    /// It also sends pictures that are sharp on screen, when a test lets it.
    pub(crate) AtomicBool,
    /// The photos whose rotation it got ready for.
    Mutex<Vec<PhotoId>>,
);

impl Lib {
    /// Until this is dropped, no list gets here.
    pub(crate) fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.2 .1.lock().unwrap()
    }

    fn on_its_way(&self) {
        self.2 .0.fetch_add(1, Ordering::SeqCst);
        drop(self.2 .1.lock().unwrap());
    }
}

impl PhotoProvider for Lib {
    fn start(&self, token: u64, photo: &str, want: Want, _: Reach, sink: &Sink) {
        // How far it's turned shows in its shape, and in a few pixels more on the longer side.
        let turned = self.0.lock().unwrap().0.turned.get(photo).copied();
        let turned = u32::from(turned.unwrap_or(0));
        let sharp = self.3.load(Ordering::SeqCst);
        let edge = match want {
            Want::Quick | Want::Tile => 256,
            Want::Middle if sharp => 2048,
            _ => return,
        };
        let (long, short) = (edge + 4 * turned, edge * 3 / 4);
        let picture = match turned % 2 {
            0 => rgba_full(long, short, 4032, 3024),
            _ => rgba_full(short, long, 3024, 4032),
        };
        sink.send(token, Event::Picture(Box::new(picture)));
    }
    fn cancel(&self, _: u64) {}
}

impl PhotoLibrary for Lib {
    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection> {
        let c = |id, title: &str, count, takes_photos| Collection {
            id,
            title: title.into(),
            count,
            takes_photos,
        };
        if parent.is_some() {
            return Vec::new();
        }
        let mut all = vec![
            c(CollectionId::All, "", None, false),
            c(CollectionId::Favorites, "", None, false),
        ];
        let held = self.0.lock().unwrap();
        let bursts = Some(held.0.bursts().len()).filter(|&n| n > 0);
        let kind = CollectionId::Media(blaze_source::library::MediaKind::Bursts);
        all.extend(bursts.map(|_| c(kind, "", bursts, false)));
        let albums = held.0.albums.iter();
        all.extend(albums.map(|a| {
            let id = CollectionId::Album(a.id.clone());
            c(id, &a.title, Some(a.photos.len()), !a.locked)
        }));
        drop(held);
        self.on_its_way();
        all
    }
    fn items(&self, which: &CollectionId, _: LibraryOrder) -> Vec<LibraryItem> {
        let items = self.0.lock().unwrap().0.read(which);
        self.on_its_way();
        items
    }
    fn date_text(&self, _: i64, _: Option<&str>) -> Option<String> {
        None
    }
    fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}
    fn changes(&self) -> u64 {
        self.0.lock().unwrap().0.changes()
    }
    fn gone(&self, which: &CollectionId) -> Vec<Arc<str>> {
        self.0.lock().unwrap().0.gone(which)
    }
    fn came(&self, which: &CollectionId) -> bool {
        self.0.lock().unwrap().0.came(which)
    }
    fn albums_changed(&self) -> u64 {
        self.0.lock().unwrap().0.albums_changed()
    }
    fn bursts(&self) -> crate::bursts::BurstSizes {
        self.0.lock().unwrap().0.bursts()
    }
    fn may_be_turned(&self, photo: &str) {
        self.4.lock().unwrap().push(photo.into());
    }
    fn can_change(&self) -> bool {
        self.0.lock().unwrap().1 != Mood::ReadOnly
    }
    fn has_any(&self, photos: &[PhotoId]) -> bool {
        self.0.lock().unwrap().0.has_any(photos)
    }
    fn change(&self, change: Change, reply: Reply) {
        let mut held = self.0.lock().unwrap();
        let answer = match held.1 {
            Mood::Willing => held.0.apply(&change),
            Mood::Refuses => Answer::Refused,
            Mood::ReadOnly => panic!("nobody may ask"),
            Mood::Fails => Answer::Failed("on purpose".into()),
            Mood::Slow => {
                let answer = held.0.apply(&change);
                self.1.lock().unwrap().push((answer, reply));
                return;
            }
            Mood::Asking => {
                self.1.lock().unwrap().push((Answer::Refused, reply));
                return;
            }
            Mood::Silent => {
                held.0.apply(&change);
                std::mem::forget(reply); // it stays open, as PhotoKit's does
                return;
            }
        };
        drop(held);
        reply(answer);
    }
}

pub(crate) struct Rig {
    pub(crate) core: AppCore,
    pub(crate) lib: Arc<Lib>,
    pub(crate) seen: Arc<Mutex<Seen>>,
}

pub(crate) fn album(id: &str) -> CollectionId {
    CollectionId::Album(id.into())
}

/// Photos a to h, one letter each. Puffins has b, d and f, Shared has a and takes no changes.
pub(crate) fn rig() -> Rig {
    let photo = |c: char| LibraryItem {
        id: c.to_string().into(),
        width: 4032,
        height: 3024,
        favorite: c == 'c',
        ..Default::default()
    };
    let make = |id: &str, title: &str, photos: &str, locked| Album {
        id: id.into(),
        title: title.into(),
        photos: photos.chars().map(|c| c.to_string().into()).collect(),
        locked,
    };
    let model = LibraryModel::new(
        "abcdefgh".chars().map(photo).collect(),
        vec![
            make("p", "Puffins", "bdf", false),
            make("s", "Shared", "a", true),
        ],
    );
    let model = Mutex::new((model, Mood::Willing));
    let lib = Arc::new(Lib(
        model,
        Mutex::default(),
        Default::default(),
        AtomicBool::new(false),
        Mutex::default(),
    ));
    let mut core = test_core();
    core.native_toast = true;
    core.ring = ResidentRing::new(24);
    core.fit = Some(FitBox {
        max_width: 2560,
        max_height: 1664,
    });
    let seen = Arc::new(Mutex::new(Seen::default()));
    core.renderer = Some(Box::new(Recorder(seen.clone())));
    core.open_library(lib.clone(), LibraryOptions::newest_first(), Arc::new(|| {}));
    let mut r = Rig { core, lib, seen };
    r.settle();
    r
}

impl Rig {
    pub(crate) fn pass(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(8) {
            self.core.now += Duration::from_millis(8);
            self.core.tick();
        }
        // Pictures come from other threads, which need real time. On a busy computer they're late, and until a photo is up it can't be changed. Half a second was too short
        // for the Windows PC with all its tests at once (Ember, 2026-12-30).
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while self.core.target_pending() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_micros(200));
            self.core.tick();
        }
    }

    pub(crate) fn settle(&mut self) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let reading = |c: &AppCore| {
            let v = c.library_view.as_ref().unwrap();
            let looking = |a: &crate::library_view::Asked| a.gone.is_some();
            v.loading.is_some() || v.rest.is_some() || c.library_changes.iter().any(looking)
        };
        // A message that comes while it settles is kept for `said`: on a busy computer it took so many rounds of
        // 8 ms that the message had gone again before it was read (task #354).
        let since = self.core.now;
        let mut heard = None;
        let mut hear = |core: &AppCore| {
            if let Some(t) = core.toast_native.as_ref().filter(|t| t.started >= since) {
                heard = Some((t.message.clone(), t.icon, t.started, t.seq));
            }
        };
        self.pass(8);
        hear(&self.core);
        while reading(&self.core) {
            self.pass(8);
            hear(&self.core);
            assert!(std::time::Instant::now() < end, "it never came");
            std::thread::sleep(Duration::from_micros(200));
        }
        self.pass(50);
        hear(&self.core);
        self.photo_up();
        if self.core.toast_native.is_none() {
            self.core.toast_native =
                heard.map(
                    |(message, icon, started, seq)| crate::overlay::NativeToast {
                        message,
                        icon,
                        started,
                        seq,
                    },
                );
        }
    }

    /// Until the photo on screen is up, for up to 10 s: what comes next changes it, and a photo that isn't up yet
    /// can't be changed. `pass` gives it half a second, which a busy computer didn't always manage (task #354).
    pub(crate) fn photo_up(&mut self) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while self.core.target_pending() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_micros(200));
            self.core.tick();
        }
    }

    pub(crate) fn open(&mut self, what: CollectionId) {
        self.core.open_collection(what);
        self.settle();
    }

    pub(crate) fn go(&mut self, id: &str) {
        let at = self.deck().find(id).unwrap();
        self.core.thumb_jump(at);
        self.pass(50);
        self.photo_up();
    }

    /// The photos of the album on screen, without those that are gone.
    pub(crate) fn deck(&self) -> String {
        let gone = &self.core.library_view.as_ref().unwrap().gone;
        let there = (0..self.core.source.len()).filter(|i| !gone.contains(i));
        there
            .filter_map(|i| self.core.source.stable_id(i))
            .collect()
    }

    pub(crate) fn here(&self) -> &str {
        let at = self.core.displayed_item.unwrap();
        self.core.source.stable_id(at).unwrap()
    }

    /// What the library itself has in an album now.
    pub(crate) fn holds(&self, which: CollectionId) -> String {
        let held = self.lib.0.lock().unwrap();
        held.0
            .list(&which)
            .iter()
            .map(|i| i.id.to_string())
            .collect()
    }

    pub(crate) fn mood(&self, mood: Mood) {
        self.lib.0.lock().unwrap().1 = mood;
    }

    pub(crate) fn select(&mut self, ids: &str) {
        for c in ids.chars() {
            let at = self.deck().find(c).unwrap();
            self.core.click_selected(at, false);
        }
        self.core.toast_native = None;
    }

    /// The message, once the change is through.
    pub(crate) fn said(&mut self) -> String {
        self.settle();
        let toast = self.core.toast_native.take();
        toast.map_or(String::new(), |t| t.message)
    }

    /// The answers that were held back come now.
    pub(crate) fn answer(&mut self) {
        let late = std::mem::take(&mut *self.lib.1.lock().unwrap());
        for (answer, reply) in late {
            reply(answer);
        }
    }

    pub(crate) fn undo_label(&self) -> String {
        let last = self.core.undo_stack.last();
        last.map_or(String::new(), UndoAction::menu_label)
    }

    /// Someone changes the library in Photos or on their phone.
    pub(crate) fn elsewhere(&mut self, change: impl FnOnce(&mut LibraryModel)) {
        change(&mut self.lib.0.lock().unwrap().0);
    }

    /// How many lists were read: of albums, and of photos.
    pub(crate) fn lists_read(&self) -> usize {
        self.lib.2 .0.load(Ordering::SeqCst)
    }
}

#[test]
fn a_photo_goes_into_an_album_and_out_again() {
    let mut r = rig();
    r.go("c");
    r.core.add_to_album(&album("p"), false);
    assert_eq!(r.said(), "Added to Puffins");
    assert_eq!((r.holds(album("p")), r.here()), ("bdfc".into(), "c"));
    r.core.add_to_album(&album("p"), false);
    assert_eq!(r.said(), "Already in Puffins");
    assert_eq!(
        r.undo_label(),
        "Undo Add to Puffins",
        "only the first did anything"
    );
    r.core.undo();
    assert_eq!(
        r.said(),
        "Removed from Puffins. It's still in your library."
    );
    assert_eq!(r.holds(album("p")), "bdf");
    r.core.undo();
    assert_eq!(r.said(), "Nothing to undo");
    // Several at once. The one that was in it before stays when that's undone.
    r.select("abg");
    r.core.add_to_album(&album("p"), true);
    assert_eq!(r.said(), "Added 2 photos to Puffins. 1 was in it already.");
    assert_eq!(
        r.core.selection.len(),
        3,
        "they may go into another one as well"
    );
    r.core.undo();
    r.settle();
    assert_eq!(r.holds(album("p")), "bdf");
    r.core.add_to_album(&album("s"), false);
    assert_eq!(r.said(), "Shared can't be changed");
}

#[test]
fn a_photo_taken_out_of_an_album_comes_back_to_its_place() {
    let mut r = rig();
    r.open(album("p"));
    r.go("d");
    r.core.remove_from_album(false);
    assert_eq!(
        r.said(),
        "Removed from Puffins. It's still in your library.",
        "and nothing about a photo that's gone"
    );
    assert_eq!((r.deck(), r.here()), ("bf".into(), "f"));
    assert_eq!(
        r.holds(CollectionId::All),
        "abcdefgh",
        "it stays in the library"
    );
    r.core.undo();
    assert_eq!(r.said(), "Back in Puffins");
    assert_eq!((r.deck(), r.here()), ("bdf".into(), "d"));
    r.select("bf");
    r.core.remove_from_album(true);
    assert_eq!(
        r.said(),
        "Removed 2 photos from Puffins. They're still in your library."
    );
    assert_eq!((r.deck(), r.core.selection.len()), ("d".into(), 0));
    r.core.undo();
    assert_eq!(r.said(), "2 photos are back in Puffins");
    assert_eq!((r.deck(), r.core.selection.len()), ("bdf".into(), 2));
    // Not from an album that takes no changes, and not from all photos.
    r.open(album("s"));
    r.core.remove_from_album(false);
    assert_eq!(r.said(), "Shared can't be changed");
    r.open(CollectionId::All);
    r.core.remove_from_album(false);
    assert_eq!((r.said(), r.deck()), (String::new(), "abcdefgh".into()));
}

#[test]
fn favorites_come_and_go() {
    let mut r = rig();
    let favorite = |r: &Rig| {
        let at = r.core.displayed_item.unwrap();
        r.core.is_favorite(at)
    };
    assert!(!favorite(&r));
    r.core.toggle_favorite(false);
    assert_eq!(r.said(), "Added to Favorites");
    assert!(favorite(&r) && r.holds(CollectionId::Favorites) == "ac");
    r.core.toggle_favorite(false);
    assert_eq!(r.said(), "Removed from Favorites");
    r.core.undo();
    r.settle();
    assert!(favorite(&r));
    // Not all of these are, so all of them become favorites, and Undo knows which one was.
    r.select("bcd");
    r.core.toggle_favorite(true);
    r.settle();
    assert_eq!(r.holds(CollectionId::Favorites), "abcd");
    r.core.undo();
    r.settle();
    assert_eq!(r.holds(CollectionId::Favorites), "ac");
    // In the album of favorites itself, it leaves.
    r.open(CollectionId::Favorites);
    r.core.toggle_favorite(false);
    r.settle();
    assert_eq!((r.deck(), r.here()), ("c".into(), "c"));
    r.core.undo();
    r.settle();
    assert_eq!((r.deck(), r.here()), ("ac".into(), "a"));
}

#[test]
fn a_new_album_can_be_taken_back_until_someone_else_uses_it() {
    let mut r = rig();
    r.select("ab");
    r.core.new_album("  Trip ", true, true);
    assert_eq!(r.said(), "Added 2 photos to the new album Trip");
    assert_eq!(r.holds(album("made 1")), "ab");
    assert!(
        r.core.album_takes_photos(&album("made 1")),
        "it's in the panel"
    );
    r.core.undo();
    assert_eq!(r.said(), "The new album Trip is gone again");
    assert!(!r.core.album_takes_photos(&album("made 1")));
    r.core.new_album("Trip", false, false);
    assert_eq!(r.said(), "New album: Trip");
    let add = Change::Add {
        photos: vec!["h".into()],
        to: "made 2".into(),
    };
    r.lib.0.lock().unwrap().0.apply(&add); // on another device
    r.core.undo();
    assert_eq!(r.said(), "Trip has changed since, so it was left alone");
    assert_eq!(r.holds(album("made 2")), "h");
    r.core.new_album("   ", false, false);
    assert_eq!(r.said(), "", "no name, no album");
    // Or gives it another name.
    r.core.new_album("Trip", false, false);
    assert_eq!(r.said(), "New album: Trip");
    r.elsewhere(|m| {
        for a in m.albums.iter_mut().filter(|a| &*a.id == "made 3") {
            a.title = "Norway".into();
        }
    });
    r.core.undo();
    assert_eq!(r.said(), "Trip has changed since, so it was left alone");
}

/// The question for a name answered.
fn named(r: &mut Rig, title: &str) {
    r.core.effects.clear();
    let answer = contract::DialogResult::AlbumNamed(title.into());
    r.core.handle(contract::CoreEvent::DialogResolved(answer));
}

/// Whether the core has asked for a name, and the one that's there.
fn asks_for_a_name(r: &mut Rig) -> Option<Option<String>> {
    let name = contract::DialogKind::NameAlbum;
    let show =
        |e: contract::CoreEffect| matches!(e, contract::CoreEffect::ShowDialog(k) if k == name);
    let asked = std::mem::take(&mut r.core.effects).into_iter().any(show);
    asked.then(|| r.core.naming())
}

/// The row of an album in the panel, if it should scroll there.
fn reveal(r: &mut Rig) -> Option<String> {
    let rows = r.core.library_view.as_ref().unwrap().tree.rows(None);
    let row = r
        .core
        .take_album_to_reveal(rows.iter().map(|r| Some(r.id.clone())))?;
    Some(rows[row].title.clone())
}

/// The + beside Albums (the owner, 2026-12-24).
#[test]
fn a_new_album_from_the_panel_is_empty_and_leaves_everything_as_it_is() {
    let mut r = rig();
    r.core.native_tree = true;
    r.go("c");
    r.select("ab");
    r.core.dispatch_action(Action::NewAlbum);
    assert_eq!(
        asks_for_a_name(&mut r),
        Some(None),
        "nothing is there to rename"
    );
    // Folded up, nobody would see it.
    let albums = CollectionId::Albums;
    r.core.library_view.as_mut().unwrap().tree.toggle(&albums);
    named(&mut r, " Trip ");
    assert_eq!(r.said(), "New album: Trip");
    assert_eq!((r.holds(album("made 1")), r.here()), (String::new(), "c"));
    assert_eq!(r.core.selection.len(), 2);
    r.settle();
    assert_eq!(reveal(&mut r).as_deref(), Some("Trip"));
    assert_eq!(reveal(&mut r), None, "once");
    assert_eq!(r.undo_label(), "Undo New Album Trip");
    r.core.undo();
    assert_eq!(r.said(), "The new album Trip is gone again");
    r.settle();
    assert!(!r.core.album_takes_photos(&album("made 1")));
    // No name, or nobody asked: nothing happens.
    r.core.dispatch_action(Action::NewAlbum);
    named(&mut r, "  ");
    named(&mut r, "Trip");
    r.settle();
    assert_eq!(r.said(), "");
    r.core.dispatch_action(Action::NewAlbum);
    let closed = contract::DialogResult::Dismissed(Some(contract::DialogKind::NameAlbum));
    r.core.handle(contract::CoreEvent::DialogResolved(closed));
    named(&mut r, "Trip");
    assert_eq!(r.said(), "", "that was cancelled");
}

#[test]
fn an_album_gets_another_name_and_its_old_one_back() {
    let mut r = rig();
    let name = |r: &Rig| r.core.album_name(&album("p"));
    r.core.dispatch_action(Action::RenameAlbum);
    assert_eq!(
        asks_for_a_name(&mut r),
        None,
        "All Photos has no name to change"
    );
    r.open(album("p"));
    r.core.dispatch_action(Action::RenameAlbum);
    assert_eq!(asks_for_a_name(&mut r), Some(Some("Puffins".into())));
    named(&mut r, " Birds ");
    assert_eq!(r.said(), "Renamed to Birds");
    r.settle();
    assert_eq!(
        (name(&r), r.undo_label()),
        ("Birds".into(), "Undo Rename Puffins".into())
    );
    // From the panel, whatever is open. The same name changes nothing.
    r.open(CollectionId::All);
    r.core.name_album(Some("p".into()));
    named(&mut r, "Birds");
    assert_eq!((r.said(), r.core.undo_stack.len()), (String::new(), 1));
    r.core.undo();
    assert_eq!(r.said(), "Renamed to Puffins");
    r.settle();
    assert_eq!(
        (name(&r), r.undo_label()),
        ("Puffins".into(), String::new())
    );
    // One that others share can't be renamed, and isn't offered.
    r.core.effects.clear();
    r.core.name_album(Some("s".into()));
    assert_eq!(asks_for_a_name(&mut r), None);
    // It's gone by the time there's a name.
    r.core.name_album(Some("p".into()));
    r.elsewhere(|m| m.albums.retain(|a| &*a.id != "p"));
    named(&mut r, "Cliffs");
    assert_eq!(r.said(), "Puffins can't be renamed");
    r.mood(Mood::ReadOnly);
    r.core.dispatch_action(Action::NewAlbum);
    assert_eq!(asks_for_a_name(&mut r), None);
}

/// Undo takes back what Blaze did, and nothing that someone has done since on another device.
#[test]
fn undo_leaves_alone_what_has_changed_since() {
    let mut r = rig();
    r.open(album("p"));
    r.core.dispatch_action(Action::RenameAlbum);
    named(&mut r, "Birds");
    r.settle();
    r.elsewhere(|m| {
        for a in m.albums.iter_mut().filter(|a| &*a.id == "p") {
            a.title = "Seabirds".into();
        }
    });
    r.core.undo();
    assert_eq!(
        r.said(),
        "That album has changed since, so it was left alone"
    );
    r.elsewhere(|m| assert!(m.albums.iter().any(|a| a.title == "Seabirds")));

    let mut r = rig();
    r.go("c");
    r.core.rotate(false);
    r.core.save_rotation();
    r.read_again();
    assert_eq!(r.turned("c"), (1, Rotation::R0));
    // Revert to Original, in Photos.
    r.elsewhere(|m| {
        m.turned.remove("c");
    });
    r.core.undo();
    assert_eq!(
        r.said(),
        "That photo has changed since, so it was left alone"
    );
    assert_eq!(r.turned("c").0, 0);
    assert_eq!(r.undo_label(), "");
}

#[test]
fn deleted_photos_leave_and_are_out_of_the_selection() {
    let mut r = rig();
    r.core.toggle_favorite(false);
    r.settle();
    r.select("bcdefg");
    assert!(r.core.asks_about_selection());
    r.core.delete_from_library(true);
    let said = "Deleted 6 photos. They're in Recently Deleted in Photos.";
    assert_eq!(r.said(), said);
    assert_eq!(
        (r.deck(), r.holds(album("p"))),
        ("ah".into(), String::new())
    );
    assert_eq!(r.core.selection.len(), 0);
    assert!(
        !r.core.asks_about_selection(),
        "there's nothing left to lose"
    );
    // It can't be undone here. Undo says so once, instead of taking back something older.
    let recover = "Blaze can't undo this. Recover them in Photos, under Recently Deleted.";
    assert_eq!(r.undo_label(), "Undo Delete…");
    r.core.undo();
    assert_eq!(r.said(), recover);
    assert_eq!(r.undo_label(), "Undo Add to Favorites");
    // The one on screen.
    r.core.delete_from_library(false);
    assert_eq!(r.said(), "Deleted. It's in Recently Deleted in Photos.");
    assert_eq!((r.deck(), r.here()), ("h".into(), "h"));
}

#[test]
fn a_no_changes_nothing() {
    for (mood, said) in [
        (Mood::Refuses, "Nothing was deleted"),
        (Mood::Fails, "Photos couldn't do that"),
    ] {
        let mut r = rig();
        r.select("bcdef");
        r.mood(mood);
        r.core.delete_from_library(true);
        assert_eq!(r.said(), said);
        assert_eq!((r.deck(), r.core.selection.len()), ("abcdefgh".into(), 5));
        assert!(r.core.library_changes.is_empty() && r.core.undo_stack.is_empty());
        // It goes later, on another device. That's news here.
        r.mood(Mood::Willing);
        r.go("b");
        let delete = Change::Delete {
            photos: vec!["b".into()],
        };
        r.lib.0.lock().unwrap().0.apply(&delete);
        assert_eq!(r.said(), "That photo is no longer here");
    }
}

/// The number beside the album in the panel, also when the album on screen is read again.
#[test]
fn the_number_beside_an_album_follows_every_change() {
    let mut r = rig();
    r.open(album("p"));
    let number = |r: &Rig| {
        let view = r.core.library_view.as_ref().unwrap();
        view.tree.get(&album("p")).unwrap().count
    };
    for left in [2, 1, 0] {
        r.core.dispatch_action(Action::Delete);
        r.settle();
        assert_eq!(number(&r), Some(left));
    }
    for back in [1, 2, 3] {
        r.core.dispatch_action(Action::Undo);
        r.settle();
        assert_eq!(number(&r), Some(back));
    }
}

/// Filing quickly: the second photo is in the album before the list with the first has come.
#[test]
fn a_change_while_the_list_is_being_read_counts_too() {
    let mut r = rig();
    r.open(album("p"));
    // Twice the same, the second one while the first is being read.
    let twice = |r: &mut Rig, action: Action| {
        let lib = r.lib.clone();
        let slow = lib.2 .1.lock().unwrap();
        let read = lib.2 .0.load(Ordering::SeqCst);
        r.core.dispatch_action(action);
        r.pass(8);
        while lib.2 .0.load(Ordering::SeqCst) == read {
            std::thread::yield_now();
        }
        r.core.dispatch_action(action);
        r.pass(8);
        drop(slow);
        r.settle();
    };
    let number = |r: &Rig| {
        let view = r.core.library_view.as_ref().unwrap();
        view.tree.get(&album("p")).unwrap().count
    };
    twice(&mut r, Action::Delete);
    assert_eq!((r.deck(), number(&r)), ("f".into(), Some(1)));
    // The album is read again for each photo that comes back.
    twice(&mut r, Action::Undo);
    assert_eq!((r.deck(), number(&r)), ("bdf".into(), Some(3)));
}

/// Settings > Quick Sort > Photos Library.
#[test]
fn a_key_can_get_a_new_album_in_settings() {
    let mut r = rig();
    r.core.new_album_for_key(2, " Trip ");
    assert_eq!(r.said(), "New album: Trip");
    let made = r.core.settings.album_slots[2].clone();
    assert_ne!(made, "");
    assert_eq!(r.holds(album(&made)), "", "no photo comes along");
    r.core.dispatch_action(Action::QuickSort(2));
    assert_eq!(r.said(), "Added to Trip");
    r.core.new_album_for_key(3, "  ");
    assert_eq!(r.core.settings.album_slots[3], "");
}

/// Photos can take a while, and somebody gives the key another album meanwhile.
#[test]
fn a_new_album_doesnt_take_a_key_back() {
    let mut r = rig();
    r.mood(Mood::Slow);
    r.core.new_album_for_key(2, "Trip");
    r.core.set_album_slot(2, "p");
    r.answer();
    assert_eq!(r.core.settings.album_slots[2], "p");
}

/// The owner's decision, 2026-12-23.
#[test]
fn the_delete_key_only_takes_a_photo_out_of_an_album() {
    let mut r = rig();
    r.open(album("p"));
    let titles = |r: &Rig| r.core.delete_titles().unwrap();
    assert_eq!(
        titles(&r)[..2],
        ["Remove from Album", "Delete from Library…"]
    );
    r.core.dispatch_action(Action::Delete);
    assert_eq!(
        r.said(),
        "Removed from Puffins. It's still in your library."
    );
    assert_eq!(
        (r.deck(), r.holds(CollectionId::All)),
        ("df".into(), "abcdefgh".into())
    );
    // Deleting it from the library is a command of its own there.
    r.core.dispatch_action(Action::DeletePermanent);
    assert_eq!(r.said(), "Deleted. It's in Recently Deleted in Photos.");
    assert_eq!(
        (r.deck(), r.holds(CollectionId::All)),
        ("f".into(), "abcefgh".into())
    );
    // An album that takes no changes says so, and nothing goes from the library instead.
    r.open(album("s"));
    r.core.dispatch_action(Action::Delete);
    assert_eq!(r.said(), "Shared can't be changed");
    assert_eq!(r.holds(CollectionId::All), "abcefgh");
    // All photos and favorites are the library itself.
    r.open(CollectionId::All);
    assert_eq!(titles(&r)[..2], ["Delete from Library…", ""]);
    r.core.dispatch_action(Action::Delete);
    assert_eq!(r.said(), "Deleted. It's in Recently Deleted in Photos.");
    r.select("bc");
    r.core.dispatch_action(Action::DeleteSelected);
    r.settle();
    assert_eq!(r.holds(CollectionId::All), "efgh");
}

#[test]
fn a_library_that_cant_be_changed_is_never_asked_to() {
    let mut r = rig();
    r.open(album("p"));
    r.select("bd");
    r.mood(Mood::ReadOnly);
    r.core.effects.clear();
    r.core.dispatch_action(Action::QuickSort(2));
    assert_eq!(r.said(), "No folder set for Quick Sort 3", "as before");
    for selected in [false, true] {
        r.core.sort_selected(2);
        r.core.choose_album(None, selected);
        r.core.add_to_album(&album("p"), selected);
        r.core.remove_from_album(selected);
        r.core.toggle_favorite(selected);
        r.core.new_album("Trip", true, selected);
        r.core.delete_from_library(selected);
    }
    r.settle();
    let list = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShowDialog(_));
    assert!(!r.core.effects.iter().any(list) && r.core.library_changes.is_empty());
    assert_eq!((r.deck(), r.core.undo_stack.len()), ("bdf".into(), 0));
}

/// The owner's number keys: in a library they add to albums.
#[test]
fn a_number_key_asks_once_which_album_it_is_for() {
    let mut r = rig();
    let asked = |r: &mut Rig| {
        let effects = std::mem::take(&mut r.core.effects);
        let list = contract::DialogKind::ChooseAlbum;
        let show = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShowDialog(k) if *k == list);
        effects.iter().any(show)
    };
    let choose = |r: &mut Rig, chosen| {
        let answer = contract::DialogResult::AlbumChosen(chosen);
        r.core.handle(contract::CoreEvent::DialogResolved(answer));
    };
    r.core.dispatch_action(Action::QuickSort(2));
    assert!(asked(&mut r));
    let key = r.core.shortcut_for(Action::QuickSort(2));
    assert_eq!(r.core.choosing_for(), (1, key.clone()));
    let names: Vec<_> = r
        .core
        .album_choices()
        .into_iter()
        .map(|c| c.title)
        .collect();
    assert_eq!(names, ["Puffins"], "nobody can add to Shared");
    r.go("h"); // the list is about the photo it was opened for
    choose(&mut r, AlbumChosen::Album("p".into()));
    assert_eq!(r.said(), "Added to Puffins");
    assert_eq!(r.holds(album("p")), "bdfa");
    assert_eq!(r.core.album_choices()[0].key, key);
    // From now on it's one key.
    asked(&mut r);
    r.core.dispatch_action(Action::QuickSort(2));
    assert!(!asked(&mut r));
    assert_eq!(
        (r.said(), r.holds(album("p"))),
        ("Added to Puffins".into(), "bdfah".into())
    );
    // A new album for another key, with everything that's selected.
    r.select("cd");
    r.core.sort_selected(0);
    assert!(asked(&mut r));
    choose(&mut r, AlbumChosen::New("Trip".into()));
    assert_eq!(r.said(), "Added 2 photos to the new album Trip");
    asked(&mut r);
    r.core.dispatch_action(Action::QuickSort(0));
    assert!(!asked(&mut r));
    assert_eq!(
        (r.said(), r.holds(album("made 1"))),
        ("Added to Trip".into(), "cdh".into())
    );
    // Undone, the album is gone, and the key asks again.
    r.core.undo();
    r.settle();
    r.core.undo();
    assert_eq!(r.said(), "The new album Trip is gone again");
    r.core.dispatch_action(Action::QuickSort(0));
    assert!(asked(&mut r));
    let closed = contract::DialogResult::Dismissed(Some(contract::DialogKind::ChooseAlbum));
    r.core.handle(contract::CoreEvent::DialogResolved(closed));
    choose(&mut r, AlbumChosen::Album("p".into()));
    assert_eq!(r.said(), "", "nobody is choosing any more");
}

/// The photo is already gone when the answer comes. One message is enough.
#[test]
fn a_late_answer_is_the_only_message() {
    let mut r = rig();
    r.open(album("p"));
    r.mood(Mood::Slow);
    r.core.remove_from_album(false);
    assert_eq!((r.said(), r.deck()), (String::new(), "df".into()));
    r.answer();
    assert_eq!(
        r.said(),
        "Removed from Puffins. It's still in your library."
    );
}

/// Developers report that deleting is sometimes never answered.
#[test]
fn deleting_is_done_when_the_photos_are_gone_whatever_the_library_says() {
    let mut r = rig();
    r.select("bcd");
    r.mood(Mood::Silent);
    r.core.delete_from_library(true);
    let said = "Deleted 3 photos. They're in Recently Deleted in Photos.";
    assert_eq!(r.said(), said);
    assert_eq!((r.deck(), r.core.selection.len()), ("aefgh".into(), 0));
    assert!(r.core.library_changes.is_empty());
    // Another change without an answer doesn't keep Undo waiting for good.
    r.mood(Mood::Willing);
    r.core.toggle_favorite(false);
    r.settle();
    r.mood(Mood::Silent);
    r.core.add_to_album(&album("p"), false);
    r.pass(50);
    r.mood(Mood::Willing);
    r.core.undo();
    assert_eq!(r.said(), "Still working on the last command");
    r.pass(UNDO_WAITS.as_millis() as u64);
    r.core.undo();
    assert_eq!(r.said(), "Removed from Favorites");
}

impl Rig {
    /// How a photo looks: how far the library has turned it, and how far we do on top of that.
    fn turned(&self, id: &str) -> (u8, Rotation) {
        let source = &self.core.source;
        let item = (0..source.len()).find(|&i| source.stable_id(i) == Some(id));
        let ours = item.and_then(|i| self.core.rotations.get(&i)).copied();
        let known = self.lib.0.lock().unwrap().0.turned.get(id).copied();
        (known.unwrap_or(0), ours.unwrap_or_default())
    }

    /// Until the library's new picture of it is up.
    fn read_again(&mut self) {
        self.settle(); // the library's answer comes first
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !self.core.library_view.as_ref().unwrap().turned.is_empty() {
            self.pass(100);
            std::thread::sleep(Duration::from_micros(200));
            assert!(std::time::Instant::now() < end, "it never came");
        }
        self.settle();
    }
}

#[test]
fn a_saved_rotation_looks_the_same_and_undo_turns_it_back() {
    let mut r = rig();
    r.go("c");
    assert!(!r.core.can_save_rotation(), "it isn't turned");
    r.core.rotate(false);
    assert!(r.core.can_save_rotation());
    r.core.save_rotation();
    let deck = r.core.content_gen;
    let size = |r: &Rig| {
        let item = r
            .core
            .source
            .library_item(r.core.displayed_item.unwrap())
            .unwrap();
        (item.width, item.height)
    };
    assert_eq!(size(&r), (4032, 3024));
    assert_eq!(r.said(), "Saved rotation");
    r.read_again();
    assert_ne!(r.core.content_gen, deck, "its new pictures are fetched");
    assert_eq!((r.here(), size(&r)), ("c", (3024, 4032)));
    assert_eq!(r.turned("c"), (1, Rotation::R0));
    assert!(!r.core.can_save_rotation());
    // On from there, and in two steps.
    r.core.rotate(true);
    r.core.rotate(true);
    r.core.save_rotation();
    r.read_again();
    assert_eq!(r.turned("c"), (3, Rotation::R0));
    r.core.toast_native = None;
    assert_eq!(r.undo_label(), "Undo Rotate Photo");
    r.core.undo();
    assert_eq!(r.said(), "Rotation undone");
    r.read_again();
    assert_eq!(r.turned("c"), (1, Rotation::R0));
    r.core.undo();
    r.settle();
    r.read_again();
    assert_eq!((r.turned("c"), size(&r)), ((0, Rotation::R0), (4032, 3024)));
    assert_eq!(r.here(), "c");
}

/// The photo on screen isn't disturbed, and the pictures of the other one are right whenever someone
/// gets there.
#[test]
fn someone_who_goes_on_while_a_rotation_is_saved_isnt_held_up() {
    let mut r = rig();
    r.go("c");
    r.mood(Mood::Slow);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(50);
    r.core.save_rotation();
    assert_eq!(r.lib.1.lock().unwrap().len(), 1, "once is enough");
    r.core.rotate(false); // and then further
    r.core.advance(Nav::Forward);
    r.pass(50);
    let deck = r.core.content_gen;
    r.answer();
    r.pass(3000);
    r.settle();
    assert_eq!((r.here(), r.core.content_gen), ("d", deck));
    r.core.advance(Nav::Backward);
    r.read_again();
    assert_eq!(r.here(), "c");
    assert_eq!(
        r.turned("c"),
        (1, Rotation::R90),
        "what wasn't saved is still ours"
    );
    assert!(r.core.can_save_rotation());
}

impl Rig {
    /// What's on screen: the longer side of the picture, and how far it's turned as people see it.
    fn screen(&self) -> (u32, u8) {
        let seen = self.seen.lock().unwrap();
        let (_, w, h) = seen.bound.expect("something is on screen");
        let edge = if w.max(h) < 1000 { 256 } else { 2048 };
        let ours = match seen.view.rotation {
            Rotation::R0 => 0,
            Rotation::R90 => 1,
            Rotation::R180 => 2,
            Rotation::R270 => 3,
        };
        (edge, ((w.max(h) - edge) / 4 + ours) as u8 % 4)
    }

    /// Until the large picture is there, too.
    fn sharp(&mut self) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while self.screen() != (2048, 0) {
            self.pass(8);
            assert!(std::time::Instant::now() < end, "it never came");
        }
    }

    /// Someone watches until the new picture is up. This is all they may see.
    fn watch(&mut self, only: (u32, u8)) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let deck = self.core.content_gen;
        let mut after = 0;
        while after < 40 {
            self.pass(8);
            assert_eq!(self.screen(), only, "{after}");
            let up = self.seen.lock().unwrap().bound.unwrap().0.content_gen;
            after += usize::from(up != deck);
            std::thread::sleep(Duration::from_micros(200));
            assert!(std::time::Instant::now() < end, "it never came");
        }
        assert_eq!(self.core.resize_hold, None);
        assert_eq!(self.core.view.logical, Some(self.size()));
    }

    fn size(&self) -> (u32, u32) {
        let item = self.core.displayed_item.unwrap();
        let item = self.core.source.library_item(item).unwrap();
        (item.width, item.height)
    }
}

/// Saving and undoing: the photo never goes soft, and never shows another way up in between.
#[test]
fn nobody_sees_the_new_picture_come() {
    let mut r = rig();
    r.lib.3.store(true, Ordering::SeqCst);
    r.go("c");
    r.sharp();
    r.core.rotate(false);
    r.core.view.zoom = 1.5;
    r.core.save_rotation();
    r.watch((2048, 1));
    assert_eq!((r.size(), r.core.view.zoom), ((3024, 4032), 1.5));
    assert_eq!(r.turned("c"), (1, Rotation::R0));
    r.core.rotate(true);
    r.core.rotate(true);
    r.core.save_rotation();
    r.watch((2048, 3));
    // An Undo is there at once.
    r.core.undo();
    r.pass(8);
    assert_eq!(r.screen(), (2048, 1));
    assert!(
        !r.core.can_save_rotation(),
        "that's how it is in the library"
    );
    r.watch((2048, 1));
    assert_eq!((r.turned("c"), r.size()), ((1, Rotation::R0), (3024, 4032)));
}

/// In the moment after a save, while the old picture is still up.
#[test]
fn a_rotation_is_never_saved_twice() {
    let mut r = rig();
    r.go("c");
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(8);
    assert_eq!(r.core.library_view.as_ref().unwrap().turned.len(), 1);
    assert_eq!(r.turned("c"), (1, Rotation::R90), "still the old picture");
    assert!(!r.core.can_save_rotation());
    r.core.save_rotation();
    assert!(r.core.library_changes.is_empty());
    // Only what came on top of it.
    r.core.rotate(false);
    assert!(r.core.can_save_rotation());
    r.core.save_rotation();
    r.read_again();
    assert_eq!(r.turned("c"), (2, Rotation::R0));
}

/// The viewer's close button while a photo's second rotation waits for its first: the window goes and the host asks
/// `poll_exit` alone, with no tick any more, until it may quit. That never read what the library had answered. The
/// first answer stayed unread, the second save was never given to the library, and Blaze stayed without a window
/// for good.
#[test]
fn a_closing_host_finishes_the_changes_to_the_library() {
    use crate::app_core::QuitWait;
    let mut r = rig();
    r.go("c");
    r.mood(Mood::Slow);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(100);
    r.core.rotate(false);
    r.core.save_rotation();
    assert!(!r.core.may_quit(), "two saves are on their way");
    // The window is gone. Only the host's question comes, ten times a second.
    let asks = |r: &mut Rig| {
        let mut last = QuitWait::Yes;
        for _ in 0..5 {
            r.core.now += Duration::from_millis(100);
            last = r.core.poll_exit();
        }
        last
    };
    assert_eq!(asks(&mut r), QuitWait::Yes);
    assert_eq!(r.turned("c").0, 1, "one at a time");
    r.answer();
    assert_eq!(asks(&mut r), QuitWait::Yes);
    assert_eq!(r.turned("c").0, 2, "the second is with the library now");
    r.answer();
    assert_eq!(asks(&mut r), QuitWait::No, "both are saved");
}

/// A Live Photo can take seconds, and nobody waits for that to turn it further (the owner, 2026-12-24:
/// "the second time I try to rotate it, it refuses to save it again").
#[test]
fn a_photo_can_be_turned_and_saved_again_while_the_first_save_is_on_its_way() {
    let mut r = rig();
    r.go("c");
    r.mood(Mood::Slow);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(100);
    assert!(!r.core.can_save_rotation(), "that's what is being saved");
    r.core.rotate(false);
    assert!(r.core.can_save_rotation());
    r.core.save_rotation();
    assert!(!r.core.can_save_rotation());
    // However long the first takes: the second is an edit on top of it.
    r.pass(60_000);
    assert_eq!(r.turned("c").0, 1, "one at a time");
    r.answer();
    r.pass(100);
    r.answer();
    r.pass(100);
    assert_eq!(r.turned("c").0, 2);
    assert!(!r.core.can_save_rotation());
    r.mood(Mood::Willing);
    r.read_again();
    assert_eq!(r.turned("c"), (2, Rotation::R0));
    // One command of Undo for each.
    r.core.undo();
    r.settle();
    assert_eq!(r.turned("c").0, 1);
    r.core.undo();
    r.settle();
    assert_eq!(r.turned("c").0, 0);
    // The first can't be saved: then the second takes both along with the next try.
    r.read_again();
    r.mood(Mood::Asking);
    r.core.rotate(false);
    r.core.save_rotation();
    r.answer();
    r.pass(100);
    assert!(
        r.core.can_save_rotation(),
        "it's still turned on screen only"
    );
}

/// A list may be on its way when a rotation is saved. The photo isn't turned in that one yet.
#[test]
fn a_list_from_before_the_save_leaves_the_photo_turned() {
    let mut r = rig();
    r.go("c");
    let order = r.core.library_view.as_ref().unwrap().read_as;
    let what = r.lib.items(&CollectionId::All, order);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(8);
    let view = r.core.library_view.as_mut().unwrap();
    assert_eq!(view.turned.len(), 1, "saved, and not read again yet");
    let (of, turns) = (view.current.clone().unwrap(), 0);
    view.news.here = Some(crate::library_news::Fresh { of, turns, what });
    r.core.join_new(None);
    assert_eq!(r.turned("c"), (1, Rotation::R90), "still the old picture");
    r.read_again();
    assert_eq!((r.here(), r.turned("c")), ("c", (1, Rotation::R0)));
}

#[test]
fn a_rotation_that_would_do_harm_isnt_saved() {
    let mut r = rig();
    r.go("c");
    r.elsewhere(|m| {
        m.edited.insert("c".into());
    });
    r.core.rotate(false);
    r.core.save_rotation();
    let said = "This photo has edits that only Photos can keep. Rotate it there.";
    assert_eq!(r.said(), said);
    assert_eq!(
        (r.turned("c"), r.undo_label()),
        ((0, Rotation::R90), String::new())
    );
    assert!(
        r.core.can_save_rotation(),
        "someone may revert the edits and try again"
    );
    r.mood(Mood::Fails);
    r.core.save_rotation();
    assert_eq!(r.said(), "Couldn't save the rotation");
    r.mood(Mood::ReadOnly);
    assert!(!r.core.can_save_rotation());
    r.core.save_rotation();
    assert_eq!(r.said(), "Can't save rotation here");
}

/// After a step, a frame that didn't make it to the screen leaves the photo from before there.
#[test]
fn a_photo_nobody_has_seen_yet_is_left_alone() {
    let mut r = rig();
    r.go("b");
    r.core.redraw_pending = true;
    let was = [CollectionId::All, CollectionId::Favorites, album("p")].map(|a| r.holds(a));
    r.core.delete_from_library(false);
    r.core.toggle_favorite(false);
    r.core.add_to_album(&album("p"), false);
    r.core.new_album("Trip", true, false);
    r.core.choose_album(None, false);
    r.core.toggle_selected();
    assert!(r
        .core
        .library_changes
        .iter()
        .all(|a| a.change.photos().is_empty()));
    assert!(r.core.library_view.as_ref().unwrap().choosing.is_none());
    assert_eq!(r.core.selection.len(), 0);
    r.settle();
    let now = [CollectionId::All, CollectionId::Favorites, album("p")].map(|a| r.holds(a));
    assert_eq!(now, was);
}

/// While macOS asks, someone takes the photo out of the album on their phone. That isn't a yes.
#[test]
fn leaving_the_album_isnt_being_deleted() {
    let mut r = rig();
    r.open(album("p"));
    r.go("d");
    r.mood(Mood::Asking);
    r.core.delete_from_library(false);
    let photos = vec!["d".into()];
    let from = "p".into();
    r.elsewhere(|m| {
        m.apply(&Change::TakeOut { photos, from });
    });
    let said = r.said();
    assert!(!said.contains("Deleted"), "{said}");
    r.answer();
    assert_eq!(r.said(), "Nothing was deleted");
    assert_eq!(r.holds(CollectionId::All), "abcdefgh");
}

/// As for files: whatever was done last is what Undo takes back, wherever somebody is by then. The folder that's open
/// has nothing to do with it.
#[test]
fn a_change_from_before_another_folder_can_be_undone_there() {
    let mut r = rig();
    let before = r.holds(album("p"));
    r.mood(Mood::Slow);
    r.core.add_to_album(&album("p"), false);
    r.pass(50);
    let folder = crate::app_core_impl::test_support::five_photos();
    r.core
        .rebuild_playlist(folder, PathBuf::from("photos"), None, false, 0);
    r.answer();
    r.pass(50);
    assert!(r.core.library_changes.is_empty() && r.core.library_view.is_none());
    assert_ne!(r.holds(album("p")), before);
    assert_eq!(r.undo_label(), "Undo Add to Puffins");
    // The library isn't on screen, so nothing but its answer wakes the host.
    r.core.undo();
    let wakes = r.core.library_changes.last().unwrap().wake.is_some();
    assert!(wakes);
    r.answer();
    r.pass(50);
    assert_eq!(r.holds(album("p")), before);
    assert_eq!(r.undo_label(), "");
    let deck = &r.core;
    assert_eq!((deck.source.len(), deck.playlist.current()), (5, Some(0)));
}

/// Two workers of the library would race, and the second change could be about an album from before
/// the first.
#[test]
fn an_album_gets_one_change_at_a_time() {
    let mut r = rig();
    r.open(album("p"));
    r.mood(Mood::Slow);
    r.go("d");
    r.core.remove_from_album(false);
    r.pass(50);
    r.core.remove_from_album(false);
    r.core.toggle_favorite(false); // has nothing to do with the album
    r.pass(50);
    let asked = |r: &Rig| r.lib.1.lock().unwrap().len();
    assert_eq!((asked(&r), r.core.library_changes.len()), (2, 3));
    r.answer();
    r.pass(50);
    assert_eq!((asked(&r), r.core.library_changes.len()), (1, 1));
    r.answer();
    r.settle();
    r.mood(Mood::Willing);
    while r.undo_label() != "" {
        r.core.undo();
        r.settle();
    }
    assert_eq!(r.holds(album("p")), "bdf");
    // One that never answers holds the others up for a while, not for good.
    r.mood(Mood::Silent);
    r.core.add_to_album(&album("p"), false);
    r.mood(Mood::Slow);
    r.core.remove_from_album(false);
    r.pass(1000);
    assert_eq!(asked(&r), 0);
    r.pass(UNDO_WAITS.as_millis() as u64);
    assert_eq!(asked(&r), 1);
}

/// macOS asks before an album goes, and the answer was no.
#[test]
fn a_no_to_an_undo_keeps_it() {
    let mut r = rig();
    r.core.toggle_favorite(false);
    r.settle();
    r.core.new_album("Trip", false, false);
    r.settle();
    r.mood(Mood::Refuses);
    r.core.undo();
    assert_eq!(r.said(), "Nothing was changed");
    assert_eq!(r.undo_label(), "Undo New Album Trip");
    r.mood(Mood::Willing);
    r.core.undo();
    assert_eq!(r.said(), "The new album Trip is gone again");
    assert_eq!(r.undo_label(), "Undo Add to Favorites");
    // One that can't be done is tried twice. Then it no longer stands in the way of the others.
    r.core.new_album("Trip", false, false);
    r.settle();
    r.mood(Mood::Fails);
    r.core.undo();
    r.settle();
    assert_eq!(r.undo_label(), "Undo New Album Trip");
    r.core.undo();
    r.settle();
    assert_eq!(r.undo_label(), "Undo Add to Favorites");
}

/// The news that they're gone comes before the answer, and takes them out of the deck.
#[test]
fn a_deleted_photo_thats_recovered_isnt_selected() {
    let mut r = rig();
    r.go("b");
    r.select("bc");
    r.mood(Mood::Slow);
    r.core.delete_from_library(true);
    r.settle();
    assert_eq!(r.deck(), "adefgh");
    r.answer();
    r.settle();
    let photo = LibraryItem {
        id: "b".into(),
        width: 4032,
        height: 3024,
        ..Default::default()
    };
    r.elsewhere(|m| m.arrive(photo, None));
    r.pass(2500);
    r.settle();
    while !r.deck().contains('b') {
        r.core.advance(Nav::Forward);
        r.pass(50);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(r.core.selection.len(), 0);
}

/// They're out of the album, and still selected in All Photos.
#[test]
fn undoing_an_album_leaves_the_selection_elsewhere_alone() {
    let mut r = rig();
    r.select("ab");
    r.core.add_to_album(&album("p"), true);
    assert_eq!(r.said(), "Added to Puffins. 1 was in it already.");
    r.core.undo();
    r.settle();
    assert_eq!(
        (r.holds(album("p")), r.core.selection.len()),
        ("bdf".into(), 2)
    );
}

#[test]
fn quitting_waits_for_a_change() {
    let mut r = rig();
    r.mood(Mood::Slow);
    r.core.add_to_album(&album("p"), false);
    assert!(!r.core.may_quit());
    let said = "Finishing a change to your library, then quitting. Quit again to stop.";
    assert_eq!(r.said(), said);
    let quits = |r: &mut Rig| {
        let quit = |e| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit));
        r.core.effects.drain(..).any(quit)
    };
    assert!(!quits(&mut r));
    r.answer();
    r.pass(50);
    assert!(quits(&mut r));
    // Not for macOS's question, and not for good.
    let mut r = rig();
    r.mood(Mood::Asking);
    r.core.delete_from_library(false);
    assert!(r.core.may_quit());
    r.mood(Mood::Silent);
    r.core.add_to_album(&album("p"), false);
    assert!(!r.core.may_quit());
    r.core.tick();
    let wake = r.core.effects.iter().rev().find_map(|e| match e {
        contract::CoreEffect::SetWake(at) => *at,
        _ => None,
    });
    assert!(wake.unwrap() <= r.core.now + UNDO_WAITS);
    r.pass(UNDO_WAITS.as_millis() as u64);
    assert!(quits(&mut r));
}

/// A library that never answers kept Blaze from quitting: a rotation that waits behind another has no time limit of
/// its own, and with the window closed nobody can ask to quit a second time (task #355). The owner, 2026-12-28:
/// "close in a few seconds, not wait for a very long time. We'd only lose rotation (for now) generally." So quitting
/// waits five seconds for the library, and then the host is told what may not have been saved.
#[test]
fn quitting_waits_a_few_seconds_for_the_library_and_no_longer() {
    use crate::app_core::QuitWait;
    let mut r = rig();
    r.go("c");
    r.mood(Mood::Slow);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(100);
    r.core.rotate(false);
    r.core.save_rotation();
    assert!(!r.core.may_quit());
    // The window is closed, and only the host asks, ten times a second.
    let asks = |r: &mut Rig, ms: u64| {
        let mut last = QuitWait::Yes;
        for _ in 0..ms / 100 {
            r.core.now += Duration::from_millis(100);
            last = r.core.poll_exit();
        }
        last
    };
    assert_eq!(asks(&mut r, 4000), QuitWait::Yes);
    assert_eq!(asks(&mut r, 1500), QuitWait::No);
    assert!(r.core.may_quit());
    // The second never reached the library. The first is with it, and may still be made.
    assert_eq!(
        r.core.library_changes_unsaved(),
        [
            "A rotation wasn't saved",
            "Photos hasn't confirmed a rotation yet, so check it in Photos"
        ]
    );

    // With a window it's the same, and the tick comes in time for it.
    let mut r = rig();
    r.mood(Mood::Silent);
    r.core.add_to_album(&album("p"), false);
    assert!(!r.core.may_quit());
    r.core.tick();
    let wake = r.core.effects.iter().rev().find_map(|e| match e {
        contract::CoreEffect::SetWake(at) => *at,
        _ => None,
    });
    assert!(wake.unwrap() <= r.core.now + Duration::from_secs(5));
    let quits = |r: &mut Rig| {
        let quit = |e| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit));
        r.core.effects.drain(..).any(quit)
    };
    r.pass(4000);
    assert!(!quits(&mut r));
    r.pass(1500);
    assert!(quits(&mut r));
    assert!(r.core.may_quit());
    assert_eq!(
        r.core.library_changes_unsaved(),
        ["Photos hasn't confirmed a change to your library yet, so check it in Photos"]
    );

    // One that's answered in time is saved, and nothing is said.
    let mut r = rig();
    r.mood(Mood::Slow);
    r.core.add_to_album(&album("p"), false);
    assert!(!r.core.may_quit());
    assert_eq!(asks(&mut r, 2000), QuitWait::Yes);
    r.answer();
    assert_eq!(asks(&mut r, 200), QuitWait::No);
    assert!(r.core.may_quit());
    assert!(r.core.library_changes_unsaved().is_empty());

    // Deleting is as it was: macOS asks about it, for as long as nobody answers, so quitting never waited for
    // it, the five seconds aren't about it, and nothing is said.
    let mut r = rig();
    r.mood(Mood::Asking);
    r.core.delete_from_library(false);
    assert!(r.core.may_quit());
    assert!(r.core.library_changes_unsaved().is_empty());
}

#[test]
fn a_photo_thats_gone_isnt_said_to_be_there_already() {
    let mut r = rig();
    r.select("ab");
    r.core.choose_album(None, true);
    let photos = vec!["a".into()];
    r.elsewhere(|m| {
        m.apply(&Change::Delete { photos });
    });
    let chosen = contract::DialogResult::AlbumChosen(AlbumChosen::Album("p".into()));
    r.core.handle(contract::CoreEvent::DialogResolved(chosen));
    assert_eq!(
        r.said(),
        "Nothing was added. 1 is in Puffins already, and 1 is no longer in your library."
    );
}

/// Any commands in any order, on any album: undone one by one, everything is as it was. Only what was
/// deleted stays away.
#[test]
fn nothing_random_is_left_after_undoing_it_all() {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    let from = number("BLAZE_CHANGE_FROM").unwrap_or(0);
    let runs = number("BLAZE_CHANGE_RUNS").unwrap_or(40);
    for run in from..from + runs {
        let mut r = with_a_burst();
        if run % 2 == 1 {
            // Then `h` is the newest, and people walk back from there.
            let view = r.core.library_view.as_mut().unwrap();
            view.options.order = LibraryOrder::OldestFirst;
            view.read_as = LibraryOrder::OldestFirst;
            r.core.thumb_jump(7);
            r.pass(50);
            r.core.advance(Nav::Backward);
            r.pass(50);
        }
        let state = |r: &Rig| {
            let deleted = r.lib.0.lock().unwrap().0.deleted.concat();
            let of = |which| {
                let mut all = r.holds(which);
                all.retain(|c| !deleted.contains(c));
                all
            };
            (of(CollectionId::Favorites), of(album("p")), of(album("s")))
        };
        let start = with_a_burst();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(run + 1);
        let mut random = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut arrived = 0u8;
        for _ in 0..25 {
            let selected = random(2) == 0;
            let what = random(18);
            if runs == 1 {
                let v = r.core.library_view.as_ref().unwrap();
                eprintln!(
                    "{what} sel={selected} at {:?} deck={} here={:?} fav={} p={} undo={}",
                    v.current,
                    r.deck(),
                    r.core.displayed_item,
                    r.holds(CollectionId::Favorites),
                    r.holds(album("p")),
                    r.core.undo_stack.len()
                );
            }
            match what {
                0 | 1 => r.core.add_to_album(&album("p"), selected),
                2 | 3 => r.core.remove_from_album(selected),
                4 | 5 => r.core.toggle_favorite(selected),
                6 => r.core.new_album("Trip", selected, selected),
                7 => r.open(
                    [CollectionId::All, CollectionId::Favorites, album("p")][random(3) as usize]
                        .clone(),
                ),
                8 | 9 => {
                    let len = r.deck().len() as u64;
                    if len > 0 {
                        r.core.click_selected(random(len) as usize, false);
                    }
                }
                10 if random(4) == 0 => r.core.delete_from_library(selected),
                10 => r.core.undo(),
                14 | 15 => {
                    r.core.rotate(random(2) == 0);
                    r.core.save_rotation();
                }
                // Into the burst, or out of it.
                16 | 17 => {
                    if let Some(b) = r.deck().find('b').filter(|_| !r.core.in_burst()) {
                        r.core.thumb_jump(b);
                        r.pass(50);
                    }
                    r.core.dispatch_action(Action::PlayPause);
                }
                11 => {
                    let title = ["Puffins", "Birds", "Cliffs"][random(3) as usize];
                    r.core.name_album(Some("p".into()));
                    named(&mut r, title);
                }
                // In Photos, or on a phone.
                12 => {
                    let photo = LibraryItem {
                        id: format!("{}", char::from(b'A' + arrived % 26)).into(),
                        width: 4032,
                        height: 3024,
                        ..Default::default()
                    };
                    arrived += 1;
                    r.elsewhere(|m| m.arrive(photo, None));
                }
                13 if random(3) == 0 => {
                    let all = r.holds(CollectionId::All);
                    let at = random(all.len() as u64) as usize;
                    let photos = vec![all[at..=at].into()];
                    r.elsewhere(|m| {
                        m.apply(&Change::Delete { photos });
                    });
                }
                _ => {
                    r.core.advance(Nav::Forward);
                }
            }
            if random(3) == 0 {
                r.settle();
            }
            // What's on screen is a photo the library has there.
            r.settle();
            assert_eq!(
                r.core.displayed_item.is_none(),
                r.deck().is_empty(),
                "run {run}"
            );
            if let Some(at) = r.core.displayed_item {
                let view = r.core.library_view.as_ref().unwrap();
                let id = r.core.source.stable_id(at).unwrap().to_owned();
                let here = view.current.clone().unwrap();
                assert!(r.holds(here).contains(&id), "run {run}: {id}");
            }
        }
        // Whatever came from where, the next step shows the album as it is.
        r.pass(2500);
        // On a busy computer one reading outlasts that, and what came during it is read afterwards.
        let news = |r: &Rig| {
            let news = &r.core.library_view.as_ref().unwrap().news;
            news.reading.is_some() || news.wake().is_some()
        };
        while news(&r) {
            r.pass(8);
            std::thread::yield_now();
        }
        r.settle();
        if !r.deck().is_empty() {
            r.core.advance(Nav::Forward);
            r.settle();
        }
        let view = r.core.library_view.as_ref().unwrap();
        let mut there = r.holds(view.current.clone().unwrap());
        if r.core.source.len() == 1 && there != r.deck() {
            // One photo leads nowhere else, so what's gone from around it isn't on screen either.
            there.retain(|c| r.deck().contains(c));
        }
        assert_eq!(r.deck(), there, "run {run}");
        while r.undo_label() != "" {
            let label = r.undo_label();
            r.core.undo();
            let said = r.said();
            if runs == 1 {
                eprintln!(
                    "{label}: {said} fav={} p={}",
                    r.holds(CollectionId::Favorites),
                    r.holds(album("p"))
                );
            }
        }
        assert_eq!(r.core.album_name(&album("p")), "Puffins", "run {run}");
        let deleted = r.lib.0.lock().unwrap().0.deleted.concat();
        let mut was = state(&start);
        for of in [&mut was.0, &mut was.1, &mut was.2] {
            of.retain(|c| !deleted.contains(c));
        }
        assert_eq!(state(&r), was, "run {run}");
        let turned = r.lib.0.lock().unwrap().0.turned.clone();
        let left = |id: &&PhotoId| !deleted.contains(&***id);
        assert_eq!(turned.keys().find(left), None, "run {run}");
        assert_eq!(r.lib.0.lock().unwrap().0.albums.len(), 2, "run {run}");
    }
}

/// Help calls the keys what they do here. In a folder it's about files.
#[test]
fn help_says_what_the_delete_keys_do_here() {
    let deletes = |r: &Rig| -> Vec<String> {
        let sections = r.core.help_panel().sections;
        let rows = sections.into_iter().flat_map(|s| s.rows);
        let about = |s: &String| {
            ["Delete", "Remove", "Move to"]
                .iter()
                .any(|w| s.starts_with(w))
        };
        rows.map(|(what, _)| what).filter(about).collect()
    };
    let mut r = rig();
    assert_eq!(deletes(&r), ["Delete from library"]);
    r.open(album("p"));
    assert_eq!(deletes(&r), ["Remove from album", "Delete from library"]);
    r.mood(Mood::ReadOnly);
    assert!(deletes(&r).contains(&"Delete permanently".to_string()));
}

/// The command takes them out when they all are favorites, so it has to be called that.
#[test]
fn it_knows_when_all_of_the_selected_photos_are_favorites() {
    let mut r = rig();
    assert!(!r.core.selected_are_favorites(), "nothing is selected");
    r.select("c");
    assert!(r.core.selected_are_favorites());
    r.select("a");
    assert!(!r.core.selected_are_favorites());
    r.core.toggle_favorite(true);
    r.settle();
    assert!(r.core.selected_are_favorites());
    r.core.toggle_favorite(true);
    r.settle();
    assert_eq!(r.holds(CollectionId::Favorites), "");
}

/// Its film may have to come from iCloud, and resting doesn't bring it (the owner, 2026-12-24).
#[test]
fn turning_a_live_photo_brings_what_saving_it_will_need() {
    let mut r = rig();
    r.elsewhere(|m| m.photos[1].kind = blaze_source::library::LibraryKind::LivePhoto);
    r.core.dispatch_action(Action::Refresh);
    r.settle();
    let ready = |r: &Rig| r.lib.4.lock().unwrap().concat();
    r.core.rotate(false);
    assert_eq!(
        (r.here(), ready(&r)),
        ("a", "".into()),
        "resting brings all of a still"
    );
    r.go("b");
    r.core.rotate(false);
    r.core.rotate(false);
    assert_eq!(ready(&r), "b", "once");
    r.go("a");
    r.core
        .set_library_downloads(crate::library_fetch::Downloads::Conserve);
    r.go("b");
    r.core.library_view.as_mut().unwrap().turning = None;
    r.core.rotate(true);
    assert_eq!(ready(&r), "b", "nothing by itself while saving disk space");
}

#[test]
fn saving_a_rotation_says_so_until_its_done() {
    let mut r = rig();
    let up = |r: &Rig| r.core.toast_native.as_ref().map(|t| t.message.clone());
    r.lib.3.store(true, Ordering::SeqCst); // or there's more to say than that
    r.go("b");
    r.sharp();
    r.mood(Mood::Slow);
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(9000);
    assert_eq!(up(&r).as_deref(), Some(SAVING_ROTATION));
    r.answer();
    assert_eq!(r.said(), "Saved rotation");
    // Not while someone looks at another photo, and not for ever.
    r.core.rotate(false);
    r.core.save_rotation();
    r.pass(9000);
    r.go("d");
    r.pass(5000);
    assert_eq!(up(&r), None);
    r.go("b");
    r.core.save_rotation();
    r.pass(1000);
    assert_eq!(up(&r).as_deref(), Some(SAVING_ROTATION), "it's still at it");
    r.pass(40_000);
    assert_eq!(up(&r), None);
}

/// `b` stands for q, b, r and s, taken in that order.
fn with_a_burst() -> Rig {
    let mut r = rig();
    r.elsewhere(|m| {
        let one = |(id, t): (&str, i64)| LibraryItem {
            id: id.into(),
            width: 4032,
            height: 3024,
            taken: Some(t),
            ..Default::default()
        };
        let behind = [("s", 9), ("q", 1), ("r", 7)].map(|p| ("b".into(), one(p)));
        m.behind = behind.to_vec();
        let b = m.photos.iter_mut().find(|p| &*p.id == "b").unwrap();
        b.taken = Some(5);
    });
    r.core.dispatch_action(Action::Refresh);
    counted(&mut r);
    r
}

/// Until the bursts have been counted.
fn counted(r: &mut Rig) {
    r.settle();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while r
        .core
        .library_view
        .as_ref()
        .unwrap()
        .bursts
        .answer
        .is_some()
    {
        r.pass(8);
        assert!(std::time::Instant::now() < end, "nobody counted");
    }
}

fn press_play(r: &mut Rig) {
    r.core.dispatch_action(Action::PlayPause);
    r.settle();
}

/// The owner's idea (2026-12-24): P goes in, as into an archive.
#[test]
fn play_opens_a_burst_and_leads_out_again() {
    let mut r = with_a_burst();
    r.go("b");
    assert_eq!(r.core.play_hint_kind(), 8);
    press_play(&mut r);
    assert_eq!(
        (r.deck(), r.here()),
        ("qbrs".into(), "b"),
        "as they were taken"
    );
    assert_eq!(r.said(), "Burst of 4. Press P to go back.");
    assert_eq!(r.core.album_title().as_deref(), Some("Burst"));
    assert_eq!(r.core.burst_parent(), "All Photos");
    // In there it's a photo like the others, and the panel still has the album.
    assert_eq!((r.core.play_hint_kind(), r.core.newest_arrow()), (0, 0));
    assert_eq!(r.core.burst_size(1), None);
    let here = r.core.album_rows().into_iter().find(|r| r.current);
    assert_eq!(here.unwrap().title, "All Photos");
    r.core.go_to_first();
    r.pass(50);
    assert_eq!(r.here(), "q");
    r.go("s");
    press_play(&mut r);
    assert_eq!((r.deck(), r.here()), ("abcdefgh".into(), "b"));
    assert_eq!(
        (r.core.in_burst(), r.core.burst_parent()),
        (false, "".into())
    );
    // Someone's own album, and Open Parent.
    r.open(album("p"));
    press_play(&mut r);
    assert_eq!(
        (r.deck(), r.core.burst_parent()),
        ("qbrs".into(), "Puffins".into())
    );
    r.core.open_parent_cmd();
    r.settle();
    assert_eq!((r.deck(), r.here()), ("bdf".into(), "b"));
    // The next album is counted from the one it's in, and a click on that one leads back.
    press_play(&mut r);
    r.core.step_collection(1);
    r.settle();
    assert_eq!((r.deck(), r.core.in_burst()), ("a".into(), false));
    r.open(album("p"));
    press_play(&mut r);
    r.core.click_collection(album("p"));
    r.settle();
    assert_eq!((r.deck(), r.here()), ("bdf".into(), "b"));
    // Twice in a hurry.
    r.core.dispatch_action(Action::PlayPause);
    r.core.dispatch_action(Action::PlayPause);
    r.settle();
    assert_eq!(r.deck(), "qbrs");
}

/// The Thumbnails panel starts at the top with every new album, and people come back to the middle of one.
#[test]
fn the_thumbnails_go_along_into_an_album_and_a_burst() {
    let mut r = with_a_burst();
    r.core.folder_tree_open = true;
    r.core.left_tab = crate::overlay::LeftTab::Thumbnails;
    let scrolled = |r: &mut Rig| r.core.thumbs.pending_scroll.take().map(|to| to.item);
    r.go("b");
    scrolled(&mut r);
    press_play(&mut r);
    assert_eq!(scrolled(&mut r), Some(1));
    r.go("s");
    press_play(&mut r);
    assert_eq!(scrolled(&mut r), Some(1));
    r.go("g");
    r.open(album("p"));
    scrolled(&mut r);
    r.open(CollectionId::All);
    assert_eq!(scrolled(&mut r), Some(6));
    assert_eq!(r.here(), "g");
}

/// Only the one that's shown stands for all of them.
#[test]
fn in_a_burst_every_photo_is_one_of_its_own() {
    let mut r = with_a_burst();
    r.go("b");
    press_play(&mut r);
    r.said();
    r.go("r");
    r.core.toggle_favorite(false);
    assert_eq!(r.said(), "Added to Favorites");
    r.core.add_to_album(&album("p"), false);
    assert_eq!(r.said(), "Added to Puffins");
    assert_eq!(r.holds(album("p")), "bdfr");
    r.core.dispatch_action(Action::Delete);
    assert_eq!(r.said(), "Deleted. It's in Recently Deleted in Photos.");
    assert_eq!((r.deck(), r.here()), ("qbs".into(), "s"));
    r.go("b");
    r.core.toggle_favorite(false);
    r.settle();
    press_play(&mut r);
    counted(&mut r);
    assert_eq!((r.deck(), r.here()), ("abcdefgh".into(), "b"));
    let b = r.core.displayed_item.unwrap();
    assert_eq!(r.core.burst_size(b), Some(3), "counted again");
    assert!(r.core.is_favorite(b), "that was in the burst");
    // Now all of it, from the inside.
    press_play(&mut r);
    r.said();
    r.core.dispatch_action(Action::Delete);
    assert_eq!(
        r.said(),
        "Deleted a burst of 3. It's in Recently Deleted in Photos."
    );
    r.settle();
    assert_eq!((r.deck(), r.here()), ("acdefgh".into(), "c"));
    assert!(!r.core.in_burst());
}

/// What Photos really does with the ones somebody has picked in a burst (measured 2026-12-24).
#[test]
fn deleting_a_picked_photo_of_a_burst_tells_what_really_happened() {
    let mut r = with_a_burst();
    // d and e are picked as well, so they stand beside b.
    r.elsewhere(|m| {
        m.picks = ["d", "e"].map(|id| ("b".into(), id.into(), true)).to_vec();
    });
    r.core.dispatch_action(Action::Refresh);
    counted(&mut r);
    let b = r.deck().find('b').unwrap();
    assert_eq!(r.core.burst_size(b), Some(6));
    r.go("d");
    let delete = |r: &mut Rig| {
        r.core.dispatch_action(Action::Delete);
        r.said()
    };
    assert_eq!(
        delete(&mut r),
        "Photos kept it in its burst. Delete it again to remove it."
    );
    assert_eq!(
        (r.deck(), r.here()),
        ("abcdefgh".into(), "d"),
        "it's still there"
    );
    assert_eq!(r.undo_label(), "");
    assert_eq!(
        delete(&mut r),
        "Deleted. It's in Recently Deleted in Photos."
    );
    assert_eq!(r.deck(), "abcefgh");
    counted(&mut r);
    assert_eq!(r.core.burst_size(b), Some(5));
    // With the one that stands for it, all go but the picked ones.
    r.go("b");
    assert_eq!(
        delete(&mut r),
        "Deleted 4 of the 5 photos in this burst. They're in Recently Deleted in Photos."
    );
    counted(&mut r);
    assert_eq!((r.deck(), r.here()), ("acefgh".into(), "c"));
    // Several at once.
    r.elsewhere(|m| m.picks = vec![("c".into(), "e".into(), true)]);
    r.select("aeg");
    r.core.delete_from_library(true);
    assert_eq!(
        r.said(),
        "Deleted 2 photos. They're in Recently Deleted in Photos. 1 is still in its burst."
    );
    assert_eq!((r.deck(), r.core.selection.len()), ("cefh".into(), 1));
}

/// Back is at once, and what has changed meanwhile isn't missed.
#[test]
fn the_album_is_read_again_after_a_burst_only_when_something_changed() {
    let mut r = with_a_burst();
    let reads = |r: &Rig| r.lib.2 .0.load(Ordering::Relaxed);
    r.go("b");
    press_play(&mut r);
    let before = reads(&r);
    press_play(&mut r);
    assert_eq!((r.deck(), reads(&r)), ("abcdefgh".into(), before));
    press_play(&mut r);
    let new = LibraryItem {
        id: "x".into(),
        ..Default::default()
    };
    r.elsewhere(|m| m.arrive(new, None));
    press_play(&mut r);
    assert_eq!((r.deck(), r.here()), ("xabcdefgh".into(), "b"));
    press_play(&mut r);
    r.elsewhere(|m| m.photos.retain(|p| &*p.id != "h"));
    press_play(&mut r);
    assert_eq!((r.deck(), r.here()), ("xabcdefg".into(), "b"));
    // One that has come, and waits for the next step.
    let new = LibraryItem {
        id: "y".into(),
        ..Default::default()
    };
    r.elsewhere(|m| m.arrive(new, None));
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while r.core.library_view.as_ref().unwrap().news.here.is_none() {
        r.pass(100);
        std::thread::yield_now();
        assert!(std::time::Instant::now() < end, "nobody noticed");
    }
    assert_eq!(r.deck(), "xabcdefg");
    press_play(&mut r);
    press_play(&mut r);
    assert_eq!((r.deck(), r.here()), ("yxabcdefg".into(), "b"));
}

/// One photo stands for them all, and deleting it deletes them all (the owner chose the number,
/// 2026-12-24).
#[test]
fn a_burst_says_how_many_photos_it_is() {
    let mut r = rig();
    let counted = |r: &mut Rig| {
        r.settle();
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while r
            .core
            .library_view
            .as_ref()
            .unwrap()
            .bursts
            .answer
            .is_some()
        {
            r.pass(8);
            assert!(std::time::Instant::now() < end, "nobody counted");
        }
    };
    let sizes = |r: &Rig| -> Vec<_> { (0..8).filter_map(|i| r.core.burst_size(i)).collect() };
    assert_eq!((sizes(&r), r.core.burst_news()), (vec![], 0));
    r.elsewhere(|m| {
        let of = |shown: &str, n: usize| {
            let one = |i| LibraryItem {
                id: format!("{shown}{i}").into(),
                ..Default::default()
            };
            let all: Vec<_> = (1..n).map(|i| (shown.into(), one(i))).collect();
            all
        };
        m.behind = [of("b", 30), of("e", 5)].concat();
    });
    r.core.dispatch_action(Action::Refresh);
    counted(&mut r);
    assert_eq!((sizes(&r), r.core.burst_news()), (vec![30, 5], 1));
    let kind = |r: &Rig, item: usize| {
        let row = r.core.library_rows(item).into_iter().next();
        format!("{row:?}")
    };
    assert!(kind(&r, 1).contains("Burst of 30"), "{}", kind(&r, 1));
    assert!(!kind(&r, 0).contains("Burst"));
    // Also in an album of its own.
    r.open(album("p"));
    assert_eq!(r.core.burst_size(0), Some(30));
    r.core.delete_from_library(false);
    assert_eq!(
        r.said(),
        "Deleted a burst of 30. It's in Recently Deleted in Photos."
    );
    counted(&mut r);
    r.open(CollectionId::All);
    assert_eq!((sizes(&r), r.core.burst_news()), (vec![5], 2));
}

/// The menu of an album in the panel shows its key, so the panel has to hear about another one. Also
/// when the photo that came with it isn't added.
#[test]
fn a_key_chosen_in_the_list_reaches_the_panel() {
    let mut r = rig();
    r.mood(Mood::Silent);
    r.core.dispatch_action(Action::QuickSort(2));
    r.core.effects.clear();
    let chosen = contract::DialogResult::AlbumChosen(AlbumChosen::Album("p".into()));
    r.core.handle(contract::CoreEvent::DialogResolved(chosen));
    let mark = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert!(r.core.effects.iter().any(mark));
}
