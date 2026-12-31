use std::time::Duration;

use super::super::browse::folder_tests::{tree, viewing};
use super::super::browse::tests::{checked_names, focused, rows, settle};
use super::super::browse_keys::tests::press;
use super::*;
use crate::keymap::KeyChord;

const NONE: contract::Modifiers = contract::Modifiers::NONE;
const SHIFT: contract::Modifiers = contract::Modifiers {
    shift: true,
    ..contract::Modifiers::NONE
};

const FILES: [&str; 9] = [
    "trip/Day 2/x.jpg",
    "trip/_DSC1.jpg",
    "trip/Élan.jpg",
    "trip/florence.jpg",
    "trip/img 4021.jpg",
    "trip/img 4102.jpg",
    "trip/rome 2.jpg",
    "trip/rome.jpg",
    "trip/ruins.jpg",
];

fn toast(core: &AppCore) -> String {
    let toast = core.toast_native.as_ref();
    toast.map(|t| t.message.clone()).unwrap_or_default()
}

/// Letter by letter, as fast as somebody types. Whether each was the list's.
fn type_in(core: &mut AppCore, text: &str) -> Vec<bool> {
    let one = |c: char| {
        core.now += Duration::from_millis(100);
        let key = match c {
            ' ' => BlazeKey::Space,
            '+' => BlazeKey::Equal,
            '/' => BlazeKey::Slash,
            c => KeyChord::parse(&c.to_uppercase().to_string()).map_or(BlazeKey::Minus, |k| k.code),
        };
        let mods = if c.is_uppercase() || "+_".contains(c) {
            SHIFT
        } else {
            NONE
        };
        core.browse_type(key, mods, &c.to_string(), false)
    };
    text.chars().map(one).collect()
}

fn wait(core: &mut AppCore, millis: u64) {
    core.now += Duration::from_millis(millis);
    let now = core.now;
    core.tick_browse(now);
}

fn list(root: &std::path::Path) -> AppCore {
    let mut core = viewing(root, "trip", 0);
    core.browse_take_keys(true);
    settle(&mut core);
    core
}

/// "Typing letters does not navigate to the item with those letters. And it should." (the owner, 2026-12-30)
#[test]
fn letters_lead_to_a_name() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    let go = |core: &mut AppCore, text: &str| {
        wait(core, 5000);
        assert!(type_in(core, text).iter().all(|taken| *taken), "{text}");
        focused(core).unwrap()
    };
    assert_eq!(go(&mut core, "f"), "florence.jpg");
    assert_eq!(core.browse_view().typed, "Go to “f”");
    assert_eq!(go(&mut core, "ru"), "ruins.jpg");
    assert_eq!(
        go(&mut core, "rome"),
        "rome.jpg",
        "from the end on to the first one"
    );
    assert_eq!(go(&mut core, "rome "), "rome 2.jpg");
    assert_eq!(
        go(&mut core, "img 41"),
        "img 4102.jpg",
        "with a space in it"
    );
    assert_eq!(go(&mut core, "e"), "Élan.jpg", "accents don't count");
    assert_eq!(go(&mut core, "é"), "Élan.jpg");
    assert_eq!(go(&mut core, "_"), "_DSC1.jpg", "a sign that's no shortcut");
    assert_eq!(go(&mut core, "day"), "Day 2", "folders, too");
    assert_eq!(go(&mut core, "DAY"), "Day 2", "whatever Caps Lock says");
    // What's found is on screen, as with the arrows.
    go(&mut core, "florence");
    settle(&mut core);
    let on_screen = core.target_item.or(core.displayed_item).unwrap();
    assert!(core
        .source
        .path(on_screen)
        .unwrap()
        .ends_with("florence.jpg"));
    assert!(core.browse_view().has_keys);
}

#[test]
fn one_letter_goes_from_each_to_the_next() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    let mut seen = Vec::new();
    for pause in [100, 100, 100, 2000, 2000] {
        wait(&mut core, pause);
        type_in(&mut core, "r");
        seen.push(focused(&core).unwrap());
    }
    let names = [
        "rome.jpg",
        "rome 2.jpg",
        "ruins.jpg",
        "rome.jpg",
        "rome 2.jpg",
    ];
    assert_eq!(seen, names);
}

/// "al" on Album one led to Album two when it was typed once more (Fabio, 2026-12-30).
#[test]
fn a_name_typed_again_stays() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    for _ in 0..3 {
        type_in(&mut core, "img");
        assert_eq!(focused(&core).as_deref(), Some("img 4021.jpg"));
        wait(&mut core, 5000);
    }
    // Somebody is on the second one already.
    press(&mut core, "Down");
    assert_eq!(focused(&core).as_deref(), Some("img 4102.jpg"));
    type_in(&mut core, "i");
    assert_eq!(focused(&core).as_deref(), Some("img 4102.jpg"));
    wait(&mut core, 5000);
    type_in(&mut core, "i");
    assert_eq!(
        focused(&core).as_deref(),
        Some("img 4021.jpg"),
        "and the same letter goes on"
    );
}

