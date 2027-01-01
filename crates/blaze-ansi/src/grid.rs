//! The grid of cells that every kind of scene file becomes, and the growing canvas the readers
//! fill it through.

use crate::{cp437, Limits};

/// A colour of a cell: one of the 16 of the palette, or one of its own (24-bit files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// 0 to 15, in the order of a DOS attribute: blue is 1, red is 4, 8 and up are bright.
    Palette(u8),
    Rgb([u8; 3]),
}

/// One character with its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The character's code: 0 to 255, or up to 511 in an XBIN with two fonts.
    pub glyph: u16,
    pub fg: Ink,
    pub bg: Ink,
    /// The attribute's top bit as the file has it. Whether it blinks or makes the background
    /// bright is decided when drawing (iCE colours), so that it can be switched.
    pub blink: bool,
}

impl Cell {
    /// An untouched cell: a space, grey on black.
    pub const BLANK: Cell = Cell {
        glyph: 0x20,
        fg: Ink::Palette(7),
        bg: Ink::Palette(0),
        blink: false,
    };

    /// A cell from a DOS attribute byte: colour in the low half, background in the next three
    /// bits, blink on top.
    pub(crate) fn from_attribute(glyph: u16, attribute: u8) -> Cell {
        Cell {
            glyph,
            fg: Ink::Palette(attribute & 15),
            bg: Ink::Palette((attribute >> 4) & 7),
            blink: attribute & 0x80 != 0,
        }
    }
}

/// Rows of cells, all of one width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    width: u32,
    cells: Vec<Cell>,
}

impl Grid {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        (self.cells.len() / self.width as usize) as u32
    }

    /// A row's cells. Empty past the last row.
    pub fn row(&self, row: u32) -> &[Cell] {
        let width = self.width as usize;
        let from = row as usize * width;
        self.cells.get(from..from + width).unwrap_or(&[])
    }

    /// The cell at a place, blank outside the grid.
    pub fn cell(&self, column: u32, row: u32) -> Cell {
        self.row(row)
            .get(column as usize)
            .copied()
            .unwrap_or(Cell::BLANK)
    }

    /// The grid as text, a line for each row, without the blanks at line ends: what Copy and
    /// a selection get from an NFO. Codes are read as DOS characters.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for row in 0..self.height() {
            let line: String = self
                .row(row)
                .iter()
                .map(|cell| cp437::to_char(cell.glyph as u8))
                .collect();
            out.push_str(line.trim_end_matches(' '));
            out.push('\n');
        }
        out
    }

    /// The words in the grid: what somebody wrote in it to be read, a line for each row that has any, and nothing of what it's
    /// drawn with. [`Self::text`] gives every cell, and for most pieces that's a page of shades and blocks. Empty for a piece
    /// without words.
    ///
    /// - What a piece is drawn with counts as a blank: shades, blocks, lines, the small pictures of the first 32 codes and the
    ///   signs past the letters. A keyboard's own signs stay, as words are written with them too: `e-mail`, `12/31/96`.
    /// - Blanks are closed up, and what frames a row with a keyboard's signs goes from its ends: `| News |` says `News`.
    /// - A word that's written with a blank after every letter, as titles are, is a word: `A C i D` says `ACiD`.
    /// - A row stays if it says something ([`says_something`]). `$$$$`, `/\__/\` and `XXXX` don't.
    ///
    /// Letters that are drawn out of blocks aren't found: that would be reading the picture.
    pub fn words(&self) -> String {
        let written = |cell: &Cell| {
            let c = cp437::to_char(cell.glyph as u8);
            match c.is_ascii_graphic() || c.is_alphanumeric() {
                true => c,
                false => ' ',
            }
        };
        let mut rows = Vec::new();
        for row in 0..self.height() {
            let line: String = self.row(row).iter().map(written).collect();
            let parts = closed_up(&line);
            let says = |part: &String| part.chars().any(char::is_alphanumeric);
            let ends = parts
                .iter()
                .position(says)
                .zip(parts.iter().rposition(says));
            let Some((first, last)) = ends else { continue };
            let line = parts[first..=last].join(" ");
            if says_something(&line) {
                rows.push(line);
            }
        }
        rows.join("\n")
    }

    /// `rows` blank rows of `width` columns, at least one of each.
    pub(crate) fn blank(width: u32, rows: u32) -> Grid {
        let width = width.max(1);
        Grid {
            width,
            cells: vec![Cell::BLANK; width as usize * rows.max(1) as usize],
        }
    }

    /// `count` rows from row `from` on, blank where this grid has none. At least one row.
    pub(crate) fn window(&self, from: u32, count: u32) -> Grid {
        let width = self.width as usize;
        let mut cells = vec![Cell::BLANK; width * count.max(1) as usize];
        for (row, into) in cells.chunks_exact_mut(width).enumerate() {
            let have = self.row(from.saturating_add(row as u32));
            into[..have.len()].copy_from_slice(have);
        }
        Grid {
            width: self.width,
            cells,
        }
    }

    /// The same rows cut to `width` columns, at least one.
    pub(crate) fn cut_to(&self, width: u32) -> Grid {
        let width = width.clamp(1, self.width);
        let cells = (0..self.height())
            .flat_map(|row| self.row(row)[..width as usize].iter().copied())
            .collect();
        Grid { width, cells }
    }
}

