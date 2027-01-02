//! Browse in a folder of its own, on real folders on disk.

use super::tests::{
    at, filter, focused, looks_undisturbed, open_at, plays, rows, settle, shown, Undisturbed,
};
use super::*;
use crate::app_core_impl::test_support::test_core;
use crate::browse::{Sort, SortBy};

/// These files in a folder of their own, which is gone again with the first part.
pub(in crate::app_core_impl) fn tree(files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for f in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        // One that no text can be.
        let other = ["docx", "xlsx", "pkg"].iter().any(|e| f.ends_with(e));
        let bytes: &[u8] = if other { b"PK\x03\x04\0\0" } else { b"x" };
        std::fs::write(p, bytes).unwrap();
    }
    (dir, root)
}

const FILES: [&str; 11] = [
    "trip/a.jpg",
    "trip/b.mp4",
    "trip/notes.docx",
    "trip/.hidden/x.jpg",
    "trip/day 2/lake.jpg",
    "trip/day 10/zoo.jpg",
    "trip/day 10/deep/er/end.jpg",
    "trip/day 10/deep/er/film.mp4",
    "other/one.jpg",
    "other/two.jpg",
    "empty/readme.docx",
];

/// The viewer has `folder` open, with `on` on screen, and Browse is open there.
pub(in crate::app_core_impl) fn viewing(root: &Path, folder: &str, on: usize) -> AppCore {
    viewing_where(root, folder, false, on)
}

/// `recursive`: with the photos of the folders in it.
fn viewing_where(root: &Path, folder: &str, recursive: bool, on: usize) -> AppCore {
    let mut core = test_core();
    core.persist_prefs = false;
    let folder = root.join(folder);
    let scan = blaze_core::open::Source::Scan {
        roots: vec![folder.clone()],
        recursive,
    };
    let first = blaze_core::open::Cursor::First;
    let found = crate::scan::resolve_scan(&scan, &first, core.settings.shown(), None);
    core.rebuild_playlist(found.source, folder.clone(), Some(folder), recursive, on);
    core.settings.last_folder = None;
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    core.effects.clear();
    core
}

/// The owner, 2026-12-28: "it'd be insane to reload the viewer multiple times while we work towards digging deeply into a
/// tree and know we aren't at our destination yet." All the way down, back up, and over to another folder, with a film
/// playing: nothing happens to it. Only opening a file does something.
#[test]
fn digging_through_folders_leaves_the_viewer_alone() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    assert_eq!(rows(&core), ["day 2", "day 10", "a.jpg", "b.mp4"]);
    for (into, there) in [
        ("day 10", vec!["deep", "zoo.jpg"]),
        ("deep", vec!["er"]),
        ("er", vec!["end.jpg", "film.mp4"]),
    ] {
        assert!(open_at(&mut core, into));
        settle(&mut core);
        assert_eq!(rows(&core), there);
        looks_undisturbed(&core, &before, film, into);
    }
    filter(&mut core, "end");
    looks_undisturbed(&core, &before, film, "filtered");
    core.browse_up();
    settle(&mut core);
    assert_eq!(
        (rows(&core), focused(&core)),
        (vec!["er".to_string()], Some("er".into()))
    );
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert_eq!(rows(&core), ["one.jpg", "two.jpg"]);
    looks_undisturbed(&core, &before, film, "another folder");
    assert_eq!(
        core.settings.last_folder, None,
        "looking around isn't remembered"
    );

    // Opening a file is what changes the viewer: to that file, in its folder.
    assert!(open_at(&mut core, "two.jpg"));
    let asked = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { source, cursor, .. } => {
            Some((source.clone(), cursor.clone()))
        }
        _ => None,
    });
    let (source, cursor) = asked.expect("the folder is opened");
    assert_eq!(
        cursor,
        blaze_core::open::Cursor::At(root.join("other/two.jpg"))
    );
    assert!(
        matches!(source, blaze_core::open::Source::Scan { roots, .. } if roots == [root.join("other")])
    );
}

/// The arrows go through folders and files alike, folders first, whatever the order.
#[test]
fn folders_are_rows_like_files() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    assert_eq!(focused(&core).as_deref(), Some("a.jpg"), "what's on screen");
    core.browse_move_focus(-1);
    assert_eq!(focused(&core).as_deref(), Some("day 10"));
    let row = core.browse_row(core.browse_view().focus.unwrap()).unwrap();
    assert!(row.is_folder && !row.checked && !row.here);
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    assert_eq!(
        rows(&core),
        ["day 10", "day 2", "b.mp4", "a.jpg"],
        "folders stay on top"
    );
    assert_eq!(focused(&core).as_deref(), Some("day 10"));
    core.browse_set_sort(Sort::default());
    filter(&mut core, "2");
    assert_eq!(rows(&core), ["day 2"]);
    filter(&mut core, "a");
    assert_eq!(rows(&core), ["day 2", "day 10", "a.jpg"]);
    // A folder can't be checked, and Select All means the files.
    assert!(!core.browse_check(at(&core, "day 2", 0), false));
    assert!(core.browse_check_all(core.browse_view().version));
    let view = core.browse_view();
    assert_eq!((view.checked, view.rows, view.folders), (1, 3, 2));
}

/// Up goes to the folder this one is in, and the focus is on where one comes from. Back goes to where one was, with the
/// filter and the focus there.
#[test]
fn up_and_back_and_forward() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    filter(&mut core, "day");
    core.browse_focus(at(&core, "day 10", 0));
    assert!(core.browse_open_focus());
    settle(&mut core);
    assert_eq!(
        core.browse_view().filter,
        "",
        "another folder starts without a filter"
    );
    core.browse_up();
    settle(&mut core);
    assert_eq!(
        core.browse_view().folder.as_deref(),
        Some(&*root.join("trip"))
    );
    assert_eq!(focused(&core).as_deref(), Some("day 10"));
    core.browse_up();
    settle(&mut core);
    assert_eq!(
        (rows(&core), focused(&core)),
        (
            ["empty", "other", "trip"].map(String::from).to_vec(),
            Some("trip".into())
        )
    );

    let folder = |core: &AppCore| core.browse_view().folder.unwrap();
    assert!(core.browse_back(), "trip, on the way up");
    settle(&mut core);
    assert!(core.browse_back(), "day 10");
    settle(&mut core);
    assert_eq!(folder(&core), root.join("trip/day 10"));
    assert!(core.browse_back());
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!((folder(&core), &*view.filter), (root.join("trip"), "day"));
    assert_eq!(focused(&core).as_deref(), Some("day 10"));
    assert!(!core.browse_back(), "that's where it began");
    assert!(core.browse_view().can_go_forward && !core.browse_view().can_go_back);
    assert!(core.browse_forward());
    settle(&mut core);
    assert_eq!(folder(&core), root.join("trip/day 10"));
    // Going somewhere else from here ends the way forward.
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert!(!core.browse_forward());
}

