//! Which files a command is about (task #414), after R1 to R4 in `.taskmaster/docs/interaction-model-plan.md`.

use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, filter, settle, shown};
use super::super::browse_keys::tests::press;
use super::*;
use crate::app_core_impl::test_support::FakeArchive;
use crate::browse::At;
use crate::browse_picks::Pick;
use contract::{CoreEffect, CoreEvent};

const HERE: [&str; 6] = ["a1.jpg", "a2.jpg", "a3.jpg", "a4.jpg", "a5.jpg", "a6.jpg"];
const THERE: [&str; 6] = ["b1.jpg", "b2.jpg", "b3.jpg", "b4.jpg", "b5.jpg", "b6.jpg"];

/// Six photos in "trip" and six in "other", so many of them checked, and an unchecked thirteenth on screen.
fn shelf(checks: usize) -> (tempfile::TempDir, PathBuf, AppCore) {
    let here = HERE.iter().map(|n| format!("trip/{n}"));
    let there = THERE.iter().map(|n| format!("other/{n}"));
    let all: Vec<String> = here
        .chain(there)
        .chain([
            "trip/view.jpg".into(),
            "third/x.jpg".into(),
            "third/y.jpg".into(),
        ])
        .collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let (dir, root) = tree(&all);
    let mut core = viewing(&root, "trip", 6);
    core.native_toast = true;
    (core.rename_many.has_window, core.rename_many.has_dialog) = (true, true);
    // One of them here and one there, in turns, so that two are from two folders.
    let turns = HERE
        .iter()
        .zip(THERE)
        .flat_map(|(h, t)| [("trip", *h), ("other", t)]);
    for (folder, name) in turns.take(checks) {
        core.browse_to(root.join(folder));
        settle(&mut core);
        core.browse_check(at(&core, name, 0), false);
    }
    core.browse_to(root.join("trip"));
    settle(&mut core);
    core.browse_take_keys(false);
    assert_eq!(core.browse_checked().count, checks);
    core.effects.clear();
    (dir, root, core)
}

/// What Rename and its relatives have brought up: the small dialog's name, or the names in the list for many. It's cancelled then.
fn offered(core: &mut AppCore) -> Vec<String> {
    if let Some(name) = core.file_to_name() {
        core.dialog_open = false;
        core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::Dismissed(Some(contract::DialogKind::NameFile)),
        ));
        assert!(core.file_to_name().is_none());
        return vec![name];
    }
    let plan = core.rename_plan().map(|p| p.1.names.to_vec());
    core.rename_cancel();
    plan.unwrap_or_default()
}

fn said(core: &AppCore) -> String {
    let toast = core.toast_native.as_ref();
    toast.map(|t| t.message.clone()).unwrap_or_default()
}

fn on_disk(root: &Path) -> Vec<String> {
    let walk = crate::walk::Walk::new(root, true, Box::new(|a, b| a.path().cmp(b.path())));
    let files = walk.map(|e| e.into_path()).filter(|p| p.is_file());
    // With `/` between the folders on every system, as the tests write them.
    let names = files.map(|p| {
        p.strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    });
    names.filter(|n| !n.contains(".test-")).collect()
}

fn done(core: &mut AppCore) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while core.batch_running()
        || core.quick_sort_queue().busy()
        || core.selection.question.is_some()
    {
        assert!(std::time::Instant::now() < end, "it never ends");
        core.tick();
        core.poll_quick_sort();
        std::thread::sleep(std::time::Duration::from_millis(1));
        if core.dialog_open {
            break;
        }
    }
}

fn asks(core: &mut AppCore) -> Option<String> {
    done(core);
    core.effects.drain(..).find_map(|e| match e {
        CoreEffect::ShowDeleteConfirm { name, .. } => Some(name),
        _ => None,
    })
}

