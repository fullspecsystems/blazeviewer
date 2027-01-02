use super::*;
use crate::app_core_impl::test_support::test_core;
use crate::rename_many::Duplicates;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A folder with these files, open in the viewer.
struct Trip(PathBuf);

impl Trip {
    fn new(names: &[&str]) -> (Trip, AppCore) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let trip =
            Trip(std::env::temp_dir().join(format!("blaze-many-{}-{n}", std::process::id())));
        std::fs::create_dir_all(&trip.0).unwrap();
        for name in names {
            std::fs::create_dir_all(trip.0.join(name).parent().unwrap()).unwrap();
            std::fs::write(trip.0.join(name), name).unwrap();
        }
        let core = trip.core(names);
        (trip, core)
    }

    fn core(&self, names: &[&str]) -> AppCore {
        let mut core = test_core();
        core.rename_many.has_dialog = true;
        core.native_toast = true;
        let deck = Arc::new(FsSource::new(self.at(names)));
        core.install_playlist(deck, self.0.clone(), Some(self.0.clone()), false, 0, false);
        core
    }

    fn at(&self, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| self.0.join(n)).collect()
    }

    /// What's there: each name, and the one it had at first.
    fn now(&self) -> Vec<String> {
        fn go(root: &Path, at: &Path, all: &mut Vec<String>) {
            for entry in std::fs::read_dir(at).unwrap().flatten().map(|e| e.path()) {
                let name = entry
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                match entry.is_dir() {
                    true => {
                        all.push(name + "/");
                        go(root, &entry, all);
                    }
                    false => all.push(format!(
                        "{name}={}",
                        std::fs::read_to_string(&entry).unwrap()
                    )),
                }
            }
        }
        let mut all = Vec::new();
        go(&self.0, &self.0, &mut all);
        all.sort();
        all
    }
}

impl Drop for Trip {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn until(core: &mut AppCore, what: &str, mut done: impl FnMut(&mut AppCore) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(core) {
        assert!(Instant::now() < end, "waiting for {what}");
        core.now = Instant::now();
        core.poll_renaming();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn finish(core: &mut AppCore) {
    until(core, "the end", |c| !c.batch_running());
}

fn regex(find: &str, with: &str) -> Way {
    Way::Replace {
        find: find.into(),
        with: with.into(),
        regex: true,
        capitals: true,
    }
}

/// As somebody does it: open the dialog, type, look, and press the button.
fn rename(core: &mut AppCore, files: Vec<PathBuf>, folders: Vec<PathBuf>, way: Way) {
    core.rename_many(files, folders);
    core.rename_ask(way, Duplicates::Number);
    until(core, "the plan", |c| c.rename_can_go());
    core.rename_go();
    assert!(core.rename_plan().is_none(), "the dialog goes at once");
}

fn deck(core: &AppCore) -> Vec<String> {
    let name = |i| crate::engine::file_name_of(core.source.name(i));
    (0..core.source.len()).map(name).collect()
}

fn toast(core: &AppCore) -> String {
    core.toast_native
        .as_ref()
        .map(|t| t.message.clone())
        .unwrap_or_default()
}

#[test]
fn many_files_get_new_names_and_undo_brings_the_old_ones_back() {
    let (trip, mut core) = Trip::new(&["a.jpg", "a.xmp", "b.jpg", "c.jpg"]);
    let before = trip.now();
    let files = trip.at(&["a.jpg", "b.jpg", "c.jpg"]);
    core.check_file(&files[1], true);
    rename(&mut core, files, vec![], regex("^([ab])$", "New/$1$1"));
    finish(&mut core);
    assert_eq!(
        trip.now(),
        [
            "New/",
            "New/aa.jpg=a.jpg",
            "New/aa.xmp=a.xmp",
            "New/bb.jpg=b.jpg",
            "c.jpg=c.jpg"
        ]
    );
    assert_eq!(
        core.undo_stack.last().unwrap().menu_label(),
        "Undo Rename 2 Files"
    );
    assert!(core.is_checked(&trip.0.join("New/bb.jpg")) && !core.is_checked(&trip.0.join("b.jpg")));
    core.undo();
    assert!(core.batch_running());
    finish(&mut core);
    assert_eq!(trip.now(), before);
    assert!(core.undo_stack.last().is_none());
    assert!(core.is_checked(&trip.0.join("b.jpg")));
}

/// Two change places. The viewer stays at its photo, and the checks at theirs.
#[test]
fn the_viewer_stays_where_it_was() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    core.check_file(&trip.0.join("a.jpg"), true);
    let files = trip.at(&["a.jpg", "b.jpg"]);
    core.rename_many(files, vec![]);
    core.rename_ask(regex("^(a)?(b)?$", "$if($1,b,a)"), Duplicates::Skip);
    until(&mut core, "the plan", |c| c.rename_can_go());
    core.rename_go();
    finish(&mut core);
    assert_eq!(trip.now(), ["a.jpg=b.jpg", "b.jpg=a.jpg", "c.jpg=c.jpg"]);
    assert_eq!(deck(&core), ["b.jpg", "a.jpg", "c.jpg"]);
    assert_eq!(core.playlist.current(), Some(0));
    assert!(core.is_checked(&trip.0.join("b.jpg")) && !core.is_checked(&trip.0.join("a.jpg")));
}

#[test]
fn a_question_waits_for_its_answer() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.rename_many(trip.at(&["a.jpg", "b.jpg"]), vec![]);
    core.rename_ask(regex("$", "x"), Duplicates::Number);
    until(&mut core, "the plan", |c| c.rename_can_go());
    // Somebody else was quicker.
    std::fs::write(trip.0.join("ax.jpg"), "mine").unwrap();
    core.rename_go();
    let mut asked = None;
    until(&mut core, "the question", |c| {
        asked = c.effects.iter().find_map(|e| match e {
            contract::CoreEffect::ShowRenameQuestion { title, text } => {
                Some((title.clone(), text.clone()))
            }
            _ => None,
        });
        asked.is_some()
    });
    let (title, text) = asked.unwrap();
    assert_eq!(title, "\u{201c}a.jpg\u{201d} can't be renamed");
    assert!(
        text.starts_with("Something with that name is there already. 0 of 2 files"),
        "{text}"
    );
    assert!(core.batch_running() && core.rename_many.busy());
    core.rename_answer(Answer::Skip);
    finish(&mut core);
    assert_eq!(trip.now(), ["a.jpg=a.jpg", "ax.jpg=mine", "bx.jpg=b.jpg"]);
}

/// Quitting is an answer, too: no more of them. It waited for good, because nobody was there to answer.
#[test]
fn quitting_answers_the_question() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    core.rename_many(trip.at(&["a.jpg", "b.jpg", "c.jpg"]), vec![]);
    core.rename_ask(regex("$", "x"), Duplicates::Number);
    until(&mut core, "the plan", |c| c.rename_can_go());
    std::fs::write(trip.0.join("bx.jpg"), "mine").unwrap();
    core.rename_go();
    let asks = |c: &mut AppCore| {
        let question =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShowRenameQuestion { .. });
        c.effects.iter().any(question)
    };
    until(&mut core, "the question", asks);
    assert!(core.dialog_open && !core.may_quit());
    assert!(!core.dialog_open);
    let closed = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::CloseDialog);
    assert!(core.effects.iter().any(closed));
    until(&mut core, "the end", |c| {
        c.poll_exit() == crate::app_core::QuitWait::No
    });
    assert_eq!(
        trip.now(),
        ["ax.jpg=a.jpg", "b.jpg=b.jpg", "bx.jpg=mine", "c.jpg=c.jpg"]
    );
}

