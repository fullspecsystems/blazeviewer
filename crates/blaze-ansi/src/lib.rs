//! **Scene art** (task #173, phase 7): the ANSI, BinaryText and XBIN files of the BBS years, the
//! files of three drawing programs (Artworx, iCE Draw, TundraDraw) and the `.nfo` and `.diz`
//! texts that came with them, read into a grid of cells and drawn into a picture in the DOS font.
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
mod editors;
mod font;
mod grid;
pub mod outline;
mod palette;
pub mod sauce;
mod xbin;

pub use bin::{looks_like_binary_text, USUAL_WIDTH};
pub use draw::{MAX_PIXELS, MAX_SIDE};
pub use editors::{is_adf, is_idf, is_tundra};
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
    /// A file whose header and parts don't fit together, or that isn't what its name says.
    Malformed(&'static str),
    /// Not a part of the picture, or not a size, that can be drawn.
    BadRegion,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Empty => f.write_str("nothing is drawn in this file"),
            Error::TooLarge => f.write_str("the file asks for a larger picture than is allowed"),
            Error::Malformed(why) => write!(f, "not readable: {why}"),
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
    /// `.adf`: Artworx. Only its name says so, and that it begins like one.
    Adf,
    /// `.idf`: iCE Draw.
    Idf,
    /// `.tnd`: TundraDraw.
    Tundra,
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
            "adf" => Format::Adf,
            "idf" => Format::Idf,
            "tnd" => Format::Tundra,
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
    Artworx,
    IceDraw,
    Tundra,
}

/// How long blinking text is there, and then how long it's gone: VGA changes over every 16
/// pictures of its 70 a second.
pub const BLINK_HALF: std::time::Duration = std::time::Duration::from_micros(228_571);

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
    // Limits that allow nothing allow no picture. (A width of none made a reader panic.)
    if limits.max_columns == 0 || limits.max_cells == 0 {
        return Err(Error::TooLarge);
    }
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
    } else if let Some(kind) = editor_of(format, body) {
        let drawn = match kind {
            Kind::Artworx => editors::read_adf(body, limits)?,
            Kind::IceDraw => editors::read_idf(body, limits)?,
            _ => {
                // Before a record, the last byte is the end-of-file mark and no character.
                let body = match body {
                    [art @ .., 0x1A] if sauce.is_some() => art,
                    _ => body,
                };
                editors::read_tundra(body, told.unwrap_or(80), limits)?
            }
        };
        own_font = drawn.font.is_some();
        font = drawn.font.unwrap_or(font);
        // Sixteen colours of their own to paint with: the top bit is a bright background.
        let ice = drawn.palette.is_some();
        palette = drawn.palette.unwrap_or(palette);
        (drawn.canvas, kind, ice)
    } else if is_binary_text(format, sauce.as_ref()) {
        let canvas = bin::read(body, told.unwrap_or(USUAL_WIDTH), limits)?;
        let ice = sauce.as_ref().is_some_and(Sauce::ice);
        (canvas, Kind::BinaryText, ice)
    } else {
        let script = Script::of(format, body, told, limits);
        let played = ansi::play(&script.bytes, script.width, limits, script.plain);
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

/// What the player gets of a file that's played: its bytes without the record, how wide the
/// grid is, and whether it's plain text.
struct Script<'a> {
    bytes: std::borrow::Cow<'a, [u8]>,
    width: u32,
    plain: bool,
}

impl Script<'_> {
    /// `body` is the file without its record, and `told` the width the record gives.
    fn of<'a>(format: Format, body: &'a [u8], told: Option<u32>, limits: &Limits) -> Script<'a> {
        use std::borrow::Cow;
        let is_text = matches!(format, Format::Text | Format::Diz);
        // Text saved as UTF-8 by an editor of today is turned back into DOS codes.
        let turned = is_text.then(|| cp437::from_utf8(body)).flatten();
        let bytes = turned.map_or(Cow::Borrowed(body), Cow::Owned);
        let plain = is_text && !bytes.contains(&0x1B);
        let width = match told {
            Some(columns) => columns,
            // Plain text isn't wrapped: it's as wide as its longest line, up to the widest a
            // text screen got. A line longer than that counts on the screen's wrap, as a logo
            // saved as one line of 230 characters does.
            None if plain => match longest_line(&bytes) {
                longest @ 81..=WIDEST_TEXT => longest,
                _ => 80,
            },
            None => 80,
        };
        Script {
            bytes,
            width: width.min(limits.max_columns),
            plain,
        }
    }
}