/// R1. However many files are checked, and wherever: F2 and Advanced Rename beside the photo are about the photo, by key and by menu. The checked ones have a command that
/// says so, also when it's one.
#[test]
fn a_check_never_changes_what_rename_is_about() {
    for checks in [0, 1, 2, 12] {
        for browse in [true, false] {
            let (_dir, root, mut core) = shelf(checks);
            let before = on_disk(&root);
            core.show_browse(browse);
            core.browse_take_keys(false);
            press(&mut core, "F2");
            assert_eq!(
                offered(&mut core),
                ["view.jpg"],
                "{checks} checked, Browse: {browse}"
            );
            for action in [Action::Rename, Action::AdvancedRename] {
                core.handle(CoreEvent::MenuAction(action));
                assert_eq!(
                    offered(&mut core),
                    ["view.jpg"],
                    "{action:?}, {checks} checked"
                );
            }
            core.handle(CoreEvent::MenuAction(Action::RenameChecked));
            let mut names = offered(&mut core);
            names.sort();
            let turns = HERE.iter().zip(THERE).flat_map(|(h, t)| [*h, t]);
            let mut all: Vec<&str> = turns.take(checks).collect();
            all.sort();
            assert_eq!(names, all, "{checks} checked");
            assert_eq!(
                core.browse_checked().count,
                checks,
                "looking changes no check"
            );
            assert_eq!(on_disk(&root), before);
        }
    }
}

/// R1. Delete beside the photo takes the photo, whatever is checked, and Undo brings it back.
#[test]
fn a_check_never_changes_what_delete_is_about() {
    for checks in [0, 1, 12] {
        let (_dir, root, mut core) = shelf(checks);
        let before = on_disk(&root);
        core.handle(CoreEvent::MenuAction(Action::Delete));
        core.flush_pending_delete();
        assert_eq!(asks(&mut core), None);
        let now = on_disk(&root);
        let gone: Vec<_> = before.iter().filter(|n| !now.contains(n)).collect();
        assert_eq!(gone, ["trip/view.jpg"], "{checks} checked");
        core.undo();
        done(&mut core);
        assert_eq!(on_disk(&root), before);
        assert_eq!(core.browse_checked().count, checks);
    }
}

/// R2. In the list it's the blue rows, and with none it's nothing at all: not the photo that has the eye there, and not what's checked.
#[test]
fn in_the_list_its_the_blue_rows_or_nothing() {
    let (_dir, root, mut core) = shelf(12);
    let before = on_disk(&root);
    core.browse_to(root.join("third"));
    settle(&mut core);
    core.browse_take_keys(true);
    core.browse_focus(at(&core, "x.jpg", 0));
    core.browse_pick(at(&core, "y.jpg", 0), Pick::Toggle);
    press(&mut core, "F2");
    assert_eq!(offered(&mut core), ["x.jpg", "y.jpg"]);
    core.handle(CoreEvent::MenuAction(Action::RenameChecked));
    assert_eq!(
        offered(&mut core).len(),
        12,
        "the command that says so works from here as well"
    );
    // Both are filtered away, and then the folder with the eye in it has no blue row.
    filter(&mut core, "no such file");
    for folder in ["third", "trip"] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        core.browse_take_keys(true);
        core.browse_pick_none();
        assert_eq!(core.browse_view().selected, 0);
        core.effects.clear();
        press(&mut core, "F2");
        for action in [Action::Rename, Action::AdvancedRename, Action::Delete] {
            core.handle(CoreEvent::MenuAction(action));
            assert!(offered(&mut core).is_empty(), "{action:?} in {folder}");
            assert_eq!(asks(&mut core), None);
        }
        assert_eq!(on_disk(&root), before);
        assert_eq!(said(&core), "Nothing is selected in the file list");
    }
    core.browse_take_keys(false);
    press(&mut core, "F2");
    assert_eq!(
        offered(&mut core),
        ["view.jpg"],
        "and beside the photo it's the photo again"
    );
}

