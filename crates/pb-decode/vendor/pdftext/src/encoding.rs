//! Simple-font encodings (ISO 32000-1 Annex D) and glyph names to Unicode (the Adobe Glyph List).

pub(crate) struct StandardFont {
    pub name: &'static str,
    pub ascent: i32,
    pub descent: i32,
    /// Sorted by name.
    pub glyphs: &'static [AfmGlyph],
}

pub(crate) struct AfmGlyph {
    pub name: &'static str,
    /// The code in the font's built-in encoding, or -1.
    pub code: i32,
    pub width: i32,
    pub bbox: [i32; 4],
}

impl std::fmt::Debug for StandardFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StandardFont({})", self.name)
    }
}

impl StandardFont {
    pub fn glyph(&self, name: &str) -> Option<&AfmGlyph> {
        self.glyphs.binary_search_by(|g| g.name.cmp(name)).ok().map(|i| &self.glyphs[i])
    }

    /// The font's built-in encoding: code to glyph name.
    pub fn builtin(&self) -> [Option<&'static str>; 256] {
        let mut out = [None; 256];
        for g in self.glyphs {
            if (0..256).contains(&g.code) {
                out[g.code as usize] = Some(g.name);
            }
        }
        out
    }
}

include!(concat!(env!("OUT_DIR"), "/tables.rs"));

/// A character's vertical extent in a standard font, in thousandths of an em: how far below and
/// above the baseline its ink reaches. Used for fonts with no metrics of their own, so a lower-case
/// `a` is as short as it really is and line grouping is not thrown by ascender-height boxes.
pub(crate) fn vertical_extent(font: &'static StandardFont, c: char) -> Option<(i32, i32)> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAPS: [OnceLock<HashMap<char, (i32, i32)>>; 14] = [const { OnceLock::new() }; 14];
    let index = STANDARD_FONTS.iter().position(|f| std::ptr::eq(f, font))?;
    let map = MAPS[index].get_or_init(|| {
        let mut map = HashMap::new();
        for g in font.glyphs {
            if let Some(text) = glyph_to_unicode(g.name)
                && let Some(ch) = text.chars().next()
                && text.chars().count() == 1
            {
                map.entry(ch).or_insert((g.bbox[1], g.bbox[3]));
            }
        }
        map
    });
    map.get(&c).copied()
}

/// One of the fourteen standard fonts by its exact name.
pub(crate) fn standard_font(name: &str) -> Option<&'static StandardFont> {
    STANDARD_FONTS.iter().find(|f| f.name == name)
}

/// The standard font a viewer substitutes for a font that is not embedded and has no widths:
/// `Arial,Bold` → `Helvetica-Bold`, `TimesNewRomanPS-ItalicMT` → `Times-Italic`.
pub(crate) fn substitute(base: &str) -> &'static StandardFont {
    let name = base.split_once('+').map_or(base, |(prefix, rest)| if prefix.len() == 6 { rest } else { base });
    if let Some(exact) = standard_font(name) {
        return exact;
    }
    let lower = name.to_ascii_lowercase();
    let bold = lower.contains("bold") || lower.contains("black") || lower.contains("heavy");
    let italic = lower.contains("italic") || lower.contains("oblique");
    let family = if lower.contains("courier") || lower.contains("mono") {
        "Courier"
    } else if lower.contains("times") || lower.contains("serif") && !lower.contains("sans") || lower.contains("roman") {
        "Times"
    } else if lower.contains("symbol") {
        return standard_font("Symbol").expect("Symbol");
    } else if lower.contains("dingbat") {
        return standard_font("ZapfDingbats").expect("ZapfDingbats");
    } else {
        "Helvetica"
    };
    let full = match (family, bold, italic) {
        ("Times", false, false) => "Times-Roman",
        ("Times", true, false) => "Times-Bold",
        ("Times", false, true) => "Times-Italic",
        ("Times", true, true) => "Times-BoldItalic",
        (f, false, false) => f,
        ("Courier", true, false) => "Courier-Bold",
        ("Courier", false, true) => "Courier-Oblique",
        ("Courier", true, true) => "Courier-BoldOblique",
        (_, true, false) => "Helvetica-Bold",
        (_, false, true) => "Helvetica-Oblique",
        _ => "Helvetica-BoldOblique",
    };
    standard_font(full).expect("standard font")
}

