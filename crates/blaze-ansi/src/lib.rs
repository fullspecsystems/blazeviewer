//! **Scene art** (task #173, phase 7): the ANSI, BinaryText and XBIN files of the BBS years, and
//! the `.nfo` and `.diz` texts that came with them, read into a grid of cells and drawn into a
//! picture in the DOS font.
//!
//! ```text
//! bytes ──open──▶ Art (grid of cells, font, palette, what the file says) ──draw──▶ RGBA
//! ```
//!
//! Pure: no I/O and no unsafe code. Every file here is untrusted, so every size a file gives is
//! checked against [`Limits`] before anything is allocated, and the work one file may ask for
//! is counted. Drawing makes any part at any size from the cells ([`Art::draw`]), so a piece of
//! 20,000 pixels' width never exists in full.
//!
//! How a picture should look is a [`Look`]: cells 8 or 9 pixels wide, square pixels or a DOS
//! screen's tall ones, iCE colours or blinking. [`Art::look`] says what the file asks for, and
//! the viewer may choose otherwise.

#![forbid(unsafe_code)]

mod ansi;
mod bin;
pub mod cp437;
mod draw;
mod font;
mod grid;
mod palette;
pub mod sauce;
mod xbin;

pub use bin::{looks_like_binary_text, USUAL_WIDTH};
pub use draw::MAX_PIXELS;
pub use font::{joins_its_neighbour, Font};
pub use grid::{Cell, Grid, Ink};
pub use palette::{Palette, VGA};
pub use sauce::Sauce;
#[doc(hidden)]
pub use xbin::header as xbin_header;
pub use xbin::is_xbin;

/// What a file may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most cells a grid may have. Each takes 12 bytes.
    pub max_cells: usize,
    /// The most columns. The widest piece known has 2,500.
    pub max_columns: u32,
}

impl Default for Limits {
    /// Two million cells: 25,000 rows of 80 columns, or 800 rows of 2,500. 24 MB at most.
    fn default() -> Self {
        Limits {
            max_cells: 2_000_000,
            max_columns: 4096,
        }
    }
}

/// Why a file gave no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Nothing in it is drawn: no cell was written.
    Empty,
    /// It asks for more cells or columns than the limits allow.
    TooLarge,
    /// An XBIN whose header and parts don't fit together.
    Malformed(&'static str),
    /// Not a part of the picture, or not a size, that can be drawn.
    BadRegion,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Empty => f.write_str("nothing is drawn in this file"),
            Error::TooLarge => f.write_str("the file asks for a larger picture than is allowed"),
            Error::Malformed(why) => write!(f, "not a readable XBIN: {why}"),
            Error::BadRegion => f.write_str("not a drawable part or size"),
        }
    }
}

impl std::error::Error for Error {}

/// What a file's name says it is. The contents may say otherwise: an XBIN is known by how it
/// begins, and a record at the end may call a file BinaryText.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `.ans`: codes played into a grid.
    Ansi,
    /// `.ice`: the same, with iCE colours unless a record says otherwise.
    Ice,
    /// `.nfo`, `.asc`: text in the DOS character set, as wide as its longest line. It may hold
    /// codes too, and is then played like an ANSI file.
    Text,
    /// `.diz`: the same, cut to the columns it uses.
    Diz,
    /// `.bin`: BinaryText.
    Bin,
    /// `.xb`: XBIN.
    Xbin,
}

impl Format {
    /// The format an ending names (no dot, any case).
    pub fn from_extension(extension: &str) -> Option<Format> {
        Some(match extension.to_ascii_lowercase().as_str() {
            "ans" => Format::Ansi,
            "ice" => Format::Ice,
            "nfo" | "asc" => Format::Text,
            "diz" => Format::Diz,
            "bin" => Format::Bin,
            "xb" => Format::Xbin,
            _ => return None,
        })
    }
}

/// What a file turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ansi,
    BinaryText,
    Xbin,
}

