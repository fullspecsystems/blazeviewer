//! A page and its content (ISO 32000-1 §8–9): the graphics state, text showing, form XObjects and
//! paths, interpreted once into letters, ruling lines and an image count.

use std::collections::HashMap;
use std::sync::Arc;

use crate::document::{Document, Inherited};
use crate::font::{Font, Glyph};
use crate::geometry::{Matrix, Point, Rect};
use crate::layout::{self, Line, Word};
use crate::lexer::{Lexer, Token};
use crate::marks::{Colour, ColourSpace, Image, ImageEncoding, ImageMark, Mark, Paint, PathMark, PathSegment};
use crate::object::{Dictionary, Object};

/// Form XObjects nested deeper than this are a loop.
const MAX_FORM_DEPTH: usize = 12;
/// What a letter costs the meter beyond its text (Blaze patch).
const LETTER_COST: u64 = 160;
/// Saved graphics states kept: ISO 32000-1 Annex C's limit is 28; more is hostile (Blaze patch).
const MAX_SAVED_STATES: usize = 256;
/// Operands kept for one operator: a real one takes at most a few, and an array counts as one
/// (Blaze patch).
const MAX_OPERANDS: usize = 1024;
/// What loading a font costs the meter: its tables for 256 codes (Blaze patch).
const FONT_COST: u64 = 16 << 10;
/// A page with more marks than this is a picture traced in vectors, not a table.
const MAX_RULES: usize = 4000;

/// Which way a letter runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// Left to right.
    Horizontal,
    /// Upside down, right to left.
    Rotate180,
    /// Top to bottom.
    Rotate90,
    /// Bottom to top.
    Rotate270,
    /// Any other angle.
    Other,
}

/// One glyph as drawn, in page user space (points, origin bottom left).
#[derive(Debug, Clone)]
pub struct Letter {
    /// The Unicode text of the glyph (usually one character, a ligature may give several).
    pub text: String,
    /// Where the glyph's baseline starts.
    pub start: Point,
    /// Where its baseline ends, one advance width on.
    pub end: Point,
    /// The advance width in user space.
    pub width: f64,
    /// The glyph's box, axis-aligned.
    pub bbox: Rect,
    /// The font size set by `Tf`.
    pub font_size: f64,
    /// The size the glyph is actually drawn at, after every scaling.
    pub point_size: f64,
    /// Which way the text runs.
    pub orientation: Orientation,
    /// The font's base name.
    pub font_name: Arc<str>,
    /// Position in the content stream, from zero.
    pub sequence: usize,
}

/// Bounds on reading one page with [`Page::content_limited`] (Blaze patch). Each counts down as the
/// page is read, so the caller sees what is left. A hostile page, such as forms that each draw the
/// next many times, can't take more work or memory than this, and `cancel` stops it from another
/// thread.
#[derive(Debug, Clone, Default)]
pub struct Limits {
    /// Content-stream operators run, across the page and every form it draws.
    pub operators: u64,
    /// Letters produced.
    pub letters: u64,
    /// Bytes decoded from the page's content and its forms, each time a form is drawn.
    pub decoded_bytes: u64,
    /// Read as the page is interpreted. Set it to stop.
    pub cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Why [`Page::content_limited`] stopped before the end of the page (Blaze patch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A [`Limits`] count ran out.
    Budget,
    /// `Limits::cancel` was set.
    Cancelled,
}

/// A ruling line: a stroked or thin filled segment long enough to separate columns or rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
    /// The segment's bounding box.
    pub bbox: Rect,
}

impl Rule {
    /// Runs down the page.
    pub fn is_vertical(&self) -> bool {
        self.bbox.height() > self.bbox.width()
    }
}

/// Everything a page drew that text extraction cares about.
#[derive(Debug, Clone, Default)]
pub struct PageContent {
    /// Every glyph, in content-stream order.
    pub letters: Vec<Letter>,
    /// The bounding box of every painted subpath (see [`PageContent::rules`] for the filtered set).
    pub paths: Vec<Rect>,
    /// Images drawn on the page: (width, height) in samples.
    pub images: Vec<(u32, u32)>,
}

impl PageContent {
    /// Painted subpaths thin and long enough to be ruling lines.
    pub fn rules(&self, min_length: f64, max_thickness: f64) -> Vec<Rule> {
        self.paths
            .iter()
            .filter(|r| {
                let (w, h) = (r.width(), r.height());
                (w <= max_thickness && h >= min_length) || (h <= max_thickness && w >= min_length)
            })
            .take(MAX_RULES)
            .map(|bbox| Rule { bbox: *bbox })
            .collect()
    }

    /// Letters grouped into words by nearest neighbour (PdfPig's algorithm).
    pub fn words(&self) -> Vec<Word> {
        layout::words(&self.letters)
    }

    /// Words grouped into reading-order lines.
    pub fn lines(&self) -> Vec<Line> {
        layout::lines(self.words())
    }

    /// The page's text, one line per line.
    pub fn text(&self) -> String {
        self.lines().iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }
}

/// A page of a document.
pub struct Page<'d> {
    doc: &'d Document,
    /// One-based page number.
    pub number: usize,
    dict: Dictionary,
    inherited: Inherited,
}

