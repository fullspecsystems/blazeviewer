//! Where everything on the page of a text file is, in pixels of the window. Nothing in here draws or reads.

use blaze_app_core::text_file::view::Frame;
use blaze_hud::text_lines::{Line, Sizes};
use egui::{pos2, vec2, Pos2, Rect, Vec2};
use std::rc::Rc;

/// Around the text, in points.
const SPACE: Vec2 = vec2(28.0, 18.0);
/// The scroll bar: what can be clicked, and how wide it's drawn, at rest and under the mouse.
const BAR: f32 = 16.0;
const THUMB: (f32, f32) = (6.0, 8.0);
const SHORTEST: f32 = 32.0;

/// The letters' sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Pixels to the em.
    pub px: f32,
    pub width: f32,
    pub height: f32,
    /// From the top of a line.
    pub baseline: f32,
    pub underline: f32,
    /// The font has no bold and no italic letters, as on a DOS screen.
    pub plain: bool,
}

impl Cell {
    pub fn new(px: f32, sizes: Sizes) -> Self {
        let letters = sizes.ascent + sizes.descent;
        // Whole pixels, so that every line looks the same.
        let height = (letters * 1.3).round().max(1.0);
        Cell {
            px,
            width: sizes.advance.max(1.0),
            height,
            baseline: ((height - letters) / 2.0 + sizes.ascent).round(),
            underline: sizes.underline.round().max(1.0),
            plain: false,
        }
    }

    /// The letters of a DOS screen, for a text of `px` pixels to the em. Each of its pixels is a whole number of this one's, or its edges
    /// would be soft. Its lines are as high as the font, so that they join.
    pub fn dos(px: f32) -> Self {
        let pixel = (px * 1.25 / 16.0).round().max(1.0);
        Cell {
            px: 16.0 * pixel,
            width: 8.0 * pixel,
            height: 16.0 * pixel,
            baseline: 12.0 * pixel,
            underline: pixel,
            plain: true,
        }
    }
}

/// What the core says about the page, apart from its lines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Set {
    /// Columns for line numbers, with the space beside them.
    pub margin: u32,
    /// The column of a DOS screen in the middle is so many letters wide. 0: the text begins on the left.
    pub measure: u32,
    pub widest: u32,
    /// Long lines go on below. If not, the page scrolls sideways.
    pub wraps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The page: the window without its bars and Browse.
    pub page: Rect,
    pub scale: f32,
    pub cell: Cell,
    /// Where the text begins.
    pub left: f32,
    /// The top of the first line. It can be above the page.
    pub first: f32,
    /// How far the lines are scrolled to the left, and how far they can be.
    pub sideways: f32,
    pub most_sideways: f32,
    /// Scrolled to the left, the text goes out of sight here: under the line numbers, or at the page's edge.
    pub edge: f32,
}

impl Place {
    pub fn new(page: Rect, scale: f32, cell: Cell, set: Set, off: f32, sideways: f32) -> Self {
        let space = SPACE * scale;
        let margin = set.margin as f32 * cell.width;
        // Some DOS texts have more than the 80 columns of a screen.
        let columns = match set.wraps {
            true => set.measure,
            false => set.measure.max(set.widest),
        };
        let wide = columns as f32 * cell.width;
        let before = if set.measure > 0 {
            ((page.width() - wide - margin) / 2.0).max(space.x)
        } else if set.margin > 0 {
            8.0 * scale
        } else {
            space.x
        };
        let left = (page.left() + before + margin).round();
        // The text of a DOS screen has its column in the middle, too, but it's hardly ever wrapped: its pictures would fall apart.
        let most_sideways = if set.measure > 0 && set.wraps {
            0.0
        } else {
            let end = left + set.widest as f32 * cell.width + space.x;
            (end - page.right()).max(0.0).round()
        };
        Place {
            page,
            scale,
            cell,
            left,
            first: page.top() + space.y.round() - (off * cell.height).round(),
            sideways: sideways.clamp(0.0, most_sideways).round(),
            most_sideways,
            edge: match set.margin {
                0 => page.left(),
                _ => left - (4.0 * scale).round(),
            },
        }
    }

