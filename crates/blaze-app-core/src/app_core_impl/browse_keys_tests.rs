use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{
    checked_names, filter, focused, looks_undisturbed, plays, rows, settle, Undisturbed,
};
use super::*;
use crate::browse::{At, Layout};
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

pub(in crate::app_core_impl) fn press(core: &mut AppCore, chord: &str) {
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
/// another photo ([`space_goes_to_the_next_photo_as_in_the_viewer`]), and the keys that go to another row show the photo that's
/// there ([`a_photo_is_shown_at_once`]).
#[test]
fn no_command_reaches_the_photo_while_browse_has_the_keys() {
    let (_dir, root) = tree(&FILES);
    let files = || {
        let walk = crate::walk::Walk::new(&root, true, Box::new(|a, b| a.path().cmp(b.path())));
        walk.map(|e| e.into_path()).collect::<Vec<_>>()
    };
    let there = files();
    for &action in Action::ALL {
        // Delete is about the selected rows, and has tests of its own.
        if matches!(of_command(action), Meaning::Viewer | Meaning::Trash) {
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
            if chord.code == BlazeKey::Backspace {
                assert_eq!(
                    action,
                    Action::Prev,
                    "Space's counterpart (the owner, 2026-12-30)"
                );
                continue;
            }
            use BlazeKey::*;
            if matches!(
                chord.code,
                ArrowUp | ArrowDown | Home | End | PageUp | PageDown
            ) && !(chord.ctrl || chord.shift || chord.alt || chord.logo)
            {
                continue;
            }
            // With Command or Ctrl they turn what's on screen, from here too (the owner, 2026-12-30).
            let turns = matches!(action, Action::RotateCw | Action::RotateCcw);
            if turns && (chord.logo || chord.ctrl) {
                continue;
            }
            // Command-Return is View in here (the owner, 2026-12-29), and Export's by the photo.
            if action == Action::Export {
                let keys = Enter == chord.code || NumpadEnter == chord.code;
                assert!(
                    keys && (chord.logo || chord.ctrl),
                    "another key of Export's"
                );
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

/// Command-R turns what's on screen, and the keys stay in the list: Delete after it is about the row there. So do the other combinations for how a photo is looked
/// at, except + and -, which change the size of the pictures in here.
#[test]
fn with_command_the_photo_turns_from_the_list() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.browse_take_keys(true);
    core.browse_to(root.join("other"));
    settle(&mut core);
    let item = core.displayed_item.unwrap();
    let main = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    press(&mut core, "R");
    assert!(core.rotations.is_empty(), "a letter is a name's");
    press(&mut core, &format!("{main}+R"));
    assert_eq!(core.rotations.get(&item), Some(&Rotation::default().cw()));
    press(&mut core, chord("Cmd+L", "Ctrl+Shift+R"));
    assert!(core.rotations.is_empty(), "and back");
    press(&mut core, &format!("{main}+0"));
    assert_eq!(core.view.mode, ScaleMode::Original);
    press(&mut core, &format!("{main}+0"));
    assert_eq!(core.view.mode, ScaleMode::Fit, "0 goes there and back");
    assert!(core.browse_view().has_keys);
    assert_eq!(core.displayed_item, Some(item));
}

/// With no blue row there's nothing to rename, also when the photo on screen has the eye in this list (the owner, 2026-12-31).
#[test]
fn rename_without_a_blue_row_is_about_nothing() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.native_toast = true;
    core.browse_take_keys(true);
    core.browse_pick_none();
    assert_eq!(core.browse_view().selected, 0);
    press(&mut core, "F2");
    assert_eq!(core.file_to_name(), None);
    let said = core.toast_native.as_ref().map(|t| t.message.as_str());
    assert_eq!(said, Some("Nothing is selected in the file list"));
}

/// The film can be paused, the sound muted and a panel opened from here.
#[test]
fn what_leaves_the_photo_alone_still_works() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.browse_take_keys(true);
    let open = core.panels.help;
    core.handle(CoreEvent::MenuAction(Action::Help));
    assert!(core.panels.help != open || core.help_panel_visible() || core.overlay_shown);
    core.handle(CoreEvent::MenuAction(Action::Quit));
    let quits =
        |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit));
    assert!(core.effects.iter().any(quits));
}

