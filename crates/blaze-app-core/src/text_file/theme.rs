//! The colours of a text: two themes, one for dark and one for light (`assets/themes/`, the owner's own). They're ordinary `.tmTheme`
//! files, so that another one is only another file.

use std::sync::OnceLock;

use syntect::highlighting::{Color, FontStyle, StyleModifier, Theme, ThemeItem, ThemeSet};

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
    let mut theme =
        ThemeSet::load_from_reader(&mut std::io::Cursor::new(theme)).unwrap_or_default();
    // Between `<` and `>` a name may have spaces in Markdown, and the grammar says that they're a mistake.
    if let Ok(scope) = "invalid.illegal.unexpected-whitespace.markdown".parse() {
        let style = StyleModifier {
            foreground: theme.settings.foreground,
            background: None,
            font_style: Some(FontStyle::empty()),
        };
        theme.scopes.push(ThemeItem { scope, style });
    }
    // jAlucard is made for white paper, and Blaze's light background is a little darker. What's too pale on that gets darker here, so the theme's file
    // stays as its author made it.
    let light = crate::settings::Settings::default().letterbox_light;
    let paper = theme.settings.background.unwrap_or(Color::BLACK);
    if luminance([paper.r, paper.g, paper.b]) > 0.5 {
        for item in &mut theme.scopes {
            if let Some(colour) = &mut item.style.foreground {
                while contrast([colour.r, colour.g, colour.b], light) < 4.5 {
                    for part in [&mut colour.r, &mut colour.g, &mut colour.b] {
                        *part = (f32::from(*part) * 0.98) as u8;
                    }
                }
            }
        }
    }
    theme
}

/// The page's colours. Its background is the one that's around photos, so that a folder of both looks like one thing (the owner, 2027-01-01). On one
/// that somebody has chosen and that makes the words hard to read, the theme's own is used instead.
pub fn page(dark: bool) -> Page {
    now::get(|now| now.pages[usize::from(dark)])
}

/// What's around photos from now on, light and dark. Returns whether that's another one than before.
pub(crate) fn lies_on(light: [u8; 3], dark: [u8; 3]) -> bool {
    let behind = [light, dark];
    if now::get(|now| now.behind) == behind {
        return false;
    }
    now::set(Now::on(behind));
    true
}

/// What's around photos, light and dark, and the pages on it.
#[derive(Clone, Copy)]
struct Now {
    behind: [[u8; 3]; 2],
    pages: [Page; 2],
}

impl Now {
    fn on(behind: [[u8; 3]; 2]) -> Self {
        let page = |dark: bool| {
            let mut page = read(if dark { DARK } else { LIGHT });
            let [r, g, b] = behind[usize::from(dark)];
            if can_be_read(of(dark), [r, g, b]) {
                page.background = u32::from_be_bytes([r, g, b, 0xFF]);
            }
            page
        };
        let pages = [page(false), page(true)];
        Now { behind, pages }
    }
}

impl Default for Now {
    fn default() -> Self {
        let usual = crate::settings::Settings::default();
        Now::on([false, true].map(|dark| usual.letterbox_for(dark)))
    }
}

/// Process-wide, as the 3D models' colour is: each host asks for the page's colours wherever it draws.
#[cfg(not(test))]
mod now {
    use super::Now;
    use std::sync::{LazyLock, RwLock};

    static NOW: LazyLock<RwLock<Now>> = LazyLock::new(Default::default);

    pub fn get<T>(what: impl Fn(&Now) -> T) -> T {
        what(&NOW.read().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn set(now: Now) {
        *NOW.write().unwrap_or_else(|e| e.into_inner()) = now;
    }
}

/// A test's choice is only its own.
#[cfg(test)]
mod now {
    use super::Now;
    use std::cell::RefCell;

    thread_local! {
        static NOW: RefCell<Now> = RefCell::default();
    }

    pub fn get<T>(what: impl Fn(&Now) -> T) -> T {
        NOW.with_borrow(what)
    }

    pub fn set(now: Now) {
        NOW.set(now);
    }
}

/// Whether each of the theme's colours stands out enough there. 4.5 is what's asked of small letters, and both themes reach it on Blaze's own backgrounds.
/// A little less is still better than a page that's another colour than everything else.
fn can_be_read(theme: &Theme, on: [u8; 3]) -> bool {
    let all = theme.scopes.iter().filter_map(|s| s.style.foreground);
    let mut all = all.chain(theme.settings.foreground);
    all.all(|c| contrast([c.r, c.g, c.b], on) >= 3.5)
}

/// As the WCAG measures it.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(colour: [u8; 3]) -> f32 {
    let [r, g, b] = colour.map(|part| match f32::from(part) / 255.0 {
        c if c <= 0.04045 => c / 12.92,
        c => ((c + 0.055) / 1.055).powf(2.4),
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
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

    /// A page lies on what's around photos, unless nobody could read it there.
    #[test]
    fn a_page_has_the_background_of_photos_while_it_can_be_read() {
        let own = (0xFFFF_FFFF, 0x1214_20FF);
        let now = || (page(false).background, page(true).background);
        assert_eq!(now(), (0xF0F1_F5FF, 0x0A0A_0CFF));
        for (light, dark, want) in [
            ([255; 3], [0; 3], (0xFFFF_FFFF, 0x0000_00FF)),
            ([225; 3], [45; 3], (0xE1E1_E1FF, 0x2D2D_2DFF)),
            ([128; 3], [128; 3], own),
            // The wrong way round.
            ([0; 3], [255; 3], own),
        ] {
            assert!(lies_on(light, dark));
            assert!(!lies_on(light, dark), "the same again");
            assert_eq!(now(), want, "{light:?} {dark:?}");
        }
    }

    /// On Blaze's own backgrounds, each colour of both themes is as strong as small letters need.
    #[test]
    fn every_colour_can_be_read_on_our_own_backgrounds() {
        for dark in [false, true] {
            let on = crate::settings::Settings::default().letterbox_for(dark);
            for item in &of(dark).scopes {
                if let Some(c) = item.style.foreground {
                    let found = contrast([c.r, c.g, c.b], on);
                    assert!(found >= 4.5, "{dark} {c:?}: {found}");
                }
            }
        }
    }

    #[test]
    fn both_pages_have_their_colours() {
        let (dark, light) = (page(true), page(false));
        assert_eq!(
            (dark.background, dark.foreground),
            (0x0A0A_0CFF, 0xD4D9_EFFF)
        );
        assert_eq!(
            (light.background, light.foreground),
            (0xF0F1_F5FF, 0x1F22_33FF)
        );
        assert_eq!(dark.numbers, 0x838A_A280);
        for page in [dark, light] {
            assert!(page.selection != page.background && page.found != page.background);
        }
    }
}
