//! A text as screen readers have it (task #173): Narrator and NVDA on Windows, Orca on Linux. The page itself is only a picture to them,
//! so its words go into the same tree as the panels' ([`crate::access`]), as a document with a line for each one on the screen.
//!
//! With nothing selected, the first line in the window is where the reader is. So each Down or Page Down reads what has come up, as in a
//! program where a cursor moves.

use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use blaze_app_core::text_file::view::Drawn;
use blaze_hud::text_lines::{letters_of, words_of};
use egui::accesskit::{
    self, Action, ActionData, ActionRequest, NodeBuilder, NodeId, Role, TextDirection,
    TextPosition, TextSelection,
};
use egui::{pos2, Id, Rect};

/// While somebody scrolls, a reader gets the new lines only so often.
const PAUSE: Duration = Duration::from_millis(150);
/// A reader also gets what's before and after the window, so that it can read on: so many lines, and not more letters than this.
pub const MORE: usize = 120;
const MOST: usize = 16 << 10;
/// A longer line has no places for its letters.
pub const LONG: usize = 2000;

/// A line that stays the same one when the page moves: the row it belongs to and where in that it begins. On a Markdown page, a piece
/// and a byte of it.
pub type Key = (u64, u32);
/// A line and a byte of its text.
pub type Spot = (Key, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    #[default]
    Words,
    /// With its number.
    Link(u32),
    Picture,
    /// A picture that's in the cloud or on a server, with its number in the page. Somebody has to ask for it, also when it's in a link: a
    /// click does the same.
    Waits(u32),
}

/// What stands in one line, or the part of it that's a link or a picture's name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub key: Key,
    pub text: String,
    /// The line ends with it, and not only the room in the window.
    pub ends: bool,
    /// It goes on in the same line as the one before.
    pub beside: bool,
    /// In pixels of the window. `None`: it's further up or down.
    pub area: Option<Rect>,
    /// Where each letter begins and how wide it is, from `area`'s left edge on.
    pub places: Option<Vec<(f32, f32)>>,
    pub what: What,
}

/// What a part of the text is. Readers have commands to go from heading to heading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Words,
    /// From 1 to 6.
    Heading(u8),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub shape: Shape,
    pub lines: Vec<Line>,
}

/// What's on the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Of {
    /// The file's name.
    pub name: String,
    /// A number that it alone has, and another one for its source. For another one the reader begins anew.
    pub file: u64,
    /// A book is one document, and has many pages. The lines of each one are others, though they're counted the same. So a reader is told
    /// that it's somewhere else once the page is turned, and reads on from there. Otherwise nothing has changed for it (Armin, 2027-01-01).
    pub page: u64,
}

/// The text now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spoken {
    pub of: Of,
    pub page: Option<Rect>,
    pub parts: Vec<Part>,
    /// From and to, or the same place twice.
    pub chosen: Option<(Spot, Spot)>,
    /// The page that was here before this one, for a moment after it was turned ([`STAYS`]). Nothing can be asked of it any more.
    pub left: Option<Rc<Spoken>>,
}

/// What can be read, and where the reader is in it: from there to there if something is selected, and otherwise twice the same place.
pub type Read = (Vec<Part>, Option<(Spot, Spot)>);

/// What a reader wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// This line belongs on the screen.
    Show(Key),
    Select(Spot, Spot),
    Follow(u32),
    /// Bring this picture of the page here.
    Fetch(u32),
    /// The text belongs to the keys.
    Keys,
}

fn bounds(r: Rect, scale: f32) -> accesskit::Rect {
    let part = |x: f32| f64::from(x / scale);
    accesskit::Rect {
        x0: part(r.min.x),
        y0: part(r.min.y),
        x1: part(r.max.x),
        y1: part(r.max.y),
    }
}

impl Spoken {
    /// The document.
    pub fn id(&self) -> Id {
        Id::new("blaze_text").with((&self.of.name, self.of.file))
    }

    fn id_of(&self, line: &Line) -> Id {
        self.id_on_page("line", line.key)
    }

    fn id_on_page(&self, what: &str, key: Key) -> Id {
        self.id().with((self.of.page, what, key))
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.parts.iter().flat_map(|p| &p.lines)
    }

    /// Which letter of a line this is.
    fn position(&self, (key, byte): Spot) -> Option<TextPosition> {
        let line = self.lines().find(|l| l.key == key)?;
        let mut at = 0;
        let letters = letters_of(&line.text);
        let before = letters.iter().take_while(|l| {
            at += u32::from(**l);
            at <= byte
        });
        Some(TextPosition {
            character_index: before.count(),
            node: NodeId(self.id_of(line).value()),
        })
    }