/// R3. 100 files in the viewer and 8 of them in the list. Check All beside the photo is about the 100, and Select All in the list makes 8 rows blue and checks nothing.
#[test]
fn check_all_is_about_the_viewer_and_select_all_about_the_list() {
    let names: Vec<String> = (0..100)
        .map(|n| format!("trip/{}{n:03}.jpg", if n < 8 { "match" } else { "other" }))
        .collect();
    let names: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .chain(["third/x.jpg"])
        .collect();
    let (_dir, root) = tree(&names);
    for (what, found) in [("match", 8), ("", 100), ("no such file", 0)] {
        for shown in [true, false] {
            let mut core = viewing(&root, "trip", 0);
            core.browse_to(root.join("third"));
            settle(&mut core);
            core.browse_check(at(&core, "x.jpg", 0), false);
            core.browse_to(root.join("trip"));
            settle(&mut core);
            filter(&mut core, what);
            core.browse_take_keys(true);
            core.handle(CoreEvent::MenuAction(Action::SelectAll));
            assert_eq!(core.browse_view().selected, found);
            assert_eq!(core.browse_checked().count, 1, "nothing is checked by that");
            core.show_browse(shown);
            core.browse_take_keys(false);
            core.handle(CoreEvent::MenuAction(Action::SelectAll));
            assert_eq!(
                core.browse_checked().count,
                101,
                "filter {what:?}, shown {shown}"
            );
        }
    }
}

