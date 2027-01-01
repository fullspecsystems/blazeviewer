//! **XBIN** (`.xb`): a BinaryText with a header that says its size, and that may bring its own
//! palette and font and pack its cells.
//!
//! ```text
//! "XBIN" 0x1A  width:u16  height:u16  font height:u8  flags:u8
//! palette, if flagged: 16 colours, three bytes of 0 to 63 each
//! font, if flagged:    256 glyphs of the font's height, or 512
//! cells:               pairs of character and attribute, plain or in runs
//! ```
//!
//! Flags: 1 palette, 2 font, 4 packed, 8 no blinking (iCE colours), 16 two fonts of 256. With
//! two fonts, the attribute's bright bit picks the second one and still counts for the colour.

use crate::font::{Font, MAX_HEIGHT};
use crate::grid::{Canvas, Cell};
use crate::palette::{self, Palette};
use crate::{Error, Limits};

/// How an XBIN begins.
pub const MAGIC: &[u8; 5] = b"XBIN\x1a";
const HEADER: usize = 11;

/// What an XBIN holds besides its cells.
pub(crate) struct Xbin {
    pub canvas: Canvas,
    pub palette: Option<Palette>,
    pub font: Option<Font>,
    /// The font's height, which matters without a font too: it says which of the screen's own.
    pub font_height: u32,
    pub ice: bool,
}

/// The cells as they're filled in, in reading order.
struct Cells {
    canvas: Canvas,
    width: usize,
    /// How many the header says there are.
    count: usize,
    at: usize,
    two_fonts: bool,
}

impl Cells {
    fn full(&self) -> bool {
        self.at >= self.count
    }

    /// The next cell. Past the last one it's dropped: a run may be longer than what's left.
    fn put(&mut self, character: u8, attribute: u8) {
        if !self.full() {
            let second = self.two_fonts && attribute & 8 != 0;
            let glyph = character as u16 | if second { 256 } else { 0 };
            let (column, row) = (self.at % self.width, self.at / self.width);
            self.canvas.set(
                column as u32,
                row as u32,
                Cell::from_attribute(glyph, attribute),
            );
        }
        self.at += 1;
    }
}