/// Esc closes Blaze, as by the photo, wherever somebody is in Browse. Only typing ends first: a filter goes, and the field without one gives the
/// keys to the list (the owner, 2026-12-29 and 2027-01-01). So it's never more than two presses.
#[test]
fn esc_quits_and_a_filter_goes_first() {
    let quits = |core: &mut AppCore| {
        let asked = |e: &contract::CoreEffect| {
            matches!(e, contract::CoreEffect::ShellFlowAction(Action::Quit))
        };
        std::mem::take(&mut core.effects).iter().any(asked)
    };
    for in_the_field in [false, true] {
        let (_dir, root) = tree(&FILES);
        let mut core = viewing(&root, "trip", 0);
        let esc = |core: &mut AppCore| match in_the_field {
            true => core.browse_escape(),
            false => press(core, "Escape"),
        };
        core.browse_take_keys(!in_the_field);
        filter(&mut core, "x");
        core.browse_take_keys(!in_the_field);
        quits(&mut core);
        esc(&mut core);
        let view = core.browse_view();
        assert_eq!((&*view.filter, view.has_keys), ("", true));
        assert!(!quits(&mut core), "the filter first");
        settle(&mut core);
        if in_the_field {
            core.browse_take_keys(false); // Command-F once more, and nothing typed
            esc(&mut core);
            assert!(core.browse_view().has_keys && !quits(&mut core));
        }
        press(&mut core, "Escape");
        assert!(quits(&mut core) && core.browse_visible());
    }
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
    // All of them are selected, and one of two is checked: now both are, and then none.
    core.handle(CoreEvent::MenuAction(Action::SelectAll));
    assert_eq!(checked_names(&core), ["y.jpg"], "selecting isn't checking");
    press(&mut core, "V");
    assert_eq!(checked_names(&core), ["x.jpg", "y.jpg"]);
    assert!(core.selection.is_empty(), "none of the viewer's folder");
    press(&mut core, "V");
    assert_eq!(checked_names(&core), [""; 0]);
    core.handle(CoreEvent::MenuAction(Action::DeselectAll));
    press(&mut core, "V");
    assert_eq!(checked_names(&core), [""; 0], "nothing is selected");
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
    // On a folder the focus is somebody's own, and stays there.
    press(&mut core, "Home");
    assert_eq!(now(&core), (Some(4), "in".into()));
    press(&mut core, "Space");
    let (photo, focus) = now(&core);
    assert_ne!(photo, Some(4));
    assert_eq!(focus, "in");
    // In another folder, too, and Browse stays there.
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    let listed = rows(&core);
    press(&mut core, "Space");
    assert_ne!(core.playlist.current(), photo);
    assert_eq!(rows(&core), listed);
}

/// Backspace is its counterpart, in the list as beside the photo, and the focus goes along as with Space (the owner, 2026-12-30).
#[test]
fn backspace_goes_back_as_in_the_viewer() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 2);
    core.browse_take_keys(true);
    let now = |core: &AppCore| (core.playlist.current(), focused(core).unwrap());
    press(&mut core, "Space");
    press(&mut core, "Backspace");
    assert_eq!(now(&core), (Some(2), "c.jpg".into()));
    press(&mut core, "Backspace");
    assert_eq!(now(&core), (Some(1), "b.mp4".into()));
    assert!(core.browse_view().has_keys);
    // With Command it still means the selected file, and never the one before.
    let deletes = of_key(
        BlazeKey::Backspace,
        contract::Modifiers {
            logo: true,
            ..contract::Modifiers::NONE
        },
        Some(Action::Delete),
        Layout::List,
        true,
    );
    assert_eq!(deletes, Meaning::Trash);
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
fn only_space_and_backspace_go_to_another_photo_from_browse() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let n = crate::keymap::KeyChord::parse("N").unwrap();
    core.keymap.set_slot(Action::Next, 0, n);
    let b = crate::keymap::KeyChord::parse("B").unwrap();
    core.keymap.set_slot(Action::Prev, 0, b);
    core.browse_take_keys(true);
    press(&mut core, "N");
    press(&mut core, "B");
    assert_eq!(core.playlist.current(), Some(0));
    core.browse_take_keys(false);
    press(&mut core, "N");
    assert_eq!(core.playlist.current(), Some(1), "it is a key for Next");
}

/// A click shows a photo at once, and so do the arrows (the owner, 2026-12-28). A folder is only selected: looking into
/// it takes Return or a double-click.
#[test]
fn a_photo_is_shown_at_once() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let click = |core: &mut AppCore, name: &str| {
        let row = rows(core).iter().position(|n| n == name).unwrap();
        let version = core.browse_view().version;
        assert!(core.browse_click(crate::browse::At { version, row }));
        settle(core);
    };
    let now = |core: &AppCore| {
        let shown = core.displayed_item.or(core.target_item);
        let shown = core.source.path(shown.unwrap()).unwrap().to_owned();
        let name = shown.strip_prefix(&root).unwrap().display().to_string();
        (name.replace('\\', "/"), focused(core).unwrap())
    };
    let is = |shown: &str, at: &str| (shown.to_string(), at.to_string());
    click(&mut core, "d.jpg");
    assert_eq!(now(&core), is("trip/d.jpg", "d.jpg"));
    assert!(core.browse_view().has_keys, "the arrows go on from there");
    press(&mut core, "Up");
    assert_eq!(now(&core), is("trip/c.jpg", "c.jpg"));
    click(&mut core, "in");
    assert_eq!(now(&core), is("trip/c.jpg", "in"));
    // In a folder that the viewer isn't in: looking around changes nothing, and a click on a photo does.
    core.browse_to(root.join("other"));
    settle(&mut core);
    assert_eq!(core.source.len(), 5);
    let opens = |core: &AppCore| {
        let at = |e: &contract::CoreEffect| match e {
            contract::CoreEffect::BeginDirScan {
                cursor: blaze_core::open::Cursor::At(path),
                ..
            } => Some(path.clone()),
            _ => None,
        };
        core.effects.iter().find_map(at)
    };
    assert_eq!(opens(&core), None);
    click(&mut core, "z.jpg");
    assert_eq!(opens(&core), Some(root.join("other/z.jpg")));
    assert_eq!(rows(&core), ["z.jpg"]);
}

