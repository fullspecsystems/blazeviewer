use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, rows, settle};
use super::*;
use crate::app_core_impl::browse_put::Put;
use crate::browse::At;
use std::sync::Mutex;

const FILES: [&str; 9] = [
    "trip/a.jpg",
    "trip/day 1/b.jpg",
    "trip/day 1/c.mp4",
    "trip/day 1/notes.docx",
    "trip/day 1/more/d.jpg",
    "trip/day 1/more/e.jpg",
    "trip/day 2/f.docx",
    "trip/Blaze Test Drive/g.jpg",
    "other/h.jpg",
];

/// All rows are in view.
fn look(core: &mut AppCore) {
    let view = core.browse_view();
    let at = |row| At {
        version: view.version,
        row,
    };
    core.browse_in_view(at(0), at(view.rows.saturating_sub(1)), 64);
    settle(core);
}

/// What a host draws at each folder.
fn counts(core: &AppCore) -> Vec<(String, Option<usize>)> {
    let names = rows(core).into_iter().enumerate();
    let folder = |row: usize| core.browse_row(row).unwrap().is_folder;
    names
        .filter(|(row, _)| folder(*row))
        .map(|(row, name)| (name, core.browse_count(row)))
        .collect()
}

fn count(core: &AppCore, name: &str) -> Option<usize> {
    core.browse_count(at(core, name, 0).row)
}

fn start() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    settle(&mut core);
    (dir, root, core)
}

/// The number is what somebody finds in there: folders and files that Browse lists, and only at that level.
#[test]
fn a_folder_says_how_much_is_in_it() {
    let (_dir, root, mut core) = start();
    let before = core.browse_tiles_version();
    look(&mut core);
    let said = counts(&core);
    let expected = [
        ("Blaze Test Drive", None), // another drive, which nobody has gone to
        ("day 1", Some(3)),
        ("day 2", Some(0)),
    ];
    assert_eq!(said, expected.map(|(n, c)| (n.to_string(), c)));
    assert_eq!(core.browse_count(at(&core, "a.jpg", 0).row), None);
    assert_ne!(core.browse_tiles_version(), before, "the host draws them");
    // It's the same number as in there.
    core.browse_to(root.join("trip/day 1"));
    settle(&mut core);
    assert_eq!(core.browse_view().rows, 3);
}

/// Once somebody has been in a folder that isn't looked into for them, its number is known.
#[test]
fn whoever_has_been_there_knows_the_number() {
    let (_dir, root, mut core) = start();
    look(&mut core);
    assert_eq!(count(&core, "Blaze Test Drive"), None);
    core.browse_to(root.join("trip/Blaze Test Drive"));
    settle(&mut core);
    look(&mut core);
    assert!(core.browse_back());
    settle(&mut core);
    look(&mut core);
    assert_eq!(count(&core, "Blaze Test Drive"), Some(1));
}

/// Only folders in view are looked into, each of them once, and none while a key is held.
#[test]
fn nothing_is_read_that_nobody_sees() {
    let (_dir, _root, mut core) = start();
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let its = log.clone();
    core.browse.read = Some(Arc::new(move |folder, shown, off| {
        let name = crate::fs_tree::display_name(folder);
        its.lock().unwrap().push(name);
        crate::browse_folder::read(folder, shown, off)
    }));
    settle(&mut core);
    let read = || std::mem::take(&mut *log.lock().unwrap());
    assert_eq!(read(), [""; 0], "no row is in view yet");
    let one = at(&core, "day 2", 0);
    core.browse_in_view(one, one, 64);
    settle(&mut core);
    assert_eq!(read(), ["day 2"]);
    look(&mut core);
    assert_eq!(read(), ["day 1"]);
    look(&mut core);
    core.browse_focus(at(&core, "a.jpg", 0));
    settle(&mut core);
    assert_eq!(read(), [""; 0]);
}

/// Something was put into a folder that's listed: it has another number, and until then the old one stays.
#[test]
fn a_number_goes_along_with_what_happens() {
    let (_dir, root, mut core) = start();
    look(&mut core);
    assert_eq!(count(&core, "day 2"), Some(0));
    let file = root.join("other/h.jpg");
    assert!(core.browse_put(vec![file], &root.join("trip/day 2"), Put::Move));
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.batch_running() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end);
    }
    assert_eq!(count(&core, "day 2"), Some(0));
    look(&mut core);
    assert_eq!(count(&core, "day 2"), Some(1));
}

/// While photos fly by, the drive is theirs. The numbers come when the key is let go.
#[test]
fn a_held_key_comes_first() {
    let (_dir, _root, mut core) = start();
    core.pointer_nav = Some(Action::Next);
    assert!(core.held_nav().is_some());
    let view = core.browse_view();
    let at = |row| At {
        version: view.version,
        row,
    };
    core.browse_in_view(at(0), at(view.rows - 1), 64);
    core.tick_browse_counts();
    assert!(core.browse.counts.asking.is_none());
    core.pointer_nav = None;
    look(&mut core);
    assert_eq!(count(&core, "day 1"), Some(3));
}
