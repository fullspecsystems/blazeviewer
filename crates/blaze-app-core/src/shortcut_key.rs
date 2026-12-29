//! Which key a press counts as for the shortcuts (tasks #343 and #353). There's one rule, and both shells use it.
//!
//! People go by what is printed on a key. Most of Blaze's keys are initials, M to mute and S for the slideshow, and
//! on a French keyboard Ctrl+A is the key printed A, which is where Q is on a US one. So a key counts as what it
//! prints, with Command or Ctrl and without:
//!
//! 1. The digit row, the number pad and keys that print nothing keep their position. On a French
//!    keyboard the 6 key prints "-", and Ctrl+6 stays Ctrl+6.
//! 2. A key that prints an ASCII letter (without Shift) counts as that letter.
//! 3. A key that prints `,` `.` `/` `;` `=` `-` `[` `]` `'` `\` or `` ` `` counts as that one, and `+`
//!    counts as `=` (the German + key).
//! 4. Everything else keeps its position: Russian, Greek and Hebrew letters, accented ones, dead keys. That
//!    keeps the two keys right of P a pair on every keyboard, where a US one prints `[` and `]`.
//!
//! Until task #353 the rule held only with Command or Ctrl, and every other key went by its position, so that
//! Z and X would sit side by side on every keyboard. The owner, 2026-12-28, once the names showed what that
//! meant: single-letter shortcuts go by what the key prints, on every keyboard.
//!
//! What it costs: a key that a keyboard doesn't print, and whose place prints another key's sign, can't be
//! reached there at all. On Apple's French keyboard that's `/`, on a German one `]` and `/`. Their commands are
//! in the menus, and somebody can give them another key.
//!
//! A key that still goes by its position is shown to people by what's on it there ([`names`]): `^` and `$`
//! for that pair on a French keyboard.
//!
//! The shell passes the character the key prints without Shift, or `None` for a dead key or a key
//! that prints nothing. On Windows and Linux that's winit's `key_without_modifiers`. On the Mac the
//! host reads the keyboard layout's own table (`KeyPrint.swift`), with Command held when it is:
//! AppKit's `charactersIgnoringModifiers` keeps Shift, and a layout may print something else with
//! Command, as "Dvorak - QWERTY ⌘" does. For a letter that isn't Latin the Mac passes the Latin one that
//! the layout prints with Command, so that M still mutes on a Russian keyboard.
//! On Windows, AltGr arrives as Ctrl and Alt together. Typing with it is the text field's business,
//! decided by the shell before a key gets here.
//!
//! A key keeps the name it was pressed with until it's let go, whatever happens to Command or Ctrl
//! or the keyboard layout in between, or the core would be told to let go of a key it never held.
//! [`PressedKeys`] keeps that record.
//!
//! The Windows virtual-key codes behave the same way, which is what Windows programs go by.
//! On a US keyboard nothing changes.

use crate::blaze_key::BlazeKey;

/// The key a press counts as: `position` is where the key is, and `printed` what it prints without
/// Shift. `_command`, whether Command or Ctrl is held, was what the rule depended on until task #353.
/// It decides nothing any more, and stays only until both shells have stopped saying it.
pub fn shortcut_key(position: BlazeKey, printed: Option<char>, _command: bool) -> BlazeKey {
    if !may_follow_its_print(position) {
        return position;
    }
    printed
        .and_then(|c| by_print(c.to_ascii_lowercase()))
        .unwrap_or(position)
}

/// The letter and punctuation keys. The digit row, the number pad, the function keys and the
/// keys that move or edit keep their place whatever they print.
/// The 37 letter and punctuation keys a shell tells [`AppCore::set_keyboard`](crate::AppCore::set_keyboard) about.
pub fn printed_places() -> impl Iterator<Item = BlazeKey> {
    BlazeKey::ALL
        .into_iter()
        .filter(|&k| may_follow_its_print(k))
}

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

/// What one key prints, as a shell reads it off the keyboard in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Printed {
    /// Where the key is.
    pub place: BlazeKey,
    /// What it prints without Shift, as the shell says it for a press: `None` for a key that starts an accent,
    /// and for one that prints nothing.
    pub prints: Option<char>,
    /// What to call the key for people, if it has to be called by what's on it: its letter as a capital, its
    /// sign, or the accent it starts. Empty if the shell can't say.
    pub shown: String,
}

