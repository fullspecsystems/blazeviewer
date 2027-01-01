//! **The ANSI player.** An ANSI file isn't lines of text: it's what was sent to a DOS screen,
//! with codes that colour the text and move the cursor up, back and anywhere. So the bytes are
//! played into a grid the way ANSI.SYS played them onto the screen.
//!
//! What differs from a terminal of today, on purpose:
//!
//! - **The line wraps at once.** After the last column the cursor is on the next line, and a
//!   line break that follows makes an empty line. Art programs knew that and wrote a full line,
//!   a line break and "one up".
//! - **The screen has no bottom.** The picture grows down as far as the file writes, and a
//!   position counts from the picture's top.
//! - **Clearing the screen** takes away what's drawn so far, which leaves an animation's last
//!   frame.
//!
//! A file with line feeds but no carriage return at all was written on a system of today: there
//! a line feed starts a new line, and a full line followed by one isn't a line and an empty one.
//! Plain text (an `.nfo` without codes) is lines too, not a screen: a line break after a line
//! that fills the width ends that line and adds no empty one.

use crate::grid::{Canvas, Cell, Ink};
use crate::palette::{self, FROM_ANSI};
use crate::Limits;

/// What came of playing a file.
pub(crate) struct Played {
    pub canvas: Canvas,
    /// The file switched iCE colours on or off itself (`ESC[?33h`, `ESC[?33l`).
    pub ice: Option<bool>,
}

/// Plays `bytes` into a grid `width` columns wide. `lines` is for plain text: see the module's
/// note.
pub(crate) fn play(bytes: &[u8], width: u32, limits: &Limits, lines: bool) -> Played {
    let mut player = Player::new(bytes, width, limits, lines);
    player.run(bytes, usize::MAX);
    Played {
        canvas: player.canvas,
        ice: player.ice,
    }
}

/// The colours and marks the next character gets.
#[derive(Clone, Copy)]
struct Pen {
    /// 0 to 15. 8 and up only from the codes for bright colours (90 to 97).
    fg: u8,
    bg: u8,
    fg_rgb: Option<[u8; 3]>,
    bg_rgb: Option<[u8; 3]>,
    bold: bool,
    blink: bool,
    inverse: bool,
    hidden: bool,
}

impl Default for Pen {
    fn default() -> Self {
        Pen {
            fg: 7,
            bg: 0,
            fg_rgb: None,
            bg_rgb: None,
            bold: false,
            blink: false,
            inverse: false,
            hidden: false,
        }
    }
}

impl Pen {
    fn cell(&self, glyph: u8) -> Cell {
        let bold = if self.bold { 8 } else { 0 };
        let mut fg = match self.fg_rgb {
            Some(rgb) => Ink::Rgb(rgb),
            None => Ink::Palette(self.fg | bold),
        };
        let mut bg = match self.bg_rgb {
            Some(rgb) => Ink::Rgb(rgb),
            None => Ink::Palette(self.bg),
        };
        if self.inverse {
            // The two colours change places, and brightness stays with the text: an attribute
            // has only one bright bit for it.
            (fg, bg) = match (fg, bg) {
                (Ink::Palette(f), Ink::Palette(b)) => {
                    (Ink::Palette((b & 7) | (f & 8)), Ink::Palette(f & 7))
                }
                (f, b) => (b, f),
            };
        }
        if self.hidden {
            fg = bg;
        }
        Cell {
            glyph: glyph as u16,
            fg,
            bg,
            blink: self.blink,
        }
    }
}

/// The most numbers one code may carry. The longest that means anything has five.
const MAX_PARAMS: usize = 16;
/// The longest a code may be before it's given up as no code at all.
const MAX_CODE: usize = 64;

/// A code's numbers. One that's left out is `None`.
#[derive(Default)]
struct Params {
    values: [Option<u16>; MAX_PARAMS],
    count: usize,
    /// `?`, `=`, `<` or `>` came first: a code of some terminal's own.
    private: Option<u8>,
    started: bool,
}

