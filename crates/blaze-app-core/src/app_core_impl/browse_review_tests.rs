//! What an adversarial review of Browse found (2026-12-29), each as somebody would run into it.

use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{filter, focused, rows, settle, shown};
use super::super::browse_tiles::tests::{browsing, finish, look, picture};
use super::*;
use crate::app_core_impl::test_support::{photos_named, test_core, FakeArchive};
use crate::browse::{At, Sort, SortBy};
use crate::browse_folder::Trouble;
use crate::contract::{CoreEffect, CoreEvent};

const FILES: [&str; 7] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/c.jpg",
    "trip/lake.jpg",
    "trip/in/x.jpg",
    "trip/in/y.jpg",
    "other/z.jpg",
];

fn row_of(core: &AppCore, name: &str) -> At {
    let row = rows(core).iter().position(|n| n == name);
    At {
        version: core.browse_view().version,
        row: row.unwrap_or_else(|| panic!("{name} isn't listed")),
    }
}

/// What the viewer has on screen, or is on its way to.
fn wanted(core: &AppCore) -> &str {
    core.source.name(core.target_item.unwrap())
}

/// What the host does with an open: it has the core begin it. Whether the folder would be remembered.
fn begin(core: &mut AppCore) -> bool {
    let scan = |e: &CoreEffect| matches!(e, CoreEffect::BeginDirScan { .. });
    let at = core
        .effects
        .iter()
        .position(scan)
        .expect("nothing is opened");
    let CoreEffect::BeginDirScan {
        source,
        cursor,
        remember_folder,
    } = core.effects.remove(at)
    else {
        unreachable!()
    };
    core.begin_dir_scan(source, cursor, remember_folder);
    remember_folder
}

fn wait(core: &mut AppCore, what: &str, done: impl Fn(&AppCore) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !done(core) {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_micros(200));
        core.poll_dir_scan(); // the host does that
        core.tick();
    }
}

/// Somebody types and presses Down before the rows are new. The next file of the old rows isn't one they've asked for.
#[test]
fn an_arrow_right_after_typing_waits_for_the_new_rows() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    core.browse_set_filter("lake");
    let key = BlazeKey::ArrowDown;
    let mods = Default::default();
    core.handle(CoreEvent::KeyDown {
        key,
        mods,
        repeat: false,
    });
    core.handle(CoreEvent::KeyUp { key });
    assert_eq!(wanted(&core), "a.jpg", "b.jpg isn't what was typed");
    settle(&mut core);
    assert_eq!(rows(&core), ["lake.jpg"]);
    assert_eq!(focused(&core).as_deref(), Some("lake.jpg"));
    assert_eq!(wanted(&core), "lake.jpg", "it's selected, so it's shown");
    // Without an arrow, typing shows nothing.
    filter(&mut core, "c");
    assert_eq!(wanted(&core), "lake.jpg");
}

/// Two clicks, and the first photo takes its time. The second click counts.
#[test]
fn the_last_click_wins() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    // Nothing is known about any of them, and no picture ever comes.
    core.failed.clear();
    core.failed_reason.clear();
    core.results = std::sync::mpsc::channel().1;
    core.browse_click(row_of(&core, "c.jpg"));
    assert_eq!(wanted(&core), "c.jpg");
    assert_eq!(core.displayed_item, Some(0));
    core.browse_click(row_of(&core, "a.jpg"));
    assert_eq!(wanted(&core), "a.jpg", "back to the one on screen");
    assert_eq!(core.playlist.current(), core.displayed_item);

    // The same with a photo of another folder, which is only being read.
    for back_to in ["a.jpg", "b.jpg"] {
        core.browse_to(root.join("other"));
        settle(&mut core);
        core.browse_click(row_of(&core, "z.jpg"));
        begin(&mut core);
        core.browse_back();
        // The host doesn't hear of what has been read before the next click.
        let listed = |core: &AppCore| rows(core).iter().any(|n| n == back_to);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !listed(&core) {
            assert!(std::time::Instant::now() < end);
            let now = core.now;
            core.tick_browse(now);
        }
        core.browse_click(row_of(&core, back_to));
        std::thread::sleep(Duration::from_millis(30));
        core.poll_dir_scan();
        assert_eq!(core.root, root.join("trip"), "{back_to}");
        assert_eq!(wanted(&core), back_to);
        assert!(!core.scanning);
        shown(&mut core);
    }

    // The folder on screen being read again isn't something else that opens, so that goes on.
    std::fs::write(root.join("trip/new.jpg"), b"x").unwrap();
    core.rescan_current_folder();
    begin(&mut core);
    core.browse_click(row_of(&core, "c.jpg"));
    wait(&mut core, "it's read", |c| !c.scanning);
    assert_eq!(core.source.len(), 5);
}

