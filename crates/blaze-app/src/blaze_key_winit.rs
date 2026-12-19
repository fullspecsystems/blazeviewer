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

use winit::keyboard::KeyCode;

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