/// The viewer comes to the folder Browse is in: it's the same place, and nobody loses theirs.
#[test]
fn the_viewer_catches_up_with_browse() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_to(root.join("other"));
    settle(&mut core);
    filter(&mut core, "t");
    core.browse_focus(at(&core, "two.jpg", 0));
    let folder = root.join("other");
    let deck = Arc::new(FsSource::new(vec![
        folder.join("one.jpg"),
        folder.join("two.jpg"),
    ]));
    core.rebuild_playlist(deck, folder.clone(), Some(folder.clone()), false, 1);
    shown(&mut core);
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!((view.folder, &*view.filter), (Some(folder), "t"));
    assert_eq!(rows(&core), ["two.jpg"]);
    assert!(core.browse_row(view.focus.unwrap()).unwrap().here);
    // From here a file opens at once, without reading the folder again.
    core.effects.clear();
    filter(&mut core, "");
    assert!(open_at(&mut core, "one.jpg"));
    assert_eq!(core.playlist.current(), Some(0));
    assert!(!core
        .effects
        .iter()
        .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })));
}

/// What's checked in a folder is checked when the viewer comes there, and the other way round.
#[test]
fn checks_belong_to_the_file_wherever_its_seen() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.click_selected(0, false);
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert!(core.browse_check(at(&core, "two.jpg", 0), false));
    assert!(
        core.browse_row(at(&core, "two.jpg", 0).row)
            .unwrap()
            .checked
    );
    assert_eq!(core.browse_view().checked, 1);
    assert_eq!(
        *core.selection.items(),
        [0],
        "the viewer's own is as it was"
    );
    core.browse_back();
    settle(&mut core);
    assert!(core.browse_row(at(&core, "a.jpg", 0).row).unwrap().checked);
    core.browse_check(at(&core, "a.jpg", 0), false);
    assert!(core.selection.is_empty());
    let folder = root.join("other");
    let deck = Arc::new(FsSource::new(vec![
        folder.join("one.jpg"),
        folder.join("two.jpg"),
    ]));
    core.rebuild_playlist(deck, folder.clone(), Some(folder), false, 0);
    assert_eq!(*core.selection.items(), [1], "it was waiting there");
}

/// A folder that's gone or can't be read says so, and one with nothing for Blaze in it is just empty.
#[test]
fn a_folder_that_cant_be_read_says_so() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_to(root.join("empty"));
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!((view.rows, view.trouble), (0, None));
    core.browse_to(root.join("nowhere"));
    settle(&mut core);
    let view = core.browse_view();
    assert_eq!(
        (view.rows, view.trouble.as_deref()),
        (0, Some("This folder isn’t there anymore"))
    );
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(core.browse_view().trouble, None);
    // It's back, and somebody asks again.
    core.browse_to(root.join("nowhere"));
    settle(&mut core);
    std::fs::create_dir(root.join("nowhere")).unwrap();
    std::fs::write(root.join("nowhere/new.jpg"), b"x").unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        (rows(&core), core.browse_view().trouble),
        (vec!["new.jpg".to_string()], None)
    );
}

/// A share that doesn't answer: the app goes on, and so does whoever goes somewhere else. The answer that comes at last
/// is for nobody.
#[test]
fn a_folder_that_never_answers_holds_nobody_up() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    core.browse.read = Some(Arc::new(move |folder, shown, off| {
        if folder.ends_with("dead") {
            let _ = gate.lock().unwrap().recv();
        }
        crate::browse_folder::read(folder, shown, off)
    }));
    core.browse_to(root.join("dead"));
    for _ in 0..5 {
        core.tick();
    }
    let view = core.browse_view();
    assert!(view.reading && view.rows == 0 && view.trouble.is_none());
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert_eq!(rows(&core), ["one.jpg", "two.jpg"]);
    drop(go);
    std::thread::sleep(Duration::from_millis(30));
    core.tick();
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("other")));
    assert_eq!(rows(&core), ["one.jpg", "two.jpg"]);
}

/// Looking around writes nothing: no file, no setting, no folder that's remembered.
#[test]
fn browsing_writes_nothing_to_disk() {
    let (_dir, root) = tree(&FILES);
    let seen = || {
        let mut all = Vec::new();
        for e in crate::walk::Walk::new(&root, true, Box::new(|a, b| a.path().cmp(b.path()))) {
            let m = std::fs::metadata(e.path()).unwrap();
            all.push((e.path().to_owned(), m.len(), m.modified().unwrap()));
        }
        all
    };
    let before = seen();
    let mut core = viewing(&root, "trip", 0);
    for folder in ["trip/day 10", "trip/day 10/deep/er", "other", "empty"] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        filter(&mut core, "e");
        core.browse_move_focus(1);
    }
    core.show_browse(false);
    assert_eq!(seen(), before);
    assert_eq!(core.settings.last_folder, None);
}

