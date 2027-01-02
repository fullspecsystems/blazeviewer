//! What stands at the end of a book's page (task #461): an arrow to each side, the chapter's name between them, a line with how far into the book it is, and the
//! number. The Mac's is `BookWays.swift`, with the same sizes.

use blaze_app_core::app_core_impl::book::{BACK, NEXT};
use blaze_app_core::text_file::markdown::Ways;
use blaze_hud::text_lines::{letters_of, Flow, Kind, Manner, Side, TextFont};
use blaze_ui::icon::Icon;
use egui::epaint::{CircleShape, RectShape, TessellationOptions, Tessellator};
use egui::{pos2, vec2, Color32, Pos2, Rect, Rounding, Stroke};

use super::super::access::{self, area, Line};
use super::lay::Look;
use super::paint::{Ink, Pen};
use super::{Click, Markdown};

/// In points: all of it, an arrow, and the room between that and the line.
const WIDE: f32 = 520.0;
const HIGH: f32 = 76.0;
const ARROW: f32 = 44.0;
const BESIDE: f32 = 18.0;
/// The arrows aren't in the page's text, so their lines have keys that no letter has.
const KEYS: [u32; 2] = [u32::MAX - 2, u32::MAX - 1];

/// What a page says about it, and the numbers of its links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ends {
    pub what: Ways,
    /// Back and on. `None`: that side leads nowhere, and its arrow is pale.
    pub links: [Option<u32>; 2],
}

impl Ends {
    pub fn of(what: &Ways, links: &mut Vec<String>) -> Ends {
        let mut link = |there: bool, to: &str| {
            there.then(|| {
                links.push(to.to_string());
                links.len() as u32 - 1
            })
        };
        Ends {
            links: [link(what.back, BACK), link(what.next, NEXT)],
            what: what.clone(),
        }
    }

    fn says(&self) -> String {
        let (part, parts) = (self.what.part, self.what.parts);
        match self.what.title.is_empty() {
            true => format!("Part {part} of {parts}"),
            false => format!("{}, part {part} of {parts}", self.what.title),
        }
    }
}

/// Where it all is, from the left edge of the words and the top of its piece.
#[derive(Clone, Debug)]
pub struct Placed {
    arrows: [Pos2; 2],
    radius: f32,
    line: Rect,
    title: Flow,
    /// How the title is set, for the name of another part while the mouse is on its piece.
    of: Manner,
    count: Flow,
    /// The tops of the two.
    tops: [f32; 2],
}

pub fn height(look: &Look) -> f32 {
    (HIGH * look.scale).round()
}

pub fn place(what: &Ways, look: &Look, font: &mut TextFont, top: f32) -> Placed {
    let px = |n: f32| (n * look.scale).round();
    let wide = px(WIDE).min(look.width);
    let left = ((look.width - wide) / 2.0).round();
    let (middle, radius) = (top + height(look) / 2.0, px(ARROW) / 2.0);
    let beside = 2.0 * radius + px(BESIDE);
    let line = Rect::from_min_max(
        pos2(left + beside, middle - px(2.0)),
        pos2(
            (left + wide - beside).max(left + beside + 1.0),
            middle + px(2.0),
        ),
    );
    let of = |size: f32, weight: u16| Manner {
        weight,
        even: false,
        px: px(size),
        line: px(size * 1.4),
        width: line.width(),
        side: Side::Middle,
        ligatures: true,
    };
    let part = what.part.to_string();
    let bold = Kind {
        from: 0,
        to: part.len() as u32,
        weight: 700,
        italic: false,
        even: false,
        px: px(12.5),
    };
    let count = format!("{part} of {}", what.parts);
    Placed {
        arrows: [left + radius, left + wide - radius].map(|x| pos2(x, middle)),
        radius,
        line,
        title: in_one_line(font, &what.title, of(14.0, 600)),
        of: of(14.0, 600),
        count: font.flow(&count, &[bold], &[], of(12.5, 400)),
        tops: [line.top() - px(27.0), line.bottom() + px(9.0)],
    }
}

/// Without what there's no room for.
fn in_one_line(font: &mut TextFont, words: &str, of: Manner) -> Flow {
    let flow = font.flow(words, &[], &[], of);
    let Some(mut to) = (flow.rows.len() > 1).then(|| flow.rows[0].to as usize) else {
        return flow;
    };
    loop {
        let short = format!("{}\u{2026}", words[..to].trim_end());
        let flow = font.flow(&short, &[], &[], of);
        to = words[..to].char_indices().next_back().map_or(0, |(n, _)| n);
        if flow.rows.len() < 2 || to == 0 {
            return flow;
        }
    }
}