/// Whether `bytes` begin as an XBIN does.
pub fn is_xbin(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

pub(crate) fn read(bytes: &[u8], limits: &Limits) -> Result<Xbin, Error> {
    if !is_xbin(bytes) || bytes.len() < HEADER {
        return Err(Error::Malformed("not an XBIN header"));
    }
    let width = u16::from_le_bytes([bytes[5], bytes[6]]) as u32;
    let height = u16::from_le_bytes([bytes[7], bytes[8]]) as u32;
    // A height of 0 stands for the usual 16 in files from programs that never set it.
    let font_height = match bytes[9] as u32 {
        0 => 16,
        height => height,
    };
    let flags = bytes[10];
    if width == 0 || height == 0 {
        return Err(Error::Empty);
    }
    if font_height > MAX_HEIGHT {
        return Err(Error::Malformed("no screen has a font that tall"));
    }
    if width > limits.max_columns || width as usize * height as usize > limits.max_cells {
        return Err(Error::TooLarge);
    }
    let mut rest = &bytes[HEADER..];
    let mut take = |length: usize, what: &'static str| {
        if rest.len() < length {
            return Err(Error::Malformed(what));
        }
        let (part, after) = rest.split_at(length);
        rest = after;
        Ok(part)
    };
    let palette = match flags & 1 != 0 {
        true => {
            let raw = take(48, "the palette is cut off")?;
            let mut palette = palette::VGA;
            for (colour, rgb) in palette.iter_mut().zip(raw.chunks_exact(3)) {
                *colour = [rgb[0], rgb[1], rgb[2]].map(palette::from_six_bits);
            }
            Some(palette)
        }
        false => None,
    };
    let two_fonts = flags & 16 != 0;
    let font = match flags & 2 != 0 {
        true => {
            let glyphs = if two_fonts { 512 } else { 256 };
            let table = take(glyphs * font_height as usize, "the font is cut off")?;
            Font::from_table(font_height, table)
        }
        false => None,
    };
    let mut cells = Cells {
        canvas: Canvas::new(width, limits, bytes.len()),
        width: width as usize,
        count: width as usize * height as usize,
        at: 0,
        two_fonts,
    };
    if flags & 4 == 0 {
        for pair in rest.chunks_exact(2).take(cells.count) {
            cells.put(pair[0], pair[1]);
        }
    } else {
        // Runs: a byte whose top two bits say what repeats and whose other six say how often,
        // less one. What's cut off at the end is left out.
        let mut packed = rest.iter().copied();
        'runs: while !cells.full() {
            let Some(head) = packed.next() else { break };
            let count = (head & 63) as usize + 1;
            match head >> 6 {
                // Nothing repeats: pairs.
                0 => {
                    for _ in 0..count {
                        let (Some(c), Some(a)) = (packed.next(), packed.next()) else {
                            break 'runs;
                        };
                        cells.put(c, a);
                    }
                }
                // One character, many attributes.
                1 => {
                    let Some(c) = packed.next() else { break };
                    for _ in 0..count {
                        let Some(a) = packed.next() else { break 'runs };
                        cells.put(c, a);
                    }
                }
                // One attribute, many characters.
                2 => {
                    let Some(a) = packed.next() else { break };
                    for _ in 0..count {
                        let Some(c) = packed.next() else { break 'runs };
                        cells.put(c, a);
                    }
                }
                // The same cell, over and over.
                _ => {
                    let (Some(c), Some(a)) = (packed.next(), packed.next()) else {
                        break;
                    };
                    for _ in 0..count {
                        cells.put(c, a);
                    }
                }
            }
        }
    }
    if cells.at == 0 {
        return Err(Error::Empty);
    }
    // The header's size holds even where the cells were cut off: the rest stays blank.
    let cut_off = !cells.full();
    let mut canvas = cells.canvas;
    canvas.cut_short |= cut_off;
    canvas.grow_to(height);
    Ok(Xbin {
        canvas,
        palette,
        font,
        font_height,
        ice: flags & 8 != 0,
    })
}

/// An XBIN for tests: header, then whatever follows.
#[doc(hidden)]
pub fn header(width: u16, height: u16, font_height: u8, flags: u8) -> Vec<u8> {
    let mut h = MAGIC.to_vec();
    h.extend(width.to_le_bytes());
    h.extend(height.to_le_bytes());
    h.extend([font_height, flags]);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Ink;

    fn file(width: u16, height: u16, flags: u8, rest: &[u8]) -> Vec<u8> {
        let mut f = header(width, height, 16, flags);
        f.extend(rest);
        f
    }

    fn text(bytes: &[u8]) -> String {
        read(bytes, &Limits::default())
            .unwrap()
            .canvas
            .finish()
            .text()
    }

    #[test]
    fn plain_cells_fill_the_size_the_header_gives() {
        let x = read(&file(2, 2, 0, b"a\x07b\x1ec\x07d\x07"), &Limits::default()).unwrap();
        assert!(x.palette.is_none() && x.font.is_none() && !x.ice);
        assert_eq!(x.font_height, 16);
        assert!(!x.canvas.cut_short);
        let grid = x.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (2, 2));
        assert_eq!(grid.text(), "ab\ncd\n");
        assert_eq!(grid.cell(1, 0).bg, Ink::Palette(1));
    }

    #[test]
    fn its_palette_has_64_levels() {
        let mut rest = vec![0u8; 48];
        rest[3..6].copy_from_slice(&[63, 42, 21]);
        rest.extend(b"a\x01");
        let x = read(&file(1, 1, 1, &rest), &Limits::default()).unwrap();
        let palette = x.palette.unwrap();
        assert_eq!(palette[0], [0, 0, 0]);
        assert_eq!(palette[1], [255, 0xAA, 0x55]);
    }

    #[test]
    fn its_font_is_as_tall_as_the_header_says() {
        let mut f = header(1, 1, 3, 2);
        let mut table = vec![0u8; 256 * 3];
        table[b'a' as usize * 3..][..3].copy_from_slice(&[1, 2, 3]);
        f.extend(&table);
        f.extend(b"a\x07");
        let x = read(&f, &Limits::default()).unwrap();
        let font = x.font.unwrap();
        assert_eq!((font.height(), font.glyphs()), (3, 256));
        assert_eq!(font.glyph(b'a' as u16, false), [1, 2, 3]);
    }

    /// The four kinds of run: pairs, one character, one attribute, one cell.
    #[test]
    fn packed_cells_come_in_four_kinds_of_run() {
        let packed = [
            &[0x01, b'a', 1, b'b', 2][..], // two pairs
            &[0x42, b'c', 3, 4, 5],        // 'c' three times, three attributes
            &[0x81, 6, b'd', b'e'],        // attribute 6, two characters
            &[0xC2, b'f', 7],              // 'f' in 7, three times
        ]
        .concat();
        let x = read(&file(5, 2, 4, &packed), &Limits::default()).unwrap();
        assert!(!x.canvas.cut_short);
        let grid = x.canvas.finish();
        assert_eq!(grid.text(), "abccc\ndefff\n");
        let colours: Vec<Ink> = (0..10).map(|i| grid.cell(i % 5, i / 5).fg).collect();
        let want = [1, 2, 3, 4, 5, 6, 6, 7, 7, 7].map(Ink::Palette);
        assert_eq!(colours, want);
    }

    /// Cells that are cut off leave the rest blank at the header's size, and a run that would go
    /// past the last cell stops there.
    #[test]
    fn cells_cut_off_or_too_many_keep_the_headers_size() {
        let x = read(&file(3, 2, 0, b"a\x07b"), &Limits::default()).unwrap();
        assert!(x.canvas.cut_short);
        let grid = x.canvas.finish();
        assert_eq!((grid.width(), grid.height()), (3, 2));
        assert_eq!(grid.text(), "a\n\n");
        let x = read(
            &file(2, 1, 4, &[0xFF, b'x', 7, 0xFF, b'y', 7]),
            &Limits::default(),
        )
        .unwrap();
        assert!(!x.canvas.cut_short);
        assert_eq!(x.canvas.finish().text(), "xx\n");
        // Packed, and the run's own bytes are missing.
        for cut in [&[0x01, b'a'][..], &[0x42, b'c', 3], &[0x81, 6], &[0xC2]] {
            let x = read(&file(4, 1, 4, cut), &Limits::default());
            assert!(x.map_or(true, |x| x.canvas.cut_short));
        }
    }

    #[test]
    fn no_blinking_means_ice_colours() {
        assert!(
            read(&file(1, 1, 8, b"a\x87"), &Limits::default())
                .unwrap()
                .ice
        );
    }

    /// With two fonts the bright bit picks the second, and the colour keeps it.
    #[test]
    fn two_fonts_are_picked_by_the_bright_bit() {
        let mut f = header(2, 1, 1, 2 | 16);
        f.extend(vec![0u8; 512]);
        f.extend(b"a\x07a\x0f");
        let x = read(&f, &Limits::default()).unwrap();
        assert_eq!(x.font.as_ref().unwrap().glyphs(), 512);
        let grid = x.canvas.finish();
        assert_eq!(grid.cell(0, 0).glyph, 0x61);
        assert_eq!(grid.cell(1, 0).glyph, 0x161);
        assert_eq!(grid.cell(1, 0).fg, Ink::Palette(15));
    }

    #[test]
    fn a_height_of_zero_for_the_font_is_the_usual_one() {
        let mut f = header(1, 1, 0, 0);
        f.extend(b"a\x07");
        assert_eq!(read(&f, &Limits::default()).unwrap().font_height, 16);
    }

    #[test]
    fn what_does_not_fit_is_refused_before_anything_is_made() {
        let limits = Limits::default();
        let err = |bytes: &[u8]| read(bytes, &limits).err();
        assert!(matches!(err(b"XBIN"), Some(Error::Malformed(_))));
        assert!(matches!(err(b"not one at all"), Some(Error::Malformed(_))));
        assert_eq!(err(&file(0, 5, 0, b"")), Some(Error::Empty));
        assert_eq!(err(&file(5, 0, 0, b"")), Some(Error::Empty));
        // Cells but not one of them in the file.
        assert_eq!(err(&file(5, 5, 0, b"")), Some(Error::Empty));
        assert_eq!(err(&file(65535, 65535, 0, b"a\x07")), Some(Error::TooLarge));
        assert_eq!(err(&file(5000, 1, 0, b"a\x07")), Some(Error::TooLarge));
        assert!(matches!(
            err(&header(1, 1, 33, 0)),
            Some(Error::Malformed(_))
        ));
        assert!(matches!(
            err(&file(1, 1, 1, &[0; 47])),
            Some(Error::Malformed(_))
        ));
        assert!(matches!(
            err(&file(1, 1, 2, &[0; 4095])),
            Some(Error::Malformed(_))
        ));
        assert_eq!(text(&file(1, 1, 0, b"a\x07")), "a\n");
    }
}
