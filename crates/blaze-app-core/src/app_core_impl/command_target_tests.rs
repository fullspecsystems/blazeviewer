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

/// Until the list has come to this. Its rows are made on another thread.
#[cfg(target_os = "macos")]
fn until(core: &mut AppCore, there: impl Fn(&AppCore) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !there(core) {
        assert!(
            std::time::Instant::now() < end,
            "it stays at {:?}",
            core.browse_picked()
        );
        core.tick_browse(core.now);
        std::thread::sleep(std::time::Duration::from_millis(1));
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
    // With a page checked as well. The menu and the bar are both about the four on the disk, and the question says so.
    core.click_selected(0, false);
    let page = [four[0].clone(), ("Uncheck All".into(), true)];
    assert_eq!(says(&core), page);
    for bar in [false, true] {
        match bar {
            true => core.browse_trash_checked(),
            false => core.handle(CoreEvent::MenuAction(Action::DeleteSelected)),
        }
        assert_eq!(asks(&mut core).as_deref(), Some("4 photos in 2 folders"));
        core.dialog_open = false;
        core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::ConfirmAnswered(false),
        ));
    }
    // Quick Sort asks nothing, so there it's what's checked in the archive, or nothing.
    assert!(core.checked_files().is_empty());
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

/// R8. The Trash refuses a file, somebody says Cancel to the question, and tries again. It's about the same file every time (Fabio, 2026-12-31).
#[test]
fn a_refused_file_stays_the_one_its_about() {
    for from_list in [true, false] {
        let (_dir, root) = tree(&["trip/a.jpg", "trip/b-stuck.jpg", "trip/c.jpg", "trip/d.jpg"]);
        let mut core = viewing(&root, "trip", 1);
        core.native_toast = true;
        core.browse_focus(at(&core, "b-stuck.jpg", 0));
        core.browse_take_keys(from_list);
        let before = on_disk(&root);
        for attempt in 0..3 {
            core.effects.clear();
            core.handle(CoreEvent::MenuAction(Action::Delete));
            let asked = asks(&mut core);
            let what = format!("from the list: {from_list}, attempt {attempt}");
            assert_eq!(asked.as_deref(), Some("b-stuck.jpg"), "{what}");
            core.dialog_open = false;
            core.handle(CoreEvent::DialogResolved(
                contract::DialogResult::ConfirmAnswered(false),
            ));
            for _ in 0..40 {
                core.now += std::time::Duration::from_millis(50);
                core.tick();
            }
            settle(&mut core);
            assert_eq!(
                core.browse_picked(),
                [root.join("trip/b-stuck.jpg")],
                "{what}"
            );
            assert_eq!(core.playlist.current(), Some(1), "{what}");
            assert_eq!(on_disk(&root), before, "{what}");
        }
    }
}

/// R9. Undo right after Delete, while somebody still looks at the file. It's never about the command before that (Armin, 2026-12-31).
#[test]
fn undo_never_reaches_past_a_delete_that_has_only_begun() {
    for from_list in [true, false] {
        let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c.jpg"]);
        let mut core = viewing(&root, "trip", 1);
        core.native_toast = true;
        core.browse_rename(at(&core, "a.jpg", 0), "z.jpg").unwrap();
        done(&mut core);
        settle(&mut core);
        let renamed = on_disk(&root);
        assert!(renamed.contains(&"trip/z.jpg".into()), "{renamed:?}");
        core.browse_focus(at(&core, "b.jpg", 0));
        core.browse_take_keys(from_list);
        crate::file_stamp::late::hold();
        core.handle(CoreEvent::MenuAction(Action::Delete));
        core.undo();
        assert_eq!(said(&core), "Still working on the last command");
        crate::file_stamp::late::let_go();
        assert_eq!(asks(&mut core), None);
        let now = on_disk(&root);
        assert!(now.contains(&"trip/z.jpg".into()), "{from_list}: {now:?}");
        assert_eq!(now.len(), 2, "{from_list}: {now:?}");
        core.undo();
        done(&mut core);
        assert_eq!(on_disk(&root), renamed, "{from_list}: now it's the delete");
    }
}

