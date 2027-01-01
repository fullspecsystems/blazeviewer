//! Fonts: small tables of bitmaps, 8 pixels wide, copied cell by cell. No font engine.
//!
//! Where each bundled table comes from is in `fonts/README.md`. Read it before adding one.

use std::borrow::Cow;

#[path = "fonts/dos_8x16_letters.rs"]
mod dos_8x16_letters;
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
    /// The glyphs as they're drawn with cells 9 pixels wide, and with 8 too where there's no
    /// other table.
    glyphs: Cow<'static, [u8]>,
    /// The same table with narrower letters where the font has them, for cells 8 pixels
    /// wide: a letter that fills all 8 columns touches the next one there.
    narrow: Option<Cow<'static, [u8]>>,
}

/// VGA's 8 by 16 for cells 8 pixels wide: the table for 9 with the 42 glyphs that the font of
/// MS-DOS's code page 437 has otherwise. Made once.
fn vga16_for_8_pixels() -> &'static [u8] {
    static TABLE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vga_8x16::VGA_8X16.to_vec();
        for entry in dos_8x16_letters::LETTERS_FOR_8_PIXELS.chunks_exact(17) {
            let at = entry[0] as usize * 16;
            table[at..at + 16].copy_from_slice(&entry[1..]);
        }
        table
    })
}

impl Font {
    /// VGA's 8 by 16, the font of the 25-line screen. With cells 9 pixels wide it's what a VGA
    /// showed. With 8 it has the narrower letters that ANSI art is drawn with today.
    pub fn vga16() -> Font {
        Font {
            height: 16,
            glyphs: Cow::Borrowed(&vga_8x16::VGA_8X16),
            narrow: Some(Cow::Borrowed(vga16_for_8_pixels())),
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

    /// The font with other letters for cells 8 pixels wide, in place of any it has: `narrow`
    /// lists them, a code and then the glyph's rows, each entry `1 + height` bytes. Entries
    /// that don't fit are left out. For trying another set beside the one that's built in.
    pub fn with_narrow_letters(mut self, narrow: &[u8]) -> Font {
        let height = self.height as usize;
        let mut table = self.glyphs.to_vec();
        for entry in narrow.chunks_exact(1 + height) {
            let at = entry[0] as usize * height;
            table[at..at + height].copy_from_slice(&entry[1..]);
        }
        self.narrow = Some(Cow::Owned(table));
        self
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// How many glyphs: 256, or 512 for an XBIN with two fonts.
    pub fn glyphs(&self) -> u32 {
        (self.glyphs.len() / self.height as usize) as u32
    }

    /// A glyph's rows. `nine` says that cells are 9 pixels wide. With 8, the font's narrower
    /// letters are used where it has them. A code the font doesn't have wraps around, as it
    /// would on the screen.
    pub fn glyph(&self, code: u16, nine: bool) -> &[u8] {
        let table: &[u8] = match (&self.narrow, nine) {
            (Some(narrow), false) => narrow,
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
        assert_eq!(
            sha256(&dos_8x16_letters::LETTERS_FOR_8_PIXELS),
            "61206297a21464110a54b26402f43628e3ed3e6fb0c799d8c9dce35e64dd4941"
        );
        // With them, the table for cells 8 pixels wide is libansilove's `font_pc_80x25` and
        // Linux's `font_8x16`, byte for byte.
        assert_eq!(
            sha256(vga16_for_8_pixels()),
            "ff3640ffffdd774ec56ee7ecacf7bce8324a67071155ade07f4c6380fa879025"
        );
    }

    /// Which columns a glyph uses, the first and the last, counted from 1.
    fn columns(glyph: &[u8]) -> (u32, u32) {
        let all = glyph.iter().fold(0u8, |all, row| all | row);
        (all.leading_zeros() + 1, 8 - all.trailing_zeros())
    }

    /// With cells 9 pixels wide, VGA's wide letters fill all 8 columns, and the ninth keeps
    /// them apart. With 8 they'd touch the next letter, so the narrower ones are drawn there:
    /// 42 glyphs differ, and everything that joins across cells is the same in both.
    #[test]
    fn letters_are_narrower_with_cells_of_8_pixels() {
        let font = Font::vga16();
        for letter in "0MTVWXYZmvwx".bytes() {
            let (nine, eight) = (
                font.glyph(letter.into(), true),
                font.glyph(letter.into(), false),
            );
            assert_eq!(columns(nine), (1, 8), "{}", letter as char);
            assert!(
                columns(eight).1 <= 7,
                "{} touches the next one",
                letter as char
            );
        }
        let differ = |code: &u16| font.glyph(*code, true) != font.glyph(*code, false);
        let other: Vec<u16> = (0..256).filter(differ).collect();
        assert_eq!(other.len(), 42);
        // Lines, blocks and shades are one thing at both widths, or pictures would change.
        assert!(!other.iter().any(|code| (0xB0..=0xDF).contains(code)));
        assert!(font.glyph(0xDB, false).iter().all(|&row| row == 0xFF));
        // The other fonts have one table, and so has a file's own.
        for font in [
            Font::vga14(),
            Font::vga8(),
            Font::from_table(16, &[7; 4096]).unwrap(),
        ] {
            assert!((0..256).all(|code| font.glyph(code, true) == font.glyph(code, false)));
        }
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

    /// Another list of narrow letters takes the place of the one that's built in. They're
    /// used with 8 pixels only, and only where the list has one.
    #[test]
    fn another_list_of_narrow_letters_is_used_with_8_pixels_only() {
        let mut list = vec![b'M'];
        list.extend([0x3C; 16]);
        list.extend([b'T', 1, 2]); // An entry cut short: left out.
        let font = Font::vga16().with_narrow_letters(&list);
        let plain = Font::vga16();
        assert_eq!(font.glyph(b'M' as u16, false), [0x3C; 16]);
        assert_eq!(
            font.glyph(b'M' as u16, true),
            plain.glyph(b'M' as u16, true)
        );
        // What the list doesn't have is as it is with 9 pixels: the list is all there is.
        assert_eq!(
            font.glyph(b'T' as u16, false),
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
