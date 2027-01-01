use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, rows, settle};
use super::super::browse_keys::tests::press;
use super::*;

const FILES: [&str; 5] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/in/x.jpg",
    "other/a.jpg",
    "other/q.jpg",
];

fn done(core: &mut AppCore) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.batch_running() || core.quick_sort_queue().busy() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end);
    }
    settle(core);
}

fn start() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.native_toast = true;
    core.browse_take_keys(true);
    (dir, root, core)
}

/// What the host would have on its clipboard now, and whether it was cut.
fn copied(core: &mut AppCore) -> Option<(Vec<PathBuf>, bool, String)> {
    let effects = std::mem::take(&mut core.effects);
    effects.into_iter().find_map(|e| match e {
        contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Files {
            files,
            cut,
            toast,
        }) => Some((files, cut, toast)),
        _ => None,
    })
}

fn wants_paste(core: &mut AppCore) -> Option<bool> {
    let effects = std::mem::take(&mut core.effects);
    effects.into_iter().find_map(|e| match e {
        contract::CoreEffect::PasteFiles { moving } => Some(moving),
        _ => None,
    })
}

fn said(core: &AppCore) -> &str {
    core.toast_native
        .as_ref()
        .map_or("", |t| t.message.as_str())
}

/// The Mac's menu bar has Command-C, and elsewhere it's the keymap's.
fn copy(core: &mut AppCore) {
    match MAC {
        true => core.handle(contract::CoreEvent::MenuAction(Action::Copy)),
        false => press(core, "Ctrl+C"),
    }
}

const MAC: bool = cfg!(target_os = "macos");