/// ⌘B opens it with the keys in the list, and closes it again. Tab hides it with the other panels, and then the keys are
/// the photo's. While it's hidden ⌘B brings everything back, as the other panels' keys do.
#[test]
fn browse_opens_closes_and_hides_like_a_panel() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let now = |core: &AppCore| (core.browse_on_screen(), core.browse_view().has_keys);
    core.toggle_browse();
    assert_eq!(now(&core), (false, false));
    core.toggle_browse();
    settle(&mut core);
    assert_eq!(now(&core), (true, true));
    press(&mut core, "Tab");
    assert_eq!(now(&core), (false, false));
    assert!(core.browse_visible(), "it comes back with the others");
    press(&mut core, "Space");
    assert_eq!(core.playlist.current(), Some(1));
    core.effects.clear();
    press(&mut core, "Tab");
    assert_eq!(now(&core), (true, false));
    let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert!(core.effects.iter().any(news), "the host has to hear of it");
    press(&mut core, "Tab");
    core.toggle_browse();
    assert_eq!(now(&core), (true, true));
    assert!(!core.panels.hidden);
    // Closed, there's nothing for Tab to hide.
    core.toggle_browse();
    press(&mut core, "Tab");
    assert!(!core.panels.hidden);
}

/// What can be dragged somewhere: files and folders on disk.
#[test]
fn a_row_knows_its_path() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let path = |core: &AppCore, row| core.browse_path(row).map(Path::to_path_buf);
    assert_eq!(path(&core, 0), Some(root.join("trip/in")));
    assert_eq!(path(&core, 1), Some(root.join("trip/a.jpg")));
    assert_eq!(path(&core, 99), None);
    filter(&mut core, "e");
    assert_eq!(rows(&core), ["e.jpg"]);
    assert_eq!(path(&core, 0), Some(root.join("trip/e.jpg")));
    core.browse_all_open();
    settle(&mut core);
    assert_eq!(path(&core, 0), Some(root.join("trip/a.jpg")));
}

/// While a film plays, a click and the arrows only select. Return opens the file.
#[test]
fn nothing_that_plays_is_ended_by_a_click() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    let version = core.browse_view().version;
    assert!(core.browse_click(crate::browse::At { version, row: 4 }));
    assert_eq!(focused(&core).as_deref(), Some("d.jpg"));
    press(&mut core, "Down");
    press(&mut core, "Home");
    press(&mut core, "End");
    looks_undisturbed(&core, &before, film, "clicks and arrows");
    press(&mut core, "Enter");
    assert_eq!(core.playlist.current(), Some(4));
}

/// A click that does nothing looks like a bug when nothing can be heard (the owner, 2027-01-02). Somebody who has paused loses nothing by accident.
#[test]
fn a_click_goes_on_from_something_paused() {
    use crate::video::VideoSessionState::{Paused, Playing};
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    let film = plays(&mut core);
    let click = |core: &mut AppCore| {
        let version = core.browse_view().version;
        core.browse_click(At { version, row: 4 });
        settle(core);
        core.playlist.current()
    };
    let now = |core: &mut AppCore, state| match &mut core.video {
        Some(crate::video_native::ActiveVideoBackend::Native(v)) => v.on_state_changed(film, state),
        _ => panic!("it plays"),
    };
    now(&mut core, Playing);
    assert_eq!(click(&mut core), Some(1), "it goes on");
    now(&mut core, Paused);
    assert!(core.space_toggles_video(), "Space goes on with it");
    assert_eq!(click(&mut core), Some(3));
}

/// The browser and the viewer stay together until somebody walks off by themselves (the owner asked, 2026-12-29). The
/// selected row goes along with the photo, whatever moves it, if it was on that photo.
#[test]
fn the_selected_row_goes_along_with_the_viewer() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 2);
    let now = |core: &AppCore| (core.playlist.current().unwrap(), focused(core).unwrap());
    // The keys are the viewer's.
    press(&mut core, "Space");
    assert_eq!(now(&core), (3, "d.jpg".into()));
    press(&mut core, "Shift+Space");
    assert_eq!(now(&core), (4, "e.jpg".into()));
    core.thumb_jump(0);
    settle(&mut core);
    assert_eq!(now(&core), (0, "a.jpg".into()));
    // Somebody is at another row, with a film on, which a click doesn't end.
    core.thumb_jump(1);
    settle(&mut core);
    plays(&mut core);
    let version = core.browse_view().version;
    core.browse_click(crate::browse::At { version, row: 5 });
    core.video = None;
    core.browse_take_keys(false);
    press(&mut core, "Space");
    assert_eq!(now(&core), (2, "e.jpg".into()));
    // The photo comes to that row, and they're together again.
    press(&mut core, "Space");
    press(&mut core, "Space");
    assert_eq!(now(&core), (4, "e.jpg".into()));
    core.thumb_jump(3);
    settle(&mut core);
    assert_eq!(now(&core), (3, "d.jpg".into()));
}

