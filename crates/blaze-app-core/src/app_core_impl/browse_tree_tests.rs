use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{looks_undisturbed, plays, rows, settle, Undisturbed};
use super::*;

const FILES: [&str; 6] = [
    "home/trip/a.jpg",
    "home/trip/in/x.jpg",
    "home/trip/in/deep/y.jpg",
    "home/other/z.jpg",
    "home/other/more/w.jpg",
    "elsewhere/q.jpg",
];

/// The tree as it's drawn: one line for each row, two spaces for each level, and a star at the folder that's listed.
fn drawn(core: &AppCore) -> Vec<String> {
    let line = |r: &Row| {
        let star = if r.is_current { "*" } else { "" };
        format!("{}{}{star}", "  ".repeat(r.depth as usize), r.name)
    };
    core.browse_tree_rows().iter().map(line).collect()
}

fn wait(core: &mut AppCore) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        settle(core);
        if !core.browse_tree_waits().0 {
            return;
        }
        assert!(Instant::now() < end, "still reading: {:?}", drawn(core));
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The folder that's listed among its siblings, and the way there. Going around in it leaves the viewer alone, and the
/// Folders panel's own tree.
#[test]
fn the_tree_goes_along_with_what_is_listed() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    wait(&mut core);
    assert_eq!(drawn(&core), ["home", "  other", "  trip*", "    in"]);
    core.browse_to(root.join("home/trip/in"));
    wait(&mut core);
    assert_eq!(
        drawn(&core),
        ["home", "  other", "  trip", "    in*", "      deep"]
    );
    // One that was only on the way folds up again.
    core.browse_to(root.join("home/other"));
    wait(&mut core);
    assert_eq!(drawn(&core), ["home", "  other*", "    more", "  trip"]);
    core.browse_back();
    wait(&mut core);
    assert_eq!(drawn(&core).iter().position(|l| l.contains('*')), Some(3));
    looks_undisturbed(&core, &before, film, "all of that");
    assert!(core.fs_tree.is_none(), "nobody has opened that one");
}

/// Opening a folder in the tree lists nothing, and it stays open while somebody goes somewhere else, further up too.
#[test]
fn what_somebody_opens_in_the_tree_stays_open() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    let listed = rows(&core);
    core.browse_tree_toggle(&root.join("home/other"));
    wait(&mut core);
    assert_eq!(
        drawn(&core),
        ["home", "  other", "    more", "  trip*", "    in"]
    );
    assert_eq!(rows(&core), listed);
    core.browse_up();
    core.browse_up();
    wait(&mut core);
    let now = drawn(&core);
    assert!(now[0].ends_with('*'), "{now:?}");
    assert!(now.contains(&"    other".to_string()), "{now:?}");
    assert!(now.contains(&"      more".to_string()), "{now:?}");
    // The folder above the tree is one step away, without going there.
    let above = core.browse_tree_above().unwrap();
    let top = root.parent().unwrap().file_name().unwrap();
    assert_eq!(Some(&*above), top.to_str());
    core.browse_tree_up();
    assert_eq!(core.browse_tree_rows()[0].name.to_string(), above);
    assert_eq!(core.browse_view().folder.as_deref(), Some(&*root));
}

/// Somewhere that isn't in the tree, it begins there. For what isn't a folder there's none.
#[test]
fn another_place_has_another_tree() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    core.browse_to(root.join("elsewhere"));
    wait(&mut core);
    let now = drawn(&core);
    assert!(now.contains(&"  elsewhere*".to_string()), "{now:?}");
    assert!(now.contains(&"  home".to_string()), "{now:?}");
    core.browse_all_open();
    wait(&mut core);
    assert_eq!((drawn(&core).len(), core.browse_tree_version()), (0, 0));
}

/// A folder that turns up in what's listed is in the tree, without being read once more. One that's gone isn't.
#[test]
fn the_tree_learns_from_what_is_listed() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    std::fs::create_dir(root.join("home/trip/new")).unwrap();
    std::fs::rename(root.join("home/trip/in"), root.join("home/gone")).unwrap();
    core.browse_refresh();
    wait(&mut core);
    assert_eq!(drawn(&core)[2..], ["  trip*", "    new"]);
}

/// Closed, it reads nothing and wakes nobody, and it's still there afterwards.
#[test]
fn a_closed_browser_leaves_its_tree_alone() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    core.browse_tree_toggle(&root.join("home/other"));
    core.show_browse(false);
    for _ in 0..3 {
        assert_eq!(core.tick_browse(core.now), None);
    }
    let io = &core.browse.tree.as_ref().unwrap().io;
    assert!(io.pending.is_empty());
    core.show_browse(true);
    wait(&mut core);
    assert_eq!(drawn(&core)[1..3], ["  other", "    more"]);
}

