//! Opening something never waits for another drive (task #322).

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::thread::ThreadId;

use super::test_support::{test_core, DeriveOk};
use super::*;
use crate::archive_open::ArchiveOutcome;
use crate::readers::{drive_with, elsewhere};
use blaze_core::open::{Cursor, Source};

/// Tick until it's so.
fn until(core: &mut AppCore, so: impl Fn(&AppCore) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !so(core) {
        assert!(Instant::now() < end, "it never happened");
        std::thread::sleep(Duration::from_millis(1));
        core.now = Instant::now();
        core.tick();
    }
}

/// The scan that would begin, if there's one.
fn scans(core: &AppCore) -> Option<(&Source, &Cursor)> {
    core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { source, cursor, .. } => Some((source, cursor)),
        _ => None,
    })
}

#[test]
fn an_archive_on_another_drive_is_opened_by_a_worker() {
    let mut core = test_core();
    let away = core.begin_archive_open(elsewhere("a.zip"), None);
    assert!(matches!(away, ArchiveOutcome::Pending), "{away:?}");
    let end = Instant::now() + Duration::from_secs(10);
    let outcome = loop {
        match core.poll_archive_load() {
            ArchiveOutcome::Pending => assert!(Instant::now() < end),
            done => break done,
        }
    };
    assert!(matches!(outcome, ArchiveOutcome::Failed(_)), "{outcome:?}");
    // The computer's own disk is asked right away, as ever.
    let here = std::env::temp_dir().join("there is no such archive.zip");
    let here = core.begin_archive_open(here, None);
    assert!(matches!(here, ArchiveOutcome::Failed(_)), "{here:?}");
}

/// An archive that gives a photo away when it's told to, and remembers who asked.
struct Slow {
    name: &'static str,
    container: PathBuf,
    asked: Arc<Mutex<Vec<ThreadId>>>,
    gate: Mutex<Receiver<()>>,
}

impl ItemSource for Slow {
    fn len(&self) -> usize {
        1
    }
    fn name(&self, _: usize) -> &str {
        self.name
    }
    fn container(&self) -> Option<&Path> {
        Some(&self.container)
    }
    fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
        self.asked.lock().unwrap().push(std::thread::current().id());
        // Not for good, so that a window that waits fails the test instead of holding it up.
        let gate = self.gate.lock().unwrap();
        let _ = gate.recv_timeout(Duration::from_secs(2));
        Ok(include_bytes!("../../tests/fixtures/orient6.jpg").to_vec())
    }
}

/// A core that decodes, and that archive. The photo comes when the sender is dropped.
fn with_a_slow_archive(at: PathBuf) -> (AppCore, Arc<Slow>, Sender<()>) {
    let mut core = test_core();
    let decode: Arc<crate::decode_pool::DecodeFn> =
        Arc::new(|src, item, fit, preview, purpose, stop| {
            crate::engine::decode_item_for(src, item, fit, preview, purpose, stop)
        });
    (core.pool, core.results) = crate::decode_pool::DecodePool::new(1, 1 << 24, decode);
    core.ring = ResidentRing::new(4);
    core.renderer = Some(Box::new(DeriveOk));
    let (go, gate) = channel();
    let slow = Slow {
        name: "photo.jpg",
        container: at,
        asked: Default::default(),
        gate: Mutex::new(gate),
    };
    (core, Arc::new(slow), go)
}

fn opened(source: &Arc<Slow>) -> crate::scan::Resolved {
    crate::scan::Resolved {
        source: source.clone(),
        root: source.container.clone(),
        scan_root: None,
        recursive: false,
        start: 0,
    }
}

