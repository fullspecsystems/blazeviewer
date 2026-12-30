//! A drive that's torn away in the middle of it: whatever Blaze was doing there ends with a message, and no file is lost. With a real second volume, a disk image
//! that `hdiutil` takes away by force, or on Windows a network drive. It's to be run by hand:
//! `cargo test -p blaze-app-core --lib -- --ignored --nocapture a_drive_torn_away`

use super::browse::folder_tests::{tree, viewing};
use super::browse::tests::{rows, settle};
use super::*;
use std::path::Path;
use std::process::Command;

struct Drive {
    dir: tempfile::TempDir,
    at: PathBuf,
}

#[cfg(target_os = "macos")]
impl Drive {
    fn new(size: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("Trips");
        std::fs::create_dir(&at).unwrap();
        let image = dir.path().join("image");
        let make = [
            "create", "-quiet", "-size", size, "-type", "SPARSE", "-fs", "APFS", "-volname",
            "Trips",
        ];
        assert!(Command::new("hdiutil")
            .args(make)
            .arg(image)
            .status()
            .unwrap()
            .success());
        let drive = Drive { dir, at };
        drive.back();
        drive
    }

    fn back(&self) {
        let options = [
            "attach",
            "-quiet",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ];
        let mut attach = Command::new("hdiutil");
        attach
            .args(options)
            .arg(&self.at)
            .arg(self.dir.path().join("image.sparseimage"));
        assert!(attach.status().unwrap().success());
    }

    fn gone(&self) {
        let mut detach = Command::new("hdiutil");
        detach.args(["detach", "-quiet", "-force"]).arg(&self.at);
        assert!(detach.status().unwrap().success());
    }
}

#[cfg(target_os = "macos")]
impl Drop for Drive {
    fn drop(&mut self) {
        let mut detach = Command::new("hdiutil");
        let _ = detach
            .args(["detach", "-quiet", "-force"])
            .arg(&self.at)
            .status();
    }
}

/// On Windows a network drive that's a folder of this PC, over its own share. Taking it away cuts what's open there, too.
#[cfg(windows)]
impl Drive {
    const LETTER: &'static str = "Q:";

    fn new(_: &str) -> Self {
        // Somebody's own Q: can be offline and still be theirs. It has to be free, because the end of the test disconnects it.
        let theirs = Command::new("net")
            .args(["use", Self::LETTER])
            .output()
            .unwrap();
        let free = !theirs.status.success() && !Path::new("Q:\\").exists();
        assert!(free, "Q: is in use here");
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("share")).unwrap();
        let drive = Drive {
            dir,
            at: PathBuf::from("Q:\\"),
        };
        drive.back();
        drive
    }

    fn back(&self) {
        let here = std::path::absolute(self.dir.path().join("share")).unwrap();
        let here = here.to_string_lossy().replacen(':', "$", 1);
        let share = format!(r"\\localhost\{here}");
        let made = Command::new("net")
            .args(["use", Self::LETTER, &share, "/persistent:no"])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    fn gone(&self) {
        let cut = Command::new("net")
            .args(["use", Self::LETTER, "/delete", "/y"])
            .output()
            .unwrap();
        assert!(cut.status.success(), "{cut:?}");
        assert!(!self.at.exists());
    }
}

