//! What of a text file is on the screen: which lines, how far it's scrolled, and what's selected. Every line on the screen is equally
//! high ([`super::wrap`]), so all of this is counting lines, and the hosts only draw what they get.
//!
//! Places are bytes of the file. They stay right when the window is resized, when rows outside of what's loaded are selected, and when
//! a log grows.

use std::collections::HashMap;

use super::encoding::Encoding;
use super::find::{self, Finding};
use super::paint::{Painted, Span};
use super::rows::Row;
use super::session::{Line, Look, Trouble, Window};
use super::shown::{drawn_at, drawn_at_each, place_of, word_at, Stands};

/// Something in the file that somebody has selected. `from` and `to` are the first selected word or line, and `head` is where the other end is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    from: u64,
    to: u64,
    head: (u64, u64),
}

impl Selection {
    fn range(&self) -> (u64, u64) {
        (self.from.min(self.head.0), self.to.max(self.head.1))
    }
}

/// How much one more letter selects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum By {
    #[default]
    Letter,
    Word,
    Line,
}

/// One line on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub text: String,
    /// The line's number, from 1 on, if a line of the file begins here and its number is known.
    pub number: Option<u64>,
    /// What's selected of it, as bytes of `text`.
    pub selected: Option<(u32, u32)>,
    /// The selection goes on past its end, over the line break.
    pub selected_past: bool,
    /// Signs that stand for something else, as bytes of `text`.
    pub marks: Vec<(u32, u32, Stands)>,
    /// Words with a colour of their own, as bytes of `text`.
    pub spans: Vec<Span>,
    /// What somebody looks for, as bytes of `text`.
    pub found: Vec<(u32, u32)>,
    /// Where it is in the file: the row it belongs to, and where in the row's shown text it begins.
    pub row: u64,
    pub from: u32,
}

/// What to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub lines: Vec<Drawn>,
    /// How much of the first line is scrolled off the top already, from 0 to 1.
    pub off: f32,
    /// Where the scroll bar's thumb begins and how long it is, as parts of the whole bar.
    pub thumb: (f64, f64),
    /// Digits that the line numbers need.
    pub digits: u32,
    /// The widest line that's loaded, in columns, for scrolling sideways. 0 where they're wrapped: nothing goes past the edge.
    pub widest: u32,
}

/// The line on the screen that's on top: a row, which of its lines, and how much of that is off already.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Top {
    row: u64,
    line: u32,
    off: f32,
}

#[derive(Default)]
pub struct View {
    window: Option<Window>,
    trouble: Option<Trouble>,
    /// How many lines fit, and how many columns. 0 columns: rows aren't wrapped.
    height: f32,
    columns: u32,
    top: Top,
    /// Somebody wants to go to this place. It counts until its rows are here.
    going: Option<Going>,
    selection: Option<Selection>,
    by: By,
    /// The colours of the rows that have been painted, by where they begin.
    colours: HashMap<u64, Vec<Span>>,
    found: Option<Finding>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Going {
    at: u64,
    /// How many lines above it stay in sight.
    above: f32,
}

impl View {
    /// The view of a file that was left with the row at `top` on top.
    pub fn new(top: u64) -> Self {
        View {
            going: Some(Going {
                at: top,
                above: 0.0,
            }),
            ..Self::default()
        }
    }

    pub fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    pub fn encoding(&self) -> Option<Encoding> {
        self.window.as_ref().map(|w| w.encoding)
    }

    /// The row on top, to come back to.
    pub fn top(&self) -> u64 {
        self.going.map_or(self.top.row, |g| g.at)
    }

    /// The window has room for this many lines and columns. Returns whether that's new.
    pub fn resize(&mut self, height: f32, columns: u32) -> bool {
        let new = (height, columns) != (self.height, self.columns);
        if columns != self.columns && self.going.is_none() {
            // The same letter stays on top, whichever line it's in now.
            self.going = Some(Going {
                at: self.place_on_top(),
                above: self.top.off.min(0.0),
            });
        }
        (self.height, self.columns) = (height, columns);
        if self.going.is_none() {
            self.stay_inside();
        }
        new
    }