/// How a picture is drawn. Spacing and aspect don't depend on each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// Cells 9 pixels wide, as VGA's text mode has them. Otherwise 8.
    pub nine: bool,
    /// For a DOS screen, whose pixels are taller than wide: 35% more height with 9-pixel cells
    /// (720 by 400 shown as 720 by 540), 20% with 8 (640 by 400 as 640 by 480).
    pub dos_aspect: bool,
    /// iCE colours: the blink bit gives a bright background. Otherwise such text blinks.
    pub ice: bool,
    /// Blinking text in the half of the time it's not there. A still picture shows it.
    pub blink_off: bool,
}

impl Look {
    /// How much taller than its pixels the picture is shown, as a fraction.
    pub fn stretch(&self) -> (u32, u32) {
        match (self.dos_aspect, self.nine) {
            (true, true) => (27, 20),
            (true, false) => (6, 5),
            (false, _) => (1, 1),
        }
    }
}

/// A scene file, read.
#[derive(Debug, Clone)]
pub struct Art {
    pub grid: Grid,
    pub kind: Kind,
    /// What its name said it is.
    pub format: Format,
    /// The record at its end, if it has one.
    pub sauce: Option<Sauce>,
    /// Its own font (an XBIN's), or the bundled one it asks for.
    pub font: Font,
    /// The font came with the file.
    pub own_font: bool,
    /// A font it asks for by name that isn't bundled. It's drawn in VGA's instead.
    pub missing_font: Option<String>,
    /// Its own 16 colours (an XBIN's), or VGA's.
    pub palette: Palette,
    /// iCE colours, as the file says.
    pub ice: bool,
    /// Whether any cell is marked as blinking. With iCE colours they're bright backgrounds.
    pub has_blink: bool,
    /// Not all of it is in the grid: it asked for more than the limits allow, or it ends early.
    pub cut_short: bool,
}

/// Reads a scene file. `format` is what its name says.
pub fn open(format: Format, bytes: &[u8], limits: &Limits) -> Result<Art, Error> {
    let (sauce, end) = sauce::find(bytes);
    let body = &bytes[..end];
    let told = sauce
        .as_ref()
        .and_then(Sauce::columns)
        .filter(|&columns| columns <= limits.max_columns);
    let named = sauce.as_ref().map(|s| s.font.as_str()).unwrap_or("");
    let (mut font, missing_font) = font_named(named);
    let mut palette = VGA;
    let mut own_font = false;

    let (canvas, kind, ice) = if is_xbin(body) {
        let x = xbin::read(body, limits)?;
        // Without its own font it's drawn in the screen's font of that height.
        own_font = x.font.is_some();
        font = x.font.unwrap_or(match x.font_height {
            0..=11 => Font::vga8(),
            12..=15 => Font::vga14(),
            _ => font,
        });
        // A palette of its own is sixteen colours to paint with, so its bright backgrounds are
        // meant as colours even where the flag for that is missing: one such piece in the test
        // corpus has holes of black otherwise. (libansilove takes every XBIN this way.)
        let ice = x.ice || x.palette.is_some();
        palette = x.palette.unwrap_or(palette);
        (x.canvas, Kind::Xbin, ice)
    } else if is_binary_text(format, sauce.as_ref()) {
        let canvas = bin::read(body, told.unwrap_or(USUAL_WIDTH), limits)?;
        let ice = sauce.as_ref().is_some_and(Sauce::ice);
        (canvas, Kind::BinaryText, ice)
    } else {
        let is_text = matches!(format, Format::Text | Format::Diz);
        // Text saved as UTF-8 by an editor of today is turned back into DOS codes.
        let turned = is_text.then(|| cp437::from_utf8(body)).flatten();
        let body = turned.as_deref().unwrap_or(body);
        let plain = is_text && !body.contains(&0x1B);
        let width = match told {
            Some(columns) => columns,
            // Plain text isn't wrapped: it's as wide as its longest line, up to the widest a
            // text screen got. A line longer than that counts on the screen's wrap, as a logo
            // saved as one line of 230 characters does.
            None if plain => match longest_line(body) {
                longest @ 81..=WIDEST_TEXT => longest,
                _ => 80,
            },
            None => 80,
        };
        let played = ansi::play(body, width.min(limits.max_columns), limits, plain);
        let ice = match (played.ice, &sauce) {
            (Some(switched), _) => switched,
            (None, Some(sauce)) => sauce.ice(),
            (None, None) => format == Format::Ice,
        };
        (played.canvas, Kind::Ansi, ice)
    };

    let cut_short = canvas.cut_short;
    let used = canvas.columns_used;
    let mut grid = canvas.finish();
    if grid.height() == 0 {
        return Err(Error::Empty);
    }
    if format == Format::Diz && kind == Kind::Ansi && told.is_none() {
        grid = grid.cut_to(used);
    }
    let has_blink = (0..grid.height()).any(|row| grid.row(row).iter().any(|cell| cell.blink));
    Ok(Art {
        grid,
        kind,
        format,
        sauce,
        font,
        own_font,
        missing_font,
        palette,
        ice,
        has_blink,
        cut_short,
    })
}