/// R4. Moving checked files to the Trash has one rule, from the menu, the strip and the bar alike: it asks about several, and about one that nobody sees right now.
#[test]
fn every_way_to_trash_the_checked_ones_asks_the_same() {
    type Way = (&'static str, fn(&mut AppCore));
    let ways: [Way; 2] = [
        ("menu", |core| {
            core.handle(CoreEvent::MenuAction(Action::DeleteSelected))
        }),
        ("bar", |core| core.browse_trash_checked()),
    ];
    /// What it is, the files that are checked, and the question.
    type Case = (
        &'static str,
        &'static [(&'static str, &'static str)],
        Option<&'static str>,
    );
    let cases: [Case; 6] = [
        (
            "one far down the list",
            &[("trip", "a5.jpg")],
            Some("a5.jpg in “trip”"),
        ),
        ("one in sight", &[("trip", "a1.jpg")], None),
        (
            "one in another folder",
            &[("other", "b1.jpg")],
            Some("b1.jpg in “other”"),
        ),
        (
            "two in sight",
            &[("trip", "a1.jpg"), ("trip", "a2.jpg")],
            Some("2 photos"),
        ),
        (
            "one here, one there",
            &[("trip", "a1.jpg"), ("other", "b1.jpg")],
            Some("2 photos in 2 folders"),
        ),
        (
            "one that's filtered away",
            &[("trip", "a2.jpg")],
            Some("a2.jpg in “trip”"),
        ),
    ];
    for (way, does) in ways {
        for (what, files, question) in cases {
            let (_dir, root, mut core) = shelf(0);
            let before = on_disk(&root);
            for (folder, name) in files {
                core.browse_to(root.join(folder));
                settle(&mut core);
                core.browse_check(at(&core, name, 0), false);
            }
            core.browse_to(root.join("trip"));
            settle(&mut core);
            if what.contains("filtered") {
                filter(&mut core, "a1");
            }
            // The first three rows are in view, as the host says.
            let row = |row| At {
                version: core.browse_view().version,
                row,
            };
            core.browse_in_view(row(0), row(2), 100);
            core.browse_take_keys(false);
            core.effects.clear();
            does(&mut core);
            assert_eq!(asks(&mut core).as_deref(), question, "{what}, {way}");
            if question.is_some() {
                assert_eq!(
                    on_disk(&root),
                    before,
                    "{what}, {way}: not before the answer"
                );
                does(&mut core); // the key is held, or pressed once more
                assert_eq!(on_disk(&root), before);
                core.dialog_open = false;
                core.answer_delete_confirm(true);
                done(&mut core);
            }
            let now = on_disk(&root);
            let gone: Vec<_> = before
                .iter()
                .filter(|n| !now.contains(n))
                .cloned()
                .collect();
            let mut all: Vec<String> = files.iter().map(|(f, n)| format!("{f}/{n}")).collect();
            all.sort();
            assert_eq!(gone, all, "{what}, {way}");
        }
    }
}

/// Numbers that look like chance and are the same every time.
struct Dice(u64);

impl Dice {
    fn upto(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

/// Whatever somebody does with checks, filters and the list, an ordinary command has one answer, and the checks have no part in it.
#[test]
fn checks_have_no_part_in_an_ordinary_command() {
    for round in 0..40 {
        let answers = [0, 1, 5, 12].map(|checks| {
            let mut dice = Dice(round);
            let (_dir, root, mut core) = shelf(checks);
            for _ in 0..=dice.upto(5) {
                match dice.upto(6) {
                    0 => core.browse_to(root.join(["trip", "other", "third"][dice.upto(3)])),
                    1 => filter(&mut core, ["", "a", "1", "x"][dice.upto(4)]),
                    2 => core.browse_pick_none(),
                    3 => _ = core.browse_pick_all(),
                    4 => core.browse_take_keys(dice.upto(2) == 0),
                    _ => core.show_browse(dice.upto(2) == 0),
                }
                settle(&mut core);
            }
            core.effects.clear();
            press(&mut core, "F2");
            let rename = offered(&mut core);
            let words = core.file_commands();
            let ordinary = [
                &words.rename,
                &words.advanced_rename,
                &words.trash,
                &words.delete,
            ];
            (rename, ordinary.map(Clone::clone))
        });
        assert!(
            answers.iter().all(|a| a == &answers[0]),
            "round {round}: {answers:#?}"
        );
    }
}

/// A Live Photo with its edits, and two folders. `all`: All Files is on.
fn pair(all: bool) -> (tempfile::TempDir, PathBuf, AppCore) {
    let (still, movie) = crate::live_pair::tests::pair("01234567-89AB-CDEF-0123-456789ABCDEF");
    let (dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "other/c.jpg"]);
    std::fs::write(root.join("trip/live.heic"), still).unwrap();
    std::fs::write(root.join("trip/live.mov"), movie).unwrap();
    std::fs::write(root.join("trip/live.xmp"), "edits").unwrap();
    let mut core = viewing(&root, "trip", 0);
    core.native_toast = true;
    (core.rename_many.has_window, core.rename_many.has_dialog) = (true, true);
    core.browse_set_all_files(all);
    core.browse_to(root.join("trip"));
    core.browse_refresh();
    settle(&mut core);
    core.browse_take_keys(true);
    core.browse_focus(at(&core, "live.heic", 0));
    (dir, root, core)
}

/// Whoever begins with All Files on means exactly the blue rows, also when the list shows something else by the time it happens. And the other way round.
fn now_the_other_way(core: &mut AppCore, all: bool) {
    core.browse_set_all_files(!all);
    settle(core);
}

/// In the dialog for many.
fn live_becomes_pier(core: &mut AppCore) {
    let way = crate::rename_many::Way::Replace {
        find: "live".into(),
        with: "pier".into(),
        regex: false,
    };
    core.rename_ask(way, crate::rename_many::Extras::default());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !core.rename_view().is_some_and(|v| v.can_go) {
        assert!(std::time::Instant::now() < end, "no plan");
        core.tick();
    }
    core.rename_go();
}

/// R7. It's decided when the command is given: at Copy and not at Paste, when the field opens and not at Return, at the question and not at the Yes.
#[test]
fn what_goes_along_is_decided_when_the_command_is_given() {
    for all in [false, true] {
        let along = |root: &Path, name: &str| {
            let there = |ending: &str| root.join(format!("{name}.{ending}")).exists();
            assert!(there("heic"), "{:?}", on_disk(root));
            let both = [there("mov"), there("xmp")];
            assert_eq!(
                both,
                [!all; 2],
                "{name}, all files at first: {all}, {:?}",
                on_disk(root)
            );
        };
        // Copy, Paste in another folder.
        let (_dir, root, mut core) = pair(all);
        core.browse_copy_picked(false);
        let copied = core.effects.drain(..).find_map(|e| match e {
            CoreEffect::WriteClipboard(contract::ClipboardPayload::Files { files, .. }) => {
                Some(files)
            }
            _ => None,
        });
        now_the_other_way(&mut core, all);
        core.browse_to(root.join("other"));
        settle(&mut core);
        assert!(core.browse_paste(copied.unwrap(), false));
        done(&mut core);
        along(&root, "other/live");
        // The name in its row.
        let (_dir, root, mut core) = pair(all);
        let field = core.browse_named(at(&core, "live.heic", 0)).unwrap();
        now_the_other_way(&mut core, all);
        core.browse_rename_it(&field, "ferry").unwrap();
        done(&mut core);
        along(&root, "trip/ferry");
        // The dialog for many, with a file that changes meanwhile, so that it begins again.
        let (_dir, root, mut core) = pair(all);
        core.browse_rename_picked();
        now_the_other_way(&mut core, all);
        core.rename_window_looks_again();
        live_becomes_pier(&mut core);
        done(&mut core);
        along(&root, "trip/pier");
        // The question about two.
        let (_dir, root, mut core) = pair(all);
        core.browse_pick(at(&core, "a.jpg", 0), Pick::Toggle);
        core.browse_trash_picked();
        assert!(asks(&mut core).is_some());
        now_the_other_way(&mut core, all);
        core.dialog_open = false;
        core.answer_delete_confirm(true);
        done(&mut core);
        let left = on_disk(&root);
        assert!(!left.contains(&"trip/live.heic".to_string()));
        assert_eq!(left.contains(&"trip/live.mov".to_string()), all, "{left:?}");
    }
}

/// R7. By the photo it's never about rows, so what belongs to the photo goes along as ever, whatever the list shows beside it.
#[test]
fn beside_the_photo_all_files_changes_nothing() {
    for all in [false, true] {
        let (_dir, root, mut core) = pair(all);
        let photo =
            (0..core.source.len()).find(|&i| core.source.path(i).unwrap().ends_with("live.heic"));
        core.playlist.jump_to(photo.unwrap());
        shown(&mut core);
        core.browse_take_keys(false);
        core.handle(CoreEvent::MenuAction(Action::AdvancedRename));
        live_becomes_pier(&mut core);
        done(&mut core);
        for ending in ["heic", "mov", "xmp"] {
            assert!(
                root.join(format!("trip/pier.{ending}")).exists(),
                "{all} {:?}",
                on_disk(&root)
            );
        }
    }
}

/// R5. A filter or another folder takes rows away, and then they aren't selected any more. Nothing takes their place, not even when they're listed again.
#[test]
fn what_is_filtered_away_isnt_selected_any_more() {
    let (_dir, root, mut core) = shelf(12);
    let before = on_disk(&root);
    core.browse_take_keys(true);
    core.browse_focus(at(&core, "a1.jpg", 0));
    core.browse_pick(at(&core, "a2.jpg", 0), Pick::Toggle);
    for text in ["view", ""] {
        filter(&mut core, text);
        core.browse_take_keys(true);
        assert_eq!(core.browse_view().selected, 0, "{text:?}");
        core.handle(CoreEvent::MenuAction(Action::Delete));
        press(&mut core, "F2");
        assert_eq!((asks(&mut core), offered(&mut core)), (None, vec![]));
    }
    assert_eq!(on_disk(&root), before);
    // A single one is where somebody was in the list, so that very row is blue again (task #400).
    core.browse_focus(at(&core, "a1.jpg", 0));
    filter(&mut core, "view");
    assert_eq!(core.browse_view().selected, 0);
    filter(&mut core, "");
    core.browse_take_keys(true);
    press(&mut core, "F2");
    core.browse_name_picked();
    assert_eq!(core.browse_picked(), [root.join("trip/a1.jpg")]);
    // Among the checked files the blue rows are one thing, and the checked ones another.
    core.browse_to_checked();
    settle(&mut core);
    core.browse_take_keys(true);
    core.browse_focus(at(&core, "a1.jpg", 0));
    core.browse_pick(at(&core, "b1.jpg", 0), Pick::Toggle);
    press(&mut core, "F2");
    let mut both = offered(&mut core);
    both.sort();
    assert_eq!(both, ["a1.jpg", "b1.jpg"]);
    filter(&mut core, "a");
    assert_eq!(
        core.file_commands().rename_checked.title,
        "Rename 12 Checked Files…"
    );
    core.handle(CoreEvent::MenuAction(Action::RenameChecked));
    assert_eq!(offered(&mut core).len(), 12);
}

/// R9. What's checked while a command is at work stays out of it, and Undo brings back what that command took and no more.
#[test]
fn a_command_never_grows_after_it_was_given() {
    let (_dir, root, mut core) = shelf(4);
    let before = on_disk(&root);
    core.handle(CoreEvent::MenuAction(Action::DeleteSelected));
    assert!(asks(&mut core).is_some());
    // Somebody can still see the list behind the question, and a second window or a script may check one more.
    core.browse_check(at(&core, "a5.jpg", 0), false);
    core.dialog_open = false;
    core.answer_delete_confirm(true);
    core.browse_check(at(&core, "a6.jpg", 0), false);
    done(&mut core);
    let gone: Vec<_> = before
        .iter()
        .filter(|n| !root.join(n).exists())
        .cloned()
        .collect();
    assert_eq!(
        gone,
        ["other/b1.jpg", "other/b2.jpg", "trip/a1.jpg", "trip/a2.jpg"]
    );
    assert_eq!(core.browse_checked().count, 2);
    core.undo();
    done(&mut core);
    assert_eq!(on_disk(&root), before);
    assert_eq!(core.browse_checked().count, 6, "and they're checked again");
}

/// An archive is open, or nothing is. What's checked on the disk still is, and the commands that name it work, as Shift-V does. With something checked in the archive it's that.
#[test]
fn checked_files_are_there_with_an_archive_open_too() {
    let (_dir, _root, mut core) = shelf(4);
    let zip = std::sync::Arc::new(FakeArchive {
        names: vec!["p1.jpg".into(), "p2.jpg".into()],
        container: PathBuf::from("x.zip"),
    });
    core.rebuild_playlist(zip, PathBuf::from("x.zip"), None, false, 0);
    settle(&mut core);
    core.browse_take_keys(false);
    let says = |core: &AppCore| {
        let all = core.file_commands();
        [&all.rename_checked, &all.none].map(|c| (c.title.clone(), c.enabled))
    };
    let four = [
        ("Rename 4 Checked Files…".into(), true),
        ("Uncheck All 4 Files".into(), true),
    ];
    assert_eq!(says(&core), four);
    core.handle(CoreEvent::MenuAction(Action::RenameChecked));
    assert_eq!(offered(&mut core).len(), 4);
    core.click_selected(0, false);
    let page = [
        ("Rename Checked Files…".into(), false),
        ("Uncheck All".into(), true),
    ];
    assert_eq!(says(&core), page);
    core.handle(CoreEvent::MenuAction(Action::DeleteSelected));
    assert_eq!(
        (asks(&mut core), said(&core)),
        (None, "Only files can be moved or deleted".into())
    );
    core.handle(CoreEvent::MenuAction(Action::DeselectAll));
    assert_eq!(says(&core), four, "only the page's check is gone");
    core.handle(CoreEvent::MenuAction(Action::DeselectAll));
    assert_eq!(core.browse_checked().count, 0);
    core.undo();
    assert_eq!(core.browse_checked().count, 4);
}

/// R5. A folder that's open in the list, with a file in it selected. When somebody closes it, nothing is selected: Delete was about the whole folder then (Fabio,
/// 2026-12-31). When it's opened again, that very file is blue again. And with the left arrow somebody goes to the folder on purpose.
#[test]
fn closing_a_folder_never_selects_it() {
    let (_dir, root) = tree(&[
        "trip/a.jpg",
        "trip/sub/in1.jpg",
        "trip/sub/in2.jpg",
        "trip/sub/in3.jpg",
    ]);
    let before = on_disk(&root);
    for several in [false, true] {
        let mut core = viewing(&root, "trip", 0);
        core.native_toast = true;
        core.browse_take_keys(true);
        assert!(core.browse_set_open(at(&core, "sub", 0), true));
        settle(&mut core);
        core.browse_focus(at(&core, "in1.jpg", 0));
        if several {
            core.browse_pick(at(&core, "in2.jpg", 0), Pick::Toggle);
        }
        assert!(core.browse_set_open(at(&core, "sub", 0), false));
        assert_eq!(
            core.browse_view().selected,
            0,
            "at once, several: {several}"
        );
        settle(&mut core);
        assert_eq!(core.browse_view().selected, 0, "several: {several}");
        assert!(core.browse_picked().is_empty());
        for action in [Action::Delete, Action::Rename] {
            core.handle(CoreEvent::MenuAction(action));
        }
        assert_eq!((asks(&mut core), offered(&mut core)), (None, vec![]));
        assert_eq!(on_disk(&root), before);
        assert!(core.browse_set_open(at(&core, "sub", 0), true));
        settle(&mut core);
        let now: Vec<_> = core.browse_picked();
        let one = [root.join("trip/sub/in1.jpg")];
        assert_eq!(
            now,
            if several { &[][..] } else { &one[..] },
            "several: {several}"
        );
        // One inside and one outside: that one stays.
        core.browse_focus(at(&core, "in1.jpg", 0));
        core.browse_pick(at(&core, "a.jpg", 0), Pick::Toggle);
        core.browse_set_open(at(&core, "sub", 0), false);
        assert_eq!(core.browse_picked(), [root.join("trip/a.jpg")]);
        settle(&mut core);
        assert_eq!(core.browse_picked(), [root.join("trip/a.jpg")]);
        core.browse_set_open(at(&core, "sub", 0), true);
        settle(&mut core);
        // From inside, the left arrow goes to the folder, and a second one closes it. It stays selected.
        core.browse_focus(at(&core, "in3.jpg", 0));
        for open in [true, false] {
            press(&mut core, "Left");
            settle(&mut core);
            assert_eq!(
                core.browse_picked(),
                [root.join("trip/sub")],
                "open: {open}"
            );
        }
    }
}

/// R9. A checked photo that's deleted or filed by the photo, and comes back with Undo, is still checked. Armin, 2026-12-31: it wasn't when Undo came at once, before the next
/// photo was there, with the list open. Also when another folder is open by then. And one that wasn't checked isn't.
#[test]
fn undo_brings_a_single_photos_check_back() {
    let ways = [
        "at once",
        "with the next photo there",
        "with another folder open",
    ];
    for sort in [false, true] {
        for (way, when) in ways.iter().enumerate() {
            for checked in [true, false] {
                let about = format!("sort {sort}, {when}, checked {checked}");
                let (_dir, root, mut core) = shelf(2); // a1.jpg here, and one there
                core.settings.quick_sort[0].folder = Some(root.join("third"));
                if checked {
                    core.handle(CoreEvent::MenuAction(Action::ToggleSelected));
                }
                let count = core.browse_checked().count;
                assert_eq!(count, 2 + usize::from(checked), "{about}");
                match sort {
                    true => core.quick_sort_to_slot(0),
                    false => core.handle(CoreEvent::MenuAction(Action::Delete)),
                }
                done(&mut core);
                let gone = !root.join("trip/view.jpg").exists();
                assert!(gone, "{about}: {}", said(&core));
                if way > 0 {
                    core.flush_pending_delete();
                    let left = core.browse_checked().count;
                    assert_eq!(left, 2, "{about}: gone with the photo");
                }
                if way == 2 {
                    core.open_paths(vec![root.join("other")], None);
                }
                settle(&mut core);
                core.undo();
                done(&mut core);
                settle(&mut core);
                let back = root.join("trip/view.jpg").exists();
                assert!(back, "{about}: {}", said(&core));
                assert_eq!(core.browse_checked().count, count, "{about}");
                core.handle(CoreEvent::MenuAction(Action::RenameChecked));
                let names = offered(&mut core);
                assert_eq!(names.contains(&"view.jpg".into()), checked, "{about}");
            }
        }
    }
}

/// R6. The File menu says "Move 2 Checked Files to “best”", and while it's open that folder goes away. Then nothing is moved. It went into the listed folder.
#[test]
fn the_files_only_go_where_the_menu_said() {
    let (_dir, root, mut core) = shelf(0);
    std::fs::create_dir(root.join("trip/best")).unwrap();
    for name in ["b1.jpg", "b2.jpg"] {
        core.browse_to(root.join("other"));
        settle(&mut core);
        core.browse_check(at(&core, name, 0), false);
    }
    core.browse_to(root.join("trip"));
    settle(&mut core);
    core.browse_focus(at(&core, "best", 0));
    let titles = core.browse_put_checked_titles(None).unwrap();
    assert_eq!(titles[0], "Move 2 Checked Files to “best”");
    let to = core.browse_put_checked_to().unwrap();
    std::fs::remove_dir(root.join("trip/best")).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        core.browse_put_checked_titles(None).unwrap()[0],
        "Move 2 Checked Files Here"
    );
    let before = on_disk(&root);
    core.browse_put_checked(Some(&to), true);
    done(&mut core);
    assert_eq!(on_disk(&root), before);
    assert_eq!(
        core.browse_checked().count,
        2,
        "and they're still checked: {}",
        said(&core)
    );
}

/// Privacy: what somebody checks is in memory only, however they check it, and whatever they ask about it. No file changes, and nothing about it gets into the settings.
/// Only a command that's confirmed changes files.
#[test]
fn checking_files_writes_nothing_to_disk() {
    let everything = |root: &Path| -> Vec<_> {
        let walk = crate::walk::Walk::new(root, true, Box::new(|a, b| a.path().cmp(b.path())));
        let about = |p: PathBuf| {
            let m = std::fs::metadata(&p).unwrap();
            (p, m.len(), m.modified().unwrap())
        };
        walk.map(|e| about(e.into_path())).collect()
    };
    let (_dir, root, mut core) = shelf(0);
    let settings = |core: &AppCore| toml::to_string(&core.settings).unwrap();
    let before = (everything(&root), settings(&core));
    core.handle(CoreEvent::MenuAction(Action::ToggleSelected));
    core.handle(CoreEvent::MenuAction(Action::SelectAll));
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_check_all(core.browse_view().version);
    assert_eq!(core.browse_checked().count, 13);
    core.show_checked();
    settle(&mut core);
    core.browse_take_keys(false);
    for action in [Action::RenameChecked, Action::DeleteSelected] {
        core.handle(CoreEvent::MenuAction(action));
        offered(&mut core);
        core.dialog_open = false;
        core.answer_delete_confirm(false);
    }
    core.uncheck_all_files();
    core.undo();
    assert_eq!(core.browse_checked().count, 13);
    core.tick();
    assert!(everything(&root) == before.0, "a file has changed");
    assert_eq!(settings(&core), before.1);
}

/// What the menus cost that ask with every frame, with 10,000 rows and as many checks. By hand: `cargo test --release … what_the_menus_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn what_the_menus_cost() {
    let names: Vec<String> = (0..10_000).map(|n| format!("trip/{n:05}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, root) = tree(&names);
    let mut core = viewing(&root, "trip", 0);
    let measure = |what: &str, core: &mut AppCore, change: &mut dyn FnMut(&mut AppCore)| {
        let mut took: Vec<_> = (0..2000)
            .map(|_| {
                change(core);
                let begun = std::time::Instant::now();
                std::hint::black_box(core.file_commands());
                begun.elapsed()
            })
            .collect();
        took.sort();
        println!(
            "{what}: p50 {:?}, p95 {:?}, p99 {:?}",
            took[1000], took[1900], took[1980]
        );
    };
    let same: &mut dyn FnMut(&mut AppCore) = &mut |_| {};
    measure("nothing checked, one row", &mut core, same);
    core.select_all();
    measure("10,000 checked", &mut core, same);
    core.browse_take_keys(true);
    core.browse_pick_all();
    measure("and 10,000 rows selected", &mut core, same);
    core.show_browse(false);
    measure("with Browse closed", &mut core, same);
    core.show_browse(true);
    settle(&mut core);
    let mut row = 0;
    measure("another check each time", &mut core, &mut |core| {
        row = (row + 1) % 10_000;
        let version = core.browse_view().version;
        core.browse_check(At { version, row }, false);
    });
}