    /// The first letter of the line on top.
    fn place_on_top(&self) -> u64 {
        let top = self.top;
        let line = self.lines().iter().find(|l| l.row.start == top.row);
        line.map_or(top.row, |l| {
            self.place(l, self.part(l, top.line).0 as usize)
        })
    }

    fn lines(&self) -> &[Line] {
        self.window.as_ref().map_or(&[], |w| &w.lines)
    }

    /// Where the `n`th line on the screen of this row begins and ends in its shown text.
    fn part(&self, line: &Line, n: u32) -> (u32, u32) {
        let n = n as usize;
        let from = n
            .checked_sub(1)
            .map_or(0, |n| line.breaks.get(n).copied().unwrap_or(0));
        let to = line.breaks.get(n).copied();
        (from, to.unwrap_or(line.shown.text.len() as u32))
    }

    /// The place in the file of what's drawn at byte `at` of a row's shown text.
    fn place(&self, line: &Line, at: usize) -> u64 {
        let encoding = self.encoding().unwrap_or(Encoding::Utf8);
        line.row.start + place_of(encoding, &line.bytes, at) as u64
    }

    /// These rows have come, or there's trouble. Returns whether anything on the screen changed.
    pub fn take(&mut self, got: Result<Window, Trouble>) -> bool {
        let window = match got {
            Ok(window) => window,
            // What's on the screen stays there, unless it's from another file by now.
            Err(trouble) => {
                let new = self.trouble != Some(trouble);
                self.trouble = Some(trouble);
                if matches!(trouble, Trouble::Gone | Trouble::NotText(_)) {
                    (self.window, self.selection) = (None, None);
                }
                return new;
            }
        };
        self.trouble = None;
        if self
            .window
            .as_ref()
            .is_some_and(|w| w.edition != window.edition || w.encoding != window.encoding)
        {
            self.selection = None;
            self.colours.clear();
        }
        // A line that was only begun when it was painted may go on now.
        let grown_from = self
            .window
            .as_ref()
            .map(|w| w.len)
            .filter(|len| *len < window.len);
        let kept = |row: &Row| grown_from.is_none_or(|len| row.end < len);
        let here: HashMap<u64, bool> = window
            .lines
            .iter()
            .map(|l| (l.row.start, kept(&l.row)))
            .collect();
        self.colours
            .retain(|at, _| here.get(at).copied().unwrap_or(false));
        self.window = Some(window);
        self.arrive();
        true
    }

    /// Go to where somebody wanted to go, if its rows are here.
    fn arrive(&mut self) {
        let Some(window) = &self.window else { return };
        if let Some(going) = self.going {
            // The place may be past the end, or before the text begins.
            let last = window.len.saturating_sub(1).max(window.first);
            let at = going.at.clamp(window.first, last);
            let here = window
                .lines
                .iter()
                .find(|l| (l.row.start..l.row.end).contains(&at));
            if let Some(line) = here {
                let drawn =
                    drawn_at(window.encoding, &line.bytes, (at - line.row.start) as usize) as u32;
                let n = line.breaks.partition_point(|b| *b <= drawn) as u32;
                self.top = Top {
                    row: line.row.start,
                    line: n,
                    off: 0.0,
                };
                self.going = None;
                self.scroll_by(-going.above);
            } else if window.lines.is_empty() {
                self.going = None;
            }
        }
        self.stay_inside();
    }

    /// Where the line on top is among all those loaded, counted in lines on the screen.
    fn position(&self) -> f32 {
        let mut above = 0;
        for line in self.lines() {
            if line.row.start == self.top.row {
                return above as f32
                    + self.top.line.min(line.breaks.len() as u32) as f32
                    + self.top.off;
            }
            above += line.tall();
        }
        0.0
    }

