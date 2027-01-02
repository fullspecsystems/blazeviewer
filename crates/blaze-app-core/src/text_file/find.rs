//! Looking for words in a file of any size. It's read a part at a time, from the place that's on the screen to the end and then from the
//! beginning, so the nearest one comes first. Large and small letters are the same, unless somebody wants it otherwise.
//!
//! Nothing is decoded for it: the words are turned into the bytes that they'd have in the file's own encoding.

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use blaze_tags::ReadAt;
use regex::bytes::{Regex, RegexBuilder};

use super::encoding::Encoding;
use super::pattern::{self, How};
use super::rows::{Pairs, Unit};

/// So much is read at a time.
const PART: u64 = 1 << 20;
const BEFORE: u64 = 4096;
/// The most places that are kept. Nobody goes through more of them one by one.
pub const MOST: usize = 100_000;
/// The longest text that somebody can look for, in letters.
const LONGEST: usize = 1000;

/// What to look for, as bytes of the file.
pub struct Needle {
    pattern: Regex,
    /// A place can't be longer than this.
    longest: usize,
    width: u64,
    /// Letters can have two bytes, and the second one of a letter can be the same as somebody's whole one.
    pairs: Option<Pairs>,
    /// It's a regular expression, and what it finds stays in its line.
    in_lines: bool,
    /// One for an encoding whose bytes it can't be made of.
    of_text: Option<(Encoding, regex::Regex)>,
}

impl Needle {
    /// `None`: nothing to look for, letters that this encoding doesn't have, or an expression that isn't finished.
    pub fn new(text: &str, encoding: Encoding, how: How) -> Option<Self> {
        if how.pattern && !text.is_empty() {
            let utf8 = encoding == Encoding::Utf8;
            let whole = pattern::of_text(text, how).filter(|_| !utf8);
            return Some(Needle {
                pattern: pattern::of_bytes(if utf8 { text } else { "" }, how)?,
                longest: 2 * pattern::FAR,
                width: 1,
                pairs: None,
                in_lines: true,
                of_text: match utf8 {
                    true => None,
                    false => Some((encoding, whole?)),
                },
            });
        }
        let (mut pattern, mut longest) = (String::new(), 0);
        for c in text.chars().take(LONGEST) {
            let mut kinds: Vec<Vec<u8>> = Vec::new();
            let others = [c.to_lowercase().collect(), c.to_uppercase().collect()];
            let others = others.into_iter().filter(|_| !how.capitals);
            for kind in std::iter::once(c.to_string()).chain(others) {
                let bytes = encoding.encode(&kind).filter(|b| !kinds.contains(b));
                kinds.extend(bytes);
            }
            longest += kinds.iter().map(Vec::len).max()?;
            let hex = |bytes: &Vec<u8>| {
                bytes
                    .iter()
                    .map(|b| format!(r"\x{b:02x}"))
                    .collect::<String>()
            };
            let kinds: Vec<String> = kinds.iter().map(hex).collect();
            pattern.push_str(&format!("(?:{})", kinds.join("|")));
        }
        if longest == 0 {
            return None;
        }
        let pattern = RegexBuilder::new(&pattern).unicode(false).build().ok()?;
        let (width, pairs) = match encoding.unit() {
            Unit::Byte => (1, None),
            Unit::Mixed(pairs) => (1, Some(pairs)),
            Unit::Utf16Le | Unit::Utf16Be => (2, None),
        };
        Some(Needle {
            pattern,
            longest,
            width,
            pairs,
            in_lines: false,
            of_text: None,
        })
    }

    /// The next place in `part` from `from` on.
    fn next(
        &self,
        part: &[u8],
        at: u64,
        from: usize,
        line: &mut Option<usize>,
    ) -> Option<Range<usize>> {
        match self.in_lines {
            true => pattern::next(&self.pattern, part, at, from, line),
            false => self.pattern.find_at(part, from).map(|m| m.range()),
        }
    }