/// A folder, and what the viewer has open in there.
#[test]
fn folders_get_new_names_with_what_is_in_them() {
    let (trip, _) = Trip::new(&["Day 1/a.jpg", "Day 2/b.jpg", "c.jpg"]);
    let mut core = trip.core(&["Day 1/a.jpg", "Day 2/b.jpg", "c.jpg"]);
    let before = trip.now();
    let folders = trip.at(&["Day 1", "Day 2"]);
    // A file in one of them goes with it, and isn't renamed itself.
    rename(
        &mut core,
        trip.at(&["c.jpg", "Day 1/a.jpg"]),
        folders,
        regex("^", "x "),
    );
    finish(&mut core);
    assert_eq!(
        trip.now(),
        [
            "x Day 1/",
            "x Day 1/a.jpg=Day 1/a.jpg",
            "x Day 2/",
            "x Day 2/b.jpg=Day 2/b.jpg",
            "x c.jpg=c.jpg"
        ]
    );
    let paths: Vec<PathBuf> = (0..3)
        .map(|i| core.source.path(i).unwrap().to_path_buf())
        .collect();
    assert_eq!(
        paths,
        trip.at(&["x Day 1/a.jpg", "x Day 2/b.jpg", "x c.jpg"])
    );
    // They were called files, although two of them are folders (Fabio, 2026-12-31).
    let undo = core.undo_stack.last().unwrap().menu_label();
    assert_eq!(undo, "Undo Rename 3 Items");
    assert_eq!(toast(&core), "Renamed 3 items");
    core.undo();
    finish(&mut core);
    assert_eq!(trip.now(), before);
}

#[test]
fn some_things_cant_be_done() {
    let (trip, mut core) = Trip::new(&["a.jpg"]);
    core.rename_many(vec![], vec![]);
    assert!(core.rename_plan().is_none());
    core.rename_many(trip.at(&["a.jpg"]), vec![]);
    core.rename_ask(regex("a", "a"), Duplicates::Number);
    until(&mut core, "the plan", |c| !c.rename_many.busy());
    assert!(!core.rename_can_go(), "nobody gets another name");
    core.rename_go();
    assert!(core.rename_plan().is_some() && !core.batch_running());
    core.rename_cancel();
    assert!(core.rename_plan().is_none() && !core.rename_many.busy());
    // One command at a time.
    rename(&mut core, trip.at(&["a.jpg"]), vec![], regex("a", "b"));
    core.rename_many(trip.at(&["a.jpg"]), vec![]);
    assert!(core.rename_plan().is_none());
    core.undo();
    assert!(core.batch_running());
    finish(&mut core);
    assert_eq!(trip.now(), ["b.jpg=a.jpg"]);
}

