//! winit → [`BlazeKey`] adapter (NS0, ADR-021).
//!
//! The one place winit's `KeyCode` is translated into Blaze Viewer's shell-neutral
//! [`BlazeKey`]. Keeping this glue in its own module (rather than in `blaze_key.rs`)
//! means the key *model* stays winit-free and moves into `blaze-app-core` untouched,
//! while this adapter stays behind in the winit shell — the future macOS AppKit
//! host adds a parallel `NSEvent → BlazeKey` adapter without touching either.
//!
//! Mapping is 1:1 by physical position (variant names mirror each other). Keys
//! the keymap can't name — modifiers, exotic function keys — map to `None`; the
//! shell then ignores them, exactly as before (an unnamed key never produced a
//! usable binding).

use blaze_app_core::PressedKeys;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, KeyCode, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::blaze_key::BlazeKey;

/// Only handle a media key the desktop delivered to this window. Holding
/// it must not repeatedly pause and resume playback.
pub fn media_toggle(code: KeyCode, repeat: bool) -> bool {
    code == KeyCode::MediaPlayPause && !repeat
}

/// Translate a winit physical `KeyCode` into a [`BlazeKey`], or `None` if Blaze Viewer
/// doesn't model that key (modifiers and any key outside the bindable set).
pub fn from_winit(code: KeyCode) -> Option<BlazeKey> {
    let key = match code {
        KeyCode::Space => BlazeKey::Space,
        KeyCode::Backspace => BlazeKey::Backspace,
        KeyCode::Enter => BlazeKey::Enter,
        KeyCode::NumpadEnter => BlazeKey::NumpadEnter,
        KeyCode::Escape => BlazeKey::Escape,
        KeyCode::Tab => BlazeKey::Tab,
        KeyCode::Delete => BlazeKey::Delete,
        KeyCode::Insert => BlazeKey::Insert,
        KeyCode::Home => BlazeKey::Home,
        KeyCode::End => BlazeKey::End,
        KeyCode::PageUp => BlazeKey::PageUp,
        KeyCode::PageDown => BlazeKey::PageDown,
        KeyCode::ArrowLeft => BlazeKey::ArrowLeft,
        KeyCode::ArrowRight => BlazeKey::ArrowRight,
        KeyCode::ArrowUp => BlazeKey::ArrowUp,
        KeyCode::ArrowDown => BlazeKey::ArrowDown,
        KeyCode::Equal => BlazeKey::Equal,
        KeyCode::Minus => BlazeKey::Minus,
        KeyCode::Comma => BlazeKey::Comma,
        KeyCode::Period => BlazeKey::Period,
        KeyCode::Slash => BlazeKey::Slash,
        KeyCode::Backslash => BlazeKey::Backslash,
        KeyCode::Semicolon => BlazeKey::Semicolon,
        KeyCode::Quote => BlazeKey::Quote,
        KeyCode::BracketLeft => BlazeKey::BracketLeft,
        KeyCode::BracketRight => BlazeKey::BracketRight,
        KeyCode::Backquote => BlazeKey::Backquote,
        KeyCode::NumpadAdd => BlazeKey::NumpadAdd,
        KeyCode::NumpadSubtract => BlazeKey::NumpadSubtract,
        KeyCode::NumpadMultiply => BlazeKey::NumpadMultiply,
        KeyCode::NumpadDivide => BlazeKey::NumpadDivide,
        KeyCode::NumpadDecimal => BlazeKey::NumpadDecimal,
        KeyCode::Digit0 => BlazeKey::Digit0,
        KeyCode::Digit1 => BlazeKey::Digit1,
        KeyCode::Digit2 => BlazeKey::Digit2,
        KeyCode::Digit3 => BlazeKey::Digit3,
        KeyCode::Digit4 => BlazeKey::Digit4,
        KeyCode::Digit5 => BlazeKey::Digit5,
        KeyCode::Digit6 => BlazeKey::Digit6,
        KeyCode::Digit7 => BlazeKey::Digit7,
        KeyCode::Digit8 => BlazeKey::Digit8,
        KeyCode::Digit9 => BlazeKey::Digit9,
        KeyCode::Numpad0 => BlazeKey::Numpad0,
        KeyCode::Numpad1 => BlazeKey::Numpad1,
        KeyCode::Numpad2 => BlazeKey::Numpad2,
        KeyCode::Numpad3 => BlazeKey::Numpad3,
        KeyCode::Numpad4 => BlazeKey::Numpad4,
        KeyCode::Numpad5 => BlazeKey::Numpad5,
        KeyCode::Numpad6 => BlazeKey::Numpad6,
        KeyCode::Numpad7 => BlazeKey::Numpad7,
        KeyCode::Numpad8 => BlazeKey::Numpad8,
        KeyCode::Numpad9 => BlazeKey::Numpad9,
        KeyCode::KeyA => BlazeKey::KeyA,
        KeyCode::KeyB => BlazeKey::KeyB,
        KeyCode::KeyC => BlazeKey::KeyC,
        KeyCode::KeyD => BlazeKey::KeyD,
        KeyCode::KeyE => BlazeKey::KeyE,
        KeyCode::KeyF => BlazeKey::KeyF,
        KeyCode::KeyG => BlazeKey::KeyG,
        KeyCode::KeyH => BlazeKey::KeyH,
        KeyCode::KeyI => BlazeKey::KeyI,
        KeyCode::KeyJ => BlazeKey::KeyJ,
        KeyCode::KeyK => BlazeKey::KeyK,
        KeyCode::KeyL => BlazeKey::KeyL,
        KeyCode::KeyM => BlazeKey::KeyM,
        KeyCode::KeyN => BlazeKey::KeyN,
        KeyCode::KeyO => BlazeKey::KeyO,
        KeyCode::KeyP => BlazeKey::KeyP,
        KeyCode::KeyQ => BlazeKey::KeyQ,
        KeyCode::KeyR => BlazeKey::KeyR,
        KeyCode::KeyS => BlazeKey::KeyS,
        KeyCode::KeyT => BlazeKey::KeyT,
        KeyCode::KeyU => BlazeKey::KeyU,
        KeyCode::KeyV => BlazeKey::KeyV,
        KeyCode::KeyW => BlazeKey::KeyW,
        KeyCode::KeyX => BlazeKey::KeyX,
        KeyCode::KeyY => BlazeKey::KeyY,
        KeyCode::KeyZ => BlazeKey::KeyZ,
        KeyCode::F1 => BlazeKey::F1,
        KeyCode::F2 => BlazeKey::F2,
        KeyCode::F3 => BlazeKey::F3,
        KeyCode::F4 => BlazeKey::F4,
        KeyCode::F5 => BlazeKey::F5,
        KeyCode::F6 => BlazeKey::F6,
        KeyCode::F7 => BlazeKey::F7,
        KeyCode::F8 => BlazeKey::F8,
        KeyCode::F9 => BlazeKey::F9,
        KeyCode::F10 => BlazeKey::F10,
        KeyCode::F11 => BlazeKey::F11,
        KeyCode::F12 => BlazeKey::F12,
        _ => return None,
    };
    Some(key)
}