impl Params {
    fn digit(&mut self, digit: u8) {
        self.started = true;
        if let Some(slot) = self.values.get_mut(self.count) {
            let so_far = slot.unwrap_or(0);
            *slot = Some(so_far.saturating_mul(10).saturating_add(digit as u16));
        }
    }

    fn next(&mut self) {
        self.started = true;
        self.count = (self.count + 1).min(MAX_PARAMS);
    }

    fn len(&self) -> usize {
        if self.started {
            (self.count + 1).min(MAX_PARAMS)
        } else {
            0
        }
    }

    fn get(&self, index: usize) -> Option<u16> {
        self.values.get(index).copied().flatten()
    }

    /// A count for a move: left out or 0 means 1.
    fn count_at(&self, index: usize) -> u32 {
        self.get(index).filter(|&n| n > 0).unwrap_or(1) as u32
    }
}

/// A file being played. It can stop after any number of bytes and go on later, which is how a
/// modem delivered it.
pub(crate) struct Player {
    pub canvas: Canvas,
    width: u32,
    row: u32,
    /// May be `width` for a moment: the line is full, and whatever comes next is on the next.
    column: u32,
    saved: (u32, u32),
    pen: Pen,
    ice: Option<bool>,
    lf_starts_a_line: bool,
    /// Lines of text, not a screen.
    lines: bool,
    /// How many bytes are played.
    at: usize,
    /// The end-of-file byte came.
    ended: bool,
}

impl Player {
    /// A player for all of `bytes`: whether they hold a carriage return decides what a line
    /// feed means, so it needs to see them all before the first is played.
    pub fn new(bytes: &[u8], width: u32, limits: &Limits, lines: bool) -> Player {
        let canvas = Canvas::new(width, limits, bytes.len());
        Player {
            width: canvas.width(),
            canvas,
            row: 0,
            column: 0,
            saved: (0, 0),
            pen: Pen::default(),
            ice: None,
            // No carriage return anywhere: see the module's note.
            lf_starts_a_line: !bytes.contains(&b'\r'),
            lines,
            at: 0,
            ended: false,
        }
    }

    /// How many bytes are played.
    pub fn position(&self) -> usize {
        self.at
    }

    /// Where the next character goes: column and row.
    pub fn cursor(&self) -> (u32, u32) {
        match self.column >= self.width {
            true => (0, self.row.saturating_add(1)),
            false => (self.column, self.row),
        }
    }

    /// The file switched iCE colours on or off itself so far.
    pub fn ice(&self) -> Option<bool> {
        self.ice
    }

    /// Plays on through at least `budget` more of the same `bytes` the player was made for, and
    /// never stops inside a code. `false` when there's nothing more to play.
    pub fn run(&mut self, bytes: &[u8], budget: usize) -> bool {
        let stop = self.at.saturating_add(budget);
        let mut at = self.at;
        while at < bytes.len().min(stop) && !self.canvas.spent() && !self.ended {
            let byte = bytes[at];
            // A line break on a full line, in a file of today or in plain text: it ends that
            // line, no more.
            let full = self.column == self.width;
            if full && (self.lf_starts_a_line || self.lines) && matches!(byte, b'\r' | b'\n') {
                self.column = 0;
                if byte == b'\n' {
                    self.down(1);
                }
                at += 1;
                continue;
            }
            self.wrap();
            at += 1;
            match byte {
                // End of file, as DOS saw it. A record may follow.
                0x1A => self.ended = true,
                0x1B => {
                    if bytes.get(at) == Some(&b'[') {
                        at = self.code(bytes, at + 1);
                    }
                    // Otherwise the escape is dropped and what follows is text.
                }
                b'\n' => {
                    self.down(1);
                    if self.lf_starts_a_line {
                        self.column = 0;
                    }
                }
                b'\r' => self.column = 0,
                b'\t' => self.column = ((self.column / 8 + 1) * 8).min(self.width - 1),
                // The bell rang and drew nothing. Backspace stepped back.
                0x07 => {}
                0x08 => self.column = self.column.saturating_sub(1),
                // Everything else is a picture in the DOS character set, the other controls too.
                glyph => {
                    self.canvas.set(self.column, self.row, self.pen.cell(glyph));
                    self.column += 1;
                }
            }
        }
        self.at = at;
        !(self.ended || at >= bytes.len() || self.canvas.spent())
    }

