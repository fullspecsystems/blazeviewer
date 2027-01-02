//! The lines of a text file (task #173), for Windows and Linux: where each letter goes, and its picture. The Mac has AppKit for this.
//!
//! A line is shaped as a whole, with the same engine as subtitles, so ligatures, Hebrew, Arabic and India's scripts come out right. The
//! text and what's selected in it are the core's (`blaze_app_core::text_file::view`). This only answers two questions about a drawn
//! line: which letter is at a place, and where some letters are.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::fontdb::{self, Database, Source};
use cosmic_text::{
    Attrs, AttrsList, Family, FeatureTag, FontFeatures, FontSystem, Hinting, ShapeLine, Shaping,
    Style, SwashCache, SwashContent, Weight, Wrap,
};
use unicode_segmentation::UnicodeSegmentation;

mod flow;
mod read;
pub use flow::{Flow, Kind, Manner, Room, Row, Side};
pub use read::{letters_of, words_of};

/// Which picture of a letter: the font, the letter, its size and how far it is between two pixels.
pub type GlyphKey = cosmic_text::CacheKey;

/// Part of a line that isn't upright and regular, as bytes of its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Styled {
    pub from: u32,
    pub to: u32,
    pub bold: bool,
    pub italic: bool,
}

/// The attributes of a line, before some of its letters get others. The line's own are said for all of it: what has none counts for
/// nothing when a word is looked at, and then the end of a word gets the font of its beginning (cosmic-text 0.19, `ShapeWord::build`).
fn all_of(text: &str, plain: &Attrs) -> AttrsList {
    let mut list = AttrsList::new(plain);
    list.add_span(0..text.len(), plain);
    list
}

/// A letter to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub key: GlyphKey,
    /// Whole pixels from where the line starts on its baseline.
    pub x: i32,
    pub y: i32,
    /// The byte of the text that it's for. That says its colour.
    pub at: u32,
}

/// What somebody takes for one letter, and the room it has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    from: u32,
    to: u32,
    x: f32,
    w: f32,
    /// It's in a word that runs from right to left.
    rtl: bool,
}

/// A line with its letters placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub glyphs: Vec<Glyph>,
    /// From left to right.
    cells: Vec<Cell>,
    pub width: f32,
    bytes: u32,
}

impl Line {
    /// How much memory it takes, for those who keep many.
    pub fn bytes(&self) -> usize {
        let glyphs = self.glyphs.capacity() * std::mem::size_of::<Glyph>();
        let cells = self.cells.capacity() * std::mem::size_of::<Cell>();
        std::mem::size_of::<Line>() + glyphs + cells
    }

    /// The place between two letters that's nearest to `x`, as a byte of the text.
    pub fn place_at(&self, x: f32) -> usize {
        let Some(last) = self.cells.last() else {
            return 0;
        };
        // Beyond either end it's that end, whichever way its letters run.
        let cell = self.cells.iter().find(|c| x < c.x + c.w).unwrap_or(last);
        let left_half = x < cell.x + cell.w / 2.0;
        (if left_half != cell.rtl {
            cell.from
        } else {
            cell.to
        }) as usize
    }

    /// Where these letters are, from left to right. In a line with Hebrew and English that can be more than one place.
    pub fn parts(&self, from: u32, to: u32) -> Vec<(f32, f32)> {
        let mut parts: Vec<(f32, f32)> = Vec::new();
        for cell in self.cells.iter().filter(|c| c.from < to && c.to > from) {
            match parts.last_mut() {
                Some((_, end)) if (*end - cell.x).abs() < 0.5 => *end = cell.x + cell.w,
                _ => parts.push((cell.x, cell.x + cell.w)),
            }
        }
        parts
    }

    /// The same for many places at once, which don't overlap and go from the first to the last: which one it is, and from where to where.
    /// One by one, a line with a thousand of them would be gone through a thousand times.
    pub fn each_part(&self, places: &[(u32, u32)]) -> Vec<(usize, f32, f32)> {
        let mut parts: Vec<(usize, f32, f32)> = Vec::new();
        for cell in &self.cells {
            let n = places.partition_point(|(_, to)| *to <= cell.from);
            if places.get(n).is_none_or(|(from, _)| *from >= cell.to) {
                continue;
            }
            match parts.last_mut() {
                Some((of, _, end)) if *of == n && (*end - cell.x).abs() < 0.5 => {
                    *end = cell.x + cell.w
                }
                _ => parts.push((n, cell.x, cell.x + cell.w)),
            }
        }
        parts
    }
}

/// How large a font's letters are, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// All letters of it are this wide.
    pub advance: f32,
    pub ascent: f32,
    pub descent: f32,
    pub underline: f32,
}