/// What's drawn of the line: -1 for what somebody has been through, 0 for where they are, and 1 for what comes.
pub(crate) fn pieces(what: &Ways, line: Rect, scale: f32) -> Vec<(i8, Rect)> {
    let parts = what.parts.max(1);
    let at = what.part.clamp(1, parts) - 1;
    let across =
        |from: f32, to: f32| Rect::from_min_max(pos2(from, line.top()), pos2(to, line.bottom()));
    if parts <= Ways::PIECES {
        let gap = 4.0 * scale;
        let each = (line.width() - gap * (parts - 1) as f32) / parts as f32;
        let all = (0..parts).map(|n| {
            let x = line.left() + n as f32 * (each + gap);
            (n.cmp(&at) as i8, across(x, x + each))
        });
        return all.collect();
    }
    let (dot, room) = (10.0 * scale, 3.0 * scale);
    let x = line.left() + (line.width() - dot) * at as f32 / (parts - 1) as f32;
    let here = Rect::from_center_size(pos2(x + dot / 2.0, line.center().y), vec2(dot, dot));
    let all = [
        (-1, across(line.left(), x - room)),
        (1, across(x + dot + room, line.right())),
        (0, here),
    ];
    all.into_iter().filter(|(_, r)| r.width() > 0.0).collect()
}

/// Much higher than the line looks, in points.
const REACH: f32 = 24.0;

/// The part that a click on the line leads to, counted from 0. The gaps belong to it, so that no click falls between two pieces.
pub(crate) fn part_at(what: &Ways, line: Rect, scale: f32, at: Pos2) -> Option<usize> {
    let there = line.expand2(vec2(4.0, (REACH - 4.0) / 2.0) * scale);
    if what.parts < 2 || line.width() <= 0.0 || !there.contains(at) {
        return None;
    }
    let across = (at.x - line.left()) / line.width();
    let part = match what.parts <= Ways::PIECES {
        true => (across * what.parts as f32).floor(),
        false => (across * (what.parts - 1) as f32).round(),
    };
    Some((part.max(0.0) as usize).min(what.parts - 1))
}

/// Where the piece under the mouse is drawn, a little thicker. On one line with a dot it's a second and smaller one.
pub(crate) fn piece_under(what: &Ways, line: Rect, scale: f32, part: usize) -> Option<Rect> {
    if part + 1 == what.part {
        return None;
    }
    if what.parts <= Ways::PIECES {
        let piece = pieces(what, line, scale).get(part)?.1;
        return Some(piece.expand2(vec2(0.0, 2.0 * scale)));
    }
    let size = 8.0 * scale;
    let x = line.left() + (line.width() - size) * part as f32 / (what.parts - 1) as f32;
    let middle = pos2(x + size / 2.0, line.center().y);
    Some(Rect::from_center_size(middle, vec2(size, size)))
}

impl Placed {
    #[cfg(test)]
    pub fn middles(&self) -> [Pos2; 2] {
        self.arrows
    }

    /// Which arrow is there: 0 for back.
    pub fn arrow_at(&self, at: Pos2) -> Option<usize> {
        let near = |middle: &Pos2| middle.distance(at) <= self.radius;
        self.arrows.iter().position(near)
    }

