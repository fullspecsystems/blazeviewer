//! TEXT and MTEXT, drawn in the **Hershey simplex** stroke font: the single-stroke vector face
//! CAD's own `txt`/`romans` fonts imitate, so a drawing's labels and dimensions look the way a CAD
//! viewer draws them, at any angle and scale, without loading a system font. The glyph data is
//! Dr. A. V. Hershey's (U.S. National Bureau of Standards, public domain), in the 95-character
//! ASCII "simplex" subset Paul Bourke compiled; `°`, `±` and `⌀` (CAD's `%%d`, `%%p`, `%%c`) are
//! drawn here in the same style.

use super::simplex::{SIMPLEX, SIMPLEX_AT};

/// The room left each side of a glyph, in Hershey units. Hershey's own side bearings are about
/// twice a typical font's, which letter-spaces text and wraps MTEXT boxes sized in the author's
/// font (Arial, `txt`, `romans`); the glyph shapes themselves are close to those fonts' widths.
const BEARING: f64 = 2.0;
/// The narrowest advance (`i`, `l`, `1`, `.`), so thin glyphs don't touch their neighbours.
const MIN_ADVANCE: f64 = 7.0;
/// The space's advance, in Hershey units: Hershey's is twice a typical font's.
const SPACE: f64 = 8.0;

/// The simplex font's cap height: a CAD text height is a cap height.
pub(super) const CAP: f64 = 21.0;

/// `°`: a small ring at cap height.
#[rustfmt::skip]
const DEGREE: &[i8] = &[12, 1, 9, 6,21, 8,20, 9,18, 8,16, 6,15, 4,16, 3,18, 4,20, 6,21];
/// `±`: a plus over a rule.
#[rustfmt::skip]
const PLUS_MINUS: &[i8] = &[26, 3, 2, 13,19, 13,5, 2, 4,12, 22,12, 2, 4,1, 22,1];
/// `⌀`: a ring struck through.
#[rustfmt::skip]
const DIAMETER: &[i8] = &[
    22, 2,
    15, 11,17, 8,16, 6,14, 5,11, 5,8, 6,5, 8,3, 11,2, 14,3, 16,5, 17,8, 17,11, 16,14, 14,16, 11,17,
    2, 3,0, 19,19,
];

/// The glyph data for `c` (falls back to `?`).
fn glyph(c: char) -> &'static [i8] {
    let c = match c {
        '\u{B0}' | '\u{2218}' => return DEGREE,
        '\u{B1}' => return PLUS_MINUS,
        '\u{2300}' | '\u{2205}' | '\u{D8}' | '\u{F8}' => return DIAMETER,
        '\t' | '\u{A0}' => ' ',
        c => fold_accent(c),
    };
    let i = match c as u32 {
        n @ 32..=126 => (n - 32) as usize,
        _ => ('?' as u32 - 32) as usize,
    };
    &SIMPLEX[SIMPLEX_AT[i] as usize..SIMPLEX_AT[i + 1] as usize]
}

/// A Latin-1 letter with an accent as its base letter: the stroke font has no accents.
fn fold_accent(c: char) -> char {
    const UPPER: &str = "AAAAAAACEEEEIIIIDNOOOOOxOUUUUYTs";
    const LOWER: &str = "aaaaaaaceeeeiiiidnooooo/ouuuuyty";
    match c as u32 {
        0xC0..=0xDF => UPPER.as_bytes()[(c as u32 - 0xC0) as usize] as char,
        0xE0..=0xFF => LOWER.as_bytes()[(c as u32 - 0xE0) as usize] as char,
        _ => c,
    }
}

/// `c`'s advance, in font units.
pub(super) fn advance(c: char) -> f64 {
    metrics(glyph(c)).1
}

/// A glyph's x shift (applied to its strokes) and advance, from its drawn extent: the shape
/// centred in `BEARING` either side.
fn metrics(g: &[i8]) -> (f64, f64) {
    let (mut lo, mut hi) = (i8::MAX, i8::MIN);
    let mut at = 2;
    for _ in 0..g[1] {
        let count = g[at] as usize;
        for k in 0..count {
            let x = g[at + 1 + 2 * k];
            lo = lo.min(x);
            hi = hi.max(x);
        }
        at += 1 + 2 * count;
    }
    if lo > hi {
        return (0.0, SPACE);
    }
    let body = (hi - lo) as f64;
    let advance = (body + 2.0 * BEARING).max(MIN_ADVANCE);
    ((advance - body) / 2.0 - lo as f64, advance)
}