    /// How many lines and columns there's room for.
    pub fn room(page: Rect, scale: f32, cell: Cell) -> (f32, u32) {
        let space = SPACE * scale;
        let lines = (page.height() - 2.0 * space.y).max(cell.height) / cell.height;
        let columns = ((page.width() - 2.0 * space.x) / cell.width).max(8.0);
        (lines, columns as u32)
    }

    /// The top of the `n`th line.
    pub fn top(&self, n: usize) -> f32 {
        self.first + n as f32 * self.cell.height
    }

    /// Where the letters of a line begin, scrolled.
    pub fn begin(&self) -> f32 {
        self.left - self.sideways
    }

    /// How far to the side the page has to be for somebody to see what's between these two places of a line. It stays where it is if that's
    /// seen already, and the beginning of the lines is best.
    pub fn sideways_to(&self, from: f32, to: f32) -> f32 {
        let end = self.page.right() - SPACE.x * self.scale;
        let begin = self.begin();
        if begin + from >= self.left && begin + to <= end {
            return self.sideways;
        }
        let room = (end - self.left).max(1.0);
        if to <= room {
            return 0.0;
        }
        let some_before = from - room / 3.0;
        let way = some_before.max(to - room).min(from);
        way.clamp(0.0, self.most_sideways).round()
    }

    /// The line at this height, and which of `lines` it is. Above the text it's before the first, and below it after the last.
    pub fn line_at(&self, y: f32, lines: usize) -> Result<usize, bool> {
        let n = ((y - self.first) / self.cell.height).floor();
        if n < 0.0 {
            Err(false)
        } else if n >= lines as f32 {
            Err(true)
        } else {
            Ok(n as usize)
        }
    }

    /// How many lines to go on by, each thirtieth of a second, while the mouse that selects is above or below the text.
    pub fn goes_on(&self, y: f32) -> Option<f32> {
        let space = SPACE.y * self.scale;
        let (top, bottom) = (self.page.top() + space, self.page.bottom() - space / 2.0);
        let far = if y < top {
            y - top
        } else if y > bottom {
            y - bottom
        } else {
            return None;
        };
        Some((far / self.cell.height).clamp(-8.0, 8.0) / 2.0)
    }

    /// What of the page the mouse can use to scroll.
    pub fn bar(&self) -> Rect {
        let mut bar = self.page;
        bar.min.x = bar.max.x - BAR * self.scale;
        bar
    }

    /// The scroll bar's thumb as it's drawn. `None`: all of the file is on the page.
    pub fn thumb(&self, frame: &Frame, hot: bool) -> Option<Rect> {
        if frame.thumb.1 >= 1.0 {
            return None;
        }
        let bar = self.bar().shrink2(vec2(0.0, 3.0 * self.scale));
        let long = self.long(frame);
        let way = 1.0 - frame.thumb.1;
        let part = if way > 0.0 {
            (frame.thumb.0 / way).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let top = (bar.top() + (bar.height() - long) * part as f32).round();
        let wide = (if hot { THUMB.1 } else { THUMB.0 } * self.scale).round();
        let right = (bar.right() - 3.0 * self.scale).round();
        Some(Rect::from_min_size(
            pos2(right - wide, top),
            vec2(wide, long.round()),
        ))
    }

    fn long(&self, frame: &Frame) -> f32 {
        let all = self.bar().height() - 6.0 * self.scale;
        (all * frame.thumb.1 as f32)
            .max(SHORTEST * self.scale)
            .min(all.max(1.0))
    }

    /// Where in the file the thumb's top belongs when it's dragged to this height, as a part of the whole.
    pub fn part_at(&self, frame: &Frame, top: f32) -> f64 {
        let bar = self.bar().shrink2(vec2(0.0, 3.0 * self.scale));
        let way = bar.height() - self.long(frame);
        if way <= 0.0 {
            return 0.0;
        }
        let part = f64::from((top - bar.top()) / way).clamp(0.0, 1.0);
        // At the bottom it's the very end, whatever rounding says.
        if part > 0.9999 {
            1.0
        } else {
            part * (1.0 - frame.thumb.1)
        }
    }
}

/// A drawn line with its letters placed. Long lines of plain letters are placed only where somebody looks.
#[derive(Clone, Debug)]
pub enum Row {
    Whole(Rc<Line>),
    /// All letters are equally wide, and each is one byte.
    Even {
        bytes: u32,
        wide: f32,
    },
}

impl Row {
    pub fn width(&self) -> f32 {
        match self {
            Row::Whole(line) => line.width,
            Row::Even { bytes, wide } => *bytes as f32 * wide,
        }
    }

