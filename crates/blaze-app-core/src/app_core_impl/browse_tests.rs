use super::*;
use crate::app_core_impl::test_support::{photos_named, test_core};
use crate::browse::{At, Layout, Sort, SortBy};
use crate::video::VideoSessionState;

const FILES: [&str; 7] = [
    "Beach 2.jpg",
    "Beach 10.jpg",
    "Concert.mp4",
    "Lake.jpg",
    "Lake at night.jpg",
    "Sunset.jpg",
    "Zoo.jpg",
];

/// These files in a folder, `at` on screen, and Browse closed.
fn folder(names: &[&str], at: usize) -> AppCore {
    let mut core = test_core();
    core.persist_prefs = false;
    core.native_toast = true;
    core.rebuild_playlist(photos_named(names), PathBuf::from("p"), None, false, at);
    shown(&mut core);
    core.effects.clear();
    core
}

/// As if the photo someone went to has been drawn.
pub(in crate::app_core_impl) fn shown(core: &mut AppCore) {
    core.displayed_item = core.playlist.current();
    core.target_item = core.displayed_item;
    core.presented_epoch = Some(core.epoch);
    core.redraw_pending = false;
}

/// Until the rows are those for what was typed last, and the decoder has said that it can't decode anything here, which
/// changes the title.
pub(in crate::app_core_impl) fn settle(core: &mut AppCore) {
    // With everything else going on a disk can take this long for one folder (a build on the machine that runs the tests, 2026-12-30).
    let end = std::time::Instant::now() + Duration::from_secs(30);
    core.tick();
    // The folders beside the list, too: they come in their own time, and that's news for the host.
    let busy = |core: &AppCore| {
        let counts = core.browse.counts.asking.is_some();
        let pending = core.browse_view().pending || core.pool.has_work();
        let names = core.browse.names.as_ref();
        let names = names.is_some_and(|n| n.coming_since().is_some());
        pending || counts || names || core.browse_tree_waits().is_some()
    };
    while busy(core) {
        assert!(
            std::time::Instant::now() < end,
            "no answer: rows {} (sorting {}, reading {}, asking {}), tiles {}, counts {}, tree {}, threads {}",
            core.browse_view().pending,
            core.browse.arranging(),
            core.browse.reading.is_some(),
            core.browse.asking.is_some(),
            core.pool.has_work(),
            core.browse.counts.asking.is_some(),
            core.browse_tree_waits().is_some(),
            core.tree_readers.threads(),
        );
        std::thread::sleep(Duration::from_micros(200));
        core.tick();
    }
}

pub(in crate::app_core_impl) fn filter(core: &mut AppCore, text: &str) {
    core.browse_set_filter(text);
    settle(core);
}

pub(in crate::app_core_impl) fn rows(core: &AppCore) -> Vec<String> {
    let names = (0..core.browse_view().rows).map(|r| core.browse_row(r).unwrap().name);
    names.collect()
}

/// A film that's playing, 90 seconds in.
pub(in crate::app_core_impl) fn plays(core: &mut AppCore) -> blaze_decode::VideoSessionId {
    let (item, id) = (
        core.displayed_item.unwrap(),
        blaze_decode::VideoSessionId(7),
    );
    let mut film = crate::video_native::NativeVideoProxy::new(item, id, false);
    film.on_state_changed(id, VideoSessionState::Playing);
    film.set_position(Duration::from_secs(90));
    core.video = Some(crate::video_native::ActiveVideoBackend::Native(film));
    id
}

/// The viewer as it was, with a film playing.
pub(in crate::app_core_impl) struct Undisturbed {
    item: Option<usize>,
    epoch: u64,
    deck: u64,
    source: Arc<dyn ItemSource>,
    pub(in crate::app_core_impl) checked: Arc<[usize]>,
}

impl Undisturbed {
    pub(in crate::app_core_impl) fn of(core: &AppCore) -> Self {
        Undisturbed {
            item: core.displayed_item,
            epoch: core.epoch,
            deck: core.content_gen,
            source: core.source.clone(),
            checked: core.selection.items(),
        }
    }
}

/// The film from [`plays`] still plays, and nothing else has changed, either.
pub(in crate::app_core_impl) fn looks_undisturbed(
    core: &AppCore,
    was: &Undisturbed,
    film: blaze_decode::VideoSessionId,
    after: &str,
) {
    let Some(crate::video_native::ActiveVideoBackend::Native(v)) = &core.video else {
        panic!("{after}: the film was closed");
    };
    assert_eq!((Some(v.item), v.session_id), (was.item, film), "{after}");
    assert_eq!(v.state(), VideoSessionState::Playing, "{after}");
    assert_eq!(v.position(), Some(Duration::from_secs(90)), "{after}");
    let at = (
        core.displayed_item,
        core.target_item,
        core.playlist.current(),
    );
    assert_eq!(at, (was.item, was.item, was.item), "{after}");
    assert_eq!(
        (core.epoch, core.content_gen),
        (was.epoch, was.deck),
        "{after}"
    );
    assert!(
        Arc::ptr_eq(&core.source, &was.source),
        "{after}: another deck"
    );
    assert_eq!(core.selection.items(), was.checked, "{after}");
    for effect in &core.effects {
        use contract::CoreEffect::{PanelsChanged, SetWake};
        let quiet = matches!(effect, PanelsChanged | SetWake(_));
        assert!(quiet, "{after}: {effect:?}");
    }
}