/// The width of `s` in font units.
pub(super) fn width(s: &str) -> f64 {
    s.chars().map(advance).sum()
}

/// Calls `stroke` with each stroke of `s` set from the origin, in font units (the cap height is
/// [`CAP`]). `buf` is reused between strokes.
pub(super) fn strokes(s: &str, buf: &mut Vec<[f64; 2]>, mut stroke: impl FnMut(&[[f64; 2]])) {
    let mut x = 0.0;
    for c in s.chars() {
        let g = glyph(c);
        let ((shift, adv), n) = (metrics(g), g[1] as usize);
        let mut at = 2;
        for _ in 0..n {
            let count = g[at] as usize;
            at += 1;
            buf.clear();
            for k in 0..count {
                buf.push([x + shift + g[at + 2 * k] as f64, g[at + 2 * k + 1] as f64]);
            }
            at += 2 * count;
            stroke(buf);
        }
        x += adv;
    }
}

/// TEXT's control codes: `%%d` °, `%%p` ±, `%%c` ⌀, `%%%` %, `%%nnn` a character code; `%%u`
/// and `%%o` (underline, overline toggles) are dropped.
pub(super) fn plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let b: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '%' && b.get(i + 1) == Some(&'%') && i + 2 < b.len() {
            let c = b[i + 2];
            match c.to_ascii_lowercase() {
                'd' => out.push('°'),
                'p' => out.push('±'),
                'c' => out.push('⌀'),
                '%' => out.push('%'),
                'u' | 'o' | 'k' => {}
                d if d.is_ascii_digit() => {
                    let digits: String = b[i + 2..]
                        .iter()
                        .take(3)
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Some(ch) = digits.parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                    i += 2 + digits.len();
                    continue;
                }
                _ => {
                    out.push_str("%%");
                    out.push(c);
                }
            }
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    unicode_escapes(&out)
}

/// `\U+XXXX`, which DXF writers use for characters outside the file's code page.
fn unicode_escapes(s: &str) -> String {
    if !s.contains("\\U+") && !s.contains("\\u+") {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['\\']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let hex = tail
            .get(3..7)
            .filter(|_| tail[1..].starts_with("U+") || tail[1..].starts_with("u+"));
        match hex
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32)
        {
            Some(c) => {
                out.push(c);
                rest = &tail[7..];
            }
            None => {
                out.push('\\');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// MTEXT's inline formatting stripped to plain lines: `\P` (and `\X`, `\N`) break lines, `\~`
/// is a space, `\S a^b;` stacks a fraction (drawn `a/b`), font, height, colour and alignment
/// codes (`\f…;`, `\H…;`, `\C…;`, …) and the `{}` grouping go, and `\\ \{ \}` are literals.
pub(super) fn mtext_lines(raw: &str) -> Vec<String> {
    let raw = plain_text(raw);
    let mut lines = vec![String::new()];
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' | '}' => {}
            '^' if it.peek() == Some(&'I') => {
                // A caret before a letter is a control character (^I is a tab).
                it.next();
                lines.last_mut().unwrap().push(' ');
            }
            '\\' => match it.next() {
                Some('P' | 'X' | 'N') => lines.push(String::new()),
                Some('~') => lines.last_mut().unwrap().push(' '),
                Some(c @ ('\\' | '{' | '}')) => lines.last_mut().unwrap().push(c),
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') => {}
                Some('S') => {
                    let mut stack = String::new();
                    for c in it.by_ref() {
                        if c == ';' {
                            break;
                        }
                        stack.push(match c {
                            '^' | '#' => '/',
                            c => c,
                        });
                    }
                    lines.last_mut().unwrap().push_str(stack.trim());
                }
                Some(
                    'f' | 'F' | 'H' | 'h' | 'C' | 'c' | 'T' | 't' | 'Q' | 'q' | 'W' | 'w' | 'A'
                    | 'a' | 'p',
                ) => {
                    for c in it.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                }
                Some(c) => lines.last_mut().unwrap().push(c),
                None => {}
            },
            '\n' => lines.push(String::new()),
            '\r' => {}
            c => lines.last_mut().unwrap().push(c),
        }
    }
    lines
}

