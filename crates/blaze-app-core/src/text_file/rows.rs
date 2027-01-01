//! Where the rows of a text file begin, found from any place in it by looking at a few kilobytes around that place.
//!
//! A row is a line. A line that's very long, such as 40 MB of JSON without a single line break, is cut into several rows at fixed
//! places, so that one row never needs more than a fixed part of the file. Those places go by the position in the file and by
//! what's shortly before them. So the same rows come out whether somebody scrolls down to a place, up to it, or jumps there.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

use blaze_tags::ReadAt;

/// A line longer than this is cut, at the next place in the file that's a multiple of it. A row has less than twice as many bytes.
pub const CUT: u64 = 8 * 1024;
/// What's read at once.
const BLOCK: u64 = 64 * 1024;
/// As many blocks are kept: a megabyte.
const KEPT: usize = 16;

/// How a file's line breaks are written. The older encodings with one byte for a letter, UTF-8 and Shift-JIS all have them as single
/// bytes, which are never a part of something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Unit {
    #[default]
    Byte,
    Utf16Le,
    Utf16Be,
}

impl Unit {
    fn width(self) -> u64 {
        match self {
            Unit::Byte => 1,
            Unit::Utf16Le | Unit::Utf16Be => 2,
        }
    }

    fn at(self, bytes: &[u8]) -> Option<u16> {
        Some(match self {
            Unit::Byte => u16::from(*bytes.first()?),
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

/// The rows of a file. Reading goes through a budget of the caller's: an error from it comes back as it is.
pub struct Rows<R> {
    file: R,
    unit: Unit,
    /// Where the text begins, after a byte order mark.
    first: u64,
    cut: u64,
    block: u64,
    blocks: VecDeque<(u64, Arc<[u8]>)>,
}

impl<R: ReadAt> Rows<R> {
    pub fn new(file: R, unit: Unit, first: u64) -> Self {
        Self::with(file, unit, first, CUT, BLOCK)
    }

    fn with(file: R, unit: Unit, first: u64, cut: u64, block: u64) -> Self {
        Rows {
            file,
            unit,
            first,
            cut,
            block,
            blocks: VecDeque::new(),
        }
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

    /// The bytes of a row's text. Never more than twice [`CUT`].
    pub fn text(&mut self, row: Row) -> io::Result<Vec<u8>> {
        self.read(row.start, row.text_end)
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
        for _ in 0..3 {
            let goes_on = match (self.unit, self.unit_at(at)?) {
                (_, None) => false,
                // UTF-8 has up to three bytes after a letter's first, and UTF-16 one more pair.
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
        let to = at + self.unit.width();
        if to > self.len() {
            return Ok(None);
        }
        let from = at / self.block * self.block;
        if to <= from + self.block {
            let block = self.block_at(from)?;
            return Ok(self
                .unit
                .at(block.get((at - from) as usize..).unwrap_or_default()));
        }
        Ok(self.unit.at(&self.read(at, to)?))
    }

    fn read(&mut self, from: u64, to: u64) -> io::Result<Vec<u8>> {
        let to = to.min(self.len());
        let mut out = Vec::with_capacity(to.saturating_sub(from) as usize);
        let mut at = from;
        while at < to {
            let start = at / self.block * self.block;
            let block = self.block_at(start)?;
            let part = block.get((at - start) as usize..).unwrap_or_default();
            let part = &part[..part.len().min((to - at) as usize)];
            if part.is_empty() {
                break; // the file is shorter than it was
            }
            out.extend_from_slice(part);
            at += part.len() as u64;
        }
        Ok(out)
    }

    fn block_at(&mut self, start: u64) -> io::Result<Arc<[u8]>> {
        if let Some(i) = self.blocks.iter().position(|(at, _)| *at == start) {
            if i > 0 {
                let block = self.blocks.remove(i).expect("just found");
                self.blocks.push_front(block);
            }
            return Ok(self.blocks[0].1.clone());
        }
        let size = self.len().saturating_sub(start).min(self.block) as usize;
        let mut buf = vec![0; size];
        let mut have = 0;
        while have < size {
            match self.file.read_at(start + have as u64, &mut buf[have..])? {
                0 => break,
                n => have += n,
            }
        }
        buf.truncate(have);
        let block: Arc<[u8]> = buf.into();
        self.blocks.truncate(KEPT - 1);
        self.blocks.push_front((start, block.clone()));
        Ok(block)
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