/// The most text one glyph gives, in chars: the 512 bytes of UTF-16 ISO 32000-1 §9.10.3 allows a
/// mapping. A glyph's text is bounded wherever it is made, so the copy each letter takes is small
/// (Blaze patch: a hostile name or mapping was copied whole into every letter).
pub(crate) const MAX_GLYPH_TEXT: usize = 256;

/// `text` cut to [`MAX_GLYPH_TEXT`] chars, holding no more than it keeps.
pub(crate) fn bounded(mut text: String) -> String {
    if let Some((cut, _)) = text.char_indices().nth(MAX_GLYPH_TEXT) {
        text.truncate(cut);
        text.shrink_to_fit();
    }
    text
}

/// A glyph name's Unicode text: the Adobe Glyph List, `uniXXXX…`, `uXXXX[XX]`, ligatures joined by
/// `_`, suffixes after `.` dropped. At most [`MAX_GLYPH_TEXT`] chars, from at most 32 parts.
pub(crate) fn glyph_to_unicode(name: &str) -> Option<String> {
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    if base.contains('_') {
        let mut joined = String::new();
        for part in base.split('_').take(32).filter_map(glyph_to_unicode) {
            joined.push_str(&part);
            if joined.len() > MAX_GLYPH_TEXT * 4 {
                break;
            }
        }
        return (!joined.is_empty()).then(|| bounded(joined));
    }
    if let Ok(i) = GLYPH_NAMES.binary_search_by(|(n, _)| (*n).cmp(base)) {
        return Some(GLYPH_NAMES[i].1.to_owned());
    }
    // Byte offsets below index ASCII only: a name with other characters panicked when sliced
    // mid-character. Past 32 units it is no glyph's name (Blaze patch).
    if let Some(hex) = base.strip_prefix("uni")
        && hex.is_ascii()
        && (4..=128).contains(&hex.len())
        && hex.len() % 4 == 0
    {
        let units: Option<Vec<u16>> = (0..hex.len()).step_by(4).map(|i| u16::from_str_radix(&hex[i..i + 4], 16).ok()).collect();
        if let Some(units) = units {
            return Some(String::from_utf16_lossy(&units));
        }
    }
    if let Some(hex) = base.strip_prefix('u')
        && hex.is_ascii()
        && (4..=6).contains(&hex.len())
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        return char::from_u32(v).map(String::from);
    }
    None
}

/// The base encodings, as Unicode by code. `None` slots are undefined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaseEncoding {
    Standard,
    WinAnsi,
    MacRoman,
    MacExpert,
}

impl BaseEncoding {
    pub fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"StandardEncoding" => Some(Self::Standard),
            b"WinAnsiEncoding" => Some(Self::WinAnsi),
            b"MacRomanEncoding" => Some(Self::MacRoman),
            b"MacExpertEncoding" => Some(Self::MacExpert),
            _ => None,
        }
    }

    pub fn char(self, code: u8) -> Option<char> {
        match self {
            Self::WinAnsi | Self::MacExpert => win_ansi(code),
            Self::MacRoman => mac_roman(code),
            Self::Standard => standard(code),
        }
    }
}