    fn set_position(&mut self, position: f32) {
        let whole = position.max(0.0).floor();
        let mut left = whole as usize;
        for line in self.lines() {
            if left < line.tall() {
                let off = position.max(0.0) - whole;
                self.top = Top {
                    row: line.row.start,
                    line: left as u32,
                    off,
                };
                return;
            }
            left -= line.tall();
        }
        if let Some(line) = self.lines().last() {
            self.top = Top {
                row: line.row.start,
                line: line.breaks.len() as u32,
                off: 0.0,
            };
        }
    }

    /// How many lines on the screen all the rows that are loaded take.
    fn tall(&self) -> usize {
        self.lines().iter().map(Line::tall).sum()
    }

    fn begins(&self) -> bool {
        let first = self.lines().first();
        self.window
            .as_ref()
            .zip(first)
            .is_none_or(|(w, l)| l.row.start <= w.first)
    }

    fn ends(&self) -> bool {
        let last = self.lines().last();
        self.window
            .as_ref()
            .zip(last)
            .is_none_or(|(w, l)| l.row.end >= w.len)
    }

    /// The end of the file stays at the bottom, and its beginning on top.
    fn stay_inside(&mut self) {
        // As far as what's loaded goes: the rest comes soon.
        let most = (self.tall() as f32 - self.height).max(0.0);
        self.set_position(self.position().clamp(0.0, most));
    }

    /// Up or down by this many lines. Returns whether anything moved.
    pub fn scroll(&mut self, lines: f32) -> bool {
        let before = self.top;
        if let Some(going) = &mut self.going {
            going.above -= lines;
            return false;
        }
        self.scroll_by(lines);
        self.top != before
    }

    /// [`scroll`](Self::scroll), and how many of the lines were too many, because the file's beginning or end is there. 0 where its rows only haven't come yet,
    /// and for a text that's wholly on the screen: that has nowhere to go.
    pub fn scroll_and_rest(&mut self, lines: f32) -> f32 {
        if self.going.is_some() {
            self.scroll(lines);
            return 0.0;
        }
        let before = self.position();
        self.scroll(lines);
        let rest = lines - (self.position() - before);
        let at_an_end = if lines < 0.0 {
            self.begins()
        } else {
            self.ends()
        };
        match at_an_end && self.tall() as f32 > self.height && rest.abs() > 0.001 {
            true => rest,
            false => 0.0,
        }
    }

    fn scroll_by(&mut self, lines: f32) {
        self.set_position(self.position() + lines);
        self.stay_inside();
    }

    /// Nearly a whole screen up or down. Two lines stay, so that somebody finds where they were.
    pub fn page(&mut self, down: bool) -> bool {
        let lines = (self.height.floor() - 2.0).max(1.0);
        self.scroll(if down { lines } else { -lines })
    }

    /// To a place in the file, with this many lines above it. Returns whether it's on the screen now. If not, its rows have to come first.
    pub fn go(&mut self, at: u64, above: f32) -> bool {
        self.going = Some(Going { at, above });
        self.arrive();
        self.going.is_none()
    }

    /// Where the scroll bar was dragged to, as a part of it.
    pub fn go_to_part(&mut self, part: f64) -> bool {
        let Some(window) = &self.window else {
            return false;
        };
        let part = part.clamp(0.0, 1.0);
        if self.begins() && self.ends() {
            self.going = None;
            self.set_position((part * self.tall() as f64) as f32);
            self.stay_inside();
            return true;
        }
        let long = (window.len - window.first) as f64;
        let at = window.first + (part * long) as u64;
        // At the very end, all of the last screen.
        let above = if part >= 1.0 { self.height - 1.0 } else { 0.0 };
        self.go(at, above)
    }