/// A photo that the filter hides doesn't take the selection away with it. That waits, and goes on with the next one that's
/// listed.
#[test]
fn the_selected_row_stays_while_the_photo_isnt_listed() {
    let (_dir, root) = tree(&["trip/a 1.jpg", "trip/b.jpg", "trip/c 1.jpg", "trip/d 1.jpg"]);
    let mut core = viewing(&root, "trip", 0);
    filter(&mut core, "1");
    let now = |core: &AppCore| (core.playlist.current().unwrap(), focused(core).unwrap());
    press(&mut core, "Space");
    assert_eq!(now(&core), (1, "a 1.jpg".into()));
    press(&mut core, "Space");
    assert_eq!(now(&core), (2, "c 1.jpg".into()));
}

/// The way back to the photo on screen, from another folder or past a filter.
#[test]
fn browse_finds_the_photo_on_screen_again() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 2);
    let away = |core: &AppCore| core.browse_view().viewer_is_elsewhere;
    assert!(!away(&core));
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    assert!(away(&core));
    core.browse_show_current();
    settle(&mut core);
    let there = |core: &AppCore| (core.browse_view().folder, focused(core), away(core));
    assert_eq!(
        there(&core),
        (Some(root.join("trip")), Some("c.jpg".into()), false)
    );
    assert_eq!(core.playlist.current(), Some(2), "the viewer hasn't moved");
    filter(&mut core, "e.jpg");
    assert!(away(&core));
    core.browse_show_current();
    settle(&mut core);
    assert_eq!(core.browse_view().filter, "");
    assert_eq!(
        there(&core),
        (Some(root.join("trip")), Some("c.jpg".into()), false)
    );
    core.browse_back();
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip/in")));
}

/// Return plays a film, as it does in the viewer, and so does a double-click. A photo is only shown. Return on what's
/// playing leaves it alone: Space is there to pause it.
#[test]
fn opening_a_film_plays_it() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let at = |core: &AppCore, name: &str| crate::browse::At {
        version: core.browse_view().version,
        row: rows(core).iter().position(|n| n == name).unwrap(),
    };
    core.browse_click(at(&core, "b.mp4"));
    settle(&mut core);
    assert_eq!(core.playlist.current(), Some(1));
    assert!(!core.space_toggles_video(), "a click only shows it");
    // The film's bytes are made up. On a busy computer FFmpeg has sometimes noticed that before anybody looks, and then nothing plays any more. So what counts is how many have
    // begun.
    let begun = |core: &AppCore| core.video_seq;
    let before = begun(&core);
    press(&mut core, "Enter");
    assert!(begun(&core) > before);
    let session = core.media_session_id();
    press(&mut core, "Enter");
    let now = core.media_session_id();
    assert!(now == session || now == 0, "the same one goes on");
    // Something else, on purpose, ends it.
    assert!(core.browse_open(at(&core, "d.jpg")));
    settle(&mut core);
    assert_eq!(core.playlist.current(), Some(3));
    assert!(!core.space_toggles_video());
    // Twice, faster than the film's picture can come.
    let before = begun(&core);
    core.browse_click(at(&core, "b.mp4"));
    core.browse_open(at(&core, "b.mp4"));
    settle(&mut core);
    assert!(begun(&core) > before);
}

/// Somebody who has gone on by the time a film is on screen doesn't want to hear it.
#[test]
fn a_film_that_was_left_doesnt_begin() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let at = |core: &AppCore, name: &str| crate::browse::At {
        version: core.browse_view().version,
        row: rows(core).iter().position(|n| n == name).unwrap(),
    };
    core.browse.plays = Some((core.item_id(1), core.displayed_item));
    core.browse_click(at(&core, "c.jpg"));
    settle(&mut core);
    core.browse_click(at(&core, "b.mp4"));
    settle(&mut core);
    assert_eq!(core.playlist.current(), Some(1));
    assert!(!core.space_toggles_video());
    // Gone with the viewer's own keys.
    core.thumb_jump(0);
    settle(&mut core);
    core.browse.plays = Some((core.item_id(1), core.displayed_item));
    core.thumb_jump(3);
    settle(&mut core);
    core.thumb_jump(1);
    settle(&mut core);
    assert!(!core.space_toggles_video());
}