/// After a plain Delete nobody expects a question about deleting for good, so it says why it's asked (Armin, 2026-12-31). Whoever has chosen that isn't told.
#[test]
fn a_refusal_says_so_in_the_question() {
    let (_dir, root) = tree(&[
        "trip/a.jpg",
        "trip/b-stuck.jpg",
        "trip/c-nobin.jpg",
        "trip/d.jpg",
    ]);
    let says = |photo: usize, from_list: bool, action: Action| {
        let mut core = viewing(&root, "trip", photo);
        core.browse_focus(at(&core, ["a.jpg", "b-stuck.jpg", "c-nobin.jpg"][photo], 0));
        core.browse_take_keys(from_list);
        core.effects.clear();
        core.handle(CoreEvent::MenuAction(action));
        done(&mut core);
        std::mem::take(&mut core.effects)
            .into_iter()
            .find_map(|e| match e {
                CoreEffect::ShowDeleteConfirm {
                    to_trash, no_trash, ..
                } => Some((to_trash, no_trash)),
                _ => None,
            })
    };
    for photo in [1, 2] {
        for from_list in [true, false] {
            let what = format!("{photo}, from the list: {from_list}");
            assert_eq!(
                says(photo, from_list, Action::Delete),
                Some((false, true)),
                "{what}"
            );
        }
        assert_eq!(
            says(photo, false, Action::DeletePermanent),
            Some((false, false))
        );
    }
    let words = crate::batch::not_to_trash("3 photos", true);
    assert!(
        words.starts_with("3 photos can\u{2019}t be moved to the "),
        "{words}"
    );
    assert!(words.contains(". Delete them "), "{words}");
}

/// R8. Space is held for the photos, and somebody chooses Delete Permanently with the mouse. The question stands over the photo it names, and nothing goes on behind it.
#[test]
fn a_question_stands_over_the_photo_its_about() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c-nobin.jpg", "trip/d.jpg"]);
    for (photo, name, action) in [
        (0, "a.jpg", Action::DeletePermanent),
        (2, "c-nobin.jpg", Action::Delete),
    ] {
        let mut core = viewing(&root, "trip", photo);
        core.browse_take_keys(false);
        core.effects.clear();
        core.held.insert(crate::BlazeKey::Space, Action::Next);
        crate::file_stamp::late::hold();
        core.handle(CoreEvent::MenuAction(action));
        core.handle(CoreEvent::MenuAction(Action::Next));
        crate::file_stamp::late::let_go();
        assert_eq!(asks(&mut core).as_deref(), Some(name));
        assert_eq!(core.playlist.current(), Some(photo), "{name}");
        assert!(core.held.is_empty(), "{name}");
        for _ in 0..40 {
            core.now += std::time::Duration::from_millis(50);
            core.tick();
        }
        assert_eq!(core.playlist.current(), Some(photo), "{name}");
    }
}

/// R8. Whoever has gone on to another photo before the Trash refuses isn't taken back.
#[test]
fn a_refusal_takes_nobody_back() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b-stuck.jpg", "trip/c.jpg", "trip/d.jpg"]);
    let mut core = viewing(&root, "trip", 1);
    core.browse_focus(at(&core, "b-stuck.jpg", 0));
    core.browse_take_keys(true);
    core.handle(CoreEvent::MenuAction(Action::Delete));
    core.browse_take_keys(false);
    core.handle(CoreEvent::MenuAction(Action::Next));
    let on_screen = |core: &AppCore| {
        let path = core.playlist.current().and_then(|i| core.source.path(i));
        path.map(|p| crate::engine::file_name_of(&p.to_string_lossy()))
    };
    let there = on_screen(&core);
    assert_eq!(there.as_deref(), Some("d.jpg"));
    assert_eq!(asks(&mut core).as_deref(), Some("b-stuck.jpg"));
    assert_eq!(on_screen(&core), there);
}