/// Which drawing program's file this is, if one's: iCE Draw's and TundraDraw's say so in their
/// first bytes under any name, and those names mean nothing else. An Artworx file has only its
/// name, so with that name it's read as one or not at all.
fn editor_of(format: Format, body: &[u8]) -> Option<Kind> {
    if editors::is_idf(body) || format == Format::Idf {
        Some(Kind::IceDraw)
    } else if editors::is_tundra(body) || format == Format::Tundra {
        Some(Kind::Tundra)
    } else {
        (format == Format::Adf).then_some(Kind::Artworx)
    }
}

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
    /// since then for square pixels and 8-pixel cells. Without a year, an ANSI, BinaryText,
    /// Artworx or iCE Draw file counts as old and a text, XBIN or TundraDraw file as new. A
    /// file with a font of its own gets 8 pixels unless it says 9.
    pub fn look(&self) -> Look {
        let says = self.sauce.as_ref();
        let old = match says.and_then(|s| s.date) {
            Some(date) => date.year < 2000,
            // Artworx and iCE Draw were DOS programs. TundraDraw came later, for Windows.
            None => match self.kind {
                Kind::Xbin | Kind::Tundra => false,
                Kind::Artworx | Kind::IceDraw => true,
                _ => matches!(self.format, Format::Ansi | Format::Ice | Format::Bin),
            },
        };
        Look {
            // A file with a font of its own was drawn for that font's eight pixels.
            nine: says
                .and_then(Sauce::nine)
                .unwrap_or(old && matches!(self.kind, Kind::Ansi | Kind::BinaryText)),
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

    /// The rows `from..from + rows` as a piece of their own, blank where this one has none:
    /// what a screen of `rows` rows shows once it has scrolled down to `from`. A piece that's
    /// being played is drawn this way, so that every picture of the screen has the same size
    /// whatever has arrived. At most the cells a piece may have ([`Limits::default`]).
    pub fn window(&self, from: u32, rows: u32) -> Art {
        let most = (Limits::default().max_cells / self.grid.width() as usize).max(1);
        let rows = rows.clamp(1, most.min(u32::MAX as usize) as u32);
        Art {
            grid: self.grid.window(from, rows),
            font: self.font.clone(),
            sauce: self.sauce.clone(),
            missing_font: self.missing_font.clone(),
            ..*self
        }
    }

    /// Draws the part `[left, top, right, bottom]` of the picture, each from 0 to 1, into `out`
    /// pixels: RGBA, opaque, `out.0 * out.1 * 4` bytes. The whole picture is `[0, 0, 1, 1]`.
    ///
    /// Any size is fine, and a whole multiple of the font's pixels is exact. At most
    /// [`MAX_PIXELS`] a call, and no side longer than [`MAX_SIDE`].
    pub fn draw(&self, look: Look, part: [f64; 4], out: (u32, u32)) -> Result<Vec<u8>, Error> {
        draw::draw(self, look, part, out)
    }
}

/// An ANSI file played a few bytes at a time, the way a modem delivered it to a screen: a
/// picture that builds up, and the groundwork for playing at modem speed.
///
/// [`whole`](Self::whole) is the file played to its end, so its size is known from the start.
/// [`so_far`](Self::so_far) is what's drawn after the bytes played up to now, and is the same
/// as the whole once everything is played.
pub struct Playback {
    whole: Art,
    so_far: Art,
    player: ansi::Player,
    bytes: Vec<u8>,
    /// The cells are lent to `so_far` and have to come back before playing on.
    lent: bool,
    /// What the player was made with, for starting over.
    width: u32,
    plain: bool,
    limits: Limits,
    /// iCE colours as the record or the name says, until the file switches them itself.
    ice_at_first: bool,
}

impl Playback {
    /// `None` unless the file is one that's played: a BinaryText and an XBIN are a screen's
    /// memory and have no order in time. Also `None` for a file with nothing to show.
    pub fn new(format: Format, bytes: &[u8], limits: &Limits) -> Option<Playback> {
        let whole = open(format, bytes, limits).ok()?;
        if whole.kind != Kind::Ansi {
            return None;
        }
        let (record, end) = sauce::find(bytes);
        let told = record
            .as_ref()
            .and_then(Sauce::columns)
            .filter(|&columns| columns <= limits.max_columns);
        let script = Script::of(format, &bytes[..end], told, limits);
        let player = ansi::Player::new(&script.bytes, script.width, limits, script.plain);
        let ice_at_first = record.as_ref().map_or(format == Format::Ice, Sauce::ice);
        let mut playback = Playback {
            so_far: Art {
                grid: Grid::blank(whole.grid.width(), 1),
                ice: ice_at_first,
                ..whole.clone()
            },
            whole,
            player,
            width: script.width,
            plain: script.plain,
            limits: *limits,
            ice_at_first,
            bytes: script.bytes.into_owned(),
            lent: false,
        };
        playback.show();
        Some(playback)
    }

    /// Back to the start, with nothing drawn, to play it once more.
    pub fn rewind(&mut self) {
        self.player = ansi::Player::new(&self.bytes, self.width, &self.limits, self.plain);
        // What was lent belonged to the player that's gone.
        self.lent = false;
        self.so_far.ice = self.ice_at_first;
        self.show();
    }

    /// The file played to its end.
    pub fn whole(&self) -> &Art {
        &self.whole
    }

    /// What's drawn so far. Always at least one row, so that it can be drawn.
    pub fn so_far(&self) -> &Art {
        &self.so_far
    }

    /// How many bytes there are to play, and how many are played.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn position(&self) -> usize {
        self.player.position()
    }

    /// Where the next character goes: column and row. The row may be one that isn't there yet.
    pub fn cursor(&self) -> (u32, u32) {
        self.player.cursor()
    }

    /// Plays on through at least `bytes` more, never stopping inside a code. `false` when the
    /// end is reached. At 2,400 baud a second is 240 bytes, at 28,800 it's 2,880.
    pub fn advance(&mut self, bytes: usize) -> bool {
        if self.lent {
            let grid = std::mem::replace(&mut self.so_far.grid, Grid::blank(1, 1));
            self.player.canvas.take_back(grid);
            self.lent = false;
        }
        let more = self.player.run(&self.bytes, bytes);
        self.show();
        more
    }

    /// Puts what's played into `so_far`.
    fn show(&mut self) {
        if let Some(ice) = self.player.ice() {
            self.so_far.ice = ice;
        }
        let canvas = &mut self.player.canvas;
        self.so_far.cut_short = canvas.cut_short;
        let width = self.whole.grid.width();
        if canvas.rows() == 0 {
            self.so_far.grid = Grid::blank(width, 1);
        } else if width < canvas.width() {
            // A `.diz` is cut to the columns it uses in the end: the same cut all along.
            let grid = canvas.lend();
            self.so_far.grid = grid.cut_to(width);
            canvas.take_back(grid);
        } else {
            self.so_far.grid = canvas.lend();
            self.lent = true;
        }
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

    /// Sixteen colours that are nobody's default: each is its number in red and green.
    const OWN: [[u8; 3]; 16] = {
        let mut own = [[0u8; 3]; 16];
        let mut i = 0;
        while i < 16 {
            own[i] = [i as u8 * 4, 63 - i as u8 * 4, 21];
            i += 1;
        }
        own
    };

    /// The colour of a drawn picture's first pixel, at the font's own size.
    fn first_pixel(art: &Art) -> [u8; 3] {
        let look = art.look();
        let rgba = art
            .draw(look, [0.0, 0.0, 1.0, 1.0], art.native_size(look))
            .unwrap();
        [rgba[0], rgba[1], rgba[2]]
    }

    /// An Artworx and an iCE Draw file paint with their own sixteen colours in their own
    /// font: the attribute's top bit is a bright background, cells are 8 pixels wide, and
    /// without a date they're taken for the DOS screen they were drawn on.
    #[test]
    fn artworx_and_ice_draw_bring_their_font_and_colours() {
        use crate::editors::tests::{adf, idf};
        // One cell: a blank on background 15, in a font with nothing in it.
        let files = [
            (
                Format::Adf,
                adf(&OWN, [0; 16], &[b' ', 0xF0]),
                Kind::Artworx,
                80,
            ),
            (
                Format::Idf,
                idf(1, &[b' ', 0xF0], [0; 16], &OWN),
                Kind::IceDraw,
                1,
            ),
        ];
        for (format, file, kind, columns) in files {
            let art = open_as(format, &file);
            assert_eq!(art.kind, kind);
            assert_eq!((art.grid.width(), art.grid.height()), (columns, 1));
            // The top bit is set in a cell, and it's a colour here.
            assert!(art.own_font && art.ice && art.has_blink);
            let look = art.look();
            assert_eq!((look.nine, look.dos_aspect, look.ice), (false, true, true));
            // 60 of 63 in red, 3 of 63 in green: colour 15, not a blinking 7.
            assert_eq!(first_pixel(&art), [243, 12, 85], "{kind:?}");
            assert!(Playback::new(format, &file, &Limits::default()).is_none());
        }
    }

    /// An iCE Draw or TundraDraw file is known by how it begins, under any name. A file with
    /// one of the three names that doesn't begin like one is not played as ANSI instead.
    #[test]
    fn a_drawing_programs_file_is_known_by_its_first_bytes() {
        use crate::editors::tests::{idf, tundra};
        let ice_draw = idf(2, &[b'a', 0x07, b'b', 0x07], [0; 16], &OWN);
        assert_eq!(open_as(Format::Ansi, &ice_draw).kind, Kind::IceDraw);
        let tundra = tundra(&[2, b'T', 0, 1, 2, 3]);
        assert_eq!(open_as(Format::Bin, &tundra).kind, Kind::Tundra);
        for format in [Format::Adf, Format::Idf, Format::Tundra] {
            let other = open(format, b"\x1b[1;31mjust an ANSI file", &Limits::default());
            assert!(matches!(other, Err(Error::Malformed(_))), "{format:?}");
        }
        // An Artworx file has nothing but its name.
        let artworx = crate::editors::tests::adf(&OWN, [0; 16], &[b'x', 7]);
        assert_eq!(open_as(Format::Ansi, &artworx).kind, Kind::Ansi);
    }

    /// A TundraDraw file has colours of 24 bits, square pixels and the screen's font, and is
    /// as wide as its record says.
    #[test]
    fn a_tundra_file_is_drawn_in_its_own_colours() {
        use crate::editors::tests::tundra;
        let body = tundra(&[4, b' ', 0, 200, 100, 50, b'a', b'b', b'c']);
        let art = open_as(Format::Tundra, &body);
        assert_eq!(
            (art.kind, art.grid.width(), art.grid.height()),
            (Kind::Tundra, 80, 1)
        );
        assert!(!art.own_font && !art.ice && !art.has_blink);
        let look = art.look();
        assert_eq!((look.nine, look.dos_aspect), (false, false));
        assert_eq!(first_pixel(&art), [200, 100, 50]);
        let narrow = with_record(&body, sauce::record(sauce::CHARACTER, 1, [3, 2], 0, ""));
        let art = open_as(Format::Tundra, &narrow);
        assert_eq!((art.grid.width(), art.grid.height()), (3, 2));
        assert_eq!(art.grid.text(), " ab\nc\n");
    }

    /// Limits that allow no column or no cell give no picture, of any kind of file, and an
    /// Artworx file's 80 columns need 80 to be allowed. Nothing panics.
    #[test]
    fn limits_that_allow_nothing_give_nothing() {
        use crate::editors::tests::{adf, idf, tundra};
        let artworx = adf(&OWN, [0; 16], &[b'x', 7]);
        let mut xbin = xbin::header(2, 1, 16, 0);
        xbin.extend(b"a\x07b\x07");
        let files = [
            (Format::Ansi, b"art".to_vec()),
            (Format::Text, b"text".to_vec()),
            (Format::Bin, b"a\x07b\x07".to_vec()),
            (Format::Xbin, xbin),
            (Format::Adf, artworx.clone()),
            (Format::Idf, idf(2, &[b'a', 7], [0; 16], &OWN)),
            (Format::Tundra, tundra(b"abc")),
        ];
        for nothing in [(0, 100), (100, 0), (0, 0)] {
            let limits = Limits {
                max_columns: nothing.0,
                max_cells: nothing.1,
            };
            for (format, file) in &files {
                assert_eq!(
                    open(*format, file, &limits).err(),
                    Some(Error::TooLarge),
                    "{format:?}"
                );
                assert!(Playback::new(*format, file, &limits).is_none());
            }
        }
        // One column is a limit like any other.
        let narrow = Limits {
            max_columns: 1,
            max_cells: 100,
        };
        assert_eq!(
            open(Format::Tundra, &tundra(b"abc"), &narrow)
                .unwrap()
                .grid
                .height(),
            3
        );
        assert_eq!(
            open(Format::Bin, b"a\x07b\x07", &narrow)
                .unwrap()
                .grid
                .width(),
            1
        );
        assert_eq!(
            open(Format::Adf, &artworx, &narrow).err(),
            Some(Error::TooLarge)
        );
        let just = Limits {
            max_columns: 80,
            max_cells: 80,
        };
        assert_eq!(open(Format::Adf, &artworx, &just).unwrap().grid.width(), 80);
    }

    /// A screen's window into a piece: the rows asked for, and blank ones past its end.
    #[test]
    fn a_window_is_some_rows_of_a_piece_and_blank_past_its_end() {
        let art = open_as(Format::Ansi, b"one\r\ntwo\r\nthree");
        assert_eq!(art.grid.height(), 3);
        let screen = art.window(1, 4);
        assert_eq!((screen.grid.width(), screen.grid.height()), (80, 4));
        assert_eq!(screen.grid.text(), "two\nthree\n\n\n");
        assert_eq!(screen.look(), art.look());
        // Whatever is asked for, it's a piece that can be drawn.
        assert_eq!(art.window(99, 0).grid.height(), 1);
        assert_eq!(art.window(u32::MAX, 2).grid.text(), "\n\n");
        assert_eq!(art.window(0, u32::MAX).grid.height(), 25_000);
        // Two rows of the three, at the font's own size: 640 by 32.
        let look = art.look();
        let two = art.window(0, 2);
        assert_eq!(two.native_size(look), (art.native_size(look).0, 32));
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
            ("adf", Format::Adf),
            ("IDF", Format::Idf),
            ("tnd", Format::Tundra),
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

    /// Played at any speed, a file ends as the picture it is when played at once, and until
    /// then there's always something to draw.
    #[test]
    fn playing_a_few_bytes_at_a_time_ends_in_the_whole_picture() {
        let file = with_record(
            b"\x1b[2J\x1b[1;33;44mone\r\n\x1b[5;10H\xdb\xb0\x1b[?33h\x1b[5;41mtwo",
            sauce::record(sauce::CHARACTER, 1, [40, 5], 0, ""),
        );
        for step in [1, 3, 11, 10_000] {
            let mut playback = Playback::new(Format::Ansi, &file, &Limits::default()).unwrap();
            assert_eq!(playback.position(), 0);
            assert_eq!(playback.so_far().grid.height(), 1);
            let look = playback.whole().look();
            let mut rounds = 0;
            loop {
                let more = playback.advance(step);
                let so_far = playback.so_far();
                assert!(so_far.grid.height() >= 1);
                assert_eq!(so_far.grid.width(), 40);
                assert!(so_far.draw(look, [0.0, 0.0, 1.0, 1.0], (40, 8)).is_ok());
                rounds += 1;
                assert!(rounds < 1000);
                if !more {
                    break;
                }
            }
            assert_eq!(playback.so_far().grid, playback.whole().grid, "step {step}");
            assert_eq!(playback.so_far().ice, playback.whole().ice);
            assert!(playback.position() <= playback.len());
            // Playing on at the end changes nothing.
            assert!(!playback.advance(5));
            assert_eq!(playback.so_far().grid, playback.whole().grid);
            // Once more from the start: nothing is drawn, and it ends in the same picture.
            playback.rewind();
            assert_eq!(
                (playback.position(), playback.so_far().grid.height()),
                (0, 1)
            );
            assert_eq!(playback.so_far().grid.text().trim(), "");
            while playback.advance(step) {}
            assert_eq!(
                playback.so_far().grid,
                playback.whole().grid,
                "again, step {step}"
            );
            assert_eq!(playback.so_far().ice, playback.whole().ice);
        }
    }

    #[test]
    fn playing_follows_the_cursor_and_the_switch_for_ice() {
        let mut playback =
            Playback::new(Format::Ansi, b"ab\r\ncd\x1b[?33hef", &Limits::default()).unwrap();
        assert!(!playback.so_far().ice);
        playback.advance(2);
        assert_eq!(
            (playback.cursor(), playback.so_far().grid.text().as_str()),
            ((2, 0), "ab\n")
        );
        playback.advance(4);
        assert_eq!(playback.cursor(), (2, 1));
        assert!(!playback.so_far().ice);
        playback.advance(1);
        assert!(
            playback.so_far().ice,
            "the switch was played, whole as it is"
        );
        // One byte was asked for and the code's six were played: a code is never cut.
        assert_eq!(playback.position(), 12);
    }

    /// A `.diz` is as wide as the columns it uses all the way through.
    #[test]
    fn a_diz_is_played_at_its_cut_width() {
        let file = b"\x1b[1mab\r\ncde";
        let mut playback = Playback::new(Format::Diz, file, &Limits::default()).unwrap();
        assert_eq!(playback.whole().grid.width(), 3);
        while playback.advance(1) {
            assert_eq!(playback.so_far().grid.width(), 3);
        }
        assert_eq!(playback.so_far().grid, playback.whole().grid);
    }

    #[test]
    fn a_screens_memory_and_an_empty_file_are_not_played() {
        let limits = Limits::default();
        assert!(Playback::new(Format::Bin, b"a\x07b\x07", &limits).is_none());
        let mut xb = xbin_header(1, 1, 16, 0);
        xb.extend(b"a\x07");
        assert!(Playback::new(Format::Xbin, &xb, &limits).is_none());
        assert!(Playback::new(Format::Ansi, b"", &limits).is_none());
        assert!(Playback::new(Format::Ansi, b"x", &limits).is_some());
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