    pub fn paint(
        &self,
        pen: &mut Pen,
        ends: &Ends,
        hover: Option<Click>,
        from: Pos2,
        look: &Look,
        ink: &Ink,
    ) {
        let from = from.to_vec2();
        let mut round = Tessellator::new(1.0, TessellationOptions::default(), [1, 1], Vec::new());
        for (n, place) in pieces(&ends.what, self.line, look.scale) {
            let colour = ink.pale(match n {
                0 => 1.0,
                1 => 0.16,
                _ => 0.45,
            });
            let place = place.translate(from);
            let corner = Rounding::same(place.height() / 2.0);
            round.tessellate_rect(&RectShape::filled(place, corner, colour), &mut pen.under);
        }
        let near = match hover {
            Some(Click::Part(part)) => Some(part),
            _ => None,
        };
        let under = near.and_then(|n| piece_under(&ends.what, self.line, look.scale, n));
        if let Some(place) = under.map(|r| r.translate(from)) {
            let corner = Rounding::same(place.height() / 2.0);
            let piece = RectShape::filled(place, corner, ink.pale(0.7));
            round.tessellate_rect(&piece, &mut pen.under);
        }
        let icons = [Icon::ChevronLeft, Icon::ChevronRight];
        for (n, (middle, icon)) in self.arrows.iter().zip(icons).enumerate() {
            let link = ends.links[n];
            let strong = if link.is_some() { 1.0 } else { 0.3 };
            let near = link.is_some_and(|l| hover == Some(Click::Link(l)));
            let hair = look.scale.max(1.0);
            let middle = *middle + from;
            let ring = CircleShape {
                center: middle,
                radius: self.radius - hair / 2.0,
                fill: if near {
                    ink.pale(0.1)
                } else {
                    Color32::TRANSPARENT
                },
                stroke: Stroke::new(hair, ink.pale(0.32 * strong)),
            };
            round.tessellate_circle(ring, &mut pen.under);
            let px = (14.0 * look.scale).round();
            // A chevron looks right a little toward where it points.
            let x = middle.x + if n == 0 { -look.scale } else { look.scale };
            pen.sign(
                icon,
                x - px / 2.0,
                middle.y + px / 2.0,
                px,
                ink.pale(0.9 * strong),
            );
        }
        // The name of the part that a click leads to, in the place of this one's.
        let other = near.map(|n| in_one_line(&mut pen.font.font, &ends.what.says(n), self.of));
        let title = other.as_ref().unwrap_or(&self.title);
        for ((flow, top), part) in [title, &self.count]
            .into_iter()
            .zip(self.tops)
            .zip([1.0, 0.6])
        {
            // The number of the part is as strong as the name.
            let strong = flow
                .rows
                .first()
                .map_or(0, |_| ends.what.part.to_string().len() as u32);
            for row in flow.rows.iter().take(1) {
                let colour = |at: u32| ink.pale(if at < strong { 1.0 } else { part });
                let x = self.line.left() + from.x;
                pen.letters(&row.line, x, top + from.y + row.top + row.baseline, &colour);
            }
        }
    }
}

impl Markdown {
    /// The arrow at this place of the page, or a piece of the line.
    pub(super) fn arrow_at(&mut self, font: &mut super::Opened, at: Pos2) -> Option<Click> {
        let ends = self.sheet.ends.as_ref()?;
        let links = ends.links;
        let look = self.look?;
        let last = self.sheet.pieces.len().checked_sub(1)?;
        let (first, off) = (self.roll.at, self.roll.off);
        let view = look.page.height();
        let (top, laid) = self.with(font, |_, set, _| {
            Some((set.top_of(last, (first, off), view)?, set.lay(last)))
        })??;
        let from = vec2(look.page.left() + look.left, top);
        let placed = laid.ways.as_ref()?;
        if let Some(arrow) = placed.arrow_at(at - from) {
            return links[arrow].map(Click::Link);
        }
        let what = &self.sheet.ends.as_ref()?.what;
        part_at(what, placed.line, look.scale, at - from).map(Click::Part)
    }

    /// Whether a click there turns to another part.
    pub(super) fn is_arrow(&self, click: Click) -> bool {
        let ends = self.sheet.ends.as_ref();
        match click {
            Click::Link(n) => ends.is_some_and(|e| e.links.contains(&Some(n))),
            Click::Part(_) => true,
            Click::Fetch(_) => false,
        }
    }

    /// What the arrow does, for a resting mouse and for a screen reader.
    pub(super) fn arrow_says(&self, link: u32) -> Option<&'static str> {
        let links = self.sheet.ends.as_ref()?.links;
        let which = links.iter().position(|l| *l == Some(link))?;
        Some(["Previous Part", "Next Part"][which])
    }

    /// For a screen reader: where somebody is, and the arrows that lead somewhere.
    pub(super) fn spoken_ways(&self, n: usize, placed: &Placed, from: Option<Pos2>) -> Vec<Line> {
        let Some(ends) = &self.sheet.ends else {
            return Vec::new();
        };
        let line = |key: u32, text: String, place: Rect, what: access::What| {
            let count = letters_of(&text).len();
            let each = place.width() / count.max(1) as f32;
            // Somewhere near is enough for these.
            let places = (0..count).map(|n| (n as f32 * each, each)).collect();
            Line {
                key: (n as u64, key),
                text,
                ends: true,
                beside: false,
                area: from.map(|from| {
                    area(
                        from.x + place.left(),
                        from.y + place.top(),
                        place.width(),
                        place.height(),
                    )
                }),
                places: from.map(|_| places),
                what,
            }
        };
        let middle = Rect::from_min_max(
            pos2(placed.line.left(), placed.tops[0]),
            pos2(placed.line.right(), placed.tops[1] + placed.count.height),
        );
        let mut all = vec![line(0, ends.says(), middle, access::What::Words)];
        for (which, link) in ends.links.iter().enumerate() {
            let Some(link) = link else { continue };
            let size = vec2(2.0 * placed.radius, 2.0 * placed.radius);
            let place = Rect::from_center_size(placed.arrows[which], size);
            let says = self.arrow_says(*link).unwrap_or_default().to_string();
            all.push(line(KEYS[which], says, place, access::What::Link(*link)));
        }
        all
    }
}