impl std::fmt::Debug for Page<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page").field("number", &self.number).finish()
    }
}

impl<'d> Page<'d> {
    pub(crate) fn new(doc: &'d Document, number: usize, dict: Dictionary, inherited: Inherited) -> Self {
        Self { doc, number, dict, inherited }
    }

    /// The media box: the page's full extent.
    pub fn media_box(&self) -> Rect {
        let media = self.inherited.media_box.as_ref().map(|o| self.doc.resolve(o));
        rect_of(media.as_ref()).unwrap_or(Rect::new(0.0, 0.0, 612.0, 792.0))
    }

    /// The crop box, else the media box.
    pub fn crop_box(&self) -> Rect {
        // A crop box reaches no further than the media box (ISO 32000-1 §14.11.2) (Blaze patch).
        let media = self.media_box();
        let crop = self.inherited.crop_box.as_ref().map(|o| self.doc.resolve(o));
        rect_of(crop.as_ref())
            .map(|c| Rect::new(c.left.max(media.left), c.bottom.max(media.bottom), c.right.min(media.right), c.top.min(media.top)))
            .filter(|c| c.right > c.left && c.top > c.bottom)
            .unwrap_or(media)
    }

    /// The page's rotation in degrees, a multiple of 90.
    pub fn rotation(&self) -> i64 {
        self.inherited.rotate.rem_euclid(360)
    }

    /// The page's raw content stream, all parts joined.
    pub fn content_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self.doc.dict_get(&self.dict, b"Contents") {
            Object::Stream(s) => out = self.doc.decode_stream(&s),
            Object::Array(parts) => {
                for part in parts {
                    if let Object::Stream(s) = self.doc.resolve(&part) {
                        let decoded = self.doc.decode_stream(&s);
                        // Joining copies it again (Blaze patch).
                        if !crate::guard::charge(decoded.len() as u64 + 1, 1) {
                            return Vec::new();
                        }
                        out.extend_from_slice(&decoded);
                        out.push(b'\n');
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// Interprets the page.
    pub fn content(&self) -> PageContent {
        let resources =
            self.inherited.resources.as_ref().map(|r| self.doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let mut interpreter = Interpreter {
            doc: self.doc,
            out: PageContent::default(),
            fonts: HashMap::new(),
            sequence: 0,
            marks: None,
            budget: None,
            stopped: None,
            text_only: false,
            fonts_by_name: HashMap::new(),
            runs: 0,
        };
        let bytes = self.content_bytes();
        interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        interpreter.out
    }

    /// [`content`](Self::content) within `limits`, which count down to what is left (Blaze
    /// patch). Stops at the first count to run out, or when `limits.cancel` is set.
    pub fn content_limited(&self, limits: &mut Limits) -> std::result::Result<PageContent, Stop> {
        let resources =
            self.inherited.resources.as_ref().map(|r| self.doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let mut interpreter = Interpreter {
            doc: self.doc,
            out: PageContent::default(),
            fonts: HashMap::new(),
            sequence: 0,
            marks: None,
            budget: Some(limits.clone()),
            stopped: None,
            text_only: true,
            fonts_by_name: HashMap::new(),
            runs: 0,
        };
        let bytes = self.content_bytes();
        if interpreter.spend(0, 0, bytes.len() as u64) {
            interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        }
        if let Some(left) = interpreter.budget.take() {
            *limits = left;
        }
        match interpreter.stopped {
            Some(stop) => Err(stop),
            None => Ok(interpreter.out),
        }
    }

    /// Everything the page paints apart from text, in painting order: paths with their curves and
    /// colours, and images with their samples and where they sit. Enough to draw the page as a
    /// picture, for instance to read a scanned or outlined page with OCR. Clipping is not applied.
    pub fn marks(&self) -> Vec<Mark> {
        let resources =
            self.inherited.resources.as_ref().map(|r| self.doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let mut interpreter = Interpreter {
            doc: self.doc,
            out: PageContent::default(),
            fonts: HashMap::new(),
            sequence: 0,
            marks: Some(Vec::new()),
            budget: None,
            stopped: None,
            text_only: false,
            fonts_by_name: HashMap::new(),
            runs: 0,
        };
        let bytes = self.content_bytes();
        interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        interpreter.marks.unwrap_or_default()
    }
}

/// An operand for the next operator. Past [`MAX_OPERANDS`] the oldest go: an operator uses the
/// operands just before it (Blaze patch).
fn push_operand(operands: &mut Vec<Object>, o: Object) {
    if operands.len() >= MAX_OPERANDS {
        operands.drain(..MAX_OPERANDS / 2);
    }
    operands.push(o);
}

fn rect_of(object: Option<&Object>) -> Option<Rect> {
    let v: Vec<f64> = object?.as_array()?.iter().filter_map(Object::as_f64).filter(|v| v.is_finite()).collect();
    (v.len() == 4).then(|| Rect::new(v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])))
}

#[derive(Clone)]
struct TextState {
    char_spacing: f64,
    word_spacing: f64,
    horizontal_scale: f64,
    leading: f64,
    font: Option<Arc<Font>>,
    size: f64,
    rise: f64,
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    text: TextState,
    fill: Colour,
    stroke: Colour,
    line_width: f64,
}

struct Interpreter<'d> {
    /// Reading text only ([`Page::content_limited`]): paths, which only rules and marks use, aren't
    /// built (Blaze patch: an unfinished path's points grew without limit).
    text_only: bool,
    /// Fonts by the content stream they were named in and that name, looked up before the Font
    /// dictionary is resolved, which copies it (Blaze patch). Keyed by stream, not by the
    /// resources' address: a form's resources are a copy, and another's can reuse its address.
    fonts_by_name: HashMap<(usize, Vec<u8>), Arc<Font>>,
    /// Content streams run so far: the page's, and each form each time it is drawn.
    runs: usize,
    doc: &'d Document,
    out: PageContent,
    /// Fonts by their dictionary's identity, shared by every form on the page.
    /// Each with what loading it charged, given back when an inline font goes with its run.
    fonts: HashMap<FontKey, (Arc<Font>, u64)>,
    sequence: usize,
    /// Set when painting is being recorded ([`Page::marks`]); text extraction leaves it off.
    marks: Option<Vec<Mark>>,
    /// What [`Page::content_limited`] may still spend, and why it stopped (Blaze patch).
    budget: Option<Limits>,
    stopped: Option<Stop>,
}

#[derive(Hash, PartialEq, Eq)]
enum FontKey {
    Ref(crate::object::ObjectId),
    /// An inline font: its name and the content stream run that named it (Blaze patch: keyed by
    /// the resources' address before, which a later form's copy could reuse).
    Inline(Vec<u8>, usize),
}

/// The resource dictionaries one content stream names things from, resolved once for it (Blaze
/// patch: they were resolved, and so copied whole, for every `Do` and every new font name).
#[derive(Default)]
struct Named {
    xobjects: Option<Dictionary>,
    fonts: Option<Dictionary>,
}

impl Named {
    /// The dictionary, resolved on first use and kept for the stream, charged as memory: a form
    /// keeps its own while the forms it draws run.
    fn get<'a>(slot: &'a mut Option<Dictionary>, doc: &Document, resources: &Dictionary, key: &[u8]) -> &'a Dictionary {
        slot.get_or_insert_with(|| {
            let d = match doc.dict_get(resources, key) {
                Object::Dictionary(d) => d,
                Object::Stream(s) => s.dict,
                _ => Dictionary::default(),
            };
            if crate::guard::charge(d.weight(), 1) { d } else { Dictionary::default() }
        })
    }
}

impl Drop for Named {
    /// Its dictionaries go with the stream's run: what they held is given back, so a form drawn a
    /// thousand times isn't charged as a thousand copies kept.
    fn drop(&mut self) {
        let held = [&self.xobjects, &self.fonts].iter().filter_map(|d| d.as_ref()).map(Dictionary::weight).sum();
        crate::guard::refund(held);
    }
}

impl Interpreter<'_> {
    /// Charge the budget, if any; `false` once it has run out or been cancelled (Blaze patch).
    fn spend(&mut self, operators: u64, letters: u64, bytes: u64) -> bool {
        if self.stopped.is_some() {
            return false;
        }
        // The thread's meter, when there is one, bounds everything the page does (Blaze patch).
        if crate::guard::stopped() {
            self.stopped = Some(Stop::Budget);
            return false;
        }
        let Some(b) = self.budget.as_mut() else { return true };
        if b.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
            self.stopped = Some(Stop::Cancelled);
            return false;
        }
        if b.operators < operators || b.letters < letters || b.decoded_bytes < bytes {
            self.stopped = Some(Stop::Budget);
            return false;
        }
        b.operators -= operators;
        b.letters -= letters;
        b.decoded_bytes -= bytes;
        true
    }