/// `lines` word-wrapped to `max` font units (0: no wrapping). A word longer than the line stays
/// whole.
pub(super) fn wrap(lines: Vec<String>, max: f64) -> Vec<String> {
    if max <= 0.0 {
        return lines;
    }
    let mut out = Vec::new();
    for line in lines {
        let mut cur = String::new();
        for word in line.split(' ') {
            let candidate = if cur.is_empty() {
                word.to_owned()
            } else {
                format!("{cur} {word}")
            };
            // A little slack: the box was sized in the author's font, not ours.
            if !cur.is_empty() && width(&candidate) > max * 1.05 {
                out.push(std::mem::take(&mut cur));
                cur = word.to_owned();
            } else {
                cur = candidate;
            }
        }
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ascii_glyph_is_in_the_table() {
        for c in ' '..='~' {
            let g = glyph(c);
            assert!(g[0] > 0, "{c:?} advances");
            let mut n = 0;
            strokes(&c.to_string(), &mut Vec::new(), |s| {
                n += 1;
                assert!(s.len() >= 2, "{c:?} has a drawable stroke");
                for p in s {
                    assert!((-8.0..=34.0).contains(&p[1]));
                }
            });
            if c != ' ' {
                assert!(n > 0, "{c:?} draws something");
            }
        }
        assert_eq!(SIMPLEX_AT[95] as usize, SIMPLEX.len());
    }

    #[test]
    fn glyphs_sit_inside_their_advance() {
        for c in '!'..='~' {
            let adv = advance(c);
            assert!(adv >= MIN_ADVANCE, "{c:?}");
            strokes(&c.to_string(), &mut Vec::new(), |s| {
                for p in s {
                    assert!(p[0] >= 0.0 && p[0] <= adv, "{c:?} at {p:?} in {adv}");
                }
            });
        }
        assert_eq!(advance(' '), SPACE);
        // "H" is 14 wide in Hershey's data: 18 with the bearings.
        assert_eq!(advance('H'), 18.0);
    }

    #[test]
    fn the_h_is_cap_height_tall() {
        let mut top: f64 = 0.0;
        strokes("H", &mut Vec::new(), |s| {
            top = s.iter().fold(top, |t, p| t.max(p[1]))
        });
        assert_eq!(top, CAP);
    }

    #[test]
    fn cad_symbols_and_accents_draw() {
        assert_eq!(plain_text("%%c10 %%p0.1 90%%d 5%%%"), "⌀10 ±0.1 90° 5%");
        assert_eq!(plain_text("%%uunder%%u"), "under");
        assert_eq!(plain_text("caf\\U+00E9"), "café");
        assert_eq!(plain_text("%%065"), "A");
        assert_eq!(glyph('°'), DEGREE);
        assert_eq!(glyph('⌀'), DIAMETER);
        assert_eq!(glyph('é'), glyph('e'));
        assert_eq!(glyph('中'), glyph('?'));
        for g in [DEGREE, PLUS_MINUS, DIAMETER] {
            let mut at = 2;
            for _ in 0..g[1] {
                at += 1 + 2 * g[at] as usize;
            }
            assert_eq!(at, g.len(), "a hand-drawn glyph's counts match its points");
        }
    }

    #[test]
    fn mtext_formatting_is_stripped_to_lines() {
        assert_eq!(
            mtext_lines("{\\fArial|b1;\\H2.5;Hole}\\PØ\\S1^2;\\~in\\\\out"),
            vec!["Hole".to_string(), "Ø1/2 in\\out".to_string()]
        );
        assert_eq!(mtext_lines("\\A1;\\C1;red\\Pnext"), vec!["red", "next"]);
    }

    #[test]
    fn words_wrap_to_the_width() {
        let w = width("aaa bbb");
        assert_eq!(
            wrap(vec!["aaa bbb ccc".into()], w),
            vec!["aaa bbb".to_string(), "ccc".to_string()]
        );
        assert_eq!(
            wrap(vec!["aaa bbb".into()], 0.0),
            vec!["aaa bbb".to_string()]
        );
    }
}