    fn spot(&self, at: &TextPosition) -> Option<Spot> {
        let line = self.line(at.node)?;
        let letters = letters_of(&line.text);
        let before = letters.iter().take(at.character_index);
        let byte = before.map(|l| u32::from(*l)).sum();
        Some((line.key, byte))
    }

    fn line(&self, id: NodeId) -> Option<&Line> {
        let is = |of: Id| NodeId(of.value()) == id;
        self.lines()
            .find(|l| is(self.id_of(l)) || is(self.id_around(l)))
    }

    /// What a link's or a picture's words are in.
    fn id_around(&self, line: &Line) -> Id {
        self.id_of(line).with("around")
    }

    /// What's asked of the text. `None`: it's about something else.
    pub fn asked(&self, request: &ActionRequest) -> Option<Asked> {
        let of_all = request.target == NodeId(self.id().value());
        let line = self.line(request.target);
        match (request.action, &request.data) {
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(to))) if of_all => {
                Some(Asked::Select(self.spot(&to.anchor)?, self.spot(&to.focus)?))
            }
            (Action::Focus, _) if of_all || line.is_some() => Some(Asked::Keys),
            (Action::ScrollIntoView, _) => Some(Asked::Show(line?.key)),
            (Action::Default, _) => match line?.what {
                What::Link(link) => Some(Asked::Follow(link)),
                What::Waits(picture) => Some(Asked::Fetch(picture)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Add it to this frame's tree.
    pub fn add(&self, ctx: &egui::Context) {
        let scale = ctx.pixels_per_point();
        let all = self.id();
        let there = ctx.accesskit_node_builder(all, |b| {
            b.set_role(Role::Document);
            b.set_name(self.of.name.as_str());
            b.set_read_only();
            b.add_action(Action::Focus);
            b.add_action(Action::SetTextSelection);
            if let Some(page) = self.page {
                b.set_bounds(bounds(page, scale));
            }
            let chosen = self.chosen.and_then(|(from, to)| {
                Some(TextSelection {
                    anchor: self.position(from)?,
                    focus: self.position(to)?,
                })
            });
            if let Some(chosen) = chosen {
                b.set_text_selection(chosen);
            }
        });
        if there.is_none() {
            return; // no reader listens
        }
        ctx.with_accessibility_parent(all, || {
            if let Some(left) = &self.left {
                left.add_parts(ctx, scale);
            }
            self.add_parts(ctx, scale);
        });
    }

    fn add_parts(&self, ctx: &egui::Context, scale: f32) {
        for part in &self.parts {
            let Shape::Heading(level) = part.shape else {
                self.add_lines(ctx, part, scale);
                continue;
            };
            let Some(first) = part.lines.first() else {
                continue;
            };
            let id = self.id_on_page("heading", first.key);
            ctx.accesskit_node_builder(id, |b| {
                let words: Vec<&str> = part.lines.iter().map(|l| l.text.trim()).collect();
                b.set_role(Role::Heading);
                b.set_name(words.join(" "));
                b.set_role_description(format!("heading level {level}"));
                let areas = part.lines.iter().filter_map(|l| l.area);
                if let Some(area) = areas.reduce(Rect::union) {
                    b.set_bounds(bounds(self.seen(area), scale));
                }
            });
            ctx.with_accessibility_parent(id, || self.add_lines(ctx, part, scale));
        }
    }

    /// As it stays for a moment once the next page is there: nowhere on the screen.
    fn gone(&self) -> Spoken {
        let mut gone = Spoken {
            left: None,
            ..self.clone()
        };
        let lines = gone.parts.iter_mut().flat_map(|p| &mut p.lines);
        lines.for_each(|l| (l.area, l.places) = (None, None));
        gone
    }

    /// What of this is in the window. A reader draws a frame around it.
    fn seen(&self, area: Rect) -> Rect {
        let page = self.page.unwrap_or(Rect::EVERYTHING);
        Rect::from_min_max(page.clamp(area.min), page.clamp(area.max))
    }

    fn add_lines(&self, ctx: &egui::Context, part: &Part, scale: f32) {
        for (n, line) in part.lines.iter().enumerate() {
            let before = (n > 0 && line.beside).then(|| &part.lines[n - 1]);
            let after = part.lines.get(n + 1).filter(|l| l.beside);
            let id_of = |l: &Line| NodeId(self.id_of(l).value());
            let add = || {
                ctx.accesskit_node_builder(self.id_of(line), |b| {
                    write(b, line, line.area.map(|a| (a, self.seen(a))), scale);
                    if let Some(before) = before {
                        b.set_previous_on_line(id_of(before));
                    }
                    if let Some(after) = after {
                        b.set_next_on_line(id_of(after));
                    }
                });
            };
            if line.what == What::Words {
                add();
                continue;
            }
            let id = self.id_around(line);
            ctx.accesskit_node_builder(id, |b| {
                b.set_name(line.text.trim());
                match line.what {
                    What::Picture => b.set_role(Role::Image),
                    What::Waits(_) => {
                        // Its name looks like a link, too.
                        b.set_role(Role::Link);
                        b.set_default_action_verb(accesskit::DefaultActionVerb::Press);
                    }
                    What::Link(_) | What::Words => {
                        b.set_role(Role::Link);
                        b.set_default_action_verb(accesskit::DefaultActionVerb::Jump);
                    }
                }
                if let Some(area) = line.area {
                    b.set_bounds(bounds(self.seen(area), scale));
                }
            });
            ctx.with_accessibility_parent(id, add);
        }
    }
}

/// `area`: all of it, and what of that is in the window.
fn write(b: &mut NodeBuilder, line: &Line, area: Option<(Rect, Rect)>, scale: f32) {
    b.set_role(Role::InlineTextBox);
    let mut letters = letters_of(&line.text);
    let mut words = words_of(&line.text, &letters);
    let mut text = line.text.clone();
    let mut places = line.places.clone();
    if let Some((all, seen)) = area {
        b.set_bounds(bounds(seen, scale));
        for (x, wide) in places.iter_mut().flatten() {
            let inside = |x: f32| (all.left() + x).clamp(seen.left(), seen.right()) - seen.left();
            let (from, to) = (inside(*x), inside(*x + *wide));
            (*x, *wide) = (from, to - from);
        }
    }
    if line.ends {
        text.push('\n');
        letters.push(1);
        match words.last_mut() {
            Some(last) if *last < u8::MAX => *last += 1,
            _ => words.push(1),
        }
        if let Some(places) = &mut places {
            let end = places.last().map_or(0.0, |(x, wide)| x + wide);
            places.push((end, 0.0));
        }
    }
    if let Some(places) = places.filter(|p| p.len() == letters.len()) {
        b.set_text_direction(TextDirection::LeftToRight);
        b.set_character_positions(places.iter().map(|p| p.0 / scale).collect::<Vec<_>>());
        b.set_character_widths(places.iter().map(|p| p.1 / scale).collect::<Vec<_>>());
    }
    b.set_value(text);
    b.set_character_lengths(letters);
    b.set_word_lengths(words);
}

/// What's read along with what's on the screen: before it and after it up to [`MORE`] of `count`, as long as there aren't too many letters.
/// `long`: how many the n-th one has.
pub fn with_more(shown: Range<usize>, count: usize, long: impl Fn(usize) -> usize) -> Range<usize> {
    let fits = |all: &mut dyn Iterator<Item = usize>| {
        let mut sum = 0;
        let some = all.take(MORE).take_while(|n| {
            sum += long(*n);
            sum <= MOST
        });
        some.count()
    };
    let before = fits(&mut (0..shown.start).rev());
    let after = fits(&mut (shown.end..count));
    shown.start - before..shown.end + after
}

/// The lines of a plain text. `shown`: those on the screen, of which the first one is `off` already, from 0 to 1. `place`: where the n-th of
/// them is, and the places of its letters.
pub fn lines(
    all: &[Drawn],
    shown: Range<usize>,
    off: f32,
    mut place: impl FnMut(usize, &Drawn) -> (Rect, Option<Vec<(f32, f32)>>),
) -> Read {
    let key = |l: &Drawn| (l.row, l.from);
    let read = with_more(shown.clone(), all.len(), |n| all[n].text.len());
    let mut lines = Vec::with_capacity(read.len());
    for n in read.clone() {
        let drawn = &all[n];
        let at = shown.contains(&n).then(|| place(n - shown.start, drawn));
        let (area, places) = at.map_or((None, None), |(area, places)| (Some(area), places));
        lines.push(Line {
            key: key(drawn),
            text: drawn.text.clone(),
            ends: all.get(n + 1).is_none_or(|l| l.row != drawn.row),
            area,
            places,
            ..Line::default()
        });
    }
    let mut selected = (all[read].iter()).filter_map(|l| Some((key(l), l.selected?)));
    let first = selected.next();
    let last = selected.next_back().or(first);
    let chosen = match (first, last) {
        (Some((a, (from, _))), Some((b, (_, to)))) => Some(((a, from), (b, to))),
        // The first line that's there from its top on.
        _ => {
            let whole = usize::from(off > 0.02 && shown.len() > 1);
            let first = all[shown].get(whole);
            first.map(|l| ((key(l), 0), (key(l), 0)))
        }
    };
    let part = Part {
        lines,
        ..Part::default()
    };
    (vec![part], chosen)
}

/// What the reader has, and when it gets more.
#[derive(Default)]
pub struct Reader {
    now: Option<Rc<Spoken>>,
    on: bool,
    stale: bool,
    last: Option<Instant>,
    /// Where the reader has gone by itself, and what the first line in the window was then. It counts until somebody scrolls. `None`: the
    /// reader scrolls itself, and the line that comes then is meant.
    own: Option<(Spot, Option<Spot>)>,
    /// The page before this one, and when it was turned.
    left: Option<(Instant, Rc<Spoken>)>,
}

/// How long the lines of a book's last page are still there after it was turned. Narrator compares where it was with where it is now. If its
/// old place is gone, it reads one letter. If both are there, it reads the line (Armin, 2027-01-01).
const STAYS: Duration = Duration::from_secs(2);

impl Reader {
    pub fn now(&self) -> Option<&Rc<Spoken>> {
        self.now.as_ref()
    }

    /// The page has `changed`. Returns whether it's time to read it anew, or when that is.
    pub fn is_due(&mut self, changed: bool, now: Instant) -> Result<bool, Instant> {
        let over = self.left.as_ref().map(|(turned, _)| *turned + STAYS);
        self.stale |= changed || !self.on || over.is_some_and(|over| over <= now);
        self.on = true;
        if !self.stale {
            return over.map_or(Ok(false), Err);
        }
        match self.last.map(|last| last + PAUSE).filter(|at| now < *at) {
            Some(later) => Err(later),
            None => {
                (self.stale, self.last) = (false, Some(now));
                Ok(true)
            }
        }
    }

    /// This is the page now. Returns whether the reader has anything new.
    pub fn has(&mut self, mut spoken: Option<Spoken>) -> bool {
        if let Some(new) = &mut spoken {
            let first = new.chosen.filter(|(a, b)| a == b).map(|c| c.0);
            let other = self.now.as_ref().filter(|old| old.of != new.of);
            let own = self.own.take().filter(|_| other.is_none());
            if let Some(old) = other {
                let turned = old.id() == new.id();
                let now = self.last.filter(|_| turned);
                self.left = now.map(|now| (now, Rc::new(old.gone())));
            }
            let still = |turned: &Instant| self.last.is_some_and(|now| now < *turned + STAYS);
            self.left = self.left.take().filter(|(turned, _)| still(turned));
            new.left = self.left.as_ref().map(|(_, page)| Rc::clone(page));
            self.own = own.filter(|(at, then)| {
                let same = then.is_none_or(|then| Some(then) == first);
                first.is_some() && same && new.position(*at).is_some()
            });
            if let Some((at, then)) = &mut self.own {
                *then = first;
                new.chosen = Some((*at, *at));
            }
        } else {
            self.left = None;
        }
        if self.now.as_deref() == spoken.as_ref() {
            return false;
        }
        self.now = spoken.map(Rc::new);
        true
    }

    /// The reader goes there without selecting anything.
    pub fn goes(&mut self, to: Spot) {
        // Where something is selected, nobody knows the first line.
        let chosen = self.now.as_ref().and_then(|n| n.chosen);
        let first = chosen.filter(|(a, b)| a == b).map(|c| c.0);
        let first = self.own.map_or(first, |(_, then)| then);
        self.own = Some((to, first));
        self.stale = true;
    }

    /// The reader scrolls by itself, and stays where it is in the text.
    pub fn scrolls(&mut self) {
        let here = self.now.as_ref().and_then(|n| n.chosen).map(|c| c.1);
        self.own = here.map(|here| (here, None));
        self.stale = true;
    }

    /// What it has is of this file and side, and of this page. For a moment it can still be the last one.
    pub fn is_of(&self, of: &Of) -> bool {
        self.now.as_ref().is_some_and(|now| now.of == *of)
    }

    /// Nobody reads, or nothing is there. Returns whether there was something.
    pub fn stop(&mut self) -> bool {
        let last = self.last;
        let was = std::mem::take(self);
        self.last = last;
        was.now.is_some()
    }
}

/// From the left edge of a line to its end.
pub fn area(left: f32, top: f32, wide: f32, high: f32) -> Rect {
    Rect::from_min_max(pos2(left, top), pos2(left + wide.max(1.0), top + high))
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