/// The winit `KeyCode` at a [`BlazeKey`]'s position: the way back from [`from_winit`].
pub fn to_winit(key: BlazeKey) -> KeyCode {
    match key {
        BlazeKey::Space => KeyCode::Space,
        BlazeKey::Backspace => KeyCode::Backspace,
        BlazeKey::Enter => KeyCode::Enter,
        BlazeKey::NumpadEnter => KeyCode::NumpadEnter,
        BlazeKey::Escape => KeyCode::Escape,
        BlazeKey::Tab => KeyCode::Tab,
        BlazeKey::Delete => KeyCode::Delete,
        BlazeKey::Insert => KeyCode::Insert,
        BlazeKey::Home => KeyCode::Home,
        BlazeKey::End => KeyCode::End,
        BlazeKey::PageUp => KeyCode::PageUp,
        BlazeKey::PageDown => KeyCode::PageDown,
        BlazeKey::ArrowLeft => KeyCode::ArrowLeft,
        BlazeKey::ArrowRight => KeyCode::ArrowRight,
        BlazeKey::ArrowUp => KeyCode::ArrowUp,
        BlazeKey::ArrowDown => KeyCode::ArrowDown,
        BlazeKey::Equal => KeyCode::Equal,
        BlazeKey::Minus => KeyCode::Minus,
        BlazeKey::Comma => KeyCode::Comma,
        BlazeKey::Period => KeyCode::Period,
        BlazeKey::Slash => KeyCode::Slash,
        BlazeKey::Backslash => KeyCode::Backslash,
        BlazeKey::Semicolon => KeyCode::Semicolon,
        BlazeKey::Quote => KeyCode::Quote,
        BlazeKey::BracketLeft => KeyCode::BracketLeft,
        BlazeKey::BracketRight => KeyCode::BracketRight,
        BlazeKey::Backquote => KeyCode::Backquote,
        BlazeKey::NumpadAdd => KeyCode::NumpadAdd,
        BlazeKey::NumpadSubtract => KeyCode::NumpadSubtract,
        BlazeKey::NumpadMultiply => KeyCode::NumpadMultiply,
        BlazeKey::NumpadDivide => KeyCode::NumpadDivide,
        BlazeKey::NumpadDecimal => KeyCode::NumpadDecimal,
        BlazeKey::Digit0 => KeyCode::Digit0,
        BlazeKey::Digit1 => KeyCode::Digit1,
        BlazeKey::Digit2 => KeyCode::Digit2,
        BlazeKey::Digit3 => KeyCode::Digit3,
        BlazeKey::Digit4 => KeyCode::Digit4,
        BlazeKey::Digit5 => KeyCode::Digit5,
        BlazeKey::Digit6 => KeyCode::Digit6,
        BlazeKey::Digit7 => KeyCode::Digit7,
        BlazeKey::Digit8 => KeyCode::Digit8,
        BlazeKey::Digit9 => KeyCode::Digit9,
        BlazeKey::Numpad0 => KeyCode::Numpad0,
        BlazeKey::Numpad1 => KeyCode::Numpad1,
        BlazeKey::Numpad2 => KeyCode::Numpad2,
        BlazeKey::Numpad3 => KeyCode::Numpad3,
        BlazeKey::Numpad4 => KeyCode::Numpad4,
        BlazeKey::Numpad5 => KeyCode::Numpad5,
        BlazeKey::Numpad6 => KeyCode::Numpad6,
        BlazeKey::Numpad7 => KeyCode::Numpad7,
        BlazeKey::Numpad8 => KeyCode::Numpad8,
        BlazeKey::Numpad9 => KeyCode::Numpad9,
        BlazeKey::KeyA => KeyCode::KeyA,
        BlazeKey::KeyB => KeyCode::KeyB,
        BlazeKey::KeyC => KeyCode::KeyC,
        BlazeKey::KeyD => KeyCode::KeyD,
        BlazeKey::KeyE => KeyCode::KeyE,
        BlazeKey::KeyF => KeyCode::KeyF,
        BlazeKey::KeyG => KeyCode::KeyG,
        BlazeKey::KeyH => KeyCode::KeyH,
        BlazeKey::KeyI => KeyCode::KeyI,
        BlazeKey::KeyJ => KeyCode::KeyJ,
        BlazeKey::KeyK => KeyCode::KeyK,
        BlazeKey::KeyL => KeyCode::KeyL,
        BlazeKey::KeyM => KeyCode::KeyM,
        BlazeKey::KeyN => KeyCode::KeyN,
        BlazeKey::KeyO => KeyCode::KeyO,
        BlazeKey::KeyP => KeyCode::KeyP,
        BlazeKey::KeyQ => KeyCode::KeyQ,
        BlazeKey::KeyR => KeyCode::KeyR,
        BlazeKey::KeyS => KeyCode::KeyS,
        BlazeKey::KeyT => KeyCode::KeyT,
        BlazeKey::KeyU => KeyCode::KeyU,
        BlazeKey::KeyV => KeyCode::KeyV,
        BlazeKey::KeyW => KeyCode::KeyW,
        BlazeKey::KeyX => KeyCode::KeyX,
        BlazeKey::KeyY => KeyCode::KeyY,
        BlazeKey::KeyZ => KeyCode::KeyZ,
        BlazeKey::F1 => KeyCode::F1,
        BlazeKey::F2 => KeyCode::F2,
        BlazeKey::F3 => KeyCode::F3,
        BlazeKey::F4 => KeyCode::F4,
        BlazeKey::F5 => KeyCode::F5,
        BlazeKey::F6 => KeyCode::F6,
        BlazeKey::F7 => KeyCode::F7,
        BlazeKey::F8 => KeyCode::F8,
        BlazeKey::F9 => KeyCode::F9,
        BlazeKey::F10 => KeyCode::F10,
        BlazeKey::F11 => KeyCode::F11,
        BlazeKey::F12 => KeyCode::F12,
    }
}