/// JD's scenario. A film is playing while someone looks for something else by name: nothing they do in Browse, short of
/// opening a file, may touch the film, the order Next goes in, or what's checked.
#[test]
fn looking_for_a_file_leaves_the_film_alone() {
    let mut core = folder(&FILES, 2);
    let film = plays(&mut core);
    core.click_selected(0, false);
    core.click_selected(3, false);
    core.show_browse(true);
    settle(&mut core);
    assert_eq!(rows(&core), FILES);
    core.effects.clear();
    let before = Undisturbed::of(&core);
    let undisturbed = |core: &AppCore, after: &str| looks_undisturbed(core, &before, film, after);

    for typed in ["l", "la", "lake"] {
        filter(&mut core, typed);
        undisturbed(&core, typed);
    }
    assert_eq!(rows(&core), ["Lake.jpg", "Lake at night.jpg"]);
    filter(&mut core, "lakes");
    undisturbed(&core, "no match");
    assert_eq!(
        (core.browse_view().rows, core.browse_view().focus),
        (0, None)
    );
    filter(&mut core, "");
    undisturbed(&core, "cleared");
    assert_eq!(rows(&core), FILES);
    let back = Sort {
        by: SortBy::Name,
        reversed: true,
    };
    core.browse_set_sort(back);
    settle(&mut core);
    undisturbed(&core, "sorted");
    assert_eq!(rows(&core)[0], "Zoo.jpg");
    let before = core.browse_view();
    core.browse_set_layout(Layout::Grid);
    settle(&mut core);
    undisturbed(&core, "grid to list");
    let now = core.browse_view();
    assert_eq!(
        (now.version, now.focus, now.top),
        (before.version, before.focus, before.top)
    );
    assert_eq!(now.layout, Layout::Grid);

    // Next still goes to the next file of the folder, not to the next row.
    core.show_browse(false);
    core.video = None;
    core.advance(Nav::Forward);
    assert_eq!(core.playlist.current(), Some(3));
}

fn paths(names: &[&str]) -> Arc<dyn ItemSource> {
    photos_named(names)
}

/// The same folder, read again.
fn read_again(core: &mut AppCore, names: &[&str]) {
    let here = core.displayed_item.map(|i| core.item_id(i));
    let deck = paths(names);
    let at = (0..deck.len()).find(|&i| Some(item_id(deck.as_ref(), i)) == here);
    core.install_playlist(
        deck,
        PathBuf::from("p"),
        None,
        false,
        at.unwrap_or(0),
        false,
    );
    shown(core);
}

/// The row with this name, as it's drawn now. `nth`: there may be several.
pub(in crate::app_core_impl) fn at(core: &AppCore, name: &str, nth: usize) -> At {
    let row = rows(core)
        .into_iter()
        .enumerate()
        .filter(|(_, n)| *n == name)
        .nth(nth);
    let (row, _) = row.unwrap_or_else(|| panic!("no {name} in {:?}", rows(core)));
    At {
        version: core.browse_view().version,
        row,
    }
}

/// Open the row with this name.
pub(in crate::app_core_impl) fn open_at(core: &mut AppCore, name: &str) -> bool {
    let at = at(core, name, 0);
    core.browse_open(at)
}

pub(in crate::app_core_impl) fn focused(core: &AppCore) -> Option<String> {
    Some(core.browse_row(core.browse_view().focus?)?.name)
}

/// The rows that are checked.
pub(in crate::app_core_impl) fn checked_names(core: &AppCore) -> Vec<String> {
    let all = (0..core.browse_view().rows).map(|r| core.browse_row(r).unwrap());
    all.filter(|r| r.checked).map(|r| r.name).collect()
}

fn on_screen(core: &AppCore) -> String {
    core.source
        .path(core.playlist.current().unwrap())
        .unwrap()
        .display()
        .to_string()
}

fn checked(core: &AppCore) -> Vec<String> {
    let items = core.selection.items();
    items
        .iter()
        .map(|&i| core.source.name(i).to_string())
        .collect()
}

fn open(names: &[&str], here: usize) -> AppCore {
    let mut core = folder(names, here);
    core.show_browse(true);
    settle(&mut core);
    core
}