/// Somebody makes folders in the Finder and goes there (Fabio, 2026-12-29). The tree had read the folder above before that.
#[test]
fn a_folder_made_later_has_a_row_once_somebody_is_in_it() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    let new = root.join("home/far/deeper");
    std::fs::create_dir_all(new.join("deepest")).unwrap();
    core.browse_to(new.clone());
    wait(&mut core);
    let there = [
        "home",
        "  far",
        "    deeper*",
        "      deepest",
        "  other",
        "  trip",
    ];
    assert_eq!(drawn(&core), there);
    // One that isn't there gets none.
    core.browse_to(root.join("home/nowhere"));
    wait(&mut core);
    assert!(
        !drawn(&core).iter().any(|l| l.contains("nowhere")),
        "{:?}",
        drawn(&core)
    );
}

/// Without the sidebar nobody sees the folders, so no drive is asked for them. They're there as soon as it's shown again.
#[test]
fn a_hidden_sidebar_reads_nothing() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    core.persist_prefs = false;
    core.browse.tree = None;
    core.browse_set_sidebar(false);
    core.browse_to(root.join("home/other"));
    wait(&mut core);
    core.browse_to(root.join("elsewhere"));
    wait(&mut core);
    assert_eq!(rows(&core), ["q.jpg"], "the list is the same");
    let asked = core.browse.tree.as_ref().and_then(|t| t.io.asked);
    assert_eq!(asked, None);
    core.browse_set_sidebar(true);
    wait(&mut core);
    assert!(
        drawn(&core).contains(&"  elsewhere*".to_string()),
        "{:?}",
        drawn(&core)
    );
}

/// The eye is at the viewer's folder, wherever Browse is. Folded up, it's at the closest one that has a row. And the button says where it is.
#[test]
fn the_eye_in_the_tree_is_where_the_viewer_is() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip/in", 0);
    let eye = |core: &AppCore| {
        let path = core.browse_eye_in_tree()?;
        Some(crate::fs_tree::display_name(&path))
    };
    wait(&mut core);
    assert_eq!(eye(&core).as_deref(), Some("in"));
    assert_eq!(core.browse_viewer_name(), None, "Browse is there, too");
    core.browse_to(root.join("home/other"));
    wait(&mut core);
    core.browse_tree_toggle(&root.join("home/trip"));
    wait(&mut core);
    let open = drawn(&core).iter().any(|l| l.trim() == "in");
    assert_eq!(
        eye(&core).as_deref(),
        Some(if open { "in" } else { "trip" })
    );
    core.browse_tree_toggle(&root.join("home/trip"));
    wait(&mut core);
    let now = drawn(&core).iter().any(|l| l.trim() == "in");
    assert!(now != open, "{:?}", drawn(&core));
    assert_eq!(eye(&core).as_deref(), Some(if now { "in" } else { "trip" }));
    assert_eq!(core.browse_viewer_name().as_deref(), Some("in"));
    core.browse_show_current();
    wait(&mut core);
    assert_eq!(core.browse_viewer_name(), None);
    // In the same folder a filter can hide the photo. Then it's the photo's own name.
    core.browse_set_filter("nothing like it");
    wait(&mut core);
    assert_eq!(core.browse_viewer_name().as_deref(), Some("x.jpg"));
}

/// A drive goes and comes back while its folder is listed: the list and the tree know it both times, without anybody asking for it (Fabio, 2026-12-30).
#[test]
fn a_drive_that_goes_and_comes_back() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/other", 0);
    core.browse_to(root.join("home/trip"));
    wait(&mut core);
    let there = rows(&core);
    let tree_there = drawn(&core);
    assert!(!there.is_empty() && tree_there.iter().any(|l| l.contains("in")));
    let (drive, away) = (root.join("home/trip"), root.join("away"));
    std::fs::rename(&drive, &away).unwrap();
    core.a_drive_has_gone(&drive);
    wait(&mut core);
    assert!(rows(&core).is_empty());
    assert_eq!(
        core.browse_view().trouble.as_deref(),
        Some("This folder isn’t there anymore")
    );
    std::fs::rename(&away, &drive).unwrap();
    core.a_drive_has_come(&drive);
    wait(&mut core);
    assert_eq!(rows(&core), there);
    assert_eq!(core.browse_view().trouble, None);
    assert_eq!(drawn(&core), tree_there);
}

