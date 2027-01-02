//! What a screen reader has of a Markdown page: its headings, its links, the names of its pictures, and the lines as they're wrapped.

use std::rc::Rc;

use blaze_hud::text_lines::letters_of;

use super::super::access::{self, area, with_more, Line, Part, Read, What, LONG};
use super::super::fonts::Opened;
use super::lay::{Laid, Look};
use super::sheet::{Letters, Piece, Shape, PICTURE};
use super::ways::is_arrows;
use super::{Markdown, Spot};

/// The line with the dot, the number or the box in front of a piece isn't in its text.
const MARKER: u32 = u32::MAX;

impl Markdown {
    /// The page in the window and what's around it, and where the reader is: at what's selected, or at the first line.
    pub fn spoken(&mut self, font: &mut Opened) -> Option<Read> {
        let look = self.look?;
        let (at, off, view) = (self.roll.at, self.roll.off, look.page.height());
        let seen = self.with(font, |_, set, _| set.in_sight(at, off, view))?;
        let (first, last) = (seen.first()?.0, seen.last()?.0);
        let pieces = &self.sheet.pieces;
        let read = with_more(first..last + 1, pieces.len(), |n| pieces[n].text.len());
        let around = (read.start..first).chain(last + 1..read.end);
        let around: Vec<(usize, Rc<Laid>)> =
            self.with(font, |_, set, _| around.map(|n| (n, set.lay(n))).collect())?;
        let seen = seen.into_iter().map(|(n, y, laid)| (n, Some(y), laid));
        let mut all: Vec<_> = around
            .into_iter()
            .map(|(n, laid)| (n, None, laid))
            .collect();
        all.extend(seen);
        all.sort_by_key(|p| p.0);
        let parts: Vec<Part> = (all.iter())
            .map(|(n, y, laid)| self.part(*n, *y, laid, &look))
            .filter(|p| !p.lines.is_empty())
            .collect();
        let (from, to) = (self.is_at())
            .or(self.selected())
            .unwrap_or((self.top, self.top));
        let chosen = spot_in(&parts, from).zip(spot_in(&parts, to));
        Some((parts, chosen))
    }

    /// `y`: where its top is in the window, if it is.
    fn part(&self, n: usize, y: Option<f32>, laid: &Laid, look: &Look) -> Part {
        let piece = &self.sheet.pieces[n];
        let goes_on = (self.sheet.pieces.get(n + 1)).is_some_and(|next| next.goes_on);
        let waits = |picture: u32| self.pictures.waiting(picture as usize).is_some();
        let shape = match piece.shape {
            Shape::Heading(level) => access::Shape::Heading(level),
            _ => access::Shape::Words,
        };
        let mut lines = Vec::new();
        if piece.shape == Shape::Rule {
            return Part { shape, lines };
        }
        let left = (look.page.left() + look.left).round();
        let place = |x: f32, y_in: f32| y.map(|y| (left + x, look.page.top() + y + y_in));
        if let Some(ways) = &laid.ways {
            let from = place(0.0, 0.0).map(|(x, y)| egui::pos2(x, y));
            lines = self.spoken_ways(n, ways, from);
            return Part { shape, lines };
        }
        if !piece.marker.is_empty() {
            let inset = look.inset(piece);
            let wide = look.size.min(inset);
            let first = laid
                .cells
                .first()
                .and_then(|c| Some((c.y, c.flow.rows.first()?)));
            let at =
                first.and_then(|(y, row)| Some((place(inset - wide, y + row.top)?, row.height)));
            let text = format!("{} ", piece.marker);
            // Somewhere near is enough for a number.
            let count = letters_of(&text).len();
            let each = wide / count as f32;
            let places = (0..count).map(|n| (n as f32 * each, each)).collect();
            lines.push(Line {
                key: (n as u64, MARKER),
                text,
                places: at.is_some().then_some(places),
                area: at.map(|((x, top), high)| area(x, top, wide, high)),
                ..Line::default()
            });
        }
        for (c, cell) in laid.cells.iter().enumerate() {
            let last_cell = c + 1 == laid.cells.len();
            for (r, row) in cell.flow.rows.iter().enumerate() {
                let next = cell.flow.rows.get(r + 1).map(|r| r.from);
                // With the break after it, or the tab between two cells.
                let to = next.unwrap_or(row.to + u32::from(!last_cell));
                let ends = next.is_none() && last_cell && !goes_on;
                let some = segments(piece, row.from, to, &waits);
                let count = some.len();
                for (s, (from, to, what)) in some.into_iter().enumerate() {
                    let text = piece.text.get(from as usize..to as usize).unwrap_or("");
                    let letters = letters_of(text);
                    let place = place(cell.x, cell.y + row.top);
                    let places = place.and_then(|_| row.line.places_of(from, &letters));
                    let (begin, end) = match places.as_deref() {
                        Some([first, .., last]) => (first.0, last.0 + last.1),
                        Some([one]) => (one.0, one.0 + one.1),
                        _ => (0.0, row.line.width),
                    };
                    let moved = |places: Vec<(f32, f32)>| {
                        places.iter().map(|(x, wide)| (x - begin, *wide)).collect()
                    };
                    lines.push(Line {
                        key: (n as u64, from),
                        text: text.into(),
                        ends: ends && s + 1 == count,
                        beside: s > 0 || r == 0 && !lines.is_empty(),
                        area: place.map(|(x, top)| area(x + begin, top, end - begin, row.height)),
                        places: places.filter(|p| p.len() <= LONG).map(moved),
                        what,
                    });
                }
            }
        }
        Part { shape, lines }
    }