#[test]
fn the_focus_begins_at_whats_on_screen_and_opening_is_asked_for() {
    let mut core = open(&FILES, 2);
    assert_eq!(focused(&core).as_deref(), Some("Concert.mp4"));
    assert!(core.browse_row(2).unwrap().here);
    core.browse_move_focus(1);
    assert_eq!(focused(&core).as_deref(), Some("Lake.jpg"));
    core.browse_move_focus(-100);
    assert_eq!(focused(&core).as_deref(), Some("Beach 2.jpg"));
    core.browse_move_focus(100);
    assert_eq!(focused(&core).as_deref(), Some("Zoo.jpg"));
    assert_eq!(core.playlist.current(), Some(2), "looking isn't opening");
    filter(&mut core, "night");
    assert_eq!(focused(&core), None, "nobody has chosen that one");
    assert!(core.browse_open(at(&core, "Lake at night.jpg", 0)));
    assert_eq!(on_screen(&core), "p/Lake at night.jpg");
    assert_eq!(rows(&core), ["Lake at night.jpg"], "the filter stays");
    shown(&mut core);
    core.advance(Nav::Forward);
    assert_eq!(
        on_screen(&core),
        "p/Sunset.jpg",
        "in the order of the folder"
    );
}

/// The focus stays at its file for as long as it's listed, goes to the first one that's found when a filter takes it away, and
/// comes back after nothing had matched.
#[test]
fn the_focus_follows_its_file() {
    let mut core = open(&FILES, 4);
    filter(&mut core, "a");
    assert_eq!(focused(&core).as_deref(), Some("Lake at night.jpg"));
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("Lake at night.jpg"));
    core.browse_set_sort(Sort::default());
    filter(&mut core, "xyz");
    assert_eq!(focused(&core), None);
    core.browse_move_focus(1);
    assert_eq!(focused(&core), None, "there's no row to go to");
    filter(&mut core, "");
    assert_eq!(focused(&core).as_deref(), Some("Lake at night.jpg"));
    // Filtered out: nothing is selected until it's back. A command would be about something that nobody has chosen (2026-12-30).
    filter(&mut core, "e"); // Beach 2, Beach 10, Concert, Lake, Lake at night, Sunset
    filter(&mut core, "set");
    assert_eq!(focused(&core), None);
    assert_eq!(core.browse_view().selected, 0);
    filter(&mut core, "");
    assert_eq!(focused(&core).as_deref(), Some("Lake at night.jpg"));
    assert_eq!(core.playlist.current(), Some(4));
    // Unless somebody has gone to another one meanwhile: Down goes to the first that's there.
    filter(&mut core, "beach");
    core.browse_enter_rows();
    assert_eq!(focused(&core).as_deref(), Some("Beach 2.jpg"));
    filter(&mut core, "");
    assert_eq!(focused(&core).as_deref(), Some("Beach 2.jpg"));
}

/// Every word counts, wherever it is. Capitals and accents don't, however a drive stores them.
#[test]
fn a_filter_finds_what_people_type() {
    let names = [
        "Cafe\u{301} Noir.jpg",
        "Caf\u{e9} Blanc.jpg",
        "cafe 3.jpg",
        "ÉCOLE.jpg",
        "が.jpg",
        "か\u{3099}2.jpg",
    ];
    let mut core = open(&names, 0);
    let count = |core: &mut AppCore, text: &str| {
        filter(core, text);
        core.browse_view().rows
    };
    for typed in ["cafe", "CAFÉ", "cafe\u{301}", "  caf  "] {
        assert_eq!(count(&mut core, typed), 3, "{typed}");
    }
    assert_eq!(count(&mut core, "blanc cafe"), 1);
    assert_eq!(count(&mut core, "école"), 1);
    assert_eq!(count(&mut core, "が"), 2);
    assert_eq!(count(&mut core, ".jpg"), 6);
    assert_eq!(count(&mut core, "p/"), 0, "folders aren't part of the name");
    assert_eq!(count(&mut core, "   "), 6);
}