    /// Where it is in `part`, which begins at `at` in the file. Only what begins from `begin` on and before `to`. `first`: where the text begins.
    /// `known`: a letter begins where `part` does. Returns a place up to `to` where one begins, to go on from, if that's certain.
    fn each(
        &self,
        part: &[u8],
        at: u64,
        (first, begin, to): (u64, u64, u64),
        known: bool,
        mut found: impl FnMut(u64, u64) -> bool,
    ) -> Option<u64> {
        let mut from = (begin - at) as usize;
        // In an older encoding, from letter to letter along with what's found.
        let certain = match self.pairs {
            Some(pairs) if at > first && !known => {
                part.iter().position(|b| pairs.ends(*b)).map(|i| i + 1)
            }
            _ => Some(0),
        };
        let sure = certain.unwrap_or(part.len());
        let mut letter = sure;
        let mut line = None;
        while let Some(m) = self.next(part, at, from, &mut line) {
            let place = at + m.start as u64;
            if place >= to {
                break;
            }
            // In UTF-16, half of one letter with half of the next can look like another one.
            let mut torn = !(place - first).is_multiple_of(self.width);
            if let Some(pairs) = self.pairs {
                while letter < m.start {
                    letter += pairs.letter(&part[letter..]);
                }
                // Up to the first certain place nobody knows. Showing one too many is better than missing one.
                torn = letter != m.start && m.start >= sure;
            }
            if torn {
                from = m.start + 1;
                continue;
            }
            if !found(place, at + m.end as u64) {
                break;
            }
            from = m.end;
        }
        if let Some(pairs) = self.pairs {
            // The last letter before the end can go on after it.
            let end = (to - at) as usize;
            loop {
                let next = letter + pairs.letter(part.get(letter..).unwrap_or_default());
                if next > end || letter >= part.len() {
                    break;
                }
                letter = next;
            }
        }
        let next = at + letter as u64;
        certain.and(Some(next)).filter(|next| *next <= to)
    }
}

/// What has been found so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Where each one begins and ends, those after where somebody began to look and then those before it. Both in order.
    pub(super) after: Vec<(u64, u64)>,
    pub(super) before: Vec<(u64, u64)>,
    /// How much of the file has been looked through.
    pub covered: u64,
    /// All of it, or as much as anybody can want.
    pub done: bool,
    /// There are more than are kept.
    pub more: bool,
}

impl Found {
    pub fn len(&self) -> usize {
        self.after.len() + self.before.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The first one that begins at `at` or after it, and around the end of the file from the beginning. With its number, from 0 in the
    /// order of the file.
    pub fn from(&self, at: u64) -> Option<(usize, (u64, u64))> {
        let n = self.before.partition_point(|p| p.0 < at);
        if n < self.before.len() {
            return Some((n, self.before[n]));
        }
        let n = self.after.partition_point(|p| p.0 < at);
        match self.after.get(n) {
            Some(place) => Some((self.before.len() + n, *place)),
            None => self.nth(0),
        }
    }

    /// The last one that begins before `at`, and around the beginning from the end.
    pub fn back_from(&self, at: u64) -> Option<(usize, (u64, u64))> {
        let n = self.after.partition_point(|p| p.0 < at);
        if n > 0 {
            return Some((self.before.len() + n - 1, self.after[n - 1]));
        }
        let n = self.before.partition_point(|p| p.0 < at);
        match n {
            0 => self.nth(self.len().checked_sub(1)?),
            n => Some((n - 1, self.before[n - 1])),
        }
    }

    fn nth(&self, n: usize) -> Option<(usize, (u64, u64))> {
        let place = self.before.iter().chain(&self.after).nth(n)?;
        Some((n, *place))
    }

    /// Those that lie in this part of the file, at least partly.
    pub fn between(&self, from: u64, to: u64) -> impl Iterator<Item = (u64, u64)> + '_ {
        let inside = move |all: &'_ [(u64, u64)]| {
            let first = all.partition_point(|p| p.1 <= from);
            let last = all.partition_point(|p| p.0 < to);
            (first, last.max(first))
        };
        let (a, b) = inside(&self.before);
        let (c, d) = inside(&self.after);
        self.before[a..b].iter().chain(&self.after[c..d]).copied()
    }
}

