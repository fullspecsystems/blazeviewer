// A box is one run of rows more often than not, and that's what the brackets are for.
#![allow(clippy::single_range_in_vec_init)]

use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{filter, focused, rows, settle, shown};
use super::super::browse_keys::tests::press;
use super::*;
use crate::browse::Layout;
use crate::contract::CoreEffect;

const FILES: [&str; 8] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/c.jpg",
    "trip/d.jpg",
    "trip/lake.jpg",
    "trip/in/x.jpg",
    "trip/out/y.jpg",
    "other/z.jpg",
];

fn at(core: &AppCore, name: &str) -> At {
    let row = rows(core).iter().position(|n| n == name);
    At {
        version: core.browse_view().version,
        row: row.unwrap_or_else(|| panic!("{name} isn't listed")),
    }
}

pub(in crate::app_core_impl) fn selected(core: &AppCore) -> Vec<String> {
    let rows = (0..core.browse_view().rows).filter_map(|r| core.browse_row(r));
    let names: Vec<String> = rows.filter(|r| r.selected).map(|r| r.name).collect();
    assert_eq!(names.len(), core.browse_view().selected);
    names
}

pub(in crate::app_core_impl) fn toggle(core: &mut AppCore, name: &str) {
    assert!(core.browse_pick(at(core, name), Pick::Toggle));
}

fn through(core: &mut AppCore, name: &str, keep: bool) {
    assert!(core.browse_pick(at(core, name), Pick::Through { keep }));
}

/// What was asked to be opened.
pub(in crate::app_core_impl) fn opened(core: &mut AppCore) -> Option<Vec<PathBuf>> {
    let effects = std::mem::take(&mut core.effects);
    effects.into_iter().find_map(|e| match e {
        CoreEffect::BeginDirScan { source, .. } => Some(match source {
            blaze_core::open::Source::Scan { roots, .. } => roots,
            other => panic!("{other:?}"),
        }),
        _ => None,
    })
}

/// The viewer has another folder.
pub(in crate::app_core_impl) fn view_folder(core: &mut AppCore, folder: &Path) {
    let files = std::fs::read_dir(folder).unwrap();
    let files = files.map(|e| e.unwrap().path()).collect();
    let deck = Arc::new(FsSource::new(files));
    core.browse.strayed = true;
    core.rebuild_playlist(
        deck,
        folder.to_path_buf(),
        Some(folder.to_path_buf()),
        false,
        0,
    );
    core.displayed_item = core.playlist.current();
    settle(core);
}

/// Command-click takes one in or out, Shift-click everything on the way, and a plain click is about one row. Only that one
/// changes what the viewer shows.
#[test]
fn clicks_select_as_in_finder() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    assert_eq!(
        rows(&core),
        ["in", "out", "a.jpg", "b.jpg", "c.jpg", "d.jpg", "lake.jpg"]
    );
    core.browse_click(at(&core, "a.jpg"));
    let (target, deck) = (core.target_item, core.source.clone());
    toggle(&mut core, "c.jpg");
    assert_eq!(selected(&core), ["a.jpg", "c.jpg"]);
    toggle(&mut core, "out");
    assert_eq!(selected(&core), ["out", "a.jpg", "c.jpg"]);
    toggle(&mut core, "a.jpg");
    assert_eq!(selected(&core), ["out", "c.jpg"]);
    // From the last one that was clicked, though it isn't selected any more. What else is selected stays.
    through(&mut core, "b.jpg", true);
    assert_eq!(selected(&core), ["out", "a.jpg", "b.jpg", "c.jpg"]);
    // The range ends somewhere else now, and what it had taken in is let go of.
    through(&mut core, "in", true);
    assert_eq!(selected(&core), ["in", "out", "a.jpg", "c.jpg"]);
    // In Explorer nothing else stays.
    through(&mut core, "b.jpg", false);
    assert_eq!(selected(&core), ["a.jpg", "b.jpg"]);
    assert_eq!(core.target_item, target, "the viewer hasn't moved");
    assert!(Arc::ptr_eq(&core.source, &deck) && opened(&mut core).is_none());
    // Down to one, that's where the arrows go on from. Down to none, nothing is selected.
    toggle(&mut core, "b.jpg");
    assert_eq!(
        (selected(&core), focused(&core).as_deref()),
        (vec!["a.jpg".into()], Some("a.jpg"))
    );
    toggle(&mut core, "a.jpg");
    assert_eq!((selected(&core), focused(&core)), (vec![], None));
    core.browse_click(at(&core, "d.jpg"));
    assert_eq!(selected(&core), ["d.jpg"]);
}

