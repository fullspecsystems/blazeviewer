//! **BinaryText** (`.bin`): a screen's memory written out, a character and an attribute byte for
//! each cell, with no header at all. The width is in the SAUCE record if there is one, and 160
//! columns otherwise, which is what nearly all of them are.

use crate::grid::{Canvas, Cell};
use crate::{Error, Limits};

/// The width without a record: two screens side by side.
pub const USUAL_WIDTH: u32 = 160;

/// Reads `body`, the file without its record.
pub(crate) fn read(body: &[u8], width: u32, limits: &Limits) -> Result<Canvas, Error> {
    // Cells come in pairs, so an odd length with an end-of-file byte last means the byte was
    // added. With an even length that byte is a cell's colours.
    let body = match body {
        [pairs @ .., 0x1A] if pairs.len().is_multiple_of(2) => pairs,
        _ => body,
    };
    let cells = body.len() / 2;
    if cells == 0 {
        return Err(Error::Empty);
    }
    let width = width.clamp(1, limits.max_columns);
    let rows = cells.div_ceil(width as usize);
    if rows.saturating_mul(width as usize) > limits.max_cells {
        return Err(Error::TooLarge);
    }
    let mut canvas = Canvas::new(width, limits, body.len());
    for (at, pair) in body.chunks_exact(2).enumerate() {
        let (column, row) = (at % width as usize, at / width as usize);
        let cell = Cell::from_attribute(pair[0] as u16, pair[1]);
        canvas.set(column as u32, row as u32, cell);
    }
    Ok(canvas)
}

/// Whether a `.bin` looks like BinaryText and not like one of the many other things with that
/// ending. Only for files without a record: with one, the record says. It must be:
///
/// - whole rows of 160 columns, and no more than a long picture of them;
/// - mostly what such pictures are mostly made of: at least half the cells are blanks, blocks
///   or shades. Text has a blank in one cell of ten, and a program in one of a hundred;
/// - something to see: not blanks on black alone, as a file of zeros would be;
/// - drawn with what such pictures are drawn with: of the characters that aren't blank, nine in
///   ten are letters, lines, blocks or shades.
pub fn looks_like_binary_text(bytes: &[u8]) -> bool {
    const ROW: usize = USUAL_WIDTH as usize * 2;
    if bytes.is_empty() || !bytes.len().is_multiple_of(ROW) || bytes.len() > 4000 * ROW {
        return false;
    }
    let (mut ground, mut seen, mut drawn, mut usual) = (0usize, 0usize, 0usize, 0usize);
    for pair in bytes.chunks_exact(2) {
        let blank = matches!(pair[0], 0 | b' ');
        ground += (blank || matches!(pair[0], 0xB0..=0xB2 | 0xDB..=0xDF)) as usize;
        if !blank {
            drawn += 1;
            usual += matches!(pair[0], b'!'..=b'~' | 0xB0..=0xDF) as usize;
        }
        // A blank shows too when its background isn't black.
        seen += (!blank || pair[1] & 0x70 != 0) as usize;
    }
    let cells = bytes.len() / 2;
    ground * 2 >= cells && seen * 100 >= cells && usual * 10 >= drawn * 9
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Ink;

    #[test]
    fn cells_are_a_character_and_its_colours() {
        // 'A' yellow on blue, and a blinking red block on black.
        let grid = read(b"A\x1e\xdb\x84", 2, &Limits::default())
            .unwrap()
            .finish();
        assert_eq!((grid.width(), grid.height()), (2, 1));
        let a = grid.cell(0, 0);
        assert_eq!(
            (a.glyph, a.fg, a.bg, a.blink),
            (0x41, Ink::Palette(14), Ink::Palette(1), false)
        );
        let block = grid.cell(1, 0);
        assert_eq!(
            (block.glyph, block.fg, block.bg, block.blink),
            (0xDB, Ink::Palette(4), Ink::Palette(0), true)
        );
    }

    #[test]
    fn rows_are_as_wide_as_told_and_the_last_may_be_short() {
        let grid = read(&[b'x', 7].repeat(5), 2, &Limits::default())
            .unwrap()
            .finish();
        assert_eq!((grid.width(), grid.height()), (2, 3));
        assert_eq!(grid.text(), "xx\nxx\nx\n");
    }

    /// The end-of-file byte before a record is taken off only where it can't be a cell's half.
    #[test]
    fn a_trailing_end_of_file_byte_is_told_from_a_colour() {
        let grid = read(b"a\x07b\x07\x1a", 2, &Limits::default())
            .unwrap()
            .finish();
        assert_eq!(grid.text(), "ab\n");
        let grid = read(b"a\x07b\x1a", 2, &Limits::default()).unwrap().finish();
        assert_eq!(grid.cell(1, 0).fg, Ink::Palette(10));
        // A lone odd byte that isn't one is simply left over.
        assert_eq!(
            read(b"a\x07b", 2, &Limits::default())
                .unwrap()
                .finish()
                .text(),
            "a\n"
        );
    }

    #[test]
    fn nothing_and_too_much_are_refused() {
        assert_eq!(read(b"", 160, &Limits::default()).err(), Some(Error::Empty));
        assert_eq!(
            read(b"a", 160, &Limits::default()).err(),
            Some(Error::Empty)
        );
        let limits = Limits {
            max_cells: 100,
            ..Limits::default()
        };
        assert_eq!(read(&[0; 400], 160, &limits).err(), Some(Error::TooLarge));
        assert!(read(&[0; 200], 50, &limits).is_ok());
    }

    #[test]
    fn a_picture_of_blocks_looks_like_binary_text_and_other_files_do_not() {
        let mut art = Vec::new();
        for i in 0..320 {
            art.extend([[0xDB, 0x20, 0xB1, b'a'][i % 4], 0x1F]);
        }
        assert!(looks_like_binary_text(&art));
        // Mostly empty, with a little drawn on it.
        let mut sparse = [b' ', 0x07].repeat(3200);
        sparse[..200].copy_from_slice(&[0xDC, 0x0E].repeat(100));
        assert!(looks_like_binary_text(&sparse));
        // Blanks alone show too, on a coloured ground.
        assert!(looks_like_binary_text(&[b' ', 0x47].repeat(160)));
        // Not whole rows.
        assert!(!looks_like_binary_text(&art[..art.len() - 2]));
        assert!(!looks_like_binary_text(b""));
        // Nothing to see: zeros, as much of a program's or a disc's file is. And all ones, as
        // an erased chip reads.
        assert!(!looks_like_binary_text(&[0u8; 3200]));
        assert!(!looks_like_binary_text(&[0xFF; 3200]));
        // Plain text under the wrong name: letters in every cell and every colour.
        let text = b"The quick brown fox jumps over the lazy dog. ".repeat(72);
        assert!(!looks_like_binary_text(&text[..3200]));
        // Whole rows of something else: every byte value in turn.
        let other: Vec<u8> = (0..6400u32).map(|i| (i * 7 % 251) as u8).collect();
        assert!(!looks_like_binary_text(&other));
        // Half zeros and half of that, as a program padded out is.
        let mut padded = vec![0u8; 6400];
        padded[..3200].copy_from_slice(&other[..3200]);
        assert!(!looks_like_binary_text(&padded));
        // As large as a disc image.
        assert!(!looks_like_binary_text(&vec![0x20; 320 * 4001]));
    }
}