#[test]
fn selected_files_are_copied_and_pasted_elsewhere() {
    let (_dir, root, mut core) = start();
    core.browse_pick_all();
    copy(&mut core);
    let all = ["in", "a.jpg", "b.jpg"]
        .map(|n| root.join("trip").join(n))
        .to_vec();
    let (files, cut, toast) = copied(&mut core).unwrap();
    assert_eq!((&files, cut, &*toast), (&all, false, "Copied 3 items"));
    core.browse_to(root.join("other"));
    settle(&mut core);
    press(&mut core, if MAC { "Cmd+V" } else { "Ctrl+V" });
    assert_eq!(wants_paste(&mut core), Some(false));
    // A folder is known by the slash at its end, also here, where Browse doesn't list it.
    let slash = |f: &PathBuf| f.to_str().unwrap().ends_with(std::path::MAIN_SEPARATOR);
    assert_eq!(
        files.iter().map(slash).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert!(core.browse_paste(files, false));
    done(&mut core);
    assert_eq!(
        rows(&core).len(),
        5,
        "{:?}: another a.jpg beside the one that was there",
        rows(&core)
    );
    assert!(root.join("other/in/x.jpg").is_file());
    assert!(all.iter().all(|f| f.exists()));
}

/// Into the folder they're in: a second one beside each, called as the system calls it.
#[test]
fn pasted_where_it_is_makes_a_second_one() {
    let (_dir, root, mut core) = start();
    let given = || vec![root.join("trip/a.jpg"), root.join("trip/in/")];
    for _ in 0..2 {
        assert!(core.browse_paste(given(), false));
        done(&mut core);
    }
    let names = match std::env::consts::OS {
        "macos" => ["a copy.jpg", "a copy 2.jpg", "in copy", "in copy 2"],
        "windows" => [
            "a - Copy.jpg",
            "a - Copy (2).jpg",
            "in - Copy",
            "in - Copy (2)",
        ],
        _ => ["a (copy).jpg", "a (copy 2).jpg", "in (copy)", "in (copy 2)"],
    };
    for name in names {
        assert!(
            root.join("trip").join(name).exists(),
            "{name}: {:?}",
            rows(&core)
        );
    }
    // Moving something to where it is does nothing.
    assert!(!core.browse_paste(given(), true));
    assert!(said(&core).starts_with("Already in"), "{}", said(&core));
}

/// Cut and a paste in File Explorer would move a photo out of its library, which Blaze itself never does (task #256). Copied, it stays where it is.
#[test]
fn what_is_in_a_photo_library_isnt_cut() {
    let inside = "Old.photoslibrary/originals";
    let (_dir, root) = tree(&[
        "Old.photoslibrary/originals/p.jpg",
        "Old.photoslibrary/originals/q.jpg",
        "other/a.jpg",
    ]);
    let mut core = viewing(&root, "other", 0);
    core.native_toast = true;
    core.browse_take_keys(true);
    // A folder in a library is listed like any other, with its files where they are on the disk.
    core.browse_to(root.join(inside));
    settle(&mut core);
    assert_eq!(rows(&core), ["p.jpg", "q.jpg"]);
    assert_eq!(core.browse_path(0), Some(&*root.join(inside).join("p.jpg")));
    core.browse_pick_all();
    core.effects.clear();
    core.browse_copy_picked(true);
    assert_eq!(copied(&mut core), None, "nothing is on its way out");
    assert_eq!(said(&core), crate::delete::IN_PHOTO_LIBRARY);
    core.browse_copy_picked(false);
    let (files, cut, toast) = copied(&mut core).unwrap();
    assert_eq!((files.len(), cut, &*toast), (2, false, "Copied 2 photos"));
}

/// Cut, or Option-Command-V: they leave where they were.
#[test]
fn cut_files_are_moved() {
    let (_dir, root, mut core) = start();
    core.browse_focus(at(&core, "b.jpg", 0));
    if !MAC {
        press(&mut core, "Ctrl+X");
        let (files, cut, toast) = copied(&mut core).unwrap();
        assert_eq!(
            (files, cut, &*toast),
            (vec![root.join("trip/b.jpg")], true, "Cut b.jpg")
        );
    }
    core.browse_to(root.join("other"));
    settle(&mut core);
    if MAC {
        press(&mut core, "Cmd+Alt+V");
        assert_eq!(wants_paste(&mut core), Some(true));
    }
    assert!(core.browse_paste(vec![root.join("trip/b.jpg")], true));
    done(&mut core);
    assert_eq!(rows(&core), ["a.jpg", "b.jpg", "q.jpg"]);
    assert!(!root.join("trip/b.jpg").exists());
    core.undo();
    done(&mut core);
    assert!(root.join("trip/b.jpg").is_file());
}

/// With nothing selected, nothing on the clipboard, or nowhere to paste, somebody hears why. And by the photo, Copy is about the photo.
#[test]
fn nothing_happens_without_a_word() {
    let (_dir, _root, mut core) = start();
    core.browse_pick_none();
    core.browse_copy_picked(false);
    assert_eq!(said(&core), "Nothing is selected in the file list");
    assert!(copied(&mut core).is_none());
    assert!(!core.browse_paste(Vec::new(), false));
    assert_eq!(said(&core), "There are no files to paste here");
    core.browse_focus(at(&core, "a.jpg", 0));
    core.browse_take_keys(false);
    copy(&mut core);
    press(&mut core, if MAC { "Cmd+V" } else { "Ctrl+V" });
    assert!(copied(&mut core).is_none());
}

/// The folder goes before the files get their turn, as with a drive that's pulled out. They aren't tried one by one, which on a server that's gone takes for
/// ever, it says why, and nobody makes that folder anew.
#[test]
fn a_folder_that_goes_away_ends_the_command() {
    let (_dir, root, mut core) = start();
    let (bulk, there) = (root.join("bulk"), root.join("other"));
    std::fs::create_dir(&bulk).unwrap();
    let film = bulk.join("film.slow.mp4");
    std::fs::write(&film, vec![1; 17 << 20]).unwrap();
    let files: Vec<PathBuf> = (0..30).map(|n| bulk.join(format!("{n}.jpg"))).collect();
    files.iter().for_each(|f| std::fs::write(f, b"x").unwrap());
    // A film keeps the queue busy meanwhile.
    core.browse_to(root.join("trip"));
    settle(&mut core);
    assert!(core.browse_paste(vec![film], false));
    core.browse_to(there.clone());
    settle(&mut core);
    assert!(core.browse_paste(files.clone(), true));
    std::fs::rename(&there, root.join("away")).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while core.batch_running() && std::time::Instant::now() < end {
        core.quick_sort_queue().meter.stop_now();
        core.tick();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let said = core.toast_native.as_ref().unwrap().message.clone();
    let why = "30 photos couldn't be moved to other. The drive or folder isn't there anymore.";
    assert_eq!(said, why);
    assert!(files.iter().all(|f| f.exists()) && !there.exists());
}

/// A folder that's half copied when somebody presses Esc is taken away again, and it says so (Fabio, 2026-12-30: he saw no word of it).
#[test]
fn esc_stops_the_copy_of_a_folder() {
    let (_dir, root, mut core) = start();
    let bulk = root.join("bulk");
    std::fs::create_dir(&bulk).unwrap();
    std::fs::write(bulk.join("a.jpg"), b"x").unwrap();
    std::fs::write(bulk.join("film.slow.mp4"), vec![1; 17 << 20]).unwrap();
    core.browse_to(root.join("other"));
    settle(&mut core);
    let count = |folder: &std::path::Path| std::fs::read_dir(folder).unwrap().count();
    let before = count(&root.join("other"));
    assert!(core.browse_paste(vec![bulk.join("")], false)); // with a slash at its end, as a host says that it's a folder
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while core.quick_sort_queue().meter.how_far().is_none() {
        assert!(std::time::Instant::now() < end, "it never began");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        count(&root.join("other")),
        before + 1,
        "it's in the middle of it"
    );
    core.now += std::time::Duration::from_secs(1);
    core.batch_takes_long();
    assert!(core.esc_stops_files(), "it's still at it");
    while core.batch_running() && std::time::Instant::now() < end {
        core.tick();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let said = core.toast_native.as_ref().unwrap().message.clone();
    assert_eq!(said, "Stopped. Nothing was copied to other");
    assert_eq!(count(&root.join("other")), before, "nothing half done");
    assert_eq!(count(&bulk), 2);
}

/// The rest of a paste, from a computer that answered later, goes into the folder it was asked in, though another is listed
/// by then (Rowan, 2026-12-31). Pasted where they are, they're a second one beside the first, as any paste.
#[test]
fn the_rest_of_a_paste_goes_where_it_was_asked() {
    let (_dir, root, mut core) = start();
    let trip = root.join("trip");
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert!(core.browse_paste_to(
        trip.clone(),
        vec![root.join("trip/b.jpg"), root.join("other/q.jpg")],
        false
    ));
    done(&mut core);
    let copy = match std::env::consts::OS {
        "macos" => "b copy.jpg",
        "windows" => "b - Copy.jpg",
        _ => "b (copy).jpg",
    };
    assert!(trip.join(copy).exists(), "beside the first");
    assert!(
        trip.join("q.jpg").exists(),
        "into the folder it was asked in"
    );
    assert!(
        !root.join("other").join("b.jpg").exists(),
        "not into the listed one"
    );
}