/// A folder with everything below it open in the viewer: Browse shows what's in the folder of the photo on screen, as
/// anybody would expect of one.
#[test]
fn a_deck_with_subfolders_is_browsed_folder_by_folder() {
    let (_dir, root) = tree(&FILES);
    let mut core = test_core();
    core.persist_prefs = false;
    let trip = root.join("trip");
    let all = Arc::new(FsSource::new(vec![
        trip.join("a.jpg"),
        trip.join("day 2/lake.jpg"),
        trip.join("day 10/zoo.jpg"),
    ]));
    core.rebuild_playlist(all, trip.clone(), Some(trip.clone()), true, 2);
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(trip.join("day 10")));
    assert_eq!(rows(&core), ["deep", "zoo.jpg"]);
    assert!(core.browse_row(1).unwrap().here);
    // It's in the deck already, so nothing is read or reloaded for it.
    core.browse_up();
    settle(&mut core);
    core.effects.clear();
    assert!(open_at(&mut core, "a.jpg"));
    assert_eq!(core.playlist.current(), Some(0));
    assert!(!core
        .effects
        .iter()
        .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })));
}

/// The two ways to a folder in one row: looking into it, and viewing it, which is what Open Folder does.
#[test]
fn a_folder_is_looked_into_or_viewed() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let opened = |core: &mut AppCore| {
        let effects = std::mem::take(&mut core.effects);
        effects.into_iter().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan {
                source: blaze_core::open::Source::Scan { roots, .. },
                ..
            } => Some(roots),
            _ => None,
        })
    };
    let row = at(&core, "day 10", 0);
    assert!(core.browse_open(row));
    settle(&mut core);
    assert_eq!(opened(&mut core), None);
    assert!(core.browse_view_folder(None), "the one that's listed");
    assert_eq!(opened(&mut core), Some(vec![root.join("trip/day 10")]));
    let row = at(&core, "deep", 0);
    assert!(core.browse_view_folder(Some(row)));
    assert_eq!(opened(&mut core), Some(vec![root.join("trip/day 10/deep")]));
    let row = at(&core, "zoo.jpg", 0);
    assert!(!core.browse_view_folder(Some(row)), "a file isn't one");
    assert_eq!(core.browse_view().folder, Some(root.join("trip/day 10")));
}

/// Everything the viewer has open can be listed as a whole, too: a filter then goes through all the folders at once.
#[test]
fn everything_open_can_be_filtered_at_once() {
    let (_dir, root) = tree(&FILES);
    let mut core = test_core();
    core.persist_prefs = false;
    let trip = root.join("trip");
    let files = [
        "a.jpg",
        "day 2/lake.jpg",
        "day 10/zoo.jpg",
        "day 10/deep/er/end.jpg",
    ];
    let all = Arc::new(FsSource::new(files.map(|f| trip.join(f)).to_vec()));
    core.rebuild_playlist(all, trip.clone(), Some(trip.clone()), true, 0);
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    assert_eq!(rows(&core), ["day 2", "day 10", "a.jpg", "b.mp4"]);
    core.browse_all_open();
    settle(&mut core);
    assert_eq!(rows(&core), ["a.jpg", "lake.jpg", "zoo.jpg", "end.jpg"]);
    filter(&mut core, "e");
    assert_eq!(rows(&core), ["lake.jpg", "end.jpg"]);
    let view = core.browse_view();
    assert_eq!((view.folder, view.folders), (None, 0));
    assert_eq!(
        core.browse_row(1).unwrap().folder,
        "day 10/deep/er".replace('/', std::path::MAIN_SEPARATOR_STR)
    );
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(trip));
}

/// The viewer goes to another folder. As long as nobody has gone anywhere in Browse, it goes along, and otherwise it
/// stays where somebody put it.
#[test]
fn browse_goes_along_until_somebody_goes_their_own_way() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let views = |core: &mut AppCore, folder: &str, files: &[&str]| {
        let folder = root.join(folder);
        let deck = FsSource::new(files.iter().map(|f| folder.join(f)).collect());
        core.rebuild_playlist(Arc::new(deck), folder.clone(), Some(folder), false, 0);
        shown(core);
        settle(core);
    };
    let folder = |core: &AppCore| core.browse_view().folder.unwrap();
    filter(&mut core, "a");
    views(&mut core, "other", &["one.jpg", "two.jpg"]);
    assert_eq!(
        (folder(&core), rows(&core)),
        (root.join("other"), vec!["one.jpg".into(), "two.jpg".into()])
    );
    core.browse_to(root.join("trip/day 10"));
    settle(&mut core);
    views(&mut core, "trip", &["a.jpg", "b.mp4"]);
    assert_eq!(folder(&core), root.join("trip/day 10"));
    // Until they meet again.
    views(&mut core, "trip/day 10", &["zoo.jpg"]);
    views(&mut core, "other", &["one.jpg", "two.jpg"]);
    assert_eq!(folder(&core), root.join("other"));
}

/// A file that was deleted, or came along, in the folder that Browse shows.
#[test]
fn the_folder_is_read_again_when_the_viewers_changes() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "other", 0);
    std::fs::remove_file(root.join("other/one.jpg")).unwrap();
    std::fs::write(root.join("other/three.jpg"), b"x").unwrap();
    std::fs::create_dir(root.join("other/new")).unwrap();
    let folder = root.join("other");
    let deck = FsSource::new(vec![folder.join("three.jpg"), folder.join("two.jpg")]);
    core.install_playlist(
        Arc::new(deck),
        folder.clone(),
        Some(folder),
        false,
        0,
        false,
    );
    shown(&mut core);
    settle(&mut core);
    assert_eq!(rows(&core), ["new", "three.jpg", "two.jpg"]);
    // Closed and open again: what came meanwhile is there.
    core.show_browse(false);
    // A reader answers first and signs off after that.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.tree_readers.threads() > 0 {
        assert!(std::time::Instant::now() < end, "nobody reads any more");
        std::thread::yield_now();
    }
    std::fs::write(root.join("other/four.jpg"), b"x").unwrap();
    core.show_browse(true);
    assert_eq!(
        rows(&core),
        ["new", "three.jpg", "two.jpg"],
        "at once, as it was"
    );
    settle(&mut core);
    assert_eq!(rows(&core), ["new", "four.jpg", "three.jpg", "two.jpg"]);
}

/// Anything somebody can do in Browse, in any order and without waiting for the rows. The viewer never notices, the rows
/// are what's in the folder, and what's checked is what was clicked.
#[test]
fn nothing_random_in_folders_reaches_the_viewer() {
    random_walk(true);
}