fn win_ansi(code: u8) -> Option<char> {
    const HIGH: [Option<char>; 32] = [
        Some('€'),
        Some('•'),
        Some('‚'),
        Some('ƒ'),
        Some('„'),
        Some('…'),
        Some('†'),
        Some('‡'),
        Some('ˆ'),
        Some('‰'),
        Some('Š'),
        Some('‹'),
        Some('Œ'),
        Some('•'),
        Some('Ž'),
        Some('•'),
        Some('•'),
        Some('‘'),
        Some('’'),
        Some('“'),
        Some('”'),
        Some('•'),
        Some('–'),
        Some('—'),
        Some('˜'),
        Some('™'),
        Some('š'),
        Some('›'),
        Some('œ'),
        Some('•'),
        Some('ž'),
        Some('Ÿ'),
    ];
    match code {
        0x20..=0x7E => Some(char::from(code)),
        0x7F => Some('•'),
        0x80..=0x9F => HIGH[usize::from(code - 0x80)],
        0xA0 => Some(' '),
        0xAD => Some('-'),
        0xA1..=0xFF => Some(char::from(code)),
        _ => None,
    }
}

fn mac_roman(code: u8) -> Option<char> {
    const HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄¤‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
    match code {
        0x20..=0x7E => Some(char::from(code)),
        0x80..=0xFF => HIGH.chars().nth(usize::from(code - 0x80)),
        _ => None,
    }
}

fn standard(code: u8) -> Option<char> {
    Some(match code {
        0x27 => '’',
        0x60 => '‘',
        0x20..=0x7E => char::from(code),
        0xA1 => '¡',
        0xA2 => '¢',
        0xA3 => '£',
        0xA4 => '⁄',
        0xA5 => '¥',
        0xA6 => 'ƒ',
        0xA7 => '§',
        0xA8 => '¤',
        0xA9 => '\'',
        0xAA => '“',
        0xAB => '«',
        0xAC => '‹',
        0xAD => '›',
        0xAE => 'ﬁ',
        0xAF => 'ﬂ',
        0xB1 => '–',
        0xB2 => '†',
        0xB3 => '‡',
        0xB4 => '·',
        0xB6 => '¶',
        0xB7 => '•',
        0xB8 => '‚',
        0xB9 => '„',
        0xBA => '”',
        0xBB => '»',
        0xBC => '…',
        0xBD => '‰',
        0xBF => '¿',
        0xC1 => '`',
        0xC2 => '´',
        0xC3 => 'ˆ',
        0xC4 => '˜',
        0xC5 => '¯',
        0xC6 => '˘',
        0xC7 => '˙',
        0xC8 => '¨',
        0xCA => '˚',
        0xCB => '¸',
        0xCD => '˝',
        0xCE => '˛',
        0xCF => 'ˇ',
        0xD0 => '—',
        0xE1 => 'Æ',
        0xE3 => 'ª',
        0xE8 => 'Ł',
        0xE9 => 'Ø',
        0xEA => 'Œ',
        0xEB => 'º',
        0xF1 => 'æ',
        0xF5 => 'ı',
        0xF8 => 'ł',
        0xF9 => 'ø',
        0xFA => 'œ',
        0xFB => 'ß',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_names() {
        assert_eq!(glyph_to_unicode("A").as_deref(), Some("A"));
        assert_eq!(glyph_to_unicode("quoteright").as_deref(), Some("’"));
        assert_eq!(glyph_to_unicode("uni20AC").as_deref(), Some("€"));
        assert_eq!(glyph_to_unicode("u1F600").as_deref(), Some("😀"));
        assert_eq!(glyph_to_unicode("f_i").as_deref(), Some("fi"));
        assert_eq!(glyph_to_unicode("a.sc").as_deref(), Some("a"));
    }

    #[test]
    fn standard_metrics() {
        let helvetica = standard_font("Helvetica").unwrap();
        assert_eq!(helvetica.glyph("A").unwrap().width, 667);
        assert_eq!(substitute("ABCDEF+Arial,Bold").name, "Helvetica-Bold");
        assert_eq!(substitute("TimesNewRomanPS-ItalicMT").name, "Times-Italic");
        assert_eq!(substitute("CourierNewPSMT").name, "Courier");
    }

    #[test]
    fn base_encodings() {
        assert_eq!(BaseEncoding::WinAnsi.char(0x80), Some('€'));
        assert_eq!(BaseEncoding::MacRoman.char(0x8E), Some('é'));
        assert_eq!(BaseEncoding::Standard.char(0x27), Some('’'));
    }
}