    /// The letter of the page that a reader means.
    pub fn letter_of(&self, ((piece, from), byte): access::Spot) -> Option<Spot> {
        let piece = usize::try_from(piece).ok()?;
        let long = self.sheet.pieces.get(piece)?.text.len() as u32;
        let byte = match from {
            MARKER => 0,
            _ if is_arrows(from) => 0,
            _ => (from + byte).min(long),
        };
        Some((piece, byte))
    }

    /// A reader scrolls so that this is in the window.
    pub fn bring(&mut self, font: &mut Opened, spot: access::Spot) {
        if let Some(spot) = self.letter_of(spot) {
            self.show(font, spot, false);
        }
    }

    pub fn choose(&mut self, from: access::Spot, to: access::Spot) {
        let Some((from, to)) = self.letter_of(from).zip(self.letter_of(to)) else {
            return;
        };
        let chosen = (from.min(to), from.max(to));
        (self.pivot, self.clicks) = ((from, from), 1);
        self.chosen = Some(chosen);
        self.dirty = true;
    }

    pub fn link(&self, number: u32) -> Option<String> {
        self.sheet.links.get(number as usize).cloned()
    }
}

/// A row's links and pictures, and the words between them. At least one, which may be empty.
fn segments(
    piece: &Piece,
    from: u32,
    to: u32,
    waits: &dyn Fn(u32) -> bool,
) -> Vec<(u32, u32, What)> {
    let what = |l: &Letters| match (l.link, l.picture) {
        (_, Some(picture)) if waits(picture) => Some(What::Waits(picture)),
        (Some(link), _) => Some(What::Link(link)),
        (_, Some(_)) => Some(What::Picture),
        _ => None,
    };
    let (mut all, mut at): (Vec<(u32, u32, What)>, u32) = (Vec::new(), from);
    for l in piece.letters_in(from, to) {
        let Some(what) = what(l) else { continue };
        let (mut a, b) = (l.from.max(from), l.to.min(to));
        if at < a {
            all.push((at, a, What::Words));
        }
        at = b;
        // The sign that stands for a picture, and the space after it, aren't its name.
        let sign = PICTURE.len_utf8() as u32 + 1;
        if l.picture.is_some() && l.from >= from {
            a = (a + sign).min(b);
        }
        match all.last_mut() {
            Some(last) if last.2 == what && last.1 == a && what != What::Picture => last.1 = b,
            _ => all.push((a, b, what)),
        }
    }
    if at < to || all.is_empty() {
        all.push((at, to, What::Words));
    }
    all
}

/// The line that has this letter of a piece.
fn spot_in(parts: &[Part], (piece, byte): Spot) -> Option<access::Spot> {
    let lines = parts.iter().flat_map(|p| &p.lines);
    let has_text = |key: u32| key != MARKER && !is_arrows(key);
    let of_piece = lines.filter(|l| l.key.0 == piece as u64 && has_text(l.key.1));
    let line = of_piece.take_while(|l| l.key.1 <= byte).last()?;
    Some((line.key, (byte - line.key.1).min(line.text.len() as u32)))
}

#[cfg(test)]
mod tests {
    use super::super::tests::bench;
    use super::*;

    const TEXT: &str = "# The Title\n\nRead [the **whole** plan](plan.md) first, and look at ![a tree](tree.png).\n\n\
        1. one\n2. two\n\n| a | b |\n|---|--:|\n| left | right |\n\n```\nlet a = 1;\n\nlet b = 2;\n```\n\n---\n\n## The End";

    fn words(parts: &[Part]) -> String {
        let mut all = String::new();
        for line in parts.iter().flat_map(|p| &p.lines) {
            all.push_str(&line.text);
            all.push_str(if line.ends { "\n" } else { "" });
        }
        all
    }