/// A click and the arrows only look around, so nothing about it is kept on disk (ADR-022). Loading a folder into the viewer
/// is an open like any other.
#[test]
fn a_click_isnt_remembered() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_click(row_of(&core, "z.jpg"));
    assert!(!begin(&mut core));
    wait(&mut core, "it opens", |c| c.root.ends_with("other"));
    wait(&mut core, "all of it", |c| !c.scanning);
    assert_eq!(core.settings.last_folder, None);
    core.browse_view_folder(None);
    assert!(begin(&mut core));
    wait(&mut core, "all of it", |c| !c.scanning);
    assert_eq!(core.settings.last_folder, Some(root.join("other")));
}

/// With nothing open, Browse begins in the folder of the last open. Nobody waits for the drive that's on, and when it's
/// gone, another folder is listed.
#[test]
fn browse_opens_at_once_when_the_last_folder_is_gone() {
    let mut core = test_core();
    core.persist_prefs = false;
    let gone = if cfg!(windows) {
        r"C:\nobody\has\this"
    } else {
        "/nobody/has/this"
    };
    core.settings.last_folder = Some(gone.into());
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    core.browse.read = Some(Arc::new(move |folder, shown, off| {
        log.lock().unwrap().push(folder.to_path_buf());
        crate::browse_folder::read(folder, shown, off)
    }));
    core.show_browse(true);
    assert_eq!(core.browse_view().folder.as_deref(), Some(Path::new(gone)));
    settle(&mut core);
    let view = core.browse_view();
    assert_ne!(view.folder.as_deref(), Some(Path::new(gone)));
    assert_eq!(view.trouble, None);
    assert_eq!(asked.lock().unwrap()[0], Path::new(gone));
    // Somebody who goes to a folder that's gone hears that, and stays there.
    core.browse_to(gone.into());
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!(view.folder.as_deref(), Some(Path::new(gone)));
    assert!(view.trouble.is_some());
}

/// The folder has vanished while its rows were being put in order. The order comes too late then.
#[test]
fn a_vanished_folder_has_no_rows() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse.read = Some(Arc::new(|_, _, _| Err(Trouble::Gone)));
    core.browse_refresh();
    core.tick(); // now it's being read
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    std::thread::sleep(Duration::from_millis(50)); // both answers are there
    settle(&mut core);
    let view = core.browse_view();
    assert!(view.trouble.is_some());
    assert_eq!(view.rows, 0);
}

/// Show Current Photo in an archive or an album, where Browse stays with the same files and only the filter goes.
#[test]
fn show_current_photo_lists_the_same_files_again() {
    let mut core = test_core();
    core.rebuild_playlist(
        photos_named(&["Beach.jpg", "Lake.jpg", "Zoo.jpg"]),
        PathBuf::from("p"),
        None,
        false,
        1,
    );
    shown(&mut core);
    core.show_browse(true);
    filter(&mut core, "zoo");
    assert_eq!(rows(&core), ["Zoo.jpg"]);
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(rows(&core), ["Beach.jpg", "Lake.jpg", "Zoo.jpg"]);
    assert_eq!(focused(&core).as_deref(), Some("Lake.jpg"));
}

/// Pictures are being made, and somebody goes to a folder that can't be read. Blaze falls asleep there.
#[test]
fn nothing_stays_busy_in_a_folder_that_cant_be_read() {
    let names: Vec<String> = (0..200).map(|i| format!("trip/{i:03}.jpg")).collect();
    let (_dir, root) = tree(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let (mut core, _) = browsing(&root);
    let version = core.browse_view().version;
    core.browse_in_view(At { version, row: 0 }, At { version, row: 19 }, 256);
    core.tick();
    assert!(core.browse.tiles.working());
    core.browse_to(root.join("nowhere"));
    settle(&mut core);
    assert!(core.browse_view().trouble.is_some());
    wait(&mut core, "it stays busy", |c| !c.browse.tiles.working());
    // Something else may still be on its way then, on a machine with much to do.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let now = core.now;
        let Some(next) = core.tick_browse(now) else {
            break;
        };
        assert!(
            std::time::Instant::now() < end,
            "it never falls asleep: {:?}, sizes {}, due {:?}, watch {:?}",
            next.saturating_duration_since(now),
            core.browse.sizes.adding.is_some(),
            core.browse.sizes.due,
            core.browse.watch.due,
        );
        std::thread::sleep(Duration::from_micros(200));
        core.tick();
    }
    // Back in the folder, everything is made after all.
    core.browse_back();
    settle(&mut core);
    look(&mut core, 0..=19, 256);
    assert!((0..20).all(|r| core.browse_tile(r).is_some()));
}