/// R10. A file that somebody has locked in Finder. Nothing changes it, and the message says why. There's no question, as the system deletes such a one for nobody.
#[cfg(target_os = "macos")]
#[test]
fn a_locked_file_says_so() {
    let lock = |path: &Path, on: bool| {
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let flags = if on { libc::UF_IMMUTABLE } else { 0 };
        // SAFETY: the path ends in a zero, and it's a file of this test.
        assert_eq!(unsafe { libc::chflags(name.as_ptr(), flags as _) }, 0);
    };
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c.jpg"]);
    let locked = root.join("trip/b.jpg");
    lock(&locked, true);
    let before = on_disk(&root);
    // From the list the photo leaves the viewer at once, and the row goes on to the next one with it. The refusal can come before that or after it.
    for (from_list, went) in [(true, false), (true, true), (false, false)] {
        let mut core = viewing(&root, "trip", 1);
        core.native_toast = true;
        core.browse_focus(at(&core, "b.jpg", 0));
        core.browse_take_keys(from_list);
        core.handle(CoreEvent::MenuAction(Action::Delete));
        if went {
            until(&mut core, |core| core.browse_picked() != [locked.clone()]);
        }
        let asked = asks(&mut core);
        let why = "A file that's locked in Finder can't be changed.";
        assert_eq!(asked, None, "from the list: {from_list}");
        assert!(said(&core).ends_with(why), "{}", said(&core));
        until(&mut core, |core| core.browse_picked() == [locked.clone()]);
        assert_eq!(core.playlist.current(), Some(1));
        core.browse_rename(at(&core, "b.jpg", 0), "new.jpg")
            .unwrap();
        done(&mut core);
        assert!(said(&core).ends_with(why), "{}", said(&core));
        assert_eq!(on_disk(&root), before);
    }
    lock(&locked, false);
}

/// R10. In a folder that can only be looked at, the Trash asks as on a drive without one, since nobody knows that before. When Delete fails as well, the message says why
/// (Fabio, 2026-12-31), and so it does for a new name.
#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_changed_says_so() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: it only asks who this is. For root nothing is read-only.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c.jpg"]);
    let mode = |mode| std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(root.join("trip"), mode(0o555)).unwrap();
    let before = on_disk(&root);
    let why = "Nothing in that folder can be changed.";
    for from_list in [true, false] {
        let mut core = viewing(&root, "trip", 1);
        core.native_toast = true;
        core.browse_focus(at(&core, "b.jpg", 0));
        core.browse_take_keys(from_list);
        core.handle(CoreEvent::MenuAction(Action::Delete));
        assert_eq!(asks(&mut core).as_deref(), Some("b.jpg"));
        core.dialog_open = false;
        core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::ConfirmAnswered(true),
        ));
        done(&mut core);
        assert!(said(&core).ends_with(why), "{from_list}: {}", said(&core));
        assert_eq!(core.playlist.current(), Some(1));
        core.browse_rename(at(&core, "b.jpg", 0), "new.jpg")
            .unwrap();
        done(&mut core);
        assert!(said(&core).ends_with(why), "{from_list}: {}", said(&core));
        assert_eq!(on_disk(&root), before);
    }
    std::fs::set_permissions(root.join("trip"), mode(0o755)).unwrap();
}