/// Two folders with files of the same names. Each row is its own file.
#[test]
fn files_with_the_same_name_stay_apart() {
    let names = [
        "a/IMG_1.jpg",
        "a/IMG_2.jpg",
        "b/IMG_1.jpg",
        "b/IMG_2.jpg",
        "IMG_1.jpg",
    ];
    let mut core = open(&names, 0);
    filter(&mut core, "img_1");
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: false,
    });
    settle(&mut core);
    let folders: Vec<_> = (0..3).map(|r| core.browse_row(r).unwrap().folder).collect();
    assert_eq!(folders, ["a", "b", ""]);
    assert!(core.browse_check(at(&core, "IMG_1.jpg", 1), false));
    assert_eq!(*core.selection.items(), [2]);
    let marks: Vec<_> = (0..3)
        .map(|r| core.browse_row(r).unwrap().checked)
        .collect();
    assert_eq!(marks, [false, true, false]);
    assert!(core.browse_focus(at(&core, "IMG_1.jpg", 1)));
    // One is added before all of them: each keeps its own identity.
    read_again(
        &mut core,
        &[
            "a/IMG_0.jpg",
            "a/IMG_1.jpg",
            "a/IMG_2.jpg",
            "b/IMG_1.jpg",
            "b/IMG_2.jpg",
            "IMG_1.jpg",
        ],
    );
    settle(&mut core);
    let view = core.browse_view();
    let row = core.browse_row(view.focus.unwrap()).unwrap();
    assert_eq!((view.rows, &*row.folder, row.checked), (3, "b", true));
    assert!(core.browse_open(At {
        version: view.version,
        row: view.focus.unwrap()
    }));
    assert_eq!(on_screen(&core), "p/b/IMG_1.jpg");
}

/// The folder is read again while someone looks at rows of before. A click then still means the file that was drawn.
#[test]
fn a_click_means_the_file_that_was_drawn() {
    let mut core = open(&FILES, 0);
    filter(&mut core, "lake");
    let night = at(&core, "Lake at night.jpg", 0);
    let lake = at(&core, "Lake.jpg", 0);
    let without_lake = [
        "Aardvark.jpg",
        "Beach 2.jpg",
        "Lake at night.jpg",
        "Zoo.jpg",
    ];
    read_again(&mut core, &without_lake);
    // No answer yet: these are the old rows.
    assert_eq!(rows(&core), ["Lake.jpg", "Lake at night.jpg"]);
    assert!(!core.browse_open(lake), "it's gone");
    assert!(!core.browse_check(lake, false));
    assert_eq!(on_screen(&core), "p/Beach 2.jpg");
    assert!(core.browse_check(night, false));
    assert_eq!(checked(&core), ["Lake at night.jpg"]);
    assert!(core.browse_open(night));
    assert_eq!(on_screen(&core), "p/Lake at night.jpg");
    settle(&mut core);
    assert_eq!(rows(&core), ["Lake at night.jpg"]);
    // Those rows are history now.
    assert!(
        !core.browse_open(night) && !core.browse_check(night, false) && !core.browse_focus(night)
    );
    assert!(!core.browse_check_all(night.version));
    // Nor is the row that's at the same place now.
    let same_place = At { row: 0, ..night };
    assert!(core.browse_row(0).is_some());
    assert!(!core.browse_open(same_place) && !core.browse_check(same_place, false));
}

#[test]
fn a_file_that_vanishes_hands_the_focus_to_its_neighbour() {
    let mut core = open(&FILES, 0);
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    core.browse_focus(at(&core, "Lake.jpg", 0));
    core.browse_scrolled(at(&core, "Sunset.jpg", 0));
    // Backwards by name, Concert comes after Lake.
    read_again(
        &mut core,
        &[
            "Aardvark.jpg",
            "Beach 2.jpg",
            "Beach 10.jpg",
            "Concert.mp4",
            "Zoo.jpg",
        ],
    );
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("Concert.mp4"));
    let top = core.browse_view().top.unwrap();
    assert_eq!(core.browse_row(top).unwrap().name, "Concert.mp4");
    // Everything is gone, and something else comes.
    core.enter_empty_state();
    settle(&mut core);
    assert_eq!(
        (core.browse_view().rows, core.browse_view().focus),
        (0, None)
    );
}

/// A long folder is still being read. The rows grow, the filter goes on, and nobody loses their place.
#[test]
fn rows_grow_with_the_folder() {
    let names = |n: usize| {
        (0..n)
            .map(|i| format!("IMG {i:04}.jpg"))
            .collect::<Vec<_>>()
    };
    let deck = |n: usize| paths(&names(n).iter().map(String::as_str).collect::<Vec<_>>());
    let mut core = open(&["IMG 0000.jpg", "IMG 0001.jpg"], 0);
    core.scanning = true;
    filter(&mut core, "7");
    assert_eq!(focused(&core), None);
    core.extend_playlist(deck(20));
    settle(&mut core);
    assert_eq!(rows(&core), ["IMG 0007.jpg", "IMG 0017.jpg"]);
    core.browse_focus(at(&core, "IMG 0017.jpg", 0));
    assert!(core.browse_check_all(core.browse_view().version));
    core.extend_playlist(deck(3000));
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("IMG 0017.jpg"));
    assert!(core.browse_view().rows > 500);
    assert_eq!(
        checked(&core),
        ["IMG 0007.jpg", "IMG 0017.jpg"],
        "who comes later doesn't join"
    );
    assert_eq!(core.playlist.current(), Some(0));
}