    fn font(&mut self, resources: &Dictionary, name: &[u8], run: usize, named: &mut Named) -> Option<Arc<Font>> {
        let by_name = (run, name.to_vec());
        if let Some(f) = self.fonts_by_name.get(&by_name) {
            return Some(f.clone());
        }
        let fonts = Named::get(&mut named.fonts, self.doc, resources, b"Font");
        let font = self.load_font(fonts, name, run)?;
        if crate::guard::charge(64 + name.len() as u64, 0) {
            self.fonts_by_name.insert(by_name, font.clone());
        }
        Some(font)
    }

    fn load_font(&mut self, fonts: &Dictionary, name: &[u8], run: usize) -> Option<Arc<Font>> {
        let entry = fonts.get(name)?.clone();
        let key = match &entry {
            Object::Reference(id) => FontKey::Ref(*id),
            _ => FontKey::Inline(name.to_vec(), run),
        };
        if let Some((f, _)) = self.fonts.get(&key) {
            return Some(f.clone());
        }
        let before = crate::guard::held();
        if !crate::guard::charge(FONT_COST, 1) {
            return None;
        }
        let dict = self.doc.resolve(&entry);
        let font = Arc::new(Font::load(self.doc, dict.as_dict()?));
        let cost = crate::guard::held().saturating_sub(before);
        self.fonts.insert(key, (font.clone(), cost));
        Some(font)
    }

