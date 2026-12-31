use super::*;

fn made(files: &[(&str, usize)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("trip");
    std::fs::create_dir(&root).unwrap();
    for (name, size) in files {
        let at = root.join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, vec![7; *size]).unwrap();
    }
    (dir, root)
}

fn how(by: By, limit: Option<Duration>) -> How {
    How {
        by,
        limit,
        mac_asks: true,
    }
}

fn up(folder: &Path, by: By) -> Added {
    add_up(folder, how(by, None), &Reins::default())
}

fn sum(bytes: u64, files: u64, more: bool) -> Added {
    Added::Up(Sum { bytes, files, more })
}

/// Everything in it, however deep, and what's hidden, too.
#[test]
fn everything_in_it_is_added_up() {
    let (_dir, root) = made(&[
        ("a.jpg", 1000),
        ("Day 1/b.jpg", 200),
        ("Day 1/In/c.txt", 30),
        (".hidden/d", 4),
        ("empty.txt", 0),
    ]);
    std::fs::create_dir(root.join("nothing")).unwrap();
    for by in [By::Itself, By::Somebody] {
        assert_eq!(up(&root, by), sum(1234, 5, false), "{by:?}");
    }
    assert_eq!(up(&root.join("nothing"), By::Itself), sum(0, 0, false));
    assert_eq!(up(&root.join("gone"), By::Itself), Added::Unknown);
    // More than one go of the listing has.
    let many: Vec<(String, usize)> = (0..3000)
        .map(|i| (format!("{i:05} a name that takes some room.jpg"), 3))
        .collect();
    let many: Vec<(&str, usize)> = many.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    let (_dir, root) = made(&many);
    assert_eq!(up(&root, By::Itself), sum(9000, 3000, false));
}

/// A link to the folder above would lead round and round, and one to a large file would make a small folder large.
#[cfg(unix)]
#[test]
fn links_count_nothing() {
    use std::os::unix::fs::symlink;
    let (dir, root) = made(&[("a.jpg", 10)]);
    let elsewhere = dir.path().join("large");
    std::fs::write(&elsewhere, vec![0; 5000]).unwrap();
    symlink(&elsewhere, root.join("large.jpg")).unwrap();
    symlink(&root, root.join("round and round")).unwrap();
    symlink("nowhere", root.join("broken")).unwrap();
    for by in [By::Itself, By::Somebody] {
        assert_eq!(up(&root, by), sum(10, 1, false), "{by:?}");
    }
}

/// A number that's too small is worse than none, unless somebody has asked for it.
#[cfg(unix)]
#[test]
fn what_cant_be_read_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root) = made(&[("a.jpg", 10), ("closed/b.jpg", 20)]);
    let closed = root.join("closed");
    let mode = |m| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let found = (up(&root, By::Itself), up(&root, By::Somebody));
    let is_root = std::fs::read_dir(&closed).is_ok();
    mode(0o755);
    if !is_root {
        assert_eq!(found, (Added::Unknown, sum(10, 1, true)));
    }
}

/// The Mac asks whether an app may look into a photo library, and nobody has asked for that question.
#[test]
fn a_library_is_left_alone_until_somebody_asks() {
    let (_dir, root) = made(&[
        ("a.jpg", 10),
        ("Photos Library.photoslibrary/database/x", 500),
        ("Music Library.musiclibrary/y", 7),
    ]);
    assert_eq!(up(&root, By::Itself), Added::Unknown);
    assert_eq!(up(&root, By::Somebody), sum(517, 3, false));
    // With Full Disk Access it doesn't ask, and neither do the other systems.
    let free = How {
        mac_asks: false,
        ..how(By::Itself, None)
    };
    assert_eq!(add_up(&root, free, &Reins::default()), sum(517, 3, false));
}

#[test]
fn it_ends_when_told_and_after_a_while() {
    let (_dir, root) = made(&[("a/a.jpg", 1), ("b/b.jpg", 1), ("c/c.jpg", 1)]);
    let limit = Some(Duration::ZERO);
    assert_eq!(
        add_up(&root, how(By::Itself, limit), &Reins::default()),
        Added::OutOfTime
    );
    let reins = Reins::default();
    reins.off.store(true, Ordering::Relaxed);
    assert_eq!(
        add_up(&root, how(By::Itself, None), &reins),
        Added::CalledOff
    );
    // It waits while photos fly by, and that doesn't count as work.
    let reins = Reins::default();
    reins.rests.store(true, Ordering::Relaxed);
    let (theirs, at) = (reins.clone(), root.clone());
    let works = std::thread::spawn(move || {
        add_up(&at, how(By::Itself, Some(Duration::from_secs(20))), &theirs)
    });
    std::thread::sleep(Duration::from_millis(60));
    assert!(!works.is_finished());
    reins.rests.store(false, Ordering::Relaxed);
    assert_eq!(works.join().unwrap(), sum(3, 3, false));
    assert_eq!(reins.so_far.load(Ordering::Relaxed), 3);
}