/// The picture of a letter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// From the letter's own place on the baseline to the left edge, and up to the top one.
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub ink: Ink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ink {
    /// How much of each pixel the letter covers. Its colour is the text's.
    Coverage(Vec<u8>),
    /// RGBA, such as an emoji's.
    Own(Vec<u8>),
}

/// A font for texts, with the PC's others for the letters that it lacks.
pub struct TextFont {
    fonts: FontSystem,
    swash: SwashCache,
    family: String,
    regular: fontdb::ID,
    /// The font that the rest of Blaze's window has, for a page of words: its name and its regular letters.
    reading: String,
    reads: fontdb::ID,
}

impl TextFont {
    /// The font called `family`, or the system's own if that's empty or isn't here. `None`: this PC has none at all.
    ///
    /// Looks at files, and with a name at every font there is. Not for the thread of a window.
    pub fn open(family: &str) -> Option<Self> {
        let mut all = None;
        let mut find = |name: &str| {
            let all = all.get_or_insert_with(|| {
                let mut all = Database::new();
                all.load_system_fonts();
                all
            });
            Self::named(all, name)
        };
        if let Some(font) = Some(family).filter(|f| !f.is_empty()).and_then(&mut find) {
            return Some(font);
        }
        // Linux has names for it, and Windows has files.
        let names = blaze_fonts::monospace_names();
        let wanted = names.iter().find_map(|name| find(name));
        wanted.or_else(|| Self::of(blaze_fonts::monospace().iter().map(source).collect()))
    }

    fn named(all: &Database, family: &str) -> Option<Self> {
        let own = |f: &&fontdb::FaceInfo| is_called(f, family);
        let mut files: Vec<Source> = Vec::new();
        for face in all.faces().filter(own) {
            let same = |a: &Source| match (a, &face.source) {
                (Source::File(a), Source::File(b) | Source::SharedFile(b, _)) => a == b,
                _ => false,
            };
            if !files.iter().any(same) {
                files.push(match &face.source {
                    Source::SharedFile(path, _) => Source::File(path.clone()),
                    other => other.clone(),
                });
            }
        }
        Self::with(files, Some(family))
    }

    fn of(files: Vec<Source>) -> Option<Self> {
        Self::with(files, None)
    }

