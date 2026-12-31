use super::super::batch::tests::{rig, Rig};
use super::*;

const ABCDE: [&str; 5] = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"];

/// Delete this one, by itself, and go on.
fn throw_away(r: &mut Rig, name: &str) {
    let index = r.deck().iter().position(|n| n == name).unwrap();
    let path = r.core.source.path(index).unwrap().to_path_buf();
    r.core.delete_photo(index, &path, false, None);
    r.settle();
    r.core.flush_pending_delete();
    r.shown();
}

/// The question that's up: its first line, and the rest.
fn asked(r: &mut Rig) -> Option<(String, String)> {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while r.core.trashed_busy() {
        assert!(std::time::Instant::now() < end, "it never came back");
        r.core.tick_trashed();
        std::thread::sleep(Duration::from_millis(1));
    }
    r.core.effects.drain(..).find_map(|e| match e {
        contract::CoreEffect::ShowDeleteTrashed { title, text } => Some((title, text)),
        _ => None,
    })
}

fn ask(r: &mut Rig) -> Option<(String, String)> {
    r.core.effects.clear();
    r.core.dispatch_action(Action::DeleteTrashed);
    asked(r)
}

fn answer(r: &mut Rig, yes: bool) {
    r.core.dialog_open = false;
    r.core.handle(contract::CoreEvent::DialogResolved(
        contract::DialogResult::ConfirmAnswered(yes),
    ));
    r.settle();
}

fn bin(r: &Rig) -> Vec<String> {
    r.files("photos/.test-trash")
}

/// Somebody sorts out, undoes one, and gets rid of the rest. What another program has thrown away stays, and so does whatever is thrown away while the question is up.
#[test]
fn only_what_was_thrown_away_here_goes() {
    let mut r = rig("discards", &ABCDE);
    let said = |r: &Rig| r.core.delete_trashed_words();
    assert_eq!((said(&r), ask(&mut r)), (None, None));
    throw_away(&mut r, "a.jpg");
    std::fs::write(r.dir.0.join("photos/.test-trash/other app.txt"), "keep").unwrap();
    r.select(&["b.jpg", "c.jpg"]);
    r.trash_checked();
    r.settle();
    assert_eq!(
        said(&r).as_deref(),
        Some("Permanently Delete 3 Trashed Items…")
    );
    r.core.undo();
    r.settle();
    assert_eq!(
        said(&r).as_deref(),
        Some("Permanently Delete 1 Trashed Item…")
    );
    throw_away(&mut r, "d.jpg");
    let (title, text) = ask(&mut r).unwrap();
    assert_eq!(title, "Permanently delete 2 items?");
    // Each system's own word for it.
    let bin_word = if cfg!(windows) {
        "Recycle Bin"
    } else {
        "Trash"
    };
    assert!(
        text.starts_with(&format!(
            "You moved these items to the {bin_word} in Blaze Viewer during this session. They total "
        )),
        "{text}"
    );
    assert!(
        text.ends_with(&format!(
            "Other items in the {bin_word} will be left alone. You can’t undo this action."
        )),
        "{text}"
    );
    // Cancel leaves it all as it is.
    answer(&mut r, false);
    assert_eq!(bin(&r), ["a.jpg", "d.jpg", "other app.txt"]);
    assert_eq!(r.undo_title().as_deref(), Some("Undo Delete d.jpg"));

    ask(&mut r).unwrap();
    r.core.dialog_open = false;
    throw_away(&mut r, "e.jpg"); // it isn't in the question
    answer(&mut r, true);
    assert_eq!(r.said(), "2 items permanently deleted");
    assert_eq!(bin(&r), ["e.jpg", "other app.txt"]);
    assert_eq!(
        said(&r).as_deref(),
        Some("Permanently Delete 1 Trashed Item…")
    );
    // Undo is left with what can still come back.
    assert_eq!(r.undo_title().as_deref(), Some("Undo Delete e.jpg"));
    r.core.undo();
    r.settle();
    assert_eq!((said(&r), r.undo_title()), (None, None));
    assert_eq!(r.files("photos"), ["b.jpg", "c.jpg", "e.jpg"]);
}

