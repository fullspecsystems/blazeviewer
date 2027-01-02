//! Where the letters of each piece of a Markdown page go. Places are whole pixels from the page's left edge and the piece's top.

use std::collections::HashMap;
use std::rc::Rc;

use blaze_hud::text_lines::{Flow, Kind, Manner, Room, Row, Side, TextFont};
use egui::{pos2, Pos2, Rect};

use super::pictures::Pictures;
use super::roll::Heights;
use super::sheet::{Letters, Piece, Shape, Sheet, PICTURE};
use super::ways::{self, Placed};
use super::Spot;

/// The size of each heading, in the size of the page's letters.
const HEADINGS: [f32; 6] = [1.9, 1.5, 1.25, 1.1, 1.0, 0.95];
/// Around the page, in points.
const AROUND: (f32, f32) = (28.0, 20.0);
/// The widest that somebody reads well, in the size of its letters.
const WIDEST: f32 = 48.0;
/// Pieces that stay placed.
const KEEP: usize = 600;
/// And how much memory they may take. One long paragraph can need as much as a thousand lines.
pub const KEEP_BYTES: usize = 32 << 20;
/// Rows of a table that are measured, and letters in them. The others take what those need.
const MEASURED: usize = 80;
const MEASURED_LETTERS: usize = 32 << 10;

/// The sizes of a page. They go with those of the plain text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// What of the window it has.
    pub page: Rect,
    pub scale: f32,
    /// Of its letters, in pixels.
    pub size: f32,
    /// Of the letters of code.
    pub code: f32,
    pub left: f32,
    pub width: f32,
    /// The font's number, and whether it joins signs such as `->` in code.
    font: (u32, bool),
}

impl Look {
    /// `size`: of the letters, in points.
    pub fn new(page: Rect, scale: f32, size: f32, font: (u32, bool)) -> Look {
        let size = (size * scale).round().max(1.0);
        let room = page.width() - 2.0 * AROUND.0 * scale;
        let width = room.min(WIDEST * size).max(4.0 * size).round();
        Look {
            page,
            scale,
            size,
            code: (size * 0.9).round(),
            left: ((page.width() - width) / 2.0).max(AROUND.0 * scale).round(),
            width,
            font,
        }
    }

    fn em(&self, n: f32) -> f32 {
        (n * self.size).round()
    }

    /// How far from the left a piece begins.
    pub fn inset(&self, piece: &Piece) -> f32 {
        // A note at the foot of a page has its number in front of it, without a list.
        let note = piece.indent == 0 && !piece.marker.is_empty();
        let steps = f32::from(piece.indent) + f32::from(u8::from(note));
        // Nobody reads what's far more to the right than that.
        let most = self.width * 0.6;
        (self.quote(piece.quotes) + self.em(1.7 * steps)).min(most)
    }

    /// The room that the bars of so many quotes take.
    pub fn quote(&self, quotes: u8) -> f32 {
        f32::from(quotes) * ((3.0 * self.scale).round() + self.em(0.9))
    }

    pub fn manner(&self, piece: &Piece) -> Manner {
        let (px, weight, line) = match piece.shape {
            Shape::Heading(level) => {
                let px = self.em(HEADINGS[usize::from(level.clamp(1, 6)) - 1]);
                (px, 600, 1.2 * px + 0.32 * self.size)
            }
            Shape::Code { .. } => (self.code, 400, 1.2 * self.code + 0.2 * self.size),
            Shape::Row { head, .. } => {
                let px = self.em(0.95);
                (px, if head { 600 } else { 400 }, 1.4 * px)
            }
            Shape::Words | Shape::Rule | Shape::Ways => (self.size, 400, 1.52 * self.size),
        };
        Manner {
            weight,
            even: matches!(piece.shape, Shape::Code { .. }),
            px,
            line: line.round(),
            width: 0.0,
            side: match piece.centered {
                true => Side::Middle,
                false => Side::Begin,
            },
            ligatures: self.font.1,
        }
    }