#[test]
fn shift_with_the_arrows_selects_and_shows_nothing() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_click(at(&core, "b.jpg"));
    let target = core.target_item;
    for _ in 0..2 {
        press(&mut core, "Shift+Down");
    }
    assert_eq!(selected(&core), ["b.jpg", "c.jpg", "d.jpg"]);
    for _ in 0..3 {
        press(&mut core, "Shift+Up");
    }
    assert_eq!(
        selected(&core),
        ["a.jpg", "b.jpg"],
        "back, and on the other side"
    );
    press(&mut core, "Shift+End");
    assert_eq!(selected(&core), ["b.jpg", "c.jpg", "d.jpg", "lake.jpg"]);
    press(&mut core, "Shift+Down");
    assert_eq!(selected(&core).len(), 4, "there's no row below");
    assert_eq!(core.target_item, target);
    // A step without Shift is about one row again, from where the range had ended.
    press(&mut core, "Up");
    assert_eq!(selected(&core), ["d.jpg"]);
    // In the grid the rows are lines.
    core.browse_set_layout(Layout::Grid);
    core.browse_set_columns(3);
    settle(&mut core);
    core.browse_click(at(&core, "out"));
    press(&mut core, "Shift+Down");
    assert_eq!(selected(&core), ["out", "a.jpg", "b.jpg", "c.jpg"]);
    press(&mut core, "Shift+Left");
    assert_eq!(selected(&core), ["out", "a.jpg", "b.jpg"]);
}

/// The viewer goes on to another photo: a slideshow, or Space. That's no reason to lose twelve selected files.
#[test]
fn the_viewer_moves_and_the_selection_stays() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_click(at(&core, "a.jpg"));
    toggle(&mut core, "c.jpg");
    for _ in 0..2 {
        toggle(&mut core, "a.jpg"); // now the arrows go on from the photo on screen
    }
    core.playlist.jump_to(1);
    core.displayed_item = core.playlist.current();
    core.target_item = core.displayed_item;
    core.tick();
    assert_eq!(selected(&core), ["a.jpg", "c.jpg"]);
}

/// What isn't listed isn't selected, so no command is ever about a file that nobody sees. The others stay, in any order, and
/// when the folder is read again.
#[test]
fn only_what_is_listed_is_selected() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_click(at(&core, "a.jpg"));
    for name in ["c.jpg", "d.jpg", "lake.jpg", "out"] {
        toggle(&mut core, name);
    }
    use crate::browse::{Sort, SortBy};
    let (by, reversed) = (SortBy::Name, true);
    core.browse_set_sort(Sort { by, reversed });
    settle(&mut core);
    assert_eq!(
        selected(&core),
        ["out", "lake.jpg", "d.jpg", "c.jpg", "a.jpg"]
    );
    // One is gone, another one new: the numbers of the others aren't what they were.
    std::fs::remove_file(root.join("trip/c.jpg")).unwrap();
    std::fs::write(root.join("trip/aa.jpg"), "x").unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(selected(&core), ["out", "lake.jpg", "d.jpg", "a.jpg"]);
    filter(&mut core, "a");
    assert_eq!(selected(&core), ["lake.jpg", "a.jpg"]);
    filter(&mut core, "");
    assert_eq!(
        selected(&core),
        ["lake.jpg", "a.jpg"],
        "nothing comes back by itself"
    );
    filter(&mut core, "lak");
    assert_eq!(
        (selected(&core), focused(&core).as_deref()),
        (vec!["lake.jpg".into()], Some("lake.jpg"))
    );
    assert_eq!(core.browse_view().opens, "View 1 File");
    // Another folder begins with none of them.
    filter(&mut core, "");
    toggle(&mut core, "a.jpg");
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert!(selected(&core).len() <= 1);
}

/// Somebody clicks while the rows are being made anew.
#[test]
fn a_click_while_the_rows_are_made_counts() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_click(at(&core, "a.jpg"));
    toggle(&mut core, "b.jpg");
    core.browse_set_filter(".jpg");
    toggle(&mut core, "d.jpg");
    toggle(&mut core, "a.jpg");
    settle(&mut core);
    assert_eq!(selected(&core), ["b.jpg", "d.jpg"]);
}

/// Checks and selected rows are two things, and each can become the other when somebody says so.
#[test]
fn checks_become_a_selection_and_back() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.native_toast = true;
    let said = |core: &AppCore| {
        core.toast_native
            .as_ref()
            .map_or(String::new(), |t| t.message.clone())
    };
    core.browse_pick_checked();
    assert_eq!(said(&core), "No checked files are listed here");
    core.browse_click(at(&core, "a.jpg"));
    toggle(&mut core, "c.jpg");
    toggle(&mut core, "in");
    press(&mut core, "V");
    let checked = |core: &AppCore| -> Vec<String> {
        let rows = (0..core.browse_view().rows).filter_map(|r| core.browse_row(r));
        rows.filter(|r| r.checked).map(|r| r.name).collect()
    };
    assert_eq!(checked(&core), ["a.jpg", "c.jpg"], "no folder");
    press(&mut core, "V");
    assert_eq!(checked(&core), [""; 0], "all that can be checked were");
    press(&mut core, "V");
    core.browse_click(at(&core, "d.jpg"));
    assert_eq!(
        checked(&core),
        ["a.jpg", "c.jpg"],
        "a click takes no check away"
    );
    core.browse_pick_checked();
    assert_eq!(selected(&core), ["a.jpg", "c.jpg"]);
    // One of them is in another folder, or hidden: that can't be selected here.
    filter(&mut core, "c");
    core.browse_pick_checked();
    assert_eq!(selected(&core), ["c.jpg"]);
    assert_eq!(said(&core), "1 checked file isn't listed here");
}