#[cfg(windows)]
impl Drop for Drive {
    fn drop(&mut self) {
        let _ = Command::new("net")
            .args(["use", Self::LETTER, "/delete", "/y"])
            .output();
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut all: Vec<_> = (std::fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    all.sort();
    all
}

/// A film of so many GB, which takes no room here.
fn film(at: &Path) {
    let file = std::fs::File::create(at).unwrap();
    #[cfg(windows)]
    {
        drop(file);
        let sparse = Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(at)
            .output()
            .unwrap();
        assert!(sparse.status.success(), "{sparse:?}");
        std::fs::OpenOptions::new()
            .write(true)
            .open(at)
            .unwrap()
            .set_len(FILM)
            .unwrap();
    }
    #[cfg(not(windows))]
    file.set_len(FILM).unwrap();
}

#[cfg(not(windows))]
const FILM: u64 = 12 << 30;
#[cfg(windows)]
const FILM: u64 = 5 << 30;

#[test]
#[ignore = "tears a drive away: a disk image on the Mac, Q: on Windows"]
fn a_drive_torn_away() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg"]);
    let drive = Drive::new("40g");
    let bulk = root.join("bulk");
    std::fs::create_dir(&bulk).unwrap();
    film(&bulk.join("film.mp4"));
    (0..400).for_each(|n| {
        std::fs::write(bulk.join(format!("{n:03}.jpg")), vec![7u8; 1 << 20]).unwrap()
    });
    let small: Vec<PathBuf> = (0..400).map(|n| bulk.join(format!("{n:03}.jpg"))).collect();
    let here = root.join("here");
    std::fs::create_dir(&here).unwrap();
    std::fs::create_dir(drive.at.join("there")).unwrap();
    film(&drive.at.join("theirs.mp4"));
    let there = drive.at.join("there");
    let cases: Vec<(&str, Vec<PathBuf>, &Path, bool)> = vec![
        (
            "a film to it, copied",
            vec![bulk.join("film.mp4")],
            &there,
            false,
        ),
        (
            "a film to it, moved",
            vec![bulk.join("film.mp4")],
            &there,
            true,
        ),
        (
            "a film from it, copied",
            vec![drive.at.join("theirs.mp4")],
            &here,
            false,
        ),
        (
            "a film from it, moved",
            vec![drive.at.join("theirs.mp4")],
            &here,
            true,
        ),
        ("400 photos to it, moved", small.clone(), &there, true),
        ("a folder to it, copied", vec![bulk.join("")], &there, false),
        ("a folder to it, moved", vec![bulk.join("")], &there, true),
    ];
    for (what, files, to, moving) in cases {
        let mut core = viewing(&root, "trip", 0);
        core.persist_prefs = false;
        core.native_toast = true;
        core.browse_to(to.to_path_buf());
        settle(&mut core);
        assert!(core.browse_paste(files.clone(), moving), "{what}");
        let end = Instant::now() + Duration::from_secs(30);
        // In the middle of it.
        loop {
            let far = core.quick_sort_queue().meter.how_far().map_or(0, |f| f.0);
            let some = names(to).len() > 20;
            if far > 200 << 20 || some {
                break;
            }
            assert!(Instant::now() < end, "{what}: it never began");
            std::thread::sleep(Duration::from_millis(1));
        }
        let began = Instant::now();
        drive.gone();
        let end = Instant::now() + Duration::from_secs(60);
        while core.batch_running() && Instant::now() < end {
            core.now = Instant::now();
            core.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        eprintln!(
            "{what}: over after {:?}, and it said {said:?}",
            began.elapsed()
        );
        assert!(!core.batch_running(), "{what}: it never ended");
        // Its mount point stays here, as an empty folder. On a Mac it goes with the drive.
        let why = match cfg!(target_os = "macos") && what.contains("from it") {
            true => "It's no longer there.",
            false => "The drive or folder isn't there anymore.",
        };
        assert!(said.is_some_and(|s| s.ends_with(why)), "{what}");
        // The core goes on: another folder is listed, and the one that's gone says so.
        core.browse_refresh();
        settle(&mut core);
        eprintln!(
            "    the list says {:?}, {} rows",
            core.browse_view().trouble,
            rows(&core).len()
        );
        core.browse_to(root.join("trip"));
        settle(&mut core);
        assert_eq!(rows(&core), ["a.jpg", "b.jpg"], "{what}");
        assert!(
            names(&here).is_empty(),
            "{what}: half of it stayed here: {:?}",
            names(&here)
        );
        drive.back();
        // Everything is somewhere, whole.
        eprintln!(
            "    on the drive now: {:?}",
            names(&there)
                .iter()
                .filter(|n| !n.ends_with(".jpg"))
                .collect::<Vec<_>>()
        );
        for n in 0..400 {
            let name = format!("{n:03}.jpg");
            let whole = |p: PathBuf| std::fs::metadata(p).is_ok_and(|m| m.len() == 1 << 20);
            let (old, new) = (bulk.join(&name), there.join(&name));
            assert!(
                whole(old.clone()) || whole(new.clone()),
                "{what}: {name} is lost"
            );
            if !old.exists() {
                std::fs::copy(&new, &old).unwrap();
            }
        }
        let film = |p: PathBuf| std::fs::metadata(p).map(|m| m.len()).ok();
        assert_eq!(film(bulk.join("film.mp4")), Some(FILM), "{what}");
        assert_eq!(film(drive.at.join("theirs.mp4")), Some(FILM), "{what}");
        // The half goes with the next command, now that the drive is back.
        assert!(core.browse_paste(vec![bulk.join("000.jpg")], false));
        while core.batch_running() {
            core.now = Instant::now();
            core.tick();
        }
        let halves = |folder: &Path| {
            names(folder)
                .iter()
                .filter(|n| n.contains(".blaze-"))
                .count()
        };
        assert_eq!((halves(&there), halves(&here)), (0, 0), "{what}");
        std::fs::remove_file(root.join("trip/000.jpg")).unwrap();
        std::fs::remove_dir_all(&there).unwrap();
        std::fs::create_dir(&there).unwrap();
    }
}

/// A heavy film and an hour of sound, in the middle of them. BLAZE_TORN_FILM: an MKV that's much larger than what's read ahead.
#[cfg(feature = "ffvideo")]
#[test]
#[ignore = "tears a disk image away under a film, on the Mac"]
fn a_drive_torn_away_under_a_film() {
    let Some(theirs) = std::env::var_os("BLAZE_TORN_FILM") else {
        return eprintln!("BLAZE_TORN_FILM isn't set");
    };
    let drive = Drive::new("40g");
    let film = drive.at.join("film.mkv");
    std::fs::copy(theirs, &film).unwrap();
    let mut core = test_support::test_core();
    core.native_toast = true;
    core.source = Arc::new(blaze_source::FsSource::new(vec![film]));
    core.displayed_item = Some(0);
    core.toggle_play_pause();
    let began = Instant::now();
    let (mut torn, mut heard, mut state) = (None, None, None);
    while began.elapsed() < Duration::from_secs(25) {
        core.now = Instant::now();
        core.tick();
        core.poll_video();
        let now = core.session_ref().map(|v| v.session.state());
        if state != Some(now) {
            eprintln!("{:?}: {now:?}", began.elapsed());
            state = Some(now);
        }
        if torn.is_none() && began.elapsed() > Duration::from_secs(4) {
            drive.gone();
            torn = Some(Instant::now());
            eprintln!("{:?}: gone", began.elapsed());
        }
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        if said != heard {
            eprintln!("{:?}: {said:?}", began.elapsed());
            heard = said;
            if torn.is_some() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // The mount point stays here, as an empty folder.
    let why = "Can't play this video. It's no longer there.";
    assert_eq!(heard.as_deref(), Some(why));
}

/// A film that's larger than what's free there. It ends, says why, and leaves nothing.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "fills a disk image, on the Mac"]
fn a_drive_thats_full() {
    let (_dir, root) = tree(&["trip/a.jpg"]);
    let drive = Drive::new("1g");
    let (from, there) = (root.join("film.mp4"), drive.at.join("there"));
    film(&from);
    std::fs::create_dir(&there).unwrap();
    for moving in [false, true] {
        let mut core = viewing(&root, "trip", 0);
        core.persist_prefs = false;
        core.native_toast = true;
        core.browse_to(there.clone());
        settle(&mut core);
        assert!(core.browse_paste(vec![from.clone()], moving));
        let end = Instant::now() + Duration::from_secs(30);
        while core.batch_running() && Instant::now() < end {
            core.now = Instant::now();
            core.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        eprintln!("full, moving {moving}: {said:?}");
        assert!(!core.batch_running() && said.unwrap().ends_with("The disk is full."));
        assert!(names(&there).is_empty() && from.metadata().unwrap().len() == FILM);
    }
}