    fn room_of_cells(&self) -> f32 {
        self.em(0.45)
    }
}

/// What's placed side by side in a piece.
#[derive(Clone, Debug)]
pub struct Cell {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub flow: Flow,
}

#[derive(Clone, Debug)]
pub struct Laid {
    pub cells: Vec<Cell>,
    /// Only at the end of a book's page.
    pub ways: Option<Placed>,
    /// Where its box begins and ends. Above and below it there's only space.
    pub top: f32,
    pub bottom: f32,
    pub height: f32,
}

impl Cell {
    fn ends(&self) -> (u32, u32) {
        let rows = &self.flow.rows;
        let from = rows.first().map_or(0, |r| r.from);
        (from, rows.last().map_or(from, |r| r.to))
    }
}

impl Laid {
    fn bytes(&self) -> usize {
        let rows = self.cells.iter().flat_map(|c| &c.flow.rows);
        let each = |r: &Row| std::mem::size_of::<Row>() + r.line.bytes();
        rows.map(each).sum::<usize>() + self.cells.len() * std::mem::size_of::<Cell>()
    }

    /// The rows that have something between two places of the text. A table's row can have thousands of them, and as many words of code.
    pub fn rows_in(&self, from: u32, to: u32) -> impl Iterator<Item = (&Cell, &Row)> {
        let first = self.cells.partition_point(|c| c.ends().1 <= from);
        let cells = self.cells[first..].iter();
        let cells = cells.take_while(move |c| c.ends().0 < to);
        cells.flat_map(move |cell| {
            let rows = &cell.flow.rows;
            let first = rows.partition_point(|r| r.to <= from);
            let rows = rows[first..].iter().take_while(move |r| r.from < to);
            rows.map(move |row| (cell, row))
        })
    }

    /// The cell and its row nearest to this place, which is counted from the piece's top.
    fn row_at(&self, at: Pos2) -> Option<(&Cell, usize)> {
        let cell = self.cells.iter().find(|c| at.x < c.x + c.width);
        let cell = cell.or(self.cells.last())?;
        Some((cell, cell.flow.row_at(at.y - cell.y)))
    }

    /// The row that has this letter: its cell and its number.
    fn row_of(&self, byte: u32) -> Option<(&Cell, usize)> {
        let has = |c: &&Cell| c.flow.rows.last().is_some_and(|r| byte <= r.to);
        let cell = self.cells.iter().find(has).or(self.cells.last())?;
        Some((cell, cell.flow.row_of(byte)))
    }
}

/// The left edge and the width of each column.
type Columns = Rc<Vec<(f32, f32)>>;

/// What's placed already.
#[derive(Default)]
pub struct Cache {
    laid: HashMap<usize, (Rc<Laid>, u64, usize)>,
    columns: HashMap<u32, Columns>,
    times: u64,
}

impl Cache {
    /// A picture of this piece has another size now.
    pub fn forget(&mut self, sheet: &Sheet, piece: usize) {
        self.laid.remove(&piece);
        if let Some(Shape::Row { table, .. }) = sheet.pieces.get(piece).map(|p| p.shape) {
            self.columns.remove(&table);
            let (from, to) = sheet.tables[table as usize].rows;
            self.laid.retain(|n, _| !(from..to).contains(n));
        }
    }

    pub fn bytes(&self) -> usize {
        self.laid.values().map(|(_, _, bytes)| bytes).sum()
    }

    /// The page was drawn. What wasn't needed for it goes once there's more than so much.
    pub fn tidy(&mut self, most: usize) {
        if self.laid.len() > KEEP || self.bytes() > most {
            let now = self.times;
            self.laid.retain(|_, (_, used, _)| *used + 1 >= now);
        }
        self.times += 1;
    }
}

