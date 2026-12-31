use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::settle;
use super::*;
use crate::browse::At;

fn names(core: &AppCore) -> Vec<String> {
    let rows = 0..core.browse_view().rows;
    rows.map(|r| core.browse_row(r).unwrap().name).collect()
}

fn row(core: &AppCore, name: &str) -> At {
    let row = names(core).iter().position(|n| n == name).expect(name);
    At {
        version: core.browse_view().version,
        row,
    }
}

/// Files from three folders, checked in the viewer and in Browse.
fn gathered() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&[
        "trip/a.jpg",
        "trip/b.jpg",
        "trip/day 1/c.jpg",
        "trip/day 2/d.jpg",
        "trip/day 2/e.jpg",
    ]);
    let mut core = viewing(&root, "trip", 0);
    core.dispatch_action(Action::ToggleSelected); // a.jpg, by the photo
    for (folder, file) in [("trip/day 2", "e.jpg"), ("trip/day 1", "c.jpg")] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        let at = row(&core, file);
        assert!(core.browse_check(at, false));
    }
    core.browse_to(root.join("trip"));
    settle(&mut core);
    (dir, root, core)
}

/// "How do we select checked items?" (the owner, 2026-12-29): all of them are in one list, whatever folder they're in, and there they can be selected,
/// opened, renamed and deleted like any others.
#[test]
fn the_checked_files_are_a_list_of_their_own() {
    let (_dir, root, mut core) = gathered();
    assert_eq!(core.browse_checked().count, 3);
    assert!(!core.browse_checked().here);
    core.browse_to_checked();
    settle(&mut core);
    let view = core.browse_view();
    assert!(view.is_checked_list && view.folder.is_none() && !view.can_go_up);
    assert_eq!(view.title, "Checked");
    assert_eq!(names(&core), ["a.jpg", "c.jpg", "e.jpg"]);
    let folders: Vec<String> = (0..3).map(|r| core.browse_row(r).unwrap().folder).collect();
    assert_eq!(folders, ["trip", "day 1", "day 2"]);
    assert_eq!((view.checked, core.browse_checked().folders), (3, 3));
    assert!(core.browse_row(0).unwrap().here, "a.jpg is on screen");
    // Select them all, and they're what the commands are about.
    core.browse_take_keys(true);
    core.browse_pick_all();
    let picked = core.picked_paths().0;
    let want = ["trip/a.jpg", "trip/day 1/c.jpg", "trip/day 2/e.jpg"];
    assert_eq!(picked, want.map(|f| root.join(f)));
    assert_eq!(core.browse_view().opens, "View 3 Files");
    core.browse_view_picked();
    settle(&mut core);
    // Back leads to where somebody was, and so on back to the folder.
    core.browse_to_checked();
    core.browse_to_checked();
    settle(&mut core);
    assert!(core.browse_back());
    settle(&mut core);
    assert!(!core.browse_checked().here);
}

/// Unchecked there, a file leaves the list. The entry's x takes all checks away, in every folder, and Undo brings them back.
#[test]
fn unchecking_and_undoing_that() {
    let (_dir, root, mut core) = gathered();
    core.browse_to_checked();
    settle(&mut core);
    let at = row(&core, "c.jpg");
    core.browse_check(at, false);
    settle(&mut core);
    assert_eq!(names(&core), ["a.jpg", "e.jpg"]);
    core.uncheck_all_files();
    settle(&mut core);
    assert_eq!(core.browse_checked().count, 0);
    assert!(names(&core).is_empty() && core.selection.is_empty());
    let says = core
        .browse_view()
        .trouble
        .expect("how something gets there");
    let key = core.browse_check_key().unwrap();
    assert_eq!(
        says,
        format!("Nothing is checked. Press {key} to check a file.")
    );
    let view = core.browse_view();
    assert_eq!((&*view.opens, view.can_view), ("View Files", false));
    core.undo();
    settle(&mut core);
    assert_eq!(names(&core), ["a.jpg", "e.jpg"]);
    assert!(core.is_selected(0), "the viewer has a.jpg");
    core.browse_to(root.join("trip/day 2"));
    settle(&mut core);
    let at = row(&core, "e.jpg");
    assert!(core.browse_row(at.row).unwrap().checked);
}

