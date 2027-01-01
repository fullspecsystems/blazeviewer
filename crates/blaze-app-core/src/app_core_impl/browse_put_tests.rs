use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, rows, settle, shown};
use super::*;

const FILES: [&str; 7] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/c.jpg",
    "trip/in/x.jpg",
    "other/a.jpg",
    "Old.photoslibrary/originals/p.jpg",
    "z.jpg",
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
    (dir, root, core)
}

fn said(core: &AppCore) -> &str {
    core.toast_native
        .as_ref()
        .map_or("", |t| t.message.as_str())
}

/// The sign at the pointer says what will happen, and nothing is asked of a drive for it: none of these is there.
#[test]
fn the_same_drive_moves_and_another_one_copies() {
    let core = crate::app_core_impl::test_support::test_core();
    let away = crate::readers::elsewhere("a.jpg");
    let root = std::env::temp_dir().join("nobody");
    let here = root.join("a.jpg");
    let to = root.join("in");
    let does = |files: &[&PathBuf], folder: &Path, how| {
        let files: Vec<PathBuf> = files.iter().map(|&f| f.clone()).collect();
        core.browse_put_does(&files, folder, how)
    };
    assert_eq!(does(&[&here], &to, Put::Usual), Some(SortMode::Move));
    assert_eq!(does(&[&away], &to, Put::Usual), Some(SortMode::Copy));
    assert_eq!(
        does(&[&here, &away], &to, Put::Usual),
        Some(SortMode::Copy),
        "nothing is taken from another drive"
    );
    let there = away.parent().unwrap().join("in");
    assert_eq!(does(&[&here], &there, Put::Usual), Some(SortMode::Copy));
    assert_eq!(does(&[&away], &there, Put::Usual), Some(SortMode::Move));
    assert_eq!(does(&[&here], &there, Put::Move), Some(SortMode::Move));
    assert_eq!(does(&[&here], &to, Put::Copy), Some(SortMode::Copy));
    // Where it is already, a folder into itself, into a photo library or out of one, and nothing at all.
    let photo = root.join("Old.photoslibrary/originals/p.jpg");
    let nowhere: [(&[&PathBuf], PathBuf); 7] = [
        (&[&photo], to.clone()),
        (&[&here], root.clone()),
        (&[&to], to.clone()),
        (&[&to], to.join("deeper")),
        (&[&here], root.join("Old.photoslibrary")),
        (&[&here], PathBuf::from("in")),
        (&[], to.clone()),
    ];
    for (files, folder) in nowhere {
        assert_eq!(
            does(files, &folder, Put::Usual),
            None,
            "{files:?} to {folder:?}"
        );
    }
}

#[test]
fn files_are_put_into_a_folder_and_taken_back() {
    let (_dir, root, mut core) = start();
    let files = vec![root.join("trip/a.jpg"), root.join("trip/b.jpg")];
    assert!(core.browse_put(files.clone(), &root.join("trip/in"), Put::Usual));
    done(&mut core);
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(rows(&core), ["in", "c.jpg"]);
    assert!(root.join("trip/in/a.jpg").is_file() && !files[0].exists());
    core.undo();
    done(&mut core);
    assert!(files.iter().all(|f| f.is_file()) && !root.join("trip/in/a.jpg").exists());
    // Copied, beside another one of that name: neither is lost.
    assert!(core.browse_put(vec![files[0].clone()], &root.join("other"), Put::Copy));
    done(&mut core);
    let there = std::fs::read_dir(root.join("other")).unwrap().count();
    assert!(there == 2 && files[0].is_file());
    core.undo();
    done(&mut core);
    assert_eq!(std::fs::read_dir(root.join("other")).unwrap().count(), 1);
    assert!(root.join("other/a.jpg").is_file());
}

/// The photo on screen is filed, and the next one, and both come back by Undo: the selected row is the photo's all the time (Fabio,
/// 2026-12-29: it stayed behind, because the row of a photo that's back isn't there yet when that is on screen).
#[test]
fn the_selected_row_comes_back_with_the_photo() {
    let (_dir, root, mut core) = start();
    let together = |core: &mut AppCore, name: &str| {
        shown(core);
        settle(core);
        let photo = core.source.name(core.displayed_item.unwrap()).to_string();
        let row = core
            .browse_view()
            .focus
            .map(|r| core.browse_row(r).unwrap().name);
        assert_eq!((&*photo, row.as_deref()), (name, Some(name)));
    };
    core.browse_click(at(&core, "a.jpg", 0));
    together(&mut core, "a.jpg");
    for (file, next) in [("a.jpg", "b.jpg"), ("b.jpg", "c.jpg")] {
        assert!(core.browse_put(
            vec![root.join("trip").join(file)],
            &root.join("trip/in"),
            Put::Usual
        ));
        done(&mut core);
        together(&mut core, next);
    }
    for back in ["b.jpg", "a.jpg"] {
        core.undo();
        done(&mut core);
        together(&mut core, back);
    }
}

/// Dropped from another program into the listed folder: it's there at once.
#[test]
fn files_from_outside_are_listed() {
    let (_dir, root, mut core) = start();
    assert!(core.browse_put(vec![root.join("z.jpg")], &root.join("trip"), Put::Usual));
    done(&mut core);
    assert_eq!(rows(&core), ["in", "a.jpg", "b.jpg", "c.jpg", "z.jpg"]);
}

