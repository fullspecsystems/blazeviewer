//! Which key a press counts as for the shortcuts (task #343). There's one rule, and both shells use it.
//!
//! Keys are named by their position ([`BlazeKey`]) so that Z and X sit side by side on every keyboard.
//! With Command or Ctrl held, though, people go by what is printed on the key: on a French keyboard
//! Ctrl+A is the key printed A, which is where Q is on a US one. So with Command or Ctrl:
//!
//! 1. The digit row, the number pad and keys that print nothing keep their position. On a French
//!    keyboard the 6 key prints "-", and Ctrl+6 stays Ctrl+6.
//! 2. A key that prints an ASCII letter (without Shift) counts as that letter.
//! 3. A key that prints `,` `.` `/` `;` `=` `-` `[` `]` `'` `\` or `` ` `` counts as that one, and `+`
//!    counts as `=` (the German + key).
//! 4. Everything else keeps its position: Russian, Greek and Hebrew letters, dead keys.
//!
//! Without Command or Ctrl, every key keeps its position, as before.
//!
//! The shell passes the character the key prints without Shift, or `None` for a dead key or a key
//! that prints nothing. On Windows and Linux that's winit's `key_without_modifiers`. On the Mac the
//! host reads the keyboard layout's own table (`KeyPrint.swift`), with Command held when it is:
//! AppKit's `charactersIgnoringModifiers` keeps Shift, and a layout may print something else with
//! Command, as "Dvorak - QWERTY ⌘" and the Russian one do. There both Command and Control count.
//! On Windows, AltGr arrives as Ctrl and Alt together. Typing with it is the text field's business,
//! decided by the shell before a key gets here.
//!
//! A key keeps the name it was pressed with until it's let go, whatever happens to Command or Ctrl
//! in between, or the core would be told to let go of a key it never held. [`PressedKeys`] keeps
//! that record.
//!
//! The Windows virtual-key codes behave the same way, which is what Windows programs go by.
//! On a US keyboard nothing changes.

use crate::blaze_key::BlazeKey;

/// The key a press counts as: `position` is where the key is, `printed` what it prints without
/// Shift, and `command` whether Command or Control (Mac) or Ctrl (Windows, Linux) is held.
pub fn shortcut_key(position: BlazeKey, printed: Option<char>, command: bool) -> BlazeKey {
    if !command || !may_follow_its_print(position) {
        return position;
    }
    printed
        .and_then(|c| by_print(c.to_ascii_lowercase()))
        .unwrap_or(position)
}

/// The letter and punctuation keys. The digit row, the number pad, the function keys and the
/// keys that move or edit keep their place whatever they print.
pub(crate) fn may_follow_its_print(position: BlazeKey) -> bool {
    use BlazeKey::*;
    matches!(
        position,
        KeyA | KeyB
            | KeyC
            | KeyD
            | KeyE
            | KeyF
            | KeyG
            | KeyH
            | KeyI
            | KeyJ
            | KeyK
            | KeyL
            | KeyM
            | KeyN
            | KeyO
            | KeyP
            | KeyQ
            | KeyR
            | KeyS
            | KeyT
            | KeyU
            | KeyV
            | KeyW
            | KeyX
            | KeyY
            | KeyZ
            | Equal
            | Minus
            | Comma
            | Period
            | Slash
            | Backslash
            | Semicolon
            | Quote
            | BracketLeft
            | BracketRight
            | Backquote
    )
}

/// The key named by what it prints, for the characters rules 2 and 3 count.
fn by_print(c: char) -> Option<BlazeKey> {
    use BlazeKey::*;
    if c.is_ascii_lowercase() {
        return BlazeKey::from_name(c.encode_utf8(&mut [0; 4]));
    }
    Some(match c {
        ',' => Comma,
        '.' => Period,
        '/' => Slash,
        ';' => Semicolon,
        '=' | '+' => Equal,
        '-' => Minus,
        '[' => BracketLeft,
        ']' => BracketRight,
        '\'' => Quote,
        '\\' => Backslash,
        '`' => Backquote,
        _ => return None,
    })
}

/// The name each held key was pressed with, so its release and its repeats carry the same one.
#[derive(Debug, Default, Clone)]
pub struct PressedKeys {
    held: Vec<(BlazeKey, BlazeKey)>,
}