/// Quitting waits until it's done, and doesn't wait for an answer.
#[test]
fn quitting_waits_for_it() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    rename(
        &mut core,
        trip.at(&["a.jpg", "b.jpg"]),
        vec![],
        regex("$", "x"),
    );
    assert!(!core.may_quit());
    until(&mut core, "the end", |c| {
        c.poll_exit() == crate::app_core::QuitWait::No
    });
    assert_eq!(trip.now(), ["ax.jpg=a.jpg", "bx.jpg=b.jpg"]);
    rename(
        &mut core,
        trip.at(&["ax.jpg", "bx.jpg"]),
        vec![],
        regex("x", "y"),
    );
    core.finish_file_work_for_exit(Duration::from_secs(5));
    let all = trip.now();
    assert_eq!(all.len(), 2);
    assert!(
        all.iter().all(|f| [
            "ax.jpg=a.jpg",
            "ay.jpg=a.jpg",
            "bx.jpg=b.jpg",
            "by.jpg=b.jpg"
        ]
        .contains(&f.as_str())),
        "{all:?}"
    );
}

/// An earlier Blaze stopped in the middle. The next one asks once, and does what it's told.
#[test]
fn an_interrupted_one_is_asked_about() {
    use crate::rename_batch::Move;
    use crate::rename_list::List;
    for (choice, now) in [
        (AfterCrash::PutBack, ["a.jpg=a.jpg", "b.jpg=b.jpg"]),
        (AfterCrash::Finish, ["ax.jpg=a.jpg", "bx.jpg=b.jpg"]),
        (AfterCrash::Leave, ["ax.jpg=a.jpg", "b.jpg=b.jpg"]),
    ] {
        let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
        let lists = std::env::temp_dir().join(format!(
            "blaze-many-lists-{}-{choice:?}",
            std::process::id()
        ));
        let unit = |n: &str| Unit {
            leaves: n.into(),
            takes: format!("{n}x"),
            files: vec![Move {
                from: trip.0.join(format!("{n}.jpg")),
                to: trip.0.join(format!("{n}x.jpg")),
            }],
            counts: 1,
        };
        drop(List::begin(&lists, &[unit("a"), unit("b")], None).unwrap());
        std::fs::rename(trip.0.join("a.jpg"), trip.0.join("ax.jpg")).unwrap();
        core.look_for_lists_in(lists.clone());
        let mut asked = 0;
        until(&mut core, "the question", |c| {
            asked += c.effects.drain(..).filter(|e| matches!(e, contract::CoreEffect::ShowRenameInterrupted { text, .. } if text.starts_with("1 of 2 files has"))).count();
            asked > 0
        });
        core.rename_after_crash(choice);
        finish(&mut core);
        core.rename_after_crash(choice); // a second click does nothing
        assert_eq!(trip.now(), now, "{choice:?}");
        assert_eq!(std::fs::read_dir(&lists).unwrap().count(), 0, "{choice:?}");
        // Nobody has a new name in this one, so nobody is asked.
        drop(List::begin(&lists, &[unit("b")], None).unwrap());
        core.look_for_lists_in(lists.clone());
        until(&mut core, "a look", |c| !c.rename_many.busy());
        assert!(
            core.effects
                .iter()
                .all(|e| !matches!(e, contract::CoreEffect::ShowRenameInterrupted { .. }))
                || choice == AfterCrash::Finish
        );
        let _ = std::fs::remove_dir_all(&lists);
    }
}

/// Blaze stops in the middle, and again while it finishes that. The newer list comes first, and what it leaves for the older one is looked at
/// again, so nobody is asked about files that aren't there any more.
#[test]
fn two_interrupted_ones_are_asked_about_one_after_the_other() {
    use crate::rename_batch::Move;
    use crate::rename_list::List;
    for (choice, now, questions) in [
        (AfterCrash::PutBack, ["a.jpg", "b.jpg", "c.jpg", "d.jpg"], 2),
        (
            AfterCrash::Finish,
            ["ax.jpg", "bx.jpg", "cx.jpg", "dx.jpg"],
            1,
        ),
        (
            AfterCrash::Leave,
            ["ax.jpg", "bx.jpg", "cx.jpg", "d.jpg"],
            2,
        ),
    ] {
        let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
        let name = format!("blaze-two-lists-{}-{choice:?}", std::process::id());
        let lists = std::env::temp_dir().join(name);
        let unit = |n: &str| Unit {
            leaves: n.into(),
            takes: format!("{n}x"),
            files: vec![Move {
                from: trip.0.join(format!("{n}.jpg")),
                to: trip.0.join(format!("{n}x.jpg")),
            }],
            counts: 1,
        };
        let done = |n: &str| {
            let to = trip.0.join(format!("{n}x.jpg"));
            std::fs::rename(trip.0.join(format!("{n}.jpg")), to).unwrap();
        };
        drop(List::begin(&lists, &["a", "b", "c", "d"].map(unit), None).unwrap());
        done("a");
        done("b");
        std::thread::sleep(std::time::Duration::from_millis(20));
        drop(List::begin(&lists, &["c", "d"].map(unit), None).unwrap());
        done("c");
        core.look_for_lists_in(lists.clone());
        let mut asked = 0;
        for _ in 0..3 {
            until(&mut core, "a look", |c| {
                !c.rename_many.busy() && c.rename_many.older.is_none()
                    || c.rename_many.left.is_some()
            });
            if core.rename_many.left.is_none() {
                break;
            }
            asked += 1;
            core.rename_after_crash(choice);
            finish(&mut core);
            core.poll_renaming();
        }
        assert_eq!(asked, questions, "{choice:?}");
        let there = trip
            .now()
            .into_iter()
            .map(|n| n.split('=').next().unwrap().to_string());
        assert_eq!(there.collect::<Vec<_>>(), now, "{choice:?}");
        assert_eq!(std::fs::read_dir(&lists).unwrap().count(), 0, "{choice:?}");
        let _ = std::fs::remove_dir_all(&lists);
    }
}