/// One folder that can be reached in two ways, such as /tmp and /private/tmp: what's in there stays as it is, with its name.
#[test]
#[cfg(unix)]
fn a_folder_by_another_way_is_the_same_folder() {
    let (_dir, root, mut core) = start();
    std::os::unix::fs::symlink(root.join("trip"), root.join("way")).unwrap();
    for path in ["trip/a.jpg", "trip/in/"] {
        core.browse_put(vec![root.join(path)], &root.join("way"), Put::Usual);
        done(&mut core);
        assert!(
            said(&core).ends_with("It's in that folder already."),
            "{}",
            said(&core)
        );
        assert!(core.undo_stack.is_empty());
    }
    let mut names: Vec<_> = std::fs::read_dir(root.join("trip"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["a.jpg", "b.jpg", "c.jpg", "in"]);
}

/// A folder that's gone isn't made again for it, the files stay, and somebody hears why.
#[test]
fn a_folder_thats_gone_takes_nothing() {
    let (_dir, root, mut core) = start();
    std::fs::remove_dir_all(root.join("other")).unwrap();
    core.browse_put(
        vec![root.join("trip/a.jpg")],
        &root.join("other"),
        Put::Usual,
    );
    done(&mut core);
    assert!(root.join("trip/a.jpg").is_file() && !root.join("other").exists());
    assert!(
        said(&core).ends_with("The drive or folder isn't there anymore."),
        "{}",
        said(&core)
    );
    assert!(core.undo_stack.is_empty());
}

/// A drag to Finder or File Explorer, and Cut: whoever takes the files may move them, but nothing out of a photo library, of any kind. No drive is asked: none
/// of these is there.
#[test]
fn what_is_in_a_photo_library_is_only_copied_away() {
    let root = std::env::temp_dir().join("nobody");
    let here = root.join("trip/a.jpg");
    for library in [
        "Old.photoslibrary",
        "iPhoto Library.photolibrary",
        "Then.migratedphotolibrary",
        "Aperture Library.aplibrary",
        "Then.migratedaplibrary",
    ] {
        let photo = root.join(library).join("Masters/2009/p.jpg");
        let both = [here.clone(), photo.clone()];
        assert!(!AppCore::may_be_moved_away(&[photo]), "{library}");
        assert!(!AppCore::may_be_moved_away(&both), "one is enough");
        let folder = root.join(library).join("Masters");
        assert!(!AppCore::may_be_moved_away(&[folder]), "a folder in it");
        assert!(!AppCore::may_be_moved_away(&[root.join(library)]));
    }
    assert!(AppCore::may_be_moved_away(&[here, root.join("trip")]));
    assert!(AppCore::may_be_moved_away::<PathBuf>(&[]));
}

#[test]
fn a_librarys_photo_stays() {
    let (_dir, root, mut core) = start();
    let photo = root.join("Old.photoslibrary/originals/p.jpg");
    assert!(!core.browse_put(vec![photo.clone()], &root.join("other"), Put::Move));
    assert!(photo.is_file());
}

/// A Live Photo's movie goes along with its photo. Somebody who has selected both means the same.
#[test]
fn a_live_photo_and_its_movie_are_one() {
    let (_dir, root) = tree(&[
        "trip/IMG_1.jpg",
        "trip/IMG_1.mov",
        "trip/b.jpg",
        "other/q.jpg",
    ]);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.native_toast = true;
    let both = ["IMG_1.jpg", "IMG_1.mov"].map(|n| root.join("trip").join(n));
    assert!(core.browse_put(both.to_vec(), &root.join("other"), Put::Usual));
    done(&mut core);
    let there = |n: &str| root.join("other").join(n).is_file();
    assert!(there("IMG_1.jpg") && there("IMG_1.mov"), "{}", said(&core));
    assert!(!said(&core).contains("couldn't"), "{}", said(&core));
    core.undo();
    done(&mut core);
    assert!(both.iter().all(|f| f.is_file()), "{}", said(&core));
    assert!(!there("IMG_1.jpg") && !there("IMG_1.mov"));
}

/// Copied once each, and with one name when theirs is taken, whichever was selected first. The viewer is somewhere else.
#[test]
fn a_live_photo_and_its_movie_keep_one_name() {
    let (_dir, root) = tree(&[
        "trip/a.jpg",
        "live/IMG_1.jpg",
        "live/IMG_1.mov",
        "other/IMG_1.jpg",
    ]);
    for (how, turned) in [(Put::Copy, false), (Put::Copy, true), (Put::Move, true)] {
        let mut core = viewing(&root, "trip", 0);
        core.persist_prefs = false;
        let mut both = ["IMG_1.jpg", "IMG_1.mov"].map(|n| root.join("live").join(n));
        if turned {
            both.reverse();
        }
        assert!(core.browse_put(both.to_vec(), &root.join("other"), how));
        done(&mut core);
        let mut names: Vec<String> = std::fs::read_dir(root.join("other"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["IMG_1-1.jpg", "IMG_1-1.mov", "IMG_1.jpg"],
            "{how:?} {turned}"
        );
        core.undo();
        done(&mut core);
        assert_eq!(std::fs::read_dir(root.join("other")).unwrap().count(), 1);
        assert!(both.iter().all(|f| f.is_file()));
    }
}