/// Two archives with a `001.jpg` each. Those are two pictures.
#[test]
fn archives_keep_their_pictures_apart() {
    let mut core = test_core();
    let decode = move |source: &dyn ItemSource,
                       _: usize,
                       fit: Option<FitBox>,
                       _: bool,
                       _,
                       _: &std::sync::atomic::AtomicBool| {
        let mut picture = picture(fit.map_or(8, |f| f.max_width), 8);
        let first = source.container() == Some(Path::new("one.zip"));
        picture.pixels.fill(if first { 1 } else { 2 });
        Ok(picture)
    };
    (core.pool, core.results) = crate::decode_pool::DecodePool::new(1, 1 << 30, Arc::new(decode));
    let mut colours = Vec::new();
    for zip in ["one.zip", "two.zip", "one.zip"] {
        let archive = FakeArchive {
            names: vec!["001.jpg".into(), "002.jpg".into()],
            container: zip.into(),
        };
        core.rebuild_playlist(Arc::new(archive), zip.into(), None, false, 0);
        shown(&mut core);
        core.show_browse(true);
        settle(&mut core);
        // Not for a moment, either.
        if let Some(early) = core.browse_tile(0) {
            assert_eq!(early.rgba[0], if zip == "one.zip" { 1 } else { 2 });
        }
        look(&mut core, 0..=1, 256);
        finish(&mut core);
        colours.push(core.browse_tile(0).unwrap().rgba[0]);
    }
    assert_eq!(colours, [1, 2, 1]);
}

/// The viewer has another folder open, with what's below it or without.
fn view(core: &mut AppCore, folder: &Path, recursive: bool) {
    let scan = blaze_core::open::Source::Scan {
        roots: vec![folder.to_path_buf()],
        recursive,
    };
    let first = blaze_core::open::Cursor::First;
    let found = crate::scan::resolve_scan(&scan, &first, core.settings.shown(), None);
    core.rebuild_playlist(
        found.source,
        folder.to_path_buf(),
        Some(folder.to_path_buf()),
        recursive,
        0,
    );
    shown(core);
    settle(core);
}

/// The names of the selected files that a command would be about.
fn selected(core: &AppCore) -> Vec<&str> {
    let items = core.selection.items();
    let names = items.iter().map(|&i| core.source.name(i));
    names.map(crate::browse::file_name).collect()
}

/// Select All in the viewer, while it's still reading a large folder, and then Deselect All in Browse. What's found after
/// that isn't selected, or the next command would be about files that nobody has chosen.
#[test]
fn deselect_all_ends_a_select_all() {
    let (_dir, root) = tree(&FILES);
    let more = || std::iter::once("later.jpg".to_string());
    for elsewhere in [false, true] {
        let mut core = viewing(&root, "trip", 0);
        core.scanning = true;
        core.select_all();
        assert_eq!(core.selection.len(), 4);
        if elsewhere {
            core.browse_to(root.join("other"));
            settle(&mut core);
        }
        core.browse_uncheck_all();
        core.selection.grow(4, more);
        // Somewhere else, nobody has said anything about the viewer's folder.
        assert_eq!(core.selection.len(), if elsewhere { 5 } else { 0 });
    }
}

/// A file is checked in its folder, and the viewer comes there by way of the folder above it, or the other way around.
#[test]
fn a_check_belongs_to_the_file_wherever_the_viewer_is() {
    let (_dir, root) = tree(&FILES);
    let (trip, inner) = (root.join("trip"), root.join("trip/in"));
    let mut core = viewing(&root, "other", 0);
    let checked = |core: &mut AppCore, folder: &Path, name: &str| {
        core.browse_to(folder.to_path_buf());
        settle(core);
        core.browse_row(row_of(core, name).row).unwrap().checked
    };
    core.browse_to(inner.clone());
    settle(&mut core);
    assert!(core.browse_check(row_of(&core, "x.jpg"), false));
    assert_eq!(selected(&core), [""; 0]);
    // With all that's below it.
    view(&mut core, &trip, true);
    assert_eq!(selected(&core), ["x.jpg"], "it's checked, so it's selected");
    core.browse_to(trip.clone());
    settle(&mut core);
    core.browse_check(row_of(&core, "b.jpg"), false);
    assert_eq!(selected(&core), ["b.jpg", "x.jpg"]);
    // Without what's below it, the check is still there.
    view(&mut core, &trip, false);
    assert_eq!(selected(&core), ["b.jpg"]);
    assert!(checked(&mut core, &inner, "x.jpg"));
    view(&mut core, &inner, false);
    assert_eq!(selected(&core), ["x.jpg"]);
    assert!(checked(&mut core, &trip, "b.jpg"));
    // Taken away in one place, it's gone in all of them.
    view(&mut core, &trip, true);
    assert_eq!(selected(&core), ["b.jpg", "x.jpg"]);
    core.browse_to(inner.clone());
    settle(&mut core);
    core.browse_check(row_of(&core, "x.jpg"), false);
    assert_eq!(selected(&core), ["b.jpg"]);
    view(&mut core, &inner, false);
    assert_eq!(selected(&core), [""; 0]);
    assert_eq!(core.selection.at_stake(), (0, 1));
}