    /// A full line: the cursor is on the next one.
    fn wrap(&mut self) {
        if self.column >= self.width {
            self.column = 0;
            self.down(1);
        }
    }

    /// Down, at most to one row past the last that may exist. What's written there is dropped,
    /// and the picture is said to be cut short: better than piling it all onto the last row.
    fn down(&mut self, rows: u32) {
        self.row = self.row.saturating_add(rows).min(self.canvas.max_rows());
    }

    /// Reads one code after `ESC[` and runs it. Returns where playing goes on: after the code,
    /// or at the byte that showed it was none.
    fn code(&mut self, bytes: &[u8], from: usize) -> usize {
        let mut params = Params::default();
        for (at, &byte) in bytes.iter().enumerate().skip(from).take(MAX_CODE) {
            match byte {
                b'0'..=b'9' => params.digit(byte - b'0'),
                b';' | b':' => params.next(),
                b'?' | b'=' | b'<' | b'>' => params.private = Some(byte),
                b' '..=b'/' => {}
                b'@'..=b'~' => {
                    self.command(byte, &params);
                    return at + 1;
                }
                _ => return at,
            }
        }
        (from + MAX_CODE).min(bytes.len())
    }

    fn command(&mut self, command: u8, p: &Params) {
        if let Some(mark) = p.private {
            // SyncTERM's switch for iCE colours. Nothing else of a terminal's own is followed.
            if mark == b'?' && p.get(0) == Some(33) && matches!(command, b'h' | b'l') {
                self.ice = Some(command == b'h');
            }
            return;
        }
        let last_column = self.width - 1;
        match command {
            b'A' => self.row = self.row.saturating_sub(p.count_at(0)),
            b'B' => self.down(p.count_at(0)),
            b'C' => self.column = self.column.saturating_add(p.count_at(0)).min(last_column),
            b'D' => self.column = self.column.saturating_sub(p.count_at(0)),
            b'H' | b'f' => {
                self.row = (p.count_at(0) - 1).min(self.canvas.max_rows());
                self.column = (p.count_at(1) - 1).min(last_column);
            }
            b'J' => self.erase_screen(p.get(0).unwrap_or(0)),
            b'K' => self.erase_line(p.get(0).unwrap_or(0)),
            b'm' => self.colours(p),
            b's' => self.saved = (self.column, self.row),
            b'u' => (self.column, self.row) = self.saved,
            b't' => self.true_colour(p),
            _ => {}
        }
    }

    /// What wiping leaves: a blank in the colours of the moment, as ANSI.SYS did it.
    fn wiped(&self) -> Cell {
        Cell {
            blink: false,
            ..self.pen.cell(b' ')
        }
    }

    fn erase_screen(&mut self, what: u16) {
        match what {
            // From the cursor on: the rest of its line, and every row below goes.
            0 => {
                self.erase_line(0);
                self.canvas.cut_after(self.row);
            }
            // Up to the cursor.
            1 => {
                let wiped = self.wiped();
                self.canvas.wipe((0, 0), (self.column + 1, self.row), wiped);
            }
            // All of it, and the cursor goes home. The colours of the moment don't fill a
            // screen here, since the picture has no bottom to fill up to.
            _ => {
                self.canvas.clear();
                (self.column, self.row) = (0, 0);
            }
        }
    }

    fn erase_line(&mut self, what: u16) {
        let (from, to) = match what {
            0 => (self.column, self.width),
            1 => (0, self.column + 1),
            _ => (0, self.width),
        };
        let wiped = self.wiped();
        // A wipe in another colour than black is something to see, so it makes its row. One in
        // black only clears what's there.
        if wiped.bg != Ink::Palette(0) && self.row >= self.canvas.rows() {
            self.canvas.set(from.min(self.width - 1), self.row, wiped);
        }
        self.canvas.wipe((from, self.row), (to, self.row), wiped);
    }