/// The same where the system doesn't say sizes and dates together with the names, as on Linux.
#[test]
fn nothing_random_in_folders_reaches_the_viewer_without_facts() {
    random_walk(false);
}

/// Every file, and every folder around one, gets a date of its own, days from the next one's and not in the order of the
/// names. As made, they're milliseconds apart, and Windows is a few of those late with a folder's date in the list of the
/// folder above: sorted by date, two of them changed places in one run out of five (2027-01-01).
fn days_apart(root: &Path, files: &[&str]) {
    let mut all = std::collections::BTreeSet::new();
    for file in files {
        let path = root.join(file);
        let within = path.ancestors().take_while(|p| *p != root);
        all.extend(within.map(Path::to_path_buf));
    }
    for (k, path) in all.iter().enumerate() {
        let day = (k * 7 % all.len()) as u64;
        let date = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + day * 86_400);
        let opened = match path.is_dir() {
            true => crate::folder_work::open_for_its_date(path),
            false => std::fs::File::options().write(true).open(path),
        };
        opened.unwrap().set_modified(date).unwrap();
    }
}

/// `BLAZE_BROWSE_SEED`: another walk than the usual one.
fn random_walk(facts_come_along: bool) {
    let files = [
        "a/IMG_1.jpg",
        "a/IMG_2.jpg",
        "a/Lake.jpg",
        "a/x/IMG_1.jpg",
        "a/x/zoo.mp4",
        "a/y/lake/deep.jpg",
        "b/IMG_1.jpg",
        "b/Lake 2.jpg",
        "b/x/Lake.jpg",
        "lake/one.jpg",
        "top.jpg",
    ];
    let (_dir, root) = tree(&files);
    days_apart(&root, &files);
    let mut core = viewing(&root, "a", 1);
    if !facts_come_along {
        core.browse.read = Some(Arc::new(|folder, shown, off| {
            let mut listing = crate::browse_folder::read(folder, shown, off)?;
            listing.facts = None;
            Ok(listing)
        }));
        core.browse_refresh();
        settle(&mut core);
    }
    let film = plays(&mut core);
    let other = std::env::var("BLAZE_BROWSE_SEED").map_or(0, |n| n.parse::<u64>().unwrap());
    let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ other.wrapping_mul(0x2545_F491_4F6C_DD1D);
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut checked = std::collections::BTreeSet::<PathBuf>::new();
    let mut types = crate::media::Types::default();
    let mut deepest = 0;
    let in_viewer = |checked: &std::collections::BTreeSet<PathBuf>, core: &AppCore| {
        let all = 0..core.source.len();
        let there = all.filter(|&i| checked.contains(core.source.path(i).unwrap()));
        there.collect::<Vec<_>>()
    };
    for step in 0..3_000 {
        core.effects.clear();
        let mut before = Undisturbed::of(&core);
        let view = core.browse_view();
        let folder = view.folder.clone();
        let row = At {
            version: view.version - (random(12) == 0) as u64,
            row: random(view.rows + 1),
        };
        let what = core
            .browse_row(row.row)
            .filter(|_| row.version == view.version);
        let target = core.browse_path(row.row).map(Path::to_path_buf);
        match random(17) {
            0 => core.browse_set_filter(["", "lake", "1", "o", "img", "zzz"][random(6)]),
            1 => {
                types = crate::media::Types::from_bits([0, 0, 1, 2, 3, 4][random(6)]);
                core.browse_set_types(types);
            }
            2 => core.browse_set_sort(Sort {
                by: [
                    SortBy::Name,
                    SortBy::Folder,
                    SortBy::Size,
                    SortBy::Modified,
                    SortBy::Kind,
                ][random(5)],
                reversed: random(2) == 0,
            }),
            3 => {
                if what.as_ref().is_some_and(|w| w.is_folder) {
                    assert!(core.browse_open(row), "{step}");
                    let went = core.browse_view().folder;
                    assert_eq!(went, target, "{step}");
                }
            }
            4 => {
                // Not above the test's own folder: what's there is nobody's business.
                if folder.as_ref().is_some_and(|f| *f != root) {
                    core.browse_up();
                    assert_eq!(
                        core.browse_view().folder.as_deref(),
                        folder.unwrap().parent()
                    );
                }
            }
            5 => {
                core.browse_back();
            }
            6 => {
                core.browse_forward();
            }
            7 | 8 => {
                let on = core.browse_check(row, false);
                let file = what.filter(|w| !w.is_folder);
                assert_eq!(on, file.is_some(), "{step}");
                if file.is_some() {
                    let file = target.unwrap();
                    if !checked.remove(&file) {
                        checked.insert(file);
                    }
                    before.checked = in_viewer(&checked, &core).into();
                    // The mark on the photo on screen may have to be drawn.
                    let drawn =
                        |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::RequestRender);
                    core.effects.retain(|e| !drawn(e));
                }
            }
            9 => {
                core.browse_focus(row);
                core.browse_move_focus([-1, 1, 5][random(3)]);
            }
            10 => core.browse_refresh(),
            11..=15 => {
                let open = random(4) > 0;
                let folder = what.as_ref().filter(|w| w.is_folder);
                let changes = folder.is_some_and(|f| f.is_open != open);
                assert_eq!(core.browse_set_open(row, open), changes, "{step}");
            }
            _ => core.tick(),
        }
        if random(4) > 0 {
            continue;
        }
        settle(&mut core);
        looks_undisturbed(&core, &before, film, &format!("step {step}"));
        let view = core.browse_view();
        let folder = view.folder.clone().unwrap();
        core.tick_browse(core.now); // where the mark is
        let open = &core.browse.open;
        let there = |folder: &Path, wanted: bool| {
            let entries = std::fs::read_dir(folder).unwrap().flatten();
            let entries = entries.filter(|e| e.path().is_dir() == wanted);
            let names = entries.map(|e| e.file_name().into_string().unwrap());
            let mut names: Vec<_> = names
                .filter(|n| {
                    let film = n.ends_with(".mp4");
                    wanted || types.is_empty() || types.bits() & (1 << film as u32) != 0
                })
                .collect();
            names.sort_by(|a, b| blaze_source::order::name_cmp(a, b));
            let about = |name: &String| std::fs::metadata(folder.join(name)).unwrap();
            let reversed = view.sort.reversed;
            match view.sort.by {
                SortBy::Name | SortBy::Folder if reversed => names.reverse(),
                // Every file is as large as the others, and the size of a folder isn't known.
                SortBy::Name | SortBy::Folder | SortBy::Size => {}
                SortBy::Kind => names.sort_by_key(|n| n.ends_with(".mp4") != reversed),
                SortBy::Modified => names.sort_by(|a, b| {
                    let (a, b) = (about(a).modified().unwrap(), about(b).modified().unwrap());
                    if reversed {
                        b.cmp(&a)
                    } else {
                        a.cmp(&b)
                    }
                }),
            }
            names
        };
        // What there has to be: the folders of each folder before its files, and what's in an open one right after it.
        type There<'a> = &'a dyn Fn(&Path, bool) -> Vec<String>;
        fn outline(
            at: &Path,
            depth: usize,
            there: There,
            open: &dyn Fn(&Path) -> bool,
            has: &dyn Fn(&str) -> bool,
        ) -> Vec<(PathBuf, usize)> {
            let mut all = Vec::new();
            for name in there(at, true) {
                let path = at.join(&name);
                let inside = match open(&path) {
                    true => outline(&path, depth + 1, there, open, has),
                    false => Vec::new(),
                };
                if has(&name) || !inside.is_empty() {
                    all.push((path, depth));
                    all.extend(inside);
                }
            }
            let files = there(at, false).into_iter().filter(|n| has(n));
            all.extend(files.map(|n| (at.join(n), depth)));
            all
        }
        let has = |name: &str| name.to_lowercase().contains(&view.filter);
        let want = outline(&folder, 0, &there, &|f| open.contains(f), &has);
        let got: Vec<_> = (0..view.rows)
            .map(|r| {
                let path = core.browse_path(r).unwrap().to_path_buf();
                (path, core.browse_row(r).unwrap().depth)
            })
            .collect();
        assert_eq!(got, want, "{step}");
        deepest = deepest.max(want.iter().map(|w| w.1).max().unwrap_or(0));
        let listed = |file: &Path| {
            // In the folder that's listed, or in one that's open in one that is.
            let above = file.ancestors().skip(1).take_while(|f| **f != folder);
            file.starts_with(&folder) && above.into_iter().all(|f| open.contains(f))
        };
        // The photo's own row has the mark, or else the nearest folder around it that has one.
        let photo = core.source.path(1).unwrap().to_path_buf();
        let mut around = photo.ancestors();
        let marked = around.find(|p| want.iter().any(|(w, _)| w == p));
        let marked = marked.map(Path::to_path_buf);
        let mut shown = 0;
        for (row, (file, _)) in want.iter().enumerate() {
            let row = core.browse_row(row).unwrap();
            assert_eq!(row.is_folder, file.is_dir());
            assert_eq!(row.checked, checked.contains(file), "{step}: {file:?}");
            assert_eq!(row.here, marked.as_ref() == Some(file), "{step}: {file:?}");
            shown += usize::from(row.checked);
        }
        assert_eq!(
            view.folders,
            want.iter().filter(|(f, _)| f.is_dir()).count()
        );
        let all = checked.iter().filter(|f| listed(f)).count();
        assert_eq!(
            (view.checked, view.checked_hidden),
            (shown, all - shown),
            "{step}"
        );
    }
    // Any other walk may stay near the top.
    assert!(
        deepest >= 2 || other != 0,
        "folders in folders were open: {deepest}"
    );
}