pub type Finding = Arc<Mutex<Found>>;

pub fn lock(found: &Finding) -> MutexGuard<'_, Found> {
    found.lock().unwrap_or_else(|e| e.into_inner())
}

/// Look through the whole file, beginning at `start`. What's found is in `found` at once.
pub fn find(
    file: &mut impl ReadAt,
    first: u64,
    start: u64,
    needle: &Needle,
    found: &Finding,
    off: &AtomicBool,
) -> io::Result<()> {
    if let Some((encoding, pattern)) = &needle.of_text {
        let start = start.clamp(first, file.len());
        return pattern::find_in_lines(file, (*encoding, pattern), (first, start), found, off);
    }
    let len = file.len();
    // The first round also has what begins before `start` and ends after it. It's in the second round by its beginning.
    let start = first + (start.clamp(first, len) - first) / needle.width * needle.width;
    // An expression begins with the line, or it would find the rest of something.
    let start = match needle.in_lines {
        true => {
            let from = start - (start - first).min(BEFORE);
            let before = super::session::read(file, from, start)?;
            let line = before.iter().rposition(|b| *b == b'\n');
            line.map_or(if from == first { first } else { start }, |n| {
                from + n as u64 + 1
            })
        }
        false => start,
    };
    for (from, to, after) in [(start, len, true), (first, start, false)] {
        let mut at = from;
        // Where a letter begins for certain, from the part before.
        let mut letter = None;
        while at < to {
            if off.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let end = (at + PART).min(to);
            // A little more, so that what lies across the edge is found as well. And where letters can have two bytes, a little from before,
            // to know where one begins.
            // An expression can ask what's before a place, too.
            let looks_back = needle.pairs.is_some() || needle.in_lines;
            let guessed = at
                - if looks_back {
                    (at - first).min(BEFORE)
                } else {
                    0
                };
            let from = letter.unwrap_or(guessed);
            let to = (end + needle.longest as u64).min(len);
            let part = super::session::read(file, from, to)?;
            let mut here = Vec::new();
            let next = needle.each(&part, from, (first, at, end), letter.is_some(), |a, b| {
                here.push((a, b));
                here.len() <= MOST
            });
            letter = needle.pairs.and(next);
            let mut found = lock(found);
            let last = here.last().map_or(end, |p| p.1.max(end));
            match after {
                true => found.after.extend(here),
                false => found.before.extend(here),
            }
            found.covered += last - at;
            if found.len() > MOST {
                (found.more, found.done) = (true, true);
                return Ok(());
            }
            at = last;
        }
    }
    lock(found).done = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn all(text: &[u8], what: &str, encoding: Encoding, start: u64) -> Found {
        let found = Finding::default();
        let needle = Needle::new(what, encoding, How::default()).expect("something to look for");
        find(
            &mut &text[..],
            0,
            start,
            &needle,
            &found,
            &AtomicBool::new(false),
        )
        .unwrap();
        let found = lock(&found).clone();
        assert!(found.done);
        found
    }

    fn places(found: &Found) -> Vec<u64> {
        found.between(0, u64::MAX).map(|p| p.0).collect()
    }

    #[test]
    fn small_and_large_letters_are_the_same() {
        let text = "Größe GRÖSSE größe GRÖßE".as_bytes();
        assert_eq!(
            places(&all(text, "größe", Encoding::Utf8, 0)),
            [0, 8, 16, 24],
            "ß is SS in capitals"
        );
        assert_eq!(
            places(&all(b"a.b axb A.B", "A.b", Encoding::Utf8, 0)),
            [0, 8],
            "a dot is a dot"
        );
        assert!(Needle::new("", Encoding::Utf8, How::default()).is_none());
    }

    #[test]
    fn other_encodings_are_searched_as_they_are() {
        for encoding in Encoding::ALL {
            let Some(text) = encoding.encode("one é Two é") else {
                continue;
            };
            let found = all(&text, "É tWO", encoding, 0);
            assert_eq!(found.len(), 1, "{encoding:?}");
        }
        let text = Encoding::ShiftJis.encode("日本語のテキスト").unwrap();
        assert_eq!(places(&all(&text, "テキ", Encoding::ShiftJis, 0)), [8]);
        assert!(Needle::new("日本", Encoding::Windows1252, How::default()).is_none());
        // Half of one letter and half of the next aren't a letter: 4100 4200 has 0042 in the middle.
        let text = Encoding::Utf16Le.encode("\u{4241}\u{4342}").unwrap();
        assert!(all(&text, "\u{4242}", Encoding::Utf16Le, 0).is_empty());
    }

    /// The second byte of 「ソ」 is a backslash, and that of others a letter.
    #[test]
    fn half_a_letter_isnt_a_letter() {
        let text = Encoding::ShiftJis.encode("ソ\\ 表A アイ").unwrap();
        let found = |what| places(&all(&text, what, Encoding::ShiftJis, 0));
        assert_eq!(found("\\"), [2]);
        assert_eq!(found("ソ"), [0]);
        // Where the search begins in the middle, too, and across the edges of its parts.
        let long = Encoding::ShiftJis
            .encode(&"ソ".repeat(PART as usize))
            .unwrap();
        assert!(all(&long, "\\", Encoding::ShiftJis, 3 * 4096).is_empty());
        let one = [&long[..], b"\\"].concat();
        let found = all(&one, "\\", Encoding::ShiftJis, PART / 2);
        assert_eq!(places(&found), [long.len() as u64]);
        // Letters whose two bytes could both be first ones, for a whole part and more: the first certain byte is what's looked for.
        let wide = Encoding::ShiftJis
            .encode(&"ａ".repeat(PART as usize))
            .unwrap();
        for ends in 0..3 {
            let text = [&wide[..wide.len() - 2 * ends], b"\\"].concat();
            for start in [0, PART - 5, PART, PART + 1, text.len() as u64] {
                let found = all(&text, "\\", Encoding::ShiftJis, start);
                assert_eq!(places(&found), [text.len() as u64 - 1], "{ends} {start}");
            }
        }
    }

    #[test]
    fn next_goes_around_the_end() {
        let text = b"x one x one x one";
        let found = all(text, "one", Encoding::Utf8, 9);
        assert_eq!(places(&found), [2, 8, 14]);
        let next = |at| found.from(at).map(|(n, p)| (n, p.0));
        assert_eq!(
            (next(0), next(3), next(9), next(15)),
            (Some((0, 2)), Some((1, 8)), Some((2, 14)), Some((0, 2)))
        );
        let back = |at| found.back_from(at).map(|(n, p)| (n, p.0));
        assert_eq!(
            (back(14), back(8), back(2)),
            (Some((1, 8)), Some((0, 2)), Some((2, 14)))
        );
        assert_eq!(Found::default().from(0), None);
        assert_eq!(Found::default().back_from(0), None);
    }

    #[test]
    fn theres_an_end_to_how_many_are_kept() {
        let text = b"ab".repeat(2 * MOST);
        let found = all(&text, "a", Encoding::Utf8, 0);
        assert!(found.more && found.len() <= MOST + PART as usize / 2 + 1);
    }

    proptest! {
        /// Across the edges of the parts, and from anywhere: what a search of the whole text finds.
        #[test]
        fn nothing_is_missed_at_an_edge(shift in 0usize..40, every in 300_000usize..400_000, start in 0u64..3_000_000) {
            let mut text = vec![b'.'; 2 * PART as usize + 100];
            let mut want = Vec::new();
            let mut at = shift;
            while at + 6 < text.len() {
                text[at..at + 6].copy_from_slice(b"Needle");
                want.push(at as u64);
                at += every;
            }
            for edge in [PART as usize, 2 * PART as usize] {
                let at = edge - shift % 7;
                if want.iter().all(|w| (*w as usize).abs_diff(at) > 6) && at + 6 < text.len() {
                    text[at..at + 6].copy_from_slice(b"needle");
                    want.push(at as u64);
                }
            }
            want.sort();
            prop_assert_eq!(places(&all(&text, "needle", Encoding::Utf8, start)), want);
        }
    }
}