    fn colours(&mut self, p: &Params) {
        if p.len() == 0 {
            self.pen = Pen::default();
            return;
        }
        let mut at = 0;
        while at < p.len() {
            let code = p.get(at).unwrap_or(0);
            at += 1;
            let pen = &mut self.pen;
            match code {
                0 => *pen = Pen::default(),
                1 => pen.bold = true,
                2 | 22 => pen.bold = false,
                5 | 6 => pen.blink = true,
                25 => pen.blink = false,
                7 => pen.inverse = true,
                27 => pen.inverse = false,
                8 => pen.hidden = true,
                28 => pen.hidden = false,
                30..=37 => (pen.fg, pen.fg_rgb) = (FROM_ANSI[code as usize - 30], None),
                39 => (pen.fg, pen.fg_rgb) = (7, None),
                40..=47 => (pen.bg, pen.bg_rgb) = (FROM_ANSI[code as usize - 40], None),
                49 => (pen.bg, pen.bg_rgb) = (0, None),
                90..=97 => (pen.fg, pen.fg_rgb) = (FROM_ANSI[code as usize - 90] | 8, None),
                100..=107 => (pen.bg, pen.bg_rgb) = (FROM_ANSI[code as usize - 100] | 8, None),
                // One of 256 colours (`38;5;n`) or any colour (`38;2;r;g;b`), as terminals of
                // today have them.
                38 | 48 => {
                    let ink = match p.get(at) {
                        Some(5) => {
                            at += 2;
                            p.get(at - 1).map(|n| palette::of_256(n.min(255) as u8))
                        }
                        Some(2) => {
                            at += 4;
                            let part = |i: usize| p.get(i).unwrap_or(0).min(255) as u8;
                            Some(Ink::Rgb([part(at - 3), part(at - 2), part(at - 1)]))
                        }
                        _ => None,
                    };
                    let (index, rgb) = match ink {
                        Some(Ink::Palette(index)) => (Some(index), None),
                        Some(Ink::Rgb(rgb)) => (None, Some(rgb)),
                        None => continue,
                    };
                    if code == 38 {
                        (pen.fg, pen.fg_rgb) = (index.unwrap_or(pen.fg), rgb);
                    } else {
                        (pen.bg, pen.bg_rgb) = (index.unwrap_or(pen.bg), rgb);
                    }
                }
                _ => {}
            }
        }
    }