/// The line below the list says what's typed, and that there's none. Then nothing moves.
#[test]
fn it_says_what_is_typed() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    type_in(&mut core, "rox");
    assert_eq!(focused(&core).as_deref(), Some("rome.jpg"));
    assert_eq!(core.browse_view().typed, "No name begins with “rox”");
    wait(&mut core, 2000);
    assert!(
        !core.browse_view().typed.is_empty(),
        "long enough to read it"
    );
    wait(&mut core, 1100);
    assert_eq!(core.browse_view().typed, "");
    type_in(&mut core, "f");
    let next = core
        .tick_browse(core.now)
        .expect("the line goes away by itself");
    assert!(next <= core.now + ONE_NAME);
    wait(&mut core, 1000);
    assert_eq!(core.browse_view().typed, "");
    // An arrow ends a name, too.
    type_in(&mut core, "r");
    press(&mut core, "Down");
    assert_eq!(core.browse_view().typed, "");
    type_in(&mut core, "f");
    assert_eq!(
        focused(&core).as_deref(),
        Some("florence.jpg"),
        "and not “rf”"
    );
}

/// What stays a shortcut in the list, unless it's in the middle of a name.
#[test]
fn signs_and_space_stay_shortcuts() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    for text in [" ", "+", "/", "V"] {
        wait(&mut core, 5000);
        assert_eq!(type_in(&mut core, text), [false], "{text:?}");
        assert_eq!(core.browse_view().typed, "");
    }
    // R turns the photo, which nobody can do from in here. So with Shift, it's the name's.
    assert_eq!(type_in(&mut core, "R"), [true]);
    wait(&mut core, 5000);
    assert_eq!(type_in(&mut core, "f +V"), [true; 4]);
    assert_eq!(core.browse_view().typed, "No name begins with “f +V”");
    // With Command, or Ctrl, it's a command.
    let command = contract::Modifiers {
        logo: cfg!(target_os = "macos"),
        ctrl: !cfg!(target_os = "macos"),
        ..NONE
    };
    assert!(!core.browse_type(BlazeKey::KeyF, command, "f", false));
    // Beside the photo it's all as before.
    core.browse_take_keys(false);
    assert_eq!(type_in(&mut core, "f r1"), [false; 4]);
}

/// A Mac says that an arrow prints U+F700, and F5 U+F708. In the middle of a name they're still an arrow and F5.
#[test]
fn an_arrow_is_no_letter() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    type_in(&mut core, "r");
    for (key, prints) in [
        (BlazeKey::ArrowDown, "\u{f701}"),
        (BlazeKey::Delete, "\u{f728}"),
        (BlazeKey::Backspace, "\u{7f}"),
        (BlazeKey::Enter, "\r"),
        (BlazeKey::F5, ""),
    ] {
        assert!(!core.browse_type(key, NONE, prints, false), "{key:?}");
    }
    assert_eq!(core.browse_view().typed, "Go to “r”");
}

/// A held key doesn't write the same letter again and again, and a held Space still goes from photo to photo.
#[test]
fn a_held_key_is_one_letter() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    assert!(core.browse_type(BlazeKey::KeyR, NONE, "r", false));
    let at = focused(&core);
    for _ in 0..20 {
        assert!(core.browse_type(BlazeKey::KeyR, NONE, "r", true));
    }
    assert_eq!(
        (focused(&core), core.browse_view().typed),
        (at, "Go to “r”".into())
    );
    wait(&mut core, 5000);
    assert!(!core.browse_type(BlazeKey::Space, NONE, " ", false));
    assert!(!core.browse_type(BlazeKey::Space, NONE, " ", true));
}

/// A letter that no name begins with is only that. The line below the list says so, and no message about shortcuts gets in the way (JD, 2026-12-31: it was nonsense). Only
/// for checking there's another key right here.
#[test]
fn a_letter_that_leads_nowhere_makes_no_fuss() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    core.native_toast = true;
    type_in(&mut core, "m");
    assert_eq!(core.browse_view().typed, "No name begins with “m”");
    assert!(core.toast_native.is_none(), "{}", toast(&core));
    wait(&mut core, 5000);
    type_in(&mut core, "v");
    let says = toast(&core);
    let key = core.browse_check_key().unwrap();
    assert_eq!(says, format!("To check files here, press {key}"));
}

/// Checking works in the list and beside the photo with the same keys.
#[test]
fn a_chord_checks_in_both_places() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    let chord = if cfg!(target_os = "macos") {
        "Cmd+K"
    } else {
        "Ctrl+K"
    };
    type_in(&mut core, "f");
    press(&mut core, chord);
    assert_eq!(checked_names(&core), ["florence.jpg"]);
    press(&mut core, chord);
    assert_eq!(checked_names(&core), [""; 0]);
    core.browse_take_keys(false);
    press(&mut core, chord);
    assert_eq!(checked_names(&core).len(), 1);
}

/// "Return, then F": what somebody opens gets the keys. A folder doesn't, or nobody could go on in it.
#[test]
fn whats_opened_with_return_has_the_keys() {
    let (_dir, root) = tree(&FILES);
    let mut core = list(&root);
    type_in(&mut core, "florence");
    press(&mut core, "Enter");
    assert!(!core.browse_view().has_keys);
    core.browse_take_keys(true);
    type_in(&mut core, "day");
    press(&mut core, "Enter");
    assert!(core.browse_view().has_keys);
    assert_eq!(rows(&core), ["x.jpg"]);
}

/// A folder with 100,000 files, and none of them begins like that.
#[test]
#[ignore = "a measurement: cargo test --release -p blaze-app-core browse_type -- --ignored --nocapture"]
fn how_long_it_takes_in_a_huge_folder() {
    let names: Vec<String> = (0..100_000).map(|n| format!("trip/Été {n}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, root) = tree(&names);
    let mut core = list(&root);
    let begun = Instant::now();
    type_in(&mut core, "x");
    println!("{:?} for {} rows", begun.elapsed(), core.browse_view().rows);
}