/// Shift-V means the same wherever somebody is, and a second one leads back.
#[test]
fn shift_v_shows_them_from_anywhere() {
    let (_dir, _root, mut core) = gathered();
    for keys in [true, false] {
        core.browse_take_keys(keys);
        core.dispatch_action(Action::ShowSelected);
        assert!(core.browse_checked().here, "{keys}");
        core.dispatch_action(Action::ShowSelected);
        assert!(!core.browse_checked().here && core.browse_visible());
    }
    core.show_browse(false);
    core.dispatch_action(Action::ShowSelected);
    assert!(core.browse_checked().here && core.browse_visible());
    core.dispatch_action(Action::ShowSelected);
    assert!(!core.browse_visible(), "it was closed before");
}

/// Going on in the viewer leaves the list alone, and the same files stay the same list.
#[test]
fn the_list_stays_while_the_viewer_goes_on() {
    let (_dir, root, mut core) = gathered();
    core.browse_to_checked();
    settle(&mut core);
    let version = core.browse_view().version;
    // A click on one from another folder has the viewer go there.
    let at = row(&core, "e.jpg");
    assert!(core.browse_click(at));
    for _ in 0..3 {
        core.tick();
    }
    assert!(core.browse_checked().here);
    core.open_paths(vec![root.join("trip/day 1")], None);
    settle(&mut core);
    assert!(core.browse_checked().here);
    assert_eq!(names(&core), ["a.jpg", "c.jpg", "e.jpg"]);
    assert!(core.browse_view().version >= version);
    assert!(core.browse_new_folder().is_err());
}

#[test]
fn the_folder_they_have_in_common() {
    let all = |f: &[&str]| {
        let set = f.iter().map(Path::new).collect();
        common(&set).display().to_string()
    };
    assert_eq!(all(&["/p/trip/day 1", "/p/trip/day 2"]), "/p/trip");
    assert_eq!(all(&["/p/trip", "/p/trip/day 2"]), "/p/trip");
    assert_eq!(all(&["/p/trip", "/p/trip 2"]), "/p");
    assert_eq!(all(&["/p/trip"]), "/p/trip");
    assert_eq!(all(&[]), "");
}

// ── The commands beside the photo mean all of them (task #385, the owner, 2026-12-30) ──

fn done(core: &mut AppCore) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while core.batch_running() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end, "it never ended");
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
    settle(core);
}

fn said(core: &AppCore) -> String {
    let toast = core.toast_native.as_ref();
    toast.map(|t| t.message.clone()).unwrap_or_default()
}

fn asked(core: &mut AppCore) -> Option<(String, bool, bool)> {
    let effects = std::mem::take(&mut core.effects);
    effects.into_iter().find_map(|e| match e {
        contract::CoreEffect::ShowDeleteConfirm {
            name,
            many,
            to_trash,
            ..
        } => Some((name, many, to_trash)),
        _ => None,
    })
}

fn answer(core: &mut AppCore, yes: bool) {
    core.dialog_open = false; // the host has closed it
    let answer = contract::DialogResult::ConfirmAnswered(yes);
    core.handle(contract::CoreEvent::DialogResolved(answer));
}

/// Three in three folders, and the photo has the keys. `three` of a kind: what's there and what isn't.
fn beside_the_photo() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root, mut core) = gathered();
    core.native_toast = true;
    core.persist_prefs = false;
    core.browse_take_keys(false);
    core.effects.clear();
    (dir, root, core)
}