/// A long one says how far it is, and Esc stops it there. Nothing quits, and Undo is about the ones that were renamed.
#[test]
fn a_long_one_says_how_far_it_is_and_esc_stops_it() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    core.native_toast = true;
    let all = trip.at(&["a.jpg", "b.jpg", "c.jpg"]);
    core.rename_many(all, vec![]);
    core.rename_ask(regex("$", "x"), Duplicates::Number);
    until(&mut core, "the plan", |c| c.rename_can_go());
    // The second one is gone by now, so it asks there, and nobody answers for a while.
    std::fs::remove_file(trip.0.join("b.jpg")).unwrap();
    core.rename_go();
    until(&mut core, "the question", |c| c.dialog_open);
    core.dialog_open = false;
    core.now += Duration::from_secs(1);
    core.poll_renaming();
    let said = |c: &AppCore| c.toast_native.as_ref().map(|t| t.message.clone());
    assert_eq!(said(&core).as_deref(), Some("Renaming: 1 of 3. Esc stops."));
    core.effects.clear();
    let (key, mods) = (crate::BlazeKey::Escape, contract::Modifiers::NONE);
    core.show_browse(true);
    core.browse_take_keys(true);
    core.handle(contract::CoreEvent::KeyDown {
        key,
        mods,
        repeat: false,
    });
    core.dialog_open = true;
    core.rename_answer(Answer::Skip);
    finish(&mut core);
    assert_eq!(trip.now(), ["ax.jpg=a.jpg", "c.jpg=c.jpg"]);
    assert!(!core.quitting());
    let quits = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShellFlowAction(_));
    assert!(!core.effects.iter().any(quits));
    assert!(core.browse.visible);
    core.undo();
    finish(&mut core);
    assert_eq!(trip.now(), ["a.jpg=a.jpg", "c.jpg=c.jpg"]);
}

#[test]
fn it_says_what_came_of_it() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    rename(
        &mut core,
        trip.at(&["a.jpg", "b.jpg", "c.jpg"]),
        vec![],
        regex("$", "x"),
    );
    finish(&mut core);
    assert_eq!(toast(&core), "Renamed 3 files");
    core.undo();
    finish(&mut core);
    assert_eq!(toast(&core), "Put 3 old names back");
}

/// Folders that a renaming made are its own, and they go when they're empty and nothing is left to choose. Found with two real kills in
/// a row (`a_blaze_killed_twice_can_be_undone_or_finished`, 1 of 400 rounds): the second Blaze had put every name back and was killed
/// before it removed the folders. The third found two lists with nothing half done, ended both, and the empty folders stayed.
/// The same after one kill: a folder is made right before its first file goes there, and Blaze ends in between.
#[test]
fn folders_made_for_nothing_dont_stay_after_a_crash() {
    use crate::rename_batch::Move;
    use crate::rename_list::List;
    for undo in [false, true] {
        let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
        let name = format!("blaze-folders-{}-{undo}", std::process::id());
        let lists = std::env::temp_dir().join(name);
        let unit = |n: &str| Unit {
            leaves: n.into(),
            takes: format!("new/in/{n}"),
            files: vec![Move {
                from: trip.0.join(format!("{n}.jpg")),
                to: trip.0.join(format!("New/In/{n}.jpg")),
            }],
            counts: 1,
        };
        let units = ["a", "b"].map(unit);
        let made = [trip.0.join("New"), trip.0.join("New/In")];
        match undo {
            // It made the folders and ended before the first file went there.
            false => {
                drop(List::begin(&lists, &units, None).unwrap());
                std::fs::create_dir_all(&made[1]).unwrap();
            }
            // Or it was an Undo that had put both files back, and ended before it removed the folders.
            true => {
                std::fs::create_dir_all(&made[1]).unwrap();
                for unit in &units {
                    std::fs::rename(&unit.files[0].from, &unit.files[0].to).unwrap();
                }
                let back: Vec<Unit> = units.iter().rev().map(Unit::back).collect();
                drop(List::begin(&lists, &back, Some(&made)).unwrap());
                for unit in &back {
                    std::fs::rename(&unit.files[0].from, &unit.files[0].to).unwrap();
                }
            }
        }
        assert!(
            made[1].is_dir() && trip.0.join("a.jpg").is_file() && trip.0.join("b.jpg").is_file()
        );
        core.look_for_lists_in(lists.clone());
        until(&mut core, "a look", |c| !c.rename_many.busy());
        assert!(
            core.rename_many.left.is_none(),
            "there's nothing to choose, undo {undo}"
        );
        finish(&mut core);
        assert_eq!(
            std::fs::read_dir(&lists).unwrap().count(),
            0,
            "the list is gone, undo {undo}"
        );
        assert!(
            !made[0].exists(),
            "the folders that were made for nothing are gone, undo {undo}"
        );
        let _ = std::fs::remove_dir_all(&lists);
    }
}