/// How high each piece may be, for the scroll bar, until somebody sees it.
pub fn guesses(sheet: &Sheet, look: &Look) -> Vec<f32> {
    let guess = |piece: &Piece| {
        let of = look.manner(piece);
        let each = if of.even { 0.6 } else { 0.48 } * of.px;
        let room = (look.width - look.inset(piece)).max(each);
        let longest = piece.cells.iter().map(|(a, b)| b - a).max().unwrap_or(0);
        let lines = match piece.shape {
            Shape::Row { .. } => 1.0,
            Shape::Ways => ways::height(look) / of.line,
            _ => (longest as f32 * each / room).ceil().max(1.0),
        };
        lines * of.line + look.em(piece.above) + look.em(piece.below) + padding(piece, look).0
    };
    sheet.pieces.iter().map(guess).collect()
}

/// The space inside a piece's box, in all and above the letters.
fn padding(piece: &Piece, look: &Look) -> (f32, f32) {
    let pad = match piece.shape {
        Shape::Code { .. } => look.em(0.7),
        Shape::Row { .. } => return (2.0 * look.room_of_cells(), look.room_of_cells()),
        _ => return (0.0, 0.0),
    };
    let above = if piece.first { pad } else { 0.0 };
    let below = if piece.last { pad } else { 0.0 };
    (above + below, above)
}

/// Places the pieces as they're needed.
pub struct Set<'a> {
    pub sheet: &'a Sheet,
    pub pictures: &'a Pictures,
    pub look: &'a Look,
    pub cache: &'a mut Cache,
    pub font: &'a mut TextFont,
}

impl Heights for Set<'_> {
    fn height(&mut self, piece: usize) -> f32 {
        self.lay(piece).height
    }
}