/// The button says what it opens. The owner, 2026-12-29: "When I clicked on a folder I wanted to load it into the viewer, so I
/// clicked "View Folder", thinking that's what would happen."
#[test]
fn view_opens_what_is_selected() {
    let (_dir, root) = tree(&FILES);
    let trip = root.join("trip");
    let mut core = viewing(&root, "trip", 0);
    let says = |core: &AppCore| core.browse_view().opens;
    let tip = |core: &AppCore| core.browse_opens_tip();
    core.browse_click(at(&core, "a.jpg"));
    opened(&mut core);
    assert_eq!(says(&core), "View Folder");
    // It said "Load “a.jpg”" there, and loaded the folder.
    assert_eq!(tip(&core), "Load everything in this folder into the viewer");
    press(
        &mut core,
        if cfg!(target_os = "macos") {
            "Cmd+Enter"
        } else {
            "Ctrl+Enter"
        },
    );
    assert_eq!(opened(&mut core), Some(vec![trip.clone()]));
    core.browse_focus(at(&core, "out"));
    assert_eq!(says(&core), "View Folder", "which one is in the blue row");
    assert_eq!(tip(&core), "Load “out” into the viewer");
    assert!(core.browse_view_picked());
    assert_eq!(opened(&mut core), Some(vec![trip.join("out")]));
    core.browse_click(at(&core, "d.jpg"));
    opened(&mut core);
    toggle(&mut core, "a.jpg");
    assert_eq!(says(&core), "View 2 Files");
    assert_eq!(tip(&core), "Load what's selected into the viewer");
    let files = vec![trip.join("a.jpg"), trip.join("d.jpg")];
    assert_eq!(core.browse_picked(), files, "in the order they're listed");
    // Return does the same with several of them. Browse lists those, and Back leads to the folder with them still selected.
    let view = [AppCore::browse_view_picked, AppCore::browse_open_focus];
    for view in view {
        view_folder(&mut core, &root.join("other"));
        assert!(view(&mut core));
        let deck = (0..core.source.len()).map(|i| core.source.path(i).unwrap().to_path_buf());
        assert_eq!(deck.collect::<Vec<_>>(), files);
        shown(&mut core);
        settle(&mut core);
        assert_eq!(core.browse_view().folder, None);
        assert_eq!(rows(&core), ["a.jpg", "d.jpg"]);
        assert!(core.browse_back());
        settle(&mut core);
        assert_eq!(core.browse_view().folder.as_ref(), Some(&trip));
        assert_eq!(selected(&core), ["a.jpg", "d.jpg"]);
        assert!(
            !core.browse_view().viewer_is_elsewhere,
            "the photo on screen is marked there"
        );
    }
    toggle(&mut core, "in");
    assert_eq!(says(&core), "View 3 Items");
    core.browse_focus(at(&core, "in"));
    toggle(&mut core, "out");
    assert_eq!(says(&core), "View 2 Folders");
    // With a filter it's what was found, and never a folder that's only there for that. Only a photo is on screen already.
    core.browse_set_open(at(&core, "in"), true);
    settle(&mut core);
    filter(&mut core, "x");
    assert_eq!(rows(&core), ["in", "x.jpg"]);
    core.browse_pick_none();
    assert_eq!(tip(&core), "Load the files listed here into the viewer");
    assert_eq!(
        (says(&core), core.browse_view().can_view),
        ("View 1 File".into(), true)
    );
    filter(&mut core, "a");
    core.browse_pick_none();
    assert_eq!(rows(&core), ["a.jpg", "lake.jpg"]);
    assert_eq!(says(&core), "View 2 Files");
    core.browse_focus(at(&core, "lake.jpg"));
    assert_eq!(says(&core), "View 2 Files");
    assert!(core.browse_view_picked());
    let deck = (0..core.source.len()).map(|i| core.source.path(i).unwrap().to_path_buf());
    assert_eq!(
        deck.collect::<Vec<_>>(),
        [trip.join("a.jpg"), trip.join("lake.jpg")]
    );
    shown(&mut core);
    settle(&mut core);
    assert_eq!(rows(&core), ["a.jpg", "lake.jpg"]);
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(&*core.browse_view().filter, "a", "as it was left");
    // Nothing but a folder is found: then it's this folder, as without a filter.
    filter(&mut core, "out");
    core.browse_pick_none();
    assert_eq!(says(&core), "View Folder");
    filter(&mut core, "");
    assert_eq!(core.browse_view().folder.as_ref(), Some(&trip));
    // Right after a letter was typed, nobody has seen what that leaves.
    core.browse_set_filter("y");
    assert!(!core.browse_view_picked());
    core.browse_set_filter("");
    settle(&mut core);
    // With nothing selected it's the folder that's listed. That stays so in another order, too.
    core.browse_pick_none();
    core.browse_set_sort(crate::browse::Sort {
        by: crate::browse::SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    assert!(selected(&core).is_empty());
    assert_eq!(
        (says(&core), core.browse_view().can_view),
        ("View Folder".into(), true)
    );
}

/// Everything was selected in the viewer while it was still finding more. Whoever takes all the checks away here doesn't want
/// the later ones, either.
#[test]
fn no_checks_means_none_later() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.scanning = true;
    core.select_all();
    let had = core.selection.len();
    core.browse_take_keys(true);
    core.browse_pick_all();
    core.browse_check_picked();
    assert_eq!(core.selection.len(), 0);
    core.selection
        .grow(had, || std::iter::once("later.jpg".to_string()));
    assert_eq!(core.selection.len(), 0);
}

#[test]
fn a_box_selects_what_is_in_it() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_click(at(&core, "lake.jpg"));
    core.browse_begin_box();
    let version = core.browse_view().version;
    assert!(core.browse_pick_rows(version, &[2..5], true));
    assert_eq!(selected(&core), ["a.jpg", "b.jpg", "c.jpg", "lake.jpg"]);
    assert!(
        core.browse_pick_rows(version, &[3..4], true),
        "it gets smaller again"
    );
    assert_eq!(selected(&core), ["b.jpg", "lake.jpg"]);
    assert!(core.browse_pick_rows(version, &[3..4, 4..5], false));
    assert_eq!(selected(&core), ["b.jpg", "c.jpg"]);
    assert!(core.browse_pick_rows(version, &[], false));
    assert!(selected(&core).is_empty());
    assert!(
        !core.browse_pick_rows(version + 1, &[1..2], false),
        "of other rows"
    );
    assert!(
        core.browse_pick_rows(version, &[99..120], false),
        "and none that isn't there"
    );
    assert!(selected(&core).is_empty());
}

