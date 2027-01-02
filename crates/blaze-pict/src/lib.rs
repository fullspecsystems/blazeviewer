//! **Apple PICT** (task #457): the pictures of the classic Mac, read into one image.
//!
//! A PICT is a recording of QuickDraw's drawing commands: lines, shapes and text, bitmaps, and
//! since QuickTime also pictures in other formats, most often a JPEG. A file begins with 512
//! bytes that say nothing, then the picture's frame, its version, and one command after the
//! other until the one that ends it.
//!
//! ```text
//! bytes ──read──▶ Picture (RGBA, and Notes on what's in it and what wasn't drawn)
//! ```
//!
//! What's drawn: every kind of bitmap (1 to 8 bits with a colour table, 16 and 32 bits direct,
//! packed or not), embedded pictures through a decoder that the caller brings, as this crate
//! knows no JPEG, and QuickDraw's lines and shapes: rectangles, rounded ones, ovals, arcs,
//! polygons and regions, with the pen, the patterns, the colours and the clip as the commands
//! set them. Nothing is smoothed, as nothing was. Text is drawn by the caller, as this crate
//! has no fonts: a [`Host`] is asked for each run, and what it doesn't draw is counted in
//! [`Notes`], so that whoever shows the picture can say so. A picture of which nothing could be drawn is
//! an [`Error`], never a white page: the system's own reader gives white pages for a third of
//! the old files it's handed, without a word.
//!
//! A file is gone through twice: once to see what there is to draw and how fine it is, and once
//! to draw it. A picture of nothing but bitmaps is as large as they are, and one with lines or
//! text in it is never smaller than its frame.
//!
//! Pure: no I/O and no unsafe code. Every file here is untrusted. The picture's memory is made
//! only once the first pass has found something to draw, and never past [`Limits`], whatever
//! the frame says. Every loop uses up input or counted work, and there's no recursion.

#![forbid(unsafe_code)]

mod bits;
mod canvas;
mod draw;
mod region;
mod walk;
mod words;

#[cfg(test)]
mod tests;

pub use walk::{begins_as_pict, looks_like_pict, read, read_with};

/// What a file may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The longest side of the picture, in pixels.
    pub max_side: u32,
    /// The most pixels of the picture.
    pub max_pixels: u64,
    /// The most commands that are read. A file of nothing but no-ops ends there.
    pub max_ops: u32,
    /// The most work for drawing a file, in units that are each about what half a painted pixel takes: pixels unpacked
    /// and drawn, rows stepped over, spans, and what the caller's letters and pictures cost. All from one account,
    /// for a file that draws over itself again and again or has bitmaps of thousands of rows with nothing in them.
    /// Looking at the file before it's drawn may take as much again, which is little work: no pixel is painted.
    pub max_work: u64,
    /// The most runs of text the caller is asked to draw. Each one is its work, which this crate can't count.
    pub max_texts: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_side: 30_000,
            max_pixels: 64_000_000,
            max_ops: 1_000_000,
            max_work: 512_000_000,
            max_texts: 10_000,
        }
    }
}

/// The picture, drawn. Opaque RGBA on white, which is QuickDraw's paper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub notes: Notes,
}

/// What's in a picture, and what of it wasn't drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes {
    /// 1 or 2.
    pub version: u8,
    /// The frame it says it has, in its own units (72 to the inch): width and height.
    pub frame: (u32, u32),
    /// Bitmaps that were drawn.
    pub bitmaps: u32,
    /// Embedded pictures that the caller's decoder drew.
    pub embedded: u32,
    /// The formats of embedded pictures that nobody could read, such as `rpza`.
    pub unread: Vec<[u8; 4]>,
    /// Lines and shapes that were drawn.
    pub drawn_shapes: u32,
    /// Lines and shapes that weren't. None now, as all of them are.
    pub shapes: u32,
    /// Runs of text that the caller drew.
    pub drawn_texts: u32,
    /// Runs of text that weren't drawn: the caller draws none, or not this one.
    pub texts: u32,
    /// Bitmaps that couldn't be drawn: damaged, or of a kind this doesn't know.
    pub bad_bitmaps: u32,
    /// A bitmap or embedded picture was cut to a shape that isn't a rectangle, or drawn in a way other than copying. It's drawn
    /// as a rectangle, copied.
    pub simplified: bool,
    /// The file ended, or a limit was reached, before the command that ends a picture.
    pub cut_short: bool,
}