/// F2 and File > Rename with the keys at the photo: a small dialog about the file on screen (the owner, 2026-12-29).
#[test]
fn the_file_on_screen_gets_another_name() {
    let asked = |core: &mut AppCore| {
        let asked = |e| {
            matches!(
                e,
                contract::CoreEffect::ShowDialog(contract::DialogKind::NameFile)
            )
        };
        core.effects.drain(..).any(asked)
    };
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.mark_resolved(0);
    core.effects.clear();
    core.dispatch_action(Action::Rename);
    assert!(asked(&mut core));
    assert_eq!(core.file_to_name().as_deref(), Some("a.jpg"));
    // Once is enough, and what can't be a name stays in the dialog with the reason.
    core.dispatch_action(Action::Rename);
    assert!(!asked(&mut core));
    assert!(core.name_file("a/b.jpg").is_err() && core.dialog_open);
    assert_eq!(core.file_to_name().as_deref(), Some("a.jpg"));
    core.name_file("ferry.jpg").unwrap();
    assert!(!core.dialog_open && core.file_to_name().is_none());
    let closed = |e: &_| matches!(e, contract::CoreEffect::CloseDialog);
    assert!(core.effects.iter().any(closed));
    until(&mut core, "the new name", |core| {
        core.poll_quick_sort();
        core.source.path(0) == Some(&*trip.0.join("ferry.jpg"))
    });
    assert_eq!(trip.now(), ["b.jpg=b.jpg", "ferry.jpg=a.jpg"]);
}

/// Its own name again, or Esc: nothing happens, and the next one can begin.
#[test]
fn no_other_name_changes_nothing() {
    let (trip, mut core) = Trip::new(&["a.jpg"]);
    core.mark_resolved(0);
    core.dispatch_action(Action::Rename);
    core.name_file("a.jpg").unwrap();
    assert!(!core.dialog_open && !core.batch_running());
    core.dispatch_action(Action::Rename);
    assert!(core.dialog_open);
    let kind = Some(contract::DialogKind::NameFile);
    let gone = contract::DialogResult::Dismissed(kind);
    core.handle(contract::CoreEvent::DialogResolved(gone));
    assert!(!core.dialog_open && core.file_to_name().is_none());
    assert_eq!(trip.now(), ["a.jpg=a.jpg"]);
}

/// Advanced Rename without Browse is about the file on screen as well, and in an archive there's nothing to rename.
#[test]
fn advanced_rename_takes_the_file_on_screen() {
    let (_trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.mark_resolved(1);
    core.dispatch_action(Action::AdvancedRename);
    let plan = core.rename_plan().expect("the dialog").1;
    assert_eq!(*plan.names, ["b.jpg"]);
    core.rename_cancel();
    let mut core = test_core();
    core.native_toast = true;
    core.source = Arc::new(crate::app_core_impl::test_support::FakeArchive {
        names: vec!["a/photo.jpg".to_string()],
        container: std::env::temp_dir().join("deck.zip"),
    });
    core.mark_resolved(0);
    core.dispatch_action(Action::Rename);
    core.dispatch_action(Action::AdvancedRename);
    assert!(!core.dialog_open && core.rename_plan().is_none());
    let said = core.toast_native.as_ref().map(|t| t.message.as_str());
    assert_eq!(said, Some("This can't be renamed"));
}

/// "I kind of wanted to look at the media I'm renaming" (the owner, 2026-12-29): the window holds nothing up, a row shows its file, and the list goes
/// along with what happens to the files, with what was typed.
#[test]
fn the_window_leaves_the_viewer_alone_and_follows_its_files() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
    core.rename_many.has_window = true;
    core.mark_resolved(0);
    let three = trip.at(&["a.jpg", "b.jpg", "c.jpg"]);
    core.rename_many(three, Vec::new());
    assert!(!core.dialog_open);
    let text = "x-".to_string();
    core.rename_ask(Way::Add { text, after: false }, Duplicates::Number);
    let rows = |core: &AppCore| -> Vec<String> {
        let plan = core.rename_plan().map(|(_, plan)| plan);
        let rows = plan.map(|p| p.rows.iter().map(|r| r.name.clone()).collect());
        rows.unwrap_or_default()
    };
    until(&mut core, "the names", |c| c.rename_can_go());
    assert_eq!(rows(&core), ["x-a.jpg", "x-b.jpg", "x-c.jpg"]);
    // A row shows its file.
    core.rename_show(2, false);
    assert_eq!(core.target_item, Some(2));
    core.rename_show(7, false);
    assert_eq!(core.target_item, Some(2));
    // One of them gets another name, and one goes.
    let before = core.rename_view().unwrap().version;
    core.rename_file(&trip.0.join("b.jpg"), "ferry.jpg")
        .unwrap();
    until(&mut core, "the new name", |c| {
        c.poll_quick_sort();
        c.rename_can_go() && rows(c)[1] == "x-ferry.jpg"
    });
    assert!(core.rename_view().unwrap().version > before);
    std::fs::remove_file(trip.0.join("a.jpg")).unwrap();
    core.rename_window_looks_again();
    until(&mut core, "two of them", |c| {
        c.rename_can_go() && rows(c) == ["x-ferry.jpg", "x-c.jpg"]
    });
    assert_eq!(core.rename_view().unwrap().title, "Rename 2 Files");
    // The button closes no other dialog that may be up.
    core.effects.clear();
    core.rename_go();
    let closed = |e: &_| matches!(e, contract::CoreEffect::CloseDialog);
    assert!(core.rename_view().is_none() && !core.effects.iter().any(closed));
    until(&mut core, "the renaming", |core| {
        !core.batch_running() && core.rename_many.work.is_none()
    });
    assert_eq!(
        trip.now(),
        ["d.jpg=d.jpg", "x-c.jpg=c.jpg", "x-ferry.jpg=b.jpg"]
    );
}

