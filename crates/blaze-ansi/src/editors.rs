//! The files of three drawing programs. Each is a screen's cells with something of its own:
//!
//! - **Artworx** (`.adf`): a palette and a font, then a character and an attribute for each
//!   cell of 80 columns. Nothing but its version byte says what it is.
//! - **iCE Draw** (`.idf`): cells in runs, then a font and a palette at the end.
//! - **TundraDraw** (`.tnd`): characters with colours of 24 bits, and jumps to a place.
//!
//! Artworx and iCE Draw paint with sixteen colours of their own, so the attribute's top bit is
//! a bright background in them (iCE colours) and nothing blinks.

use crate::font::Font;
use crate::grid::{Canvas, Cell, Ink};
use crate::palette::{self, Palette};
use crate::{Error, Limits};

/// What such a file holds: its cells, and the font and colours it brings.
pub(crate) struct Drawn {
    pub canvas: Canvas,
    pub font: Option<Font>,
    pub palette: Option<Palette>,
}

/// An Artworx file before its cells: a version byte, 64 colours and a font of 256 by 16.
const ADF_COLOURS: usize = 64 * 3;
const FONT: usize = 256 * 16;
const ADF_CELLS: usize = 1 + ADF_COLOURS + FONT;
/// An Artworx file is as wide as the screen it was drawn on.
const ADF_COLUMNS: u32 = 80;
/// Which of an EGA's 64 colours the 16 of a text screen are.
const EGA: [usize; 16] = [0, 1, 2, 3, 4, 5, 20, 7, 56, 57, 58, 59, 60, 61, 62, 63];

/// Whether `head`, a file's first 193 bytes or more, begins as an Artworx file does: version 1
/// and 64 colours of six bits. An Amiga disk image has the same ending and begins otherwise.
pub fn is_adf(head: &[u8]) -> bool {
    head.len() > ADF_COLOURS
        && head[0] == 1
        && head[1..=ADF_COLOURS].iter().all(|&level| level < 64)
}

/// Reads an Artworx file, without its record.
pub(crate) fn read_adf(body: &[u8], limits: &Limits) -> Result<Drawn, Error> {
    if !is_adf(body) || body.len() < ADF_CELLS {
        return Err(Error::Malformed("not an Artworx file"));
    }
    // Its rows are 80 columns, whatever is allowed.
    if limits.max_columns < ADF_COLUMNS {
        return Err(Error::TooLarge);
    }
    let mut colours = palette::VGA;
    for (colour, &of_64) in colours.iter_mut().zip(&EGA) {
        let at = 1 + of_64 * 3;
        *colour = [body[at], body[at + 1], body[at + 2]].map(palette::from_six_bits);
    }
    let font = Font::from_table(16, &body[1 + ADF_COLOURS..ADF_CELLS]);
    let cells = &body[ADF_CELLS..];
    // Cells come in pairs, so a single byte left over at the end is the end-of-file mark.
    let cells = match cells {
        [pairs @ .., 0x1A] if pairs.len().is_multiple_of(2) => pairs,
        _ => cells,
    };
    let canvas = pairs(cells, ADF_COLUMNS, limits, body.len())?;
    Ok(Drawn {
        canvas,
        font,
        palette: Some(colours),
    })
}

/// A character and an attribute for each cell, row after row.
fn pairs(cells: &[u8], width: u32, limits: &Limits, input: usize) -> Result<Canvas, Error> {
    let count = cells.len() / 2;
    if count == 0 {
        return Err(Error::Empty);
    }
    if count
        .div_ceil(width as usize)
        .saturating_mul(width as usize)
        > limits.max_cells
    {
        return Err(Error::TooLarge);
    }
    let mut canvas = Canvas::new(width, limits, input);
    for (at, pair) in cells.chunks_exact(2).enumerate() {
        let (column, row) = (at % width as usize, at / width as usize);
        canvas.set(
            column as u32,
            row as u32,
            Cell::from_attribute(pair[0] as u16, pair[1]),
        );
    }
    Ok(canvas)
}

/// How an iCE Draw file begins. Then come four numbers, of which the third is its last column.
const IDF_MAGIC: &[u8; 4] = b"\x041.4";
const IDF_HEADER: usize = 12;
/// At its end: a font of 256 by 16 and 16 colours.
const IDF_TAIL: usize = FONT + 16 * 3;