/// While a key is held the photos may come from other folders, and the list waits. Then there's no eye, rather than one at the wrong folder, and it's back when
/// the key is let go of (Giz, 2026-12-30).
#[test]
fn no_eye_while_photos_from_elsewhere_go_by() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip/in", 0);
    wait(&mut core);
    let news = |core: &mut AppCore| {
        let changed = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        core.effects.drain(..).any(|e| changed(&e))
    };
    let (key, mods) = (crate::BlazeKey::Space, contract::Modifiers::NONE);
    core.handle(contract::CoreEvent::KeyDown {
        key,
        mods,
        repeat: false,
    });
    let t = core.now + Duration::from_secs(1);
    core.now = t;
    let here = core.displayed_item;
    core.tick_browse_eye();
    assert!(
        core.browse_eye_in_tree().is_some(),
        "still in the same folder"
    );
    // The next photos are from another one.
    let theirs = std::sync::Arc::new(blaze_source::FsSource::new(vec![
        root.join("home/other/q.jpg")
    ]));
    let ours = std::mem::replace(&mut core.source, theirs);
    core.displayed_item = Some(0);
    news(&mut core);
    core.tick_browse_eye();
    assert_eq!(core.browse_eye_in_tree(), None);
    assert!(news(&mut core), "the host hears of it");
    core.tick_browse_eye();
    assert!(!news(&mut core), "once");
    (core.source, core.displayed_item) = (ours, here);
    core.handle(contract::CoreEvent::KeyUp { key });
    core.tick_browse_eye();
    assert!(core.browse_eye_in_tree().is_some() && news(&mut core));
}

/// A dragged width is kept in whole points, nothing that isn't a number changes it, and the columns chosen are kept in
/// their order. All of it comes back from the settings file.
#[test]
fn dragged_widths_and_shown_columns_are_kept() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    core.persist_prefs = false;
    assert_eq!(
        (
            core.settings.browse_width,
            core.settings.browse_sidebar_width
        ),
        (None, None),
        "nobody has dragged them yet"
    );
    core.browse_keep_widths(Some(412.6), None);
    core.browse_keep_widths(None, Some(180.2));
    core.browse_keep_widths(Some(f32::NAN), Some(f32::INFINITY));
    assert_eq!(core.settings.browse_width, Some(413.0));
    assert_eq!(core.settings.browse_sidebar_width, Some(180.0));
    let columns = vec!["size".to_string(), "modified".to_string()];
    core.browse_keep_columns(columns.clone());
    let text = toml::to_string_pretty(&core.settings).unwrap();
    let back: crate::settings::Settings = toml::from_str(&text).unwrap();
    assert_eq!(
        (
            back.browse_width,
            back.browse_sidebar_width,
            back.browse_columns
        ),
        (Some(413.0), Some(180.0), Some(columns))
    );
}

/// Both threads for the drive are at work when the tree wants to be read. It waited without saying so, and nobody looked again until the
/// next key or mouse move (Armin, 2027-01-01).
#[test]
fn a_tree_that_gets_no_thread_says_that_it_waits() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "home/trip", 0);
    wait(&mut core);
    core.browse.tree = None;
    // The thread that has read the folder gives its answer first, and its place after that.
    let end = Instant::now() + Duration::from_secs(10);
    while core.tree_readers.threads() > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    let (go, stop) = std::sync::mpsc::channel::<()>();
    let stop = Arc::new(std::sync::Mutex::new(stop));
    for _ in 0..crate::readers::Readers::IN_ONE_PLACE {
        let stop = Arc::clone(&stop);
        // A thread that has just read something may not be free yet.
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let place = crate::readers::Place::to_list(&root.join("home"));
            let stop = Arc::clone(&stop);
            let begun = core.tree_readers.run_now(place, move || {
                let _ = stop.lock().unwrap().recv();
            });
            if begun {
                break;
            }
            assert!(Instant::now() < end, "no thread gets free");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    core.tick();
    assert_eq!(drawn(&core), ["home"]);
    assert_eq!(core.browse_tree_waits(), (true, None));
    let again = core.tick_browse(core.now).expect("it looks again");
    assert!(
        again > core.now + core.frame_interval,
        "but not with every frame"
    );
    drop(go);
    wait(&mut core);
    assert_eq!(drawn(&core), ["home", "  other", "  trip*", "    in"]);
}
