//! What the keyboard layout in use prints on each letter and punctuation key (task #353), for the names the
//! shortcuts are shown with: menus, tooltips, Help and the Shortcuts editor say "Ù" or "^" where a French
//! keyboard has them, not the US name of the place.
//!
//! A press needs none of this: winit already passes what the key prints, and the core decides by it. This only
//! tells the core the whole keyboard at once ([`blaze_app_core::AppCore::set_keyboard`]), at the start and when
//! the layout changes. Windows only for now: X11 and Wayland would need xkb's keymap, and until then Linux shows the
//! US names (the core's default when nobody calls it).

use blaze_app_core::shortcut_key::{printed_places, Printed};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, HKL, MAPVK_VSC_TO_VK_EX,
};
use winit::keyboard::PhysicalKey;
use winit::platform::scancode::PhysicalKeyExtScancode;

/// The layout of this thread (the window's), to see whether it changed.
pub fn layout() -> isize {
    // SAFETY: a plain query about the calling thread.
    unsafe { GetKeyboardLayout(0) }.0 as isize
}

/// What each of the 37 keys prints in the layout in use, as a press of it would say, and what to call it.
pub fn printed_keys() -> Vec<Printed> {
    // SAFETY: a plain query about the calling thread.
    let hkl = unsafe { GetKeyboardLayout(0) };
    printed_places()
        .map(|place| {
            let code = crate::blaze_key_winit::to_winit(place);
            let got = PhysicalKey::Code(code)
                .to_scancode()
                .and_then(|sc| prints(sc, hkl));
            let (prints, shown) = match got {
                Some(Print::Char(c)) => (Some(c), shown_for(c)),
                Some(Print::Accent(c)) => (None, c.to_string()),
                None => (None, String::new()),
            };
            Printed {
                place,
                prints,
                shown,
            }
        })
        .collect()
}

enum Print {
    /// One character, as a press without Shift, Ctrl or Alt types it.
    Char(char),
    /// A key that starts an accent: a press passes nothing, and it's called by the accent.
    Accent(char),
}

/// What the key at scan code `sc` prints in `hkl` with no modifier held. Asked without changing the keyboard's
/// own state (flag 4), so an accent started here doesn't land on the next real key.
fn prints(sc: u32, hkl: HKL) -> Option<Print> {
    // SAFETY: plain queries; the key state is all up, the buffer ours.
    unsafe {
        let vk = MapVirtualKeyExW(sc, MAPVK_VSC_TO_VK_EX, Some(hkl));
        if vk == 0 {
            return None;
        }
        let state = [0u8; 256];
        let mut buf = [0u16; 8];
        let n = ToUnicodeEx(vk, sc, &state, &mut buf, 4, Some(hkl));
        let first = || char::decode_utf16(buf.iter().copied()).next()?.ok();
        match n {
            1 => first().filter(|c| !c.is_control()).map(Print::Char),
            n if n < 0 => first().map(Print::Accent),
            _ => None, // nothing, or more than one character, as winit gives no single one for a press either
        }
    }
}

/// What to call a key by what it prints: a letter as a capital (`Ù`), a sign as itself. Not a letter that isn't
/// Latin: a Russian or Greek key keeps its place by the core's rule 4, and its US name (Latin letters are on those
/// keyboards too), as on the Mac.
fn shown_for(c: char) -> String {
    if c.is_alphabetic() && !is_latin(c) {
        return String::new();
    }
    c.to_uppercase().collect()
}

fn is_latin(c: char) -> bool {
    c.is_ascii() || ('\u{00C0}'..='\u{024F}').contains(&c) || ('\u{1E00}'..='\u{1EFF}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::BlazeKey;

    #[test]
    fn names_are_capitals_and_signs_and_not_for_other_scripts() {
        assert_eq!(shown_for('m'), "M");
        assert_eq!(shown_for('ù'), "Ù");
        assert_eq!(shown_for('ü'), "Ü");
        assert_eq!(shown_for('$'), "$");
        assert_eq!(shown_for('ф'), "", "Russian keeps the US name");
        assert_eq!(shown_for('λ'), "", "Greek too");
    }

    /// Russian and Greek letters keep their place, and with no name of their own the menus say the Latin letter.
    #[test]
    fn a_russian_keyboard_keeps_the_latin_names() {
        let keys: Vec<_> = [
            (BlazeKey::KeyA, 'ф'),
            (BlazeKey::KeyM, 'ь'),
            (BlazeKey::Comma, 'б'),
        ]
        .into_iter()
        .map(|(place, c)| Printed {
            place,
            prints: Some(c),
            shown: shown_for(c),
        })
        .collect();
        assert!(blaze_app_core::shortcut_key::names(&keys).is_empty());
        for k in &keys {
            assert_eq!(
                blaze_app_core::shortcut_key(k.place, k.prints, false),
                k.place
            );
        }
    }

    /// The layout of this PC, whatever it is: every one of the 37 keys is asked about, and the letter keys print
    /// letters (26 on Latin keyboards, more on a Russian one).
    #[test]
    fn every_key_of_the_layout_in_use_is_told() {
        let keys = printed_keys();
        assert_eq!(keys.len(), 37);
        let letters = keys
            .iter()
            .filter(|k| k.prints.is_some_and(char::is_alphabetic))
            .count();
        assert!(letters >= 26, "{letters}");
    }

    /// On a US layout every key prints its US name, so nothing is renamed and nothing visible changes. (Only
    /// where the layout in use is US; a test never changes the keyboard.)
    #[test]
    fn a_us_layout_renames_nothing() {
        if layout() & 0xFFFF != 0x0409 {
            return;
        }
        let keys = printed_keys();
        assert!(
            blaze_app_core::shortcut_key::names(&keys).is_empty(),
            "{keys:?}"
        );
        for k in &keys {
            let name = k.place.as_str().to_ascii_lowercase();
            assert_eq!(k.prints.map(String::from), Some(name), "{:?}", k.place);
        }
    }
}