/// By size and by date, whether the system says those together with the names or has to be asked about every file. Without
/// that, a share would be asked in the app's own time.
#[test]
fn files_can_be_sorted_by_size_and_date() {
    let (_dir, root) = tree(&["trip/in/x.jpg", "trip/out/x.jpg", "trip/no/x.jpg"]);
    let about = [("a", 30, 5), ("b", 10, 9), ("c", 20, 1), ("d", 10, 9)];
    let day = |d: u64| std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + d * 86_400);
    let dated = |path: PathBuf, d| {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(day(d)).unwrap();
    };
    for (name, size, date) in about {
        let path = root.join(format!("trip/{name}.jpg"));
        std::fs::write(&path, vec![0; size]).unwrap();
        dated(path, date);
    }
    for comes_along in [true, false] {
        let mut core = viewing(&root, "trip", 0);
        if !comes_along {
            core.browse.read = Some(Arc::new(|folder, shown, off| {
                let mut listing = crate::browse_folder::read(folder, shown, off)?;
                listing.facts = None;
                Ok(listing)
            }));
            core.browse_refresh();
            settle(&mut core);
        }
        let mut sorted = |by, reversed| {
            core.browse_set_sort(Sort { by, reversed });
            settle(&mut core);
            let files = rows(&core).split_off(3);
            files.iter().map(|n| &n[..1]).collect::<String>()
        };
        assert_eq!(sorted(SortBy::Size, false), "bdca");
        assert_eq!(
            sorted(SortBy::Size, true),
            "acbd",
            "the same size leaves them by name"
        );
        assert_eq!(sorted(SortBy::Modified, false), "cabd");
        assert_eq!(sorted(SortBy::Modified, true), "bdac");
        assert_eq!(sorted(SortBy::Name, true), "dcba");
        // The next folder is in the same order, and folders stay on top.
        core.browse_set_sort(Sort {
            by: SortBy::Size,
            reversed: true,
        });
        settle(&mut core);
        assert_eq!(
            rows(&core)[..3],
            ["in", "no", "out"],
            "their size isn't known"
        );
        filter(&mut core, "o");
        assert_eq!(rows(&core), ["no", "out"]);
        core.browse_to(root.join("trip/in"));
        settle(&mut core);
        assert_eq!(
            (rows(&core), core.browse_view().sort.by),
            (vec!["x.jpg".to_string()], SortBy::Size)
        );
    }
}

