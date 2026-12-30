use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{at, rows, settle, shown};
use super::super::browse_picks::tests::{opened, selected, toggle, view_folder};
use super::*;

const FILES: [&str; 6] = [
    "trip/a.jpg",
    "trip/b.jpg",
    "trip/c.jpg",
    "trip/in/x.jpg",
    "trip/in/y.jpg",
    "other/z.jpg",
];

/// Select these in "trip" and view them.
fn view(core: &mut AppCore, names: &[&str]) {
    core.browse_click(at(core, names[0], 0));
    names[1..].iter().for_each(|n| toggle(core, n));
    assert!(core.browse_view_picked());
    opened(core);
    shown(core);
    settle(core);
}

fn start() -> (tempfile::TempDir, PathBuf, AppCore) {
    let (dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    (dir, root, core)
}

fn tree_marks(core: &AppCore) -> usize {
    core.browse_tree_rows()
        .iter()
        .filter(|r| r.is_current)
        .count()
}

/// There and back: just those files, a name for them, and the folder as it was, with the same rows selected.
#[test]
fn files_are_viewed_together() {
    let (_dir, root, mut core) = start();
    assert_eq!(core.browse_viewing(), None);
    assert_eq!(tree_marks(&core), 1);
    view(&mut core, &["a.jpg", "c.jpg"]);
    assert_eq!(rows(&core), ["a.jpg", "c.jpg"]);
    let row = core.browse_viewing().unwrap();
    assert_eq!((&*row.name, row.here, row.folders), ("2 Files", true, 1));
    assert_eq!(
        (&*row.says, row.from.as_deref()),
        ("2 files from trip", Some("trip"))
    );
    let now = core.browse_view();
    assert_eq!(
        (&*now.title, now.folder, now.can_go_up),
        ("2 Files", None, false)
    );
    assert!(!now.can_view, "they're being viewed already");
    let tree: Vec<_> = core
        .browse_tree_rows()
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(
        tree.contains(&"trip".into()),
        "the folders are still there: {tree:?}"
    );
    assert_eq!(tree_marks(&core), 0, "and none of them is this");
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    assert_eq!(selected(&core), ["a.jpg", "c.jpg"]);
    // They're still being viewed, and its row leads there again.
    assert!(!core.browse_viewing().unwrap().here);
    assert_eq!(core.source.len(), 2);
    core.browse_all_open();
    settle(&mut core);
    assert_eq!(rows(&core), ["a.jpg", "c.jpg"]);
    // Going around leaves it there. Another folder in the viewer ends it.
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert!(core.browse_viewing().is_some());
    view_folder(&mut core, &root.join("other"));
    settle(&mut core);
    assert_eq!(core.browse_viewing(), None);
    assert!(core.browse.viewed_from.is_none());
}

/// From two folders, by way of one that's open in the list.
#[test]
fn from_several_folders_it_says_so() {
    let (_dir, _root, mut core) = start();
    assert!(core.browse_set_open(at(&core, "in", 0), true));
    settle(&mut core);
    view(&mut core, &["x.jpg", "b.jpg", "y.jpg"]);
    let row = core.browse_viewing().unwrap();
    assert_eq!((row.folders, &*row.says), (2, "3 files from 2 folders"));
    // Fewer of them: Back still leads to the folder, and not to what isn't open any more.
    view(&mut core, &["x.jpg", "y.jpg"]);
    let row = core.browse_viewing().unwrap();
    assert_eq!(
        (&*row.name, row.folders, row.from.as_deref()),
        ("2 Files", 1, Some("trip"))
    );
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(
        selected(&core),
        ["x.jpg", "y.jpg", "b.jpg"],
        "with what was open there"
    );
}

/// Which folder the viewer was asked to open, and at which photo.
fn opening(core: &mut AppCore) -> (PathBuf, Option<PathBuf>) {
    use blaze_core::open::{Cursor, Source};
    let effects = std::mem::take(&mut core.effects);
    let scan = effects.into_iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { source, cursor, .. } => Some((source, cursor)),
        _ => None,
    });
    let (Source::Scan { roots, .. }, cursor) = scan.unwrap() else {
        panic!("not a folder")
    };
    let at = match cursor {
        Cursor::At(photo) => Some(photo),
        Cursor::First => None,
    };
    (roots[0].clone(), at)
}

