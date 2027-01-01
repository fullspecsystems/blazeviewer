//! Which line of the file a place is in. That takes a look at everything before it, so a worker counts in the background, from the
//! start to the end, and until it has come that far a line's number isn't known. Nothing guesses it.
//!
//! What's kept is a mark every so often: this place in the file is that line's start. When there are too many marks, every other
//! one goes. So a file of any size costs the same memory, and only the distance between two marks grows with it.

use super::rows::Unit;

/// The most marks there are: 64 KB.
const MOST: usize = 4096;
/// How far apart they are at first. From a mark on, somebody has to count by themselves, and this much is read in a moment.
const APART: u64 = 64 * 1024;

const LF: u16 = b'\n' as u16;
const CR: u16 = b'\r' as u16;

#[derive(Clone, Debug)]
pub struct Lines {
    unit: Unit,
    /// Where the count has come to.
    at: u64,
    /// The lines that have begun up to there. The first one has number 0.
    lines: u64,
    /// The last letter was a CR, so an LF right after it isn't another line break.
    after_cr: bool,
    /// The last line break was the last thing so far, and a line begins only with the next letter.
    after_break: bool,
    /// The first half of a letter whose second half comes with the next part.
    half: Option<u8>,
    marks: Vec<(u64, u64)>,
    apart: u64,
    most: usize,
    done: bool,
}

/// A line's start that's known, and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub at: u64,
    pub line: u64,
}

impl Lines {
    /// `first`: where the text begins, after a byte order mark.
    pub fn new(unit: Unit, first: u64) -> Self {
        Self::with(unit, first, APART, MOST)
    }

    fn with(unit: Unit, first: u64, apart: u64, most: usize) -> Self {
        Lines {
            unit,
            at: first,
            lines: 0,
            after_cr: false,
            after_break: true,
            half: None,
            marks: Vec::new(),
            apart,
            most,
            done: false,
        }
    }

    /// Where the next part has to begin.
    pub fn next(&self) -> u64 {
        self.at
    }

    /// Count the next part of the file.
    pub fn count(&mut self, part: &[u8]) {
        match self.unit {
            Unit::Byte | Unit::Mixed(_) => part.iter().for_each(|&b| self.letter(u16::from(b), 1)),
            Unit::Utf16Le | Unit::Utf16Be => {
                for &b in part {
                    let Some(first) = self.half.take() else {
                        self.half = Some(b);
                        continue;
                    };
                    let pair = [first, b];
                    self.letter(
                        match self.unit {
                            Unit::Utf16Le => u16::from_le_bytes(pair),
                            _ => u16::from_be_bytes(pair),
                        },
                        2,
                    );
                }
            }
        }
    }

    fn letter(&mut self, letter: u16, width: u64) {
        let second = letter == LF && self.after_cr;
        if self.after_break && !second {
            self.begins();
        }
        self.after_cr = letter == CR;
        self.after_break = letter == LF || letter == CR;
        self.at += width;
    }

    /// A line begins here.
    fn begins(&mut self) {
        let far = self
            .marks
            .last()
            .is_none_or(|(at, _)| self.at >= at + self.apart);
        if far {
            if self.marks.len() == self.most {
                let mut n = 0;
                self.marks.retain(|_| {
                    n += 1;
                    n % 2 == 1
                });
                self.apart *= 2;
            }
            if self
                .marks
                .last()
                .is_none_or(|(at, _)| self.at >= at + self.apart)
            {
                self.marks.push((self.at, self.lines));
            }
        }
        self.lines += 1;
    }

    /// How many lines have begun so far.
    pub fn begun(&self) -> u64 {
        self.lines
    }

    /// The file has grown, so its end is somewhere else.
    pub fn goes_on(&mut self) {
        self.done = false;
        // Half a letter at the old end is read again with its other half.
        self.half = None;
    }

    /// The whole file has been counted.
    pub fn finish(&mut self) {
        self.done = true;
    }

    /// How many lines the file has, once that's known.
    pub fn total(&self) -> Option<u64> {
        self.done.then_some(self.lines)
    }

    /// The last mark up to `at`, to count on from. `None`: the count hasn't come that far.
    pub fn mark(&self, at: u64) -> Option<Mark> {
        if at >= self.at && !self.done {
            return None;
        }
        let i = self.marks.partition_point(|(start, _)| *start <= at);
        let (at, line) = *self.marks.get(i.checked_sub(1)?)?;
        Some(Mark { at, line })
    }

    /// The last mark up to the line with this number, for going to a line.
    pub fn mark_of_line(&self, line: u64) -> Option<Mark> {
        if line >= self.lines {
            return None;
        }
        let i = self.marks.partition_point(|(_, n)| *n <= line);
        let (at, line) = *self.marks.get(i.checked_sub(1)?)?;
        Some(Mark { at, line })
    }
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