#[test]
fn the_number_beside_the_photo_is_that_of_the_list() {
    let (_dir, root, mut core) = beside_the_photo();
    assert_eq!(core.checked_count(), core.browse_checked().count);
    assert_eq!(core.checked_count(), 3);
    assert_eq!(
        core.file_commands().rename_checked.title,
        "Rename 3 Checked Files…"
    );
    assert_eq!(core.selection_words(), "3 photos");
    assert_eq!(core.checked_elsewhere_words(), "2 in other folders");
    assert_eq!(core.selection_count_here(), Some(3));
    assert_eq!(
        core.selection.len(),
        1,
        "the panel shows those of its folder"
    );
    // In a folder without any.
    core.open_paths(vec![root.join("trip/day 1")], None);
    settle(&mut core);
    core.dispatch_action(Action::ToggleSelected);
    settle(&mut core);
    assert_eq!(
        core.checked_count(),
        2,
        "c.jpg was the only one, and isn't any more"
    );
    assert_eq!(core.checked_elsewhere_words(), "In other folders");
    assert!(core.can_act_on_selected() && core.selection_state().count == 2);
    // Uncheck All leaves none, and Undo brings them all back.
    core.deselect_all();
    assert_eq!(
        (core.checked_count(), core.can_act_on_selected()),
        (0, false)
    );
    core.undo();
    assert_eq!(core.checked_count(), 2);
}

/// Nobody has the other two in view, so it says how many there are and in how many folders before anything leaves.
#[test]
fn deleting_them_says_in_how_many_folders() {
    let (_dir, root, mut core) = beside_the_photo();
    let files = ["trip/a.jpg", "trip/day 1/c.jpg", "trip/day 2/e.jpg"].map(|f| root.join(f));
    let there = || files.iter().filter(|f| f.exists()).count();
    core.trash_selected();
    let question = ("3 photos in 3 folders".to_string(), true, true);
    assert_eq!(asked(&mut core), Some(question.clone()));
    assert!(!core.batch_running());
    answer(&mut core, false);
    done(&mut core);
    assert_eq!(
        (there(), core.checked_count()),
        (3, 3),
        "No leaves everything"
    );
    core.trash_selected();
    assert_eq!(asked(&mut core), Some(question));
    answer(&mut core, true);
    done(&mut core);
    assert_eq!((there(), core.checked_count()), (0, 0));
    assert!(root.join("trip/day 2/d.jpg").exists() && root.join("trip/b.jpg").exists());
    // Only the Mac's made-up Trash gives anything back.
    if cfg!(target_os = "macos") {
        core.undo();
        done(&mut core);
        assert_eq!(there(), 3);
        assert_eq!(core.checked_count(), 3, "checked, as they were");
    }
}

/// Everybody sees those, so there's no question, as ever.
#[test]
fn deleting_the_checked_ones_in_view_asks_nothing() {
    let (_dir, root, mut core) = beside_the_photo();
    core.uncheck_all_files();
    core.dispatch_action(Action::ToggleSelected);
    core.effects.clear();
    core.trash_selected();
    assert_eq!(asked(&mut core), None);
    done(&mut core);
    assert!(!root.join("trip/a.jpg").exists());
    assert!(root.join("trip/day 1/c.jpg").exists() && root.join("trip/day 2/e.jpg").exists());
}

#[test]
fn the_commands_for_checked_files_mean_all_of_them() {
    let (_dir, root, mut core) = beside_the_photo();
    let to = root.join("keepers");
    core.settings.quick_sort[0] = crate::quick_sort::QuickSortSlot {
        folder: Some(to.clone()),
        label: String::new(),
        mode: crate::quick_sort::SortMode::Move,
    };
    core.sort_selected(0);
    assert_eq!(
        asked(&mut core),
        None,
        "moving can be undone, so nobody is asked"
    );
    done(&mut core);
    assert_eq!(said(&core), "3 photos moved to keepers");
    let mut names: Vec<_> = std::fs::read_dir(&to)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["a.jpg", "c.jpg", "e.jpg"]);
    core.undo();
    done(&mut core);
    assert!(root.join("trip/day 2/e.jpg").exists() && root.join("trip/a.jpg").exists());
    assert_eq!(core.checked_count(), 3);
    core.dispatch_action(Action::RenameChecked);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while core.rename_view().is_none_or(|v| v.rows == 0) && std::time::Instant::now() < end {
        core.tick();
    }
    let view = core.rename_view().expect("the list for many");
    assert_eq!((view.title.as_str(), view.rows), ("Rename 3 Files", 3));
}