/// A grid while it's being filled: it grows by whole rows as cells are written, never past the
/// limits, and counts the work so that a small file can't ask for a great deal of it.
pub(crate) struct Canvas {
    width: u32,
    cells: Vec<Cell>,
    max_rows: u32,
    /// Cells that may still be filled or wiped. A file of a few bytes can ask for a million
    /// rows and a wipe, over and over.
    work_left: u64,
    /// Something didn't fit or the work ran out: what's there is shown, and the file's said to
    /// be cut short.
    pub cut_short: bool,
    /// One past the rightmost column ever written.
    pub columns_used: u32,
}

impl Canvas {
    /// `width` is at least one here: the callers clamp it.
    pub fn new(width: u32, limits: &Limits, input: usize) -> Canvas {
        let width = width.max(1);
        let max_rows = (limits.max_cells / width as usize).min(u32::MAX as usize) as u32;
        Canvas {
            width,
            cells: Vec::new(),
            max_rows,
            work_left: limits.max_cells as u64 * 8 + input as u64,
            cut_short: false,
            columns_used: 0,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn rows(&self) -> u32 {
        (self.cells.len() / self.width as usize) as u32
    }

    /// The most rows there may be. Nothing can be written at this row or past it.
    pub fn max_rows(&self) -> u32 {
        self.max_rows
    }

    /// Whether the work allowed for one file is used up.
    pub fn spent(&self) -> bool {
        self.work_left == 0
    }

    fn work(&mut self, cells: usize) -> bool {
        if self.work_left < cells as u64 {
            self.work_left = 0;
            self.cut_short = true;
            return false;
        }
        self.work_left -= cells as u64;
        true
    }

    /// Writes one cell, growing the grid down to its row. Outside the limits it's dropped.
    pub fn set(&mut self, column: u32, row: u32, cell: Cell) {
        if row >= self.max_rows || column >= self.width {
            self.cut_short = true;
            return;
        }
        let width = self.width as usize;
        let need = (row as usize + 1) * width;
        if self.cells.len() < need {
            if !self.work(need - self.cells.len()) {
                return;
            }
            self.cells.resize(need, Cell::BLANK);
        }
        self.cells[row as usize * width + column as usize] = cell;
        self.columns_used = self.columns_used.max(column + 1);
    }

    /// Fills the cells from `from` up to `to` (column and row each, `to` not included) in
    /// reading order with `cell`, but only rows that exist: wiping doesn't make a picture longer.
    pub fn wipe(&mut self, from: (u32, u32), to: (u32, u32), cell: Cell) {
        let width = self.width as usize;
        let at = |(column, row): (u32, u32)| {
            (row as usize * width + (column as usize).min(width)).min(self.cells.len())
        };
        let (from, to) = (at(from), at(to));
        if from < to && self.work(to - from) {
            self.cells[from..to].fill(cell);
            self.columns_used = self.width;
        }
    }

    /// Makes the grid at least `rows` long, with blank rows, as far as the limits allow.
    pub fn grow_to(&mut self, rows: u32) {
        let need = rows.min(self.max_rows) as usize * self.width as usize;
        if self.cells.len() < need && self.work(need - self.cells.len()) {
            self.cells.resize(need, Cell::BLANK);
        }
    }

    /// Takes everything away.
    pub fn clear(&mut self) {
        self.cells.clear();
        self.columns_used = 0;
    }

    /// Drops the rows after `row`.
    pub fn cut_after(&mut self, row: u32) {
        let keep = (row as usize + 1).saturating_mul(self.width as usize);
        self.cells.truncate(keep);
    }

    /// Hands the cells out as a grid for a while, to be drawn from. Nothing may be written
    /// until they're [taken back](Self::take_back).
    pub fn lend(&mut self) -> Grid {
        Grid {
            width: self.width,
            cells: std::mem::take(&mut self.cells),
        }
    }

    /// Takes back what [`lend`](Self::lend) handed out.
    pub fn take_back(&mut self, grid: Grid) {
        debug_assert_eq!(grid.width, self.width);
        self.cells = grid.cells;
    }

    pub fn finish(self) -> Grid {
        Grid {
            width: self.width,
            cells: self.cells,
        }
    }
}

/// The pieces of a row between its blanks. Three or more single letters or digits with one blank between each are one word that was
/// written wide, and come out as one piece: `B L A Z E   A R T` is `BLAZE` and `ART`. Two are left as they are.
fn closed_up(row: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    // The letters of a wide word so far.
    let mut wide: Vec<char> = Vec::new();
    let end = |wide: &mut Vec<char>, parts: &mut Vec<String>| {
        match wide.len() >= 3 {
            true => parts.push(wide.iter().collect()),
            false => parts.extend(wide.iter().map(char::to_string)),
        }
        wide.clear();
    };
    let mut blanks = 0;
    let mut piece = String::new();
    for c in row.chars().chain(Some(' ')) {
        if c != ' ' {
            piece.push(c);
            continue;
        }
        if !piece.is_empty() {
            let mut letters = piece.chars();
            let one = letters
                .next()
                .filter(|c| c.is_alphanumeric() && letters.next().is_none());
            match one {
                Some(letter) if wide.is_empty() || blanks == 1 => wide.push(letter),
                Some(letter) => {
                    end(&mut wide, &mut parts);
                    wide.push(letter);
                }
                None => {
                    end(&mut wide, &mut parts);
                    parts.push(std::mem::take(&mut piece));
                }
            }
            piece.clear();
            blanks = 0;
        }
        blanks += 1;
    }
    end(&mut wide, &mut parts);
    parts
}

/// Whether a row of characters has something to read in it, and isn't only drawn with them:
///
/// - a word: three letters or digits side by side that aren't all the same one, whatever their case. `BBS`, `1996` and `Über`
///   are words, and `XXX`, `oOo` and `a b c` aren't;
/// - or a date, a time or a number written with signs between: four digits or more in one piece of the row, not all the same.
///   `12/31/96` and `22:00`.
fn says_something(row: &str) -> bool {
    let differ = |run: &[char]| run.iter().any(|c| *c != run[0]);
    let word = |part: &str| {
        let lower: Vec<char> = part.chars().flat_map(char::to_lowercase).collect();
        let mut runs = lower.split(|c| !c.is_alphanumeric());
        runs.any(|run| run.len() >= 3 && differ(run))
    };
    let number = |part: &str| {
        let digits: Vec<char> = part.chars().filter(|c| c.is_numeric()).collect();
        digits.len() >= 4 && differ(&digits)
    };
    row.split(' ').any(|part| word(part) || number(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(glyph: u8) -> Cell {
        Cell {
            glyph: glyph as u16,
            ..Cell::BLANK
        }
    }

    /// A grid of these rows, written in the DOS character set.
    fn grid_of(rows: &[&str]) -> Grid {
        let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(1);
        let mut c = Canvas::new(width as u32, &Limits::default(), 0);
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                let code = cp437::from_char(ch).unwrap_or_else(|| panic!("{ch:?} isn't in it"));
                c.set(x as u32, y as u32, cell(code));
            }
        }
        c.finish()
    }

    /// What a piece says, without what it's drawn with: the owner opened the Text tab of one
    /// and had a page of shades and blocks without a word in it (2027-01-01).
    #[test]
    fn the_words_of_a_piece_are_what_somebody_wrote_to_be_read() {
        let words = |rows: &[&str]| grid_of(rows).words();
        // What it's drawn with is no text: blocks, shades, lines, and the signs among them.
        assert_eq!(
            words(&["░▒▓█▄▀■", "┌──┬──┐", "│  │  │", "≡≈°·√", "☺♥♦♣♠"]),
            ""
        );
        // Nor are rows that are drawn with a keyboard's own signs, or with one letter.
        assert_eq!(
            words(&["$$$$$$$$", "/\\__/\\", "+------+", "XXXXXXXX", "oOoOoOo", "-=[ ]=-"]),
            ""
        );
        // A word is three letters or digits side by side, and not all the same one.
        assert_eq!(words(&["Hi", "aaa", "it is", "a b", "o o o o"]), "");
        assert_eq!(words(&["abc"]), "abc");
        assert_eq!(words(&["1996"]), "1996");
        // The row with a word stays, its drawing goes, and the blanks are closed up.
        assert_eq!(
            words(&["│ ░▒▓█  SysOp:   Dr. Evil  █▓▒░ │"]),
            "SysOp: Dr. Evil"
        );
        assert_eq!(
            words(&[
                "▄▄▄  Greetings to The Dream Team!  ▄▄▄",
                "▀▀▀▀▀▀▀▀▀▀▀▀",
                "   call 555-0199 after 22:00"
            ]),
            "Greetings to The Dream Team!\ncall 555-0199 after 22:00"
        );
        // What frames a row on a keyboard goes from its ends. Between words it's somebody's writing.
        assert_eq!(words(&["|  Call THE BBS  !!!  |"]), "Call THE BBS");
        assert_eq!(
            words(&["*** Tom & Jerry - e-mail: tom@example.com ***"]),
            "Tom & Jerry - e-mail: tom@example.com"
        );
        assert_eq!(words(&["-=[ News ]=-", "-=[News]=-"]), "News\n-=[News]=-");
        // Letters with accents are letters, and the Greek ones of the character set, too.
        assert_eq!(words(&["█ Über café █", "αδε", "ñññ"]), "Über café\nαδε");
        // A title with a blank after every letter is its words, and two letters apart aren't one.
        assert_eq!(
            words(&[
                "░▒▓  B L A Z E   A R T   P A C K  ▓▒░",
                "a b   c d",
                "i C E  1 9 9 6"
            ]),
            "BLAZE ART PACK\niCE 1996"
        );
        // A row of nothing but a date or a number is text.
        assert_eq!(words(&["▓▓ 12/31/96 ▓▓"]), "12/31/96");
    }

    #[test]
    fn the_grid_grows_by_whole_rows_down_to_what_was_written() {
        let mut c = Canvas::new(4, &Limits::default(), 0);
        assert_eq!(c.rows(), 0);
        c.set(2, 1, cell(b'x'));
        let g = c.finish();
        assert_eq!((g.width(), g.height()), (4, 2));
        assert_eq!(g.cell(2, 1).glyph, b'x' as u16);
        assert_eq!(g.cell(0, 0), Cell::BLANK);
        assert_eq!(g.cell(9, 9), Cell::BLANK);
        assert!(g.row(2).is_empty());
    }

    #[test]
    fn nothing_is_written_past_the_limits() {
        let limits = Limits {
            max_cells: 40,
            ..Limits::default()
        };
        let mut c = Canvas::new(4, &limits, 0);
        assert_eq!(c.max_rows(), 10);
        c.set(0, 9, cell(b'a'));
        assert!(!c.cut_short);
        c.set(0, 10, cell(b'b'));
        c.set(4, 0, cell(b'c'));
        assert!(c.cut_short);
        assert_eq!(c.rows(), 10);
    }

    /// Growing and wiping over and over runs out of work, and then stops.
    #[test]
    fn the_work_one_file_may_ask_for_is_counted() {
        let limits = Limits {
            max_cells: 100,
            ..Limits::default()
        };
        let mut c = Canvas::new(10, &limits, 0);
        let mut rounds = 0;
        while !c.cut_short && rounds < 1000 {
            c.set(0, 9, cell(b'a'));
            c.clear();
            rounds += 1;
        }
        assert!(c.spent() && c.cut_short);
        // Eight times its cells, and then no more.
        assert_eq!(rounds, 9);
    }

    #[test]
    fn wiping_fills_in_reading_order_and_makes_nothing_longer() {
        let mut c = Canvas::new(3, &Limits::default(), 0);
        c.set(0, 1, cell(b'a'));
        c.wipe((1, 0), (2, 1), cell(b'#'));
        c.wipe((0, 5), (3, 9), cell(b'#'));
        let g = c.finish();
        assert_eq!(g.height(), 2);
        assert_eq!(g.text(), " ##\n##\n");
    }

    #[test]
    fn text_is_the_rows_without_the_blanks_at_their_ends() {
        let mut c = Canvas::new(5, &Limits::default(), 0);
        c.set(1, 0, cell(0xDB));
        c.set(0, 2, cell(b'n'));
        c.set(1, 2, cell(0x82));
        let g = c.finish();
        assert_eq!(g.text(), " █\n\nné\n");
        assert_eq!(g.cut_to(2).text(), " █\n\nné\n");
        assert_eq!(g.cut_to(0).width(), 1);
    }
}