/// Browse lists a folder that the viewer isn't in. What a sort takes out of it, and what Undo brings back, shows there
/// without anybody asking, and the viewer stays where it is.
#[test]
fn browse_shows_what_undo_does_in_a_folder_the_viewer_isnt_in() {
    use crate::quick_sort::{QuickSortSlot, SortMode};
    let with = ["in", "a.jpg", "b.mp4", "c.jpg", "d.jpg", "e.jpg"];
    let without = &["in", "b.mp4", "c.jpg", "d.jpg", "e.jpg"];
    let folders: [(&str, &[&str], &[&str]); 2] = [
        ("trip", without, &with),
        ("other", &["a.jpg", "z.jpg"], &["z.jpg"]),
    ];
    for (listed, sorted, undone) in folders {
        let (_dir, root) = tree(&FILES);
        let mut core = viewing(&root, "trip", 0);
        core.settings.quick_sort[0] = QuickSortSlot {
            folder: Some(root.join("other")),
            label: String::new(),
            mode: SortMode::Move,
        };
        let done = |core: &mut AppCore| {
            let end = Instant::now() + Duration::from_secs(20);
            while core.quick_sort_queue.as_ref().unwrap().busy() {
                assert!(Instant::now() < end, "no answer");
                std::thread::sleep(Duration::from_micros(200));
                core.poll_quick_sort();
            }
            settle(core);
        };
        core.browse_to(root.join(listed));
        settle(&mut core);
        core.quick_sort_to_slot(0);
        let inside = root.join("trip/in");
        let photos = vec![inside.join("x.jpg"), inside.join("y.jpg")];
        let deck = Arc::new(FsSource::new(photos));
        core.rebuild_playlist(deck, inside.clone(), Some(inside.clone()), false, 1);
        settle(&mut core); // Browse goes along
        core.browse_to(root.join(listed));
        done(&mut core);
        assert_eq!(rows(&core), sorted, "{listed}");
        core.undo();
        done(&mut core);
        assert_eq!(rows(&core), undone, "{listed}");
        assert_eq!((&core.root, core.playlist.current()), (&inside, Some(1)));
    }
}

/// A file leaves while its folder is being read. It's read once more, and nobody has to do anything for that: the host may
/// go to sleep as soon as there's nothing left to wait for.
#[test]
fn what_changes_while_a_folder_is_read_is_read_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let reads = Arc::<AtomicUsize>::default();
    let count = reads.clone();
    // It isn't read to the end before the file has left, however busy the computer is.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    core.browse.read = Some(Arc::new(move |folder, shown, stop| {
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            let _ = wait.lock().unwrap().recv();
        }
        crate::browse_folder::read(folder, shown, stop)
    }));
    core.browse_to(root.join("other"));
    core.tick();
    assert!(core.browse.reading.is_some());
    core.browse_hears_of(&[root.join("other/z.jpg")]);
    go.send(()).unwrap();
    while core.browse.reading.is_some() && reads.load(Ordering::Relaxed) < 2 {
        core.tick();
    }
    let again = core.browse.reading.is_some() || reads.load(Ordering::Relaxed) == 2;
    assert!(again, "it sleeps on old news");
    settle(&mut core);
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    assert_eq!(rows(&core), ["z.jpg"]);
}