/// The question on screen: whether it's about the Trash, and what it names.
fn asked(core: &mut AppCore) -> Option<(bool, String)> {
    let effects = std::mem::take(&mut core.effects);
    effects.into_iter().find_map(|e| match e {
        CoreEffect::ShowDeleteConfirm { name, to_trash, .. } => Some((to_trash, name)),
        _ => None,
    })
}

fn answer(core: &mut AppCore, with: contract::DialogResult) {
    core.dialog_open = false;
    core.handle(contract::CoreEvent::DialogResolved(with));
    done(core);
}

fn done(core: &mut AppCore) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while core.batch_running() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end, "a batch never ended");
        std::thread::sleep(Duration::from_micros(200));
    }
    settle(core);
}

fn there(root: &Path, folder: &str) -> Vec<String> {
    let files = std::fs::read_dir(root.join(folder)).unwrap();
    let files = files.map(|e| e.unwrap()).filter(|e| e.path().is_file());
    let mut names: Vec<_> = files
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Delete in Browse is about the selected files, in whatever folder that is. The owner, 2026-12-29: "if multiple are checked, we
/// should probably show a confirm prompt showing the count". One goes at once, as in the viewer.
#[test]
fn delete_is_about_the_selected_files() {
    use contract::DialogResult::{ConfirmAnswered, Dismissed};
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "other", 0);
    core.persist_prefs = false;
    core.native_toast = true;
    let said = |core: &AppCore| {
        core.toast_native
            .as_ref()
            .map_or(String::new(), |t| t.message.clone())
    };
    core.browse_take_keys(true);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    core.effects.clear();
    let (item, deck) = (core.displayed_item, core.source.clone());
    // One, by its row alone: nothing is shown before it goes.
    core.browse_focus(at(&core, "c.jpg"));
    core.handle(contract::CoreEvent::MenuAction(Action::Delete));
    assert_eq!(asked(&mut core), None);
    done(&mut core);
    assert_eq!(
        there(&root, "trip"),
        ["a.jpg", "b.jpg", "d.jpg", "lake.jpg"]
    );
    assert_eq!(selected(&core), ["d.jpg"], "on to the next one");
    // Several: how many, and nothing happens without a Yes.
    toggle(&mut core, "a.jpg");
    toggle(&mut core, "in");
    for no in [
        ConfirmAnswered(false),
        Dismissed(Some(contract::DialogKind::Confirm)),
    ] {
        core.handle(contract::CoreEvent::MenuAction(Action::Delete));
        assert_eq!(asked(&mut core), Some((true, "3 items".into())));
        assert_eq!(
            there(&root, "trip").len(),
            4,
            "nothing goes before the answer"
        );
        answer(&mut core, no);
        assert_eq!(there(&root, "trip").len(), 4);
        assert_eq!(selected(&core), ["in", "a.jpg", "d.jpg"]);
        // A Yes to something else is never about these.
        core.handle(contract::CoreEvent::DialogResolved(ConfirmAnswered(true)));
        done(&mut core);
        assert_eq!(there(&root, "trip").len(), 4);
    }
    core.browse_trash_picked();
    asked(&mut core);
    answer(&mut core, ConfirmAnswered(true));
    assert_eq!(there(&root, "trip"), ["b.jpg", "lake.jpg"]);
    assert!(!root.join("trip/in").exists());
    assert_eq!(
        said(&core),
        format!("3 items moved to the {}", crate::batch::TRASH)
    );
    // The viewer had nothing to do with any of that.
    assert_eq!(core.displayed_item, item);
    assert!(Arc::ptr_eq(&core.source, &deck));
    if cfg!(target_os = "macos") {
        core.handle(contract::CoreEvent::MenuAction(Action::Undo));
        done(&mut core);
        core.browse_refresh();
        settle(&mut core);
        assert_eq!(
            there(&root, "trip"),
            ["a.jpg", "b.jpg", "d.jpg", "lake.jpg"]
        );
        assert_eq!(
            rows(&core),
            ["in", "out", "a.jpg", "b.jpg", "d.jpg", "lake.jpg"]
        );
    }
}