/// The deck comes in pieces while the folder is read. A check from Browse is found in a later one, too.
#[test]
fn a_check_is_found_in_what_comes_later() {
    let mut s = crate::selection::Selection::default();
    let ids = |names: &[&str]| {
        let id = |n: &&str| root_path(n);
        names.iter().map(id).collect::<Vec<_>>().into_iter()
    };
    s.set_elsewhere(
        Path::new(&root_path("trip/in")),
        ids(&["trip/in/x.jpg"]),
        true,
    );
    let deck = crate::selection::Deck::Folder { recursive: true };
    s.arrive(deck, Path::new(&root_path("trip")), || ids(&["trip/a.jpg"]));
    assert_eq!(s.len(), 0);
    s.grow(1, || ids(&["trip/in/w.jpg", "trip/in/x.jpg"]));
    assert_eq!(*s.items(), [2]);
}

/// A path as this system writes it.
fn root_path(below: &str) -> String {
    let root = if cfg!(windows) { r"C:\pics" } else { "/pics" };
    let path = below.split('/').fold(PathBuf::from(root), |p, n| p.join(n));
    path.to_str().unwrap().to_string()
}

/// A checked file is removed by another program, and later there's another one with its name. Nobody has checked that one.
#[test]
fn a_new_file_doesnt_inherit_a_check() {
    let (_dir, root) = tree(&FILES);
    for (folder, file) in [
        ("other", "z.jpg"),
        ("trip/in", "x.jpg"),
        ("trip", "late.jpg"), // new to the viewer
        ("trip", "b.jpg"),    // and one it has
    ] {
        let mut core = viewing(&root, "trip", 0);
        let path = root.join(folder).join(file);
        std::fs::write(&path, b"x").unwrap();
        core.browse_to(root.join(folder));
        core.browse_refresh();
        settle(&mut core);
        assert!(core.browse_check(row_of(&core, file), false));
        assert_eq!(core.browse_view().checked, 1);
        std::fs::remove_file(&path).unwrap();
        core.browse_refresh();
        settle(&mut core);
        std::fs::write(&path, b"another").unwrap();
        core.browse_refresh();
        settle(&mut core);
        let row = core.browse_row(row_of(&core, file).row).unwrap();
        assert!(!row.checked, "{folder}/{file}");
        assert_eq!(selected(&core), [""; 0]);
        if file == "late.jpg" {
            std::fs::remove_file(&path).unwrap();
        }
    }
}

/// Somebody opens a few files they've picked, from two folders. The ones among them that are checked are selected, and the
/// others stay checked where they are.
#[test]
fn picked_files_bring_their_checks_along() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip/in", 0);
    for (folder, names) in [("other", vec!["z.jpg"]), ("trip", vec!["a.jpg", "b.jpg"])] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        for name in names {
            assert!(core.browse_check(row_of(&core, name), false));
        }
    }
    let picked = vec![
        root.join("trip/a.jpg"),
        root.join("trip/c.jpg"),
        root.join("other/z.jpg"),
    ];
    let deck = Arc::new(FsSource::new(picked));
    core.rebuild_playlist(deck, root.join("trip"), None, false, 0);
    shown(&mut core);
    settle(&mut core);
    assert_eq!(selected(&core), ["a.jpg", "z.jpg"]);
    view(&mut core, &root.join("trip"), false);
    assert_eq!(selected(&core), ["a.jpg", "b.jpg"]);
    view(&mut core, &root.join("other"), false);
    assert_eq!(selected(&core), ["z.jpg"]);
}