/// Another file has its name, size and date in the Trash by now, or it's been edited there, taken out and put back in, or is a link. None of them goes.
#[test]
fn an_entry_that_isnt_the_same_stays() {
    type Change = (&'static str, fn(&Path));
    let changes: [Change; 5] = [
        ("another file, just as large and old", |at| {
            let old = crate::file_stamp::FileStamp::of(at).unwrap();
            std::fs::rename(at, at.with_file_name("kept")).unwrap();
            std::fs::copy(at.with_file_name("kept"), at).unwrap();
            old.give_time_to(at);
        }),
        ("edited", |at| {
            std::fs::write(at, "somebody works on it").unwrap()
        }),
        ("taken out and put back in", |at| {
            let out = at.ancestors().nth(3).unwrap().join("out");
            std::fs::rename(at, &out).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            // On Windows and Linux a restore takes the info file with it, and deleting again makes a new one.
            #[cfg(windows)]
            let info = crate::bin_entry::info_path(at);
            #[cfg(target_os = "linux")]
            let info = Some(
                at.ancestors()
                    .nth(2)
                    .unwrap()
                    .join(".test-info/a.jpg.trashinfo"),
            );
            #[cfg(not(target_os = "macos"))]
            let info = info.map(|i| (std::fs::read(&i).unwrap(), i));
            #[cfg(not(target_os = "macos"))]
            if let Some((_, i)) = &info {
                std::fs::remove_file(i).unwrap();
            }
            std::fs::rename(&out, at).unwrap();
            #[cfg(not(target_os = "macos"))]
            if let Some((bytes, i)) = info {
                std::fs::write(i, bytes).unwrap();
            }
        }),
        ("a link to somebody's file", |at| {
            let kept = at.with_file_name("kept");
            std::fs::rename(at, &kept).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&kept, at).unwrap();
            // Only an administrator may make a link to a file on Windows. A junction, to the folder it's in, anybody can.
            #[cfg(windows)]
            {
                // cmd takes a forward slash for a switch.
                let at: std::path::PathBuf = at.components().collect();
                let made = std::process::Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(&at)
                    .arg(at.parent().unwrap())
                    .output()
                    .unwrap();
                assert!(made.status.success(), "{made:?}");
            }
        }),
        ("gone", |at| std::fs::remove_file(at).unwrap()),
    ];
    // Before the question, and after it.
    for ((what, change), late) in changes.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        let mut r = rig("others", &ABCDE);
        throw_away(&mut r, "a.jpg");
        throw_away(&mut r, "b.jpg");
        let at = r.dir.0.join("photos/.test-trash/a.jpg");
        if !late {
            change(&at);
            let (title, text) = ask(&mut r).unwrap();
            assert_eq!(title, "Permanently delete “b.jpg”?", "{what}");
            let says = match what {
                "gone" => "One more isn’t in the Trash anymore.",
                _ => "One more has changed since then, so it stays.",
            }
            .replace("Trash", crate::trashed::TRASH);
            assert!(text.contains(&says), "{what}: {text}");
            answer(&mut r, false);
        } else {
            ask(&mut r).unwrap();
            change(&at);
            let before = bin(&r);
            answer(&mut r, true);
            let why = match what {
                "gone" => "isn’t in the Trash anymore",
                _ => "changed since, so it was left alone",
            };
            let says = format!("1 item permanently deleted. 1 {why}")
                .replace("Trash", crate::trashed::TRASH);
            assert_eq!(r.said(), says, "{what}");
            let left: Vec<_> = before.into_iter().filter(|n| n != "b.jpg").collect();
            assert_eq!(
                bin(&r),
                left,
                "{what}: nothing else is touched, or has a strange name"
            );
            assert_eq!(r.core.delete_trashed_words(), None, "{what}");
        }
    }
}

/// Another program has taken it out, and has thrown away another photo of that name. Undo doesn't put a stranger into the folder, whatever it's called, and an
/// edited one is still the same.
#[test]
#[cfg(unix)]
fn undo_brings_back_the_very_one_or_none() {
    for stranger in [false, true] {
        let mut r = rig("stranger", &ABCDE);
        throw_away(&mut r, "a.jpg");
        let at = r.dir.0.join("photos/.test-trash/a.jpg");
        if stranger {
            std::fs::rename(&at, r.dir.0.join("taken out.jpg")).unwrap();
        }
        std::fs::write(&at, "somebody's").unwrap();
        r.core.undo();
        r.settle();
        let back = r.files("photos").contains(&"a.jpg".to_string());
        assert_eq!((back, at.exists()), (!stranger, stranger), "{}", r.said());
        if stranger {
            assert!(
                r.said().ends_with(crate::quick_sort::NOT_IN_TRASH),
                "{}",
                r.said()
            );
        }
    }
}