/// What a command for the checked files is about never changes by looking for something.
#[test]
fn a_filter_never_adds_to_whats_checked() {
    let mut core = open(&FILES, 0);
    core.browse_check(at(&core, "Beach 2.jpg", 0), false);
    core.browse_check(at(&core, "Zoo.jpg", 0), false);
    filter(&mut core, "lake");
    let view = core.browse_view();
    assert_eq!(
        (view.checked, view.checked_hidden),
        (0, 2),
        "the host can say so"
    );
    assert_eq!(checked(&core), ["Beach 2.jpg", "Zoo.jpg"]);
    // Select All in the list makes the rows blue that are there, and checks nothing.
    core.browse_take_keys(true);
    core.handle(contract::CoreEvent::MenuAction(Action::SelectAll));
    assert_eq!(core.browse_view().selected, 2);
    assert_eq!(checked(&core), ["Beach 2.jpg", "Zoo.jpg"]);
    // And then they can be.
    core.handle(contract::CoreEvent::MenuAction(Action::ToggleSelected));
    let four = ["Beach 2.jpg", "Lake.jpg", "Lake at night.jpg", "Zoo.jpg"];
    assert_eq!(checked(&core), four);
    let view = core.browse_view();
    assert_eq!((view.checked, view.checked_hidden), (2, 2));
    assert!(core.selection.all.is_none(), "nothing joins them later");
    filter(&mut core, "no such file");
    core.handle(contract::CoreEvent::MenuAction(Action::SelectAll));
    assert_eq!(checked(&core), four);
    filter(&mut core, "");
    let view = core.browse_view();
    assert_eq!((view.checked, view.checked_hidden), (4, 0));
}

/// Shift takes the rows between, as they're shown. In the folder there are others between them.
#[test]
fn shift_goes_by_the_rows() {
    let names = [
        "a/3 lake.jpg",
        "a/9 sea.jpg",
        "b/1 lake.jpg",
        "b/2 sea.jpg",
        "c/2 lake.jpg",
        "c/4 lake.jpg",
    ];
    let mut core = open(&names, 0);
    filter(&mut core, "lake");
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: false,
    });
    settle(&mut core);
    assert_eq!(
        rows(&core),
        ["1 lake.jpg", "2 lake.jpg", "3 lake.jpg", "4 lake.jpg"]
    );
    core.browse_check(at(&core, "3 lake.jpg", 0), false);
    core.browse_check(at(&core, "1 lake.jpg", 0), true);
    assert_eq!(*core.selection.items(), [0, 2, 4]);
    // The row the range would begin at is filtered out: then it's only the one that was clicked.
    filter(&mut core, "3");
    core.browse_check(at(&core, "3 lake.jpg", 0), true);
    assert_eq!(*core.selection.items(), [2, 4], "taken out again");
}

/// Away and back: everything is as it was, at once. While it's away nothing runs, and no deck is held on to.
#[test]
fn it_comes_back_as_it_was_left() {
    let mut core = open(&FILES, 0);
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    core.browse_set_layout(Layout::Grid);
    filter(&mut core, "a");
    core.browse_focus(at(&core, "Beach 10.jpg", 0));
    core.browse_scrolled(at(&core, "Lake.jpg", 0));
    let before = (core.browse_view(), rows(&core));
    core.show_browse(false);
    assert_eq!(core.tick_browse(core.now), None);
    core.show_browse(true);
    assert_eq!(
        (core.browse_view(), rows(&core)),
        before,
        "without waiting for anything"
    );

    // The folder changes while it's away.
    core.show_browse(false);
    let old = Arc::downgrade(&core.source);
    read_again(
        &mut core,
        &["Aardvark.jpg", "Beach 2.jpg", "Lake.jpg", "Sea.jpg"],
    );
    core.tick();
    // A worker that's just finishing may have it for a moment longer.
    let end = Instant::now() + Duration::from_secs(10);
    while old.upgrade().is_some() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(old.upgrade().is_none(), "nobody holds on to the old deck");
    core.show_browse(true);
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!(
        (&*view.filter, view.sort, view.layout),
        ("a", before.0.sort, Layout::Grid)
    );
    assert_eq!(
        rows(&core),
        ["Sea.jpg", "Lake.jpg", "Beach 2.jpg", "Aardvark.jpg"]
    );
    assert_eq!(core.browse_row(view.top.unwrap()).unwrap().name, "Lake.jpg");
    assert!(view.focus.is_some());
}

