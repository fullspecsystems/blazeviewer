use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{
    checked_names, filter, focused, looks_undisturbed, plays, rows, settle, Undisturbed,
};
use super::*;
use crate::browse::Layout;
use crate::contract::CoreEvent;

const FILES: [&str; 8] = [
    "trip/a.jpg",
    "trip/b.mp4",
    "trip/c.jpg",
    "trip/d.jpg",
    "trip/e.jpg",
    "trip/in/x.jpg",
    "trip/in/y.jpg",
    "other/z.jpg",
];

fn press(core: &mut AppCore, chord: &str) {
    let chord = crate::keymap::KeyChord::parse(chord).unwrap();
    let mods = contract::Modifiers {
        ctrl: chord.ctrl,
        shift: chord.shift,
        alt: chord.alt,
        logo: chord.logo,
    };
    let key = chord.code;
    let repeat = false;
    core.handle(CoreEvent::KeyDown { key, mods, repeat });
    core.handle(CoreEvent::KeyUp { key });
    settle(core);
}

/// Finder's chord on the Mac and Explorer's elsewhere.
fn chord(mac: &'static str, pc: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        pc
    }
}

/// Through a list, into a folder and out again, and to a file, without the mouse. The viewer doesn't notice before that.
#[test]
fn a_tree_can_be_browsed_with_the_keys_alone() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    core.browse_take_keys(true);
    assert_eq!(
        rows(&core),
        ["in", "a.jpg", "b.mp4", "c.jpg", "d.jpg", "e.jpg"]
    );
    assert_eq!(focused(&core).as_deref(), Some("b.mp4"));
    press(&mut core, "Up");
    press(&mut core, "Up");
    assert_eq!(focused(&core).as_deref(), Some("in"));
    press(&mut core, "Enter");
    assert_eq!(
        (rows(&core), focused(&core)),
        (vec!["x.jpg".to_string(), "y.jpg".into()], None)
    );
    press(&mut core, "Down");
    assert_eq!(
        focused(&core).as_deref(),
        Some("x.jpg"),
        "it begins at the top"
    );
    press(&mut core, "End");
    assert_eq!(focused(&core).as_deref(), Some("y.jpg"));
    press(&mut core, chord("Cmd+Up", "Alt+Up"));
    assert_eq!(focused(&core).as_deref(), Some("in"));
    press(&mut core, chord("Cmd+Down", "Alt+Down"));
    press(&mut core, chord("Cmd+[", "Alt+Left"));
    assert_eq!(rows(&core).len(), 6);
    press(&mut core, chord("Cmd+]", "Alt+Right"));
    assert_eq!(rows(&core).len(), 2);
    press(&mut core, "Left");
    press(&mut core, "Right");
    press(&mut core, "Shift+Right");
    looks_undisturbed(&core, &before, film, "all of that");
    // Back to the folder that's open, and to another file in it.
    press(&mut core, chord("Cmd+Up", "Alt+Up"));
    press(&mut core, "End");
    press(&mut core, "Enter");
    assert_eq!(core.playlist.current(), Some(4));
}

/// Nobody who is at a row and presses Delete means the photo in the viewer. Every command there is, by key and from the
/// menu bar: the photo stays, its file stays, and nothing about it is asked, sent, copied or saved. Space alone goes to
/// another photo ([`space_goes_to_the_next_photo_as_in_the_viewer`]).
#[test]
fn no_command_reaches_the_photo_while_browse_has_the_keys() {
    let (_dir, root) = tree(&FILES);
    let files = || {
        let walk = crate::walk::Walk::new(&root, true, Box::new(|a, b| a.path().cmp(b.path())));
        walk.map(|e| e.into_path()).collect::<Vec<_>>()
    };
    let there = files();
    for &action in Action::ALL {
        if of_command(action) == Meaning::Viewer {
            continue;
        }
        let mut core = viewing(&root, "trip", 1);
        core.browse_take_keys(true);
        core.browse_to(root.join("other"));
        settle(&mut core);
        core.effects.clear();
        let (item, deck) = (core.displayed_item, core.source.clone());
        core.handle(CoreEvent::MenuAction(action));
        for chord in core.keymap.bindings_for(action).to_vec() {
            if chord.code == BlazeKey::Space {
                assert!(matches!(action, Action::Next | Action::SkipNext));
                continue;
            }
            press(&mut core, &chord.to_string());
        }
        for _ in 0..3 {
            core.tick();
        }
        assert_eq!(
            (core.displayed_item, core.playlist.current()),
            (item, item),
            "{action:?}"
        );
        assert!(Arc::ptr_eq(&core.source, &deck), "{action:?}: another deck");
        assert!(core.pending_delete.is_none(), "{action:?}");
        assert!(core.rotations.is_empty(), "{action:?}");
        for effect in &core.effects {
            use contract::CoreEffect::{PanelsChanged, RequestRender, SetWake};
            let quiet = matches!(effect, PanelsChanged | RequestRender | SetWake(_));
            assert!(quiet, "{action:?}: {effect:?}");
        }
        assert_eq!(files(), there, "{action:?}");
    }
}

/// The film can be paused, the sound muted and a panel opened from here.
#[test]
fn what_leaves_the_photo_alone_still_works() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.browse_take_keys(true);
    let open = core.panels.help;
    press(&mut core, "F1");
    core.handle(CoreEvent::MenuAction(Action::Help));
    assert!(core.panels.help != open || core.help_panel_visible() || core.overlay_shown);
    core.handle(CoreEvent::MenuAction(Action::Quit));
    let quits =
        |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit));
    assert!(core.effects.iter().any(quits));
}