/// What's in an archive is only known in there, and its commands are about that. Files on disk aren't touched from in there.
#[test]
fn in_an_archive_its_only_whats_in_there() {
    let (_dir, _root, core) = beside_the_photo();
    let mut selection = core.selection;
    assert_eq!(selection.not_in_the_deck(|i| i.to_string()).len(), 3);
    selection.arrive(
        crate::selection::Deck::Packed,
        std::path::Path::new("/made/up.zip"),
        std::iter::empty,
    );
    assert!(selection.not_in_the_deck(|i| i.to_string()).is_empty());
}

/// The checked files of several folders go into the one that somebody is in, or into the one that's selected, as the new one is right after New Folder.
#[test]
fn what_is_checked_is_brought_together() {
    let files = ["trip/a.jpg", "trip/b.jpg", "other/c.jpg", "best/d.jpg"];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    let titles = |core: &AppCore| core.browse_put_checked_titles(None);
    assert_eq!(titles(&core), None, "nothing is checked");
    let check = |core: &mut AppCore, folder: &str, name: &str| {
        core.browse_to(root.join(folder));
        settle(core);
        assert!(core.browse_check(row(core, name), false));
    };
    check(&mut core, "trip", "a.jpg");
    assert_eq!(titles(&core), None, "it's in here already");
    check(&mut core, "other", "c.jpg");
    check(&mut core, "best", "d.jpg");
    let here = ["Move 2 Checked Files Here", "Copy 2 Checked Files Here"];
    assert_eq!(titles(&core).unwrap(), here, "one is in here already");
    assert!(core.browse_put_checked(None, false));
    done(&mut core);
    let there = |folder: &str| {
        let files = std::fs::read_dir(root.join(folder)).unwrap();
        let mut names: Vec<_> = files
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    assert_eq!(there("best"), ["a.jpg", "c.jpg", "d.jpg"]);
    assert_eq!(
        (there("trip"), there("other")),
        (
            vec!["a.jpg".into(), "b.jpg".into()],
            vec!["c.jpg".to_string()]
        )
    );
    // They're still checked, for whatever else somebody wants to do with them (the owner, 2026-12-30).
    assert_eq!(core.browse_checked().count, 3);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    assert!(core.browse_check(row(&core, "a.jpg"), false));
    // A new folder is selected, and that's where they go.
    core.browse_to(root.clone());
    settle(&mut core);
    core.browse_new_folder().unwrap();
    done(&mut core);
    let new = crate::folder_work::UNTITLED;
    let to_new = ["Move", "Copy"].map(|verb| format!("{verb} 2 Checked Files to “{new}”"));
    assert_eq!(titles(&core).unwrap(), to_new);
    assert!(core.browse_put_checked(None, true));
    done(&mut core);
    assert_eq!(there(new), ["c.jpg", "d.jpg"]);
    assert_eq!(
        (there("best"), there("other").len()),
        (vec!["a.jpg".into(), "c.jpg".into()], 0)
    );
    core.undo();
    done(&mut core);
    assert_eq!(there("other"), ["c.jpg"]);
    assert_eq!(core.browse_checked().count, 2, "and they're checked again");
    // Into any folder that somebody points at.
    let best = root.join("best");
    let to_best = core.browse_put_checked_titles(Some(&best)).unwrap();
    assert_eq!(to_best[0], "Move 1 Checked File to “best”");
    // Among the checked ones there's no folder to bring them to.
    core.browse_to_checked();
    settle(&mut core);
    assert_eq!(titles(&core), None);
}

/// What was checked before a copy still is, and after its Undo as well.
#[test]
fn a_copy_and_its_undo_leave_the_checks_alone() {
    let (_dir, root) = tree(&["trip/a.jpg", "other/c.jpg", "best/d.jpg"]);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    for (folder, name) in [("trip", "a.jpg"), ("other", "c.jpg")] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        assert!(core.browse_check(row(&core, name), false));
    }
    core.browse_to(root.join("best"));
    settle(&mut core);
    assert!(core.browse_put_checked(None, false));
    done(&mut core);
    assert!(root.join("best/c.jpg").exists());
    assert_eq!(core.browse_checked().count, 2);
    core.undo();
    done(&mut core);
    assert!(!root.join("best/c.jpg").exists() && root.join("other/c.jpg").exists());
    assert_eq!(core.browse_checked().count, 2);
}