    /// Show all of a place that somebody looks for, unless it's in sight already.
    pub fn reveal(&mut self, at: u64) -> bool {
        let top = self.position();
        let mut above = 0;
        for line in self.lines() {
            if (line.row.start..line.row.end.max(line.row.start + 1)).contains(&at) {
                let encoding = self.encoding().unwrap_or(Encoding::Utf8);
                let drawn = drawn_at(encoding, &line.bytes, (at - line.row.start) as usize) as u32;
                let here = (above + line.breaks.partition_point(|b| *b <= drawn)) as f32;
                if here >= top && here + 1.0 <= top + self.height {
                    return true;
                }
            }
            above += line.tall();
        }
        self.go(at, (self.height / 3.0).floor())
    }

    /// The rows that are needed next, if what's loaded gets short. `force`: ask in any case, since the file or its encoding may be another.
    pub fn wants(&self, force: bool) -> Option<Look> {
        // A file that can't be read isn't asked for over and over.
        if self.height <= 0.0 || self.trouble.is_some() && !force {
            return None;
        }
        let screen = self.height.ceil() as usize + 1;
        let look = |at| Look {
            at,
            above: screen * 3,
            below: screen * 4,
            columns: self.columns,
        };
        if let Some(going) = self.going {
            return Some(look(going.at));
        }
        let wrapped = self.window.as_ref().map(|w| w.look.columns);
        if force || wrapped != Some(self.columns) {
            return Some(look(self.top.row));
        }
        let (above, screen) = (self.position(), screen as f32);
        let below = self.tall() as f32 - above - self.height;
        let short = above < screen && !self.begins() || below < screen && !self.ends();
        // What's loaded can't be asked for again and again when it has all there is.
        let look = look(self.top.row);
        (short && self.window.as_ref().is_some_and(|w| w.look != look)).then_some(look)
    }

    /// The rows on the screen and near it that have no colours yet, as places in the file.
    pub fn unpainted(&self) -> Option<(u64, u64)> {
        let (top, height) = (self.position(), self.height);
        let mut above = 0.0;
        let mut range: Option<(u64, u64)> = None;
        for line in self.lines() {
            let tall = line.tall() as f32;
            let near = above + tall > top - height && above < top + 2.0 * height;
            if near && !self.colours.contains_key(&line.row.start) {
                let from = range.map_or(line.row.start, |r| r.0);
                range = Some((from, line.row.end.max(line.row.start + 1)));
            }
            above += tall;
        }
        range
    }

    /// These rows have their colours now. Returns whether one of them is loaded.
    pub fn paint(&mut self, painted: Vec<Painted>) -> bool {
        let any = !painted.is_empty();
        self.colours.extend(painted);
        any
    }

    /// What somebody looks for, to be shown wherever it is.
    pub fn show_found(&mut self, found: Option<Finding>) {
        self.found = found;
    }

    /// The theme is another one.
    pub fn wash(&mut self) {
        self.colours.clear();
    }

    /// Somebody has clicked at byte `at` of a drawn line's text: once, twice for a word, or three times for the line. `extend`: with Shift.
    pub fn press(&mut self, drawn: &Drawn, at: usize, clicks: u32, extend: bool) {
        let Some(line) = self.line_of(drawn).cloned() else {
            return;
        };
        let by = match clicks {
            0 | 1 => By::Letter,
            2 => By::Word,
            _ => By::Line,
        };
        if extend && self.selection.is_some() {
            return self.drag(drawn, at);
        }
        self.by = by;
        let (from, to) = self.around(&line, drawn.from as usize + at);
        self.selection = Some(Selection {
            from,
            to,
            head: (from, to),
        });
    }

    /// The mouse is over byte `at` of this line now, with its button still down.
    pub fn drag(&mut self, drawn: &Drawn, at: usize) {
        let Some(line) = self.line_of(drawn).cloned() else {
            return;
        };
        let head = self.around(&line, drawn.from as usize + at);
        if let Some(selection) = &mut self.selection {
            selection.head = head;
        }
    }