/// macOS notes this and that about what's in the Trash, within seconds (tried with the real one, 2026-12-30). It's still the same.
#[test]
#[cfg(target_os = "macos")]
fn what_the_system_notes_about_it_changes_nothing() {
    let mut r = rig("notes", &ABCDE);
    throw_away(&mut r, "a.jpg");
    let at = r.dir.0.join("photos/.test-trash/a.jpg");
    std::thread::sleep(Duration::from_millis(5));
    let note = std::process::Command::new("xattr")
        .args(["-w", "app.blazeviewer.test", "noted"])
        .arg(&at)
        .status();
    assert!(note.unwrap().success());
    std::fs::rename(&at, at.with_file_name("x")).unwrap();
    std::fs::rename(at.with_file_name("x"), &at).unwrap();
    ask(&mut r).unwrap();
    answer(&mut r, true);
    assert_eq!((r.said(), bin(&r).len()), ("1 item permanently deleted", 0));
}

/// A whole folder goes only if it's as it was, and Undo of a copy, or the first folder of a move to another drive, are never on the list.
#[test]
fn folders_go_as_they_were_and_nothing_that_blaze_tidies_up() {
    use crate::app_core_impl::browse_put::Put;
    for touched in [false, true] {
        let mut r = rig("folder_discards", &ABCDE);
        let photos = r.dir.0.join("photos");
        let trip = photos.join("trip/in");
        std::fs::create_dir_all(&trip).unwrap();
        std::fs::write(trip.join("x.jpg"), "0123456789").unwrap();
        // A copy that's taken back goes to the Trash by itself.
        r.core
            .browse_put(vec![photos.join("e.jpg")], &trip, Put::Copy);
        r.settle();
        r.core.undo();
        r.settle();
        assert_eq!(
            r.core.delete_trashed_words(),
            None,
            "nobody has thrown that away"
        );
        r.core.trash_all(Vec::new(), vec![photos.join("trip")]);
        r.settle();
        assert!(asked(&mut r).is_none());
        assert!(r.core.delete_trashed_words().is_some());
        let there = photos.join(".test-trash/trip");
        assert!(there.is_dir());
        if touched {
            std::fs::write(there.join("in/new.txt"), "somebody's").unwrap();
            assert_eq!(ask(&mut r), None);
            let why = "Nothing was deleted. 1 changed since, so it was left alone";
            assert_eq!(r.said(), why);
            assert!(there.join("in/new.txt").is_file());
            continue;
        }
        // Finder leaves this in every folder that somebody has looked into.
        std::fs::write(there.join(".DS_Store"), "Finder was here").unwrap();
        let (title, text) = ask(&mut r).unwrap();
        assert_eq!(title, "Permanently delete “trip”?");
        assert!(text.contains("Its size is 10 bytes."), "{text}");
        answer(&mut r, true);
        assert!(!there.exists() && r.undo_title().is_none(), "{}", r.said());
    }
}

/// A Live Photo is one thing with two files. If one of them has changed, both stay.
#[test]
fn a_live_photo_goes_with_its_movie_or_stays() {
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    for touched in [false, true] {
        let mut r = rig("live_discards", &["a.jpg", "b.jpg"]);
        let photos = r.dir.0.join("photos");
        std::fs::write(photos.join("a.jpg"), &still).unwrap();
        std::fs::write(photos.join("a.mov"), &movie).unwrap();
        throw_away(&mut r, "a.jpg");
        assert_eq!(bin(&r), ["a.jpg", "a.mov"]);
        assert_eq!(
            r.core.delete_trashed_words().as_deref(),
            Some("Permanently Delete 1 Trashed Item…")
        );
        ask(&mut r).unwrap();
        if touched {
            std::fs::write(photos.join(".test-trash/a.mov"), "somebody works on it").unwrap();
        }
        answer(&mut r, true);
        assert_eq!(bin(&r).len(), if touched { 2 } else { 0 }, "{}", r.said());
        assert_eq!(r.undo_title().is_some(), touched);
    }
}

