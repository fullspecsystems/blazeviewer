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
    let now = core.now;
    assert_eq!(core.tick_browse(now), None);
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