#[test]
fn another_folder_starts_without_a_filter() {
    let mut core = open(&FILES, 0);
    let back = Sort {
        by: SortBy::Name,
        reversed: true,
    };
    core.browse_set_sort(back);
    filter(&mut core, "lake");
    core.rebuild_playlist(
        photos_named(&["x.jpg", "y.jpg"]),
        PathBuf::from("q"),
        None,
        false,
        1,
    );
    shown(&mut core);
    assert_eq!(
        rows(&core),
        ["Lake at night.jpg", "Lake.jpg"],
        "until the next tick"
    );
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!((&*view.filter, view.sort), ("", back));
    assert_eq!(rows(&core), ["y.jpg", "x.jpg"]);
    assert_eq!(focused(&core).as_deref(), Some("y.jpg"), "what's on screen");
    // A filter that's typed in the moment before the tick is about the new folder.
    core.rebuild_playlist(photos_named(&FILES), PathBuf::from("p"), None, false, 0);
    core.browse_set_filter("zoo");
    settle(&mut core);
    assert_eq!(rows(&core), ["Zoo.jpg"]);
}

/// Nothing waits while the rows are up to date, and nothing at all while Browse is closed.
#[test]
fn an_idle_browse_wakes_nobody() {
    let mut core = folder(&FILES, 0);
    assert_eq!(core.tick_browse(core.now), None);
    assert!(
        core.browse.rows.is_none(),
        "nothing is made ready for nobody"
    );
    core.show_browse(true);
    assert!(core.tick_browse(core.now).is_some() || !core.browse_view().pending);
    settle(&mut core);
    core.effects.clear();
    for _ in 0..50 {
        assert_eq!(core.tick_browse(core.now), None);
    }
    assert!(core.effects.is_empty(), "{:?}", core.effects);
}

/// A file was deleted a moment ago and is about to leave the deck. The others move up when it does.
#[test]
fn opening_right_after_a_delete_opens_the_right_one() {
    let mut core = open(&FILES, 0);
    let lake = at(&core, "Lake.jpg", 0);
    core.pending_delete = Some((core.now + Duration::from_secs(1), 0));
    assert!(core.browse_open(lake));
    assert_eq!(on_screen(&core), "p/Lake.jpg");
}

/// A drive that has stopped answering. Names are all that Browse asks for, and those are here already.
struct Dead(Vec<String>);

impl ItemSource for Dead {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn name(&self, i: usize) -> &str {
        self.0.get(i).map_or("", |n| n)
    }
    fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
        panic!("Browse read a file")
    }
    fn bytes_prefix(&self, _: usize, _: usize) -> std::io::Result<Vec<u8>> {
        panic!("Browse read a file")
    }
    fn size_hint(&self, _: usize) -> Option<u64> {
        panic!("Browse asked for a size")
    }
    fn sibling_names(&self, _: usize) -> Vec<String> {
        panic!("Browse looked beside a file")
    }
}

#[test]
fn browse_asks_for_names_and_nothing_else() {
    let mut core = test_core();
    core.persist_prefs = false;
    core.source = Arc::new(Dead(FILES.map(|f| format!("trip/{f}")).to_vec()));
    core.playlist = Playlist::new(FILES.len(), 0);
    shown(&mut core);
    core.selection_arrives();
    core.effects.clear();
    core.browse.visible = true;
    let wait = |core: &mut AppCore| {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while core.tick_browse(core.now).is_some() {
            assert!(std::time::Instant::now() < end, "no answer");
            std::thread::sleep(Duration::from_micros(200));
        }
    };
    wait(&mut core);
    for typed in ["l", "lake", "lakes", "", "zoo"] {
        core.browse_set_filter(typed);
        wait(&mut core);
    }
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    wait(&mut core);
    let row = core.browse_row(0).unwrap();
    assert_eq!((&*row.name, &*row.folder), ("Zoo.jpg", "trip"));
    core.browse_check(at(&core, "Zoo.jpg", 0), false);
    assert!(
        !core.thumbs.enabled && !core.pool.has_work(),
        "and no picture is made"
    );
}

/// All that are listed, in the moment after the folder was read again: those files, and none of the others that are in
/// their places now.
#[test]
fn checking_all_right_after_the_folder_was_read_again() {
    let mut core = open(&FILES, 0);
    filter(&mut core, "lake");
    let version = core.browse_view().version;
    read_again(
        &mut core,
        &[
            "A.jpg",
            "Beach 2.jpg",
            "Lake at night.jpg",
            "Lake new.jpg",
            "Zoo.jpg",
        ],
    );
    assert!(core.browse_check_all(version));
    assert_eq!(checked(&core), ["Lake at night.jpg"]);
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!((view.rows, view.checked, view.checked_hidden), (2, 1, 0));
}

/// An answer that comes after the next question is thrown away, whatever it says.
#[test]
fn a_late_answer_changes_nothing() {
    let mut core = open(&FILES, 0);
    core.browse_set_filter("beach");
    let late = core.browse.answer_by_hand(&core.source.clone(), Some(0));
    core.browse_set_filter("zoo");
    let version = core.browse_view().version;
    assert!(!core.browse.take(late));
    assert_eq!(
        (core.browse_view().version, core.browse_view().pending),
        (version, true)
    );
    settle(&mut core);
    assert_eq!(rows(&core), ["Zoo.jpg"]);
}

