use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{rows, settle};
use super::*;
use crate::browse::Sort;

const FILES: [&str; 6] = [
    "trip/a.jpg",
    "trip/Small/x.jpg",
    "trip/Large/In/y.jpg",
    "trip/Large/In/z.mp4",
    "trip/Middle/m.jpg",
    "trip/Middle/notes.txt",
];

/// The folder "trip" in Browse, with folders of 1, 5,000 and 300 bytes in it.
fn trip() -> (tempfile::TempDir, AppCore) {
    let (dir, root) = tree(&FILES);
    let write = |name: &str, size: usize| std::fs::write(root.join(name), vec![0; size]).unwrap();
    write("trip/Small/x.jpg", 1);
    write("trip/Large/In/y.jpg", 2000);
    write("trip/Large/In/z.mp4", 3000);
    write("trip/Middle/m.jpg", 100);
    write("trip/Middle/notes.txt", 200);
    write("trip/a.jpg", 9);
    let core = viewing(&root, "trip", 0);
    (dir, core)
}

fn sizes(core: &AppCore) -> Vec<(String, Option<u64>)> {
    let size = |row| core.browse_facts(row).and_then(|f| f.size);
    let rows = rows(core).into_iter().enumerate();
    rows.map(|(row, name)| (name, size(row))).collect()
}

/// Until nothing is added up any more.
fn added_up(core: &mut AppCore) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        settle(core);
        let view = core.browse_view();
        let at = |row| crate::browse::At {
            version: view.version,
            row,
        };
        core.browse_in_view(at(0), at(view.rows.saturating_sub(1)), 64);
        core.now = Instant::now();
        core.tick_browse(core.now);
        let b = &core.browse;
        // The plan has to be about the rows there are now. Read again just as the sizes came in, they had another version, and this ended before the sorting (the CI, 2026-12-31).
        let planned = b.sizes.planned.is_some_and(|plan| plan.0 == b.version);
        let sorted = b.sort.by != SortBy::Size || b.sizes.sorted == b.sizes.told;
        // Asked for the new order isn't there yet: the rows come from a thread, a moment later.
        let answered = !core.browse_view().pending;
        // One that has just been added up rests, the longer the more work it was, and on a busy computer that's more than a second (the Mac, 2026-12-31).
        let none_rests = b.sizes.due.is_none();
        let quiet = b.sizes.adding.is_none() && none_rests;
        if quiet && planned && sorted && b.rows_match() && answered {
            return;
        }
        assert!(Instant::now() < end, "it never ends");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn is(name: &str, size: u64) -> (String, Option<u64>) {
    (name.into(), Some(size))
}

/// JD, 2026-12-29: the Size column says how large a folder is, with all that's in it.
#[test]
fn folders_have_their_size() {
    let (_dir, mut core) = trip();
    let version = core.browse_tiles_version();
    added_up(&mut core);
    let all = [
        is("Large", 5000),
        is("Middle", 300),
        is("Small", 1),
        is("a.jpg", 9),
    ];
    assert_eq!(sizes(&core), all);
    assert_ne!(core.browse_tiles_version(), version, "the hosts draw it");
    // Sorted by it, folders still on top.
    let by_size = |reversed| Sort {
        by: SortBy::Size,
        reversed,
    };
    core.browse_set_sort(by_size(true));
    added_up(&mut core);
    assert_eq!(rows(&core), ["Large", "Middle", "Small", "a.jpg"]);
    core.browse_set_sort(by_size(false));
    added_up(&mut core);
    assert_eq!(rows(&core), ["Small", "Middle", "Large", "a.jpg"]);
}

/// Sorted by size from the start, the rows are put in order once there's something to go by.
#[test]
fn sorting_waits_for_the_sizes() {
    let (_dir, mut core) = trip();
    core.browse_set_sort(Sort {
        by: SortBy::Size,
        reversed: false,
    });
    added_up(&mut core);
    assert_eq!(rows(&core), ["Small", "Middle", "Large", "a.jpg"]);
}

/// Calculate Size is about what's selected, says the sum in a message, and works on files as well.
#[test]
fn somebody_asks_for_a_size() {
    let (_dir, mut core) = trip();
    core.native_toast = true;
    added_up(&mut core);
    let said = |core: &mut AppCore| {
        core.toast_native = None;
        core.browse_calculate_sizes();
        let end = Instant::now() + Duration::from_secs(20);
        while core.toast_native.is_none() {
            assert!(Instant::now() < end, "nothing is said");
            core.tick_browse(core.now);
            std::thread::sleep(Duration::from_millis(1));
        }
        core.toast_native.take().unwrap().message
    };
    let version = core.browse_view().version;
    assert!(core.browse_focus(crate::browse::At { version, row: 0 }));
    let size = crate::words::size;
    assert_eq!(
        said(&mut core),
        format!("“Large”: {} in 2 files", size(5000))
    );
    core.browse_take_keys(true);
    core.browse_pick_all();
    assert_eq!(
        said(&mut core),
        format!("4 items: {} in 6 files", size(5310))
    );
    assert!(core.browse.sizes.adding.is_none());
}

/// What Blaze itself does to a folder is seen in its size.
#[test]
fn a_change_is_added_up() {
    let (dir, mut core) = trip();
    added_up(&mut core);
    let new = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("trip/Small/new.jpg");
    std::fs::write(&new, vec![0; 50]).unwrap();
    core.browse_hears_of(std::slice::from_ref(&new));
    added_up(&mut core);
    assert_eq!(sizes(&core)[2], is("Small", 51));
}

#[test]
fn what_the_message_says() {
    let sum = |bytes, files, more| Sum { bytes, files, more };
    let one = [PathBuf::from("/x/Trip")];
    let size = crate::words::size;
    assert_eq!(calculated(&one, Sum::default()), "“Trip”: no files");
    assert_eq!(
        calculated(&one, sum(1, 1, false)),
        "“Trip”: 1 byte in 1 file"
    );
    let more = calculated(&one, sum(5000, 1200, true));
    let at_least = format!(
        "“Trip”: at least {} in 1,200 files. Some of it couldn't be read.",
        size(5000)
    );
    assert_eq!(more, at_least);
}

/// The list has no room for its Size column, or shows only pictures. Nobody sees a size, so none is added up, unless the rows go by it.
#[test]
fn nothing_is_added_up_that_nobody_sees() {
    let (_dir, mut core) = trip();
    core.browse_sizes_in_sight(false);
    let wait = |core: &mut AppCore| {
        for _ in 0..40 {
            settle(core);
            let view = core.browse_view();
            let at = |row| crate::browse::At {
                version: view.version,
                row,
            };
            core.browse_in_view(at(0), at(view.rows.saturating_sub(1)), 64);
            core.now = Instant::now();
            core.tick_browse(core.now);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    wait(&mut core);
    assert!(core.browse.sizes.adding.is_none());
    assert!(sizes(&core)[..3].iter().all(|(_, size)| size.is_none()));
    core.browse_sizes_in_sight(true);
    added_up(&mut core);
    assert!(sizes(&core)[..3].iter().all(|(_, size)| size.is_some()));
}