    #[test]
    fn a_reader_has_all_that_somebody_sees() {
        let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
            return;
        };
        let (parts, chosen) = b.page.spoken(&mut b.font).unwrap();
        let want = "The Title\nRead the whole plan first, and look at a tree.\n1. one\n2. two\n\
            a\tb\nleft\tright\nlet a = 1;\n\nlet b = 2;\nThe End\n";
        assert_eq!(words(&parts), want);
        let shapes: Vec<_> = (parts.iter().map(|p| p.shape))
            .filter(|s| *s != access::Shape::Words)
            .collect();
        let heading = access::Shape::Heading;
        assert_eq!(shapes, [heading(1), heading(2)]);
        let of = |what: What| {
            let lines = parts.iter().flat_map(|p| &p.lines);
            let some = lines.filter(move |l| l.what == what);
            some.map(|l| l.text.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(of(What::Link(0)), ["the whole plan"]);
        assert_eq!(of(What::Picture), ["a tree"]);
        assert_eq!(chosen, Some((((0, 0), 0), ((0, 0), 0))));
        for line in parts.iter().flat_map(|p| &p.lines) {
            let places = line.places.as_ref().unwrap_or_else(|| panic!("{line:?}"));
            assert_eq!(places.len(), letters_of(&line.text).len());
            assert!(line.area.is_some());
        }
        // Each word is where somebody sees it.
        let link = parts[1].lines.iter().find(|l| l.what == What::Link(0));
        let (area, there) = (link.unwrap().area.unwrap(), b.at("whole"));
        assert!(area.contains(there), "{area:?}, {there:?}");
    }

    /// Asked to press a badge that isn't here, it opened the browser, where a click brings the badge first (Codex, 2027-01-01).
    #[test]
    fn a_reader_brings_a_picture_that_waits() {
        use super::super::pictures::State;
        let text = "![a tree](tree.png) and [![a badge](badge.png)](https://example.com)";
        let Some(mut b) = bench(text, 1600.0, 2400.0) else {
            return;
        };
        let read = |b: &mut super::super::tests::Bench| {
            let (parts, _) = b.page.spoken(&mut b.font).unwrap();
            let lines = parts.iter().flat_map(|p| &p.lines);
            let named = lines.filter(|l| l.what != What::Words);
            named.map(|l| (l.text.clone(), l.what)).collect::<Vec<_>>()
        };
        let here = [
            ("a tree".to_string(), What::Picture),
            ("a badge".to_string(), What::Link(0)),
        ];
        assert_eq!(read(&mut b), here);
        for file in &mut b.page.pictures.files {
            file.state = State::Waits;
        }
        let waits = [0, 1].map(What::Waits);
        assert_eq!(read(&mut b).iter().map(|l| l.1).collect::<Vec<_>>(), waits);
        b.page.dirty = false;
        b.page.fetch(1);
        assert!(b.page.dirty);
        assert_eq!(b.page.pictures.files[1].state, State::New);
        assert_eq!(read(&mut b)[1], here[1], "then it's the link");
        b.page.dirty = false;
        b.page.fetch(1);
        b.page.fetch(99);
        assert!(!b.page.dirty, "once is enough");
    }

    #[test]
    fn a_long_page_is_read_around_the_window() {
        let text: String = (0..3000).map(|n| format!("Paragraph {n}.\n\n")).collect();
        let Some(mut b) = bench(&text, 1600.0, 1200.0) else {
            return;
        };
        b.page.show(&mut b.font, (1500, 0), true);
        let (parts, chosen) = b.page.spoken(&mut b.font).unwrap();
        let keys: Vec<u64> = parts.iter().map(|p| p.lines[0].key.0).collect();
        let inside = parts.iter().filter(|p| p.lines[0].area.is_some()).count();
        assert!(keys.is_sorted() && keys.contains(&1400) && keys.contains(&1600));
        assert!(keys.len() < inside + 2 * access::MORE + 1 && inside > 5);
        assert_eq!(chosen.unwrap().0, ((1500, 0), 0));
        // It goes on to what's far below.
        b.page.bring(&mut b.font, ((1620, 0), 0));
        let (parts, _) = b.page.spoken(&mut b.font).unwrap();
        let there = parts.iter().find(|p| p.lines[0].key.0 == 1620);
        assert!(there.unwrap().lines[0].area.is_some());
    }

    #[test]
    fn a_reader_selects_words() {
        let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
            return;
        };
        let (parts, _) = b.page.spoken(&mut b.font).unwrap();
        let line = |words: &str| {
            let mut lines = parts.iter().flat_map(|p| &p.lines);
            lines.find(|l| l.text.starts_with(words)).unwrap().key
        };
        b.page.choose((line(" first"), 1), (line("two"), 3));
        let copied = b.page.copied().unwrap();
        assert_eq!(copied, "first, and look at a tree.\n1. one\n2. two");
        let (_, chosen) = b.page.spoken(&mut b.font).unwrap();
        assert_eq!(chosen, Some(((line(" first"), 1), (line("two"), 3))));
        b.page.choose((line("two"), 1), (line("two"), 1));
        assert_eq!(b.page.copied(), None);
    }
}