    fn with(files: Vec<Source>, family: Option<&str>) -> Option<Self> {
        let mut db = Database::new();
        let mut own = Vec::new();
        for file in files.into_iter().filter_map(in_memory) {
            own.extend(db.load_font_source(file));
        }
        // A collection can hold other families as well.
        let is = |id: &fontdb::ID| {
            let Some(face) = db.face(*id) else {
                return false;
            };
            family.is_none_or(|f| is_called(face, f))
        };
        own.retain(is);
        let plain = |id: &&fontdb::ID| {
            db.face(**id)
                .is_some_and(|f| f.style == Style::Normal && f.weight <= Weight::MEDIUM)
        };
        let regular = *own.iter().find(plain).or(own.first())?;
        let called = &db.face(regular)?.families;
        let same = |f: &str| {
            let mut names = called.iter().map(|(name, _)| name);
            names.find(|name| name.eq_ignore_ascii_case(f)).cloned()
        };
        // The way the font writes it: a name in the desktop's settings can have other capitals.
        let family = match family {
            Some(family) => same(family)?,
            None => called.first()?.0.clone(),
        };
        let mut reads = None;
        for face in blaze_fonts::interface() {
            let ids = db.load_font_source(source(face));
            reads = reads.or(ids.first().copied());
        }
        for face in (blaze_fonts::fallbacks().iter()).chain(blaze_fonts::emoji()) {
            db.load_font_source(source(face));
        }
        let name_of = |id| Some(db.face(id)?.families.first()?.0.clone());
        let (reading, reads) = reads
            .and_then(|id| Some((name_of(id)?, id)))
            .unwrap_or((family.clone(), regular));
        db.set_monospace_family(&family);
        let mut font = TextFont {
            fonts: FontSystem::new_with_locale_and_db("en-US".into(), db),
            swash: SwashCache::new(),
            family,
            regular,
            reading,
            reads,
        };
        // A file that isn't a font after all.
        font.fonts.get_font(regular, Weight::NORMAL)?;
        // All its styles are made ready here as well, rather than with the first bold word on the screen.
        for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let style = Styled {
                from: 0,
                to: 1,
                bold,
                italic,
            };
            font.line("a", &[style], 16.0, true);
        }
        Some(font)
    }

    /// The same as [`Self::open`], with the bold and slanted letters that a page of words needs.
    pub fn open_for_pages(family: &str) -> Option<Self> {
        let mut font = Self::open(family)?;
        for face in blaze_fonts::interface_styles() {
            font.fonts.db_mut().load_font_source(source(face));
        }
        // They're made ready here, too.
        let all = [(400, false), (600, false), (700, false), (400, true)];
        for (weight, italic) in all {
            let kind = Kind {
                from: 0,
                to: 1,
                weight,
                italic,
                even: false,
                px: 16.0,
            };
            let of = Manner {
                weight: 400,
                even: false,
                px: 16.0,
                line: 24.0,
                width: 100.0,
                side: Side::Begin,
                ligatures: true,
            };
            font.flow("a", &[kind], &[], of);
        }
        Some(font)
    }

    /// One that isn't a file.
    pub fn from_bytes(font: &'static [u8]) -> Option<Self> {
        Self::of(vec![Source::Binary(Arc::new(font))])
    }

    /// What the font calls itself.
    pub fn family(&self) -> &str {
        &self.family
    }

    pub fn sizes(&mut self, px: f32) -> Sizes {
        self.sizes_of(true, px)
    }

    /// `even`: of the font for code, and not of the one for words.
    pub fn sizes_of(&mut self, even: bool, px: f32) -> Sizes {
        let id = if even { self.regular } else { self.reads };
        let Some(font) = self.fonts.get_font(id, Weight::NORMAL) else {
            return Sizes {
                advance: px * 0.6,
                ascent: px * 0.8,
                descent: px * 0.2,
                underline: (px / 14.0).max(1.0),
            };
        };
        let font = font.as_swash();
        let all = font.metrics(&[]).scale(px);
        let zero = font.charmap().map('0');
        Sizes {
            advance: font.glyph_metrics(&[]).scale(px).advance_width(zero),
            ascent: all.ascent,
            descent: all.descent,
            underline: all.stroke_size.max(1.0),
        }
    }

    /// Place the letters of `text`, at `px` pixels to the em. Without `ligatures` a font draws each sign by itself.
    pub fn line(&mut self, text: &str, styles: &[Styled], px: f32, ligatures: bool) -> Line {
        if text.is_empty() {
            return Line::default();
        }
        let family = self.family.clone();
        let mut plain = Attrs::new().family(Family::Name(&family));
        if !ligatures {
            plain = plain.font_features(signs_apart());
        }
        let mut attrs = all_of(text, &plain);
        for s in styles.iter().filter(|s| s.from < s.to) {
            let mut own = plain.clone();
            if s.bold {
                own = own.weight(Weight::BOLD);
            }
            if s.italic {
                own = own.style(Style::Italic);
            }
            attrs.add_span(s.from as usize..s.to as usize, &own);
        }
        let shown = in_one_piece(text);
        let shaped = ShapeLine::new(&mut self.fonts, &shown, &attrs, Shaping::Advanced, 4);
        let laid = shaped.layout(px, None, Wrap::None, None, None, Hinting::Disabled);
        let mut line = Line {
            bytes: text.len() as u32,
            ..Line::default()
        };
        for laid in &laid {
            let begin = line.width;
            line.glyphs
                .extend(laid.glyphs.iter().map(|g| place(g, begin)));
            cells(text, &laid.glyphs, begin, &mut line.cells);
            line.width += laid.w;
        }
        line
    }

    /// `None`: there's nothing to see, as of a space.
    pub fn picture(&mut self, key: GlyphKey) -> Option<Picture> {
        let image = self.swash.get_image_uncached(&mut self.fonts, key)?;
        let (width, height) = (
            image.placement.width as usize,
            image.placement.height as usize,
        );
        let ink = match image.content {
            SwashContent::Mask if image.data.len() == width * height => Ink::Coverage(image.data),
            SwashContent::Color if image.data.len() == width * height * 4 => Ink::Own(image.data),
            _ => return None,
        };
        (width > 0 && height > 0).then_some(Picture {
            left: image.placement.left,
            top: image.placement.top,
            width,
            height,
            ink,
        })
    }
}

/// Without ligatures. Most fonts for code join their signs by `calt`.
fn signs_apart() -> FontFeatures {
    let mut off = FontFeatures::new();
    off.disable(FeatureTag::STANDARD_LIGATURES)
        .disable(FeatureTag::CONTEXTUAL_LIGATURES)
        .disable(FeatureTag::CONTEXTUAL_ALTERNATES);
    off
}

/// Where a letter goes in a line that begins at `begin`.
fn place(glyph: &cosmic_text::LayoutGlyph, begin: f32) -> Glyph {
    let mut at = glyph.physical((begin, 0.0), 1.0);
    // Large letters don't need four pictures for the places between two pixels.
    if glyph.font_size > 48.0 {
        at.x = (begin + glyph.x + glyph.font_size * glyph.x_offset).round() as i32;
        at.cache_key.x_bin = cosmic_text::SubpixelBin::Zero;
    }
    Glyph {
        key: at.cache_key,
        x: at.x,
        y: at.y,
        at: glyph.start as u32,
    }
}