/// The names people see for the keys of the keyboard in use, for
/// [`set_printed_keys`](crate::keymap::set_printed_keys), from what every key prints.
///
/// A key that's reached by its own letter or sign is called that already: on a French keyboard the key that
/// prints M is "M". Another name is needed in two cases, and only when no key prints the sign itself:
/// - the key is reached by another sign that counts as it: `+` for `=` on a German keyboard, which has no key
///   that prints `=`
/// - the key still goes by its position (rule 4): `^` for the key a US keyboard calls `[`, on a French one
pub fn names(keys: &[Printed]) -> Vec<(BlazeKey, String)> {
    // Rules 2 and 3. Not for the digit row: its 4 prints an apostrophe on a French keyboard and stays the 4.
    let print = |key: &Printed| {
        let follows = may_follow_its_print(key.place);
        let printed = key.prints.filter(|_| follows);
        printed.and_then(|c| by_print(c.to_ascii_lowercase()))
    };
    // `+` is the one sign that counts as another's key.
    let stands_in = |key: &Printed| key.prints == Some('+');
    let named = |key: BlazeKey| -> Option<(BlazeKey, String)> {
        let by_print: Vec<_> = keys.iter().filter(|k| print(k) == Some(key)).collect();
        if by_print.iter().any(|k| !stands_in(k)) {
            return None;
        }
        let at_its_place = || {
            let here =
                |k: &&Printed| k.place == key && shortcut_key(k.place, k.prints, false) == key;
            keys.iter().find(here)
        };
        let shown = by_print.first().copied().or_else(at_its_place)?;
        (!shown.shown.is_empty()).then(|| (key, shown.shown.clone()))
    };
    let mut places: Vec<_> = keys.iter().map(|k| k.place).collect();
    places.dedup();
    let nameable = |key: &BlazeKey| may_follow_its_print(*key);
    places
        .into_iter()
        .filter(nameable)
        .filter_map(named)
        .collect()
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

    /// What the key at `position` on `layout` counts as with nothing else held.
    fn plain(layout: Layout, position: BlazeKey) -> BlazeKey {
        shortcut_key(position, printed(layout, position), false)
    }

    /// Most of Blaze's keys are initials: M mutes, S starts the slideshow. By their place they lost that on another
    /// keyboard. On a French one Mute was the key that prints a comma, and Zoom In the one that prints "-" (task
    /// #353, seen once the names were truthful). The owner, 2026-12-28: single-letter shortcuts go by what the key
    /// prints, on every keyboard. So there's one rule, with Command or Ctrl and without.
    #[test]
    fn a_key_counts_as_what_it_prints_with_command_or_without() {
        for layout in [US, FRENCH, APPLE_FRENCH, GERMAN, DVORAK, RUSSIAN] {
            for &(position, printed) in layout {
                let with = shortcut_key(position, printed, true);
                assert_eq!(shortcut_key(position, printed, false), with, "{position:?}");
            }
        }
        // M mutes on the key that says M, and A, Q, Z and W are the keys that say so.
        assert_eq!(plain(APPLE_FRENCH, Semicolon), KeyM);
        assert_eq!(plain(APPLE_FRENCH, KeyM), Comma);
        assert_eq!(plain(APPLE_FRENCH, KeyQ), KeyA);
        assert_eq!(plain(APPLE_FRENCH, KeyZ), KeyW);
        // Zoom is on the keys that say = and -.
        assert_eq!(plain(APPLE_FRENCH, Slash), Equal);
        assert_eq!(plain(APPLE_FRENCH, Equal), Minus);
        assert_eq!(plain(GERMAN, BracketRight), Equal, "the + key");
        assert_eq!(plain(GERMAN, Slash), Minus);
        // A key that prints nothing the rule counts keeps its place: the two right of P, which are [ and ] on a
        // US keyboard and a pair on every one.
        assert_eq!(plain(APPLE_FRENCH, BracketLeft), BracketLeft);
        assert_eq!(plain(APPLE_FRENCH, BracketRight), BracketRight);
        assert_eq!(plain(GERMAN, BracketLeft), BracketLeft);
        // The digit row keeps its place, whatever it prints.
        assert_eq!(plain(APPLE_FRENCH, Digit6), Digit6);
    }

    /// What people are shown for each key of a layout: its capital, or `accent` for a key that starts one.
    fn keys(layout: Layout, accent: &[(BlazeKey, &str)]) -> Vec<Printed> {
        let shown = |place: BlazeKey, prints: Option<char>| match prints {
            Some(c) => c.to_uppercase().to_string(),
            None => accent
                .iter()
                .find(|(at, _)| *at == place)
                .map_or(String::new(), |(_, a)| a.to_string()),
        };
        let key = |&(place, prints): &(BlazeKey, Option<char>)| Printed {
            place,
            prints,
            shown: shown(place, prints),
        };
        layout.iter().map(key).collect()
    }

    /// The names people see. A key that's reached by what it prints is called that, which is its US name, so
    /// there's nothing to say about it. Only a key that still goes by its place needs the name that's on it there.
    #[test]
    fn only_a_key_that_goes_by_its_place_needs_another_name() {
        assert_eq!(names(&keys(US, &[])), []);
        assert_eq!(names(&keys(DVORAK, &[])), []);
        let named = |layout, accent: &[(BlazeKey, &str)]| {
            let mut names = names(&keys(layout, accent));
            names.sort_by_key(|(key, _)| key.as_str());
            let name = |(key, name): &(BlazeKey, String)| format!("{} {name}", key.as_str());
            names.iter().map(name).collect::<Vec<_>>().join(", ")
        };
        // French: the pair right of P, the colon's key, and those that print an accent, an accented letter or "<".
        let french = named(APPLE_FRENCH, &[(BracketLeft, "^"), (Backslash, "`")]);
        assert_eq!(french, "' Ù, . :, [ ^, \\ `, ] $, ` <");
        // German: the umlauts and their neighbors, and "+" for Zoom In's key, because no key prints "=" there.
        // Not "-": a key prints that.
        let german = named(GERMAN, &[(Backquote, "^"), (Equal, "\u{b4}")]);
        assert_eq!(german, "' Ä, ; Ö, = +, [ Ü, \\ #, ` ^");
    }

    /// What it costs: a key that the keyboard doesn't print, and whose place prints another key's sign, has no key
    /// at all there. Its command is still in the menus, and somebody can give it another key.
    #[test]
    fn a_key_whose_place_prints_another_keys_sign_cant_be_reached() {
        let lost = |layout: Layout| {
            let reach = |key: BlazeKey| {
                layout
                    .iter()
                    .any(|&(at, c)| shortcut_key(at, c, false) == key)
            };
            let all = layout.iter().map(|&(at, _)| at);
            let mut lost: Vec<_> = all.filter(|&k| !reach(k)).map(BlazeKey::as_str).collect();
            lost.sort_unstable();
            lost.join(" ")
        };
        assert_eq!(lost(US), "");
        // Apple's French: "/" is Shift and ":" there, and its place prints "=".
        assert_eq!(lost(APPLE_FRENCH), "/");
        // German: the place of "]" prints "+", which zooms in, and the place of "/" prints "-".
        assert_eq!(lost(GERMAN), "/ ]");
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
        // Held while somebody changes the keyboard layout: the same physical key prints "q" now, and its
        // repeats and its release are still the key it was pressed as. Otherwise the core would be told to let
        // go of a key it never held, and the one it holds would blaze on.
        assert_eq!(keys.press(KeyQ, Some('a'), false, false), KeyA);
        assert_eq!(keys.press(KeyQ, Some('q'), false, true), KeyA);
        assert_eq!(keys.release(KeyQ), KeyA);
        // A release whose press went elsewhere is the key's position.
        assert_eq!(keys.release(KeyW), KeyW);
        // A fresh press decides again, even if a release was missed.
        keys.press(KeyQ, Some('a'), false, false);
        assert_eq!(keys.press(KeyQ, Some('q'), false, false), KeyQ);
        assert_eq!(keys.release(KeyQ), KeyQ);
        keys.press(KeyQ, Some('a'), true, false);
        keys.clear();
        assert_eq!(keys.release(KeyQ), KeyQ);
    }
}