    /// PabloDraw's code for any colour: `ESC[0;r;g;bt` for the background, `ESC[1;r;g;bt` for
    /// the text.
    fn true_colour(&mut self, p: &Params) {
        if p.len() != 4 {
            return;
        }
        let part = |i: usize| p.get(i).unwrap_or(0).min(255) as u8;
        let rgb = Some([part(1), part(2), part(3)]);
        match p.get(0).unwrap_or(0) {
            0 => self.pen.bg_rgb = rgb,
            1 => self.pen.fg_rgb = rgb,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;

    fn grid_of(bytes: &[u8], width: u32) -> Grid {
        play(bytes, width, &Limits::default(), false)
            .canvas
            .finish()
    }

    fn text_of(bytes: &[u8], width: u32) -> String {
        grid_of(bytes, width).text()
    }

    #[test]
    fn plain_text_fills_rows() {
        assert_eq!(text_of(b"one\r\ntwo", 80), "one\ntwo\n");
    }

    /// A full line puts the cursor on the next one at once, so a line break after it leaves an
    /// empty line, and "one up" takes that back: what art programs wrote.
    #[test]
    fn a_full_line_wraps_at_once() {
        assert_eq!(text_of(b"abcdef", 4), "abcd\nef\n");
        assert_eq!(text_of(b"abcd\r\nef", 4), "abcd\n\nef\n");
        assert_eq!(text_of(b"abcd\r\n\x1b[Aef", 4), "abcd\nef\n");
    }

    /// Only a written cell makes a row: the cursor going on after the last character doesn't.
    #[test]
    fn the_picture_ends_at_the_last_row_written() {
        assert_eq!(grid_of(b"abcd", 4).height(), 1);
        assert_eq!(grid_of(b"a\r\n\r\n\r\n", 4).height(), 1);
        assert_eq!(grid_of(b"\x1b[5;1H", 4).height(), 0);
    }

    #[test]
    fn the_cursor_moves_up_down_forward_back_and_anywhere() {
        // Down two, forward three, write, back four, up one, write.
        assert_eq!(text_of(b"\x1b[2B\x1b[3Cx\x1b[4D\x1b[Ay", 10), "\ny\n   x\n");
        // A position is row then column, counted from 1. Nothing given is the top left.
        assert_eq!(text_of(b"\x1b[2;3Hx\x1b[Hy\x1b[3fz", 10), "y\n  x\nz\n");
        // Moves stop at the edges and never wrap.
        assert_eq!(text_of(b"\x1b[99Cx\x1b[99Dy\x1b[99Az", 4), " z x\ny\n");
    }

    #[test]
    fn a_saved_place_is_come_back_to() {
        assert_eq!(text_of(b"ab\x1b[s\r\ncd\x1b[uX", 10), "abX\ncd\n");
    }

    #[test]
    fn clearing_the_screen_leaves_what_comes_after() {
        assert_eq!(text_of(b"old\r\nolder\x1b[2Jnew", 10), "new\n");
    }

    #[test]
    fn erasing_from_the_cursor_takes_the_rest() {
        assert_eq!(text_of(b"abc\r\ndef\r\nghi\x1b[2;2H\x1b[J", 10), "abc\nd\n");
        assert_eq!(text_of(b"abc\r\ndef\x1b[2;2H\x1b[1J", 10), "\n  f\n");
    }

    #[test]
    fn erasing_a_line_takes_its_end_its_start_or_all() {
        assert_eq!(text_of(b"abcdef\x1b[3D\x1b[K", 10), "abc\n");
        assert_eq!(text_of(b"abcdef\x1b[3D\x1b[1K", 10), "    ef\n");
        assert_eq!(text_of(b"abcdef\x1b[2K\r\nx", 10), "\nx\n");
    }

    /// Wiping in a colour paints the line's end in it, as a DOS prompt's blue bar did. In black
    /// it makes no row.
    #[test]
    fn a_wipe_in_a_colour_is_seen() {
        let g = grid_of(b"\x1b[44mab\x1b[K", 4);
        assert_eq!(g.cell(3, 0).bg, Ink::Palette(1));
        let g = grid_of(b"\x1b[3;1H\x1b[44m\x1b[K", 4);
        assert_eq!(g.height(), 3);
        assert_eq!(g.cell(0, 2).bg, Ink::Palette(1));
        assert_eq!(grid_of(b"\x1b[3;1H\x1b[K", 4).height(), 0);
    }

    #[test]
    fn colours_are_dos_colours_and_bold_is_bright() {
        let g = grid_of(b"\x1b[31;44mr\x1b[1mR\x1b[0md\x1b[1;5;33mY\x1b[22;25my", 80);
        let cell = |column| g.cell(column, 0);
        assert_eq!((cell(0).fg, cell(0).bg), (Ink::Palette(4), Ink::Palette(1)));
        assert_eq!(cell(1).fg, Ink::Palette(12));
        assert_eq!(
            cell(2),
            Cell {
                glyph: b'd' as u16,
                ..Cell::BLANK
            }
        );
        assert_eq!((cell(3).fg, cell(3).blink), (Ink::Palette(14), true));
        assert_eq!((cell(4).fg, cell(4).blink), (Ink::Palette(6), false));
        // No numbers at all is a reset too.
        assert_eq!(
            grid_of(b"\x1b[31mx\x1b[my", 80).cell(1, 0).fg,
            Ink::Palette(7)
        );
    }

    /// Blink stays a mark of its own: whether it blinks or brightens the background is the
    /// drawing's choice.
    #[test]
    fn blink_is_kept_beside_the_background() {
        let cell = grid_of(b"\x1b[5;41mx", 80).cell(0, 0);
        assert_eq!((cell.bg, cell.blink), (Ink::Palette(4), true));
    }

    #[test]
    fn inverse_swaps_the_colours_and_hidden_hides() {
        let cell = grid_of(b"\x1b[1;33;44;7mx", 80).cell(0, 0);
        assert_eq!((cell.fg, cell.bg), (Ink::Palette(9), Ink::Palette(6)));
        let cell = grid_of(b"\x1b[33;44;8mx", 80).cell(0, 0);
        assert_eq!(cell.fg, cell.bg);
    }

    #[test]
    fn bright_codes_256_colours_and_any_colour() {
        let g = grid_of(
            b"\x1b[91;104ma\x1b[38;5;196;48;5;4mb\x1b[38;2;1;2;3;48;2;4;5;6mc\x1b[39;49md",
            80,
        );
        let inks = |column| (g.cell(column, 0).fg, g.cell(column, 0).bg);
        assert_eq!(inks(0), (Ink::Palette(12), Ink::Palette(9)));
        assert_eq!(inks(1), (Ink::Rgb([255, 0, 0]), Ink::Palette(1)));
        assert_eq!(inks(2), (Ink::Rgb([1, 2, 3]), Ink::Rgb([4, 5, 6])));
        assert_eq!(inks(3), (Ink::Palette(7), Ink::Palette(0)));
    }

    /// PabloDraw's own code: 0 is the background, 1 the text, and a plain colour code afterwards
    /// takes over again.
    #[test]
    fn pablodraws_colours() {
        let g = grid_of(
            b"\x1b[1;10;20;30t\x1b[0;40;50;60ta\x1b[32mb\x1b[0mc\x1b[1;2;3td",
            80,
        );
        let inks = |column| (g.cell(column, 0).fg, g.cell(column, 0).bg);
        assert_eq!(inks(0), (Ink::Rgb([10, 20, 30]), Ink::Rgb([40, 50, 60])));
        assert_eq!(inks(1), (Ink::Palette(2), Ink::Rgb([40, 50, 60])));
        assert_eq!(inks(2), (Ink::Palette(7), Ink::Palette(0)));
        // Three numbers aren't a colour.
        assert_eq!(inks(3), (Ink::Palette(7), Ink::Palette(0)));
    }

    #[test]
    fn the_end_of_file_byte_ends_the_picture() {
        assert_eq!(text_of(b"art\x1aSAUCE00 and more", 80), "art\n");
    }

    #[test]
    fn controls_are_pictures_but_bell_backspace_and_tab() {
        let g = grid_of(b"\x01\x0f\x07\x10", 80);
        assert_eq!(g.text(), "☺☼►\n");
        assert_eq!(text_of(b"ab\x08c", 80), "ac\n");
        let tabbed = format!("a{}b{}c\n", " ".repeat(7), " ".repeat(15));
        assert_eq!(text_of(b"a\tb\t\tc", 80), tabbed);
        // A tab stops at the last column.
        assert_eq!(text_of(b"abc\tx", 6), "abc  x\n");
    }

    #[test]
    fn a_lone_escape_is_dropped_and_other_codes_do_nothing() {
        assert_eq!(
            text_of(b"a\x1bb\x1b[7h\x1b[?7hc\x1b[5nd\x1b[=3he", 80),
            "abcde\n"
        );
        // A code that never ends isn't one: after 64 bytes the text goes on.
        let mut long = b"a\x1b[".to_vec();
        long.extend([b'1'; 70]);
        long.push(b'x');
        assert_eq!(text_of(&long, 80), "a111111x\n");
        // A control in the middle ends it too, and is played itself.
        assert_eq!(text_of(b"a\x1b[12\r\nb", 80), "a\nb\n");
        // Cut off at the end of the file.
        assert_eq!(text_of(b"a\x1b[1;3", 80), "a\n");
    }

    #[test]
    fn a_file_may_switch_ice_colours_itself() {
        assert_eq!(
            play(b"\x1b[?33hx", 80, &Limits::default(), false).ice,
            Some(true)
        );
        assert_eq!(
            play(b"\x1b[?33lx", 80, &Limits::default(), false).ice,
            Some(false)
        );
        assert_eq!(play(b"\x1b[33hx", 80, &Limits::default(), false).ice, None);
    }

    /// Without any carriage return the file is from a system of today: a line feed starts a
    /// line, and doesn't double after a full one.
    #[test]
    fn line_feeds_alone_start_lines() {
        assert_eq!(text_of(b"one\ntwo\n", 80), "one\ntwo\n");
        assert_eq!(text_of(b"abcd\nef\n", 4), "abcd\nef\n");
        // With carriage returns in the file, a line feed only goes down.
        assert_eq!(text_of(b"ab\ncd\r\nef", 80), "ab\n  cd\nef\n");
    }

    /// Plain text is lines: one that fills the width is followed by the next, not by an empty
    /// one, whatever its line breaks are.
    #[test]
    fn plain_text_has_no_empty_line_after_a_full_one() {
        let lines = |bytes: &[u8]| {
            play(bytes, 4, &Limits::default(), true)
                .canvas
                .finish()
                .text()
        };
        assert_eq!(lines(b"abcd\r\nef\r\n"), "abcd\nef\n");
        assert_eq!(lines(b"abcd\nef\n"), "abcd\nef\n");
        assert_eq!(lines(b"abcd\r\n\r\nef"), "abcd\n\nef\n");
        // A longer line still wraps.
        assert_eq!(lines(b"abcdef\r\ngh"), "abcd\nef\ngh\n");
    }

    /// Played a few bytes at a time, it's the same picture in the end, and no code is cut.
    #[test]
    fn playing_in_pieces_comes_to_the_same() {
        let file = b"\x1b[2J\x1b[1;33;44mone\r\n\x1b[s\x1b[5;10H\xdb\xb0\x1b[u\x1b[Ktwo\x1b[38;5;196m!\x1atail";
        let whole = grid_of(file, 20);
        for step in [1, 2, 3, 7, 1000] {
            let mut player = Player::new(file, 20, &Limits::default(), false);
            let mut rounds = 0;
            while player.run(file, step) {
                rounds += 1;
                assert!(rounds < 1000);
            }
            // It stopped at the end-of-file byte, not at the end of the bytes.
            assert_eq!(player.position(), file.len() - 4, "step {step}");
            assert_eq!(player.canvas.finish(), whole, "step {step}");
        }
    }

    #[test]
    fn the_cursor_is_where_the_next_character_goes() {
        let mut player = Player::new(b"abcd", 4, &Limits::default(), false);
        assert_eq!(player.cursor(), (0, 0));
        player.run(b"abcd", 2);
        assert_eq!((player.cursor(), player.position()), ((2, 0), 2));
        // After a full line it's on the next one.
        assert!(!player.run(b"abcd", 2));
        assert_eq!(player.cursor(), (0, 1));
    }

    /// A few bytes that ask for a row far away get a picture cut short, not a huge one.
    #[test]
    fn a_row_past_the_limit_is_not_made() {
        let limits = Limits {
            max_cells: 800,
            ..Limits::default()
        };
        let played = play(b"a\x1b[10;1Hb\x1b[Ac", 80, &limits, false);
        assert_eq!(played.canvas.rows(), 10);
        assert!(!played.canvas.cut_short);
        // Further down than any row may be: what's written there is dropped.
        let played = play(b"a\x1b[60000;1Hb\x1b[9999Bc\x1b[1;2Hd", 80, &limits, false);
        assert!(played.canvas.cut_short);
        assert_eq!(played.canvas.finish().text(), "ad\n");
        // A long file fills the rows there are and stops, without piling up on the last one.
        let mut long = vec![b'x'; 800];
        long.extend([b'y'; 100]);
        let played = play(&long, 80, &limits, false);
        assert!(played.canvas.cut_short);
        let grid = played.canvas.finish();
        assert_eq!(grid.height(), 10);
        assert!(!grid.text().contains('y'));
    }

    /// Jumping far down, writing and clearing, a thousand times over in a small file: the work
    /// is counted, and playing stops.
    #[test]
    fn clearing_over_and_over_runs_out_of_work() {
        let limits = Limits {
            max_cells: 80_000,
            ..Limits::default()
        };
        let bytes = b"\x1b[1000;1Hx\x1b[2J".repeat(1000);
        let played = play(&bytes, 80, &limits, false);
        assert!(played.canvas.cut_short);
    }
}