/// Whether `bytes` begin as an iCE Draw file does.
pub fn is_idf(bytes: &[u8]) -> bool {
    bytes.starts_with(IDF_MAGIC)
}

/// Reads an iCE Draw file, without its record.
pub(crate) fn read_idf(body: &[u8], limits: &Limits) -> Result<Drawn, Error> {
    if !is_idf(body) {
        return Err(Error::Malformed("not an iCE Draw file"));
    }
    // Everything in it comes in pairs, so a single byte more at the end is the end-of-file mark.
    let body = match body {
        [rest @ .., 0x1A] if rest.len().is_multiple_of(2) => rest,
        _ => body,
    };
    if body.len() < IDF_HEADER + IDF_TAIL {
        return Err(Error::Malformed("an iCE Draw file without its font"));
    }
    let width = u16::from_le_bytes([body[8], body[9]]) as u32 + 1;
    if width > limits.max_columns {
        return Err(Error::TooLarge);
    }
    let tail = body.len() - IDF_TAIL;
    let font = Font::from_table(16, &body[tail..tail + FONT]);
    let mut colours = palette::VGA;
    for (colour, rgb) in colours.iter_mut().zip(body[tail + FONT..].chunks_exact(3)) {
        *colour = [rgb[0], rgb[1], rgb[2]].map(palette::from_six_bits);
    }

    let mut canvas = Canvas::new(width, limits, body.len());
    let most = canvas.max_rows() as u64 * width as u64;
    let mut at = 0u64;
    let mut put = |canvas: &mut Canvas, character: u8, attribute: u8| {
        let (column, row) = (at % width as u64, at / width as u64);
        canvas.set(
            column as u32,
            row as u32,
            Cell::from_attribute(character as u16, attribute),
        );
        at += 1;
        // Full, or out of the work one file may ask for: the rest is left out.
        at < most && !canvas.spent()
    };
    let mut words = body[IDF_HEADER..tail].chunks_exact(2);
    'cells: while let Some(word) = words.next() {
        // The word 1 (a face in black on black, which nobody draws) starts a run: how many,
        // then the cell that's repeated. The count is a word of which only the low byte
        // counts, as the other readers of these files have it (libansilove, Image::TextMode).
        let (count, cell) = if word == [1, 0] {
            let (Some(count), Some(cell)) = (words.next(), words.next()) else {
                canvas.cut_short = true;
                break;
            };
            (count[0], cell)
        } else {
            (1, word)
        };
        for left in (0..count).rev() {
            if !put(&mut canvas, cell[0], cell[1]) {
                canvas.cut_short |= left > 0 || words.len() > 0;
                break 'cells;
            }
        }
    }
    Ok(Drawn {
        canvas,
        font,
        palette: Some(colours),
    })
}

/// How a TundraDraw file begins: its version, 24, and its name.
const TUNDRA_MAGIC: &[u8; 9] = b"\x18TUNDRA24";

/// Whether `bytes` begin as a TundraDraw file does.
pub fn is_tundra(bytes: &[u8]) -> bool {
    bytes.starts_with(TUNDRA_MAGIC)
}