    fn line_of(&self, drawn: &Drawn) -> Option<&Line> {
        self.lines().iter().find(|l| l.row.start == drawn.row)
    }

    /// The letter, word or line at byte `at` of a row's shown text.
    fn around(&self, line: &Line, at: usize) -> (u64, u64) {
        let place = self.place(line, at);
        match self.by {
            By::Letter => (place, place),
            By::Word => {
                let encoding = self.encoding().unwrap_or(Encoding::Utf8);
                let inside = (place - line.row.start) as usize;
                let (from, to) = word_at(encoding, &line.bytes, inside);
                (line.row.start + from as u64, line.row.start + to as u64)
            }
            By::Line => (line.row.start, line.row.end),
        }
    }

    pub fn select_all(&mut self) {
        if let Some(window) = &self.window {
            let (from, to) = (window.first, window.len);
            self.selection = Some(Selection {
                from,
                to,
                head: (from, to),
            });
        }
    }

    pub fn select(&mut self, from: u64, to: u64) {
        self.by = By::Letter;
        self.selection = Some(Selection {
            from,
            to: from,
            head: (to, to),
        });
    }

    /// Returns whether anything was selected.
    pub fn deselect(&mut self) -> bool {
        self.selection
            .take()
            .is_some_and(|s| s.range().0 < s.range().1)
    }

    /// What's selected, as places in the file. `None`: nothing, or not a single letter.
    pub fn selected(&self) -> Option<(u64, u64)> {
        let range = self.selection?.range();
        (range.0 < range.1).then_some(range)
    }

    /// How many digits the line numbers have.
    pub fn digits(&self) -> u32 {
        let Some(window) = &self.window else {
            return 2;
        };
        let most = window.lines.iter().filter_map(|l| l.number).max();
        let last = window.total.or(most.map(|n| n + 1)).unwrap_or(1);
        (last.max(1).ilog10() + 1).max(2)
    }

    /// The lines on the screen, and one more for the one that's scrolled in partly.
    pub fn frame(&self) -> Frame {
        let Some(window) = &self.window else {
            return Frame::default();
        };
        let position = self.position();
        let first = position.floor() as usize;
        // Less than a thousandth of a line is only rounding.
        let count = (self.height + position.fract() - 0.001).ceil() as usize;
        let lines = self.drawn(first..first + count, true);
        Frame {
            off: position.fract(),
            thumb: self.thumb(&lines),
            digits: self.digits(),
            widest: match self.columns {
                0 => {
                    let all = window.lines.iter().map(|l| l.shown.text.chars().count());
                    all.max().unwrap_or(0) as u32
                }
                _ => 0,
            },
            lines,
        }
    }

    /// The lines on the screen, and up to `most` of those that are loaded before and after them. And how many come before. For a screen reader,
    /// which goes on past the edge: nothing is read for it.
    pub fn lines_around(&self, most: usize) -> (Vec<Drawn>, usize) {
        let position = self.position();
        let first = position.floor() as usize;
        let count = (self.height + position.fract() - 0.001).ceil() as usize;
        let from = first.saturating_sub(most);
        (self.drawn(from..first + count + most, false), first - from)
    }

    /// These of the loaded lines, counted from the first one.
    fn drawn(&self, range: std::ops::Range<usize>, finds: bool) -> Vec<Drawn> {
        let Some(window) = &self.window else {
            return Vec::new();
        };
        let selected = self.selected();
        let mut lines = Vec::with_capacity(range.len());
        let mut above = 0;
        for line in &window.lines {
            let tall = line.tall();
            if above >= range.end {
                break;
            }
            let here = range.start.saturating_sub(above)..tall.min(range.end - above);
            let found = match finds && !here.is_empty() {
                true => self.found_in(line),
                false => Vec::new(),
            };
            lines.extend(here.map(|n| self.draw(line, n as u32, selected, &found)));
            above += tall;
        }
        lines
    }