impl PressedKeys {
    /// A press of the key at `position`. A repeat keeps the name of the first press.
    pub fn press(
        &mut self,
        position: BlazeKey,
        printed: Option<char>,
        command: bool,
        repeat: bool,
    ) -> BlazeKey {
        if let Some(i) = self.held.iter().position(|&(p, _)| p == position) {
            if repeat {
                return self.held[i].1;
            }
            self.held.swap_remove(i);
        }
        let key = shortcut_key(position, printed, command);
        self.held.push((position, key));
        key
    }

    /// The key at `position` was let go: the name it was pressed with, or its position if its
    /// press never came here.
    pub fn release(&mut self, position: BlazeKey) -> BlazeKey {
        match self.held.iter().position(|&(p, _)| p == position) {
            Some(i) => self.held.swap_remove(i).1,
            None => position,
        }
    }

    /// The window lost the focus: its releases go elsewhere.
    pub fn clear(&mut self) {
        self.held.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlazeKey::*;

    /// What each key prints without Shift, `None` for a dead key.
    type Layout = &'static [(BlazeKey, Option<char>)];

    const US: Layout = &[
        (Backquote, Some('`')),
        (Digit1, Some('1')),
        (Digit2, Some('2')),
        (Digit3, Some('3')),
        (Digit4, Some('4')),
        (Digit5, Some('5')),
        (Digit6, Some('6')),
        (Digit7, Some('7')),
        (Digit8, Some('8')),
        (Digit9, Some('9')),
        (Digit0, Some('0')),
        (Minus, Some('-')),
        (Equal, Some('=')),
        (KeyQ, Some('q')),
        (KeyW, Some('w')),
        (KeyE, Some('e')),
        (KeyR, Some('r')),
        (KeyT, Some('t')),
        (KeyY, Some('y')),
        (KeyU, Some('u')),
        (KeyI, Some('i')),
        (KeyO, Some('o')),
        (KeyP, Some('p')),
        (BracketLeft, Some('[')),
        (BracketRight, Some(']')),
        (Backslash, Some('\\')),
        (KeyA, Some('a')),
        (KeyS, Some('s')),
        (KeyD, Some('d')),
        (KeyF, Some('f')),
        (KeyG, Some('g')),
        (KeyH, Some('h')),
        (KeyJ, Some('j')),
        (KeyK, Some('k')),
        (KeyL, Some('l')),
        (Semicolon, Some(';')),
        (Quote, Some('\'')),
        (KeyZ, Some('z')),
        (KeyX, Some('x')),
        (KeyC, Some('c')),
        (KeyV, Some('v')),
        (KeyB, Some('b')),
        (KeyN, Some('n')),
        (KeyM, Some('m')),
        (Comma, Some(',')),
        (Period, Some('.')),
        (Slash, Some('/')),
        (Space, Some(' ')),
        (Tab, Some('\t')),
        (Enter, Some('\r')),
        (NumpadAdd, Some('+')),
        (NumpadSubtract, Some('-')),
        (NumpadDecimal, Some('.')),
        (NumpadDivide, Some('/')),
        (Numpad1, Some('1')),
        (Escape, None),
        (ArrowLeft, None),
        (F5, None),
        (Delete, None),
    ];

    /// French AZERTY on Windows.
    const FRENCH: Layout = &[
        (Backquote, Some('²')),
        (Digit1, Some('&')),
        (Digit2, Some('é')),
        (Digit3, Some('"')),
        (Digit4, Some('\'')),
        (Digit5, Some('(')),
        (Digit6, Some('-')),
        (Digit7, Some('è')),
        (Digit8, Some('_')),
        (Digit9, Some('ç')),
        (Digit0, Some('à')),
        (Minus, Some(')')),
        (Equal, Some('=')),
        (KeyQ, Some('a')),
        (KeyW, Some('z')),
        (KeyE, Some('e')),
        (KeyR, Some('r')),
        (KeyT, Some('t')),
        (KeyY, Some('y')),
        (KeyU, Some('u')),
        (KeyI, Some('i')),
        (KeyO, Some('o')),
        (KeyP, Some('p')),
        (BracketLeft, None), // ^, a dead key
        (BracketRight, Some('$')),
        (KeyA, Some('q')),
        (KeyS, Some('s')),
        (KeyD, Some('d')),
        (KeyF, Some('f')),
        (KeyG, Some('g')),
        (KeyH, Some('h')),
        (KeyJ, Some('j')),
        (KeyK, Some('k')),
        (KeyL, Some('l')),
        (Semicolon, Some('m')),
        (Quote, Some('ù')),
        (Backslash, Some('*')),
        (KeyZ, Some('w')),
        (KeyX, Some('x')),
        (KeyC, Some('c')),
        (KeyV, Some('v')),
        (KeyB, Some('b')),
        (KeyN, Some('n')),
        (KeyM, Some(',')),
        (Comma, Some(';')),
        (Period, Some(':')),
        (Slash, Some('!')),
    ];

    /// French AZERTY as Apple has it, read off macOS's own layout (`com.apple.keylayout.French`, an
    /// ANSI keyboard). It differs from the one of Windows: "-" is where US has "=", "=" where US has
    /// "/", and the 6 and 8 keys print "§" and "!".
    const APPLE_FRENCH: Layout = &[
        (Backquote, Some('<')),
        (Digit1, Some('&')),
        (Digit2, Some('é')),
        (Digit3, Some('"')),
        (Digit4, Some('\'')),
        (Digit5, Some('(')),
        (Digit6, Some('§')),
        (Digit7, Some('è')),
        (Digit8, Some('!')),
        (Digit9, Some('ç')),
        (Digit0, Some('à')),
        (Minus, Some(')')),
        (Equal, Some('-')),
        (KeyQ, Some('a')),
        (KeyW, Some('z')),
        (KeyE, Some('e')),
        (KeyR, Some('r')),
        (KeyT, Some('t')),
        (KeyY, Some('y')),
        (KeyU, Some('u')),
        (KeyI, Some('i')),
        (KeyO, Some('o')),
        (KeyP, Some('p')),
        (BracketLeft, None), // ^, a dead key
        (BracketRight, Some('$')),
        (Backslash, None), // `, a dead key
        (KeyA, Some('q')),
        (KeyS, Some('s')),
        (KeyD, Some('d')),
        (KeyF, Some('f')),
        (KeyG, Some('g')),
        (KeyH, Some('h')),
        (KeyJ, Some('j')),
        (KeyK, Some('k')),
        (KeyL, Some('l')),
        (Semicolon, Some('m')),
        (Quote, Some('ù')),
        (KeyZ, Some('w')),
        (KeyX, Some('x')),
        (KeyC, Some('c')),
        (KeyV, Some('v')),
        (KeyB, Some('b')),
        (KeyN, Some('n')),
        (KeyM, Some(',')),
        (Comma, Some(';')),
        (Period, Some(':')),
        (Slash, Some('=')),
    ];

    /// German QWERTZ.
    const GERMAN: Layout = &[
        (Backquote, None), // ^, a dead key
        (Digit1, Some('1')),
        (Digit6, Some('6')),
        (Digit0, Some('0')),
        (Minus, Some('ß')),
        (Equal, None), // ´, a dead key
        (KeyQ, Some('q')),
        (KeyW, Some('w')),
        (KeyY, Some('z')),
        (KeyP, Some('p')),
        (BracketLeft, Some('ü')),
        (BracketRight, Some('+')),
        (KeyA, Some('a')),
        (KeyL, Some('l')),
        (Semicolon, Some('ö')),
        (Quote, Some('ä')),
        (Backslash, Some('#')),
        (KeyZ, Some('y')),
        (KeyC, Some('c')),
        (KeyM, Some('m')),
        (Comma, Some(',')),
        (Period, Some('.')),
        (Slash, Some('-')),
    ];

    /// US Dvorak.
    const DVORAK: Layout = &[
        (Minus, Some('[')),
        (Equal, Some(']')),
        (KeyQ, Some('\'')),
        (KeyW, Some(',')),
        (KeyE, Some('.')),
        (KeyR, Some('p')),
        (KeyT, Some('y')),
        (KeyY, Some('f')),
        (KeyU, Some('g')),
        (KeyI, Some('c')),
        (KeyO, Some('r')),
        (KeyP, Some('l')),
        (BracketLeft, Some('/')),
        (BracketRight, Some('=')),
        (KeyA, Some('a')),
        (KeyS, Some('o')),
        (KeyD, Some('e')),
        (KeyF, Some('u')),
        (KeyG, Some('i')),
        (KeyH, Some('d')),
        (KeyJ, Some('h')),
        (KeyK, Some('t')),
        (KeyL, Some('n')),
        (Semicolon, Some('s')),
        (Quote, Some('-')),
        (KeyZ, Some(';')),
        (KeyX, Some('q')),
        (KeyC, Some('j')),
        (KeyV, Some('k')),
        (KeyB, Some('x')),
        (KeyN, Some('b')),
        (KeyM, Some('m')),
        (Comma, Some('w')),
        (Period, Some('v')),
        (Slash, Some('z')),
    ];

    /// Russian ЙЦУКЕН.
    const RUSSIAN: Layout = &[
        (Backquote, Some('ё')),
        (Digit1, Some('1')),
        (Minus, Some('-')),
        (Equal, Some('=')),
        (KeyQ, Some('й')),
        (KeyW, Some('ц')),
        (KeyA, Some('ф')),
        (KeyC, Some('с')),
        (KeyV, Some('м')),
        (KeyZ, Some('я')),
        (BracketLeft, Some('х')),
        (BracketRight, Some('ъ')),
        (Semicolon, Some('ж')),
        (Quote, Some('э')),
        (Backslash, Some('\\')),
        (Comma, Some('б')),
        (Period, Some('ю')),
        (Slash, Some('.')),
    ];

    fn printed(layout: Layout, position: BlazeKey) -> Option<char> {
        layout
            .iter()
            .find(|&&(p, _)| p == position)
            .unwrap_or_else(|| panic!("{position:?} isn't in the table"))
            .1
    }

    /// What Ctrl + the key at `position` on `layout` counts as.
    fn ctrl(layout: Layout, position: BlazeKey) -> BlazeKey {
        shortcut_key(position, printed(layout, position), true)
    }

    #[test]
    fn without_command_or_ctrl_every_key_keeps_its_position() {
        for layout in [US, FRENCH, GERMAN, DVORAK, RUSSIAN] {
            for &(position, printed) in layout {
                assert_eq!(shortcut_key(position, printed, false), position);
            }
        }
    }

    #[test]
    fn on_a_us_keyboard_nothing_changes() {
        for &(position, printed) in US {
            assert_eq!(shortcut_key(position, printed, true), position);
        }
    }

    #[test]
    fn on_a_french_keyboard_the_letter_counts_and_the_digits_keep_their_place() {
        // Ctrl + the key printed A is Select All, not Ctrl+Q; Z is Undo; "," is Settings.
        assert_eq!(ctrl(FRENCH, KeyQ), KeyA);
        assert_eq!(ctrl(FRENCH, KeyA), KeyQ);
        assert_eq!(ctrl(FRENCH, KeyW), KeyZ);
        assert_eq!(ctrl(FRENCH, KeyZ), KeyW);
        assert_eq!(ctrl(FRENCH, Semicolon), KeyM);
        assert_eq!(ctrl(FRENCH, KeyM), Comma);
        assert_eq!(ctrl(FRENCH, Comma), Semicolon);
        assert_eq!(ctrl(FRENCH, KeyC), KeyC);
        // The 6 key prints "-", and Ctrl+6 stays Ctrl+6; the whole digit row keeps its place.
        for d in [
            Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
        ] {
            assert_eq!(ctrl(FRENCH, d), d);
        }
        // Keys that print something the rule doesn't count, or a dead key, keep their place.
        for p in [
            Backquote,
            Minus,
            BracketLeft,
            BracketRight,
            Quote,
            Backslash,
            Period,
            Slash,
        ] {
            assert_eq!(ctrl(FRENCH, p), p, "{p:?}");
        }
        assert_eq!(ctrl(FRENCH, Equal), Equal);
    }

    /// The Mac's French keyboard, where the report came from: Command+Q selected every photo.
    #[test]
    fn on_apples_french_keyboard_the_letter_counts_and_so_do_the_signs_it_prints() {
        let cmd = |position| ctrl(APPLE_FRENCH, position);
        assert_eq!(cmd(KeyA), KeyQ, "Command+Q quits");
        assert_eq!(cmd(KeyQ), KeyA, "Command+A selects all");
        assert_eq!(cmd(KeyW), KeyZ, "Command+Z undoes");
        assert_eq!(cmd(KeyZ), KeyW, "Command+W closes");
        assert_eq!(cmd(Semicolon), KeyM);
        assert_eq!(cmd(KeyM), Comma, "Command+, is right of N");
        assert_eq!(cmd(Comma), Semicolon);
        assert_eq!(cmd(Slash), Equal, "= is where US has /");
        assert_eq!(cmd(Equal), Minus, "and - where US has =");
        // The key that prints ")" has no sign of its own to count as, so it keeps its place:
        // two keys are Minus there.
        assert_eq!(cmd(Minus), Minus);
        // The digits need Shift and keep their place, and so does what prints an accent or a
        // sign the keymap has no key for.
        for stays in [
            Digit1,
            Digit6,
            Digit8,
            Digit0,
            Backquote,
            BracketLeft,
            BracketRight,
            Backslash,
            Quote,
            Period,
        ] {
            assert_eq!(cmd(stays), stays);
        }
        // Every other letter is where US has it.
        for same in [
            KeyE, KeyR, KeyT, KeyS, KeyD, KeyF, KeyX, KeyC, KeyV, KeyB, KeyN,
        ] {
            assert_eq!(cmd(same), same);
        }
        // Without Command nothing moves.
        for &(position, printed) in APPLE_FRENCH {
            assert_eq!(shortcut_key(position, printed, false), position);
        }
    }

    #[test]
    fn on_a_german_keyboard_z_and_y_swap_and_plus_counts_as_equals() {
        assert_eq!(ctrl(GERMAN, KeyY), KeyZ);
        assert_eq!(ctrl(GERMAN, KeyZ), KeyY);
        assert_eq!(ctrl(GERMAN, BracketRight), Equal);
        assert_eq!(ctrl(GERMAN, Slash), Minus);
        assert_eq!(ctrl(GERMAN, Comma), Comma);
        for p in [
            Backquote,
            Minus,
            Equal,
            BracketLeft,
            Semicolon,
            Quote,
            Backslash,
            Digit6,
        ] {
            assert_eq!(ctrl(GERMAN, p), p, "{p:?}");
        }
    }

    #[test]
    fn on_dvorak_every_key_counts_as_what_it_prints() {
        for &(position, printed) in DVORAK {
            let c = printed.unwrap();
            assert_eq!(ctrl(DVORAK, position), by_print(c).unwrap(), "{c:?}");
        }
        // Ctrl + the key printed C copies, and the apostrophe where US has Q is never Quit.
        assert_eq!(ctrl(DVORAK, KeyI), KeyC);
        assert_eq!(ctrl(DVORAK, KeyQ), Quote);
    }

    #[test]
    fn on_a_russian_keyboard_letters_keep_their_place() {
        for p in [
            Backquote,
            KeyQ,
            KeyW,
            KeyA,
            KeyC,
            KeyV,
            KeyZ,
            BracketLeft,
            BracketRight,
            Semicolon,
            Quote,
            Comma,
            Period,
            Minus,
            Equal,
            Backslash,
        ] {
            assert_eq!(ctrl(RUSSIAN, p), p, "{p:?}");
        }
        // The Russian period sits where US has the slash, as Windows' own key codes have it.
        assert_eq!(ctrl(RUSSIAN, Slash), Period);
    }

    #[test]
    fn shift_doesnt_change_the_key() {
        // The shell passes the character without Shift; an upper-case one is taken the same.
        assert_eq!(shortcut_key(KeyQ, Some('A'), true), KeyA);
        assert_eq!(shortcut_key(KeyQ, Some('a'), true), KeyA);
    }

    #[test]
    fn a_key_keeps_the_name_it_was_pressed_with_until_its_let_go() {
        let mut keys = PressedKeys::default();
        // Ctrl + the French A, then Ctrl is let go before the A: the repeats and the release
        // are still Select All's key.
        assert_eq!(keys.press(KeyQ, Some('a'), true, false), KeyA);
        assert_eq!(keys.press(KeyQ, Some('a'), false, true), KeyA);
        assert_eq!(keys.release(KeyQ), KeyA);
        // Pressed without Ctrl, then Ctrl comes down: still the key's own place.
        assert_eq!(keys.press(KeyQ, Some('a'), false, false), KeyQ);
        assert_eq!(keys.press(KeyQ, Some('a'), true, true), KeyQ);
        assert_eq!(keys.release(KeyQ), KeyQ);
        // A release whose press went elsewhere is the key's position.
        assert_eq!(keys.release(KeyW), KeyW);
        // A fresh press decides again, even if a release was missed.
        keys.press(KeyQ, Some('a'), true, false);
        assert_eq!(keys.press(KeyQ, Some('a'), false, false), KeyQ);
        assert_eq!(keys.release(KeyQ), KeyQ);
        keys.press(KeyQ, Some('a'), true, false);
        keys.clear();
        assert_eq!(keys.release(KeyQ), KeyQ);
    }
}