/// The x: Browse and the viewer are in the folder again, with the photo on screen if it's in there.
#[test]
fn the_x_leads_back_to_the_folder() {
    let (_dir, root, mut core) = start();
    let trip = root.join("trip");
    view(&mut core, &["b.jpg", "c.jpg"]);
    core.playlist.jump_to(1);
    shown(&mut core);
    core.browse_close_viewing();
    assert_eq!(opening(&mut core), (trip.clone(), Some(trip.join("c.jpg"))));
    view_folder(&mut core, &trip); // as that scan does
    let now = core.browse_view();
    assert_eq!(
        (now.folder, now.can_go_forward),
        (Some(trip.clone()), false)
    );
    assert_eq!(selected(&core), ["b.jpg", "c.jpg"]);
    assert_eq!(core.browse_viewing(), None);
    // One from a folder further down isn't in that one, so it begins at its first.
    assert!(core.browse_set_open(at(&core, "in", 0), true));
    settle(&mut core);
    view(&mut core, &["x.jpg", "a.jpg"]);
    let first = core.displayed_item.unwrap();
    assert_eq!(
        core.source.path(first),
        Some(trip.join("in/x.jpg").as_path())
    );
    core.browse_close_viewing();
    assert_eq!(opening(&mut core), (trip, None));
}

/// Files that are deleted while they're viewed leave it, and the last one is still "1 File".
#[test]
fn it_counts_what_is_left() {
    let (_dir, root, mut core) = start();
    view(&mut core, &["a.jpg", "b.jpg"]);
    core.trash_files(vec![root.join("trip/a.jpg")]);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.batch_running() {
        core.poll_quick_sort();
        assert!(std::time::Instant::now() < end);
    }
    settle(&mut core);
    let row = core.browse_viewing().unwrap();
    assert_eq!((&*row.name, &*row.says), ("1 File", "1 file from trip"));
    assert_eq!(rows(&core), ["b.jpg"]);
}

/// The button, the row for them and the line under the list all say how many, and a large number has its comma: "View 10000
/// Files" stood beside "10,000 items" (the test Mac, 2026-12-29).
#[test]
fn a_thousand_files_have_a_comma() {
    let names: Vec<String> = (0..1_001).map(|i| format!("many/p{i:04}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, root) = tree(&names);
    let mut core = viewing(&root, "many", 0);
    core.persist_prefs = false;
    settle(&mut core);
    core.browse_click(at(&core, "p0000.jpg", 0));
    assert!(core.browse_pick_all());
    assert_eq!(core.browse_view().selected, 1_001);
    assert_eq!(core.browse_view().opens, "View 1,001 Files");
    assert!(core.browse_view_picked());
    opened(&mut core);
    shown(&mut core);
    settle(&mut core);
    let row = core.browse_viewing().unwrap();
    assert_eq!(
        (&*row.name, &*row.says),
        ("1,001 Files", "1,001 files from many")
    );
}

/// The walk that was asked for, to its end.
fn walked(core: &mut AppCore) {
    let effects = std::mem::take(&mut core.effects);
    let asked = effects.into_iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan {
            source,
            cursor,
            remember_folder,
        } => Some((source, cursor, remember_folder)),
        _ => None,
    });
    let (source, cursor, remember) = asked.expect("a walk");
    core.begin_dir_scan(source, cursor, remember);
    let end = Instant::now() + Duration::from_secs(10);
    while core.dir_scan.is_some() {
        assert!(Instant::now() < end);
        core.poll_dir_scan();
        std::thread::yield_now();
    }
    shown(core);
    settle(core);
}

fn deck(core: &AppCore, root: &Path) -> Vec<String> {
    let paths = (0..core.source.len()).map(|i| core.source.path(i).unwrap());
    let names = paths.map(|p| {
        p.strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    });
    names.collect()
}