/// Several were deleted by one command, and one of them can't go: Undo brings back that one.
#[test]
fn undo_keeps_what_stayed() {
    let mut r = rig("partly", &ABCDE);
    r.select(&["a.jpg", "b.jpg", "c.jpg"]);
    r.trash_checked();
    r.settle();
    ask(&mut r).unwrap();
    std::fs::write(r.dir.0.join("photos/.test-trash/b.jpg"), "edited there").unwrap();
    answer(&mut r, true);
    assert_eq!(
        r.said(),
        "2 items permanently deleted. 1 changed since, so it was left alone"
    );
    assert_eq!(r.undo_title().as_deref(), Some("Undo Delete 1 Photo"));
    r.core.undo();
    r.settle();
    assert_eq!(r.files("photos"), ["b.jpg", "d.jpg", "e.jpg"]);
}

/// What's in the Trash under the name that the system has said has to be what was in the folder a moment before.
#[test]
fn only_the_very_one_is_noted() {
    let r = rig("the_very_one", &["a.jpg", "b.jpg"]);
    let photos = r.dir.0.join("photos");
    let stamp = |name: &str| crate::file_stamp::FileStamp::of(&photos.join(name));
    let (a, b) = (stamp("a.jpg"), stamp("b.jpg"));
    let handle = crate::delete::test_trash(&photos.join("a.jpg"))
        .unwrap()
        .unwrap();
    assert!(crate::delete::note(&handle, a).is_some());
    for other in [b, None] {
        assert!(crate::delete::note(&handle, other).is_none());
    }
}

/// The question has a list of all of them, with what went first at the top, and no longer than it's on screen.
#[test]
fn the_question_lists_them_all() {
    let mut r = rig("lines", &ABCDE);
    for name in ["c.jpg", "a.jpg", "b.jpg"] {
        throw_away(&mut r, name);
    }
    assert!(r.core.trashed.lines().is_empty());
    ask(&mut r).unwrap();
    let lines = r.core.trashed.lines();
    let names: Vec<_> = lines.iter().map(|l| (&*l.name, &*l.folder)).collect();
    assert_eq!(
        names,
        [
            ("c.jpg", "photos"),
            ("a.jpg", "photos"),
            ("b.jpg", "photos")
        ]
    );
    assert!(lines.is_sorted_by_key(|l| l.when) && lines.iter().all(|l| l.size.ends_with("bytes")));
    answer(&mut r, false);
    assert!(r.core.trashed.lines().is_empty());
    r.core.undo();
    r.settle();
    r.core.undo();
    r.settle();
    ask(&mut r).unwrap();
    assert!(
        r.core.trashed.lines().is_empty(),
        "the question names a single one"
    );
}

/// Something in a folder is locked. None of it goes, it stays on the list, and once nothing is locked any more it does.
#[test]
#[cfg(target_os = "macos")]
fn a_folder_with_something_locked_in_it_stays_whole() {
    use std::os::unix::fs::PermissionsExt;
    let flags = |flag: &str, at: &Path| {
        let done = std::process::Command::new("chflags")
            .arg(flag)
            .arg(at)
            .status();
        assert!(done.unwrap().success());
    };
    for closed in [false, true] {
        let mut r = rig("locked", &ABCDE);
        let photos = r.dir.0.join("photos");
        std::fs::create_dir_all(photos.join("trip/in")).unwrap();
        for name in ["1.jpg", "in/2.jpg", "in/3.jpg", "9.jpg"] {
            std::fs::write(photos.join("trip").join(name), name).unwrap();
        }
        r.core.trash_all(Vec::new(), vec![photos.join("trip")]);
        r.settle();
        assert!(asked(&mut r).is_none());
        let there = photos.join(".test-trash/trip");
        let mode =
            |m| std::fs::set_permissions(there.join("in"), PermissionsExt::from_mode(m)).unwrap();
        let lock = |on: bool| match closed {
            true => mode(if on { 0o555 } else { 0o755 }),
            false => flags(if on { "uchg" } else { "nouchg" }, &there.join("in/2.jpg")),
        };
        let whole = || {
            ["1.jpg", "in/2.jpg", "in/3.jpg", "9.jpg"]
                .iter()
                .all(|n| there.join(n).is_file())
        };
        lock(true);
        assert_eq!(ask(&mut r), None);
        assert_eq!(
            r.said(),
            "Nothing was deleted. 1 is locked, or has something locked in it"
        );
        lock(false);
        ask(&mut r).unwrap();
        lock(true); // while the question is up
        answer(&mut r, true);
        let still = (
            whole(),
            r.core.delete_trashed_words().is_some(),
            r.undo_title().is_some(),
        );
        lock(false);
        assert_eq!(still, (true, true, true), "{}", r.said());
        ask(&mut r).unwrap();
        answer(&mut r, true);
        assert!(!there.exists(), "{}", r.said());
    }
}