/// Only videos, or videos and sound. The folders stay, so that somebody can go on from here, and so does the choice. Each
/// type says how many there are, whatever is filtered.
#[test]
fn files_are_listed_by_type() {
    use crate::media::{Media, Types};
    let files = [
        "trip/a.jpg",
        "trip/b.mp4",
        "trip/c.JPEG",
        "trip/d.pdf",
        "trip/e.png",
        "trip/lake.mp4",
        "trip/in/x.jpg",
        "trip/in/y.mp4",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    let counted = |core: &AppCore| {
        let view = core.browse_view();
        [Media::Photo, Media::Video, Media::Audio, Media::Document].map(|m| view.counts[m as usize])
    };
    assert_eq!(counted(&core), [3, 2, 0, 1]);
    let videos = Types::default().with(Media::Video, true);
    core.browse_set_types(videos);
    settle(&mut core);
    assert_eq!(rows(&core), ["in", "b.mp4", "lake.mp4"]);
    assert_eq!(counted(&core), [3, 2, 0, 1], "as many as there are");
    assert_eq!((core.browse_view().rows, core.browse_view().of), (3, 7));
    core.browse_set_types(videos.with(Media::Document, true));
    settle(&mut core);
    assert_eq!(rows(&core), ["in", "b.mp4", "d.pdf", "lake.mp4"]);
    // Together with a name.
    filter(&mut core, "lak");
    assert_eq!(rows(&core), ["lake.mp4"]);
    filter(&mut core, "");
    // All that's checked is what can be seen.
    core.select_all();
    assert_eq!(checked_names(&core), ["b.mp4", "d.pdf", "lake.mp4"]);
    core.browse_uncheck_all();
    // Their marks were drawn.
    core.effects.clear();

    // Another folder: the name is forgotten, the types aren't.
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    assert_eq!(rows(&core), ["y.mp4"]);
    assert_eq!(counted(&core), [1, 1, 0, 0]);
    core.browse_set_types(Types::default());
    settle(&mut core);
    assert_eq!(rows(&core), ["x.jpg", "y.mp4"]);
    looks_undisturbed(&core, &before, film, "by type");
}

/// By kind: photos before videos before documents, JPEGs side by side however their names end, and by name among those.
#[test]
fn files_are_sorted_by_kind() {
    use crate::browse::{Sort, SortBy};
    let files = [
        "trip/a.pdf",
        "trip/b.png",
        "trip/c.mp4",
        "trip/d.JPEG",
        "trip/e.jpg",
        "trip/f.jpg",
        "trip/g.mkv",
        "trip/zoo/x.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    let mut by_kind = |reversed: bool| {
        let by = SortBy::Kind;
        core.browse_set_sort(Sort { by, reversed });
        settle(&mut core);
        rows(&core).join(" ")
    };
    assert_eq!(
        by_kind(false),
        "zoo d.JPEG e.jpg f.jpg b.png g.mkv c.mp4 a.pdf"
    );
    assert_eq!(
        by_kind(true),
        "zoo a.pdf c.mp4 g.mkv b.png d.JPEG e.jpg f.jpg"
    );
}

/// The rows with their depth: "  x.jpg" is in the folder above it.
fn outline(core: &AppCore) -> Vec<String> {
    let row = |r| core.browse_row(r).unwrap();
    let line =
        |r: crate::browse::Row| "  ".repeat(r.depth) + &r.name + if r.is_open { "/" } else { "" };
    (0..core.browse_view().rows).map(|r| line(row(r))).collect()
}

/// The owner couldn't close C:\\PerfLogs, which nobody may look into, while another folder was open in the list (2026-12-30). With nothing in it the listing was as before,
/// so nobody drew its arrow anew.
#[test]
fn a_folder_with_nothing_in_it_closes_beside_another_open_one() {
    let (_dir, root) = tree(&FILES);
    for name in ["empty", "empty too"] {
        std::fs::create_dir(root.join(name)).unwrap();
    }
    let mut core = viewing(&root, "trip", 0);
    core.browse_to(root.clone());
    settle(&mut core);
    let at = |core: &AppCore, name: &str| {
        let mut rows = 0..core.browse_view().rows;
        let row = rows.find(|&r| core.browse_row(r).unwrap().name == name);
        At {
            version: core.browse_view().version,
            row: row.unwrap(),
        }
    };
    for name in ["trip", "empty", "empty too"] {
        for open in [true, false, true] {
            let row = at(&core, name);
            assert!(core.browse_set_open(row, open));
            settle(&mut core);
            // The hosts draw the rows anew for another version, and only then.
            assert_ne!(core.browse_view().version, row.version, "{name}, {open}");
            let now = core.browse_row(at(&core, name).row).unwrap();
            assert_eq!(now.is_open, open, "{name}");
        }
    }
}

/// The owner, 2026-12-29: the right arrow opens a folder in the list without going into it, as in Finder, and the left one
/// closes it. From a file in there, the left one goes to its folder first.
#[test]
fn a_folder_opens_in_the_list_with_the_arrows() {
    let files = [
        "trip/a.jpg",
        "trip/b.mp4",
        "trip/in/deep/z.jpg",
        "trip/in/x.jpg",
        "trip/in/y.jpg",
        "trip/other/w.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    let film = plays(&mut core);
    let before = Undisturbed::of(&core);
    core.browse_take_keys(true);
    press(&mut core, "Home");
    let shut = ["in", "other", "a.jpg", "b.mp4"];
    assert_eq!(outline(&core), shut);
    press(&mut core, "Right");
    let open = [
        "in/", "  deep", "  x.jpg", "  y.jpg", "other", "a.jpg", "b.mp4",
    ];
    assert_eq!(outline(&core), open);
    assert_eq!(
        core.browse_view().folder,
        Some(root.join("trip")),
        "nobody goes in"
    );
    assert_eq!(focused(&core).as_deref(), Some("in"));
    press(&mut core, "Right"); // it's open
    assert_eq!(outline(&core), open);
    press(&mut core, "Down");
    press(&mut core, "Right");
    assert_eq!(outline(&core)[..3], ["in/", "  deep/", "    z.jpg"]);
    looks_undisturbed(&core, &before, film, "opened");
    // Closed and opened again, it has what it had.
    press(&mut core, "Left");
    press(&mut core, "Left");
    assert_eq!(
        focused(&core).as_deref(),
        Some("in"),
        "from there to the one it's in"
    );
    press(&mut core, "Left");
    assert_eq!(outline(&core), shut);
    press(&mut core, "Left"); // nowhere to go
    assert_eq!(focused(&core).as_deref(), Some("in"));
    // Pictures side by side have no room for it, and the list has it again.
    press(&mut core, "Right");
    core.browse_set_layout(Layout::Grid);
    settle(&mut core);
    assert_eq!(outline(&core), shut);
    assert_eq!(
        core.browse_path(2),
        Some(&*root.join("trip/a.jpg")),
        "it can be dragged"
    );
    core.browse_set_layout(Layout::List);
    settle(&mut core);
    assert_eq!(outline(&core), open);
    // Elsewhere and back: it's as it was left.
    core.browse_to(root.join("trip/other"));
    settle(&mut core);
    assert_eq!(outline(&core), ["w.jpg"]);
    core.browse_back();
    settle(&mut core);
    assert_eq!(outline(&core), open);
    looks_undisturbed(&core, &before, film, "and back");
    // Closed with the pointer while somebody is at a photo in there: nothing is selected then, and Down goes on at the folder (task #414).
    let row = rows(&core).iter().position(|n| n == "y.jpg").unwrap();
    let version = core.browse_view().version;
    core.browse_focus(At { version, row });
    core.browse_set_open(At { version, row: 0 }, false);
    settle(&mut core);
    assert_eq!(focused(&core), None);
    press(&mut core, "Down");
    assert_eq!(focused(&core).as_deref(), Some("in"));
}

/// Every folder is sorted by itself, and a filter keeps the folder of what it finds.
#[test]
fn open_folders_are_sorted_and_filtered_each_by_itself() {
    use crate::browse::{Sort, SortBy};
    use crate::media::{Media, Types};
    let files = [
        "trip/a.jpg",
        "trip/lake.jpg",
        "trip/in/b.mp4",
        "trip/in/lake 2.jpg",
        "trip/in/sea.jpg",
        "trip/zoo/c.jpg",
    ];
    let (_dir, root) = tree(&files);
    let mut core = viewing(&root, "trip", 0);
    for name in ["zoo", "in"] {
        let row = rows(&core).iter().position(|n| n == name).unwrap();
        let version = core.browse_view().version;
        assert!(core.browse_set_open(At { version, row }, true));
        settle(&mut core);
    }
    let all = [
        "in/",
        "  b.mp4",
        "  lake 2.jpg",
        "  sea.jpg",
        "zoo/",
        "  c.jpg",
        "a.jpg",
        "lake.jpg",
    ];
    assert_eq!(outline(&core), all);
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    let back = [
        "zoo/",
        "  c.jpg",
        "in/",
        "  sea.jpg",
        "  lake 2.jpg",
        "  b.mp4",
        "lake.jpg",
        "a.jpg",
    ];
    assert_eq!(outline(&core), back);
    core.browse_set_sort(Sort::default());
    filter(&mut core, "lake");
    assert_eq!(outline(&core), ["in/", "  lake 2.jpg", "lake.jpg"]);
    filter(&mut core, "");
    core.browse_set_types(Types::default().with(Media::Video, true));
    settle(&mut core);
    assert_eq!(outline(&core), ["in/", "  b.mp4", "zoo/"]);
    core.browse_set_types(Types::default());
    settle(&mut core);
    assert_eq!(outline(&core), all);
}

/// A check is the file's, in the list of the folder around it and in its own.
#[test]
fn files_in_an_open_folder_are_checked_like_any_others() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "other", 0);
    core.browse_to(root.join("trip"));
    settle(&mut core);
    let at = |core: &AppCore, name: &str| At {
        version: core.browse_view().version,
        row: rows(core).iter().position(|n| n == name).unwrap(),
    };
    let folder = at(&core, "in");
    core.browse_set_open(folder, true);
    settle(&mut core);
    // From one in the folder to one after it, with Shift. The folder in between can't be checked.
    assert!(core.browse_check(at(&core, "y.jpg"), false));
    assert!(core.browse_check(at(&core, "b.mp4"), true));
    assert_eq!(checked_names(&core), ["y.jpg", "a.jpg", "b.mp4"]);
    assert_eq!(core.browse_view().checked, 3);
    // Closed, it's still checked, and one says so who goes there.
    core.browse_set_open(at(&core, "in"), false);
    settle(&mut core);
    assert_eq!(checked_names(&core), ["a.jpg", "b.mp4"]);
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    assert_eq!(checked_names(&core), ["y.jpg"]);
    core.browse_back();
    settle(&mut core);
    core.browse_set_open(at(&core, "in"), true);
    settle(&mut core);
    core.browse_uncheck_all();
    assert!(checked_names(&core).is_empty());
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    assert!(checked_names(&core).is_empty(), "and nowhere else, either");
}