/// Nobody can look into an open folder for a moment. That doesn't say that the checked files in it are gone.
#[test]
fn checks_outlast_a_folder_that_cant_be_read() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "other", 0);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    assert!(core.browse_set_open(row_of(&core, "in"), true));
    settle(&mut core);
    assert!(core.browse_check(row_of(&core, "x.jpg"), false));
    core.browse.read = Some(Arc::new(|folder, shown, off| {
        match folder.ends_with("in") {
            true => Err(Trouble::NotAllowed),
            false => crate::browse_folder::read(folder, shown, off),
        }
    }));
    core.browse_refresh();
    settle(&mut core);
    assert!(!rows(&core).iter().any(|n| n == "x.jpg"));
    core.browse.read = None;
    core.browse_refresh();
    settle(&mut core);
    let row = core.browse_row(row_of(&core, "x.jpg").row).unwrap();
    assert!(row.checked);
}

/// A file that's new in the folder on screen is clicked, for which the folder is read again. Before that has come to
/// anything, another one is clicked.
#[test]
fn the_last_click_wins_in_the_same_folder() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    std::fs::write(root.join("trip/new.jpg"), b"x").unwrap();
    core.browse_refresh();
    settle(&mut core);
    core.browse_click(row_of(&core, "new.jpg"));
    begin(&mut core);
    core.browse_click(row_of(&core, "c.jpg"));
    assert_eq!(wanted(&core), "c.jpg");
    begin(&mut core);
    wait(&mut core, "it's read", |c| !c.scanning);
    assert_eq!(core.source.len(), 5, "the new one is there");
    let current = core.playlist.current().unwrap();
    assert_eq!(core.source.name(current), "c.jpg");
}

/// Somebody types and presses Return, faster than the rows are made. What was selected before isn't what they've typed.
#[test]
fn return_right_after_typing_opens_what_is_found() {
    let (_dir, root) = tree(&FILES);
    for typed in ["lake", "x"] {
        let mut core = viewing(&root, "trip", 0);
        core.browse_set_filter(typed);
        core.browse_open_found();
        assert_eq!(wanted(&core), "a.jpg", "not yet");
        settle(&mut core);
        assert_eq!(
            wanted(&core),
            if typed == "x" { "a.jpg" } else { "lake.jpg" }
        );
        assert!(core.browse_view().has_keys);
    }
    // Down goes into the list, and there the file that's found is shown.
    let mut core = viewing(&root, "trip", 0);
    core.browse_set_filter("lake");
    core.browse_enter_rows();
    settle(&mut core);
    assert_eq!(wanted(&core), "lake.jpg");
    // Whoever has clicked the photo meanwhile doesn't want that any more.
    let mut core = viewing(&root, "trip", 0);
    core.browse_set_filter("lake");
    core.browse_open_found();
    core.browse_take_keys(false);
    settle(&mut core);
    assert_eq!(wanted(&core), "a.jpg");
}

/// Only films are listed, and somebody asks for the photo on screen.
#[test]
fn show_current_photo_lists_its_type() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let only = |media| crate::media::Types::default().with(media, true);
    core.browse_set_types(only(crate::media::Media::Video));
    settle(&mut core);
    assert_eq!(rows(&core), ["in"]);
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("a.jpg"));
    core.browse_set_types(only(crate::media::Media::Photo));
    core.browse_show_current();
    settle(&mut core);
    let types = core.browse_view().types;
    assert_eq!(types, only(crate::media::Media::Photo), "it's among those");
}

fn press(core: &mut AppCore, key: BlazeKey, mods: contract::Modifiers) {
    core.handle(CoreEvent::KeyDown {
        key,
        mods,
        repeat: false,
    });
    core.handle(CoreEvent::KeyUp { key });
}

/// Command+= and Command+- in Browse (the owner, 2026-12-29), each layout by itself. By the photo they do what they always did.
#[test]
fn keys_change_the_size_of_the_pictures() {
    use crate::browse::Layout;
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let mac = cfg!(target_os = "macos");
    let mods = contract::Modifiers {
        logo: mac,
        ctrl: !mac,
        ..Default::default()
    };
    for layout in [Layout::List, Layout::Grid] {
        core.browse_set_layout(layout);
        let usual = core.browse_size(layout);
        press(&mut core, BlazeKey::Equal, mods);
        assert_eq!(core.browse_size(layout), usual, "the photo has the keys");
        assert!(!core.browse_took_key());
        core.browse_take_keys(true);
        press(&mut core, BlazeKey::Equal, mods);
        assert!(core.browse_took_key());
        assert!(core.browse_size(layout) > usual);
        press(&mut core, BlazeKey::Minus, mods);
        assert_eq!(core.browse_size(layout), usual);
        for _ in 0..20 {
            press(&mut core, BlazeKey::Minus, mods);
        }
        assert_eq!(core.browse_size(layout), *layout.sizes().start());
        for _ in 0..20 {
            press(&mut core, BlazeKey::Equal, mods);
        }
        assert_eq!(core.browse_size(layout), *layout.sizes().end());
        // From between two steps, it's the next one in that direction.
        core.browse_set_size(layout, 50.0);
        press(&mut core, BlazeKey::Equal, mods);
        assert!((51.0..=64.0).contains(&core.browse_size(layout)));
        core.browse_take_keys(false);
    }
    assert_eq!(wanted(&core), "a.jpg");
}