/// R10. The pages of a PDF or the photos in an archive have no name to change and no way to the Trash, so with one of them blue the menu offers neither, and a key says so.
#[test]
fn what_isnt_a_file_isnt_offered_as_one() {
    let (_dir, _root, mut core) = shelf(0);
    let zip = std::sync::Arc::new(FakeArchive {
        names: vec!["p1.jpg".into(), "p2.jpg".into(), "p3.jpg".into()],
        container: PathBuf::from("x.zip"),
    });
    core.rebuild_playlist(zip, PathBuf::from("x.zip"), None, false, 0);
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    core.browse_take_keys(true);
    for rows in [1, 2] {
        core.browse_focus(at(&core, "p1.jpg", 0));
        if rows == 2 {
            core.browse_pick(at(&core, "p2.jpg", 0), Pick::Toggle);
        }
        assert_eq!(core.browse_view().selected, rows);
        let all = core.file_commands();
        for command in [&all.rename, &all.advanced_rename, &all.trash] {
            assert!(!command.enabled, "{rows}: {}", command.title);
        }
        assert!(all.check.enabled, "it can be checked");
        for (action, says) in [
            (Action::Delete, "Only files can be moved or deleted"),
            (
                Action::Rename,
                if rows == 1 {
                    "Only files and folders can be renamed"
                } else {
                    "Nothing here can be renamed"
                },
            ),
        ] {
            core.toast_native = None;
            core.handle(CoreEvent::MenuAction(action));
            assert_eq!((asks(&mut core), offered(&mut core)), (None, vec![]));
            assert_eq!(said(&core), says, "{rows}");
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

/// Somebody has opened a Live Photo's movie by itself, so it has a place beside its photo for a while. It still belongs to the photo. The same with edits
/// that Blaze knows as a text since somebody has read them.
#[test]
fn what_was_opened_by_itself_still_belongs_to_its_photo() {
    let (_dir, root, mut core) = pair(false);
    crate::text_file::proven::look(&root.join("trip/live.xmp"));
    let paths = ["live.heic", "live.mov", "live.xmp", "a.jpg"].map(|n| root.join("trip").join(n));
    core.scan_root = Some(root.join("trip"));
    core.source = Arc::new(FsSource::new(paths.to_vec()));
    let along = core.along(false, &[&paths[0]]);
    assert!(along.takes(&paths[1]) && along.takes(&paths[2]));
    // Also among files that somebody has picked one by one.
    core.scan_root = None;
    let along = core.along(false, &[&paths[0]]);
    assert!(along.takes(&paths[1]) && along.takes(&paths[2]));
}

/// A photo and its notes are viewed side by side, and only the photo is copied. Then the viewer goes to another folder. Paste means what Copy meant.
#[test]
fn paste_means_what_was_copied_then() {
    for moving in [false, true] {
        let (_dir, root) = tree(&[
            "trip/dog.jpg",
            "trip/dog.txt",
            "trip/cat.jpg",
            "other/c.jpg",
        ]);
        let mut core = viewing(&root, "trip", 0);
        let both = ["dog.jpg", "dog.txt", "cat.jpg"].map(|n| root.join("trip").join(n));
        core.scan_root = None;
        core.source = Arc::new(FsSource::new(both.to_vec()));
        core.playlist = Playlist::new(3, 0);
        core.browse_set_all_files(false);
        core.browse_to(root.join("trip"));
        core.browse_refresh();
        settle(&mut core);
        core.browse_take_keys(true);
        core.browse_focus(at(&core, "dog.jpg", 0));
        core.browse_copy_picked(false);
        assert_eq!(core.browse.copied, [both[0].clone()]);
        core.source = Arc::new(FsSource::new(vec![root.join("other/c.jpg")]));
        core.playlist = Playlist::new(1, 0);
        core.scan_root = Some(root.join("other"));
        core.browse_to(root.join("other"));
        settle(&mut core);
        assert!(core.browse_paste(vec![both[0].clone()], moving));
        done(&mut core);
        assert!(root.join("other/dog.jpg").exists());
        assert!(!root.join("other/dog.txt").exists(), "{moving}");
    }
}

/// The window for new names is open, and the folder gets another name meanwhile. The notes beside the photo are still not what somebody has asked about.
#[test]
fn the_rename_window_remembers_what_stays_when_the_folder_is_renamed() {
    let mut along = crate::quick_sort::Along {
        apart: Arc::new([PathBuf::from("/A/dog.txt")].into()),
        ..Default::default()
    };
    let new = |p: &Path| Some(Path::new("/B").join(p.strip_prefix("/A").ok()?));
    along.follow(new);
    assert!(!along.takes(Path::new("/B/dog.txt")) && along.takes(Path::new("/B/dog.xmp")));
}
