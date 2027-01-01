//! Where the rows of a text file begin, found from any place in it by looking at a few kilobytes around that place.
//!
//! A row is a line. A line that's very long, such as 40 MB of JSON without a single line break, is cut into several rows at fixed
//! places, so that one row never needs more than a fixed part of the file. Those places go by the position in the file and by
//! what's shortly before them. So the same rows come out whether somebody scrolls down to a place, up to it, or jumps there.

use std::collections::VecDeque;
use std::io;

use blaze_tags::ReadAt;

/// A line longer than this is cut, at the next place in the file that's a multiple of it, or a little after that.
pub const CUT: u64 = 8 * 1024;
/// The most bytes that the text of a row has.
pub const MOST: u64 = 2 * CUT + REACH;
/// In encodings where a byte can be the first or the second half of a letter, a line is cut before the next sign that's always a whole
/// one, within this many bytes. If there's none, a letter may be torn there, and is shown as unreadable.
const REACH: u64 = 256;
/// How far back a letter's beginning is looked for, where nothing but letters of two bytes is around.
const FAR: u64 = 256 * 1024;
/// What's read at once.
pub const BLOCK: u64 = 64 * 1024;
/// As many blocks are kept: a megabyte.
const KEPT: usize = 16;

/// How a file's letters lie in its bytes, as far as it takes to find line breaks and not to tear a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Unit {
    /// UTF-8, and the older encodings with one byte for a letter.
    #[default]
    Byte,
    /// Shift-JIS, GB 18030, Big5 and the like: one byte or two, and which one a byte is, only what's before it can say. Line breaks
    /// are single bytes that are never a part of a letter, and so is everything else below `0`.
    Mixed(Pairs),
    Utf16Le,
    Utf16Be,
}

/// How letters of two bytes and more look in an older encoding for Chinese, Japanese or Korean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pairs {
    Jis,
    /// With some letters of three bytes.
    EucJp,
    /// GB 18030, with some of four, whose second and fourth are digits.
    Gb,
    Two,
}

impl Pairs {
    /// This byte can be the first of a letter with more.
    fn begins(self, byte: u8) -> bool {
        match self {
            Pairs::Jis => matches!(byte, 0x81..=0x9F | 0xE0..=0xFC),
            _ => matches!(byte, 0x81..=0xFE),
        }
    }

    /// A letter ends with this byte for certain, whatever is before it.
    pub fn ends(self, byte: u8) -> bool {
        !self.begins(byte) && !(self == Pairs::Gb && byte.is_ascii_digit())
    }

    /// How many bytes the letter has that begins here.
    pub fn letter(self, bytes: &[u8]) -> usize {
        let (Some(&first), Some(&second)) = (bytes.first(), bytes.get(1)) else {
            return 1;
        };
        match self {
            _ if !self.begins(first) => 1,
            Pairs::Gb if second.is_ascii_digit() => 4,
            // No second byte of a letter. The decoder shows that the first one is broken, and goes on with this one.
            _ if second < 0x40 => 1,
            Pairs::EucJp if first == 0x8F => 3,
            _ => 2,
        }
    }

    /// The first place at `at` or after it where a letter begins, among these bytes.
    pub fn next_letter(self, bytes: &[u8], at: usize) -> usize {
        let at = at.min(bytes.len());
        let sure = (0..at).rev().find(|&i| self.ends(bytes[i]));
        // Thousands of bytes that could all be first ones are in no real text. Then it's a guess.
        let mut place = sure.map_or(0, |i| i + 1);
        while place < at {
            place += self.letter(&bytes[place..]);
        }
        place
    }
}

impl Unit {
    fn width(self) -> u64 {
        match self {
            Unit::Byte | Unit::Mixed(_) => 1,
            Unit::Utf16Le | Unit::Utf16Be => 2,
        }
    }

    fn at(self, bytes: &[u8]) -> Option<u16> {
        Some(match self {
            Unit::Byte | Unit::Mixed(_) => u16::from(*bytes.first()?),
            Unit::Utf16Le => u16::from_le_bytes([*bytes.first()?, *bytes.get(1)?]),
            Unit::Utf16Be => u16::from_be_bytes([*bytes.first()?, *bytes.get(1)?]),
        })
    }
}

const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

/// A row, by its place in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: u64,
    /// Where its text ends. The line break comes after that.
    pub text_end: u64,
    /// Where the next row starts.
    pub end: u64,
    /// A line begins here. Otherwise the row goes on with a long one.
    pub begins: bool,
    /// The line ends here, with a line break or with the file.
    pub ends: bool,
}

/// What has been read of a file, for as long as it's open and the same. It outlives the readers, as each look at the file has a budget
/// and a deadline of its own.
pub struct Blocks {
    size: u64,
    kept: VecDeque<(u64, Box<[u8]>)>,
}

impl Default for Blocks {
    fn default() -> Self {
        Self::of(BLOCK)
    }
}

impl Blocks {
    fn of(size: u64) -> Self {
        let kept = VecDeque::new();
        Blocks { size, kept }
    }