    fn run(&mut self, content: &[u8], resources: &Dictionary, base: Matrix, depth: usize) {
        self.runs += 1;
        let run = self.runs;
        let mut named = Named::default();
        self.run_content(content, resources, base, depth, run, &mut named);
        // Fonts this run named, and inline fonts made for it, go with it: a form drawn many
        // times kept a set per drawing (Blaze patch). Fonts by reference stay shared.
        // What each charged is given back as it goes.
        self.fonts_by_name.retain(|(r, name), _| {
            let keep = *r != run;
            if !keep {
                crate::guard::refund(64 + name.len() as u64);
            }
            keep
        });
        self.fonts.retain(|k, (_, cost)| {
            let keep = !matches!(k, FontKey::Inline(_, r) if *r == run);
            if !keep {
                crate::guard::refund(*cost);
            }
            keep
        });
    }

    fn run_content(&mut self, content: &[u8], resources: &Dictionary, base: Matrix, depth: usize, run: usize, named: &mut Named) {
        let mut state = State {
            ctm: base,
            text: TextState { char_spacing: 0.0, word_spacing: 0.0, horizontal_scale: 1.0, leading: 0.0, font: None, size: 0.0, rise: 0.0 },
            fill: Colour::BLACK,
            stroke: Colour::BLACK,
            line_width: 1.0,
        };
        let recording = self.marks.is_some();
        let mut segments: Vec<PathSegment> = Vec::new();
        let mut point = Point::new(0.0, 0.0);
        let mut stack: Vec<State> = Vec::new();
        let mut tm = Matrix::IDENTITY;
        let mut tlm = Matrix::IDENTITY;
        let mut operands: Vec<Object> = Vec::with_capacity(8);
        let mut subpaths: Vec<Vec<Point>> = Vec::new();
        let mut current: Vec<Point> = Vec::new();
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut lexer = Lexer::new(content);

        while let Some(token) = lexer.next_token() {
            let op: &[u8] = match token {
                Token::Keyword(k) => k,
                Token::ArrayStart => {
                    lexer.pos -= 1;
                    if let Some(o) = lexer.parse_object() {
                        push_operand(&mut operands, o);
                    }
                    continue;
                }
                Token::DictStart => {
                    lexer.pos -= 2;
                    if let Some(o) = lexer.parse_object() {
                        push_operand(&mut operands, o);
                    }
                    continue;
                }
                Token::Object(o) => {
                    push_operand(&mut operands, o);
                    continue;
                }
                Token::ArrayEnd | Token::DictEnd => continue,
            };
            if !self.spend(1, 0, 0) {
                return;
            }
            if self.text_only
                && matches!(
                    op,
                    b"m" | b"l"
                        | b"c"
                        | b"v"
                        | b"y"
                        | b"h"
                        | b"re"
                        | b"S"
                        | b"s"
                        | b"f"
                        | b"F"
                        | b"f*"
                        | b"B"
                        | b"B*"
                        | b"b"
                        | b"b*"
                        | b"n"
                )
            {
                operands.clear();
                continue;
            }
            let num = |i: usize| operands.get(i).and_then(Object::as_f64).unwrap_or(0.0);
            let n = operands.len();
            let last = |k: usize| if n >= k { n - k } else { usize::MAX };

            match op {
                b"q" => {
                    // Deeper than any real page saves: refuse it, rather than lose a save and have
                    // its `Q` restore the wrong state (Blaze patch).
                    if stack.len() >= MAX_SAVED_STATES {
                        self.stopped = Some(Stop::Budget);
                        return;
                    }
                    stack.push(state.clone());
                }
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        state = s;
                    }
                }
                b"cm" if n >= 6 => {
                    let i = last(6);
                    let m = Matrix([num(i), num(i + 1), num(i + 2), num(i + 3), num(i + 4), num(i + 5)]);
                    state.ctm = m.multiply(&state.ctm);
                }
                b"BT" => {
                    tm = Matrix::IDENTITY;
                    tlm = Matrix::IDENTITY;
                }
                b"ET" => {}
                b"Tc" if n >= 1 => state.text.char_spacing = num(last(1)),
                b"Tw" if n >= 1 => state.text.word_spacing = num(last(1)),
                b"Tz" if n >= 1 => state.text.horizontal_scale = num(last(1)) / 100.0,
                b"TL" if n >= 1 => state.text.leading = num(last(1)),
                b"Ts" if n >= 1 => state.text.rise = num(last(1)),
                b"Tf" if n >= 2 => {
                    let i = last(2);
                    if let Some(name) = operands[i].as_name() {
                        state.text.font = self.font(resources, name, run, named);
                    }
                    state.text.size = num(i + 1);
                }
                b"Td" if n >= 2 => {
                    let i = last(2);
                    tlm = Matrix::translate(num(i), num(i + 1)).multiply(&tlm);
                    tm = tlm;
                }
                b"TD" if n >= 2 => {
                    let i = last(2);
                    state.text.leading = -num(i + 1);
                    tlm = Matrix::translate(num(i), num(i + 1)).multiply(&tlm);
                    tm = tlm;
                }
                b"Tm" if n >= 6 => {
                    let i = last(6);
                    tlm = Matrix([num(i), num(i + 1), num(i + 2), num(i + 3), num(i + 4), num(i + 5)]);
                    tm = tlm;
                }
                b"T*" => {
                    tlm = Matrix::translate(0.0, -state.text.leading).multiply(&tlm);
                    tm = tlm;
                }
                b"Tj" if n >= 1 => {
                    if let Some(s) = operands[last(1)].as_string()
                        && crate::guard::charge(s.len() as u64, 1)
                    {
                        let s = s.to_vec();
                        self.show(&s, &state, &mut tm, &mut glyphs);
                    }
                }
                b"'" if n >= 1 => {
                    tlm = Matrix::translate(0.0, -state.text.leading).multiply(&tlm);
                    tm = tlm;
                    if let Some(s) = operands[last(1)].as_string()
                        && crate::guard::charge(s.len() as u64, 1)
                    {
                        let s = s.to_vec();
                        self.show(&s, &state, &mut tm, &mut glyphs);
                    }
                }
                b"\"" if n >= 3 => {
                    let i = last(3);
                    state.text.word_spacing = num(i);
                    state.text.char_spacing = num(i + 1);
                    tlm = Matrix::translate(0.0, -state.text.leading).multiply(&tlm);
                    tm = tlm;
                    if let Some(s) = operands[i + 2].as_string()
                        && crate::guard::charge(s.len() as u64, 1)
                    {
                        let s = s.to_vec();
                        self.show(&s, &state, &mut tm, &mut glyphs);
                    }
                }
                b"TJ" if n >= 1 => {
                    if let Some(items) = operands[last(1)].as_array()
                        && crate::guard::charge(items.iter().map(Object::weight).sum(), 1)
                    {
                        let items = items.to_vec();
                        for item in items {
                            match item {
                                Object::String(s) => self.show(&s, &state, &mut tm, &mut glyphs),
                                other => {
                                    if let Some(adjust) = other.as_f64() {
                                        let tx = -adjust / 1000.0 * state.text.size * state.text.horizontal_scale;
                                        tm = Matrix::translate(tx, 0.0).multiply(&tm);
                                    }
                                }
                            }
                        }
                    }
                }
                // Paths, in user space as they are built.
                b"m" if n >= 2 => {
                    if current.len() > 1 {
                        subpaths.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    point = state.ctm.apply(Point::new(num(last(2)), num(last(2) + 1)));
                    current.push(point);
                    if recording {
                        segments.push(PathSegment::MoveTo(point));
                    }
                }
                b"l" if n >= 2 => {
                    point = state.ctm.apply(Point::new(num(last(2)), num(last(2) + 1)));
                    current.push(point);
                    if recording {
                        segments.push(PathSegment::LineTo(point));
                    }
                }
                b"c" if n >= 6 => {
                    let i = last(6);
                    let p: Vec<Point> = (0..3).map(|k| state.ctm.apply(Point::new(num(i + 2 * k), num(i + 2 * k + 1)))).collect();
                    current.extend_from_slice(&p);
                    if recording {
                        segments.push(PathSegment::CurveTo(p[0], p[1], p[2]));
                    }
                    point = p[2];
                }
                b"v" | b"y" if n >= 4 => {
                    let i = last(4);
                    let a = state.ctm.apply(Point::new(num(i), num(i + 1)));
                    let b = state.ctm.apply(Point::new(num(i + 2), num(i + 3)));
                    current.push(a);
                    current.push(b);
                    if recording {
                        // `v`: the first control point is the current point; `y`: the second is the end.
                        segments.push(if op == b"v" { PathSegment::CurveTo(point, a, b) } else { PathSegment::CurveTo(a, b, b) });
                    }
                    point = b;
                }
                b"h" => {
                    if let Some(first) = current.first().copied() {
                        current.push(first);
                        point = first;
                    }
                    if recording {
                        segments.push(PathSegment::Close);
                    }
                }
                b"re" if n >= 4 => {
                    let i = last(4);
                    let (x, y, w, h) = (num(i), num(i + 1), num(i + 2), num(i + 3));
                    if current.len() > 1 {
                        subpaths.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    let corners: Vec<Point> = [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
                        .iter()
                        .map(|(a, b)| state.ctm.apply(Point::new(*a, *b)))
                        .collect();
                    if recording {
                        segments.push(PathSegment::MoveTo(corners[0]));
                        segments.extend(corners[1..4].iter().map(|p| PathSegment::LineTo(*p)));
                        segments.push(PathSegment::Close);
                    }
                    point = corners[0];
                    subpaths.push(corners);
                }
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" => {
                    if current.len() > 1 {
                        subpaths.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    if let Some(marks) = self.marks.as_mut() {
                        if matches!(op, b"s" | b"b" | b"b*") {
                            segments.push(PathSegment::Close);
                        }
                        let paint = match op {
                            b"S" | b"s" => Paint::Stroke,
                            b"f" | b"F" => Paint::Fill { even_odd: false },
                            b"f*" => Paint::Fill { even_odd: true },
                            b"B" | b"b" => Paint::FillStroke { even_odd: false },
                            _ => Paint::FillStroke { even_odd: true },
                        };
                        let [a, b, c, d, _, _] = state.ctm.0;
                        let scale = (a * d - b * c).abs().sqrt();
                        marks.push(Mark::Path(PathMark {
                            segments: std::mem::take(&mut segments),
                            paint,
                            fill: state.fill,
                            stroke: state.stroke,
                            line_width: state.line_width * scale,
                        }));
                    }
                    for path in subpaths.drain(..) {
                        if self.out.paths.len() < MAX_RULES * 4
                            && let Some(r) = Rect::bounding(&path)
                        {
                            self.out.paths.push(r);
                        }
                    }
                }
                b"n" => {
                    current.clear();
                    subpaths.clear();
                    segments.clear();
                }
                // Colours and line width, only needed when painting is recorded.
                b"w" if n >= 1 => state.line_width = num(last(1)),
                b"g" | b"rg" | b"k" | b"sc" | b"scn" if recording => state.fill = colour_operands(&operands),
                b"G" | b"RG" | b"K" | b"SC" | b"SCN" if recording => state.stroke = colour_operands(&operands),
                b"cs" => state.fill = Colour::BLACK,
                b"CS" => state.stroke = Colour::BLACK,
                b"Do" if n >= 1 => {
                    if let Some(name) = operands[last(1)].as_name() {
                        let name = name.to_vec();
                        let xobjects = Named::get(&mut named.xobjects, self.doc, resources, b"XObject");
                        self.draw_xobject(xobjects, resources, &name, &state, depth);
                    }
                }
                b"BI" => {
                    // Inline image: the dictionary is small; the data is binary, up to EI.
                    let mut dict = Dictionary::default();
                    let mut key: Option<Vec<u8>> = None;
                    while let Some(t) = lexer.next_token() {
                        let value = match t {
                            Token::Keyword(b"ID") => break,
                            Token::Object(Object::Name(n)) if key.is_none() => {
                                key = Some(n.as_bytes().to_vec());
                                continue;
                            }
                            Token::Object(v) => Some(v),
                            Token::ArrayStart | Token::DictStart => {
                                lexer.pos -= if matches!(t, Token::ArrayStart) { 1 } else { 2 };
                                lexer.parse_object()
                            }
                            _ => None,
                        };
                        if let (Some(k), Some(v)) = (key.take(), value)
                            && dict.0.len() < 64
                            && crate::guard::charge(64 + v.weight(), 1)
                        {
                            dict.set(inline_key(&k), v);
                        }
                    }
                    let start = (lexer.pos + 1).min(lexer.data.len());
                    skip_inline_image(&mut lexer);
                    let end = lexer.pos.saturating_sub(3).max(start);
                    let width = dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0).max(0) as u32;
                    let height = dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0).max(0) as u32;
                    if crate::guard::charge(16, 1) {
                        self.out.images.push((width, height));
                    }
                    if recording {
                        let raw = lexer.data[start..end].to_vec();
                        let data = crate::filters::decode(&raw, &dict, &|o| self.doc.resolve(o));
                        let image = self.image(&dict, data, resources, &state);
                        if let Some(marks) = self.marks.as_mut() {
                            marks.push(Mark::Image(ImageMark { matrix: state.ctm, image }));
                        }
                    }
                }
                _ => {}
            }
            operands.clear();
        }
    }

    fn show(&mut self, bytes: &[u8], state: &State, tm: &mut Matrix, glyphs: &mut Vec<Glyph>) {
        let Some(font) = state.text.font.clone() else { return };
        let text = &state.text;
        glyphs.clear();
        // Every code is at least a byte, so a string longer than the letters left can't all be
        // shown: decode only what could be, rather than glyphs for all of it first (Blaze patch).
        let room = self.budget.as_ref().map_or(usize::MAX, |b| usize::try_from(b.letters).unwrap_or(usize::MAX));
        let bytes = &bytes[..bytes.len().min(room.saturating_add(1).saturating_mul(4))];
        font.decode(bytes, glyphs);
        for glyph in glyphs.iter() {
            let trm = Matrix([text.size * text.horizontal_scale, 0.0, 0.0, text.size, 0.0, text.rise]).multiply(tm).multiply(&state.ctm);
            let start = trm.apply(Point::new(0.0, 0.0));
            let end = trm.apply(Point::new(glyph.advance, 0.0));
            let corners = [
                trm.apply(Point::new(glyph.bbox[0], glyph.bbox[1])),
                trm.apply(Point::new(glyph.bbox[2], glyph.bbox[1])),
                trm.apply(Point::new(glyph.bbox[2], glyph.bbox[3])),
                trm.apply(Point::new(glyph.bbox[0], glyph.bbox[3])),
            ];
            let bbox = Rect::bounding(&corners).unwrap_or(Rect::new(start.x, start.y, end.x, end.y));
            let scale = tm.multiply(&state.ctm);
            let point_size = (text.size * scale.vertical_scale() * 100.0).round() / 100.0;
            let orientation = orientation(start, end, &trm);

            if !self.spend(0, 1, 0) || !crate::guard::charge(LETTER_COST + glyph.text.len() as u64, 1) {
                self.stopped.get_or_insert(Stop::Budget);
                return;
            }
            self.out.letters.push(Letter {
                text: glyph.text.clone(),
                start,
                end,
                width: start.distance(end),
                bbox,
                font_size: text.size,
                point_size,
                orientation,
                font_name: font.name.clone(),
                sequence: self.sequence,
            });
            self.sequence += 1;

            let spacing = if glyph.length == 1 && glyph.code == 32 { text.word_spacing } else { 0.0 };
            let tx = (glyph.advance * text.size + text.char_spacing + spacing) * text.horizontal_scale;
            *tm = Matrix::translate(tx, 0.0).multiply(tm);
        }
    }

    fn draw_xobject(&mut self, xobjects: &Dictionary, resources: &Dictionary, name: &[u8], state: &State, depth: usize) {
        let Some(entry) = xobjects.get(name).cloned() else { return };
        let Object::Stream(stream) = self.doc.resolve(&entry) else { return };
        match stream.dict.name(b"Subtype") {
            Some(b"Image") => {
                let w = self.doc.dict_get(&stream.dict, b"Width").as_i64().unwrap_or(0).max(0) as u32;
                let h = self.doc.dict_get(&stream.dict, b"Height").as_i64().unwrap_or(0).max(0) as u32;
                self.out.images.push((w, h));
                if self.marks.is_some() {
                    let data = self.doc.decode_stream(&stream);
                    let image = self.image(&stream.dict, data, resources, state);
                    if let Some(marks) = self.marks.as_mut() {
                        marks.push(Mark::Image(ImageMark { matrix: state.ctm, image }));
                    }
                }
            }
            // Deeper than any real page nests forms: refused, rather than its text left out (Blaze
            // patch).
            Some(b"Form") if depth >= MAX_FORM_DEPTH => self.stopped = Some(Stop::Budget),
            Some(b"Form") => {
                let matrix = match self.doc.dict_get(&stream.dict, b"Matrix") {
                    Object::Array(m) if m.len() == 6 => {
                        let v: Vec<f64> = m.iter().map(|o| o.as_f64().unwrap_or(0.0)).collect();
                        Matrix([v[0], v[1], v[2], v[3], v[4], v[5]])
                    }
                    _ => Matrix::IDENTITY,
                };
                // A form with no resources of its own uses its parent's, borrowed (Blaze patch: they
                // were copied for each level); its own are kept while it runs, charged.
                let own = match self.doc.dict_get(&stream.dict, b"Resources") {
                    Object::Dictionary(d) if crate::guard::charge(d.weight(), 1) => Some(d),
                    _ => None,
                };
                let form_resources = own.as_ref().unwrap_or(resources);
                // The form's data is held while the forms it draws run, and given back after.
                let raw = stream.raw.len() as u64;
                if !crate::guard::charge(raw, 1) {
                    return;
                }
                let content = self.doc.decode_stream(&stream);
                if self.spend(0, 0, content.len() as u64) {
                    self.run(&content, form_resources, matrix.multiply(&state.ctm), depth + 1);
                }
                crate::guard::refund(raw + own.as_ref().map_or(0, Dictionary::weight));
            }
            _ => {}
        }
    }
}

