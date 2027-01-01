//! The colours of a text: two themes, one for dark and one for light (`assets/themes/`, the owner's own). They're ordinary `.tmTheme`
//! files, so that another one is only another file.

use std::sync::OnceLock;

use syntect::highlighting::{Theme, ThemeSet};

const DARK: &str = include_str!("../../../../assets/themes/jDracula.tmTheme");
const LIGHT: &str = include_str!("../../../../assets/themes/jAlucard.tmTheme");

/// The colours around the text, as 0xRRGGBBAA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub background: u32,
    pub foreground: u32,
    pub selection: u32,
    pub numbers: u32,
    /// What stands for a sign that can't be seen, or for bytes that mean nothing.
    pub stand_in: u32,
    /// What was looked for, and the letters on it.
    pub found: u32,
    pub on_found: u32,
}

/// The theme itself, for the painter.
pub(super) fn of(dark: bool) -> &'static Theme {
    static THEMES: OnceLock<[Theme; 2]> = OnceLock::new();
    &THEMES.get_or_init(|| [LIGHT, DARK].map(load))[usize::from(dark)]
}

fn load(theme: &str) -> Theme {
    ThemeSet::load_from_reader(&mut std::io::Cursor::new(theme)).unwrap_or_default()
}

pub fn page(dark: bool) -> Page {
    static PAGES: OnceLock<[Page; 2]> = OnceLock::new();
    PAGES.get_or_init(|| [read(LIGHT), read(DARK)])[usize::from(dark)]
}

fn read(theme: &str) -> Page {
    let of = |key: &str| colour(theme, key).unwrap_or(0x8080_80FF);
    Page {
        background: of("background"),
        foreground: of("foreground"),
        selection: of("selection"),
        numbers: of("gutterForeground"),
        stand_in: of("findHighlight"),
        found: of("findHighlight"),
        on_found: of("findHighlightForeground"),
    }
}

/// The first colour with this name. The page's own come before those of the grammar.
fn colour(theme: &str, key: &str) -> Option<u32> {
    let after = theme.split_once(&format!("<key>{key}</key>"))?.1;
    let text = after.split_once("<string>")?.1.split_once("</string>")?.0;
    let hex = text.trim().strip_prefix('#')?;
    let number = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(number << 8 | 0xFF),
        8 => Some(number),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_themes_can_be_read() {
        for dark in [true, false] {
            let theme = of(dark);
            assert!(theme.scopes.len() > 50);
            let c = theme.settings.foreground.expect("a colour");
            assert_eq!(
                u32::from_be_bytes([c.r, c.g, c.b, c.a]),
                page(dark).foreground
            );
        }
    }

    #[test]
    fn both_pages_have_their_colours() {
        let (dark, light) = (page(true), page(false));
        assert_eq!(
            (dark.background, dark.foreground),
            (0x1214_20FF, 0xD4D9_EFFF)
        );
        assert_eq!(
            (light.background, light.foreground),
            (0xFFFF_FFFF, 0x1F22_33FF)
        );
        assert_eq!(dark.numbers, 0x838A_A280);
        for page in [dark, light] {
            assert!(page.selection != page.background && page.found != page.background);
        }
    }
}