/// Until every file has been asked about, the rows stay as they were. Whoever goes somewhere else meanwhile isn't held up.
#[test]
fn an_order_that_takes_long_leaves_the_rows_alone() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse.read = Some(Arc::new(|folder, shown, off| {
        let mut listing = crate::browse_folder::read(folder, shown, off)?;
        listing.facts = None;
        Ok(listing)
    }));
    core.browse_refresh();
    settle(&mut core);
    let before = rows(&core);
    let (go, gate) = std::sync::mpsc::channel::<()>();
    // Both threads that a drive may have are busy.
    let gate = Arc::new(std::sync::Mutex::new(gate));
    for _ in 0..crate::readers::Readers::IN_ONE_PLACE {
        let gate = gate.clone();
        let place = crate::readers::Place::of(&root);
        core.tree_readers.run(place, Default::default(), move || {
            let _ = gate.lock().unwrap().recv();
        });
    }
    core.browse_set_sort(Sort {
        by: SortBy::Modified,
        reversed: false,
    });
    for _ in 0..5 {
        core.tick();
    }
    assert!(core.browse_view().pending);
    assert_eq!(rows(&core), before);
    drop(go);
    settle(&mut core);
    assert_eq!(rows(&core).len(), before.len());
}

/// With nothing open, Browse starts where the Open dialog does, and goes along with what's opened then.
#[test]
fn with_nothing_open_theres_somewhere_to_start() {
    let (_dir, root) = tree(&FILES);
    let mut core = test_core();
    core.persist_prefs = false;
    core.settings.picker_dir = Some(root.join("trip"));
    core.show_browse(true);
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    assert!(rows(&core).contains(&"a.jpg".to_string()));
    assert!(!core.browse_view().can_go_back, "nobody has been anywhere");
    let folder = root.join("trip/day 2");
    let found = crate::scan::resolve_scan(
        &blaze_core::open::Source::Scan {
            roots: vec![folder.clone()],
            recursive: false,
        },
        &blaze_core::open::Cursor::First,
        core.settings.shown(),
        None,
    );
    core.rebuild_playlist(found.source, folder.clone(), Some(folder.clone()), false, 0);
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(folder));
}

/// Photos go by while somebody holds a key: the mark and the selection move with every one of them, and nothing else is made
/// anew until they let go (the owner, 2026-12-29).
#[test]
fn browse_keeps_up_while_photos_go_by() {
    let names = [
        "trip/a.jpg",
        "trip/b.jpg",
        "trip/c.jpg",
        "trip/d.jpg",
        "trip/in/x.jpg",
    ];
    let (_dir, root) = tree(&names);
    let mut core = viewing(&root, "trip", 0);
    let row = |core: &AppCore, name: &str| {
        (0..core.browse_view().rows).find(|&r| core.browse_row(r).unwrap().name == name)
    };
    let told = |core: &mut AppCore| {
        let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        let told = core.effects.iter().any(news);
        core.effects.clear();
        told
    };
    let hold = |core: &mut AppCore| {
        core.held.insert(BlazeKey::Space, Action::Next);
        core.hold_start = Some(core.now);
        assert!(core.held_nav().is_some());
    };
    core.browse_focus(at(&core, "a.jpg", 0));
    core.tick_browse(core.now);
    told(&mut core);
    hold(&mut core);
    for (item, name) in [
        (1, "b.jpg"),
        (2, "c.jpg"),
        (3, "d.jpg"),
        (0, "a.jpg"),
        (2, "c.jpg"),
    ] {
        core.displayed_item = Some(item);
        core.tick_browse(core.now);
        let (follow, there) = (core.browse_follow(), row(&core, name));
        assert!(there.is_some());
        assert_eq!((follow.here, follow.focus), (there, there), "{name}");
        assert_eq!(follow.version, core.browse_view().version);
        assert!(!told(&mut core), "{name}: only the mark moves");
    }
    core.held.clear();
    core.tick_browse(core.now);
    assert!(told(&mut core), "and then the host has all of it");
    core.tick_browse(core.now);
    assert!(!told(&mut core), "once");
    // Somebody who has gone to another row stays there.
    core.browse_focus(at(&core, "in", 0));
    hold(&mut core);
    core.displayed_item = Some(3);
    core.tick_browse(core.now);
    let follow = core.browse_follow();
    assert_eq!(
        (follow.here, follow.focus),
        (row(&core, "d.jpg"), row(&core, "in"))
    );
    // One that the filter hides has no row.
    core.held.clear();
    core.browse_set_filter("b");
    settle(&mut core);
    hold(&mut core);
    core.displayed_item = Some(2);
    core.tick_browse(core.now);
    assert_eq!(core.browse_follow().here, None);
    core.displayed_item = Some(1);
    core.tick_browse(core.now);
    assert_eq!(core.browse_follow().here, row(&core, "b.jpg"));
}

/// The viewer goes through the folders below by itself. The row that leads to the photo has the mark then, and the list stays where it is (the owner,
/// 2026-12-29: "Gives a sense of where you are").
#[test]
fn a_folder_has_the_mark_of_a_photo_inside_it() {
    let (_dir, root) = tree(&[
        "trip/a.jpg",
        "trip/day 1/b.jpg",
        "trip/day 2/c.jpg",
        "trip/day 2/deep/er/d.jpg",
        "trip/day 20/e.jpg",
    ]);
    let mut core = viewing_where(&root, "trip", true, 0);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let marked = |core: &mut AppCore, file: &str| -> Vec<String> {
        let path = root.join("trip").join(file);
        core.displayed_item = core.index_of_path(&path);
        assert!(core.displayed_item.is_some(), "{file}");
        core.tick_browse(core.now);
        let follow = core.browse_follow();
        let rows = (0..core.browse_view().rows).map(|r| (r, core.browse_row(r).unwrap()));
        let here: Vec<(usize, Row)> = rows.filter(|(_, row)| row.here).collect();
        assert_eq!(follow.here, here.first().map(|(r, _)| *r), "{file}");
        here.into_iter().map(|(_, row)| row.name).collect()
    };
    let before = core.browse_view().folder;
    for (file, row) in [
        ("a.jpg", "a.jpg"),
        ("day 1/b.jpg", "day 1"),
        ("day 2/c.jpg", "day 2"),
        ("day 2/deep/er/d.jpg", "day 2"),
        ("day 20/e.jpg", "day 20"),
        ("a.jpg", "a.jpg"),
    ] {
        assert_eq!(marked(&mut core, file), [row], "{file}");
    }
    assert_eq!(core.browse_view().folder, before);
    // Opened in the list, the folder leaves the mark to what's in it.
    core.browse_focus(at(&core, "day 2", 0));
    core.browse_unfold(true);
    settle(&mut core);
    assert_eq!(marked(&mut core, "day 2/c.jpg"), ["c.jpg"]);
    assert_eq!(marked(&mut core, "day 2/deep/er/d.jpg"), ["deep"]);
    // Somewhere else, nothing has it.
    core.browse_to(root.join("trip/day 1"));
    settle(&mut core);
    assert!(marked(&mut core, "day 2/c.jpg").is_empty());
}

