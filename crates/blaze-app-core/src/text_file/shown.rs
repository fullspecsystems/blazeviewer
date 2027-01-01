//! A row as it's drawn: tabs as spaces, a sign for what can't be seen, and nothing for the colour codes of a terminal.
//!
//! What's drawn and what's in the file aren't equally long, so whoever points at a letter gets its place in the file from here. Nothing
//! keeps that table: a row is short, and only the one under the pointer needs it.

use unicode_width::UnicodeWidthChar;

use super::encoding::{dos_low, Encoding};

/// Columns from one tab stop to the next.
const TAB: usize = 4;

/// Part of a row that isn't the file's own letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// For a sign that can't be seen, such as one that turns the direction around.
    ForUnseen,
    /// For bytes that mean nothing in this encoding.
    ForBroken,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// Where in `text` something else stands for what's in the file, as bytes of it.
    pub marks: Vec<(u32, u32, Stands)>,
}

pub fn shown(encoding: Encoding, bytes: &[u8]) -> Shown {
    let mut row = Shown::default();
    each(encoding, bytes, |_, _, drawn, stands| {
        if let Some(stands) = stands {
            let from = row.text.len() as u32;
            let to = from + drawn.len() as u32;
            match row.marks.last_mut() {
                Some((_, end, same)) if *end == from && *same == stands => *end = to,
                _ => row.marks.push((from, to, stands)),
            }
        }
        row.text.push_str(drawn);
    });
    row
}

/// Where in the row's bytes the sign is that's drawn at byte `at` of [`Shown::text`]. Past the end, it's the row's end.
pub fn place_of(encoding: Encoding, bytes: &[u8], at: usize) -> usize {
    let (mut drawn_to, mut place) = (0, None);
    each(encoding, bytes, |from, _, drawn, _| {
        if place.is_none() && at < drawn_to + drawn.len() {
            place = Some(from);
        }
        drawn_to += drawn.len();
    });
    place.unwrap_or(bytes.len())
}

/// Where the sign at `place` is drawn. The other way around from [`place_of`].
pub fn drawn_at(encoding: Encoding, bytes: &[u8], place: usize) -> usize {
    let mut at = 0;
    each(encoding, bytes, |from, _, drawn, _| {
        if from < place {
            at += drawn.len();
        }
    });
    at
}

/// The same for many places at once, from the first to the last. One by one, a row with a thousand of them would be read a thousand times.
pub fn drawn_at_each(encoding: Encoding, bytes: &[u8], places: &[usize]) -> Vec<u32> {
    let (mut at, mut drawn_at) = (0u32, Vec::with_capacity(places.len()));
    each(encoding, bytes, |from, _, drawn, _| {
        while places.get(drawn_at.len()).is_some_and(|p| *p <= from) {
            drawn_at.push(at);
        }
        at += drawn.len() as u32;
    });
    drawn_at.resize(places.len(), at);
    drawn_at
}

/// Where each of these places in the row's plain text is drawn. They're bytes of it as UTF-8, from the first to the last.
pub fn drawn_along(encoding: Encoding, bytes: &[u8], places: &[usize]) -> Vec<u32> {
    let mut plain = Vec::new();
    encoding.each(bytes, |_, _, sign| plain.push(sign.len()));
    let mut plain = plain.into_iter();
    let (mut at, mut drawn) = (0, 0u32);
    let mut places_drawn = Vec::with_capacity(places.len());
    each(encoding, bytes, |_, _, shown, _| {
        while places_drawn.len() < places.len() && places[places_drawn.len()] <= at {
            places_drawn.push(drawn);
        }
        at += plain.next().unwrap_or(0);
        drawn += shown.len() as u32;
    });
    places_drawn.resize(places.len(), drawn);
    places_drawn
}

/// What somebody gets who copies this: the file's own text with its tabs and line breaks, without a terminal's colour codes.
pub fn plain(encoding: Encoding, bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    let mut code_to = 0;
    encoding.each(bytes, |at, _, sign| {
        if sign == "\u{1b}" {
            code_to = code_to.max(at + colour_code(encoding, &bytes[at..]));
        }
        if at >= code_to {
            text.push_str(sign);
        }
    });
    text
}