/// Esc in it closes it and nothing else (found by Ember), and holding the key doesn't go on to quit Blaze.
#[test]
fn closing_the_window_stops_nothing_else() {
    let (trip, mut core) = Trip::new(&["a.jpg"]);
    core.rename_many.has_window = true;
    core.rename_many(trip.at(&["a.jpg"]), Vec::new());
    core.effects.clear();
    let kind = Some(contract::DialogKind::RenameMany);
    let gone = contract::DialogResult::Dismissed(kind);
    core.handle(contract::CoreEvent::DialogResolved(gone));
    assert!(core.rename_view().is_none() && core.esc_guard_until.is_some());
    let other = |e: &_| {
        use contract::CoreEffect as E;
        matches!(e, E::CancelArchiveLoad | E::CloseDialog)
    };
    assert!(!core.effects.iter().any(other));
}

/// It's about other files now, or none are left.
#[test]
fn the_window_takes_other_files_and_goes_with_the_last_one() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.rename_many.has_window = true;
    core.rename_many(trip.at(&["a.jpg"]), Vec::new());
    let first = core.rename_view().unwrap();
    core.rename_many(trip.at(&["a.jpg", "b.jpg"]), Vec::new());
    let second = core.rename_view().unwrap();
    assert!(second.version > first.version);
    assert_eq!((first.rows, second.title.as_str()), (0, "Rename 2 Files"));
    for name in ["a.jpg", "b.jpg"] {
        std::fs::remove_file(trip.0.join(name)).unwrap();
    }
    core.rename_window_looks_again();
    until(&mut core, "the end of the window", |c| {
        c.rename_view().is_none()
    });
}

/// A click on a heading changes what somebody looks at, and never a name (the owner's wish and Giz's trap, 2026-12-29).
#[test]
fn a_heading_sorts_the_list_and_nothing_else() {
    let (trip, mut core) = Trip::new(&["b.txt", "a10.jpg", "a2.jpg", "c.jpg"]);
    core.rename_many(
        trip.at(&["b.txt", "a10.jpg", "a2.jpg", "c.jpg"]),
        Vec::new(),
    );
    let way = Way::Replace {
        find: "a*".into(),
        with: "c".into(),
        regex: false,
        capitals: false,
    };
    core.rename_ask(way, Duplicates::Number);
    until(&mut core, "the names", |c| c.rename_can_go());
    let all = core.rename_order(false, SortRows::AsListed, false);
    assert_eq!(all, [0, 1, 2, 3]);
    let text = core.rename_copy(&all, false);
    let sorted = |by, down| core.rename_order(false, by, down);
    assert_eq!(sorted(SortRows::Current, false), [2, 1, 0, 3]); // a2 comes before a10
    assert_eq!(sorted(SortRows::Current, true), [3, 0, 1, 2]);
    let new = core.rename_copy(&sorted(SortRows::New, false), true);
    let mut names: Vec<&str> = new.split('\n').collect();
    names.sort_by(|a, b| blaze_source::order::name_cmp(a, b));
    assert_eq!(new, names.join("\n"));
    // Those with a mark are together at the top.
    let marked = core.rename_order(true, SortRows::AsListed, false);
    assert!(!marked.is_empty());
    assert_eq!(sorted(SortRows::Mark, false)[..marked.len()], marked);
    assert_eq!(core.rename_copy(&all, false), text);
    assert!(text.starts_with("b.txt\tb.txt\na10.jpg\tc"), "{text}");
}