/// The row stays selected under its new name, wherever that is in the order now, and the photo on screen stays on screen.
#[test]
fn a_renamed_file_stays_selected() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.browse_click(at(&core, "a.jpg"));
    let version = core.browse_view().version;
    core.browse_rename(at(&core, "a.jpg"), "zebra.jpg").unwrap();
    done(&mut core);
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        rows(&core),
        [
            "in",
            "out",
            "b.jpg",
            "c.jpg",
            "d.jpg",
            "lake.jpg",
            "zebra.jpg"
        ]
    );
    assert_eq!(selected(&core), ["zebra.jpg"]);
    assert_eq!(
        core.source.name(core.playlist.current().unwrap()),
        "zebra.jpg"
    );
    // In a folder that the viewer doesn't have.
    core.browse_to(root.join("other"));
    settle(&mut core);
    core.browse_rename(at(&core, "z.jpg"), "y.jpg").unwrap();
    done(&mut core);
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        (rows(&core), selected(&core)),
        (vec!["y.jpg".into()], vec!["y.jpg".into()])
    );
    // What it can't do, it says, and nothing happens.
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let row = at(&core, "b.jpg").row;
    assert!(
        core.browse_rename(At { version, row }, "x.jpg").is_err(),
        "of rows from before"
    );
    assert_eq!(
        core.browse_rename(at(&core, "b.jpg"), "").unwrap_err(),
        "Type a name."
    );
    assert_eq!(
        there(&root, "trip"),
        ["b.jpg", "c.jpg", "d.jpg", "lake.jpg", "zebra.jpg"]
    );
}

/// Other programs add and delete files while somebody types a name. It goes to the file that the field was opened for, whatever is in its row by now, and to
/// none if that one has gone (Armin, 2026-12-30: with row numbers, another file got it).
#[test]
fn a_name_goes_to_the_file_it_was_typed_for() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    // A folder that's open in the list has a file with the same name.
    std::fs::write(root.join("trip/in/b.jpg"), b"the other b").unwrap();
    std::fs::write(root.join("trip/b.jpg"), b"b").unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert!(core.browse_set_open(at(&core, "in"), true));
    settle(&mut core);
    let listed = |core: &AppCore| rows(core).iter().rposition(|n| n == "b.jpg").unwrap();
    let old = At {
        version: core.browse_view().version,
        row: listed(&core),
    };
    let it = core.browse_named(old).unwrap();
    assert_eq!((it.name().as_str(), it.is_folder()), ("b.jpg", false));
    assert_eq!(core.browse_row_of(&it), Some(old));
    // Files come in above it.
    for n in 0..5 {
        std::fs::write(root.join(format!("trip/a{n}.jpg")), b"new").unwrap();
    }
    core.browse_refresh();
    settle(&mut core);
    let now = core.browse_row_of(&it).unwrap();
    assert_eq!(now.row, listed(&core));
    assert!(now.row == old.row + 5 && now.version != old.version);
    assert_eq!(
        core.browse_named(old),
        None,
        "a row from before is nobody's"
    );
    core.browse_rename_it(&it, "typed.jpg").unwrap();
    done(&mut core);
    let read = |name: &str| std::fs::read(root.join("trip").join(name)).ok();
    assert_eq!(read("typed.jpg").as_deref(), Some(&b"b"[..]));
    assert_eq!(read("in/b.jpg").as_deref(), Some(&b"the other b"[..]));
    // It goes away while somebody types. The one in the open folder, and the one in its row, stay as they are.
    core.browse_refresh();
    settle(&mut core);
    let it = core.browse_named(at(&core, "c.jpg")).unwrap();
    std::fs::remove_file(root.join("trip/c.jpg")).unwrap();
    let before = there(&root, "trip");
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(core.browse_row_of(&it), None);
    let _ = core.browse_rename_it(&it, "typed too.jpg");
    done(&mut core);
    assert_eq!(there(&root, "trip"), before);
}