/// The word with this place in it, or the run of the same other signs.
pub fn word_at(encoding: Encoding, bytes: &[u8], place: usize) -> (usize, usize) {
    let sort = |sign: &str| match sign.chars().next() {
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        // A letter's own accent, and what holds an emoji together.
        Some(c) if c.width() == Some(0) => 1,
        Some(c) if c.is_whitespace() => 2,
        _ => 3,
    };
    let (mut from, mut to, mut run) = (0, None, 0);
    encoding.each(bytes, |at, _, sign| {
        let this = sort(sign);
        if this != run && to.is_none() {
            // `from` is the last run that begins at the place or before it.
            if at > place {
                to = Some(at);
            } else {
                (from, run) = (at, this);
            }
        }
    });
    (from, to.unwrap_or(bytes.len()))
}

/// How many bytes the colour code takes that begins here, or 0 if this isn't one.
fn colour_code(encoding: Encoding, bytes: &[u8]) -> usize {
    const LONGEST: usize = 256;
    if matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
        return 0;
    }
    let near = &bytes[..bytes.len().min(LONGEST)];
    match near.get(1) {
        // Colours, and where the cursor goes.
        Some(b'[') => near[2..]
            .iter()
            .position(|b| !(0x20..0x40).contains(b))
            .filter(|n| (0x40..0x7F).contains(&near[2 + n]))
            .map_or(0, |n| n + 3),
        // A link, or the window's title.
        Some(b']') => near[2..]
            .iter()
            .position(|b| *b == 7 || *b == 0x1B)
            .map_or(0, |n| n + 3 + usize::from(near[2 + n] == 0x1B))
            .min(near.len()),
        _ => 0,
    }
}

/// Every sign of the row: where it is, how many bytes it takes, what's drawn for it, and whether that stands for something else.
fn each(
    encoding: Encoding,
    bytes: &[u8],
    mut sign: impl FnMut(usize, usize, &str, Option<Stands>),
) {
    const SPACES: &str = "    ";
    const _: () = assert!(SPACES.len() == TAB);
    let (mut column, mut code_to, mut before) = (0, 0, ' ');
    encoding.each(bytes, |at, wide, is| {
        let c = is.chars().next().unwrap_or(' ');
        if c == '\u{1b}' {
            code_to = code_to.max(at + colour_code(encoding, &bytes[at..]));
        }
        if at < code_to {
            return sign(at, wide, "", None);
        }
        if c == '\t' {
            let to_stop = TAB - column % TAB;
            column += to_stop;
            return sign(at, wide, &SPACES[..to_stop], None);
        }
        let stand_in = match c {
            '\u{FFFD}' => Some(("\u{FFFD}".to_string(), Stands::ForBroken)),
            _ => unseen(encoding, c, before, &bytes[(at + wide).min(bytes.len())..])
                .map(|text| (text, Stands::ForUnseen)),
        };
        before = c;
        match stand_in {
            Some((text, stands)) => {
                column += text.chars().count();
                sign(at, wide, &text, Some(stands));
            }
            None => {
                column += is.chars().filter_map(|c| c.width()).sum::<usize>();
                sign(at, wide, is, None);
            }
        }
    });
}

