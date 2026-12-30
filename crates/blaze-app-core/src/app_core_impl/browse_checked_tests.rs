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
    assert!(says.starts_with("Nothing is checked. Press V"), "{says}");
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