/// An archive's first photo used to be read right there, so that it's sure to come: an answer for a window that has got
/// another size since is thrown away.
#[test]
fn an_archives_first_photo_comes_from_a_worker_and_does_come() {
    let (mut core, slow, go) = with_a_slow_archive(elsewhere("photos.zip"));
    core.resize(800, 600, 1.0);
    core.handle(contract::CoreEvent::ArchiveResolved(opened(&slow)));
    until(&mut core, |_| !slow.asked.lock().unwrap().is_empty());
    assert!(!core.target_caught_up());
    // The window finds its size while the photo is on its way.
    core.now = Instant::now();
    core.resize(900, 700, 1.0);
    let settled = Instant::now() + Duration::from_millis(400);
    until(&mut core, |_| Instant::now() > settled);
    assert!(!core.target_caught_up());
    drop(go);
    until(&mut core, |c| c.target_caught_up() && c.current.is_some());
    let me = std::thread::current().id();
    assert!(!slow.asked.lock().unwrap().contains(&me));
}

#[test]
fn an_archive_on_this_computer_shows_its_first_photo_at_once() {
    let here = std::env::temp_dir().join("photos.zip");
    let (mut core, slow, go) = with_a_slow_archive(here);
    drop(go);
    core.handle(contract::CoreEvent::ArchiveResolved(opened(&slow)));
    assert!(core.target_caught_up() && core.current.is_some());
    let me = std::thread::current().id();
    assert!(slow.asked.lock().unwrap().contains(&me));
}

/// All of a film is unpacked for its picture, and the window would stand still meanwhile.
#[test]
fn a_film_or_song_in_an_archive_doesnt_hold_up_the_window() {
    let _on = crate::audio::force(true);
    for name in ["clip.mkv", "song.flac", "photo.jpg"] {
        let here = std::env::temp_dir().join("films.zip");
        let (mut core, slow, _go) = with_a_slow_archive(here);
        core.source = Arc::new(Slow {
            name,
            container: slow.container.clone(),
            asked: Arc::clone(&slow.asked),
            gate: Mutex::new(channel().1),
        });
        assert_eq!(core.shows_at_once(0), name == "photo.jpg", "{name}");
    }
}

/// At launch the window waited for its first photo before it came up.
#[test]
fn a_new_window_doesnt_wait_for_another_drive() {
    let (mut core, slow, go) = with_a_slow_archive(elsewhere("photos.zip"));
    core.source = slow.clone();
    core.playlist = Playlist::new(1, 0);
    let (.., title) = core.initial_image();
    assert!(slow.asked.lock().unwrap().is_empty());
    assert!(
        core.current.is_none(),
        "the shell puts nothing on screen yet"
    );
    assert!(title.contains("photo.jpg"), "{title}");
    drop(go);
}

#[test]
fn a_drop_from_another_drive_is_looked_at_by_a_worker() {
    let mut core = test_core();
    core.native_open = true;
    core.settings.recursive = true;
    assert!(core.open_panel_visible());
    let (_drive, photos) = drive_with(&["Trip/a.jpg"]);
    let photo = photos[0].clone();
    core.open_paths(vec![photo.clone()], None);
    assert!(scans(&core).is_none(), "nobody has looked yet");
    assert!(core.work_pending(), "or the answer would wait, too");
    assert!(!core.open_panel_visible(), "something's on its way");
    until(&mut core, |c| scans(c).is_some());
    let folder = Source::Scan {
        roots: vec![photo.parent().unwrap().to_path_buf()],
        recursive: false,
    };
    assert_eq!(scans(&core), Some((&folder, &Cursor::At(photo))));
    assert!(core.opening.is_none());
}

#[test]
fn a_drop_from_this_computer_opens_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let mut core = test_core();
    core.settings.recursive = true;
    core.open_paths(vec![folder.path().to_path_buf()], None);
    let all = Source::Scan {
        roots: vec![folder.path().to_path_buf()],
        recursive: true,
    };
    assert_eq!(scans(&core), Some((&all, &Cursor::First)));
    core.effects.clear();
    core.open_paths(vec![folder.path().to_path_buf()], Some(false));
    let flat = scans(&core).map(|(s, _)| s.clone());
    assert!(matches!(
        flat,
        Some(Source::Scan {
            recursive: false,
            ..
        })
    ));
    core.effects.clear();
    core.open_paths(vec![PathBuf::new()], None);
    assert!(scans(&core).is_none() && core.opening.is_none());
}