/// Browse goes on where it was: at the row, in the folder, with what's open in the list, and Back still leads back.
#[test]
fn browse_follows_a_folder_with_another_name() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    let renamed = |core: &mut AppCore, from: &str, to: &str| {
        core.browse_rename(at(core, from), to).unwrap();
        done(core);
        core.browse_refresh();
        settle(core);
    };
    assert!(core.browse_set_open(at(&core, "in"), true));
    settle(&mut core);
    renamed(&mut core, "in", "zurich");
    assert_eq!(selected(&core), ["zurich"]);
    assert_eq!(rows(&core)[..3], ["out", "zurich", "x.jpg"], "still open");
    let file = at(&core, "x.jpg");
    core.browse_focus(file);
    assert_eq!(core.browse_picked(), [root.join("trip/zurich/x.jpg")]);
    // Into it, and the one above gets another name.
    core.browse_to(root.join("trip/zurich"));
    settle(&mut core);
    core.rename_folder(&root.join("trip"), "Journey").unwrap();
    while core.batch_running() {
        core.poll_quick_sort();
    }
    // At once: the old rows are gone, because a click on one would lead nowhere, and the tree has the new name.
    assert_eq!(core.browse_view().rows, 0);
    let names: Vec<_> = core
        .browse_tree_rows()
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(
        names.contains(&"Journey".into()) && !names.contains(&"trip".into()),
        "{names:?}"
    );
    settle(&mut core);
    let zurich = root.join("Journey/zurich");
    assert_eq!(core.browse_view().folder, Some(zurich.clone()));
    assert_eq!(rows(&core), ["x.jpg"]);
    let marked = |core: &AppCore| {
        let rows = core.browse_tree_rows();
        rows.iter()
            .find(|r| r.is_current)
            .map(|r| r.path.to_path_buf())
    };
    assert_eq!(marked(&core), Some(zurich));
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("Journey")));
    assert_eq!(rows(&core)[..3], ["out", "zurich", "x.jpg"]);
    assert_eq!(
        core.source.path(0).unwrap().parent().unwrap(),
        root.join("Journey")
    );
}

/// Rename begins in one row, and the host hears of it once.
#[test]
fn a_name_is_asked_for_once() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    let named = |core: &mut AppCore| {
        let at = core.browse_name_now()?;
        assert_eq!(at.version, core.browse_view().version);
        Some(core.browse_row(at.row).unwrap().name)
    };
    assert_eq!(named(&mut core), None);
    core.browse_click(at(&core, "b.jpg"));
    core.browse_name_picked();
    assert_eq!(named(&mut core).as_deref(), Some("b.jpg"));
    assert_eq!(named(&mut core), None, "once");
    // A folder as well.
    core.browse_focus(at(&core, "in"));
    core.browse_name_picked();
    assert_eq!(named(&mut core).as_deref(), Some("in"));
    // Not two at a time.
    core.browse_click(at(&core, "b.jpg"));
    toggle(&mut core, "c.jpg");
    core.browse_name_picked();
    assert_eq!(named(&mut core), None);
    // Somebody who has gone on doesn't get a field in a row they've left.
    core.browse_click(at(&core, "b.jpg"));
    core.browse_name_picked();
    core.browse_click(at(&core, "c.jpg"));
    assert_eq!(named(&mut core), None);
    core.browse_click(at(&core, "b.jpg"));
    assert_eq!(named(&mut core), None, "nor when they come back");
    // A new folder: not before its row is there, and then at once.
    core.browse_new_folder().unwrap();
    assert_eq!(named(&mut core), None);
    while core.batch_running() {
        core.poll_quick_sort();
    }
    let new = crate::folder_work::UNTITLED;
    if row_there(&core, new).is_none() {
        assert_eq!(named(&mut core), None, "it isn't listed yet");
    }
    settle(&mut core);
    assert_eq!(named(&mut core).as_deref(), Some(new));
}

/// A new folder is undone while somebody is in it. Browse goes back to where it was made, and the sidebar has no row for it (Fabio, 2026-12-30: it stayed there, and
/// said that the folder isn't there anymore).
#[test]
fn undoing_a_new_folder_leads_out_of_it() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    core.browse_new_folder().unwrap();
    done(&mut core);
    let new = root.join("trip").join(crate::folder_work::UNTITLED);
    core.browse_to(new.clone());
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(new.clone()));
    core.undo();
    done(&mut core);
    assert!(!new.exists());
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    assert_eq!(row_there(&core, crate::folder_work::UNTITLED), None);
    let tree: Vec<_> = core
        .browse_tree_rows()
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(
        !tree.contains(&crate::folder_work::UNTITLED.to_string()),
        "{tree:?}"
    );
}