/// The most columns plain text gets without being wrapped: the 132 of the widest text screens.
const WIDEST_TEXT: u32 = 132;

/// A record decides, and without one the name does.
fn is_binary_text(format: Format, sauce: Option<&Sauce>) -> bool {
    match sauce.map(|s| s.data_type) {
        Some(sauce::BINARY_TEXT) => true,
        Some(sauce::CHARACTER) => false,
        _ => format == Format::Bin,
    }
}

/// The bundled font a record's name means, and the name itself when it's one that isn't
/// bundled. The names are SAUCE's: `IBM VGA`, `IBM VGA50`, `IBM EGA43`, `Amiga Topaz 1` and
/// so on. No name is the 25-line screen's font, and `IBM EGA` the EGA's of 14 rows.
fn font_named(name: &str) -> (Font, Option<String>) {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("ibm vga50") || lower.starts_with("ibm ega43") {
        return (Font::vga8(), None);
    }
    if lower.starts_with("ibm ega") {
        return (Font::vga14(), None);
    }
    let missing = !(lower.is_empty() || lower.starts_with("ibm"));
    (Font::vga16(), missing.then(|| name.to_string()))
}

/// The columns of the longest line up to the end-of-file byte, with tabs as wide as they are.
fn longest_line(body: &[u8]) -> u32 {
    let (mut longest, mut column) = (0u32, 0u32);
    for &byte in body.iter().take_while(|&&byte| byte != 0x1A) {
        match byte {
            b'\r' | b'\n' => column = 0,
            b'\t' => column = (column / 8 + 1) * 8,
            _ => column = column.saturating_add(1),
        }
        longest = longest.max(column);
    }
    longest
}

impl Art {
    /// The look the file asks for. Its flags say, each for itself. Where they don't, the year
    /// does, as the 16colo.rs archive has it: until 2000 pieces were drawn for the DOS screen,
    /// since then for square pixels and 8-pixel cells. Without a year, an ANSI or BinaryText
    /// file counts as old and a text or XBIN as new. An XBIN gets 8 pixels unless it says 9.
    pub fn look(&self) -> Look {
        let says = self.sauce.as_ref();
        let old = match says.and_then(|s| s.date) {
            Some(date) => date.year < 2000,
            None => {
                matches!(self.format, Format::Ansi | Format::Ice | Format::Bin)
                    && self.kind != Kind::Xbin
            }
        };
        Look {
            nine: says
                .and_then(Sauce::nine)
                .unwrap_or(old && self.kind != Kind::Xbin),
            dos_aspect: says.and_then(Sauce::dos_aspect).unwrap_or(old),
            ice: self.ice,
            blink_off: false,
        }
    }

    /// The picture's size in the font's own pixels.
    pub fn native_size(&self, look: Look) -> (u32, u32) {
        let cell_width = if look.nine { 9 } else { 8 };
        (
            self.grid.width() * cell_width,
            self.grid.height() * self.font.height(),
        )
    }

    /// The size the picture is meant to be seen at: its own pixels, and taller for a DOS screen.
    pub fn size(&self, look: Look) -> (u32, u32) {
        let (width, height) = self.native_size(look);
        // The EGA's screen of 350 lines has taller pixels still: 640 by 350 fills the same 4:3.
        let (times, over) = match (look.dos_aspect, self.font.height(), look.nine) {
            (true, 14, false) => (48, 35),
            (true, 14, true) => (54, 35),
            _ => look.stretch(),
        };
        let stretched = (height as u64 * times as u64 + over as u64 / 2) / over as u64;
        (width, stretched.min(u32::MAX as u64) as u32)
    }