impl Interpreter<'_> {
    /// An image's description, its samples already through every general filter.
    fn image(&self, dict: &Dictionary, data: Vec<u8>, resources: &Dictionary, state: &State) -> Image {
        let get = |key: &[u8]| self.doc.dict_get(dict, key);
        let is_mask = get(b"ImageMask").as_bool().unwrap_or(false);
        let filters: Vec<Vec<u8>> = match get(b"Filter") {
            Object::Name(n) => vec![n.as_bytes().to_vec()],
            Object::Array(a) => a.iter().filter_map(|o| self.doc.resolve(o).as_name().map(<[u8]>::to_vec)).collect(),
            _ => Vec::new(),
        };
        let codec_index = filters
            .iter()
            .position(|f| matches!(f.as_slice(), b"DCTDecode" | b"DCT" | b"JPXDecode" | b"CCITTFaxDecode" | b"CCF" | b"JBIG2Decode"));
        let encoding = match codec_index.map(|i| filters[i].as_slice()) {
            Some(b"DCTDecode" | b"DCT") => ImageEncoding::Jpeg,
            Some(b"JPXDecode") => ImageEncoding::Jpeg2000,
            Some(b"CCITTFaxDecode" | b"CCF") => ImageEncoding::Ccitt,
            Some(b"JBIG2Decode") => ImageEncoding::Jbig2,
            _ => ImageEncoding::Raw,
        };
        let decode_parms = codec_index.and_then(|i| match get(b"DecodeParms") {
            Object::Dictionary(d) => Some(d),
            Object::Array(a) => a.get(i).and_then(|o| self.doc.resolve(o).as_dict().cloned()),
            _ => None,
        });
        let decode = get(b"Decode").as_array().map(|a| a.iter().filter_map(Object::as_f64).collect());
        let colour_space = if is_mask { ColourSpace::Grey } else { self.colour_space(&get(b"ColorSpace"), resources, 0) };
        Image {
            width: get(b"Width").as_i64().unwrap_or(0).max(0) as u32,
            height: get(b"Height").as_i64().unwrap_or(0).max(0) as u32,
            bits_per_component: if is_mask { 1 } else { get(b"BitsPerComponent").as_i64().unwrap_or(8).clamp(1, 16) as u32 },
            colour_space,
            is_mask,
            mask_colour: state.fill,
            decode,
            encoding,
            decode_parms,
            data,
        }
    }

    fn colour_space(&self, object: &Object, resources: &Dictionary, depth: usize) -> ColourSpace {
        if depth > 4 {
            return ColourSpace::Other(1);
        }
        match self.doc.resolve(object) {
            Object::Name(name) => match name.as_bytes() {
                b"DeviceGray" | b"G" | b"CalGray" => ColourSpace::Grey,
                b"DeviceRGB" | b"RGB" | b"CalRGB" => ColourSpace::Rgb,
                b"DeviceCMYK" | b"CMYK" => ColourSpace::Cmyk,
                other => match self.doc.dict_get(resources, b"ColorSpace").as_dict().and_then(|d| d.get(other)) {
                    Some(named) => self.colour_space(&named.clone(), resources, depth + 1),
                    None => ColourSpace::Other(1),
                },
            },
            Object::Array(items) => {
                let family = items.first().and_then(Object::as_name).unwrap_or_default();
                match family {
                    b"ICCBased" => {
                        let n = items.get(1).map(|o| self.doc.resolve(o)).and_then(|o| o.as_stream().map(|s| s.dict.clone()));
                        match n.and_then(|d| self.doc.dict_get(&d, b"N").as_i64()) {
                            Some(1) => ColourSpace::Grey,
                            Some(4) => ColourSpace::Cmyk,
                            _ => ColourSpace::Rgb,
                        }
                    }
                    b"CalGray" => ColourSpace::Grey,
                    b"CalRGB" => ColourSpace::Rgb,
                    b"Indexed" | b"I" if items.len() >= 4 => {
                        let base = self.colour_space(&items[1], resources, depth + 1);
                        let lookup = match self.doc.resolve(&items[3]) {
                            Object::String(s) => s,
                            Object::Stream(s) => self.doc.decode_stream(&s),
                            _ => Vec::new(),
                        };
                        let k = base.components().max(1);
                        let palette = lookup
                            .chunks_exact(k)
                            .map(|c| Colour::from_components(&c.iter().map(|v| f32::from(*v) / 255.0).collect::<Vec<_>>()))
                            .collect();
                        ColourSpace::Indexed(palette)
                    }
                    b"DeviceN" => ColourSpace::Other(items.get(1).and_then(Object::as_array).map_or(1, <[Object]>::len)),
                    b"Lab" => ColourSpace::Other(3),
                    _ => ColourSpace::Other(1),
                }
            }
            _ => ColourSpace::Grey,
        }
    }
}