/// Several files are a deck of their own, and a folder that's still being looked through doesn't take their place.
#[test]
fn a_list_from_another_drive_wins_over_a_folder_opened_before() {
    let mut core = test_core();
    let (still_walking, walk) = channel();
    core.arm_dir_scan(1, walk, crate::scan::ScanProgress::new(), "Photos".into());
    let (_drive, list) = drive_with(&["a.jpg", "notes.docx", "b.zip"]);
    core.open_paths(list, None);
    assert!(
        core.dir_scan.is_some(),
        "it goes on until there's an answer"
    );
    until(&mut core, |c| !c.source.is_empty());
    let names: Vec<_> = (0..core.source.len())
        .map(|i| core.source.name(i))
        .collect();
    assert_eq!(names, ["a.jpg", "b.zip"]);
    assert!(core.dir_scan.is_none() && !core.scanning);
    drop(still_walking);
}

/// `--start-at` and its like count for several files as they do for a folder, and only for what the launch opens.
#[test]
fn a_launch_with_a_list_starts_where_it_was_told_to() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg", "f.jpg"];
    let (_drive, photos) = drive_with(&names);
    let trip = photos[0].parent().unwrap().to_path_buf();
    for at in [folder.path().to_path_buf(), trip] {
        let list = |names: [&str; 3]| names.map(|n| at.join(n)).to_vec();
        let mut core = test_core();
        core.launch.start_at = Some(crate::launch::StartAt::Index(2));
        core.open_paths(list(["a.jpg", "b.jpg", "c.jpg"]), None);
        until(&mut core, |c| c.source.len() == 3);
        assert_eq!(core.playlist.current(), Some(1), "{at:?}");
        core.open_paths(list(["d.jpg", "e.jpg", "f.jpg"]), None);
        until(&mut core, |c| c.source.name(0) == "d.jpg");
        assert_eq!(core.playlist.current(), Some(0), "a drop later on");
    }
}

/// `blaze --start-at 2 FolderA`, and later the first photo of FolderB opened from Finder: FolderB's second photo came
/// up. A folder's first batch took the launch's position each time a walk began, also for the same folder walked
/// again.
#[test]
fn a_launch_with_a_folder_starts_where_it_was_told_to_and_only_then() {
    let batch = |folder: &str, start: usize| {
        let folder = PathBuf::from(folder);
        let names = ["a.jpg", "b.jpg", "c.jpg"];
        crate::scan::Resolved {
            source: Arc::new(blaze_source::FsSource::new(
                names.iter().map(|n| folder.join(n)).collect(),
            )),
            root: folder.clone(),
            scan_root: Some(folder),
            recursive: false,
            start,
        }
    };
    for launch in ["start-at", "reverse"] {
        let mut core = test_core();
        match launch {
            "start-at" => core.launch.start_at = Some(crate::launch::StartAt::Index(2)),
            _ => core.launch.reverse = true,
        }
        let told = if launch == "start-at" { 1 } else { 2 };
        // What the launch opens.
        core.scan_bootstrapped = false;
        core.apply_scan_batch(batch("/photos/trip", 0));
        assert_eq!(core.playlist.current(), Some(told), "{launch}");
        // Something opened later, whose walk begins anew: the photo that was asked for.
        core.scan_bootstrapped = false;
        core.apply_scan_batch(batch("/photos/home", 0));
        assert_eq!(core.scan_root.as_deref(), Some(Path::new("/photos/home")));
        assert_eq!(
            core.playlist.current(),
            Some(0),
            "{launch}: a photo opened later"
        );
        // The same folder walked again keeps the photo that's shown.
        core.scan_bootstrapped = false;
        core.apply_scan_batch(batch("/photos/home", 2));
        assert_eq!(core.playlist.current(), Some(2), "{launch}: walked again");
    }
}

/// A drive that answers when it's told to.
fn asked(core: &mut AppCore) -> Sender<crate::opening::Found> {
    let (tell, answer) = channel();
    let look = move || answer.recv().expect("somebody tells");
    core.ask_what_is_there("Trip".into(), look);
    tell
}