/// Where nobody has asked: not in the places that the Mac guards, nor a folder that has them in it.
#[test]
fn nobody_is_asked_for_a_size() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    for name in ["code", "Desktop", "Pictures", "Library/Caches"] {
        std::fs::create_dir_all(home.join(name)).unwrap();
    }
    let may = |name: &str| may_add_up(Some(&home), &home.join(name));
    assert!(may("code") && may("Pictures"));
    assert!(!may("Desktop") && !may("Library") && !may("nothing"));
    assert!(!may_add_up(Some(&home), &home), "it has all of them in it");
    assert!(may_add_up(None, &home.join("Desktop")), "only the Mac asks");
}

/// A folder in which something changes all the time isn't added up all the time.
#[test]
fn a_large_folder_rests_for_a_while() {
    let (mut sizes, start) = (FolderSizes::default(), Instant::now());
    let folder = Path::new("/a");
    assert!(sizes.is_old(folder, (1, 0), start));
    let took = (start, Duration::from_secs(2));
    sizes.learn(folder.into(), (1, 0), Some(whole(5)), took);
    assert_eq!((sizes.of(folder), sizes.told), (Some(5), 1));
    assert!(!sizes.is_old(folder, (1, 0), start) && sizes.due.is_none());
    let later = |s| start + Duration::from_secs(s);
    assert!(!sizes.is_old(folder, (2, 0), later(39)));
    assert_eq!(sizes.due, Some(later(40)));
    assert!(sizes.is_old(folder, (2, 0), later(40)));
    // Nobody could add it up this time. What's there stays, until Blaze itself changes something.
    sizes.learn(folder.into(), (2, 0), None, took);
    assert_eq!((sizes.of(folder), sizes.told), (Some(5), 1));
    sizes.look_again();
    let now = sizes.now(2);
    sizes.learn(folder.into(), now, None, took);
    assert_eq!((sizes.of(folder), sizes.told), (None, 2));
}

/// `PB_FOLDER=/some/folder`: how large it is and how long that takes, to compare with `du` and `find`. It prints numbers and no names.
#[test]
#[ignore = "needs a real folder"]
fn adds_up_a_real_folder() {
    let folder = PathBuf::from(std::env::var_os("PB_FOLDER").expect("PB_FOLDER"));
    for by in [By::Itself, By::Itself, By::Somebody] {
        let began = Instant::now();
        let added = up(&folder, by);
        eprintln!("{by:?}: {added:?} in {:?}", began.elapsed());
    }
}

fn whole(bytes: u64) -> Sum {
    Sum {
        bytes,
        ..Sum::default()
    }
}

/// Some of it couldn't be read. The number says so, and what's only in the cloud has none: "0 KB" is an empty folder's (Armin, 2026-12-31).
#[test]
fn a_size_that_isnt_all_of_it_says_so() {
    let (mut sizes, start) = (FolderSizes::default(), Instant::now());
    let took = (start, Duration::ZERO);
    let (some, cloud, empty) = (Path::new("/some"), Path::new("/cloud"), Path::new("/empty"));
    let part = |bytes| Sum {
        more: true,
        ..whole(bytes)
    };
    sizes.learn(some.into(), (1, 0), Some(part(9)), took);
    sizes.learn(cloud.into(), (1, 0), Some(part(0)), took);
    sizes.learn(empty.into(), (1, 0), Some(whole(0)), took);
    assert_eq!((sizes.of(some), sizes.is_more(some)), (Some(9), true));
    assert_eq!((sizes.of(cloud), sizes.is_more(cloud)), (None, false));
    assert_eq!((sizes.of(empty), sizes.is_more(empty)), (Some(0), false));
}

/// Refresh: somebody wants to see what's there now, and doesn't wait until a large folder has rested.
#[test]
fn refresh_doesnt_wait() {
    let (mut sizes, start) = (FolderSizes::default(), Instant::now());
    let folder = Path::new("/a");
    let took = (start, Duration::from_secs(5));
    sizes.learn(folder.into(), (1, 0), Some(whole(5)), took);
    sizes.look_again();
    assert!(!sizes.is_old(folder, sizes.now(1), start));
    sizes.refresh();
    assert!(sizes.is_old(folder, sizes.now(1), start));
    assert_eq!(sizes.of(folder), Some(5), "the old one stays until then");
    sizes.learn(folder.into(), sizes.now(1), Some(whole(6)), took);
    sizes.look_again();
    assert!(!sizes.is_old(folder, sizes.now(1), start), "and only once");
}

/// Blaze comes to the front again. A folder is added up once more, and what somebody had calculated on a share stays, as Blaze never does that by itself.
#[test]
fn coming_back_looks_again_and_forgets_nothing() {
    let (mut sizes, start) = (FolderSizes::default(), Instant::now());
    let folder = Path::new("/a");
    let took = (start, Duration::ZERO);
    let later = start + Duration::from_secs(2);
    sizes.learn(folder.into(), sizes.now(1), Some(whole(5)), took);
    assert!(!sizes.is_old(folder, sizes.now(1), later));
    sizes.came_back();
    assert!(sizes.is_old(folder, sizes.now(1), later));
    sizes.learn(folder.into(), sizes.now(1), None, took);
    assert_eq!(sizes.of(folder), Some(5));
}