    /// `found`: what somebody looks for in this row, where it's drawn.
    fn draw(
        &self,
        line: &Line,
        n: u32,
        selected: Option<(u64, u64)>,
        found: &[(u32, u32)],
    ) -> Drawn {
        let encoding = self.encoding().unwrap_or(Encoding::Utf8);
        let (from, to) = self.part(line, n);
        let row = line.row;
        let inside =
            |a: u32, b: u32| (a < to && b > from).then(|| (a.max(from) - from, b.min(to) - from));
        let drawn = |place: u64| {
            let place = place.clamp(row.start, row.text_end) - row.start;
            drawn_at(encoding, &line.bytes, place as usize) as u32
        };
        let here = selected.filter(|(a, b)| *a < row.end.max(row.start + 1) && *b > row.start);
        let last = n as usize == line.breaks.len();
        Drawn {
            text: line.shown.text[from as usize..to as usize].to_string(),
            number: line.number.filter(|_| n == 0).map(|n| n + 1),
            selected: here.and_then(|(a, b)| inside(drawn(a), drawn(b))),
            selected_past: last
                && here.is_some_and(|(a, b)| {
                    a <= row.text_end && b >= row.end && row.end > row.text_end
                }),
            marks: line
                .shown
                .marks
                .iter()
                .filter_map(|(a, b, s)| inside(*a, *b).map(|(a, b)| (a, b, *s)))
                .collect(),
            spans: self.spans(line, from, to),
            found: {
                let begins = found.partition_point(|f| f.1 <= from);
                let here = found[begins..].iter().take_while(|f| f.0 < to);
                here.filter_map(|&(a, b)| inside(a, b)).collect()
            },
            row: row.start,
            from,
        }
    }

    /// What somebody looks for in this row, where it's drawn, from left to right.
    fn found_in(&self, line: &Line) -> Vec<(u32, u32)> {
        let Some(found) = self.found.as_ref().map(find::lock) else {
            return Vec::new();
        };
        let (start, end) = (line.row.start, line.row.text_end);
        let here = found.between(start, end);
        let places: Vec<usize> = here
            .flat_map(|(a, b)| [a, b])
            .map(|p| (p.clamp(start, end) - start) as usize)
            .collect();
        drop(found);
        if places.is_empty() {
            return Vec::new();
        }
        let encoding = self.encoding().unwrap_or(Encoding::Utf8);
        let drawn = drawn_at_each(encoding, &line.bytes, &places);
        drawn.chunks_exact(2).map(|p| (p[0], p[1])).collect()
    }

    fn spans(&self, line: &Line, from: u32, to: u32) -> Vec<Span> {
        let all = self.colours.get(&line.row.start).into_iter().flatten();
        let inside =
            all.filter(|s| s.from < to && s.to > from && s.to as usize <= line.shown.text.len());
        let cut = |s: &Span| Span {
            from: s.from.max(from) - from,
            to: s.to.min(to) - from,
            ..*s
        };
        inside.map(cut).collect()
    }

    /// By lines if all of them are loaded, and by places in the file otherwise.
    fn thumb(&self, drawn: &[Drawn]) -> (f64, f64) {
        let Some(window) = &self.window else {
            return (0.0, 1.0);
        };
        if self.begins() && self.ends() {
            let all = (self.tall() as f64).max(f64::from(self.height)).max(1.0);
            return (
                f64::from(self.position()) / all,
                f64::from(self.height) / all,
            );
        }
        let long = (window.len - window.first).max(1) as f64;
        let of = |at: u64| (at - window.first) as f64 / long;
        let end = drawn
            .last()
            .and_then(|d| self.line_of(d))
            .map_or(window.len, |l| l.row.end);
        let from = of(self.place_on_top().max(window.first));
        // At the end of the file the thumb is at the end of the bar.
        let size = (of(end) - from).max(1e-9);
        (from.min(1.0 - size), size)
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