fn found(answer: crate::opening::Answer) -> crate::opening::Found {
    crate::opening::Found {
        answer,
        missing: 0,
        of: 1,
    }
}

fn a_folder() -> crate::opening::Found {
    found(crate::opening::Answer::Plan(blaze_core::open::OpenPlan {
        source: Source::Scan {
            roots: vec![elsewhere("Trip")],
            recursive: false,
        },
        cursor: Cursor::First,
    }))
}

#[test]
fn the_pill_says_what_is_being_opened_and_cancel_ends_it() {
    let mut core = test_core();
    core.native_open = true;
    core.now = Instant::now();
    let tell = asked(&mut core);
    let status = core.scan_status().expect("something's being opened");
    assert!(status.opening && !status.slow, "not for a moment's wait");
    core.now += crate::dir_scan::SCAN_DIALOG_DELAY;
    let status = core.scan_status().unwrap();
    assert_eq!((status.name.as_str(), status.slow), ("Trip", true));
    core.dispatch_action(crate::action::Action::CancelScan);
    assert!(core.scan_status().is_none() && !core.work_pending());
    assert!(core.open_panel_visible(), "the buttons are back");
    let _ = tell.send(a_folder());
    core.tick();
    assert!(scans(&core).is_none(), "nobody wants it any more");
}

#[test]
fn whatever_is_opened_last_wins() {
    let folder = tempfile::tempdir().unwrap();
    let mut core = test_core();
    let first = asked(&mut core);
    let second = asked(&mut core);
    let _ = first.send(a_folder());
    core.tick();
    assert!(scans(&core).is_none(), "the second one took its place");
    core.open_dir(folder.path().to_path_buf());
    assert!(core.opening.is_none());
    core.effects.clear();
    let _ = second.send(a_folder());
    core.tick();
    assert!(scans(&core).is_none());
}

/// The shell starts the scan after the tick. An app that sleeps from then on never hears of its photos.
#[test]
fn the_app_stays_awake_for_what_the_answer_starts() {
    let archive = crate::opening::Answer::Plan(blaze_core::open::OpenPlan {
        source: Source::Archive(elsewhere("a.zip")),
        cursor: Cursor::First,
    });
    for answer in [a_folder(), found(archive)] {
        let mut core = test_core();
        core.now = Instant::now();
        core.tick();
        let wakes = |core: &AppCore| {
            let wake = core.effects.iter().rev().find_map(|e| match e {
                contract::CoreEffect::SetWake(at) => Some(*at),
                _ => None,
            });
            wake.expect("each tick says").is_some()
        };
        assert!(!wakes(&core), "there's nothing to do");
        let tell = asked(&mut core);
        let _ = tell.send(answer);
        until(&mut core, |c| c.opening.is_none());
        assert!(wakes(&core));
    }
}

/// Next Folder is still looking when something is dropped. What it finds comes too late then.
#[test]
fn an_older_search_for_the_next_folder_gives_way() {
    use crate::folder_tree::{tree_io_for_tests, TreeIoResult};
    let mut core = test_core();
    let (_found, search) = channel();
    core.tree_io = Some(tree_io_for_tests(search));
    let _tell = asked(&mut core);
    assert!(core.tree_io.is_none());
    // What the sidebar is reading goes on.
    let (_read, reading) = channel::<TreeIoResult>();
    let mut tree = tree_io_for_tests(reading);
    tree.full_sig = Some("the folder on screen".into());
    core.tree_io = Some(tree);
    let _tell = asked(&mut core);
    assert!(core.tree_io.is_some());
}

/// A folder of the archive that's open, picked while a drive is still being asked about something else.
#[test]
fn a_folder_picked_in_the_archive_wins_too() {
    let mut core = test_core();
    let names = ["a/1.jpg", "b/2.jpg"].map(String::from).to_vec();
    let archive = super::test_support::FakeArchive {
        names,
        container: PathBuf::from("/p/a.zip"),
    };
    core.handle(contract::CoreEvent::ArchiveResolved(
        crate::scan::Resolved {
            source: Arc::new(archive),
            root: PathBuf::from("/p/a.zip"),
            scan_root: None,
            recursive: false,
            start: 0,
        },
    ));
    let _tell = asked(&mut core);
    core.rescope_archive("b".into());
    assert_eq!(core.source.len(), 1);
    assert!(core.opening.is_none());
}

