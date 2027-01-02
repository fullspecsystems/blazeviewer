//! **Typing in the transcript's search field** (task #293): the one place the overlay takes keys. The
//! exception to ADR-023, and the rule that keeps its reason: only key **presses** go to the field while it
//! has the focus; key **releases** always go on to the core as well, so a key held when the focus moved can
//! never stay held. The Mac does the same (`CoreModel.swift`, "Typing in the transcript's search field").
//!
//! - Esc clears the text, and a second Esc gives the keyboard back to the app.
//! - Return goes to the chosen place; Up and Down choose.
//! - Chords with Ctrl or Alt keep their meaning, except Ctrl+A, C, V, X and Z, which belong to the text.
//! - Ctrl+F leads to the field while the tab is open (decided by the shell, before this).
//! - A click on the picture, the tab closing or the window losing the focus end it (the shell).
//! - Ctrl+A and the others go by the letter printed on the key, as every shortcut with Ctrl does (task
//!   #343): the shell hands over the key it counts as, not its position.
//! - AltGr typing a character is typing, not a chord (task #343). Windows reports AltGr as Ctrl and Alt
//!   together; winit leaves both out for the right Alt key on a layout that has AltGr, but left Ctrl and
//!   Alt held together still arrive as both.

use winit::keyboard::{Key, KeyCode};

/// Where a key goes while the field has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKey {
    /// To the field: a letter, a deletion, a move in the text, a text chord.
    Field,
    /// To the app as usual: every release, and chords that aren't the text's.
    App,
    /// Esc with text: empty the field.
    Clear,
    /// Esc on an empty field: the keyboard goes back to the app.
    Leave,
    /// Return: go to the chosen place.
    Go,
    Next,
    Previous,
}

/// Ctrl and Alt together made the key give a character other than its own: AltGr typing (German
/// Ctrl+Alt+Q gives "@"), which belongs to the field. On a layout without AltGr, Ctrl+Alt+Q gives "q",
/// and stays a chord.
pub fn types_with_alt_gr(
    mods: blaze_app_core::contract::Modifiers,
    text: Option<&str>,
    printed: Option<char>,
) -> bool {
    let mut chars = text.unwrap_or_default().chars();
    let one = chars.next().filter(|_| chars.next().is_none());
    mods.ctrl
        && mods.alt
        && one.is_some_and(|c| {
            !c.is_control() && Some(c.to_lowercase().next().unwrap_or(c)) != printed
        })
}

/// With AltGr held, a key that types something has nothing to do with the shortcut of the bare key, also when it only begins an accent:
/// the German euro opened Export, and the brace on 0 made a text its usual size (Armin, 2027-01-01). Space and the arrows are themselves.
pub fn may_type(key: &Key) -> bool {
    matches!(key, Key::Character(_) | Key::Dead(_))
}

/// The modifiers a shortcut counts with. AltGr is Ctrl and Alt together, as Windows has it, and Blaze has no shortcut there.
pub fn shortcut_mods(
    mods: blaze_app_core::contract::Modifiers,
    alt_gr: bool,
) -> blaze_app_core::contract::Modifiers {
    blaze_app_core::contract::Modifiers {
        ctrl: mods.ctrl || alt_gr,
        alt: mods.alt || alt_gr,
        ..mods
    }
}

/// The modifiers a key in the field counts with: none of Ctrl and Alt when AltGr typed it.
pub fn chord_mods(
    mods: blaze_app_core::contract::Modifiers,
    alt_gr: bool,
) -> blaze_app_core::contract::Modifiers {
    if alt_gr {
        blaze_app_core::contract::Modifiers {
            ctrl: false,
            alt: false,
            ..mods
        }
    } else {
        mods
    }
}

/// What the core is told about a key: everything when the field hasn't the focus, and while it has, only
/// releases and the chords that aren't the text's. The shell sends the rest to the field.
pub fn for_core(
    focused: bool,
    pressed: bool,
    code: KeyCode,
    mods: blaze_app_core::contract::Modifiers,
    has_text: bool,
) -> bool {
    !focused || route(pressed, code, mods.ctrl, mods.alt, has_text) == SearchKey::App
}