/// A photo in an open folder is shown at once, and Browse stays where it is. The mark goes along when somebody moves on.
#[test]
fn a_photo_in_an_open_folder_is_shown_right_there() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let at = |core: &AppCore, name: &str| At {
        version: core.browse_view().version,
        row: rows(core).iter().position(|n| n == name).unwrap(),
    };
    core.browse_set_open(at(&core, "in"), true);
    settle(&mut core);
    core.effects.clear();
    assert!(core.browse_click(at(&core, "x.jpg")));
    // What the app does then: it opens the folder, at that photo.
    let asked = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginDirScan { .. });
    assert!(core.effects.iter().any(asked));
    let inside = root.join("trip/in");
    let photos = vec![inside.join("x.jpg"), inside.join("y.jpg")];
    let deck = Arc::new(FsSource::new(photos));
    core.rebuild_playlist(deck, inside.clone(), Some(inside.clone()), false, 0);
    settle(&mut core);
    assert_eq!(core.browse_view().folder, Some(root.join("trip")));
    let here = |core: &AppCore| {
        let row = |r| core.browse_row(r).unwrap();
        let here = (0..core.browse_view().rows).map(row).filter(|r| r.here);
        here.map(|r| r.name).collect::<Vec<_>>()
    };
    assert_eq!(
        (core.root.clone(), here(&core)),
        (root.join("trip/in"), vec!["x.jpg".to_string()])
    );
    core.thumb_jump(1);
    settle(&mut core);
    assert_eq!(here(&core), ["y.jpg"]);
    assert!(!core.browse_view().viewer_is_elsewhere);
}