/// A renamed file has a pencil beside the message, and a new folder one of its own. Both had the folder with the arrow, as if something had gone into it.
#[test]
fn a_new_name_and_a_new_folder_have_their_own_signs() {
    use crate::ToastIcon;
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "best/d.jpg"]);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.native_toast = true;
    let sign = |core: &AppCore| core.toast_native.as_ref().map(|t| t.icon);
    let a = row(&core, "a.jpg");
    core.browse_rename(a, "Harbour.jpg").unwrap();
    done(&mut core);
    assert_eq!(said(&core), "Renamed to Harbour.jpg");
    assert_eq!(sign(&core), Some(ToastIcon::Renamed));
    core.browse_new_folder().unwrap();
    done(&mut core);
    assert_eq!(sign(&core), Some(ToastIcon::NewFolder), "{}", said(&core));
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let b = row(&core, "b.jpg");
    assert!(core.browse_check(b, false));
    assert!(core.browse_put_checked(Some(&root.join("best")), true));
    done(&mut core);
    assert_eq!(sign(&core), Some(ToastIcon::Sorted), "{}", said(&core));
}

/// The bar with the buttons. "Here" is the folder that's listed, also with another one selected in it.
#[test]
fn the_bar_is_about_all_that_is_checked() {
    let files = ["trip/a.jpg", "trip/in/x.jpg", "other/c.jpg", "best/d.jpg"];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    assert_eq!(core.browse_checked_bar(), None);
    for (folder, name) in [("trip", "a.jpg"), ("other", "c.jpg")] {
        core.browse_to(root.join(folder));
        settle(&mut core);
        assert!(core.browse_check(row(&core, name), false));
    }
    let bar = |core: &AppCore| core.browse_checked_bar().unwrap();
    let title = |n: &str, to: &str| ["Move", "Copy"].map(|v| format!("{v} {n} to “{to}”"));
    assert_eq!(bar(&core).says, "2 checked");
    assert_eq!(
        bar(&core).trash,
        format!("Move 2 Checked Files to {}", crate::batch::TRASH)
    );
    assert_eq!(
        bar(&core).put,
        Some(title("1 Checked File", "other")),
        "one is in here already"
    );
    core.browse_to(root.join("trip"));
    settle(&mut core);
    core.browse_focus(row(&core, "in"));
    assert_eq!(
        bar(&core).put,
        Some(title("1 Checked File", "trip")),
        "and not into the selected one"
    );
    core.browse_to_checked();
    settle(&mut core);
    assert!(!bar(&core).here && bar(&core).put.is_none());
    core.browse_to(root.join("best"));
    settle(&mut core);
    assert!(bar(&core).here && core.browse_put_checked_here(true));
    done(&mut core);
    assert!(root.join("best/a.jpg").exists() && root.join("best/c.jpg").exists());
    assert_eq!(
        core.browse_checked_bar(),
        None,
        "what has been moved isn't checked any more"
    );
}

/// The trash button asks before it takes several, wherever they are.
#[test]
fn the_bars_trash_asks_about_several() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/c.jpg"]);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    for name in ["a.jpg", "b.jpg"] {
        assert!(core.browse_check(row(&core, name), false));
    }
    core.browse_trash_checked();
    assert!(core.dialog_open && root.join("trip/a.jpg").exists());
    core.handle(contract::CoreEvent::DialogResolved(
        contract::DialogResult::ConfirmAnswered(true),
    ));
    done(&mut core);
    assert!(!root.join("trip/a.jpg").exists() && !root.join("trip/b.jpg").exists());
    core.dialog_open = false; // the host has closed it
    assert!(core.browse_check(row(&core, "c.jpg"), false));
    assert_eq!(core.browse_checked().count, 1);
    core.browse_trash_checked();
    assert!(
        !core.dialog_open,
        "one goes at once, and Undo brings it back"
    );
    done(&mut core);
    assert!(!root.join("trip/c.jpg").exists());
}