fn row_there(core: &AppCore, name: &str) -> Option<usize> {
    (0..core.browse_view().rows).find(|&r| core.browse_row(r).unwrap().name == name)
}

/// It's selected as soon as it's there, for its name to be typed.
#[test]
fn a_new_folder_is_selected() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.browse_click(at(&core, "b.jpg"));
    toggle(&mut core, "c.jpg");
    // By its key, which is Finder's on the Mac and Explorer's elsewhere.
    core.browse_take_keys(true);
    let mac = cfg!(target_os = "macos");
    let mods = contract::Modifiers {
        shift: true,
        logo: mac,
        ctrl: !mac,
        alt: false,
    };
    core.handle(contract::CoreEvent::KeyDown {
        key: BlazeKey::KeyN,
        mods,
        repeat: false,
    });
    done(&mut core);
    assert_eq!(selected(&core), [crate::folder_work::UNTITLED]);
    core.browse_rename(at(&core, crate::folder_work::UNTITLED), "Best")
        .unwrap();
    done(&mut core);
    assert_eq!(selected(&core), ["Best"]);
    assert!(root.join("trip/Best").is_dir());
}

/// What can't be deleted from here, and when nobody can know what they'd delete.
#[test]
fn delete_does_nothing_where_it_shouldnt() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.native_toast = true;
    let said = |core: &AppCore| {
        core.toast_native
            .as_ref()
            .map_or(String::new(), |t| t.message.clone())
    };
    core.browse_take_keys(true);
    core.browse_pick_none();
    core.browse_trash_picked();
    assert_eq!(said(&core), "Nothing is selected in the file list");
    core.browse_focus(at(&core, "a.jpg"));
    core.browse_set_filter("b");
    core.browse_trash_picked(); // the new rows aren't there yet
    core.browse_set_filter("");
    settle(&mut core);
    core.browse_focus(at(&core, "a.jpg"));
    core.dialog_open = true;
    core.browse_trash_picked();
    done(&mut core);
    assert_eq!(there(&root, "trip").len(), 5);
}

/// The photo on screen is among them: the viewer goes on to the next one that stays, and Browse with it.
#[test]
fn deleting_the_photo_on_screen_shows_the_next_one() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.persist_prefs = false;
    core.browse_click(at(&core, "b.jpg"));
    toggle(&mut core, "c.jpg");
    core.browse_trash_picked();
    asked(&mut core);
    answer(&mut core, contract::DialogResult::ConfirmAnswered(true));
    shown(&mut core);
    settle(&mut core);
    assert_eq!(core.source.name(core.displayed_item.unwrap()), "d.jpg");
    assert_eq!(rows(&core), ["in", "out", "a.jpg", "d.jpg", "lake.jpg"]);
    assert_eq!(selected(&core), ["d.jpg"]);
}

/// Long names don't make a message any longer.
#[test]
fn a_long_name_is_cut_in_the_middle() {
    use crate::browse_picks::short;
    assert_eq!(short("Iceland 2025"), "Iceland 2025");
    let long = short("Photographs from the long way around Iceland");
    assert_eq!(long, "Photographs …und Iceland");
    assert_eq!(long.chars().count(), 24);
}

/// Whatever somebody does, in whatever order, against the simplest way to say what's selected: a list of names.
#[test]
fn nothing_random_selects_another_file() {
    let runs = std::env::var("BLAZE_PICKS_RUNS").ok();
    for seed in 0..runs.and_then(|n| n.parse().ok()).unwrap_or(40) {
        random_picks(seed);
    }
}

