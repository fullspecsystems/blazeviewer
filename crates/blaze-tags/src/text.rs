//! Text in the encodings tags use.
use crate::MAX_TEXT;

pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

pub fn utf8(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn utf16(bytes: &[u8], big: bool) -> String {
    let (big, bytes) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (false, rest),
        [0xFE, 0xFF, rest @ ..] => (true, rest),
        _ => (big, bytes),
    };
    let unit = |c: &[u8]| {
        let c = [c[0], c[1]];
        if big {
            u16::from_be_bytes(c)
        } else {
            u16::from_le_bytes(c)
        }
    };
    let units = bytes.chunks_exact(2).map(unit);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{FFFD}'))
        .collect()
}

/// ID3's four encodings.
pub fn id3(encoding: u8, bytes: &[u8]) -> String {
    match encoding {
        1 => utf16(bytes, false),
        2 => utf16(bytes, true),
        3 => utf8(bytes),
        _ => latin1(bytes),
    }
}

/// Where the text ends and where the next one starts. Without an end mark, it's all text.
pub fn end(encoding: u8, bytes: &[u8]) -> Option<(usize, usize)> {
    if matches!(encoding, 1 | 2) {
        let at = bytes.chunks_exact(2).position(|c| c == [0, 0])? * 2;
        return Some((at, at + 2));
    }
    let at = bytes.iter().position(|&b| b == 0)?;
    Some((at, at + 1))
}

/// The values of a text that holds several.
pub fn id3_values(encoding: u8, mut bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    while !bytes.is_empty() && out.len() < 64 {
        let (to, next) = end(encoding, bytes).unwrap_or((bytes.len(), bytes.len()));
        out.push(id3(encoding, &bytes[..to]));
        bytes = &bytes[next..];
    }
    out
}

/// Pictures in Ogg files are base64 in a comment.
pub fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut n) = (0u32, 0);
    for &c in text {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

/// Cut at a character.
pub fn cut(mut s: String) -> String {
    if s.len() > MAX_TEXT {
        let to = (0..=MAX_TEXT).rev().find(|&i| s.is_char_boundary(i));
        s.truncate(to.unwrap_or(0));
    }
    s
}