impl Set<'_> {
    pub fn lay(&mut self, n: usize) -> Rc<Laid> {
        let now = self.cache.times;
        if let Some((laid, used, _)) = self.cache.laid.get_mut(&n) {
            *used = now;
            return laid.clone();
        }
        let laid = Rc::new(self.place(n));
        let bytes = laid.bytes();
        self.cache.laid.insert(n, (laid.clone(), now, bytes));
        laid
    }

    fn place(&mut self, n: usize) -> Laid {
        let (sheet, look) = (self.sheet, self.look);
        let piece = &sheet.pieces[n];
        let around = (AROUND.1 * look.scale).round();
        let above = if n == 0 { around } else { 0.0 };
        let below = if n + 1 == sheet.pieces.len() {
            around
        } else {
            0.0
        };
        let top = above + look.em(piece.above);
        let mut cells = Vec::new();
        let (pads, pad) = padding(piece, look);
        let inset = look.inset(piece);
        let (mut inner, mut ends) = (0f32, None);
        match piece.shape {
            Shape::Rule => inner = look.em(0.3).max(1.0),
            Shape::Ways => {
                let what = sheet.ends.as_ref().map(|e| &e.what);
                ends = what.map(|what| ways::place(what, look, self.font, top));
                inner = ways::height(look);
            }
            Shape::Row { table, .. } => {
                let columns = self.columns(table);
                for (cell, (x, width)) in piece.cells.iter().zip(columns.iter()) {
                    let side = sheet.tables[table as usize].sides.get(cells.len());
                    let of = Manner {
                        width: (width - 2.0 * pad).max(1.0),
                        side: side.copied().unwrap_or_default(),
                        ..look.manner(piece)
                    };
                    let flow = self.flow(piece, *cell, of);
                    inner = inner.max(flow.height);
                    cells.push(Cell {
                        x: x + pad,
                        y: top + pad,
                        width: of.width,
                        flow,
                    });
                }
            }
            Shape::Words | Shape::Heading(_) | Shape::Code { .. } => {
                let side = match piece.shape {
                    Shape::Code { .. } => look.em(0.7),
                    _ => 0.0,
                };
                let of = Manner {
                    width: (look.width - inset - 2.0 * side).max(look.size),
                    ..look.manner(piece)
                };
                let all = (0, piece.text.len() as u32);
                let flow = self.flow(piece, all, of);
                inner = flow.height;
                cells.push(Cell {
                    x: inset + side,
                    y: top + pad,
                    width: of.width,
                    flow,
                });
            }
        }
        let bottom = top + (inner + pads).ceil();
        Laid {
            cells,
            ways: ends,
            top,
            bottom,
            height: bottom + look.em(piece.below) + below,
        }
    }

    /// How wide this picture is drawn.
    pub fn width_of(&mut self, n: usize) -> f32 {
        let Some((wide, _)) = self.pictures.size_of(n) else {
            return 0.0;
        };
        let (sheet, look) = (self.sheet, self.look);
        let place = &sheet.pictures[n];
        let piece = &sheet.pieces[place.piece];
        let room = match piece.shape {
            Shape::Row { table, .. } => {
                let cell = piece.cells.partition_point(|(_, to)| *to <= place.from);
                let columns = self.columns(table);
                let column = columns.get(cell).map_or(0.0, |(_, width)| *width);
                column - 2.0 * padding(piece, look).1
            }
            _ => look.width - look.inset(piece),
        };
        room.clamp(1.0, (wide as f32).max(1.0))
    }

    /// The letters of a cell.
    fn flow(&mut self, piece: &Piece, (from, to): (u32, u32), of: Manner) -> Flow {
        let (mut kinds, mut rooms) = (Vec::new(), Vec::new());
        for l in piece.letters_in(from, to) {
            let (a, b) = (l.from.max(from) - from, l.to.min(to) - from);
            if let Some(n) = l.picture {
                rooms.push(self.room(n, (a, b), of));
            }
            if l.bold || l.italic || l.code {
                kinds.push(Kind {
                    from: a,
                    to: b,
                    weight: if l.bold { 700 } else { of.weight },
                    italic: l.italic,
                    even: l.code || of.even,
                    px: if l.code && !of.even {
                        (of.px * 0.92).round()
                    } else {
                        of.px
                    },
                });
            }
        }
        let text = piece.text.get(from as usize..to as usize);
        let mut flow = self.font.flow(text.unwrap_or(""), &kinds, &rooms, of);
        flow.move_by(from);
        flow
    }

    /// A picture that's here has its own size, and its name doesn't show. One that isn't has a sign before its name.
    fn room(&self, n: u32, (from, to): (u32, u32), of: Manner) -> Room {
        match self.pictures.size_of(n as usize) {
            Some((wide, high)) => {
                let (wide, high) = (wide as f32, high as f32);
                let fit = (of.width / wide).min(1.0);
                Room {
                    from,
                    to,
                    width: (wide * fit).round().max(1.0),
                    height: (high * fit).round().max(1.0),
                }
            }
            None => Room {
                from,
                to: from + PICTURE.len_utf8() as u32,
                width: (1.1 * of.px).round(),
                height: 0.0,
            },
        }
    }

    /// Where a table's columns are. Each is as wide as what's in it, and a table that's too wide gives its long ones less.
    pub fn columns(&mut self, table: u32) -> Columns {
        if let Some(columns) = self.cache.columns.get(&table) {
            return columns.clone();
        }
        let (sheet, look) = (self.sheet, self.look);
        let of_table = &sheet.tables[table as usize];
        let (from, to) = of_table.rows;
        let pads = 2.0 * look.room_of_cells();
        let count = of_table.sides.len();
        let (mut natural, mut least) = (vec![0f32; count], vec![0f32; count]);
        let inset = look.inset(&sheet.pieces[from]);
        let room = (look.width - inset).max(look.size);
        let mut left = MEASURED_LETTERS;
        for (n, piece) in sheet.pieces[from..to].iter().enumerate() {
            let measured = n < MEASURED && piece.text.len() <= left;
            left -= if measured { piece.text.len() } else { 0 };
            let of = Manner {
                width: room,
                ..look.manner(piece)
            };
            for (c, (a, b)) in piece.cells.iter().enumerate() {
                let text = piece.text.get(*a as usize..*b as usize).unwrap_or("");
                let wide = if measured {
                    self.flow(piece, (*a, *b), of).width().ceil()
                } else {
                    (text.chars().count() as f32 * 0.55 * of.px).min(room)
                };
                let words = text.split_whitespace().map(|w| w.chars().count());
                let word = words.max().unwrap_or(0).min(24) as f32 * 0.6 * of.px;
                natural[c] = natural[c].max(wide + pads);
                least[c] = least[c].max(word.min(wide) + pads);
            }
        }
        let widths = shares(&natural, &least, room);
        let mut x = inset;
        let columns = widths.into_iter().map(|width| {
            let left = x;
            x += width;
            (left, width)
        });
        let columns = Rc::new(columns.collect::<Vec<_>>());
        self.cache.columns.insert(table, columns.clone());
        columns
    }

    // --- where a letter is ---------------------------------------------------------------------------------------------

    /// The pieces in the window, each with its top from that of the window on.
    pub fn in_sight(&mut self, at: usize, off: f32, view: f32) -> Vec<(usize, f32, Rc<Laid>)> {
        let (mut all, mut y) = (Vec::new(), -off.round());
        for n in at..self.sheet.pieces.len() {
            if y >= view {
                break;
            }
            let laid = self.lay(n);
            let height = laid.height;
            all.push((n, y, laid));
            y += height;
        }
        all
    }

    /// The top and the bottom of the line that has this letter, from its piece's top on.
    pub fn line_of(&mut self, piece: usize, byte: u32) -> (f32, f32) {
        let laid = self.lay(piece);
        let Some((cell, n)) = laid.row_of(byte) else {
            return (laid.top, laid.bottom);
        };
        let row = &cell.flow.rows[n];
        let top = cell.y + row.top;
        (top, top + row.height)
    }

    /// Where the piece is in the window, if it is.
    pub fn top_of(&mut self, piece: usize, (at, off): (usize, f32), view: f32) -> Option<f32> {
        let all = self.in_sight(at, off, view);
        all.iter().find(|p| p.0 == piece).map(|p| p.1)
    }

    /// The first letter below this height of a piece, or that of the next one when only the space below its words is left.
    pub fn letter_below(&mut self, piece: usize, off: f32) -> Spot {
        if self.sheet.pieces.is_empty() {
            return (0, 0);
        }
        let laid = self.lay(piece);
        let rows = laid.cells.first().map(|c| (c.y, &c.flow.rows));
        let Some((y, rows)) = rows else {
            return (piece, 0);
        };
        let row = rows.iter().find(|r| y + r.top + r.height > off + 1.0);
        match (row, rows.last()) {
            (Some(row), _) => (piece, row.from),
            (None, _) if piece + 1 < self.sheet.pieces.len() => (piece + 1, 0),
            (None, last) => (piece, last.map_or(0, |r| r.from)),
        }
    }

    /// The letter nearest to a place of the window.
    pub fn spot_at(&mut self, at: usize, off: f32, place: Pos2) -> Spot {
        let count = self.sheet.pieces.len();
        let (mut n, mut y) = (at, -off.round());
        let laid = loop {
            let laid = self.lay(n);
            if place.y < y + laid.height || n + 1 >= count {
                break laid;
            }
            y += laid.height;
            n += 1;
        };
        if place.y >= y + laid.height {
            return (n, self.sheet.pieces[n].text.len() as u32);
        }
        let x = place.x - self.look.page.left() - self.look.left;
        let Some((cell, row)) = laid.row_at(pos2(x, place.y - y)) else {
            return (n, 0);
        };
        let Some(row) = cell.flow.rows.get(row) else {
            return (n, 0);
        };
        let byte = match row.line.glyphs.is_empty() && row.line.width == 0.0 {
            true => row.from,
            false => row.line.place_at(x - cell.x) as u32,
        };
        (n, byte)
    }

    /// The link or the picture whose letters are at a place of the window.
    pub fn letters_at(&mut self, at: usize, off: f32, place: Pos2) -> Option<Letters> {
        let x = place.x - self.look.page.left() - self.look.left;
        let all = self.in_sight(at, off, place.y + 1.0);
        let (n, y, laid) = all.last()?;
        let piece = &self.sheet.pieces[*n];
        let (cell, row) = laid.row_at(pos2(x, place.y - y))?;
        let row = cell.flow.rows.get(row)?;
        let top = y + cell.y + row.top;
        if !(top..top + row.height).contains(&place.y) {
            return None;
        }
        let has = |l: &&Letters| {
            let parts = row.line.parts(l.from.max(row.from), l.to.min(row.to));
            (parts.iter()).any(|(a, b)| (*a..*b).contains(&(x - cell.x)))
        };
        let all = piece.letters_in(row.from, row.to).iter();
        let click = |l: &&Letters| l.link.is_some() || l.picture.is_some();
        all.filter(click).find(has).copied()
    }
}