/// Someone goes on with the arrow keys while the rows are made anew. Where they are now counts.
#[test]
fn moving_on_while_the_rows_are_made() {
    let mut core = open(&FILES, 0);
    core.browse_set_filter("a");
    let answer = core.browse.answer_by_hand(&core.source.clone(), Some(0));
    core.browse_focus(at(&core, "Lake.jpg", 0));
    assert!(core.browse.take(answer));
    assert_eq!(focused(&core).as_deref(), Some("Lake.jpg"));
    // To a row that isn't there any more, though, there's no going, and nobody has chosen another one.
    core.browse_set_filter("beach");
    let answer = core.browse.answer_by_hand(&core.source.clone(), Some(0));
    core.browse_focus(at(&core, "Lake at night.jpg", 0));
    assert!(core.browse.take(answer));
    assert_eq!(focused(&core), None);
}

/// Whatever someone does in Browse, in whatever order, against the simplest way to say what's right.
#[test]
fn nothing_random_opens_or_checks_another_file() {
    let runs = std::env::var("BLAZE_BROWSE_RUNS")
        .ok()
        .and_then(|n| n.parse().ok());
    for seed in 0..runs.unwrap_or(60) {
        let mut rng = blaze_core::SplitMix64::new(seed);
        let mut pick = |n: usize| (rng.next_u64() % n as u64) as usize;
        let mut all: Vec<String> = Vec::new();
        for i in 0..40 {
            let folder = ["", "a/", "b/", "a/c/"][pick(4)];
            let word = ["Lake", "lake house", "Sea", "Caf\u{e9}", "cafe\u{301}"][pick(5)];
            all.push(format!("{folder}{word} {}.jpg", (i * 7) % 23));
        }
        all.sort();
        all.dedup();
        let deck = |names: &[String]| paths(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let mut core = open(
            &all.iter().map(String::as_str).collect::<Vec<_>>(),
            pick(all.len()),
        );
        let mut here = on_screen(&core);
        let mut marks = std::collections::BTreeSet::<String>::new();
        let path = |n: &str| format!("p/{n}");
        for step in 0..60 {
            let what = format!("seed {seed}, step {step}");
            let view = core.browse_view();
            let row = At {
                version: view.version,
                row: pick(view.rows.max(1)),
            };
            // Which file that is, going by how it was drawn.
            let drawn = core.browse_row(row.row).map(|r| match &*r.folder {
                "" => r.name,
                f => format!("{f}/{}", r.name),
            });
            let there = drawn.as_ref().is_some_and(|d| all.contains(d));
            match pick(12) {
                0..=2 => core.browse_set_filter(["", "lake", "cafe", "1", "sea 2", "zzz"][pick(6)]),
                3 => core.browse_set_sort(Sort {
                    by: [SortBy::Folder, SortBy::Name][pick(2)],
                    reversed: pick(2) == 0,
                }),
                4 => core.browse_move_focus(pick(9) as isize - 4),
                5 => {
                    assert_eq!(core.browse_open(row), there, "{what}");
                    if there {
                        here = path(&drawn.unwrap());
                        shown(&mut core);
                    }
                }
                6 | 7 => {
                    assert_eq!(core.browse_check(row, false), there, "{what}");
                    if there && !marks.remove(&path(drawn.as_ref().unwrap())) {
                        marks.insert(path(&drawn.unwrap()));
                    }
                }
                // Some file comes or goes, but not the one on screen.
                8 => {
                    let gone = pick(all.len());
                    if path(&all[gone]) != here && all.len() > 3 {
                        marks.remove(&path(&all.remove(gone)));
                    }
                    all.push(format!("Lake new {seed} {step}.jpg"));
                    all.sort();
                    core.install_playlist(
                        deck(&all),
                        PathBuf::from("p"),
                        None,
                        false,
                        all.iter().position(|n| path(n) == here).unwrap(),
                        false,
                    );
                    shown(&mut core);
                }
                9 => core.show_browse(false),
                10 => core.show_browse(true),
                _ => settle(&mut core),
            }
            if pick(3) == 0 {
                core.show_browse(true);
                settle(&mut core);
                let view = core.browse_view();
                let words = view.filter.replace("cafe", "caf");
                let has = |n: &String| {
                    let name = n.rsplit('/').next().unwrap().to_lowercase();
                    words.split(' ').all(|w| name.contains(w))
                };
                let mut want: Vec<&String> = all.iter().filter(|n| has(n)).collect();
                let mut got: Vec<String> = Vec::new();
                for r in 0..view.rows {
                    let r = core.browse_row(r).unwrap();
                    got.push(if r.folder.is_empty() {
                        r.name
                    } else {
                        format!("{}/{}", r.folder, r.name)
                    });
                }
                if view.sort.by == SortBy::Folder {
                    if view.sort.reversed {
                        want.reverse();
                    }
                    assert_eq!(got.iter().collect::<Vec<_>>(), want, "{what}");
                } else {
                    let mut sorted: Vec<&String> = got.iter().collect();
                    sorted.sort();
                    assert_eq!(sorted, want, "{what}");
                }
                assert!(view.focus.is_none() || !want.is_empty(), "{what}");
                assert_eq!(view.checked + view.checked_hidden, marks.len(), "{what}");
            }
            assert_eq!(on_screen(&core), here, "{what}");
            let items = core.selection.items();
            let now = items
                .iter()
                .map(|&i| core.source.path(i).unwrap().display().to_string());
            assert_eq!(
                now.collect::<std::collections::BTreeSet<_>>(),
                marks,
                "{what}"
            );
        }
    }
}

/// Typed, and Select All or Return at once, before the rows are there. What's still listed was for another filter, so
/// neither is about it.
/// Check All by the photo doesn't wait for that: it's about what the viewer goes through (task #414).
#[test]
fn nothing_is_done_to_rows_from_before_the_last_letter() {
    let mut core = open(&FILES, 0);
    core.browse_set_filter("lake");
    assert!(core.browse_view().pending);
    core.browse_take_keys(true);
    core.handle(contract::CoreEvent::MenuAction(Action::SelectAll));
    assert!(!core.browse_check_all(core.browse_view().version));
    assert!(core.selection.is_empty(), "{:?}", checked(&core));
    core.browse_move_focus(2);
    assert!(!core.browse_open_focus());
    assert_eq!(core.playlist.current(), Some(0));
    settle(&mut core);
    assert!(core.browse_check_all(core.browse_view().version));
    assert_eq!(checked(&core), ["Lake.jpg", "Lake at night.jpg"]);
    // Nothing is selected yet, and Return in the filter begins at the first one.
    assert!(!core.browse_open_focus());
    core.browse_open_found();
    assert_eq!(on_screen(&core), "p/Lake.jpg");
    // More of the folder is another matter: what's listed is still what was asked for.
    core.deselect_all();
    let more = [&FILES[..], &["Zoo and lake.jpg"]].concat();
    core.extend_playlist(paths(&more));
    core.browse_set_layout(Layout::List);
    core.follow_in_browse();
    assert!(core.browse_view().pending);
    assert!(core.browse_check_all(core.browse_view().version));
    assert_eq!(checked(&core), ["Lake.jpg", "Lake at night.jpg"]);
    // Nothing matches: there's nothing to open.
    filter(&mut core, "zzz");
    assert!(!core.browse_open_focus());
}

/// A photo library that hasn't said yet which photos it has. They have no identity, only a place, and that's enough for
/// as long as nothing else changes.
#[test]
fn a_photo_without_an_identity_keeps_the_focus() {
    struct Unknown(usize);
    impl ItemSource for Unknown {
        fn len(&self) -> usize {
            self.0
        }
        fn name(&self, _: usize) -> &str {
            ""
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
        fn remote(&self) -> bool {
            true
        }
    }
    let deck: Arc<dyn ItemSource> = Arc::new(Unknown(9));
    let mut browse = crate::browse::Browse::default();
    let answer = browse.answer_by_hand(&deck, Some(4));
    assert!(browse.take(answer));
    assert_eq!(browse.focus.as_ref().unwrap().entry, 4);
    browse.sort.reversed = true;
    let answer = browse.answer_by_hand(&deck, Some(0));
    assert!(browse.take(answer));
    assert_eq!(browse.focus.as_ref().unwrap().entry, 4);
}

/// Should the thread ever die, nobody waits for it, and typing on gets the rows.
#[test]
fn a_thread_that_died_is_replaced() {
    struct Breaks(std::sync::atomic::AtomicBool);
    impl ItemSource for Breaks {
        fn len(&self) -> usize {
            2
        }
        fn name(&self, i: usize) -> &str {
            let first = self.0.swap(false, std::sync::atomic::Ordering::Relaxed);
            assert!(!first, "as if something had gone wrong");
            ["a.jpg", "b.jpg"][i]
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
    let deck: Arc<dyn ItemSource> = Arc::new(Breaks(true.into()));
    let mut browse = crate::browse::Browse::default();
    let wait = |browse: &mut crate::browse::Browse| {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while browse.pending() && std::time::Instant::now() < end {
            browse.poll();
        }
        assert!(!browse.pending());
    };
    browse.ask(&Listing::of_deck(&deck), None);
    wait(&mut browse);
    assert!(browse.rows.is_none());
    browse.filter = "b".into();
    browse.ask(&Listing::of_deck(&deck), None);
    wait(&mut browse);
    assert_eq!(*browse.rows.as_ref().unwrap().entries, [1]);
}