impl Notes {
    /// Whether something of the picture is missing from what was drawn.
    pub fn incomplete(&self) -> bool {
        self.shapes > 0
            || self.texts > 0
            || self.bad_bitmaps > 0
            || !self.unread.is_empty()
            || self.cut_short
    }
}

/// Why there's no picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It doesn't begin as a PICT does, with or without the 512 bytes before it.
    NotPict,
    /// It's a PICT, and nothing of it could be drawn. The notes say what's in it.
    NothingDrawn(Notes),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotPict => write!(f, "not a PICT picture"),
            Error::NothingDrawn(notes) => {
                let mut what = Vec::new();
                // Beside a picture nobody could read, the text is the note a Mac without QuickTime showed in its place. The
                // picture is what the file is about.
                if notes.texts > 0 && notes.unread.is_empty() {
                    what.push("text that couldn't be drawn".to_string());
                }
                for codec in &notes.unread {
                    what.push(format!(
                        "a picture in the format \u{201c}{}\u{201d}",
                        String::from_utf8_lossy(codec).trim_end()
                    ));
                }
                if notes.bad_bitmaps > 0 {
                    what.push("damaged bitmaps".to_string());
                }
                match what.is_empty() {
                    true => write!(f, "a PICT with nothing in it to draw"),
                    false => write!(f, "a PICT with only {}", what.join(" and ")),
                }
            }
        }
    }
}

impl std::error::Error for Error {}

/// What this crate can't do itself, and whoever calls it may be able to: it has no decoder for other formats and no fonts.
pub trait Host {
    /// A picture in another format inside the PICT. `None`: it can't be read, and the notes name its format.
    fn picture(&mut self, embedded: &Embedded) -> Option<Decoded>;

    /// Whether [`Host::letters`] draws anything at all. A picture of nothing but text gets no memory if not.
    fn draws_text(&self) -> bool {
        false
    }

    /// A run of text, as how much of each pixel its letters cover. `None`: it isn't drawn, and the notes count it.
    fn letters(&mut self, text: &Text) -> Option<Letters> {
        let _ = text;
        None
    }
}

/// A run of text in a picture: some words on one line, in one font.
#[derive(Debug, Clone, PartialEq)]
pub struct Text<'a> {
    /// The words, from Mac Roman.
    pub words: &'a str,
    /// The font's name, where the picture gives it or the number is one of the first Macs' own: `Geneva`, `Times`. Empty
    /// otherwise.
    pub font: &'a str,
    /// QuickDraw's number for the font.
    pub font_number: i16,
    /// The size to draw at, in pixels of the picture as it's drawn: the size in points, made larger or smaller as the picture is.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub outline: bool,
    pub shadow: bool,
    pub condensed: bool,
    pub extended: bool,
}

/// A run of text as the caller drew it: a small picture of how much of each pixel the letters cover.
#[derive(Debug, Clone)]
pub struct Letters {
    pub width: u32,
    pub height: u32,
    /// Where this picture's corner is, from the start of the text on its baseline: to the right, and down. Letters stand on
    /// the baseline, so `top` is mostly less than nought.
    pub left: i32,
    pub top: i32,
    /// `width * height` bytes: 0 for nothing, 255 for all of the pixel.
    pub cover: Vec<u8>,
}

/// A picture in another format inside a PICT, as QuickTime put it there.
#[derive(Debug, Clone, Copy)]
pub struct Embedded<'a> {
    /// Its format by QuickTime's four letters: `jpeg`, `png `, `tiff`, `rpza` and so on.
    pub codec: [u8; 4],
    pub data: &'a [u8],
    /// The size it says it has.
    pub width: u16,
    pub height: u16,
}

/// What the caller's decoder made of an [`Embedded`] picture: RGBA, `width * height * 4` bytes.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