/// The word that has this letter, or the space or sign that it is, as bytes of the text.
pub fn word_at(text: &str, at: usize) -> (usize, usize) {
    let mut last = (0, 0);
    for (from, word) in text.split_word_bound_indices() {
        last = (from, from + word.len());
        if at < last.1 {
            break;
        }
    }
    last
}

fn source(face: &blaze_fonts::Face) -> Source {
    Source::Binary(Arc::new(face.data))
}

fn is_called(face: &fontdb::FaceInfo, family: &str) -> bool {
    let mut names = face.families.iter().map(|(name, _)| name);
    names.any(|name| name.eq_ignore_ascii_case(family))
}

/// More than fonts for texts need, apart from a few with all of China's letters.
const MAX_READ: u64 = 64 << 20;

fn is_small(source: &Source) -> bool {
    match source {
        Source::File(path) | Source::SharedFile(path, _) => {
            std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_READ)
        }
        Source::Binary(data) => (**data).as_ref().len() as u64 <= MAX_READ,
    }
}

/// The bytes of a font's own file. `None` for one that's too large or can't be read: as a file, its first bold word would have the window's
/// thread read it from the drive.
fn in_memory(source: Source) -> Option<Source> {
    if !is_small(&source) {
        return None;
    }
    let bytes = match source {
        Source::File(path) | Source::SharedFile(path, _) => std::fs::read(path).ok()?,
        Source::Binary(data) => (*data).as_ref().to_vec(),
    };
    Some(Source::Binary(Arc::new(bytes)))
}

/// The engine stops the program when a text has paragraphs that run in two directions. A line of a file is one, so what would begin
/// another becomes something else of the same length. The places in the text stay the same.
fn in_one_piece(text: &str) -> std::borrow::Cow<'_, str> {
    let begins = |c: char| matches!(c, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}');
    if !text.contains(begins) {
        return text.into();
    }
    let other = |c: char| match c {
        '\u{85}' => '\u{A0}',
        '\u{2029}' => '\u{FFFD}',
        c if begins(c) => ' ',
        c => c,
    };
    text.chars().map(other).collect()
}

/// The room of each letter. A ligature is one picture for two or more of them, and each gets its part.
fn cells(text: &str, glyphs: &[cosmic_text::LayoutGlyph], begin: f32, cells: &mut Vec<Cell>) {
    let first = cells.len();
    for same in glyphs.chunk_by(|a, b| (a.start, a.end) == (b.start, b.end)) {
        let (from, to) = (same[0].start, same[0].end);
        let x = same.iter().map(|g| g.x).fold(f32::INFINITY, f32::min) + begin;
        let end = same
            .iter()
            .map(|g| g.x + g.w)
            .fold(f32::NEG_INFINITY, f32::max)
            + begin;
        let rtl = same[0].level.is_rtl();
        let letters: Vec<&str> = text
            .get(from..to)
            .map(|t| t.graphemes(true).collect())
            .unwrap_or_default();
        let w = (end - x) / letters.len().max(1) as f32;
        let mut at = from as u32;
        for (n, letter) in letters.iter().enumerate() {
            let place = if rtl { letters.len() - 1 - n } else { n };
            cells.push(Cell {
                from: at,
                to: at + letter.len() as u32,
                x: x + place as f32 * w,
                w,
                rtl,
            });
            at += letter.len() as u32;
        }
    }
    cells[first..].sort_by(|a, b| a.x.total_cmp(&b.x));
}

/// The installed fonts whose letters are all equally wide, by name. Looks at every font, so not on the thread of a window.
pub fn even_families() -> Vec<String> {
    let mut db = Database::new();
    db.load_system_fonts();
    let mut families: HashMap<String, bool> = HashMap::new();
    for face in db.faces() {
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        if name.starts_with(['.', '@']) || families.get(name) == Some(&true) {
            continue;
        }
        // One that's too large to be opened isn't offered either.
        let even = is_small(&face.source) && db.with_face_data(face.id, is_even).unwrap_or(false);
        families.insert(name.clone(), even);
    }
    let even = families.into_iter().filter(|(_, even)| *even);
    let mut names: Vec<String> = even.map(|(name, _)| name).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Not every font says so about itself. A narrow letter and a wide one, with a sign, tell.
fn is_even(data: &[u8], index: u32) -> bool {
    use ab_glyph::Font;
    let Ok(font) = ab_glyph::FontRef::try_from_slice_and_index(data, index) else {
        return false;
    };
    let widths = ['i', 'W', 'm', '.', '0'].map(|c| {
        let id = font.glyph_id(c);
        (id.0 != 0).then(|| font.h_advance_unscaled(id))
    });
    let first = widths[0].unwrap_or(0.0);
    first > 0.0
        && widths
            .iter()
            .all(|w| w.is_some_and(|w| (w - first).abs() < 0.5))
}

#[cfg(test)]
#[path = "text_lines_tests.rs"]
mod tests;