/// "If you've checked photos, rename from the viewer could apply to the checked photos" (the owner, 2026-12-29).
#[test]
fn with_checked_photos_its_still_about_the_one_on_screen() {
    let (_trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    core.rename_many.has_window = true;
    core.mark_resolved(1);
    core.dispatch_action(Action::SelectAll);
    core.dispatch_action(Action::ToggleSelected);
    core.dispatch_action(Action::Rename);
    assert_eq!(core.file_to_name().as_deref(), Some("b.jpg"));
    core.name_file("b.jpg").unwrap();
    core.dispatch_action(Action::AdvancedRename);
    assert_eq!(*core.rename_plan().expect("the list").1.names, ["b.jpg"]);
    core.rename_cancel();
    // The checked ones have a command that says so.
    core.dispatch_action(Action::RenameChecked);
    assert_eq!(
        *core.rename_plan().expect("the list").1.names,
        ["a.jpg", "c.jpg"]
    );
    assert!(core.file_to_name().is_none());
    core.rename_cancel();
    core.dispatch_action(Action::DeselectAll);
    core.dispatch_action(Action::RenameChecked);
    assert!(core.rename_plan().is_none());
}

/// Somebody types over the whole name and forgets the ending (found by Fabio, 2026-12-29): the photo was called "x" and gone from every list. It keeps its
/// ending, unless somebody types another one that Blaze knows.
#[test]
fn a_photo_keeps_its_ending() {
    for (old, typed, new) in [
        ("a.jpg", "x", "x.jpg"),
        ("a.jpg", "x.", "x.jpg"),
        ("a.jpg", "trailing. ", "trailing.jpg"),
        ("a.jpg", "b.jpg ", "b.jpg"),
        ("a.JPG", "Day 1.5", "Day 1.5.JPG"),
        ("a.jpg", "Trip v.2 final", "Trip v.2 final.jpg"),
        ("a.jpg", "b.jpg", "b.jpg"),
        ("a.jpg", "b.JPG", "b.JPG"),
        ("a.jpeg", "b.jpg", "b.jpg"),
        ("notes.txt", "todo.md", "todo.md"),
        ("notes.txt", "todo", "todo.txt"),
        ("a.tar.gz", "b", "b.tar.gz"),
        ("README", "LIESMICH", "LIESMICH"),
        ("README", "a.txt", "a.txt"),
    ] {
        assert_eq!(crate::rename::with_ending(old, typed), new, "{old} {typed}");
    }
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.mark_resolved(0);
    core.dispatch_action(Action::Rename);
    core.name_file("ferry").unwrap();
    until(&mut core, "the new name", |core| {
        core.poll_quick_sort();
        core.source.path(0) == Some(&*trip.0.join("ferry.jpg"))
    });
}

/// Another file has one of the new names by now. The Undo leaves that one alone and brings the other back.
#[test]
fn undo_leaves_a_file_alone_that_was_never_renamed() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.persist_prefs = false;
    let files = trip.at(&["a.jpg", "b.jpg"]);
    rename(&mut core, files, vec![], regex("^([ab])$", "new-$1"));
    finish(&mut core);
    let a = trip.0.join("new-a.jpg");
    assert!(a.is_file(), "{:?}", trip.now());
    std::fs::rename(&a, trip.0.join("kept.jpg")).unwrap();
    std::fs::write(&a, b"replacement with different length").unwrap();
    core.undo();
    until(&mut core, "a question", |c| c.rename_many.asks);
    core.rename_answer(Answer::Skip);
    finish(&mut core);
    assert!(
        a.is_file() && trip.0.join("b.jpg").is_file(),
        "{:?}",
        trip.now()
    );
}

/// While somebody looks at the new names, a folder takes the place of one of the files. It keeps its name, and everything in it.
#[test]
fn a_folder_that_took_a_files_place_isnt_renamed() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg"]);
    core.persist_prefs = false;
    core.rename_many(trip.at(&["a.jpg", "b.jpg"]), vec![]);
    core.rename_ask(regex("^([ab])$", "new-$1"), Duplicates::Number);
    until(&mut core, "the preview", |c| c.rename_can_go());
    let a = trip.0.join("a.jpg");
    std::fs::rename(&a, trip.0.join("kept.jpg")).unwrap();
    std::fs::create_dir(&a).unwrap();
    std::fs::write(a.join("other.txt"), b"unrelated").unwrap();
    core.rename_go();
    until(&mut core, "a question", |c| c.rename_many.asks);
    core.rename_answer(Answer::Skip);
    finish(&mut core);
    assert!(a.join("other.txt").is_file(), "{:?}", trip.now());
    assert!(trip.0.join("new-b.jpg").is_file(), "{:?}", trip.now());
}