/// On a drive that doesn't tell its files apart, as a memory card, nothing gets on the list. Whoever has just thrown something away there hears why.
#[test]
fn a_drive_that_doesnt_tell_files_apart_is_named() {
    let mut r = rig("unsure", &ABCDE);
    let key = |n: &str| Some(Key(n.into()));
    r.core
        .note_discard(Path::new("/card/a.jpg"), Vec::new(), key("a"));
    assert_eq!((r.core.delete_trashed_words(), ask(&mut r)), (None, None));
    assert!(
        r.said()
            .starts_with("Blaze can’t safely delete from that drive’s "),
        "{}",
        r.said()
    );
    throw_away(&mut r, "b.jpg");
    let (_, text) = ask(&mut r).unwrap();
    assert!(
        text.contains("One more is on a drive where Blaze can’t do this safely, so it stays."),
        "{text}"
    );
    answer(&mut r, false);
    r.core.trashed.forget(&key("a").unwrap()); // undone
    assert!(!ask(&mut r).unwrap().1.contains("One more"));
}

fn questions(core: &AppCore) -> Vec<String> {
    let all = core.effects.iter().filter_map(|e| match e {
        contract::CoreEffect::ShowDeleteConfirm { name, .. } => Some(name.clone()),
        contract::CoreEffect::ShowDeleteTrashed { .. } => Some("trashed".to_string()),
        _ => None,
    });
    all.collect()
}

/// Answer, a few ticks after the workers have had time.
fn ticks(core: &mut AppCore) {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(10));
        core.handle(contract::CoreEvent::Tick(std::time::Instant::now()));
    }
}

/// Delete on the photo, and then on a row of the list, on a share without a Trash that answers to both at once. Two questions came up, and the Yes to the first one on screen deleted the
/// second one's file for good (a review, 2026-12-31).
#[test]
fn two_refusals_ask_one_question() {
    let mut r = rig("two_refusals", &["stuck a.jpg", "stuck b.jpg", "c.jpg"]);
    let photos = r.dir.0.join("photos");
    r.core.effects.clear();
    r.core.dispatch_action(Action::Delete);
    r.core.trash_files(vec![photos.join("stuck b.jpg")]);
    ticks(&mut r.core);
    let asked = questions(&r.core);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(r.core.dialog_open);
    // It names the one that goes.
    r.core.dialog_open = false;
    answer(&mut r, true);
    let left = r.files("photos");
    assert!(
        !left.contains(&asked[0]) && left.len() == 2,
        "{asked:?} {left:?}"
    );
}

/// The same with "Permanently Delete Trashed Items" and "Delete Immediately".
#[test]
fn the_photo_and_the_trashed_ones_arent_asked_about_at_once() {
    let mut r = rig("photo_and_trashed", &ABCDE);
    throw_away(&mut r, "a.jpg");
    r.core.effects.clear();
    crate::file_stamp::late::hold();
    r.core.dispatch_action(Action::DeleteTrashed);
    r.core.dispatch_action(Action::DeletePermanent);
    crate::file_stamp::late::let_go();
    ticks(&mut r.core);
    let asked = questions(&r.core);
    assert_eq!(asked.len(), 1, "{asked:?}");
    let (photos, trashed) = (r.files("photos").len(), bin(&r).len());
    r.core.dialog_open = false;
    answer(&mut r, true);
    let (photo, item) = (photos - r.files("photos").len(), trashed - bin(&r).len());
    let is = if asked[0] == "trashed" {
        (0, 1)
    } else {
        (1, 0)
    };
    assert_eq!((photo, item), is, "{asked:?}");
}