/// A chord that means something here isn't also the menu bar's: Command+Up went up two folders at once. What Browse has no use
/// for is still everybody else's.
#[test]
fn the_host_hears_whose_key_it_was() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip/in", 0);
    let chord = contract::Modifiers {
        logo: cfg!(target_os = "macos"),
        alt: !cfg!(target_os = "macos"),
        ..Default::default()
    };
    press(&mut core, BlazeKey::ArrowUp, chord);
    assert!(!core.browse_took_key(), "the photo has the keys");
    core.browse_take_keys(true);
    press(&mut core, BlazeKey::ArrowUp, chord);
    assert!(core.browse_took_key());
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    press(&mut core, BlazeKey::KeyM, chord); // Minimize
    assert!(!core.browse_took_key());
}

/// Move Checked To is about the checked files, and says so. So it does the same wherever somebody is, and never means the blue rows (task #414).
#[test]
fn a_command_that_names_the_checked_files_works_from_the_list() {
    for keys in [false, true] {
        let (_dir, root) = tree(&FILES);
        let mut core = viewing(&root, "trip", 0);
        core.settings.quick_sort[0].folder = Some(root.join("other"));
        core.click_selected(1, false);
        core.browse_take_keys(keys);
        core.sort_selected(0);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while core.batch_running() && std::time::Instant::now() < end {
            core.tick();
            core.poll_quick_sort();
        }
        assert!(root.join("other/b.jpg").exists() && root.join("trip/a.jpg").exists());
        // A button beside the photo is about the photo, and one about a panel or the checked files isn't.
        core.browse_take_keys(true);
        for others in [
            Action::Thumbnails,
            Action::RenameChecked,
            Action::DeleteSelected,
        ] {
            core.browse_gives_way_to(others);
            assert!(core.browse_view().has_keys);
        }
        core.browse_gives_way_to(Action::RotateCw);
        assert!(!core.browse_view().has_keys);
    }
}

/// The viewer has `trip/all.zip` open, which has these files in it.
fn in_an_archive(core: &mut AppCore, archive: &Path) {
    let names = ["001.jpg", "day 2/002.jpg"].map(String::from).to_vec();
    let deck = FakeArchive {
        names,
        container: archive.to_path_buf(),
    };
    core.rebuild_playlist(Arc::new(deck), archive.to_path_buf(), None, false, 0);
    shown(core);
    settle(core);
}

/// The names in the tree, with a `*` at the one somebody is at and brackets around an archive.
fn tree_rows(core: &AppCore) -> Vec<String> {
    let rows = core.browse_tree_rows();
    let name = |r: &crate::fs_tree::Row| {
        let name = if r.is_archive {
            format!("[{}]", r.name)
        } else {
            r.name.to_string()
        };
        if r.is_current {
            format!("{name}*")
        } else {
            name
        }
    };
    rows.iter().map(name).collect()
}

/// An archive is opened. The owner, 2026-12-29: "we should still show the context of the folder tree for where the zip file is
/// located still." A click on its folder leads there, and one on the archive back into it, without reading it again.
#[test]
fn an_archive_is_shown_where_it_is() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/all.zip", "trip/in/x.jpg", "other/z.jpg"]);
    let zip = root.join("trip/all.zip");
    let mut core = viewing(&root, "trip", 0);
    let folders = tree_rows(&core);
    assert!(folders.contains(&"trip*".into()) && !folders.iter().any(|n| n.contains("zip")));
    let row = core.browse_row(row_of(&core, "all.zip").row).unwrap();
    assert!(row.is_archive && !row.is_folder);
    in_an_archive(&mut core, &zip);
    let view = core.browse_view();
    assert_eq!((view.title.as_str(), view.folder), ("all.zip", None));
    assert_eq!(rows(&core), ["001.jpg", "002.jpg"]);
    let inside = tree_rows(&core);
    assert!(inside.contains(&"[all.zip]*".into()), "{inside:?}");
    assert!(inside.contains(&"trip".into()));
    let deck = core.source.clone();
    // Its folder, and back into it.
    core.browse_to(root.join("trip"));
    settle(&mut core);
    assert_eq!(core.browse_view().title, "trip");
    let beside = tree_rows(&core);
    assert!(beside.contains(&"trip*".into()) && beside.contains(&"[all.zip]".into()));
    core.browse_to(zip.clone());
    settle(&mut core);
    assert_eq!(core.browse_view().title, "all.zip");
    assert!(Arc::ptr_eq(&deck, &core.source));
    // Up is the folder that it's in, with the archive selected.
    assert!(core.browse_up());
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("all.zip"));
    // Once something else is open, the tree has folders only.
    view_folder_of(&mut core, &root.join("other"));
    assert!(
        !tree_rows(&core).iter().any(|n| n.contains("zip")),
        "{:?}",
        tree_rows(&core)
    );
}