/// A line of a reader that isn't one of the page's text.
pub fn is_arrows(key: u32) -> bool {
    KEYS.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ways(part: usize, parts: usize) -> Ways {
        Ways {
            title: "The long way home".into(),
            part,
            parts,
            back: part > 1,
            next: part < parts,
            ..Ways::default()
        }
    }

    #[test]
    fn a_line_has_a_piece_for_each_part_or_a_dot() {
        let line = Rect::from_min_max(pos2(62.0, 36.0), pos2(458.0, 40.0));
        let of = |part, parts| pieces(&ways(part, parts), line, 1.0);
        let kinds = |all: &[(i8, Rect)]| all.iter().map(|p| p.0).collect::<Vec<_>>();
        let few = of(3, 6);
        assert_eq!(kinds(&few), [-1, -1, 0, 1, 1, 1]);
        assert_eq!(few[0].1.left(), line.left());
        assert!((few[5].1.right() - line.right()).abs() < 0.01);
        assert_eq!(of(30, 30).len(), 30);
        assert!(of(30, 30)[0].1.width() > 8.0);
        for (part, want) in [(1, &[1, 0][..]), (200, &[-1, 1, 0]), (400, &[-1, 0])] {
            let many = of(part, 400);
            assert_eq!(kinds(&many), want);
            let room = line.expand2(vec2(0.01, 4.0));
            assert!(many.iter().all(|(_, r)| room.contains_rect(*r)), "{many:?}");
        }
    }

    #[test]
    fn each_piece_leads_to_its_part() {
        let line = Rect::from_min_max(pos2(62.0, 36.0), pos2(458.0, 40.0));
        let at = |parts, x, y| part_at(&ways(3, parts), line, 1.0, pos2(x, y));
        for (parts, x, part) in [
            (12, 62.0, 0),
            (12, 194.5, 4),
            (12, 460.0, 11),
            (400, 60.0, 0),
            (400, 460.0, 399),
        ] {
            for y in [38.0, 28.0, 48.0] {
                assert_eq!(at(parts, x, y), Some(part), "{x} {y} of {parts}");
            }
            assert_eq!(at(parts, x, 20.0), None, "the name is above it");
        }
        assert_eq!(at(1, 200.0, 38.0), None);
        assert!(
            piece_under(&ways(3, 12), line, 1.0, 2).is_none(),
            "the one that's here"
        );
        for parts in [12, 400] {
            let last = piece_under(&ways(3, parts), line, 1.0, parts - 1).unwrap();
            assert!((last.right() - line.right()).abs() < 0.01 && last.height() == 8.0);
        }
    }

    #[test]
    fn a_long_name_is_cut() {
        let Some(mut font) = TextFont::open_for_pages("") else {
            return;
        };
        for wide in [900.0, 1600.0] {
            let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(wide, 1400.0));
            let look = Look::new(area, 2.0, 15.0, (1, true));
            let mut what = ways(2, 12);
            what.title = "And so it went on for a long time, ".repeat(9);
            let placed = place(&what, &look, &mut font, 30.0);
            assert_eq!(placed.title.rows.len(), 1);
            assert!(placed.title.width() <= placed.line.width());
            assert!(placed.arrows[0].x - placed.radius >= 0.0);
            assert!(placed.arrows[1].x + placed.radius <= look.width);
            assert_eq!(placed.arrow_at(placed.arrows[1]), Some(1));
            assert_eq!(placed.arrow_at(placed.line.center()), None);
        }
    }
}