/// A photo is refused while another question is up. It stays, and that's said.
#[test]
fn a_refusal_behind_a_question_is_said() {
    let mut r = rig("behind", &["stuck a.jpg", "b.jpg"]);
    r.core.toast_native = None;
    r.core.dispatch_action(Action::Delete);
    r.core.dialog_open = true;
    ticks(&mut r.core);
    assert!(r.said().contains("Nothing was deleted"), "{}", r.said());
    // And the menu's command doesn't take that question's place.
    r.core.effects.clear();
    r.core.dispatch_action(Action::DeletePermanent);
    ticks(&mut r.core);
    assert!(questions(&r.core).is_empty());
}

/// Undo, and somebody has made a new file of that name. It says why, and works once that one is gone.
#[test]
fn undo_waits_for_the_name() {
    let mut r = rig("undo_taken", &["a.jpg", "b.jpg"]);
    let at = r.dir.0.join("photos/a.jpg");
    let was = std::fs::read(&at).unwrap();
    throw_away(&mut r, "a.jpg");
    std::fs::write(&at, "somebody's new one").unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(std::fs::read_to_string(&at).unwrap(), "somebody's new one");
    let said = r.said().to_string();
    assert!(
        said.contains("another one of that name") && said.contains("still in the"),
        "{said}"
    );
    std::fs::remove_file(&at).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(std::fs::read(&at).unwrap(), was);
}

/// The same with a folder: the new one stays as it is, and Undo isn't used up (Armin, 2026-12-31).
#[test]
fn undo_waits_for_a_folders_name() {
    let mut r = rig("undo_folder_taken", &ABCDE);
    let trip = r.dir.0.join("photos/trip");
    std::fs::create_dir(&trip).unwrap();
    std::fs::write(trip.join("x.jpg"), "x").unwrap();
    r.core.trash_all(Vec::new(), vec![trip.clone()]);
    r.settle();
    assert!(!trip.exists());
    std::fs::create_dir(&trip).unwrap();
    std::fs::write(trip.join("new.jpg"), "new").unwrap();
    r.core.undo();
    r.settle();
    assert!(trip.join("new.jpg").is_file() && !trip.join("x.jpg").exists());
    let said = r.said().to_string();
    assert!(
        said.contains("trip") && said.contains("another one of that name"),
        "{said}"
    );
    std::fs::remove_dir_all(&trip).unwrap();
    r.core.undo();
    r.settle();
    assert_eq!(std::fs::read_to_string(trip.join("x.jpg")).unwrap(), "x");
}

/// The movie of a Live Photo couldn't go, and the photo had gone already.
#[test]
fn half_isnt_nothing() {
    let said = crate::trashed::done(0, &[Stays::Partly]);
    assert_eq!(said, "1 couldn’t be deleted completely");
    let said = crate::trashed::done(0, &[Stays::Locked]);
    assert!(
        said.starts_with("Nothing was deleted. 1 is locked"),
        "{said}"
    );
    let said = crate::trashed::done(2, &[Stays::Partly]);
    assert!(
        said.starts_with("2 items permanently deleted. 1 couldn’t"),
        "{said}"
    );
}

/// A drive that's mounted in a folder isn't the folder's, and nobody has thrown it away.
#[cfg(target_os = "macos")]
#[test]
fn a_folder_with_another_drive_in_it_isnt_known() {
    let dir = tempfile::tempdir().unwrap();
    let (trip, image) = (dir.path().join("trip"), dir.path().join("card.dmg"));
    std::fs::create_dir_all(trip.join("card")).unwrap();
    std::fs::write(trip.join("a.jpg"), "a").unwrap();
    let never = std::sync::atomic::AtomicBool::new(false);
    let known = || crate::folder_contents::Contents::of(&trip, &never).is_known();
    assert!(known());
    let run = |args: &[&str]| {
        let done = std::process::Command::new("hdiutil")
            .args(args)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    let (image, at) = (image.to_str().unwrap(), trip.join("card"));
    let at = at.to_str().unwrap();
    run(&[
        "create", "-quiet", "-size", "16m", "-fs", "HFS+", "-volname", "CARD", image,
    ]);
    run(&["attach", "-quiet", "-nobrowse", "-mountpoint", at, image]);
    let mounted = known();
    run(&["detach", "-quiet", "-force", at]);
    assert!(!mounted);
    assert!(known());
}