/// Only what's new is read when a folder is opened: the one around it may be on a slow drive. Refresh reads all of them,
/// and what came or went in an open folder shows.
#[test]
fn opening_a_folder_reads_nothing_twice() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    let read = Arc::<std::sync::Mutex<Vec<String>>>::default();
    let note = read.clone();
    core.browse.read = Some(Arc::new(move |folder, shown, stop| {
        let name = folder.file_name().unwrap().to_str().unwrap().to_string();
        note.lock().unwrap().push(name);
        crate::browse_folder::read(folder, shown, stop)
    }));
    let at = |core: &AppCore, name: &str| At {
        version: core.browse_view().version,
        row: rows(core).iter().position(|n| n == name).unwrap(),
    };
    let been = || std::mem::take(&mut *read.lock().unwrap());
    core.browse_set_open(at(&core, "in"), true);
    settle(&mut core);
    assert_eq!(been(), ["in"]);
    core.browse_set_open(at(&core, "in"), false);
    settle(&mut core);
    assert!(been().is_empty());
    core.browse_set_open(at(&core, "in"), true);
    settle(&mut core);
    been();
    std::fs::write(root.join("trip/in/new.jpg"), b"x").unwrap();
    core.browse_hears_of(&[root.join("trip/in/new.jpg")]);
    settle(&mut core);
    assert_eq!(been(), ["trip", "in"]);
    assert_eq!(
        outline(&core)[..4],
        ["in/", "  new.jpg", "  x.jpg", "  y.jpg"]
    );
    // One that's gone or can't be read is only empty, or away.
    std::fs::remove_dir_all(root.join("trip/in")).unwrap();
    core.browse_refresh();
    settle(&mut core);
    assert_eq!(
        outline(&core),
        ["a.jpg", "b.mp4", "c.jpg", "d.jpg", "e.jpg"]
    );
}

/// Its key opens it and closes it, whoever has the keys, and only once while it's held. In Settings it can be another one.
#[test]
fn browse_has_a_key_that_can_be_changed() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 0);
    core.show_browse(false);
    let usual = match cfg!(target_os = "macos") {
        true => "Cmd+B",
        false => "Ctrl+B",
    };
    press(&mut core, usual);
    settle(&mut core);
    assert!(core.browse_on_screen() && core.browse_view().has_keys);
    press(&mut core, usual);
    assert!(!core.browse_on_screen());
    let troubles = core.keymap.merge_toml("[keys]\nbrowse = [\"F6\"]");
    assert!(troubles.is_empty(), "{troubles:?}");
    press(&mut core, usual);
    assert!(!core.browse_on_screen());
    let (key, mods) = (BlazeKey::F6, contract::Modifiers::default());
    for repeat in [false, true, true] {
        core.handle(CoreEvent::KeyDown { key, mods, repeat });
        assert!(core.browse_on_screen());
    }
}

/// Next in the menu bar is about the photo, and so it says while the list has the keys. It did nothing, and looked broken (Armin, 2026-12-31).
#[test]
fn next_in_the_menu_says_where_the_keys_are() {
    let (_dir, root) = tree(&FILES);
    let mut core = viewing(&root, "trip", 1);
    core.native_toast = true;
    core.browse_take_keys(true);
    for action in [Action::Next, Action::Prev, Action::Random] {
        core.toast_native = None;
        core.handle(CoreEvent::MenuAction(action));
        assert_eq!(core.playlist.current(), Some(1), "{action:?}");
        let said = core.toast_native.as_ref().map(|t| t.message.as_str());
        assert!(
            said.is_some_and(|s| s.contains("viewer")),
            "{action:?}: {said:?}"
        );
    }
    core.browse_take_keys(false);
    core.handle(CoreEvent::MenuAction(Action::Next));
    assert_eq!(core.playlist.current(), Some(2));
}