/// The button with the eye leads to the photo's folder. While that's being read the photo isn't among the rows yet, and the button said its whole name for
/// that moment, twice as wide (seen by the owner, 2026-12-29).
#[test]
fn the_button_that_leads_to_the_photo_goes_at_once() {
    let (_dir, root) = tree(&["trip/day 2/a rather long name.jpg", "trip/day 2/in/x.jpg"]);
    let mut core = viewing(&root, "trip/day 2", 0);
    core.browse_to(root.join("trip/day 2/in"));
    settle(&mut core);
    let says = |core: &AppCore| core.browse_viewer_name();
    assert_eq!(says(&core).as_deref(), Some("day 2"));
    core.browse_show_current();
    for step in ["at once", "after a tick"] {
        assert_eq!(says(&core), None, "{step}");
        core.tick_browse(core.now);
    }
    settle(&mut core);
    assert_eq!(says(&core), None);
    // Hidden by the filter, it still says which one.
    core.browse_set_filter("in");
    settle(&mut core);
    assert!(says(&core).is_some_and(|name| name.starts_with("a rather")));
}

/// Beside the last one or at the other end: it's found, and nothing else is.
#[test]
fn a_file_is_found_from_anywhere() {
    let names: Vec<String> = (0..150).map(|i| format!("trip/{i:03}.jpg")).collect();
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.extend(["trip/in/x.jpg", "trip/out/y.jpg"]);
    let (_dir, root) = tree(&all);
    let core = viewing(&root, "trip", 0);
    let listing = core.browse_listing().unwrap();
    for entry in 0..listing.len() {
        let path = listing.path(entry).unwrap().to_path_buf();
        for near in [
            0,
            entry.saturating_sub(1),
            entry,
            entry + 1,
            entry + 31,
            75,
            151,
            9_999,
        ] {
            let file = listing.item(entry).is_some().then_some(entry);
            assert_eq!(
                listing.entry_near(&path, near),
                file.or(listing.entry_of(&path)),
                "{entry} from {near}"
            );
        }
    }
    assert_eq!(listing.entry_near(&root.join("trip/no.jpg"), 3), None);
}

/// The row on screen has a mark, and the host hears of it when another one has it. While somebody holds a key, only once
/// they let go.
#[test]
fn the_mark_goes_along_with_the_viewer() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c.jpg", "trip/d.jpg"]);
    let mut core = viewing(&root, "trip", 0);
    let here = |core: &AppCore| {
        let all = (0..core.browse_view().rows).map(|r| core.browse_row(r).unwrap());
        all.filter(|r| r.here).map(|r| r.name).collect::<Vec<_>>()
    };
    let told = |core: &mut AppCore| {
        let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        let told = core.effects.iter().any(news);
        core.effects.clear();
        told
    };
    core.tick_browse(core.now);
    told(&mut core);
    core.tick_browse(core.now);
    assert!(!told(&mut core), "nothing is new");
    core.displayed_item = Some(2);
    core.tick_browse(core.now);
    assert!(told(&mut core));
    assert_eq!(here(&core), ["c.jpg"]);
    core.held.insert(BlazeKey::Space, Action::Next);
    core.hold_start = Some(core.now);
    assert!(core.held_nav().is_some());
    core.displayed_item = Some(3);
    core.tick_browse(core.now);
    assert!(!told(&mut core), "on the way by");
    core.held.clear();
    core.tick_browse(core.now);
    assert!(told(&mut core));
}