/// What's drawn for a sign that has no picture of its own, or that changes how others are read.
fn unseen(encoding: Encoding, c: char, before: char, after: &[u8]) -> Option<String> {
    let code = u32::from(c);
    match c {
        '\0'..='\u{1f}' | '\u{7f}' => Some(
            match encoding {
                Encoding::Cp437 => dos_low(code as u8),
                _ => None,
            }
            .or_else(|| char::from_u32(if code == 0x7f { 0x2421 } else { 0x2400 + code }))?
            .to_string(),
        ),
        // These turn the direction around, or hide in a word. Code can read differently with them from what it does.
        '\u{80}'..='\u{9f}'
        | '\u{ad}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{180e}'
        | '\u{200b}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{3164}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' => Some(format!("[U+{code:04X}]")),
        // An emoji, a Persian word and a Hebrew sentence need these. Between ASCII letters they only hide.
        '\u{200c}'..='\u{200f}' if before.is_ascii() && after.first().is_none_or(u8::is_ascii) => {
            Some(format!("[U+{code:04X}]"))
        }
        '\u{e0000}'..='\u{e007f}' if before.is_ascii() => Some(format!("[U+{code:04X}]")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn utf8(text: &str) -> String {
        shown(Encoding::Utf8, text.as_bytes()).text
    }

    #[test]
    fn tabs_go_to_the_next_stop() {
        assert_eq!(utf8("\ta\tbcd\tefgh\t."), "    a   bcd efgh    .");
        // A Chinese letter takes two columns.
        assert_eq!(utf8("中\t."), "中  .");
    }

    #[test]
    fn a_terminals_colours_are_left_out() {
        let log = "\x1b[1;31mERROR\x1b[0m not \x1b]8;;http://example.invalid\x07ok\x1b]8;;\x1b\\.";
        assert_eq!(utf8(log), "ERROR not ok.");
        assert_eq!(plain(Encoding::Utf8, log.as_bytes()), "ERROR not ok.");
        // One that isn't a code stays, with a sign that it's there.
        assert_eq!(utf8("a\x1bb"), "a␛b");
    }

    /// "Trojan Source": code that reads differently from what it does.
    #[test]
    fn what_cant_be_seen_gets_a_sign() {
        let row = shown(
            Encoding::Utf8,
            "if x != \"user\u{202e}\" {\u{200b}".as_bytes(),
        );
        assert_eq!(row.text, "if x != \"user[U+202E]\" {[U+200B]");
        assert_eq!(row.marks.len(), 2);
        let (from, to, stands) = row.marks[0];
        assert_eq!(&row.text[from as usize..to as usize], "[U+202E]");
        assert_eq!(stands, Stands::ForUnseen);
        // It's copied as it is in the file.
        assert_eq!(
            plain(Encoding::Utf8, "a\u{202e}\tb".as_bytes()),
            "a\u{202e}\tb"
        );
        // What holds an emoji or a Persian word together is needed there.
        for text in ["👩‍👩‍👧", "می‌خواهم"] {
            assert_eq!(utf8(text), text);
        }
        assert_eq!(utf8("pass\u{200d}word"), "pass[U+200D]word");
    }

    #[test]
    fn dos_has_pictures_where_others_have_codes() {
        assert_eq!(shown(Encoding::Cp437, b"\x01\x03\x0e").text, "☺♥♫");
        assert_eq!(shown(Encoding::Windows1252, b"\x01").text, "␁");
    }

    #[test]
    fn a_double_click_takes_a_word() {
        let text = "let größe = foo_bar(1);".as_bytes();
        let word = |at| {
            let (from, to) = word_at(Encoding::Utf8, text, at);
            std::str::from_utf8(&text[from..to]).unwrap()
        };
        assert_eq!(word(5), "größe");
        assert_eq!(word(0), "let");
        assert_eq!(word(3), " ");
        assert_eq!(word(16), "foo_bar");
        assert_eq!(word(24), ");");
        assert_eq!(word_at(Encoding::Utf8, b"", 0), (0, 0));
        assert_eq!(word_at(Encoding::Utf8, b"abc", 3), (0, 3));
    }

    proptest! {
        /// From what's drawn to the file and back, for every letter.
        #[test]
        fn whoever_points_at_a_letter_gets_its_place(bytes in prop::collection::vec(any::<u8>(), 0..120), which in 0..Encoding::ALL.len()) {
            let encoding = Encoding::ALL[which];
            let row = shown(encoding, &bytes);
            let mut last = 0;
            for (at, _) in row.text.char_indices() {
                let place = place_of(encoding, &bytes, at);
                prop_assert!(place >= last && place < bytes.len());
                prop_assert!(drawn_at(encoding, &bytes, place) <= at);
                last = place;
            }
            prop_assert_eq!(place_of(encoding, &bytes, row.text.len()), bytes.len());
            prop_assert_eq!(drawn_at(encoding, &bytes, bytes.len()), row.text.len());
            for (from, to, _) in row.marks {
                prop_assert!(row.text.is_char_boundary(from as usize) && row.text.is_char_boundary(to as usize));
            }
            for place in 0..=bytes.len() {
                let (from, to) = word_at(encoding, &bytes, place);
                prop_assert!(from <= place && place <= to.max(from), "{} {} {}", from, place, to);
            }
        }
    }
}