/// What the key prints without Shift, for [`shortcut_code`]: `None` for a dead key, a key that
/// prints nothing or more than one character.
pub fn printed(event: &KeyEvent) -> Option<char> {
    if matches!(event.logical_key, Key::Dead(_)) {
        return None;
    }
    match event.key_without_modifiers() {
        Key::Character(s) => {
            let mut chars = s.chars();
            chars.next().filter(|_| chars.next().is_none())
        }
        _ => None,
    }
}

/// The key a press or release counts as (task #343): with Ctrl held, the letter or punctuation
/// the key prints, otherwise its position (`blaze_app_core::shortcut_key`). A key keeps the name
/// it was pressed with until it's let go. `None` for a key with no known position.
pub fn shortcut_code(keys: &mut PressedKeys, event: &KeyEvent, ctrl: bool) -> Option<KeyCode> {
    let PhysicalKey::Code(code) = event.physical_key else {
        return None;
    };
    let Some(position) = from_winit(code) else {
        return Some(code);
    };
    let key = match event.state {
        ElementState::Pressed => keys.press(position, printed(event), ctrl, event.repeat),
        ElementState::Released => keys.release(position),
    };
    Some(to_winit(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_play_pause_is_a_single_press_not_a_general_play_shortcut() {
        assert!(media_toggle(KeyCode::MediaPlayPause, false));
        assert!(!media_toggle(KeyCode::MediaPlayPause, true));
        assert!(!media_toggle(KeyCode::KeyP, false));
        assert_eq!(from_winit(KeyCode::MediaPlayPause), None);
    }

    #[test]
    fn maps_representative_keys() {
        assert_eq!(from_winit(KeyCode::KeyS), Some(BlazeKey::KeyS));
        assert_eq!(from_winit(KeyCode::Space), Some(BlazeKey::Space));
        assert_eq!(from_winit(KeyCode::Escape), Some(BlazeKey::Escape));
        assert_eq!(from_winit(KeyCode::ArrowLeft), Some(BlazeKey::ArrowLeft));
        assert_eq!(from_winit(KeyCode::Equal), Some(BlazeKey::Equal));
        assert_eq!(
            from_winit(KeyCode::NumpadEnter),
            Some(BlazeKey::NumpadEnter)
        );
        assert_eq!(from_winit(KeyCode::F11), Some(BlazeKey::F11));
    }

    #[test]
    fn unmodelled_keys_map_to_none() {
        // Modifiers are tracked as chord flags, never as the key itself.
        assert_eq!(from_winit(KeyCode::ShiftLeft), None);
        assert_eq!(from_winit(KeyCode::ControlRight), None);
        assert_eq!(from_winit(KeyCode::SuperLeft), None);
        // Exotic keys the keymap can't name.
        assert_eq!(from_winit(KeyCode::F13), None);
        assert_eq!(from_winit(KeyCode::PrintScreen), None);
    }

    #[test]
    fn to_winit_is_the_way_back() {
        for code in [
            KeyCode::KeyA,
            KeyCode::KeyZ,
            KeyCode::Digit6,
            KeyCode::Comma,
            KeyCode::Equal,
            KeyCode::NumpadAdd,
            KeyCode::Escape,
            KeyCode::F12,
        ] {
            assert_eq!(to_winit(from_winit(code).unwrap()), code);
        }
    }

    #[test]
    fn adapter_output_always_round_trips_through_the_name() {
        // Anything the adapter accepts must be a fully-named key (so a captured
        // chord can be displayed and persisted).
        for code in [
            KeyCode::KeyR,
            KeyCode::Digit0,
            KeyCode::NumpadAdd,
            KeyCode::Slash,
            KeyCode::Backquote,
        ] {
            let key = from_winit(code).unwrap();
            assert_eq!(BlazeKey::from_name(key.as_str()), Some(key));
        }
    }
}