/// What the overlay's field hears for a command from the menu, while somebody types in it: Select All and Copy are about its words
/// then, as their keys are. They were about the page or the photo (Codex, 2027-01-01). `None`: the command isn't a field's. Undo
/// isn't, as the menu names what it undoes.
pub fn for_a_field(action: blaze_app_core::action::Action) -> Option<egui::Event> {
    use blaze_app_core::action::Action;
    match action {
        Action::Copy => Some(egui::Event::Copy),
        Action::SelectAll => Some(egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }),
        _ => None,
    }
}

/// Where `code` goes while the search field has the focus.
pub fn route(pressed: bool, code: KeyCode, ctrl: bool, alt: bool, has_text: bool) -> SearchKey {
    if !pressed {
        // Always on to the core, whatever the field did with the press: a held key must be let go.
        return SearchKey::App;
    }
    match code {
        KeyCode::Escape if has_text => SearchKey::Clear,
        KeyCode::Escape => SearchKey::Leave,
        KeyCode::Enter | KeyCode::NumpadEnter => SearchKey::Go,
        KeyCode::ArrowDown => SearchKey::Next,
        KeyCode::ArrowUp => SearchKey::Previous,
        KeyCode::KeyA | KeyCode::KeyC | KeyCode::KeyV | KeyCode::KeyX | KeyCode::KeyZ
            if ctrl && !alt =>
        {
            SearchKey::Field
        }
        _ if ctrl || alt => SearchKey::App,
        // Function keys and the media keys aren't text.
        KeyCode::F1
        | KeyCode::F2
        | KeyCode::F3
        | KeyCode::F4
        | KeyCode::F5
        | KeyCode::F6
        | KeyCode::F7
        | KeyCode::F8
        | KeyCode::F9
        | KeyCode::F10
        | KeyCode::F11
        | KeyCode::F12
        | KeyCode::MediaPlayPause
        | KeyCode::MediaTrackNext
        | KeyCode::MediaTrackPrevious
        | KeyCode::MediaStop => SearchKey::App,
        _ => SearchKey::Field,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_go_to_the_field_and_esc_clears_then_leaves() {
        assert_eq!(
            route(true, KeyCode::KeyR, false, false, false),
            SearchKey::Field
        );
        assert_eq!(
            route(true, KeyCode::Space, false, false, true),
            SearchKey::Field
        );
        assert_eq!(
            route(true, KeyCode::ArrowLeft, false, false, true),
            SearchKey::Field
        );
        assert_eq!(
            route(true, KeyCode::Backspace, false, false, true),
            SearchKey::Field
        );
        assert_eq!(
            route(true, KeyCode::Escape, false, false, true),
            SearchKey::Clear
        );
        assert_eq!(
            route(true, KeyCode::Escape, false, false, false),
            SearchKey::Leave
        );
        assert_eq!(
            route(true, KeyCode::Enter, false, false, true),
            SearchKey::Go
        );
        assert_eq!(
            route(true, KeyCode::ArrowDown, false, false, true),
            SearchKey::Next
        );
        assert_eq!(
            route(true, KeyCode::ArrowUp, false, false, true),
            SearchKey::Previous
        );
    }

    #[test]
    fn chords_keep_their_meaning_except_the_texts() {
        for code in [
            KeyCode::KeyA,
            KeyCode::KeyC,
            KeyCode::KeyV,
            KeyCode::KeyX,
            KeyCode::KeyZ,
        ] {
            assert_eq!(
                route(true, code, true, false, true),
                SearchKey::Field,
                "{code:?}"
            );
        }
        assert_eq!(
            route(true, KeyCode::KeyO, true, false, true),
            SearchKey::App,
            "Ctrl+O opens"
        );
        assert_eq!(
            route(true, KeyCode::KeyF, false, true, true),
            SearchKey::App,
            "Alt+F, the menu"
        );
        assert_eq!(
            route(true, KeyCode::F11, false, false, true),
            SearchKey::App
        );
    }

    /// ADR-023's reason, kept: an arrow held while the focus goes to the field is let go when it's released.
    #[test]
    fn an_arrow_held_while_the_focus_moves_to_the_field_is_let_go() {
        use blaze_app_core::contract::{CoreEvent, Modifiers};
        use blaze_app_core::BlazeKey;
        let mut core = blaze_app_core::AppCore::headless(blaze_app_core::Viewport {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        });
        let mods = Modifiers::default();
        // Pressed before the field has the focus: the core holds it.
        assert!(for_core(false, true, KeyCode::ArrowRight, mods, false));
        core.handle(CoreEvent::KeyDown {
            key: BlazeKey::ArrowRight,
            mods,
            repeat: false,
        });
        assert!(core.held_nav().is_some(), "held");
        // Ctrl+F: now the field has the focus. Its repeats are the field's...
        assert!(!for_core(true, true, KeyCode::ArrowRight, mods, false));
        // ...but the release goes on to the core.
        assert!(for_core(true, false, KeyCode::ArrowRight, mods, false));
        core.handle(CoreEvent::KeyUp {
            key: BlazeKey::ArrowRight,
        });
        assert_eq!(core.held_nav(), None, "nothing stays held");
    }

    #[test]
    fn alt_gr_typing_is_the_fields_and_ctrl_alt_on_its_own_stays_a_chord() {
        use blaze_app_core::contract::Modifiers;
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        // German Ctrl+Alt+Q gives "@": typing. It goes to the field, as a plain letter does.
        assert!(types_with_alt_gr(ctrl_alt, Some("@"), Some('q')));
        let mods = chord_mods(ctrl_alt, true);
        assert_eq!(
            route(true, KeyCode::KeyQ, mods.ctrl, mods.alt, true),
            SearchKey::Field
        );
        // On a US keyboard Ctrl+Alt+Q gives "q", or nothing: a chord, the app's.
        assert!(!types_with_alt_gr(ctrl_alt, Some("q"), Some('q')));
        assert!(!types_with_alt_gr(ctrl_alt, None, Some('q')));
        assert_eq!(route(true, KeyCode::KeyQ, true, true, true), SearchKey::App);
        // Ctrl alone is never AltGr, nor is a control character.
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        assert!(!types_with_alt_gr(ctrl, Some("@"), Some('q')));
        assert!(!types_with_alt_gr(ctrl_alt, Some("\u{11}"), Some('q')));
        // The right AltGr key: winit already leaves out Ctrl and Alt, so the "@" is a plain key.
        assert_eq!(
            route(true, KeyCode::KeyQ, false, false, true),
            SearchKey::Field
        );
    }

    #[test]
    fn what_alt_gr_types_is_no_shortcut() {
        use blaze_app_core::contract::Modifiers;
        use blaze_app_core::{keymap::Keymap, BlazeKey};
        use winit::keyboard::NamedKey;
        assert!(may_type(&Key::Character("€".into())));
        assert!(may_type(&Key::Dead(Some('`'))), "the French one on 7");
        assert!(!may_type(&Key::Named(NamedKey::ArrowRight)));
        assert!(!may_type(&Key::Named(NamedKey::AltGraph)));
        let keys = Keymap::defaults();
        let bare = Modifiers::default();
        assert_eq!(shortcut_mods(bare, false), bare);
        for key in BlazeKey::ALL {
            let chord = shortcut_mods(bare, true).chord_with(key);
            assert_eq!(keys.action_for(&chord), None, "{key:?}");
        }
        let held = Modifiers {
            shift: true,
            ..bare
        };
        assert!(shortcut_mods(held, true).shift);
    }

    #[test]
    fn every_release_goes_on_to_the_app() {
        for code in [
            KeyCode::ArrowRight,
            KeyCode::KeyR,
            KeyCode::Escape,
            KeyCode::Enter,
        ] {
            for (ctrl, text) in [(false, false), (true, true)] {
                assert_eq!(
                    route(false, code, ctrl, false, text),
                    SearchKey::App,
                    "{code:?}"
                );
            }
        }
    }
}