fn view_folder_of(core: &mut AppCore, folder: &Path) {
    view(core, folder, false);
    core.browse_to(folder.to_path_buf());
    settle(core);
}

/// What an archive is drawn with is its icon. The decoder's stand-in for it, a clear dot, isn't a picture.
#[test]
fn an_archive_has_no_picture() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/all.zip", "trip/book.cbz"]);
    let (mut core, made) = browsing(&root);
    look(&mut core, 0..=2, 256);
    assert_eq!(*made.lock().unwrap(), ["a.jpg"]);
    let has: Vec<bool> = (0..3).map(|r| core.browse_tile(r).is_some()).collect();
    assert_eq!(has, [true, false, false]);
}

/// An archive knows how large the files in it are, also those that nobody has looked at.
#[test]
fn files_in_an_archive_have_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("all.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, size) in [("a.jpg", 10), ("b.jpg", 2000)] {
        let how = zip::write::SimpleFileOptions::default();
        zip.start_file(name, how).unwrap();
        std::io::Write::write_all(&mut zip, &vec![7; size]).unwrap();
    }
    zip.finish().unwrap();
    let source = blaze_source::ZipSource::open(&path, None, |ext| ext == "jpg").unwrap();
    let mut core = test_core();
    core.rebuild_playlist(Arc::new(source), path, None, false, 0);
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    look(&mut core, 0..=1, 128);
    let sizes: Vec<_> = (0..2).map(|r| core.browse_facts(r).unwrap().size).collect();
    assert_eq!(sizes, [Some(10), Some(2000)]);
}

/// A host that keeps a list of what's checked hears of every change by one number.
#[test]
fn the_checks_have_a_number() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let mut seen = vec![core.browse_view().checks];
    core.browse_check(row_of(&core, "b.jpg"), false);
    seen.push(core.browse_view().checks);
    // One goes and another one comes: as many as before, and not the same.
    core.browse_check(row_of(&core, "b.jpg"), false);
    core.browse_check(row_of(&core, "c.jpg"), false);
    seen.push(core.browse_view().checks);
    assert!(seen.windows(2).all(|w| w[0] != w[1]), "{seen:?}");
}

/// Somebody types and presses Return (Ember, 2026-12-29): the first file that was found is opened, and not the one that has come
/// to the place of what was selected.
#[test]
fn return_in_the_filter_opens_the_first_find() {
    let names = [
        "a.jpg",
        "bridge 1.jpg",
        "bridge 2.jpg",
        "garden.jpg",
        "lake.jpg",
    ];
    let files: Vec<String> = names.iter().map(|n| format!("trip/{n}")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 4);
    core.browse_focus(row_of(&core, "garden.jpg"));
    core.browse.top = core.browse.focus.clone(); // scrolled down to it
    core.browse_set_filter("bri");
    core.browse_open_found();
    settle(&mut core);
    assert_eq!(core.browse_view().top.unwrap_or(0), 0, "from the top");
    assert_eq!(focused(&core).as_deref(), Some("bridge 1.jpg"));
    assert_eq!(wanted(&core), "bridge 1.jpg");
    // One that's among them stays selected, also with more letters, and when the filter goes.
    core.browse_focus(row_of(&core, "bridge 2.jpg"));
    for text in ["bridg", "bridge 2", "bridge", ""] {
        core.browse_set_filter(text);
        settle(&mut core);
        assert_eq!(focused(&core).as_deref(), Some("bridge 2.jpg"), "{text}");
    }
    // Nothing is found, and the selection is there again without the filter.
    core.browse_set_filter("nothing like that");
    settle(&mut core);
    core.browse_set_filter("");
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("bridge 2.jpg"));
    // The same for a type: none of the photos is a video.
    let photos = crate::media::Types::default();
    core.browse_set_types(photos);
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("bridge 2.jpg"));
}