    /// The file goes on after `len` now, where it ended before. What was read of its end isn't a whole block any more.
    pub fn grew_from(&mut self, len: u64) {
        let size = self.size;
        self.kept.retain(|(at, _)| at + size <= len);
    }
}

/// The rows of a file. Reading goes through a budget of the caller's: an error from it comes back as it is. A file that turns out
/// shorter than it says is an [`io::ErrorKind::UnexpectedEof`]: it was changed, and everything known about it is void.
pub struct Rows<'b, R> {
    file: R,
    unit: Unit,
    /// Where the text begins, after a byte order mark.
    first: u64,
    cut: u64,
    reach: u64,
    blocks: &'b mut Blocks,
}

impl<'b, R: ReadAt> Rows<'b, R> {
    /// `None` for a file whose size isn't known, as its reader says with a number that no file has.
    pub fn new(file: R, blocks: &'b mut Blocks, unit: Unit, first: u64) -> Option<Self> {
        Self::with(file, blocks, unit, first, CUT, REACH)
    }

    fn with(
        file: R,
        blocks: &'b mut Blocks,
        unit: Unit,
        first: u64,
        cut: u64,
        reach: u64,
    ) -> Option<Self> {
        (file.len() < 1 << 62).then_some(Rows {
            file,
            unit,
            first,
            cut,
            reach,
            blocks,
        })
    }

    /// The file's size as it was when it was opened.
    pub fn len(&self) -> u64 {
        self.file.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() <= self.first
    }

    /// The row that the byte at `at` is in. `None` for a file without any text.
    pub fn row_at(&mut self, at: u64) -> io::Result<Option<Row>> {
        if self.is_empty() {
            return Ok(None);
        }
        let mut at = self.whole(at.clamp(self.first, self.len() - 1));
        // The second half of a line break belongs to the first.
        if self.splits_a_break(at)? {
            at -= self.unit.width();
        }
        let start = self.start_of(at)?;
        self.from(start).map(Some)
    }

    /// The row after this one.
    pub fn next(&mut self, row: Row) -> io::Result<Option<Row>> {
        if row.end >= self.len() {
            return Ok(None);
        }
        self.from(row.end).map(Some)
    }

    /// The row before this one.
    pub fn before(&mut self, row: Row) -> io::Result<Option<Row>> {
        if row.start <= self.first {
            return Ok(None);
        }
        self.row_at(row.start - 1)
    }

    /// The bytes of a row's text, at most [`MOST`].
    pub fn text(&mut self, row: Row) -> io::Result<Vec<u8>> {
        self.read(row.start, row.text_end)
    }

    /// The bytes from `from` to `to`, a part at a time.
    pub fn each_part(&mut self, from: u64, to: u64, mut part: impl FnMut(&[u8])) -> io::Result<()> {
        let (size, mut at) = (self.blocks.size, from);
        while at < to {
            let block = at / size * size;
            let end = (block + size).min(to);
            part(&self.block(block)?[(at - block) as usize..(end - block) as usize]);
            at = end;
        }
        Ok(())
    }

    /// The place itself, or the byte before it where letters have two and it's the second.
    fn whole(&self, at: u64) -> u64 {
        at - (at - self.first) % self.unit.width()
    }

    /// The row that begins at `start`.
    fn from(&mut self, start: u64) -> io::Result<Row> {
        let begins = self.begins(start)?;
        let cut = self.cut_after(start, begins)?;
        let mut at = start;
        while at < self.len() {
            if let Some(end) = self.break_at(at)? {
                let (text_end, ends) = (at, true);
                return Ok(Row {
                    start,
                    text_end,
                    end,
                    begins,
                    ends,
                });
            }
            if at == cut {
                let (text_end, end, ends) = (at, at, false);
                return Ok(Row {
                    start,
                    text_end,
                    end,
                    begins,
                    ends,
                });
            }
            at += self.unit.width();
        }
        let (text_end, end, ends) = (self.len(), self.len(), true);
        Ok(Row {
            start,
            text_end,
            end,
            begins,
            ends,
        })
    }

    /// Where the line is cut next, if it goes on that far: at the first multiple of [`CUT`] that's at least that far from its
    /// start, and then at each one.
    fn cut_after(&mut self, start: u64, begins: bool) -> io::Result<u64> {
        let place = match begins {
            true => (start + self.cut).div_ceil(self.cut),
            false => start / self.cut + 1,
        };
        self.cut_near(place * self.cut)
    }

    /// Where the row with `at` starts: at a line's start, or at the last cut after it.
    fn start_of(&mut self, at: u64) -> io::Result<u64> {
        // As far as a line's start can matter for the cut before `at`, and for the one before that.
        let back = at.saturating_sub(3 * self.cut).max(self.first);
        let mut line = at;
        while !self.begins(line)? && line > back {
            line -= self.unit.width();
        }
        let line = self.begins(line)?.then_some(line);
        let mut place = at / self.cut * self.cut;
        loop {
            if line.is_some_and(|line| place < line + self.cut) {
                return Ok(line.unwrap_or(self.first));
            }
            let cut = self.cut_near(place)?;
            // A line that would be cut right before its line break isn't.
            if cut <= at && self.break_at(cut)?.is_none() {
                return Ok(cut);
            }
            place -= self.cut;
        }
    }