/// Two folders change places, as when a day and a month do. Everything that Blaze knows about them goes along: the keys of Quick Sort, what's checked, the deck, and what can be undone.
#[test]
fn folders_that_change_places_are_told_apart() {
    let (trip, _) = Trip::new(&[
        "03-04/x.jpg",
        "04-03/x.jpg",
        "03-04/y.jpg",
        "04-03/y.jpg",
        "keep/z.jpg",
    ]);
    let mut core = trip.core(&["03-04/x.jpg", "04-03/x.jpg"]);
    let before = trip.now();
    let [first, second] = ["03-04", "04-03"].map(|n| trip.0.join(n));
    let settle = |core: &mut AppCore| {
        let end = Instant::now() + Duration::from_secs(20);
        while core.batch_running() {
            assert!(Instant::now() < end);
            core.now = Instant::now();
            core.poll_quick_sort();
            core.poll_renaming();
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    core.settings.quick_sort[0].folder = Some(first.clone());
    core.settings.quick_sort[1].folder = Some(second.clone());
    let went = vec![first.join("y.jpg")];
    let mode = crate::quick_sort::SortMode::Move;
    core.sort_files(went, trip.0.join("keep"), mode);
    settle(&mut core);
    core.check_file(&first.join("x.jpg"), true);
    let text = |p: &Path| std::fs::read_to_string(p).unwrap();
    let checked = text(&first.join("x.jpg"));
    rename(
        &mut core,
        vec![],
        vec![first.clone(), second.clone()],
        regex(r"(\d\d)-(\d\d)", "$2-$1"),
    );
    settle(&mut core);
    let slots = [0, 1].map(|n| core.settings.quick_sort[n].folder.clone());
    assert_eq!(slots, [Some(second.clone()), Some(first.clone())]);
    let is_checked = [&first, &second].map(|f| core.is_checked(&f.join("x.jpg")));
    assert_eq!(is_checked, [false, true]);
    assert_eq!(text(&second.join("x.jpg")), checked, "it's the same photo");
    let deck: HashSet<PathBuf> = (0..core.source.len())
        .filter_map(|i| core.source.path(i).map(Path::to_path_buf))
        .collect();
    assert!(deck.contains(&first.join("x.jpg")) && deck.contains(&second.join("x.jpg")));
    // And all the way back.
    core.undo();
    settle(&mut core);
    core.undo();
    settle(&mut core);
    assert_eq!(trip.now(), before);
}

fn settle_files(core: &mut AppCore) {
    let end = Instant::now() + Duration::from_secs(20);
    while core.batch_running() || core.quick_sort_queue().busy() {
        assert!(Instant::now() < end);
        core.now = Instant::now();
        core.poll_quick_sort();
        core.poll_renaming();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The settings of a photo that was moved are edited there, and then the move is undone. They stay, and that's said.
#[test]
fn undo_says_what_stayed_there() {
    let (trip, mut core) = Trip::new(&["src/a.jpg", "src/a.xmp", "keep/z.jpg"]);
    let (src, keep) = (trip.0.join("src/a.jpg"), trip.0.join("keep"));
    core.sort_files(
        vec![src.clone()],
        keep.clone(),
        crate::quick_sort::SortMode::Move,
    );
    settle_files(&mut core);
    std::fs::write(keep.join("a.xmp"), "edited since").unwrap();
    core.undo();
    settle_files(&mut core);
    assert!(src.is_file() && keep.join("a.xmp").is_file());
    let said = toast(&core).to_string();
    assert!(
        said.contains("1 file that belongs with it stayed"),
        "{said}"
    );
}

/// While old names are put back, one is taken, and somebody stops. The question said that Undo goes on, and then there was none.
#[test]
fn a_stopped_undo_can_go_on() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    let before = trip.now();
    rename(
        &mut core,
        trip.at(&["a.jpg", "b.jpg", "c.jpg"]),
        vec![],
        regex("$", "x"),
    );
    finish(&mut core);
    std::fs::write(trip.0.join("b.jpg"), "new").unwrap();
    core.effects.clear();
    core.undo();
    until(&mut core, "a question", |c| c.rename_many.asks);
    let asked = core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::ShowRenameQuestion { text, .. } => Some(text.clone()),
        _ => None,
    });
    let asked = asked.unwrap();
    assert!(
        asked.contains("old name") && !asked.contains("new name"),
        "{asked}"
    );
    core.rename_answer(Answer::Stop);
    finish(&mut core);
    assert_ne!(trip.now(), before);
    std::fs::remove_file(trip.0.join("b.jpg")).unwrap();
    core.undo();
    finish(&mut core);
    assert_eq!(trip.now(), before);
}

/// Two of three were skipped, and the message was about the one that wasn't, as if that were all.
#[test]
fn one_of_three_isnt_all_of_them() {
    let (trip, mut core) = Trip::new(&["a.jpg", "b.jpg", "c.jpg"]);
    core.rename_many(trip.at(&["a.jpg", "b.jpg", "c.jpg"]), vec![]);
    core.rename_ask(regex("$", "x"), Duplicates::Number);
    until(&mut core, "the plan", |c| c.rename_can_go());
    for name in ["bx.jpg", "cx.jpg"] {
        std::fs::write(trip.0.join(name), "new").unwrap();
    }
    core.rename_go();
    until(&mut core, "a question", |c| c.rename_many.asks);
    core.rename_answer(Answer::SkipAlike);
    finish(&mut core);
    let said = toast(&core).to_string();
    assert!(
        said.contains("1 of 3") && said.contains("skipped"),
        "{said}"
    );
}

/// The drive is away for a moment, and Undo works when it's back, for a folder as for a file.
#[test]
fn undo_waits_for_a_folders_drive() {
    let (trip, mut core) = Trip::new(&["card/a/Trip/x.jpg", "card/b/z.jpg"]);
    let before = trip.now();
    let to = trip.0.join("card/b");
    let mode = crate::quick_sort::SortMode::Move;
    core.sort_all(vec![], vec![trip.0.join("card/a/Trip")], to, mode);
    settle_files(&mut core);
    assert_ne!(trip.now(), before);
    std::fs::rename(trip.0.join("card"), trip.0.join("away")).unwrap();
    core.undo();
    settle_files(&mut core);
    std::fs::rename(trip.0.join("away"), trip.0.join("card")).unwrap();
    core.undo();
    settle_files(&mut core);
    assert_eq!(trip.now(), before, "{}", toast(&core));
}