/// A folder that's open in the list stays above what's found in it. It isn't what somebody has typed.
#[test]
fn a_folder_that_is_only_there_for_a_find_isnt_it() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    assert!(core.browse_set_open(row_of(&core, "in"), true));
    settle(&mut core);
    for from in ["in", "b.jpg"] {
        core.browse_set_filter("");
        settle(&mut core);
        core.browse_focus(row_of(&core, from));
        core.browse_set_filter("y");
        settle(&mut core);
        assert_eq!(rows(&core), ["in", "y.jpg"]);
        assert_eq!(focused(&core), None, "from {from}");
        core.browse_enter_rows();
        assert_eq!(focused(&core).as_deref(), Some("y.jpg"), "from {from}");
    }
    // Nor with nothing selected.
    core.browse_set_filter("");
    settle(&mut core);
    core.browse.focus = None;
    core.browse_set_filter("y");
    core.browse_enter_rows();
    settle(&mut core);
    assert_eq!(focused(&core).as_deref(), Some("y.jpg"));
}

/// The viewer shows what's in an archive, and somebody deletes that in its folder. The row in the tree goes with it, and an undo
/// brings it back.
#[test]
#[cfg(target_os = "macos")]
fn a_deleted_archive_has_no_row_in_the_tree() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/all.zip", "trip/in/x.jpg", "other/z.jpg"]);
    let zip = root.join("trip/all.zip");
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    in_an_archive(&mut core, &zip);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let there = |core: &AppCore| tree_rows(core).contains(&"[all.zip]".to_string());
    assert!(there(&core));
    core.browse_focus(row_of(&core, "all.zip"));
    core.browse_trash_picked();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    for undone in [false, true] {
        if undone {
            core.undo();
        }
        while core.batch_running() {
            core.poll_quick_sort();
            assert!(std::time::Instant::now() < end);
        }
        settle(&mut core);
        assert_eq!(
            (zip.is_file(), there(&core)),
            (undone, undone),
            "{:?}",
            tree_rows(&core)
        );
    }
}

/// "Holiday.zip · 6 of 36", as a photo in a folder has the folder's name there.
#[test]
fn the_title_names_the_archive() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/all.zip"]);
    let mut core = viewing(&root, "trip", 0);
    assert_eq!(core.archive_title(), None);
    in_an_archive(&mut core, &root.join("trip/all.zip"));
    assert_eq!(core.archive_title().as_deref(), Some("all.zip"));
    let long = format!("{}.zip", "Holiday in the mountains ".repeat(4));
    in_an_archive(&mut core, &root.join("trip").join(&long));
    let title = core.archive_title().unwrap();
    assert_eq!(title.chars().count(), 40);
    assert!(
        title.starts_with("Holiday in the") && title.ends_with(".zip"),
        "{title}"
    );
}

/// The same however somebody gets into the archive, also in a folder that the tree doesn't list by itself.
#[test]
fn the_open_archive_is_an_archive_in_the_tree() {
    let (_dir, root) = tree(&["home/.trip/a.jpg", "home/.trip/all.zip", "home/z.jpg"]);
    let zip = root.join("home/.trip/all.zip");
    let look = |core: &mut AppCore, how: &str| {
        for _ in 0..50 {
            settle(core);
            std::thread::sleep(Duration::from_millis(1));
        }
        let rows = tree_rows(core);
        assert!(rows.contains(&"[all.zip]*".to_string()), "{how}: {rows:?}");
        let zips = rows.iter().filter(|r| r.contains("all.zip")).count();
        assert_eq!(zips, 1, "{how}: {rows:?}");
    };
    let mut core = test_core();
    core.show_browse(true);
    in_an_archive(&mut core, &zip);
    look(&mut core, "first thing");
    let mut core = viewing(&root, "home/.trip", 0);
    let at = row_of(&core, "all.zip");
    core.browse_click(at);
    core.browse_open(at);
    in_an_archive(&mut core, &zip);
    look(&mut core, "a double-click");
    core.browse_refresh();
    look(&mut core, "looked again");
    core.show_browse(false);
    settle(&mut core);
    core.show_browse(true);
    look(&mut core, "closed and opened");
    core.browse_up();
    settle(&mut core);
    core.browse_back();
    look(&mut core, "up and back");
    core.browse_tree_up();
    look(&mut core, "from further up");
}