fn random_picks(seed: u64) {
    let mut rng = blaze_core::SplitMix64::new(seed);
    let mut pick = |n: usize| (rng.next_u64() % n as u64) as usize;
    let names = ["a1", "a2", "b1", "b2", "ab", "c1", "c2", "ca", "d"];
    let files: Vec<String> = names.iter().map(|n| format!("trip/{n}.jpg")).collect();
    let mut files: Vec<&str> = files.iter().map(String::as_str).collect();
    files.extend(["trip/fa/x.jpg", "trip/fb/y.jpg"]);
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    let first = focused(&core);
    let mut set: BTreeSet<String> = first.iter().cloned().collect();
    let mut anchor = first;
    let mut base: BTreeSet<String> = BTreeSet::new();
    let mut typed = "";
    let mut log = Vec::new();
    for _ in 0..60 {
        let listed = rows(&core);
        let what = pick(11);
        let name = (!listed.is_empty()).then(|| listed[pick(listed.len())].clone());
        log.push((what, name.clone()));
        match (what, name) {
            (0 | 1, Some(name)) => {
                core.browse_focus(at(&core, &name));
                set = [name.clone()].into();
                (anchor, base) = (Some(name), BTreeSet::new());
            }
            (2..=4, Some(name)) => {
                toggle(&mut core, &name);
                if !set.remove(&name) {
                    set.insert(name.clone());
                }
                (anchor, base) = (Some(name), set.clone());
            }
            (5 | 6, Some(name)) => {
                let keep = what == 5;
                through(&mut core, &name, keep);
                let place = |n: &String| listed.iter().position(|l| l == n);
                let to = place(&name).unwrap();
                match anchor.as_ref().and_then(place) {
                    Some(from) => {
                        set = listed[from.min(to)..=from.max(to)]
                            .iter()
                            .cloned()
                            .collect();
                        if keep {
                            set.extend(base.iter().cloned());
                        }
                    }
                    None => {
                        // Nothing to go on from. What the arrows would go on from is as good.
                        set = selected(&core).into_iter().collect();
                        assert!(set.contains(&name), "{seed}: {log:?}");
                        core.browse_focus(at(&core, &name));
                        set = [name.clone()].into();
                        (anchor, base) = (Some(name), BTreeSet::new());
                    }
                }
            }
            (7, _) => {
                core.browse_pick_all();
                set = listed.into_iter().collect();
            }
            (8, _) => {
                let text = ["", "a", "1", "f", "zz"][pick(5)];
                filter(&mut core, text);
                let now = rows(&core);
                if text != "zz" {
                    set.retain(|n| now.contains(n));
                }
                anchor = anchor.filter(|a| now.contains(a));
                if now.is_empty() || set.is_empty() {
                    // One that's selected by the rule for a single row, or the one to come back to.
                    filter(&mut core, "");
                    core.browse_pick_none();
                    (set, anchor) = (BTreeSet::new(), None);
                }
                if text != typed || now.is_empty() {
                    base = set.clone();
                }
                typed = if core.browse_view().filter.is_empty() {
                    ""
                } else {
                    text
                };
                if set.len() == 1 {
                    let one = set.first().unwrap().clone();
                    core.browse_focus(at(&core, &one));
                    (anchor, base) = (Some(one), BTreeSet::new());
                }
            }
            (9, _) => {
                use crate::browse::{Sort, SortBy};
                let (by, reversed) = (SortBy::Name, pick(2) == 0);
                let was = core.browse_view().sort;
                core.browse_set_sort(Sort { by, reversed });
                settle(&mut core);
                if was != core.browse_view().sort {
                    base = if set.len() > 1 {
                        set.clone()
                    } else {
                        BTreeSet::new()
                    };
                }
            }
            _ => {
                core.browse_pick_none();
                (set, anchor, base) = Default::default();
            }
        }
        let now: BTreeSet<String> = selected(&core).into_iter().collect();
        assert_eq!(now, set, "{seed}: {log:?}");
        let listed = rows(&core);
        let runs = core.browse_selected_rows();
        assert!(runs.windows(2).all(|w| w[0].end < w[1].start), "{runs:?}");
        let in_runs = runs.into_iter().flatten().map(|r| listed[r].clone());
        assert_eq!(in_runs.collect::<BTreeSet<_>>(), set, "{seed}: {log:?}");
        let paths: BTreeSet<String> = (core.browse_picked().iter())
            .map(|p| crate::fs_tree::display_name(p))
            .collect();
        assert_eq!(paths, set, "{seed}: {log:?}");
    }
}

/// A filter would hide the new folder, and nobody could type its name.
#[test]
fn a_new_folder_ends_the_filter() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    core.browse_set_filter(".png");
    settle(&mut core);
    core.browse_new_folder().unwrap();
    while core.batch_running() {
        core.poll_quick_sort();
    }
    settle(&mut core);
    assert_eq!(core.browse_view().filter, "");
    let at = core.browse_name_now().expect("the field for its name");
    let name = core.browse_row(at.row).unwrap().name;
    assert_eq!(name, crate::folder_work::UNTITLED);
}

/// The filter first, and then something that it hides. That's how the endless search began.
#[test]
fn whats_not_listed_yet_is_waited_for() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_set_filter("b");
    settle(&mut core);
    let soon = |core: &mut AppCore, name: &str| {
        // Another file, or the folder is as it was and nobody sorts it.
        std::fs::write(root.join("trip").join(format!("for {name}")), b"x").unwrap();
        std::fs::write(root.join(format!("trip/{}.jpg", name.len())), b"x").unwrap();
        core.browse.focus = Some(crate::browse::Spot {
            entry: crate::browse::NOT_YET,
            id: crate::app_core_impl::compare::path_id(&root.join("trip").join(name)),
        });
        core.browse_refresh();
        while core.browse.reading.is_some() {
            core.tick();
        }
        settle(core); // it gives up after ten seconds
    };
    soon(&mut core, "nothing");
    assert_eq!(rows(&core), ["b.jpg"]);
    assert_eq!(
        core.browse_view().focus,
        None,
        "and nothing else is selected"
    );
    std::fs::write(root.join("trip/bb.jpg"), b"x").unwrap();
    soon(&mut core, "bb.jpg");
    assert_eq!(focused(&core).as_deref(), Some("bb.jpg"));
}
