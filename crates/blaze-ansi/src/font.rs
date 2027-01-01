//! Fonts: small tables of bitmaps, 8 pixels wide, copied cell by cell. No font engine.
//!
//! Where each bundled table comes from is in `fonts/README.md`. Read it before adding one.

use std::borrow::Cow;

#[path = "fonts/vga_8x14.rs"]
mod vga_8x14;
#[path = "fonts/vga_8x16.rs"]
mod vga_8x16;
#[path = "fonts/vga_8x8.rs"]
mod vga_8x8;

/// The tallest a glyph may be: an XBIN says its font's height in one byte, and VGA stops at 32.
pub const MAX_HEIGHT: u32 = 32;

/// A font: 256 or 512 glyphs of one height, a byte for each row, the leftmost pixel in the
/// highest bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Font {
    height: u32,
    glyphs: Cow<'static, [u8]>,
    /// The same table with the letters VGA's text mode swaps for narrower ones, for cells 9
    /// pixels wide.
    narrow: Option<Vec<u8>>,
}

impl Font {
    /// VGA's 8 by 16, the font of the 25-line screen.
    pub fn vga16() -> Font {
        Font {
            height: 16,
            glyphs: Cow::Borrowed(&vga_8x16::VGA_8X16),
            narrow: None,
        }
    }

    /// VGA's 8 by 14, the font of the EGA's 25 lines.
    pub fn vga14() -> Font {
        Font {
            height: 14,
            glyphs: Cow::Borrowed(&vga_8x14::VGA_8X14),
            narrow: None,
        }
    }

    /// VGA's 8 by 8, the font of the 50-line screen.
    pub fn vga8() -> Font {
        Font {
            height: 8,
            glyphs: Cow::Borrowed(&vga_8x8::VGA_8X8),
            narrow: None,
        }
    }

    /// A file's own font: `height` bytes for each of 256 or 512 glyphs. `None` when the table
    /// isn't that long or the height is none a screen has.
    pub fn from_table(height: u32, table: &[u8]) -> Option<Font> {
        let fits = (1..=MAX_HEIGHT).contains(&height)
            && (table.len() == 256 * height as usize || table.len() == 512 * height as usize);
        fits.then(|| Font {
            height,
            glyphs: Cow::Owned(table.to_vec()),
            narrow: None,
        })
    }

    /// The font with the letters a VGA shows instead in its text mode, where cells are 9 pixels
    /// wide: `narrow` lists them as the ROM does, a code and then the glyph's rows, each entry
    /// `1 + height` bytes. Entries that don't fit are left out.
    pub fn with_narrow_letters(mut self, narrow: &[u8]) -> Font {
        let height = self.height as usize;
        let mut table = self.glyphs.to_vec();
        for entry in narrow.chunks_exact(1 + height) {
            let at = entry[0] as usize * height;
            table[at..at + height].copy_from_slice(&entry[1..]);
        }
        self.narrow = Some(table);
        self
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// How many glyphs: 256, or 512 for an XBIN with two fonts.
    pub fn glyphs(&self) -> u32 {
        (self.glyphs.len() / self.height as usize) as u32
    }

    /// A glyph's rows. `nine` asks for the text mode's letters where the font has them. A code
    /// the font doesn't have wraps around, as it would on the screen.
    pub fn glyph(&self, code: u16, nine: bool) -> &[u8] {
        let table: &[u8] = match (&self.narrow, nine) {
            (Some(narrow), true) => narrow,
            _ => &self.glyphs,
        };
        let height = self.height as usize;
        let at = (code as usize % self.glyphs() as usize) * height;
        &table[at..at + height]
    }
}

/// Whether a code's ninth column repeats its eighth. VGA does that for 0xC0 to 0xDF, which are
/// most lines and the solid blocks, so that they join across cells. Everywhere else the ninth
/// column is background, so the shaded blocks at 0xB0 to 0xB2 keep thin gaps. That's how it was.
pub fn joins_its_neighbour(code: u16) -> bool {
    (0xC0..=0xDF).contains(&(code & 0xFF))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// `fonts/README.md` says where these came from and what they hash to. A changed table
    /// would need a new trace.
    #[test]
    fn the_tables_are_the_ones_that_were_traced() {
        assert_eq!(
            sha256(&vga_8x16::VGA_8X16),
            "c7dd5990fa5401649cf69e9bbb4c8a51f86865939b9318281a27de7f314eda3a"
        );
        assert_eq!(
            sha256(&vga_8x14::VGA_8X14),
            "657ca6588b6bf729f0ed71a3d3c781a465bd30cdfb11eb5fc7e27594c0717ea1"
        );
        assert_eq!(
            sha256(&vga_8x8::VGA_8X8),
            "75c79a7e7fa423dda67ec6d6d76cec86b63f85677726368750c75b0920ddf319"
        );
    }

    #[test]
    fn a_full_block_is_full_and_a_space_is_empty() {
        for font in [Font::vga16(), Font::vga14(), Font::vga8()] {
            assert_eq!(font.glyphs(), 256);
            assert!(font.glyph(0xDB, false).iter().all(|&row| row == 0xFF));
            assert!(font.glyph(0x20, false).iter().all(|&row| row == 0));
            assert_eq!(font.glyph(0xDB, false).len(), font.height() as usize);
        }
    }

    #[test]
    fn a_files_own_font_must_be_as_long_as_its_height_says() {
        assert!(Font::from_table(16, &[0; 4096]).is_some());
        assert_eq!(Font::from_table(16, &[0; 8192]).unwrap().glyphs(), 512);
        assert!(Font::from_table(16, &[0; 4095]).is_none());
        assert!(Font::from_table(0, &[]).is_none());
        assert!(Font::from_table(33, &[0; 256 * 33]).is_none());
    }

    #[test]
    fn a_code_past_the_font_wraps_around() {
        let font = Font::vga16();
        assert_eq!(font.glyph(0x141, false), font.glyph(0x41, false));
    }

    /// The text mode's letters are only used with 9 pixels, and only where the list has one.
    #[test]
    fn narrow_letters_replace_their_glyphs_with_nine_pixels_only() {
        let mut list = vec![b'M'];
        list.extend([0x3C; 16]);
        list.extend([b'T', 1, 2]); // An entry cut short: left out.
        let font = Font::vga16().with_narrow_letters(&list);
        let plain = Font::vga16();
        assert_eq!(font.glyph(b'M' as u16, true), [0x3C; 16]);
        assert_eq!(
            font.glyph(b'M' as u16, false),
            plain.glyph(b'M' as u16, false)
        );
        assert_eq!(
            font.glyph(b'T' as u16, true),
            plain.glyph(b'T' as u16, true)
        );
    }

    #[test]
    fn lines_and_solid_blocks_join_and_shades_do_not() {
        for code in [0xC0, 0xC4, 0xCD, 0xDB, 0xDC, 0xDF, 0x1C4] {
            assert!(joins_its_neighbour(code), "{code:#x}");
        }
        for code in [0xB0, 0xB1, 0xB2, 0xB3, 0xBF, 0xE0, 0x41, 0x20] {
            assert!(!joins_its_neighbour(code), "{code:#x}");
        }
    }
}