/// Esc goes one step back at a time: first the filter, then the keys, and only then what it does in the viewer. It never
/// quits from in here.
#[test]
fn esc_goes_back_one_step_at_a_time() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    filter(&mut core, "x");
    core.effects.clear();
    press(&mut core, "Escape");
    assert_eq!(
        (&*core.browse_view().filter, core.browse_view().has_keys),
        ("", true)
    );
    press(&mut core, "Escape");
    assert!(!core.browse_view().has_keys && core.browse_visible());
    let quits =
        |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit));
    assert!(!core.effects.iter().any(quits));
    // The arrows are the viewer's again.
    press(&mut core, "Space");
    assert_eq!(core.playlist.current(), Some(1));
}

/// V checks the row somebody is at, and Select All what's listed. The photo in the viewer isn't among them.
#[test]
fn checking_by_key_is_about_the_rows() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    press(&mut core, "Down");
    press(&mut core, "Down");
    press(&mut core, "V");
    assert_eq!(checked_names(&core), ["y.jpg"]);
    core.handle(CoreEvent::MenuAction(Action::SelectAll));
    assert_eq!(checked_names(&core), ["x.jpg", "y.jpg"]);
    assert!(core.selection.is_empty(), "none of the viewer's folder");
    core.handle(CoreEvent::MenuAction(Action::DeselectAll));
    assert_eq!(checked_names(&core), [""; 0]);
    // A folder can't be checked.
    core.browse_up();
    settle(&mut core);
    press(&mut core, "V");
    assert_eq!(core.browse_view().checked, 0);
}

/// In the grid, with three tiles side by side.
#[test]
fn arrows_in_the_grid_go_every_way() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    core.browse_set_layout(Layout::Grid);
    core.browse_set_columns(3);
    // in a b / c d e
    let goes = |core: &mut AppCore, key: &str| {
        press(core, key);
        focused(core).unwrap()
    };
    assert_eq!(goes(&mut core, "Down"), "d.jpg");
    assert_eq!(goes(&mut core, "Down"), "d.jpg");
    assert_eq!(goes(&mut core, "Left"), "c.jpg");
    assert_eq!(goes(&mut core, "Left"), "b.mp4");
    assert_eq!(goes(&mut core, "Up"), "b.mp4");
    assert_eq!(goes(&mut core, "Home"), "in");
}

/// Somebody holds the arrow to blaze, and clicks in Browse. The viewer must hear that it's over.
#[test]
fn a_held_key_is_let_go_of() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let (key, mods, repeat) = (BlazeKey::Space, contract::Modifiers::NONE, false);
    core.handle(CoreEvent::KeyDown { key, mods, repeat });
    assert!(core.held_nav().is_some());
    core.browse_take_keys(true);
    assert!(core.held_nav().is_none());
    core.show_browse(false);
    assert!(!core.browse_view().has_keys, "closed, it has none");
    core.browse_take_keys(true);
    assert!(!core.browse_view().has_keys);
}

/// Space does what it does in the viewer (the owner, 2026-12-28), not what it does in Finder. The focus goes along if it
/// was on the photo on screen, so the arrows go on from there. The keys stay with Browse.
#[test]
fn space_goes_to_the_next_photo_as_in_the_viewer() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 2);
    core.browse_take_keys(true);
    let now = |core: &AppCore| (core.playlist.current(), focused(core).unwrap());
    assert_eq!(now(&core), (Some(2), "c.jpg".into()));
    press(&mut core, "Space");
    assert_eq!(now(&core), (Some(3), "d.jpg".into()));
    assert!(core.browse_view().has_keys);
    press(&mut core, "Shift+Space");
    assert_eq!(now(&core), (Some(4), "e.jpg".into()));
    // The arrows only go from row to row, and then the focus is somebody's own.
    press(&mut core, "Up");
    press(&mut core, "Up");
    assert_eq!(now(&core), (Some(4), "c.jpg".into()));
    press(&mut core, "Space");
    let (photo, focus) = now(&core);
    assert_ne!(photo, Some(4));
    assert_eq!(focus, "c.jpg");
    // In another folder, too, and Browse stays there.
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    let listed = rows(&core);
    press(&mut core, "Space");
    assert_ne!(core.playlist.current(), photo);
    assert_eq!(rows(&core), listed);
}

/// Held down, it goes from photo to photo until it's let go of, and the focus is on the last one.
#[test]
fn space_can_be_held_in_browse() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.browse_take_keys(true);
    let (key, mods) = (BlazeKey::Space, contract::Modifiers::NONE);
    for repeat in [false, true, true] {
        core.handle(CoreEvent::KeyDown { key, mods, repeat });
    }
    assert!(core.held_nav().is_some());
    core.handle(CoreEvent::KeyUp { key });
    assert!(core.held_nav().is_none());
    settle(&mut core);
    let photo = core
        .displayed_item
        .and_then(|i| core.source.path(i))
        .unwrap();
    assert_eq!(
        focused(&core).as_deref(),
        photo.file_name().unwrap().to_str()
    );
}

/// It's Space that does what it does in the viewer. Another key that somebody gave to Next would leave them with another
/// photo, like the rest of the keys for that.
#[test]
fn only_space_goes_to_another_photo_from_browse() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let n = crate::keymap::KeyChord::parse("N").unwrap();
    core.keymap.set_slot(Action::Next, 0, n);
    core.browse_take_keys(true);
    press(&mut core, "N");
    assert_eq!(core.playlist.current(), Some(0));
    core.browse_take_keys(false);
    press(&mut core, "N");
    assert_eq!(core.playlist.current(), Some(1), "it is a key for Next");
}