/// Reads a TundraDraw file, without its record, into a grid `width` columns wide.
///
/// Four bytes mean something other than a character: 1 jumps to a row and a column (four
/// bytes each, high byte first), 2 is a character with a new colour, 4 one with a new
/// background, and 6 one with both. A colour is four bytes, of which the last three are red,
/// green and blue. Every other byte is a character in the colours of the moment.
pub(crate) fn read_tundra(body: &[u8], width: u32, limits: &Limits) -> Result<Drawn, Error> {
    if !is_tundra(body) {
        return Err(Error::Malformed("not a TundraDraw file"));
    }
    let width = width.clamp(1, limits.max_columns);
    let mut canvas = Canvas::new(width, limits, body.len());
    let (mut column, mut row) = (0u32, 0u32);
    let mut cell = Cell::BLANK;
    let mut rest = &body[TUNDRA_MAGIC.len()..];
    let number = |four: &[u8]| u32::from_be_bytes([four[0], four[1], four[2], four[3]]);
    let colour = |four: &[u8]| Ink::Rgb([four[1], four[2], four[3]]);
    while let Some((&code, after)) = rest.split_first() {
        let needs = match code {
            1 => 8,
            2 | 4 => 5,
            6 => 9,
            _ => 0,
        };
        if after.len() < needs {
            // A command that's cut off, or the end-of-file mark before a record.
            canvas.cut_short = true;
            break;
        }
        let (command, after) = after.split_at(needs);
        rest = after;
        let character = match code {
            1 => {
                (row, column) = (number(&command[..4]), number(&command[4..]));
                continue;
            }
            2 => {
                cell.fg = colour(&command[1..5]);
                command[0]
            }
            4 => {
                cell.bg = colour(&command[1..5]);
                command[0]
            }
            6 => {
                cell.fg = colour(&command[1..5]);
                cell.bg = colour(&command[5..9]);
                command[0]
            }
            character => character,
        };
        if column >= width {
            (column, row) = (0, row.saturating_add(1));
        }
        cell.glyph = character as u16;
        canvas.set(column, row, cell);
        column += 1;
        if canvas.spent() {
            break;
        }
    }
    Ok(Drawn {
        canvas,
        font: None,
        palette: None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An Artworx file: version 1, the EGA's 64 colours with `dac` for the 16 that are used,
    /// a font whose every letter is `rows`, and `cells`.
    pub(crate) fn adf(dac: &[[u8; 3]; 16], rows: [u8; 16], cells: &[u8]) -> Vec<u8> {
        let mut file = vec![1u8];
        let mut colours = [[0u8; 3]; 64];
        for (rgb, &of_64) in dac.iter().zip(&EGA) {
            colours[of_64] = *rgb;
        }
        file.extend(colours.iter().flatten());
        for _ in 0..256 {
            file.extend(rows);
        }
        file.extend(cells);
        file
    }

    /// An iCE Draw file `width` columns wide: `data` as it stands, a font whose every letter
    /// is `rows`, and `colours`.
    pub(crate) fn idf(width: u16, data: &[u8], rows: [u8; 16], colours: &[[u8; 3]; 16]) -> Vec<u8> {
        let mut file = IDF_MAGIC.to_vec();
        for number in [0, 0, width - 1, 0] {
            file.extend(number.to_le_bytes());
        }
        file.extend(data);
        for _ in 0..256 {
            file.extend(rows);
        }
        file.extend(colours.iter().flatten());
        file
    }

    const GREYS: [[u8; 3]; 16] = {
        let mut greys = [[0u8; 3]; 16];
        let mut i = 0;
        while i < 16 {
            greys[i] = [i as u8 * 4, i as u8 * 4, 63];
            i += 1;
        }
        greys
    };

    #[test]
    fn an_artworx_file_brings_its_colours_and_its_font() {
        let mut cells = [b' ', 0x07].repeat(80);
        cells.extend([b'A', 0x1E, 0xDB, 0xF4]);
        let drawn = read_adf(&adf(&GREYS, [0xAA; 16], &cells), &Limits::default()).unwrap();
        let grid = drawn.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (80, 2));
        // 'A' yellow on blue, and a block with the top bit set: red on what becomes white.
        let a = grid.cell(0, 1);
        assert_eq!(
            (a.glyph, a.fg, a.bg),
            (0x41, Ink::Palette(14), Ink::Palette(1))
        );
        let block = grid.cell(1, 1);
        assert_eq!(
            (block.fg, block.bg, block.blink),
            (Ink::Palette(4), Ink::Palette(7), true)
        );
        // Six bits become eight: 4 is 16, 63 is 255. Colour 6 is the EGA's twentieth.
        let colours = drawn.palette.unwrap();
        assert_eq!(colours[1], [16, 16, 255]);
        assert_eq!(colours[6], [97, 97, 255]);
        assert_eq!(colours[15], [243, 243, 255]);
        let font = drawn.font.unwrap();
        assert_eq!((font.height(), font.glyph(0x41, false)[0]), (16, 0xAA));
    }

    #[test]
    fn only_a_file_that_begins_like_one_is_artworx() {
        let good = adf(&GREYS, [0; 16], &[b'x', 7]);
        assert!(is_adf(&good));
        assert!(is_adf(&good[..193]), "the first 193 bytes say it");
        assert!(!is_adf(&good[..192]));
        // An Amiga disk begins with "DOS", and a colour can't be more than 63.
        assert!(!is_adf(b"DOS\0 and so on, for 880 KB"));
        let mut loud = good.clone();
        loud[100] = 64;
        assert!(!is_adf(&loud));
        // Without a cell there's nothing to show, and without its font it isn't one.
        let none = read_adf(&good[..ADF_CELLS], &Limits::default());
        assert_eq!(none.err(), Some(Error::Empty));
        let short = read_adf(&good[..2000], &Limits::default());
        assert!(matches!(short.err(), Some(Error::Malformed(_))));
    }

    #[test]
    fn an_artworx_files_end_of_file_mark_is_no_cell() {
        let marked = adf(&GREYS, [0; 16], &[b'x', 7, b'y', 7, 0x1A]);
        let grid = read_adf(&marked, &Limits::default())
            .unwrap()
            .canvas
            .finish();
        assert_eq!(grid.cell(1, 0).glyph, b'y' as u16);
        assert_eq!(grid.cell(2, 0), Cell::BLANK);
        // With an even count the byte is a cell's character.
        let pair = adf(&GREYS, [0; 16], &[b'x', 7, 0x1A, 7]);
        let grid = read_adf(&pair, &Limits::default()).unwrap().canvas.finish();
        assert_eq!(grid.cell(1, 0).glyph, 0x1A);
    }

    #[test]
    fn an_ice_draw_file_has_runs_and_its_width() {
        // Two cells as they are, a run of five, and one more: eight cells in rows of four.
        let data = [b'a', 0x07, b'b', 0x1F, 1, 0, 5, 9, 0xDB, 0xC4, b'z', 0x02];
        let drawn = read_idf(&idf(4, &data, [0x18; 16], &GREYS), &Limits::default()).unwrap();
        assert!(!drawn.canvas.cut_short);
        let grid = drawn.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (4, 2));
        assert_eq!(grid.text(), "ab██\n███z\n");
        let run = grid.cell(3, 0);
        assert_eq!(
            (run.fg, run.bg, run.blink),
            (Ink::Palette(4), Ink::Palette(4), true)
        );
        assert_eq!(grid.cell(3, 1).fg, Ink::Palette(2));
        // Its colours are in order, and its font is its own.
        let colours = drawn.palette.unwrap();
        assert_eq!((colours[0], colours[2]), ([0, 0, 255], [32, 32, 255]));
        assert_eq!(drawn.font.unwrap().glyph(b'a' as u16, false)[15], 0x18);
    }

    /// A face is a character like any other unless it's black on black.
    #[test]
    fn a_face_with_a_colour_is_a_face() {
        let data = [1, 0x0E, b'b', 0x07];
        let grid = read_idf(&idf(2, &data, [0; 16], &GREYS), &Limits::default())
            .unwrap()
            .canvas
            .finish();
        assert_eq!(
            (grid.cell(0, 0).glyph, grid.cell(0, 0).fg),
            (1, Ink::Palette(14))
        );
        assert_eq!(grid.cell(1, 0).glyph, b'b' as u16);
    }

    #[test]
    fn an_ice_draw_file_thats_cut_off_shows_what_it_has() {
        // A run without its cell.
        let data = [b'a', 0x07, 1, 0, 9, 0];
        let drawn = read_idf(&idf(4, &data, [0; 16], &GREYS), &Limits::default()).unwrap();
        assert!(drawn.canvas.cut_short);
        assert_eq!(drawn.canvas.finish().text(), "a\n");
        // Without its font and colours it isn't one, and nor is another file.
        let headless = read_idf(&idf(4, &data, [0; 16], &GREYS)[..2000], &Limits::default());
        assert!(matches!(headless.err(), Some(Error::Malformed(_))));
        assert!(!is_idf(b"\x041.3 something else"));
        // An end-of-file mark after the colours doesn't move them.
        let mut marked = idf(2, &[b'a', 0x07], [0; 16], &GREYS);
        marked.push(0x1A);
        let drawn = read_idf(&marked, &Limits::default()).unwrap();
        assert_eq!(drawn.palette.unwrap()[15], [243, 243, 255]);
    }

    /// A run asks for up to 255 cells with six bytes. A file of them is stopped at the limit,
    /// without going through every one it asks for. The count's high byte doesn't count.
    #[test]
    fn runs_stop_at_the_limit() {
        let limits = Limits {
            max_cells: 1000,
            max_columns: 4096,
        };
        let data = [1, 0, 0xFF, 0xFF, b'x', 0x07].repeat(50_000);
        let started = std::time::Instant::now();
        let drawn = read_idf(&idf(80, &data, [0; 16], &GREYS), &limits).unwrap();
        assert!(drawn.canvas.cut_short);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        let grid = drawn.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (80, 12));
        // Wider than allowed is refused before anything is made.
        let wide = read_idf(&idf(5000, &data[..6], [0; 16], &GREYS), &Limits::default());
        assert_eq!(wide.err(), Some(Error::TooLarge));
    }

    /// A TundraDraw file from its commands.
    pub(crate) fn tundra(commands: &[u8]) -> Vec<u8> {
        [TUNDRA_MAGIC.as_slice(), commands].concat()
    }

    #[test]
    fn a_tundra_file_has_colours_of_its_own_and_jumps() {
        let mut commands = Vec::new();
        // 'A' in orange, 'B' the same on navy, plain 'C', then to row 2, column 5 for a 'D'
        // with both colours new.
        commands.extend([2, b'A', 0, 255, 128, 0]);
        commands.extend([4, b'B', 0, 0, 0, 128]);
        commands.push(b'C');
        commands.extend([1, 0, 0, 0, 2, 0, 0, 0, 5]);
        commands.extend([6, b'D', 0, 1, 2, 3, 0, 4, 5, 6]);
        let drawn = read_tundra(&tundra(&commands), 80, &Limits::default()).unwrap();
        assert!(!drawn.canvas.cut_short);
        assert!(drawn.font.is_none() && drawn.palette.is_none());
        let grid = drawn.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (80, 3));
        let (a, b, c, d) = (
            grid.cell(0, 0),
            grid.cell(1, 0),
            grid.cell(2, 0),
            grid.cell(5, 2),
        );
        assert_eq!(
            (a.glyph, a.fg, a.bg),
            (0x41, Ink::Rgb([255, 128, 0]), Ink::Palette(0))
        );
        assert_eq!(
            (b.fg, b.bg),
            (Ink::Rgb([255, 128, 0]), Ink::Rgb([0, 0, 128]))
        );
        assert_eq!((c.glyph, c.fg, c.bg), (0x43, b.fg, b.bg));
        assert_eq!(
            (d.glyph, d.fg, d.bg),
            (0x44, Ink::Rgb([1, 2, 3]), Ink::Rgb([4, 5, 6]))
        );
        assert!(!a.blink && !d.blink);
    }

    /// The character that comes with a colour may be any, also one that would be a command
    /// by itself. Text wraps at the grid's width.
    #[test]
    fn a_tundra_files_characters_wrap_and_may_be_any() {
        let mut commands = vec![2, 1, 0, 9, 9, 9];
        commands.extend(b"abc");
        let grid = read_tundra(&tundra(&commands), 2, &Limits::default())
            .unwrap()
            .canvas
            .finish();
        assert_eq!((grid.width(), grid.height()), (2, 2));
        assert_eq!(grid.cell(0, 0).glyph, 1);
        assert_eq!(
            [
                grid.cell(1, 0).glyph,
                grid.cell(0, 1).glyph,
                grid.cell(1, 1).glyph
            ],
            [b'a' as u16, b'b' as u16, b'c' as u16]
        );
    }

    #[test]
    fn a_tundra_file_thats_cut_off_or_jumps_too_far_shows_what_it_has() {
        // A colour without its last bytes.
        let drawn = read_tundra(&tundra(&[b'a', 6, b'b', 0, 1]), 80, &Limits::default()).unwrap();
        assert!(drawn.canvas.cut_short);
        assert_eq!(drawn.canvas.finish().text(), "a\n");
        // A jump past every limit: the character there is dropped, and nothing is allocated.
        let mut far = vec![b'a', 1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        far.push(b'b');
        let drawn = read_tundra(&tundra(&far), 80, &Limits::default()).unwrap();
        assert!(drawn.canvas.cut_short);
        assert_eq!(drawn.canvas.finish().height(), 1);
        assert!(!is_tundra(b"\x18TUNDRA25"));
        assert!(read_tundra(b"\x18TUNDRA2", 80, &Limits::default()).is_err());
    }
}