/// The same goes for a slow archive that was opened before.
#[test]
fn a_list_wins_over_an_archive_opened_before() {
    let mut core = test_core();
    let (_worker, result) = channel();
    let progress = blaze_source::OpenProgress::new();
    core.arm_archive_open(1, result, progress.clone(), elsewhere("a.7z"), None);
    core.open_paths(["a.jpg", "b.jpg"].map(PathBuf::from).to_vec(), None);
    assert_eq!(core.source.len(), 2);
    assert!(progress.is_cancelled() && core.archive_load.is_none());
    assert!(core.bg.active().is_none());
}

/// Its thread is gone without an answer.
#[test]
fn an_answer_that_never_comes_leaves_nothing_behind() {
    let mut core = test_core();
    drop(asked(&mut core));
    until(&mut core, |c| c.opening.is_none());
    assert!(!core.work_pending() && scans(&core).is_none());
}

/// The drive gave up, or the files are gone. What was open stays, and somebody who waited so long hears why.
#[test]
fn what_isnt_there_takes_nothings_place() {
    let gone = ["a.jpg", "b.jpg", "c.zip"].map(elsewhere).to_vec();
    let said = |core: &AppCore| core.toast_native.as_ref().map(|t| t.message.clone());
    let end = |core: &mut AppCore| until(core, |c| c.opening.is_none());
    let mut core = test_core();
    (core.native_toast, core.native_open) = (true, true);
    core.open_paths(gone[..1].to_vec(), None);
    end(&mut core);
    let one = "Couldn't find \u{201c}a.jpg\u{201d}";
    assert_eq!(said(&core).as_deref(), Some(one));
    assert!(scans(&core).is_none() && core.open_panel_visible());
    // Several, with something open.
    let (_drive, open) = drive_with(&["x.jpg", "y.jpg"]);
    core.open_paths(open.clone(), None);
    until(&mut core, |c| c.source.len() == 2);
    core.toast_native = None;
    core.open_paths(gone.clone(), None);
    end(&mut core);
    assert_eq!(core.source.name(0), "x.jpg");
    let none = "Couldn't find any of the 3 files";
    assert_eq!(said(&core).as_deref(), Some(none));
    // Many: the number has its comma.
    let many: Vec<PathBuf> = (0..1_200)
        .map(|i| gone[0].with_file_name(format!("m{i}.jpg")))
        .collect();
    core.toast_native = None;
    core.open_paths(many.clone(), None);
    end(&mut core);
    let none = "Couldn't find any of the 1,200 files";
    assert_eq!(said(&core).as_deref(), Some(none));
    core.toast_native = None;
    core.open_paths([many, open.clone()].concat(), None);
    until(&mut core, |c| {
        said(c).as_deref() == Some("Couldn't find 1,200 of the 1,202 files")
    });
    core.toast_native = None;
    // Some of them are there.
    let some = [gone.clone(), open.clone()].concat();
    core.open_paths(some, None);
    until(&mut core, |c| {
        said(c).as_deref() == Some("Couldn't find 3 of the 5 files")
    });
    let names: Vec<_> = (0..core.source.len())
        .map(|i| core.source.name(i))
        .collect();
    assert_eq!(names, ["x.jpg", "y.jpg"]);
    // One is left of two. Only that one opens, since nobody chose the rest of its folder.
    core.toast_native = None;
    core.open_paths(vec![gone[0].clone(), open[1].clone()], None);
    until(&mut core, |c| {
        said(c).as_deref() == Some("Couldn't find 1 of the 2 files")
    });
    assert!(scans(&core).is_none());
    assert_eq!((core.source.len(), core.source.name(0)), (1, "y.jpg"));
}