/// A colour from `g`, `rg`, `k` or `sc`'s numbers (a pattern name, if any, is ignored).
fn colour_operands(operands: &[Object]) -> Colour {
    let values: Vec<f32> = operands.iter().filter_map(Object::as_f64).map(|v| v as f32).collect();
    Colour::from_components(&values)
}

/// An inline image's abbreviated key, spelled out (§8.9.7).
fn inline_key(key: &[u8]) -> &[u8] {
    match key {
        b"BPC" => b"BitsPerComponent",
        b"CS" => b"ColorSpace",
        b"D" => b"Decode",
        b"DP" => b"DecodeParms",
        b"F" => b"Filter",
        b"H" => b"Height",
        b"IM" => b"ImageMask",
        b"I" => b"Interpolate",
        b"W" => b"Width",
        other => other,
    }
}

fn orientation(start: Point, end: Point, trm: &Matrix) -> Orientation {
    const EPSILON: f64 = 10e-5;
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    if dy.abs() < EPSILON {
        if dx.abs() < EPSILON {
            return rotation_orientation(trm);
        }
        return if dx < 0.0 { Orientation::Rotate180 } else { Orientation::Horizontal };
    }
    if dx.abs() < EPSILON {
        return if start.y > end.y { Orientation::Rotate90 } else { Orientation::Rotate270 };
    }
    Orientation::Other
}

/// A zero-width glyph runs nowhere; its orientation is the matrix's.
fn rotation_orientation(trm: &Matrix) -> Orientation {
    let angle = trm.0[1].atan2(trm.0[0]).to_degrees();
    match angle.round() as i64 {
        0 => Orientation::Horizontal,
        -90 => Orientation::Rotate90,
        180 | -180 => Orientation::Rotate180,
        90 => Orientation::Rotate270,
        _ => Orientation::Other,
    }
}

fn skip_inline_image(lexer: &mut Lexer) {
    // One whitespace byte after ID, then data until whitespace + "EI" + delimiter.
    lexer.pos += 1;
    let data = lexer.data;
    while lexer.pos + 2 < data.len() {
        if crate::lexer::is_whitespace(data[lexer.pos])
            && &data[lexer.pos + 1..lexer.pos + 3] == b"EI"
            && data.get(lexer.pos + 3).is_none_or(|b| !crate::lexer::is_regular(*b))
        {
            lexer.pos += 3;
            return;
        }
        lexer.pos += 1;
    }
    lexer.pos = data.len();
}