/// "View 3 Folders" opened only the first of them, and "View 5 Items" only the files (the owner, 2026-12-30: "a bit of a lie"). All of it opens, in the order of
/// the list, and "Viewing" says what it is.
#[test]
fn folders_are_viewed_together_too() {
    let files = [
        "trip/b/2.jpg",
        "trip/b/10.jpg",
        "trip/b/deep/3.jpg",
        "trip/a/1.jpg",
        "trip/c/5.jpg",
        "trip/z.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.settings.recursive = false;
    let choose = |core: &mut AppCore, names: &[&str]| {
        core.browse_focus(at(core, names[0], 0));
        names[1..].iter().for_each(|n| toggle(core, n));
        assert!(core.browse_view_picked());
        walked(core);
    };
    choose(&mut core, &["b", "a"]);
    let from_two = ["trip/a/1.jpg", "trip/b/2.jpg", "trip/b/10.jpg"];
    assert_eq!(deck(&core, &root), from_two);
    let row = core.browse_viewing().unwrap();
    assert_eq!(
        (&*row.name, &*row.says, row.here),
        ("2 Folders", "3 files from 2 folders", true)
    );
    assert_eq!(row.from.as_deref(), Some("trip"));
    assert_eq!(core.settings.last_folder, None, "there's no one folder");
    // With what's in the folders below, as for one folder, and what has come since.
    std::fs::write(root.join("trip/a/new.jpg"), "x").unwrap();
    core.toggle_recursive();
    walked(&mut core);
    assert_eq!(
        deck(&core, &root),
        [
            "trip/a/1.jpg",
            "trip/a/new.jpg",
            "trip/b/2.jpg",
            "trip/b/10.jpg",
            "trip/b/deep/3.jpg"
        ]
    );
    assert_eq!(core.browse_viewing().unwrap().name, "2 Folders");
    // The x: the folder from before, in the viewer, too.
    core.browse_close_viewing();
    walked(&mut core);
    assert_eq!(core.scan_root, Some(root.join("trip")));
    assert_eq!(core.browse_viewing(), None);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    // A file among them.
    core.settings.recursive = false;
    choose(&mut core, &["c", "z.jpg"]);
    assert_eq!(deck(&core, &root), ["trip/c/5.jpg", "trip/z.jpg"]);
    let row = core.browse_viewing().unwrap();
    assert_eq!(
        (&*row.name, &*row.says),
        ("2 Items", "2 files from 2 items")
    );
}

/// Folders that are viewed together are rows of the list, open, with their files below (the owner, 2026-12-30). A click goes to a photo of the deck there is, the eye
/// goes along from folder to folder, and folders fold as anywhere in the list.
#[test]
fn folders_viewed_together_have_their_files_nested() {
    let files = [
        "trip/a/1.jpg",
        "trip/a/2.jpg",
        "trip/b/3.jpg",
        "trip/b/deep/4.jpg",
        "trip/c/5.jpg",
        "trip/z.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.settings.recursive = false;
    core.browse_focus(at(&core, "a", 0));
    ["b", "z.jpg"].iter().for_each(|n| toggle(&mut core, n));
    assert!(core.browse_view_picked());
    walked(&mut core);
    let listed = |core: &AppCore| -> Vec<String> {
        let rows = (0..core.browse_view().rows).map(|r| core.browse_row(r).unwrap());
        rows.map(|r| {
            format!(
                "{}{}{}",
                "  ".repeat(r.depth),
                r.name,
                if r.here { " <" } else { "" }
            )
        })
        .collect()
    };
    let all = [
        "a",
        "  1.jpg <",
        "  2.jpg",
        "b",
        "  deep",
        "  3.jpg",
        "z.jpg",
    ];
    assert_eq!(listed(&core), all);
    let row = core.browse_viewing().unwrap();
    assert_eq!((&*row.name, row.here, row.folders), ("3 Items", true, 1));
    // A click shows the photo that the viewer has already, and nothing is opened for it.
    let deck_before = core.content_gen;
    core.effects.clear();
    assert!(core.browse_click(at(&core, "3.jpg", 0)));
    shown(&mut core);
    settle(&mut core);
    let on_screen = |core: &AppCore| {
        let path = core.source.path(core.displayed_item.unwrap()).unwrap();
        path.strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert_eq!(on_screen(&core), "trip/b/3.jpg");
    assert_eq!(core.content_gen, deck_before);
    let opens = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    assert!(!core.effects.iter().any(opens));
    // Folded, the folder has the eye. Opened again, the photo.
    assert!(core.browse_set_open(at(&core, "b", 0), false));
    settle(&mut core);
    assert_eq!(listed(&core), ["a", "  1.jpg", "  2.jpg", "b <", "z.jpg"]);
    // Somewhere else and back: it's as it was left.
    core.browse_to(root.join("trip/c"));
    settle(&mut core);
    assert!(core.browse_viewer_name().is_some());
    core.browse_show_current();
    settle(&mut core);
    assert!(core.browse_viewing().unwrap().here);
    assert!(core.browse_back());
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(listed(&core), ["a", "  1.jpg", "  2.jpg", "b <", "z.jpg"]);
    // What comes into one of them is listed, and checks are the files' own.
    assert!(core.browse_set_open(at(&core, "b", 0), true));
    settle(&mut core);
    std::fs::write(root.join("trip/a/new.jpg"), "x").unwrap();
    assert!(core.browse_watched().contains(&root.join("trip/a")));
    core.browse_refresh();
    settle(&mut core);
    assert!(
        listed(&core).contains(&"  new.jpg".to_string()),
        "{:?}",
        listed(&core)
    );
    assert!(core.browse_check(at(&core, "2.jpg", 0), false));
    assert!(core.is_checked(&root.join("trip/a/2.jpg")));
    assert_eq!(core.browse_view().checked, 1);
    // Side by side there's no room for folders in each other: all of the pictures, as before.
    core.browse_set_layout(crate::browse::Layout::Grid);
    settle(&mut core);
    assert_eq!(rows(&core), ["1.jpg", "2.jpg", "3.jpg", "z.jpg"]);
    core.browse_set_layout(crate::browse::Layout::List);
    settle(&mut core);
    assert!(listed(&core).contains(&"  2.jpg".to_string()));
}

/// The rows as they're drawn: how deep, the name, and the eye.
fn listed(core: &AppCore) -> Vec<String> {
    let rows = (0..core.browse_view().rows).map(|r| core.browse_row(r).unwrap());
    let eye = |here| if here { " <" } else { "" };
    rows.map(|r| format!("{}{}{}", "  ".repeat(r.depth), r.name, eye(r.here)))
        .collect()
}

/// These folders of `trip` are viewed together.
fn together(files: &[&str], names: &[&str]) -> (tempfile::TempDir, PathBuf, AppCore) {
    // Something for the viewer to have before that.
    let files: Vec<&str> = files.iter().copied().chain(["trip/z.jpg"]).collect();
    let (dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.settings.recursive = false;
    core.browse_focus(at(&core, names[0], 0));
    names[1..].iter().for_each(|n| toggle(&mut core, n));
    assert!(core.browse_view_picked());
    walked(&mut core);
    (dir, root, core)
}

/// A photo that has come into one of the folders since is shown among the others when somebody clicks it. It took only its own folder into the viewer, and the list of
/// them all was gone (Armin, 2026-12-30). One in a folder further down brings that folder along.
#[test]
fn a_new_photo_is_shown_among_those_viewed_together() {
    let files = [
        "trip/a/1.jpg",
        "trip/b/2.jpg",
        "trip/b/deep/3.jpg",
        "trip/c/4.jpg",
    ];
    let (_dir, root, mut core) = together(&files, &["a", "b", "c"]);
    std::fs::write(root.join("trip/b/0.jpg"), "x").unwrap();
    core.browse_refresh();
    settle(&mut core);
    core.effects.clear();
    assert!(core.browse_click(at(&core, "0.jpg", 0)));
    walked(&mut core);
    let files = [
        "trip/a/1.jpg",
        "trip/b/0.jpg",
        "trip/b/2.jpg",
        "trip/c/4.jpg",
    ];
    assert_eq!(deck(&core, &root), files);
    let all = [
        "a",
        "  1.jpg",
        "b",
        "  deep",
        "  0.jpg <",
        "  2.jpg",
        "c",
        "  4.jpg",
    ];
    assert_eq!(listed(&core), all);
    let row = core.browse_viewing().unwrap();
    assert_eq!((&*row.name, row.here), ("3 Folders", true));
    // Somebody opens a folder in one of them, whose photos the viewer doesn't have.
    assert!(core.browse_set_open(at(&core, "deep", 0), true));
    settle(&mut core);
    core.effects.clear();
    assert!(core.browse_click(at(&core, "3.jpg", 0)));
    walked(&mut core);
    let all = [
        "a",
        "  1.jpg",
        "b",
        "  deep",
        "    3.jpg <",
        "  0.jpg",
        "  2.jpg",
        "c",
        "  4.jpg",
    ];
    assert_eq!(listed(&core), all);
    let files = [
        "trip/a/1.jpg",
        "trip/b/0.jpg",
        "trip/b/2.jpg",
        "trip/b/deep/3.jpg",
        "trip/c/4.jpg",
    ];
    assert_eq!(deck(&core, &root), files, "not after everything else");
    assert!(core.browse_viewing().unwrap().here);
    // And the x still leads back to where they were chosen.
    core.browse_close_viewing();
    walked(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
}

/// A folder and one inside it, chosen together: that's one row in the other, and no photo is there twice.
#[test]
fn a_folder_in_another_one_is_listed_once() {
    let files = ["trip/a/1.jpg", "trip/b/2.jpg", "trip/b/in/deep/3.jpg"];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    core.persist_prefs = false;
    core.settings.recursive = false;
    let chosen = ["b", "b/in/deep", "a"].map(|n| root.join("trip").join(n));
    core.open_paths(chosen.to_vec(), None);
    walked(&mut core);
    core.browse_all_open();
    settle(&mut core);
    // In the order they were given in, as the viewer has them.
    let files = ["trip/b/2.jpg", "trip/b/in/deep/3.jpg", "trip/a/1.jpg"];
    assert_eq!(deck(&core, &root), files);
    let all = [
        "b",
        "  in",
        "    deep",
        "      3.jpg",
        "  2.jpg",
        "a",
        "  1.jpg",
    ];
    let without_eye: Vec<_> = listed(&core).iter().map(|r| r.replace(" <", "")).collect();
    assert_eq!(without_eye, all);
    assert_eq!(listed(&core).iter().filter(|r| r.contains('<')).count(), 1);
}

/// And the viewer has each photo once, with and without the folders below, also one that was chosen by itself (Armin, 2026-12-30: "1/7" for four photos).
#[test]
fn the_viewer_has_no_photo_twice() {
    let files = [
        "trip/b/1.jpg",
        "trip/b/deep/2.jpg",
        "trip/b/deep/3.jpg",
        "trip/b/deep/in/4.jpg",
    ];
    let (_dir, root) = tree(&files);
    let chosen = ["b", "b/deep", "b/deep/2.jpg"].map(|n| root.join("trip").join(n));
    let mut inner_first = chosen.clone();
    inner_first.reverse();
    for (recursive, order) in [
        (true, &chosen),
        (false, &chosen),
        (true, &inner_first),
        (false, &inner_first),
    ] {
        let mut core = viewing(&root, "trip/b", 0);
        core.persist_prefs = false;
        core.settings.recursive = recursive;
        core.open_paths(order.to_vec(), None);
        walked(&mut core);
        let mut has = deck(&core, &root);
        let first = has[0].clone();
        has.sort();
        let all = if recursive { &files[..] } else { &files[..3] };
        assert_eq!(has, all, "{recursive} {order:?}");
        let begins = match order == &chosen || recursive {
            true => "trip/b/1.jpg",
            false => "trip/b/deep/2.jpg",
        };
        assert_eq!(first, begins);
    }
}

/// Folders that somebody has folded stay so, also all of them, whichever way they come back to the list.
#[test]
fn folded_folders_stay_folded() {
    let (_dir, root, mut core) = together(
        &["trip/a/1.jpg", "trip/b/2.jpg", "trip/c/3.jpg"],
        &["a", "b"],
    );
    for name in ["a", "b"] {
        assert!(core.browse_set_open(at(&core, name, 0), false));
        settle(&mut core);
    }
    assert_eq!(listed(&core), ["a <", "b"]);
    core.browse_to(root.join("trip/c"));
    settle(&mut core);
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(listed(&core), ["a <", "b"], "Go to Viewed");
    core.browse_to(root.join("trip/c"));
    settle(&mut core);
    assert!(core.browse_back());
    settle(&mut core);
    assert_eq!(listed(&core), ["a <", "b"], "Back");
    // Go to Viewed while a filter hides the photo: the filter goes, and that's all.
    core.browse_set_filter("2");
    settle(&mut core);
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(listed(&core), ["a <", "b"], "Go to Viewed with a filter");
    // Others are open again.
    core.open_paths(vec![root.join("trip/b"), root.join("trip/c")], None);
    walked(&mut core);
    core.browse_all_open();
    settle(&mut core);
    assert_eq!(listed(&core), ["b", "  2.jpg <", "c", "  3.jpg"]);
}

/// One of them goes to the Trash, and Undo brings it back: into the viewer, too, and open as it was (Armin, 2026-12-30: the viewer kept saying 3/3 where there were 5 again).
#[test]
fn undo_brings_a_viewed_folder_back_into_the_viewer() {
    let files = ["trip/a/1.jpg", "trip/a/2.jpg", "trip/b/3.jpg"];
    let (_dir, root, mut core) = together(&files, &["a", "b"]);
    let (a, away) = (root.join("trip/a"), root.join("away"));
    std::fs::rename(&a, &away).unwrap();
    core.folder_is_gone(&a);
    settle(&mut core);
    shown(&mut core);
    assert_eq!(deck(&core, &root), ["trip/b/3.jpg"]);
    std::fs::rename(&away, &a).unwrap();
    core.effects.clear();
    core.folder_is_there(&a, &Default::default());
    walked(&mut core);
    assert_eq!(deck(&core, &root), files);
    assert_eq!(listed(&core), ["a", "  1.jpg", "  2.jpg", "b", "  3.jpg <"]);
    // A folder that has nothing to do with them leaves the viewer alone.
    std::fs::create_dir(root.join("trip/c")).unwrap();
    core.effects.clear();
    core.folder_is_there(&root.join("trip/c"), &Default::default());
    let reads = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    assert!(!core.effects.iter().any(reads));
}

/// The folders themselves can go and come back while they're listed, so what they're in is watched, too, whether they're open or not.
#[test]
fn a_folder_viewed_with_others_can_go_and_come_back() {
    let (_dir, root, mut core) = together(&["trip/a/1.jpg", "trip/b/2.jpg"], &["a", "b"]);
    assert!(core.browse_set_open(at(&core, "a", 0), false));
    settle(&mut core);
    let trip = root.join("trip");
    let hears = |core: &mut AppCore| {
        assert!(
            core.browse_watched().contains(&trip),
            "{:?}",
            core.browse_watched()
        );
        core.browse_folder_changed(&trip);
        core.now += Duration::from_secs(2);
        core.tick();
        settle(core);
    };
    std::fs::rename(trip.join("a"), root.join("away")).unwrap();
    hears(&mut core);
    assert_eq!(listed(&core), ["b", "  2.jpg"]);
    // And so does the name of them all (Fabio, 2026-12-30: it said "3 Folders" over two), also from elsewhere.
    assert_eq!(core.browse_viewing().unwrap().name, "1 Folder");
    core.browse_to(trip.join("b"));
    settle(&mut core);
    assert_eq!(core.browse_viewing().unwrap().name, "1 Folder");
    core.browse_all_open();
    settle(&mut core);
    std::fs::rename(root.join("away"), trip.join("a")).unwrap();
    hears(&mut core);
    assert_eq!(
        listed(&core).first().map(|r| r.trim_end_matches(" <")),
        Some("a")
    );
    assert_eq!(core.browse_viewing().unwrap().name, "2 Folders");
    for name in ["a", "b"] {
        std::fs::rename(trip.join(name), root.join(name)).unwrap();
    }
    hears(&mut core);
    assert_eq!(
        core.browse_view().trouble.as_deref(),
        Some("None of them is there anymore")
    );
}