    pub fn place_at(&self, x: f32) -> usize {
        match self {
            Row::Whole(line) => line.place_at(x),
            Row::Even { bytes, wide } => (x / wide).round().clamp(0.0, *bytes as f32) as usize,
        }
    }

    pub fn parts(&self, from: u32, to: u32) -> Vec<(f32, f32)> {
        match self {
            Row::Whole(line) => line.parts(from, to),
            Row::Even { wide, .. } if from < to => vec![(from as f32 * wide, to as f32 * wide)],
            Row::Even { .. } => Vec::new(),
        }
    }

    /// The same for many places, as [`Line::each_part`].
    pub fn each_part(&self, places: &[(u32, u32)]) -> Vec<(usize, f32, f32)> {
        match self {
            Row::Whole(line) => line.each_part(places),
            Row::Even { wide, .. } => (places.iter().enumerate())
                .map(|(n, (from, to))| (n, *from as f32 * wide, *to as f32 * wide))
                .collect(),
        }
    }
}

pub fn point(x: f64, y: f64) -> Pos2 {
    pos2(x as f32, y as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Cell = Cell {
        px: 26.0,
        width: 15.0,
        height: 40.0,
        baseline: 28.0,
        underline: 2.0,
        plain: false,
    };

    fn page() -> Rect {
        Rect::from_min_max(pos2(0.0, 90.0), pos2(2400.0, 1600.0))
    }

    #[test]
    fn a_dos_screen_is_in_the_middle_and_other_text_on_the_left() {
        let set = |margin, measure| Set {
            margin,
            measure,
            widest: 84,
            wraps: measure > 0,
        };
        let left = |set| Place::new(page(), 2.0, CELL, set, 0.0, 0.0).left;
        assert_eq!(left(set(0, 84)), (2400.0 - 84.0 * 15.0) / 2.0);
        assert_eq!(left(set(0, 0)), 56.0);
        assert_eq!(left(set(5, 0)), 16.0 + 75.0);
        // In a narrow window the column isn't cut.
        assert_eq!(left(set(0, 200)), 56.0);
    }

    #[test]
    fn only_lines_that_are_wider_than_the_page_scroll_sideways() {
        let wide = |widest, sideways| {
            let set = Set {
                margin: 5,
                measure: 0,
                widest,
                wraps: false,
            };
            Place::new(page(), 2.0, CELL, set, 0.0, sideways).sideways
        };
        assert_eq!(wide(100, 500.0), 0.0);
        assert_eq!(wide(400, 500.0), 500.0);
        assert_eq!(wide(400, 1e9), 91.0 + 6000.0 + 56.0 - 2400.0);
        assert_eq!(wide(400, -5.0), 0.0);
    }

    /// The text of a DOS screen is in the middle and isn't wrapped, so what doesn't fit is a little to the right.
    #[test]
    fn a_dos_screen_scrolls_sideways_in_a_narrow_window() {
        let narrow = Rect::from_min_max(pos2(0.0, 90.0), pos2(1000.0, 1600.0));
        let most = |page, widest, wraps| {
            let set = Set {
                margin: 0,
                measure: 80,
                widest,
                wraps,
            };
            Place::new(page, 2.0, CELL, set, 0.0, 0.0).most_sideways
        };
        assert_eq!(most(narrow, 80, false), 56.0 + 1200.0 + 56.0 - 1000.0);
        assert_eq!(most(narrow, 84, true), 0.0, "it's wrapped");
        assert_eq!(most(page(), 80, false), 0.0, "it fits");
        assert_eq!(most(page(), 120, false), 0.0, "so does a wider one");
        assert_eq!(most(page(), 200, false), 56.0 + 3000.0 + 56.0 - 2400.0);
    }

    /// What was found in a long line is brought into sight, with something before it, and no farther than it has to be (Codex, 2027-01-01).
    #[test]
    fn a_place_far_to_the_right_is_brought_into_sight() {
        let set = Set {
            margin: 5,
            widest: 1000,
            ..Set::default()
        };
        let at = |sideways| Place::new(page(), 2.0, CELL, set, 0.0, sideways);
        // The text begins at 91, and there's room for 2253 pixels of it.
        assert_eq!(at(0.0).sideways_to(100.0, 200.0), 0.0, "it's seen");
        assert_eq!(at(50.0).sideways_to(100.0, 200.0), 50.0, "it still is");
        assert_eq!(at(900.0).sideways_to(100.0, 200.0), 0.0);
        let far = at(0.0).sideways_to(6000.0, 6090.0);
        assert_eq!(far, 6000.0 - 751.0);
        assert_eq!(at(far).sideways_to(6000.0, 6090.0), far);
        assert_eq!(at(far).sideways_to(6500.0, 6590.0), far, "the next one");
        // What's longer than the page is seen from its beginning on.
        assert_eq!(at(0.0).sideways_to(3000.0, 9000.0), 3000.0);
        let most = at(0.0).most_sideways;
        assert_eq!(at(0.0).sideways_to(14_990.0, 15_000.0), most);
        let wrapped = Set {
            wraps: true,
            widest: 100,
            ..set
        };
        let still = Place::new(page(), 2.0, CELL, wrapped, 0.0, 0.0);
        assert_eq!(still.sideways_to(2400.0, 2500.0), 0.0);
    }

    /// Line numbers stay, and without them nothing is cut before the window's edge.
    #[test]
    fn scrolled_text_goes_under_the_numbers() {
        let edge = |margin| {
            let set = Set {
                margin,
                widest: 400,
                ..Set::default()
            };
            Place::new(page(), 2.0, CELL, set, 0.0, 300.0).edge
        };
        assert_eq!((edge(0), edge(5)), (0.0, 91.0 - 8.0));
    }

    #[test]
    fn a_place_on_the_page_is_a_line() {
        let place = Place::new(page(), 2.0, CELL, Set::default(), 0.5, 0.0);
        assert_eq!(place.first, 90.0 + 36.0 - 20.0);
        assert_eq!(place.line_at(107.0, 30), Ok(0));
        assert_eq!(place.line_at(place.top(7) + 1.0, 30), Ok(7));
        assert_eq!(place.line_at(95.0, 30), Err(false));
        assert_eq!(place.line_at(1500.0, 3), Err(true));
        assert_eq!(place.goes_on(400.0), None);
        assert!(place.goes_on(50.0).unwrap() < 0.0);
        assert_eq!(place.goes_on(9000.0), Some(4.0));
    }

    #[test]
    fn the_thumb_goes_where_it_is_dragged() {
        let place = Place::new(page(), 2.0, CELL, Set::default(), 0.0, 0.0);
        let frame = |at: f64, size: f64| Frame {
            thumb: (at, size),
            ..Frame::default()
        };
        assert_eq!(place.thumb(&frame(0.0, 1.0), false), None);
        for size in [1e-9, 0.01, 0.3, 0.9] {
            let (first, last) = (frame(0.0, size), frame(1.0 - size, size));
            let bar = place.bar();
            let top = place.thumb(&first, false).unwrap().top();
            let end = place.thumb(&last, true).unwrap();
            assert_eq!(top, bar.top() + 6.0);
            assert!((end.bottom() - (bar.bottom() - 6.0)).abs() <= 1.0);
            assert!(end.height() >= 64.0);
            assert_eq!(place.part_at(&first, top - 100.0), 0.0);
            assert_eq!(place.part_at(&first, bar.bottom()), 1.0);
            // Dragged nowhere, it stays where it is.
            let half = frame((1.0 - size) / 2.0, size);
            let at = place.part_at(&half, place.thumb(&half, false).unwrap().top());
            assert!(
                (at - half.thumb.0).abs() < 2e-3 * (1.0 - size),
                "{size}: {at}"
            );
        }
    }

    #[test]
    fn a_long_line_is_counted_and_not_placed() {
        let row = Row::Even {
            bytes: 8000,
            wide: 15.5,
        };
        assert_eq!(row.width(), 124_000.0);
        assert_eq!(row.place_at(15.5 * 100.0 + 9.0), 101);
        assert_eq!((row.place_at(-5.0), row.place_at(1e9)), (0, 8000));
        assert_eq!(row.parts(10, 20), [(155.0, 310.0)]);
        assert!(row.parts(5, 5).is_empty());
    }
}
