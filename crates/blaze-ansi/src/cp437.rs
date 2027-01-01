//! The DOS character set (code page 437), as it looks on screen: the 32 control codes and 0x7F
//! are pictures there, not controls.

/// Every code's character. Code 0 and 0xFF are blank.
#[rustfmt::skip]
const TABLE: [char; 256] = [
    ' ', '☺', '☻', '♥', '♦', '♣', '♠', '•', '◘', '○', '◙', '♂', '♀', '♪', '♫', '☼',
    '►', '◄', '↕', '‼', '¶', '§', '▬', '↨', '↑', '↓', '→', '←', '∟', '↔', '▲', '▼',
    ' ', '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?',
    '@', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O',
    'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', '[', '\\', ']', '^', '_',
    '`', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o',
    'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', '{', '|', '}', '~', '⌂',
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ',
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩',
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', ' ',
];

/// The character a code shows as.
pub fn to_char(code: u8) -> char {
    TABLE[code as usize]
}

/// The code that shows as `c`, if the character set has it. A blank is always 0x20.
pub fn from_char(c: char) -> Option<u8> {
    match c {
        ' ' => Some(0x20),
        '\u{a0}' => Some(0xFF),
        // Greek and German wrote these two with one code each.
        'β' => Some(0xE1),
        'μ' => Some(0xE6),
        _ => TABLE.iter().position(|&t| t == c).map(|at| at as u8),
    }
}

/// Text that was saved as UTF-8 though it's made of this character set, turned back into its
/// codes. `None` unless all of it is UTF-8 with at least one character past ASCII, each of them
/// one that the character set has. Controls stay as they are, so that codes can still be played.
///
/// The strict rule is what keeps real DOS files apart: their bytes over 0x7F would have to form
/// valid UTF-8 everywhere *and* spell characters of this very set.
pub fn from_utf8(bytes: &[u8]) -> Option<Vec<u8>> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.is_ascii() {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut out = Vec::with_capacity(bytes.len());
    for c in text.chars() {
        out.push(match c {
            '\0'..='\u{7f}' => c as u8,
            _ => from_char(c)?,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_blocks_are_where_dos_has_them() {
        for (code, c) in [
            (0x41, 'A'),
            (0x01, '☺'),
            (0x7F, '⌂'),
            (0x80, 'Ç'),
            (0xB0, '░'),
            (0xC4, '─'),
            (0xDB, '█'),
            (0xDF, '▀'),
            (0xE1, 'ß'),
            (0xFE, '■'),
        ] {
            assert_eq!(to_char(code), c, "{code:#x}");
            assert_eq!(from_char(c), Some(code), "{c}");
        }
        assert_eq!(from_char(' '), Some(0x20));
        assert_eq!(from_char('€'), None);
    }

    /// Every code but the two blanks has a character of its own, so text can be turned back.
    #[test]
    fn no_two_codes_share_a_character() {
        for code in 1..=0xFEu8 {
            let back = from_char(to_char(code));
            let want = if code == 0x20 { 0x20 } else { code };
            assert_eq!(back, Some(want), "{code:#x}");
        }
    }

    #[test]
    fn utf8_is_taken_only_when_all_of_it_is_this_character_set() {
        assert_eq!(
            from_utf8("┌─┐ é".as_bytes()),
            Some(b"\xDA\xC4\xBF \x82".to_vec())
        );
        assert_eq!(
            from_utf8("\u{feff}█\x1b[1m".as_bytes()),
            Some(b"\xDB\x1b[1m".to_vec())
        );
        // Plain ASCII needs no turning back.
        assert_eq!(from_utf8(b"plain"), None);
        // A DOS file: 0xDB 0xB2 happens to be valid UTF-8, but spells nothing of the set.
        assert_eq!(from_utf8(b"\xDB\xB2"), None);
        assert_eq!(from_utf8(b"\xDB\xDB"), None);
        assert_eq!(from_utf8("日本".as_bytes()), None);
    }
}