    /// The largest size within `max` that keeps the shape of [`Art::size`], smaller or larger
    /// than it. At least one pixel each way.
    pub fn size_within(&self, look: Look, max: (u32, u32)) -> (u32, u32) {
        let (width, height) = self.size(look);
        let scale = (max.0 as f64 / width as f64).min(max.1 as f64 / height as f64);
        let fit =
            |side: u32, most: u32| ((side as f64 * scale).round() as u32).clamp(1, most.max(1));
        (fit(width, max.0), fit(height, max.1))
    }

    /// Draws the part `[left, top, right, bottom]` of the picture, each from 0 to 1, into `out`
    /// pixels: RGBA, opaque, `out.0 * out.1 * 4` bytes. The whole picture is `[0, 0, 1, 1]`.
    ///
    /// Any size is fine, and a whole multiple of the font's pixels is exact. At most
    /// [`MAX_PIXELS`] a call.
    pub fn draw(&self, look: Look, part: [f64; 4], out: (u32, u32)) -> Result<Vec<u8>, Error> {
        draw::draw(self, look, part, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_as(format: Format, bytes: &[u8]) -> Art {
        open(format, bytes, &Limits::default()).unwrap()
    }

    /// A file with a record: `body`, the end-of-file byte and the record.
    fn with_record(body: &[u8], record: Vec<u8>) -> Vec<u8> {
        let mut file = body.to_vec();
        file.push(0x1A);
        file.extend(record);
        file
    }

    #[test]
    fn endings_name_formats() {
        for (extension, format) in [
            ("ans", Format::Ansi),
            ("ANS", Format::Ansi),
            ("ice", Format::Ice),
            ("nfo", Format::Text),
            ("asc", Format::Text),
            ("DIZ", Format::Diz),
            ("bin", Format::Bin),
            ("xb", Format::Xbin),
        ] {
            assert_eq!(
                Format::from_extension(extension),
                Some(format),
                "{extension}"
            );
        }
        assert_eq!(Format::from_extension("txt"), None);
        assert_eq!(Format::from_extension(""), None);
    }

    #[test]
    fn eighty_columns_unless_the_file_says_otherwise() {
        let long = [b'x'; 100];
        assert_eq!(open_as(Format::Ansi, &long).grid.width(), 80);
        assert_eq!(open_as(Format::Ansi, &long).grid.height(), 2);
        let told = with_record(&long, sauce::record(sauce::CHARACTER, 1, [44, 3], 0, ""));
        let art = open_as(Format::Ansi, &told);
        assert_eq!((art.grid.width(), art.grid.height()), (44, 3));
        // A width no screen has isn't believed.
        let wild = with_record(&long, sauce::record(sauce::CHARACTER, 1, [60000, 1], 0, ""));
        assert_eq!(open_as(Format::Ansi, &wild).grid.width(), 80);
    }

    /// The record and its comments aren't drawn, whatever bytes they hold.
    #[test]
    fn the_record_is_kept_out_of_the_picture() {
        let art = open_as(
            Format::Ansi,
            &with_record(
                b"art",
                sauce::record(sauce::CHARACTER, 1, [80, 1], 0, "IBM VGA"),
            ),
        );
        assert_eq!(art.grid.text(), "art\n");
        assert_eq!(art.sauce.unwrap().font, "IBM VGA");
        // Without the end-of-file byte before it, too.
        let mut file = b"art".to_vec();
        file.extend(sauce::record(sauce::CHARACTER, 1, [80, 1], 0, ""));
        assert_eq!(open_as(Format::Ansi, &file).grid.text(), "art\n");
    }

    #[test]
    fn plain_text_is_as_wide_as_its_longest_line() {
        let mut nfo = vec![b'x'; 100];
        nfo.extend(b"\r\nshort\r\n");
        let art = open_as(Format::Text, &nfo);
        assert_eq!((art.grid.width(), art.grid.height()), (100, 2));
        // With codes in it, it's an ANSI file with another name: 80 columns.
        let mut codes = b"\x1b[1m".to_vec();
        codes.extend([b'x'; 100]);
        assert_eq!(open_as(Format::Text, &codes).grid.width(), 80);
        // The same bytes as an ANSI file wrap.
        assert_eq!(open_as(Format::Ansi, &nfo).grid.width(), 80);
        // A tab counts as far as it reaches.
        assert_eq!(
            open_as(Format::Text, &[&b"\t"[..], &[b'x'; 90]].concat())
                .grid
                .width(),
            98
        );
    }

    /// A line far longer than any screen was saved to be wrapped by the screen.
    #[test]
    fn a_line_longer_than_any_screen_counts_on_the_wrap() {
        let art = open_as(Format::Text, &[b'x'; 230]);
        assert_eq!((art.grid.width(), art.grid.height()), (80, 3));
        assert_eq!(open_as(Format::Text, &[b'x'; 132]).grid.width(), 132);
        assert_eq!(open_as(Format::Text, &[b'x'; 133]).grid.width(), 80);
    }

    #[test]
    fn a_diz_is_cut_to_the_columns_it_uses() {
        let art = open_as(Format::Diz, b"  title\r\nline two is longer\r\n");
        assert_eq!((art.grid.width(), art.grid.height()), (18, 2));
        // One with codes, too.
        let art = open_as(Format::Diz, b"\x1b[1;36mabc\x1b[0m\r\nde");
        assert_eq!(art.grid.width(), 3);
        // A record's width stays as it says.
        let told = with_record(b"abc", sauce::record(sauce::CHARACTER, 1, [44, 1], 0, ""));
        assert_eq!(open_as(Format::Diz, &told).grid.width(), 44);
    }

    #[test]
    fn text_saved_as_utf8_is_read_as_the_characters_it_shows() {
        let art = open_as(Format::Text, "┌─┐\r\n│é│".as_bytes());
        assert_eq!(art.grid.text(), "┌─┐\n│é│\n");
        assert_eq!(art.grid.cell(0, 0).glyph, 0xDA);
        // An ANSI file's bytes are never taken for UTF-8.
        let art = open_as(Format::Ansi, "─".as_bytes());
        assert_eq!(art.grid.width(), 80);
        assert_eq!(art.grid.cell(0, 0).glyph, 0xE2);
    }

    #[test]
    fn what_the_file_is_comes_from_its_contents_first() {
        // An XBIN under any name.
        let mut xb = xbin_header(1, 1, 16, 0);
        xb.extend(b"a\x07");
        assert_eq!(open_as(Format::Ansi, &xb).kind, Kind::Xbin);
        // A record that says BinaryText, under an ANSI name.
        let bin = with_record(
            b"a\x07b\x07",
            sauce::record(sauce::BINARY_TEXT, 1, [0, 0], 0, ""),
        );
        let art = open_as(Format::Ansi, &bin);
        assert_eq!((art.kind, art.grid.width()), (Kind::BinaryText, 2));
        // A record that says text, under a BinaryText name.
        let ans = with_record(b"ab", sauce::record(sauce::CHARACTER, 1, [80, 1], 0, ""));
        assert_eq!(open_as(Format::Bin, &ans).kind, Kind::Ansi);
        // No record: the name decides, and a BinaryText is 160 columns.
        let art = open_as(Format::Bin, &[b'a', 7].repeat(161));
        assert_eq!(
            (art.kind, art.grid.width(), art.grid.height()),
            (Kind::BinaryText, 160, 2)
        );
    }

    #[test]
    fn ice_colours_come_from_the_record_the_file_or_the_name() {
        let says = |flags| {
            with_record(
                b"\x1b[5mx",
                sauce::record(sauce::CHARACTER, 1, [80, 1], flags, ""),
            )
        };
        assert!(open_as(Format::Ansi, &says(1)).ice);
        assert!(!open_as(Format::Ansi, &says(0)).ice);
        // A record's word counts for more than the name's.
        assert!(!open_as(Format::Ice, &says(0)).ice);
        assert!(open_as(Format::Ice, b"\x1b[5mx").ice);
        assert!(!open_as(Format::Ansi, b"\x1b[5mx").ice);
        // And the file's own switch for more than the record's.
        assert!(open_as(Format::Ansi, b"\x1b[?33h\x1b[5mx").ice);
        let art = open_as(Format::Ansi, b"\x1b[5mx");
        assert!(art.has_blink);
        assert!(!open_as(Format::Ansi, b"x").has_blink);
    }

    /// An XBIN with its own palette paints with all sixteen backgrounds, flag or no flag.
    #[test]
    fn an_xbin_with_its_own_palette_means_ice_colours() {
        let mut with_palette = xbin_header(1, 1, 16, 1);
        with_palette.extend([0u8; 48]);
        with_palette.extend(b"a\x87");
        assert!(open_as(Format::Xbin, &with_palette).ice);
        let mut without = xbin_header(1, 1, 16, 0);
        without.extend(b"a\x87");
        assert!(!open_as(Format::Xbin, &without).ice);
    }

    #[test]
    fn the_font_is_the_one_the_record_names_if_its_bundled() {
        let named = |font| {
            let file = with_record(b"x", sauce::record(sauce::CHARACTER, 1, [80, 1], 0, font));
            open_as(Format::Ansi, &file)
        };
        assert_eq!(named("IBM VGA").font.height(), 16);
        assert_eq!(named("IBM VGA50").font.height(), 8);
        assert_eq!(named("IBM EGA43").font.height(), 8);
        assert_eq!(named("IBM EGA").font.height(), 14);
        assert_eq!(named("IBM EGA 437").font.height(), 14);
        assert_eq!(named("").missing_font, None);
        assert_eq!(named("IBM VGA 850").missing_font, None);
        let amiga = named("Amiga Topaz 2+");
        assert_eq!(amiga.font.height(), 16);
        assert_eq!(amiga.missing_font.as_deref(), Some("Amiga Topaz 2+"));
    }

    /// An XBIN without a font of its own gets the screen's font of the height it names.
    #[test]
    fn an_xbin_without_a_font_gets_the_screens() {
        let mut small = xbin_header(1, 1, 8, 0);
        small.extend(b"a\x07");
        assert_eq!(open_as(Format::Xbin, &small).font.height(), 8);
        let mut ega = xbin_header(1, 1, 14, 0);
        ega.extend(b"a\x07");
        assert_eq!(open_as(Format::Xbin, &ega).font.height(), 14);
        let mut usual = xbin_header(1, 1, 16, 0);
        usual.extend(b"a\x07");
        assert_eq!(open_as(Format::Xbin, &usual).font.height(), 16);
        assert!(!open_as(Format::Xbin, &usual).own_font);
        let mut own = xbin_header(1, 1, 2, 2);
        own.extend([0u8; 512]);
        own.extend(b"a\x07");
        assert!(open_as(Format::Xbin, &own).own_font);
    }

    #[test]
    fn nothing_drawn_is_no_picture() {
        for bytes in [&b""[..], b"\r\n\r\n", b"\x1b[2J", b"\x1a hidden"] {
            assert_eq!(
                open(Format::Ansi, bytes, &Limits::default()).err(),
                Some(Error::Empty)
            );
        }
    }

    fn look_of(format: Format, year: &str, flags: u8) -> Look {
        let mut record = sauce::record(sauce::CHARACTER, 1, [80, 1], flags, "");
        record[82..90].copy_from_slice(year.as_bytes());
        open_as(format, &with_record(b"x", record)).look()
    }

    /// The flags decide, each for itself. Where they say nothing, the year does.
    #[test]
    fn the_look_follows_the_flags_and_then_the_year() {
        let dos = |look: Look| (look.nine, look.dos_aspect);
        assert_eq!(dos(look_of(Format::Ansi, "19960901", 0)), (true, true));
        assert_eq!(dos(look_of(Format::Ansi, "20190724", 0)), (false, false));
        assert_eq!(dos(look_of(Format::Ansi, "19991231", 0)), (true, true));
        assert_eq!(dos(look_of(Format::Ansi, "20000101", 0)), (false, false));
        // 8 pixels and a DOS screen, said in 1996 and in 2019.
        assert_eq!(
            dos(look_of(Format::Ansi, "19960901", 0b01010)),
            (false, true)
        );
        assert_eq!(
            dos(look_of(Format::Ansi, "20190724", 0b01010)),
            (false, true)
        );
        // 9 pixels and square.
        assert_eq!(
            dos(look_of(Format::Ansi, "19960901", 0b10100)),
            (true, false)
        );
        // Only one of the two said: the other follows the year.
        assert_eq!(
            dos(look_of(Format::Ansi, "19960901", 0b00010)),
            (false, true)
        );
        assert_eq!(
            dos(look_of(Format::Ansi, "20190724", 0b00100)),
            (true, false)
        );
        // Both bits set says nothing.
        assert_eq!(
            dos(look_of(Format::Ansi, "20190724", 0b11110)),
            (false, false)
        );
        assert!(look_of(Format::Ansi, "20190724", 1).ice);
        // An old text with a record is for the DOS screen too.
        assert_eq!(dos(look_of(Format::Text, "19960901", 0)), (true, true));
    }

    #[test]
    fn without_a_year_ansi_is_old_and_text_is_new() {
        let dos = |format, bytes: &[u8]| {
            let look = open_as(format, bytes).look();
            (look.nine, look.dos_aspect)
        };
        assert_eq!(dos(Format::Ansi, b"x"), (true, true));
        assert_eq!(dos(Format::Ice, b"x"), (true, true));
        assert_eq!(dos(Format::Bin, b"x\x07"), (true, true));
        assert_eq!(dos(Format::Text, b"x"), (false, false));
        assert_eq!(dos(Format::Diz, b"x"), (false, false));
        let mut xb = xbin_header(1, 1, 16, 0);
        xb.extend(b"a\x07");
        assert_eq!(dos(Format::Xbin, &xb), (false, false));
    }

    /// A piece in the EGA's font of 14 rows is for its screen of 350 lines: 640 by 350 shown
    /// as 640 by 480.
    #[test]
    fn the_ega_screen_is_stretched_more() {
        let record = sauce::record(sauce::CHARACTER, 1, [80, 25], 0b01010, "IBM EGA");
        let screen = open_as(
            Format::Ansi,
            &with_record(&[&b"\x1b[25;80H"[..], b"x"].concat(), record),
        );
        let look = screen.look();
        assert_eq!((look.nine, look.dos_aspect), (false, true));
        assert_eq!(screen.native_size(look), (640, 350));
        assert_eq!(screen.size(look), (640, 480));
    }

    /// An XBIN keeps 8-pixel cells even when it's old: only its aspect follows the year.
    #[test]
    fn an_old_xbin_is_stretched_but_keeps_eight_pixels() {
        let mut xb = xbin_header(1, 1, 16, 0);
        xb.extend(b"a\x07");
        let mut record = sauce::record(sauce::XBIN, 0, [1, 1], 0, "");
        record[82..90].copy_from_slice(b"19960901");
        let look = open_as(Format::Xbin, &with_record(&xb, record)).look();
        assert_eq!((look.nine, look.dos_aspect), (false, true));
    }

    #[test]
    fn sizes_follow_the_look() {
        let screen = open_as(Format::Ansi, &[&b"\x1b[25;80H"[..], b"x"].concat());
        assert_eq!((screen.grid.width(), screen.grid.height()), (80, 25));
        let look = |nine, dos_aspect| Look {
            nine,
            dos_aspect,
            ice: false,
            blink_off: false,
        };
        // The DOS screen: 720 by 400 shown as 720 by 540.
        assert_eq!(screen.native_size(look(true, true)), (720, 400));
        assert_eq!(screen.size(look(true, true)), (720, 540));
        // 8 pixels on a DOS screen: 640 by 400 shown as 640 by 480.
        assert_eq!(screen.size(look(false, true)), (640, 480));
        assert_eq!(screen.size(look(false, false)), (640, 400));
        assert_eq!(screen.size(look(true, false)), (720, 400));
        // Within a box, larger or smaller, in the same shape.
        assert_eq!(
            screen.size_within(look(false, false), (1280, 2000)),
            (1280, 800)
        );
        assert_eq!(
            screen.size_within(look(false, false), (4000, 200)),
            (320, 200)
        );
        assert_eq!(
            screen.size_within(look(true, true), (1440, 1080)),
            (1440, 1080)
        );
        assert_eq!(screen.size_within(look(false, false), (1, 1)), (1, 1));
    }
}