/// How wide each column is, when there's so much room for all of them.
fn shares(natural: &[f32], least: &[f32], room: f32) -> Vec<f32> {
    let sum = |all: &[f32]| all.iter().sum::<f32>();
    if sum(natural) <= room {
        return natural.iter().map(|w| w.ceil()).collect();
    }
    if sum(least) >= room {
        let part = room / sum(least).max(1.0);
        return least.iter().map(|w| (w * part).floor().max(1.0)).collect();
    }
    let more = (room - sum(least)) / (sum(natural) - sum(least));
    (natural.iter().zip(least))
        .map(|(n, l)| (l + (n - l) * more).floor())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rows_with_something_in_them_are_looked_at() {
        let row = |(from, to): (u32, u32)| Row {
            line: Default::default(),
            from,
            to,
            top: 0.0,
            height: 10.0,
            baseline: 8.0,
        };
        let cell = |ends: &[(u32, u32)]| Cell {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            flow: Flow {
                rows: ends.iter().copied().map(row).collect(),
                height: 10.0,
            },
        };
        let laid = Laid {
            ways: None,
            // The second cell is empty, and the third one has an empty line.
            cells: vec![
                cell(&[(0, 4), (4, 9)]),
                cell(&[(10, 10)]),
                cell(&[(11, 14), (15, 15), (16, 20)]),
            ],
            top: 0.0,
            bottom: 30.0,
            height: 30.0,
        };
        let every = || laid.cells.iter().flat_map(|c| &c.flow.rows);
        for from in 0..22 {
            for to in from + 1..23 {
                let slow: Vec<_> = every()
                    .filter(|r| from < r.to && to > r.from)
                    .map(|r| (r.from, r.to))
                    .collect();
                let found = laid.rows_in(from, to).map(|(_, r)| (r.from, r.to));
                assert_eq!(found.collect::<Vec<_>>(), slow, "{from} to {to}");
            }
        }
    }

    #[test]
    fn a_table_is_as_wide_as_it_has_to_be_and_no_wider_than_the_page() {
        assert_eq!(shares(&[50.0, 70.5], &[20.0, 20.0], 200.0), [50.0, 71.0]);
        // The long column gives up most.
        let some = shares(&[60.0, 500.0], &[50.0, 80.0], 300.0);
        assert!(some[0] > 50.0 && some[1] > 200.0, "{some:?}");
        assert!(some.iter().sum::<f32>() <= 300.0);
        let many = shares(&[90.0; 20], &[40.0; 20], 300.0);
        assert!(many.iter().sum::<f32>() <= 300.0 && many[0] >= 1.0);
    }
}