/// Photos of several folders, one after the other: Browse goes on with the photo, folder by folder (Giz, 2026-12-29: it stayed in the
/// first one). With a held key only when that's let go, and not from under somebody who is at work in Browse.
#[test]
fn browse_goes_on_into_the_next_folder() {
    let files = [
        "all/1/a.jpg",
        "all/1/b.jpg",
        "all/2/c.jpg",
        "all/2/d.jpg",
        "all/3/e.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing_where(&root, "all", true, 0);
    let to = |core: &mut AppCore, item: usize| {
        core.playlist.jump_to(item);
        shown(core);
        settle(core);
        settle(core); // the folder is read, and then there are rows
    };
    let now = |core: &AppCore| {
        let view = core.browse_view();
        let folder = view
            .folder
            .map_or("?".into(), |f| crate::fs_tree::display_name(&f));
        let row = view.focus.map(|r| core.browse_row(r).unwrap().name);
        format!(
            "{folder}: {} {}",
            rows(core).join(" "),
            row.unwrap_or("-".into())
        )
    };
    core.browse_to(root.join("all/1"));
    settle(&mut core);
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(now(&core), "1: a.jpg b.jpg a.jpg");
    to(&mut core, 1);
    assert_eq!(now(&core), "1: a.jpg b.jpg b.jpg");
    to(&mut core, 2);
    assert_eq!(now(&core), "2: c.jpg d.jpg c.jpg");
    assert_eq!(core.browse_viewer_name(), None);
    // Back is about where somebody has gone, and not about every folder the photos led through.
    let back = core.browse.back.len();
    to(&mut core, 0);
    assert_eq!(
        (now(&core).as_str(), core.browse.back.len()),
        ("1: a.jpg b.jpg a.jpg", back)
    );
    // While a key is held, folders fly by.
    core.held.insert(BlazeKey::Space, Action::Next);
    core.hold_start = Some(core.now);
    for item in [2, 4] {
        core.playlist.jump_to(item);
        shown(&mut core);
        core.tick_browse(core.now);
        assert_eq!(core.browse_view().folder, Some(root.join("all/1")));
    }
    core.held.clear();
    settle(&mut core);
    settle(&mut core);
    assert_eq!(now(&core), "3: e.jpg e.jpg");
    // Somebody filters the list, is at another row, or has gone elsewhere: it stays.
    to(&mut core, 0);
    filter(&mut core, "a");
    to(&mut core, 2);
    assert_eq!(core.browse_view().folder, Some(root.join("all/1")));
    filter(&mut core, "");
    to(&mut core, 0);
    core.browse.focus = core.browse_spot(at(&core, "b.jpg", 0));
    to(&mut core, 2);
    assert_eq!(now(&core), "1: a.jpg b.jpg b.jpg");
    core.browse_to(root.join("all/1"));
    settle(&mut core);
    to(&mut core, 4);
    assert_eq!(core.browse_view().folder, Some(root.join("all/1")));
}

/// Windows gives a card reader's empty slot a letter, and "can’t be read" sounds as if something were broken (the owner clicked one, 2026-12-30).
#[test]
fn a_drive_without_a_card_says_so() {
    use crate::browse_folder::{why, Trouble};
    let error = std::io::Error::from_raw_os_error;
    assert_eq!(why(&error(21), true), Trouble::NoDisk);
    assert_eq!(why(&error(1112), true), Trouble::NoDisk);
    assert_ne!(
        why(&error(21), false),
        Trouble::NoDisk,
        "that's another error elsewhere"
    );
    let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
    assert_eq!(why(&gone, true), Trouble::Gone);
    assert_eq!(
        Trouble::NoDisk.words(),
        "There’s no card or disk in this drive"
    );
}

/// Connect is offered only after the server has refused. A folder that's for somebody else, on a server that has let people in, isn't a matter of signing in,
/// and neither is one of this computer.
#[test]
fn a_server_that_refuses_isnt_a_folder_that_isnt_allowed() {
    use crate::browse_folder::server_refused;
    let refused = |path: &str, code: i32, share_opens: bool| {
        let asked = std::cell::RefCell::new(Vec::new());
        let lists = |share: &Path| {
            asked.borrow_mut().push(share.to_path_buf());
            share_opens
        };
        let error = std::io::Error::from_raw_os_error(code);
        let is = server_refused(Path::new(path), &error, lists);
        (is, asked.into_inner())
    };
    let share = vec![PathBuf::from(r"\\attic\photos\")];
    let private = r"\\attic\photos\private";
    assert_eq!(refused(private, 5, false), (true, share.clone()));
    assert_eq!(refused(private, 5, true), (false, share));
    // The share itself, and a wrong name or password, say it at once.
    for (path, code) in [(r"\\attic\photos", 5), (private, 1326), (private, 86)] {
        assert_eq!(refused(path, code, true), (true, Vec::new()), "{path}");
    }
    // Nobody's rights: it's off, it has no such share, there's no such folder.
    for code in [53, 67, 2, 3, 1231] {
        assert_eq!(refused(private, code, false), (false, Vec::new()), "{code}");
    }
    for path in [r"C:\Windows\CSC", r"\\?\C:\x", r"P:\private"] {
        assert_eq!(refused(path, 5, false), (false, Vec::new()), "{path}");
    }
    let without_a_number = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert!(!server_refused(
        Path::new(private),
        &without_a_number,
        |_| false
    ));
}

/// Somebody goes to another folder of what's open and clicks a photo there. The list went along with the photo into the next folder only if they had never left (found with
/// the folders in archives, 2026-12-31).
#[test]
fn after_a_click_in_another_folder_the_list_goes_along_again() {
    let names = [
        "trip/a/1.jpg",
        "trip/b/1.jpg",
        "trip/b/2.jpg",
        "trip/c/1.jpg",
    ];
    let (_dir, root) = tree(&names);
    let trip = root.join("trip");
    let mut core = viewing(&root, "trip", 0);
    let found = crate::scan::resolve_scan(
        &blaze_core::open::Source::Scan {
            roots: vec![trip.clone()],
            recursive: true,
        },
        &blaze_core::open::Cursor::First,
        core.settings.shown(),
        None,
    );
    core.rebuild_playlist(found.source, trip.clone(), Some(trip.clone()), true, 0);
    shown(&mut core);
    settle(&mut core);
    core.browse_to(trip.join("b"));
    settle(&mut core);
    let two = at(&core, "2.jpg", 0);
    assert!(core.browse_click(two));
    shown(&mut core);
    settle(&mut core);
    let next = core.playlist.current().unwrap() + 1;
    core.thumb_jump(next);
    shown(&mut core);
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(trip.join("c")));
}

/// One click on an archive that has come since the folder was read, or that's in another folder, opened it. It shows its card, and opens with Return or a double-click.
#[test]
fn a_click_on_a_new_archive_doesnt_open_it() {
    use contract::CoreEffect::{BeginArchiveOpen, BeginDirScan};
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "other/old.zip", "other/x.jpg"]);
    for (folder, name) in [("trip", "new.zip"), ("other", "old.zip")] {
        let mut core = viewing(&root, "trip", 0);
        std::fs::write(root.join("trip/new.zip"), b"x").unwrap();
        core.browse_to(root.join(folder));
        core.browse_refresh();
        settle(&mut core);
        core.effects.clear();
        let row = at(&core, name, 0);
        assert!(core.browse_click(row), "{name}");
        let file = root.join(folder).join(name);
        let shows = |e: &contract::CoreEffect| match e {
            BeginDirScan { source, cursor, .. } => {
                let blaze_core::open::Source::Scan { roots, .. } = source else {
                    return false;
                };
                assert_eq!(*cursor, blaze_core::open::Cursor::At(file.clone()));
                roots[..] == [root.join(folder)]
            }
            _ => false,
        };
        assert!(core.effects.iter().any(shows), "{name}: {:?}", core.effects);
        let opens = |e: &contract::CoreEffect| matches!(e, BeginArchiveOpen { .. });
        assert!(!core.effects.iter().any(opens), "{name}");
    }
}