    /// A line starts here.
    fn begins(&mut self, at: u64) -> io::Result<bool> {
        if at <= self.first {
            return Ok(true);
        }
        let width = self.unit.width();
        Ok(match self.unit_at(at - width)? {
            Some(LF) => true,
            Some(CR) => self.unit_at(at)? != Some(LF),
            _ => false,
        })
    }

    /// The end of the line break that's here, if there's one.
    fn break_at(&mut self, at: u64) -> io::Result<Option<u64>> {
        let width = self.unit.width();
        Ok(match self.unit_at(at)? {
            Some(LF) => Some(at + width),
            Some(CR) if self.unit_at(at + width)? == Some(LF) => Some(at + 2 * width),
            Some(CR) => Some(at + width),
            _ => None,
        })
    }

    /// Between the two halves of a line break.
    fn splits_a_break(&mut self, at: u64) -> io::Result<bool> {
        let width = self.unit.width();
        Ok(at >= self.first + width
            && self.unit_at(at)? == Some(LF)
            && self.unit_at(at - width)? == Some(CR))
    }

    /// Where a line is cut for the multiple of [`CUT`] at `place`: there, or a few bytes on, so that no letter and no line break is
    /// torn apart.
    fn cut_near(&mut self, place: u64) -> io::Result<u64> {
        let width = self.unit.width();
        // Never before the place itself: the next row would begin where this one does.
        let mut at = self.whole(place.max(self.first) + width - 1);
        if let Unit::Mixed(pairs) = self.unit {
            let whole = |letter: Option<u16>| letter.is_none_or(|l| l < u16::from(b'0'));
            for next in at..at + self.reach {
                if whole(self.unit_at(next)?) {
                    return Ok(next + u64::from(self.splits_a_break(next)?));
                }
            }
            // Nothing but letters of two bytes: from the last place before that's certain, letter by letter. In EUC that can be far.
            let mut back = 2 * self.cut;
            loop {
                let from = at.saturating_sub(back).max(self.first);
                let bytes = self.read(from, at + 4)?;
                let here = (at - from) as usize;
                let sure = bytes[..here.min(bytes.len())]
                    .iter()
                    .any(|b| pairs.ends(*b));
                if sure || from == self.first || back >= FAR {
                    return Ok(from + pairs.next_letter(&bytes, here) as u64);
                }
                back *= 4;
            }
        }
        // UTF-8 has up to three bytes after a letter's first, and UTF-16 one more pair.
        for _ in 0..if width == 1 { 3 } else { 1 } {
            let goes_on = match (self.unit, self.unit_at(at)?) {
                (_, None) => false,
                (Unit::Byte, Some(here)) => here & 0xC0 == 0x80,
                (_, Some(here)) => (0xDC00..0xE000).contains(&here),
            };
            if !goes_on {
                break;
            }
            at += width;
        }
        if self.splits_a_break(at)? {
            at += width;
        }
        Ok(at)
    }

    fn unit_at(&mut self, at: u64) -> io::Result<Option<u16>> {
        let (size, width) = (self.blocks.size, self.unit.width());
        if at + width > self.len() {
            return Ok(None);
        }
        let from = at / size * size;
        if at + width <= from + size {
            let unit = self.unit;
            let block = self.block(from)?;
            return Ok(unit.at(&block[(at - from) as usize..]));
        }
        Ok(self.unit.at(&self.read(at, at + width)?))
    }

    fn read(&mut self, from: u64, to: u64) -> io::Result<Vec<u8>> {
        let (size, to) = (self.blocks.size, to.min(self.len()));
        let mut out = Vec::with_capacity(to.saturating_sub(from) as usize);
        let mut at = from;
        while at < to {
            let start = at / size * size;
            let end = to.min(start + size);
            let block = self.block(start)?;
            out.extend_from_slice(&block[(at - start) as usize..(end - start) as usize]);
            at = end;
        }
        Ok(out)
    }

    /// The block that starts here, as long as the file goes on for.
    fn block(&mut self, start: u64) -> io::Result<&[u8]> {
        let kept = &mut self.blocks.kept;
        match kept.iter().position(|(at, _)| *at == start) {
            Some(0) => {}
            Some(i) => kept.swap(0, i),
            None => {
                let size = (self.file.len() - start).min(self.blocks.size) as usize;
                let mut buf = vec![0; size];
                let mut have = 0;
                while have < size {
                    match self.file.read_at(start + have as u64, &mut buf[have..])? {
                        0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                        n => have += n,
                    }
                }
                let kept = &mut self.blocks.kept;
                kept.truncate(KEPT - 1);
                kept.push_front((start, buf.into()));
            }
        }
        Ok(&self.blocks.kept[0].1)
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
