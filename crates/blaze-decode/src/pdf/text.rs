//! A PDF page's own text and where each character sits, for selecting it (task #182).
//!
//! Windows and Linux read it with pdftext (`vendor/pdftext`, patched with a per-page budget), on a worker,
//! for the displayed page only. The Mac builds the same layer from PDFKit in its host. The layer
//! is plain data: the text, and one normalized box per character with the page's crop box and
//! `/Rotate` applied, so a shell's page placement maps it to the screen exactly like the page.
//!
//! The text follows the file's content order, with explicit spaces kept, a space where a gap of
//! more than [`WORD_GAP`] em separates two glyphs, and a line break where the baseline moves.
//! Ligatures are spelled out, right-to-left lines read in logical order, and text the crop box
//! hides is left out. The evaluation behind each choice is in `.taskmaster/docs/pdf-plan.md`.

/// One page's text layer. A selection is a run of `text`; `boxes` place each `char` of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageText {
    pub text: String,
    /// One per `char` of `text`: `[x0, y0, x1, y1]` within the displayed page, 0..1 from its
    /// top-left corner. `None` for a line break, or a gap between words too wide to be part of
    /// the line (a column's gutter).
    pub boxes: Vec<Option<[f32; 4]>>,
    /// One per `char`: whether it can't be parted from the one before. The letters of one glyph
    /// (a ligature) and of one grapheme (a letter and its marks, an emoji sequence) go together,
    /// so a selection never ends inside one. Missing entries count as `false`.
    pub joins: Vec<bool>,
    /// The displayed page's width over its height, so distances across and down it compare.
    /// `0` counts as square.
    pub aspect: f32,
}

/// Why a page has no text layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    /// No letters: a scan, a drawing, or fonts that give no text.
    NoText,
    /// The document's permissions don't allow copying its text.
    NotAllowed,
    /// It needs a password that hasn't been proven this session.
    Locked,
    /// It took more work than a real page does, or has more text than a layer holds.
    TooComplex,
    /// A newer request replaced it.
    Cancelled,
    /// Not a PDF, too damaged to read, or the reader failed on it.
    Unreadable,
}

/// Offers passwords proven this session, one at a time, to the closure it's given, stopping when
/// that returns `true`.
pub type Passwords<'a> = dyn Fn(&mut dyn FnMut(&str) -> bool) + 'a;

/// The most UTF-16 units a layer holds, as on the Mac. A page with more gets no layer.
pub const MAX_UTF16: usize = 65_536;

/// A gap wider than this, in em, between two glyphs on one line reads as a space. Of the gaps
/// tried on 896 real pages, 0.10 agreed best with Poppler (0.20 glued words together).
pub const WORD_GAP: f32 = 0.10;

/// Read page `page` (from 0) of the PDF in `bytes`, sharing the buffer. `passwords` offers each
/// password proven this session; the first that opens this document is the only one used.
/// Setting `cancel` stops the read. Never panics: a hostile file is contained here.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub fn page_text(
    bytes: std::sync::Arc<Vec<u8>>,
    page: u32,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    passwords: &Passwords<'_>,
) -> Result<PageText, TextError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        read(bytes, page, cancel, passwords)
    }))
    .unwrap_or(Err(TextError::Unreadable))
}

/// The page's own budget, inside the read's: operators run, letters made, and bytes of content
/// decoded. Over 60,117 pages of 985 local PDFs (`pdf_text_corpus`, 2026-12-17) the heaviest used
/// 590,491 operators, 96,975 letters and 15.4 MB decoded, and none was refused.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const OPERATOR_BUDGET: u64 = 4_000_000;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const LETTER_BUDGET: u64 = 150_000;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const DECODED_BUDGET: u64 = 128 << 20;

/// The whole read's budget, from opening the document to its last glyph (pdftext's meter): what it
/// may allocate in proportion to the file, its steps, and its time. A read past any of them gets
/// no layer, never a partial one. Over the corpus (`pdf_text_corpus`, 60,117 pages) the heaviest
/// read charged 47 MB and 3.0 million steps; the step budget is ten times that, about half a second
/// of work, so a hostile page stops long before the time limit.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const MEMORY_BUDGET: u64 = 384 << 20;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const WORK_BUDGET: u64 = 30_000_000;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub const TIME_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn read(
    bytes: std::sync::Arc<Vec<u8>>,
    page: u32,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    passwords: &Passwords<'_>,
) -> Result<PageText, TextError> {
    read_spending(bytes, page, cancel, passwords).0
}

/// [`read`], and what it spent: the corpus check reports how near real pages come to the budget.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn read_spending(
    bytes: std::sync::Arc<Vec<u8>>,
    page: u32,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    passwords: &Passwords<'_>,
) -> (Result<PageText, TextError>, pdftext::Spent) {
    let budget = pdftext::Budget {
        bytes: MEMORY_BUDGET,
        work: WORK_BUDGET,
        time: Some(TIME_BUDGET),
        cancel: Some(cancel.clone()),
    };
    let (result, spent) = pdftext::metered(budget, || metered_read(bytes, page, cancel, passwords));
    let result = match spent.stop {
        Some(pdftext::Stop::Cancelled) => Err(TextError::Cancelled),
        Some(pdftext::Stop::Budget) => Err(TextError::TooComplex),
        None => result,
    };
    (result, spent)
}

#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn metered_read(
    bytes: std::sync::Arc<Vec<u8>>,
    page: u32,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    passwords: &Passwords<'_>,
) -> Result<PageText, TextError> {
    use pdftext::{Document, Error, Limits, Stop};
    let mut doc = match Document::open_shared(bytes.clone(), &[]) {
        Ok(doc) => doc,
        Err(Error::Password) => {
            let mut opened = None;
            passwords(&mut |pw| {
                opened = Document::open_shared(bytes.clone(), &[pw]).ok();
                opened.is_some()
            });
            opened.ok_or(TextError::Locked)?
        }
        Err(_) => return Err(TextError::Unreadable),
    };
    if !doc.copy_allowed() {
        // A password proven this session may be the owner's, which lifts the restriction.
        let mut owner = None;
        passwords(&mut |pw| {
            owner = Document::open_shared(bytes.clone(), &[pw])
                .ok()
                .filter(Document::copy_allowed);
            owner.is_some()
        });
        doc = owner.ok_or(TextError::NotAllowed)?;
    }
    let p = doc.page(page as usize).ok_or(TextError::NoText)?;
    let mut limits = Limits {
        operators: OPERATOR_BUDGET,
        letters: LETTER_BUDGET,
        decoded_bytes: DECODED_BUDGET,
        cancel: Some(cancel),
    };
    let content = p.content_limited(&mut limits).map_err(|stop| match stop {
        Stop::Budget => TextError::TooComplex,
        Stop::Cancelled => TextError::Cancelled,
    })?;
    // Before building anything, bound what layout would allocate: a run of glyphs that are only
    // whitespace collapses to one space and counts once, an empty glyph not at all, any other glyph
    // whole, its spaces included, as layout keeps them. The layer's own limit is checked on the
    // result; this bound is the allocation's, with room for the spaces and breaks layout adds.
    let crop = p.crop_box();
    let mut units = 0usize;
    let mut after_space = false;
    for l in content.letters.iter().filter(|l| shows(l, crop)) {
        if l.text.is_empty() {
            continue;
        }
        if l.text.chars().all(char::is_whitespace) {
            units += usize::from(!after_space);
            after_space = true;
        } else {
            units += l.text.encode_utf16().count();
            after_space = false;
        }
    }
    if units > 2 * MAX_UTF16 {
        return Err(TextError::TooComplex);
    }
    let layer = layer(&content.letters, crop, p.rotation());
    if layer.text.trim().is_empty() {
        return Err(TextError::NoText);
    }
    if layer.text.encode_utf16().count() > MAX_UTF16 {
        return Err(TextError::TooComplex);
    }
    Ok(layer)
}

/// A box in normalized, top-left page coordinates: the crop box's corner at 0,0 and its far
/// corner at 1,1 after the page's `/Rotate` (clockwise, in degrees).
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn normalize(x: f64, y: f64, crop: pdftext::Rect, rotate: i64) -> (f32, f32) {
    let (w, h) = (crop.right - crop.left, crop.top - crop.bottom);
    let (u, v) = (((x - crop.left) / w) as f32, ((crop.top - y) / h) as f32);
    match rotate.rem_euclid(360) {
        90 => (1.0 - v, u),
        180 => (1.0 - u, 1.0 - v),
        270 => (v, 1.0 - u),
        _ => (u, v),
    }
}

/// `r` within the displayed page, clipped to it; `None` when nothing of it shows.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn page_box(r: pdftext::Rect, crop: pdftext::Rect, rotate: i64) -> Option<[f32; 4]> {
    let a = normalize(r.left, r.bottom, crop, rotate);
    let b = normalize(r.right, r.top, crop, rotate);
    let (x0, x1) = (a.0.min(b.0).max(0.0), a.0.max(b.0).min(1.0));
    let (y0, y1) = (a.1.min(b.1).max(0.0), a.1.max(b.1).min(1.0));
    (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite()))
        .then_some([x0, y0, x1, y1])
}

/// How far a letter's box reaches below and above its baseline, in ems.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
const DESCENT: f64 = 0.2;
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
const ASCENT: f64 = 0.8;

/// The box a pointer hits and a highlight tints, between baseline points `from` and `to` of a
/// line drawn at `size`: one em across the baseline, as PDF viewers draw a line, instead of the
/// glyph's ink, which leaves an "e" half the height of a "P" and gaps between letters. `None`
/// with no length along the baseline.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn band(from: pdftext::Point, to: pdftext::Point, size: f64) -> Option<pdftext::Rect> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = (dx * dx + dy * dy).sqrt();
    if !(len > 1e-9 && size > 0.0 && size.is_finite()) {
        return None;
    }
    // Up from the baseline: the run's direction turned a quarter counterclockwise.
    let (nx, ny) = (-dy / len * size, dx / len * size);
    let at = |p: pdftext::Point, k: f64| pdftext::Point {
        x: p.x + nx * k,
        y: p.y + ny * k,
    };
    pdftext::Rect::bounding(&[
        at(from, -DESCENT),
        at(from, ASCENT),
        at(to, -DESCENT),
        at(to, ASCENT),
    ])
}

/// A letter's box: its advance at line height, or its ink when it has no advance (a combining
/// mark).
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn letter_box(l: &pdftext::Letter, crop: pdftext::Rect, rotate: i64) -> Option<[f32; 4]> {
    match band(l.start, l.end, l.point_size) {
        Some(r) => page_box(r, crop, rotate),
        None => page_box(l.bbox, crop, rotate),
    }
}

/// Whether a letter shows within the crop box: its box overlaps it, or, for a glyph with no
/// area (a space), its baseline start lies in it.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn shows(l: &pdftext::Letter, crop: pdftext::Rect) -> bool {
    let b = l.bbox;
    if b.right > b.left && b.top > b.bottom {
        b.right > crop.left && b.left < crop.right && b.top > crop.bottom && b.bottom < crop.top
    } else {
        let (x, y) = (l.start.x, l.start.y);
        x >= crop.left && x <= crop.right && y >= crop.bottom && y <= crop.top
    }
}

#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
/// A ligature's letters, when `c` is one of the presentation forms copying should spell out.
fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{FB00}' => "ff",
        '\u{FB01}' => "fi",
        '\u{FB02}' => "fl",
        '\u{FB03}' => "ffi",
        '\u{FB04}' => "ffl",
        '\u{FB05}' | '\u{FB06}' => "st",
        '\u{FB13}' => "\u{0574}\u{0576}",
        '\u{FB14}' => "\u{0574}\u{0565}",
        '\u{FB15}' => "\u{0574}\u{056B}",
        '\u{FB16}' => "\u{057E}\u{0576}",
        '\u{FB17}' => "\u{0574}\u{056D}",
        _ => return None,
    })
}

/// A step back along a right-to-left line farther than this, in ems, is a new cell or column, not
/// the next glyph of text drawn leftwards.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
const RTL_STEP_BACK: f64 = 8.0;

/// Whether a glyph moves the pen: a mark drawn on its letter doesn't, so gaps and breaks are
/// measured from the last glyph that did.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn advances(l: &pdftext::Letter) -> bool {
    !is_mark(l)
}

/// A mark drawn with no advance, which goes with the letter before it.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn is_mark(l: &pdftext::Letter) -> bool {
    l.width < 0.05 * l.point_size.max(1e-6)
        && l.text
            .chars()
            .next()
            .is_some_and(|c| unicode_bidi::bidi_class(c) == unicode_bidi::BidiClass::NSM)
}

/// Whether text has a strong right-to-left character (Hebrew, Arabic, Syriac, Thaana, N'Ko…).
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn has_rtl(text: &str) -> bool {
    use unicode_bidi::BidiClass::{AL, R};
    text.chars()
        .any(|c| matches!(unicode_bidi::bidi_class(c), R | AL))
}

/// Where `l` starts relative to where `p` ended: across `p`'s baseline, along it, and the larger
/// of their sizes. After a glyph with no advance (a mark placed on its letter) there is no
/// baseline to measure along: no gap and no break.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn offset(p: &pdftext::Letter, l: &pdftext::Letter) -> (f64, f64, f64) {
    let (dx, dy) = (p.end.x - p.start.x, p.end.y - p.start.y);
    let len = (dx * dx + dy * dy).sqrt();
    let size = p.point_size.max(l.point_size).max(1e-6);
    if len <= 1e-9 {
        return (0.0, 0.0, size);
    }
    let (ux, uy) = (dx / len, dy / len);
    let (rx, ry) = (l.start.x - p.end.x, l.start.y - p.end.y);
    ((rx * -uy + ry * ux).abs(), rx * ux + ry * uy, size)
}

/// One glyph's worth of a line, or a space inferred between two: what it reads as, where each of
/// its chars sits, and the letter it came from.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
struct Unit<'a> {
    chars: Vec<char>,
    boxes: Vec<Option<[f32; 4]>>,
    letter: Option<&'a pdftext::Letter>,
}

#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
impl<'a> Unit<'a> {
    fn of(l: &'a pdftext::Letter, crop: pdftext::Rect, rotate: i64) -> Self {
        let b = letter_box(l, crop, rotate);
        // Only whitespace: one space, whatever the glyph mapped to.
        if l.text.chars().all(char::is_whitespace) {
            return Self {
                chars: vec![' '],
                boxes: vec![b],
                letter: Some(l),
            };
        }
        let chars: Vec<char> = l
            .text
            .chars()
            .flat_map(|c| match ligature(c) {
                Some(letters) => letters.chars().collect::<Vec<_>>(),
                None => vec![c],
            })
            .collect();
        Self {
            boxes: vec![b; chars.len()],
            chars,
            letter: Some(l),
        }
    }

    fn space(b: Option<[f32; 4]>) -> Self {
        Self {
            chars: vec![' '],
            boxes: vec![b],
            letter: None,
        }
    }

    fn is_space(&self) -> bool {
        self.chars.iter().all(|c| c.is_whitespace())
    }
}

/// The layer for one page's letters. See the module docs.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn layer(letters: &[pdftext::Letter], crop: pdftext::Rect, rotate: i64) -> PageText {
    let mut order: Vec<&pdftext::Letter> = letters
        .iter()
        .filter(|l| !l.text.is_empty() && shows(l, crop))
        .collect();
    order.sort_by_key(|l| l.sequence);

    // Lines, in content order. The baseline moving starts one, and so does a step back along it,
    // except in a line with right-to-left text, which is often drawn glyph by glyph leftwards.
    // Each line, whether it has right-to-left text, and its last glyph that moved the pen (kept as
    // the line grows: searching back for it was quadratic over a run of marks).
    type Line<'a> = (Vec<&'a pdftext::Letter>, bool, Option<&'a pdftext::Letter>);
    let mut lines: Vec<Line<'_>> = Vec::new();
    for l in order {
        let rtl = has_rtl(&l.text);
        let new_line = match lines.last() {
            None => true,
            Some((line, line_rtl, pen)) => {
                let p = pen.unwrap_or(line[line.len() - 1]);
                let (across, along, size) = offset(p, l);
                let back = if rtl || *line_rtl {
                    -RTL_STEP_BACK
                } else {
                    -0.5
                };
                // A mark sits on its letter, wherever it was drawn.
                !is_mark(l) && (across > 0.5 * size || along < back * size)
            }
        };
        if new_line {
            lines.push((Vec::new(), false, None));
        }
        let (line, line_rtl, pen) = lines.last_mut().expect("a line was just pushed");
        line.push(l);
        *line_rtl |= rtl;
        if advances(l) {
            *pen = Some(l);
        }
    }

    let mut text = String::new();
    let mut boxes = Vec::new();
    let mut joins = Vec::new();
    for (n, (line, rtl, _)) in lines.into_iter().enumerate() {
        let units = line_units(&line, rtl, crop, rotate);
        let units = if rtl { logical_order(units) } else { units };
        // No space starts or ends a line.
        let first = units.iter().position(|u| !u.is_space());
        let last = units.iter().rposition(|u| !u.is_space());
        let (Some(first), Some(last)) = (first, last) else {
            continue;
        };
        if n > 0 && !text.is_empty() {
            text.push('\n');
            boxes.push(None);
            joins.push(false);
        }
        for unit in &units[first..=last] {
            for (k, (c, b)) in unit.chars.iter().zip(&unit.boxes).enumerate() {
                text.push(*c);
                boxes.push(*b);
                joins.push(k > 0);
            }
        }
    }
    // A grapheme's later chars go with its first, whatever glyphs drew them.
    {
        use unicode_segmentation::UnicodeSegmentation;
        let mut i = 0;
        for g in text.graphemes(true) {
            for k in 0..g.chars().count() {
                if k > 0 {
                    joins[i] = true;
                }
                i += 1;
            }
        }
    }
    let (w, h) = (crop.right - crop.left, crop.top - crop.bottom);
    let aspect = if rotate.rem_euclid(180) == 90 {
        h / w
    } else {
        w / h
    } as f32;
    PageText {
        text,
        boxes,
        joins,
        aspect: if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            0.0
        },
    }
}

/// One line's units, with a space wherever a gap of more than [`WORD_GAP`] em separates two
/// glyphs and runs of spaces collapsed. A right-to-left line comes out in visual order, left to
/// right, its marks kept with their letters; any other in content order.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn line_units<'a>(
    line: &[&'a pdftext::Letter],
    rtl: bool,
    crop: pdftext::Rect,
    rotate: i64,
) -> Vec<Unit<'a>> {
    let mut glyphs: Vec<Unit<'a>> = Vec::with_capacity(line.len());
    for &l in line {
        // A mark drawn with no advance belongs to the letter before it.
        if rtl && is_mark(l) {
            if let Some(prev) = glyphs.last_mut().filter(|g| !g.is_space()) {
                let u = Unit::of(l, crop, rotate);
                prev.chars.extend(u.chars);
                prev.boxes.extend(u.boxes);
                continue;
            }
        }
        glyphs.push(Unit::of(l, crop, rotate));
    }
    if rtl {
        // Left to right along the line's own direction.
        let dir = line
            .iter()
            .find(|l| l.width > 1e-9)
            .map(|l| {
                (
                    (l.end.x - l.start.x) / l.width,
                    (l.end.y - l.start.y) / l.width,
                )
            })
            .unwrap_or((1.0, 0.0));
        let at = |u: &Unit| {
            u.letter
                .map_or(0.0, |l| l.start.x * dir.0 + l.start.y * dir.1)
        };
        glyphs.sort_by(|a, b| at(a).total_cmp(&at(b)));
    }
    let mut out: Vec<Unit<'a>> = Vec::with_capacity(glyphs.len() * 2);
    let mut prev: Option<&'a pdftext::Letter> = None;
    for unit in glyphs {
        let last_space = out.last().is_some_and(Unit::is_space);
        if let (Some(p), Some(l)) = (prev, unit.letter) {
            let (_, along, size) = offset(p, l);
            if along > f64::from(WORD_GAP) * size && !unit.is_space() && !last_space {
                // A gap between words is part of the line: hittable and tinted. One wider than an
                // em is a gutter between columns: it reads as a space but has no box, so a press
                // there pans.
                let b = (along <= size)
                    .then(|| band(p.end, l.start, size))
                    .flatten()
                    .and_then(|r| page_box(r, crop, rotate));
                out.push(Unit::space(b));
            }
        }
        if let Some(l) = unit.letter.filter(|l| advances(l)) {
            prev = Some(l);
        }
        if unit.is_space() {
            if !last_space {
                let b = unit.boxes.first().copied().flatten();
                out.push(Unit::space(b));
            }
            continue;
        }
        out.push(unit);
    }
    out
}

/// A right-to-left line, given in visual order, in logical order. The Unicode bidi algorithm's
/// levels for the visual string, then its reordering (rule L2) applied to it, as PDFBox and pdf.js
/// read such lines: reordering is its own inverse for text whose levels survive the trip, which is
/// what real lines are (words, numbers, punctuation). Units move whole, so a glyph's letters and a
/// letter's marks keep their order. The line reads right to left when most of its strong letters
/// do.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
fn logical_order(units: Vec<Unit<'_>>) -> Vec<Unit<'_>> {
    use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
    let visual: String = units.iter().flat_map(|u| u.chars.iter()).collect();
    let (r, l) = visual
        .chars()
        .fold((0, 0), |(r, l), c| match bidi_class(c) {
            BidiClass::R | BidiClass::AL => (r + 1, l),
            BidiClass::L => (r, l + 1),
            _ => (r, l),
        });
    let base = if r >= l { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(&visual, Some(base));
    let Some(para) = info.paragraphs.first() else {
        return units;
    };
    let levels = info.reordered_levels_per_char(para, para.range.clone());
    // Each unit's level is its first char's.
    let mut unit_levels = Vec::with_capacity(units.len());
    let mut i = 0;
    for u in &units {
        unit_levels.push(levels.get(i).map_or(base.number(), |l| l.number()));
        i += u.chars.len();
    }
    let mut units: Vec<Option<Unit<'_>>> = units.into_iter().map(Some).collect();
    let highest = unit_levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = unit_levels
        .iter()
        .copied()
        .filter(|l| l % 2 == 1)
        .min()
        .unwrap_or(highest + 1);
    let mut order: Vec<usize> = (0..units.len()).collect();
    let mut level = highest;
    while level >= lowest_odd && level > 0 {
        let mut k = 0;
        while k < order.len() {
            if unit_levels[order[k]] >= level {
                let start = k;
                while k < order.len() && unit_levels[order[k]] >= level {
                    k += 1;
                }
                order[start..k].reverse();
            } else {
                k += 1;
            }
        }
        level -= 1;
    }
    order.into_iter().filter_map(|i| units[i].take()).collect()
}

#[cfg(all(test, any(windows, all(target_os = "linux", feature = "linux-pdf"))))]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    fn fixture(name: &str) -> Arc<Vec<u8>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        Arc::new(std::fs::read(dir.join(name)).unwrap())
    }

    fn none(_: &mut dyn FnMut(&str) -> bool) {}

    fn read(name: &str, page: u32) -> Result<PageText, TextError> {
        page_text(fixture(name), page, Arc::new(AtomicBool::new(false)), &none)
    }

    fn text(name: &str) -> String {
        read(&format!("text/{name}"), 0).unwrap().text
    }

    #[test]
    fn one_explicit_space_stays_one_space() {
        assert_eq!(text("one-space.pdf"), "Test document");
    }

    #[test]
    fn a_gap_without_a_space_glyph_reads_as_one_space() {
        assert_eq!(text("gap-space.pdf"), "Test document\nSecond line");
    }

    /// Two columns drawn column by column read as two runs, so a drag down the left one
    /// selects only its lines (the selection itself is blaze-app-core's; see its tests).
    #[test]
    fn columns_drawn_one_after_the_other_stay_apart() {
        assert_eq!(
            text("two-columns.pdf"),
            "Left one\nLeft two\nLeft three\nRight one\nRight two\nRight three"
        );
        // Drawn row by row, content order interleaves them, as for PDFium and any other reader
        // that keeps it.
        assert_eq!(
            text("two-columns-rowwise.pdf"),
            "Left one Right one\nLeft two Right two\nLeft three Right three"
        );
    }

    /// The Mac test's point on a cropped, rotated page lands on its first glyph.
    #[test]
    fn crop_and_rotation_place_boxes_like_the_mac() {
        let t = read("text/crop-rotate.pdf", 0).unwrap();
        assert_eq!(t.text, "Hello world");
        let (x, y) = (286.0 / 350.0, 35.0 / 250.0);
        let first = t.boxes[0].unwrap();
        assert!(
            x >= first[0] && x <= first[2] && y >= first[1] && y <= first[3],
            "{first:?}"
        );
        assert_eq!(text("crop-only.pdf"), "Hello world");
        assert_eq!(text("rotate-only.pdf"), "Hello world");
    }

    /// A line's letters share one band and meet, word gap included: a press between letters
    /// or words finds text, and a highlight is even.
    #[test]
    fn a_line_is_one_even_band() {
        let t = read("text/blank-then-text.pdf", 1).unwrap();
        assert_eq!(t.text, "Hello world");
        let b: Vec<[f32; 4]> = t
            .boxes
            .iter()
            .map(|b| b.expect("every char has a box"))
            .collect();
        for w in b.windows(2) {
            assert!((w[0][1] - w[1][1]).abs() < 1e-4, "same top: {w:?}");
            assert!((w[0][3] - w[1][3]).abs() < 1e-4, "same bottom: {w:?}");
            assert!((w[1][0] - w[0][2]).abs() < 1e-4, "letters meet: {w:?}");
        }
    }

    #[test]
    fn only_the_page_asked_for() {
        assert_eq!(read("text/blank-then-text.pdf", 0), Err(TextError::NoText));
        assert_eq!(
            read("text/blank-then-text.pdf", 1).unwrap().text,
            "Hello world"
        );
        assert_eq!(read("text/blank-then-text.pdf", 2), Err(TextError::NoText));
    }

    #[test]
    fn ligatures_copy_as_their_letters() {
        let t = read("text/ligature-glyphs.pdf", 0).unwrap();
        assert_eq!(t.text, "fine flow");
        assert_eq!(
            t.boxes[0], t.boxes[1],
            "both letters of the glyph share its box"
        );
        assert!(t.joins[1] && !t.joins[0], "and can't be parted");
    }

    #[test]
    fn hebrew_drawn_in_visual_order_reads_in_logical_order() {
        assert_eq!(text("hebrew-visual.pdf"), "שלום עולם");
    }

    /// Drawn glyph by glyph leftwards in logical order, as many writers do: read the same, not
    /// reversed a second time, and not broken into a line per glyph.
    #[test]
    fn hebrew_drawn_in_logical_order_reads_the_same() {
        assert_eq!(text("hebrew-logical.pdf"), "שלום עולם");
    }

    /// A number in a right-to-left line keeps its digits in order.
    #[test]
    fn a_number_in_hebrew_keeps_its_order() {
        assert_eq!(text("hebrew-number.pdf"), "שלום 123");
    }

    #[test]
    fn a_hebrew_word_in_an_english_line_reads_in_place() {
        assert_eq!(text("hebrew-in-english.pdf"), "HELLO שלום");
    }

    /// A vowel mark drawn with no advance stays after its letter, and can't be parted from it.
    #[test]
    fn a_vowel_mark_stays_with_its_letter() {
        let t = read("text/hebrew-mark.pdf", 0).unwrap();
        assert_eq!(t.text, "\u{5e9}\u{5b8}\u{5dc}\u{5d5}\u{5dd}");
        assert_eq!(t.joins, vec![false, true, false, false, false]);
    }

    #[test]
    fn encrypted_text_respects_the_copy_permission() {
        assert_eq!(text("encrypted-copyable.pdf"), "Secret but copyable");
        assert_eq!(
            read("text/encrypted-no-copy.pdf", 0),
            Err(TextError::NotAllowed)
        );
    }

    /// Locked documents open only with a password proven this session, and the copy permission
    /// still applies once one has.
    #[test]
    fn a_locked_document_needs_a_proven_password() {
        assert_eq!(read("aes256-locked.pdf", 0), Err(TextError::Locked));
        let offered = std::cell::RefCell::new(Vec::new());
        let passwords = |try_one: &mut dyn FnMut(&str) -> bool| {
            for pw in ["wrong", "blaze", "never-reached"] {
                offered.borrow_mut().push(pw);
                if try_one(pw) {
                    return;
                }
            }
        };
        let open = |name: &str| {
            page_text(
                fixture(name),
                0,
                Arc::new(AtomicBool::new(false)),
                &passwords,
            )
        };
        // AES-256, copying allowed. Its pages draw shapes, no text: opening is what this checks.
        assert_eq!(open("aes256-locked.pdf"), Err(TextError::NoText));
        assert_eq!(*offered.borrow(), ["wrong", "blaze"]);
        // AES-128 with copying not allowed (Poppler: `copy:no`).
        assert_eq!(open("locked-pages.pdf"), Err(TextError::NotAllowed));
    }

    /// Forms that each draw the next ten times, seven deep: ten million letters without the
    /// budget (26 s and 4.2 GB unpatched). Within it, the page is refused quickly.
    #[test]
    fn a_form_fan_out_is_refused_within_the_budget() {
        let started = std::time::Instant::now();
        assert_eq!(
            page_text(
                Arc::new(fan_out(7, 10)),
                0,
                Arc::new(AtomicBool::new(false)),
                &none
            ),
            Err(TextError::TooComplex)
        );
        assert!(
            started.elapsed().as_secs_f32() < 5.0,
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_cancelled_read_stops() {
        let cancel = Arc::new(AtomicBool::new(true));
        assert_eq!(
            page_text(fixture("text/one-space.pdf"), 0, cancel, &none),
            Err(TextError::Cancelled)
        );
    }

    #[test]
    fn hostile_bytes_are_contained() {
        for bytes in [
            Vec::new(),
            b"%PDF-1.7\n1 0 obj".to_vec(),
            b"%PDF-1.7\n1 0 obj <<".to_vec(),
            fixture("text/one-space.pdf")[..200].to_vec(),
        ] {
            assert!(
                page_text(Arc::new(bytes), 0, Arc::new(AtomicBool::new(false)), &none).is_err()
            );
        }
    }

    /// The budgets against real documents: every page of every file listed in
    /// `PB_PDF_TEXT_LIST`, read as the app reads it (opened afresh, metered), reporting the
    /// heaviest memory, work and time of a read and every outcome. Counts only: no path or text
    /// is printed. Run:
    /// `PB_PDF_TEXT_LIST=<file of paths> cargo test --release -p blaze-decode --lib pdf_text_corpus -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn pdf_text_corpus() {
        let Ok(list) = std::env::var("PB_PDF_TEXT_LIST") else {
            return;
        };
        let (mut mem, mut work, mut ms) = (vec![], vec![], vec![]);
        let mut outcomes = std::collections::BTreeMap::<String, usize>::new();
        let (mut files, mut unopened) = (0usize, 0usize);
        for (index, path) in std::fs::read_to_string(list).unwrap().lines().enumerate() {
            let Ok(data) = std::fs::read(path) else {
                continue;
            };
            let bytes = Arc::new(data);
            let Ok(doc) = pdftext::Document::open_shared(bytes.clone(), &[]) else {
                unopened += 1;
                continue;
            };
            let pages = doc.pages().len();
            drop(doc);
            files += 1;
            for page in 0..pages {
                let t = std::time::Instant::now();
                let (result, spent) = read_spending(
                    bytes.clone(),
                    page as u32,
                    Arc::new(AtomicBool::new(false)),
                    &none,
                );
                ms.push(t.elapsed().as_secs_f64() * 1e3);
                mem.push(spent.peak);
                work.push(spent.work);
                if std::env::var_os("PB_PDF_TEXT_VERBOSE").is_some() && spent.stop.is_some() {
                    println!(
                        "stopped: list line {index} page {page}: {:?}, {} bytes at peak, {} steps",
                        spent.stop, spent.peak, spent.work
                    );
                }
                let outcome = match result {
                    Ok(_) => "text".to_owned(),
                    Err(e) => format!("{e:?}"),
                };
                *outcomes.entry(outcome).or_default() += 1;
            }
        }
        let top = |v: &mut Vec<u64>| {
            v.sort_unstable();
            let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
            format!(
                "p50 {} p99 {} p99.9 {} max {}",
                p(0.5),
                p(0.99),
                p(0.999),
                v[v.len() - 1]
            )
        };
        ms.sort_by(f64::total_cmp);
        let q = |f: f64| ms[((ms.len() - 1) as f64 * f) as usize];
        println!(
            "{files} files ({unopened} unopened), {} pages: {outcomes:?}",
            ms.len()
        );
        println!("memory at peak: {} (budget {MEMORY_BUDGET})", top(&mut mem));
        println!("work:   {} (budget {WORK_BUDGET})", top(&mut work));
        println!(
            "ms/read: p50 {:.1} p95 {:.1} p99 {:.1} max {:.1}",
            q(0.5),
            q(0.95),
            q(0.99),
            ms[ms.len() - 1]
        );
    }

    /// A stream object's body.
    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        v.extend(data);
        v.extend(b"\nendstream");
        v
    }

    /// `objs` as a PDF, numbered from 1, the first the catalog, with a cross-reference table.
    fn pdf_of(objs: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend(o);
            out.extend(b"\nendobj\n");
        }
        let x = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// One page drawing `content` with `resources`; `extra` objects are numbered from 5.
    fn page_of(content: &[u8], resources: &str, extra: &[Vec<u8>]) -> Vec<u8> {
        let mut objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << {resources} >> /Contents 4 0 R >>"
            )
            .into_bytes(),
            stream("", content),
        ];
        objs.extend_from_slice(extra);
        pdf_of(&objs)
    }

    /// Helvetica as object 5, for `page_of`.
    const HELVETICA: &str = "/Font << /F1 5 0 R >>";
    fn helvetica() -> Vec<u8> {
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec()
    }

    /// Read a hostile file on this (test-sized) stack: it must come back, and soon. A crash
    /// here, a stack overflow or an aborted allocation, kills the test run.
    fn contained(bytes: Vec<u8>) -> Result<PageText, TextError> {
        let started = std::time::Instant::now();
        // `read`, not `page_text`: a panic must fail the test, not become `Unreadable`.
        let r = super::read(Arc::new(bytes), 0, Arc::new(AtomicBool::new(false)), &none);
        assert!(
            started.elapsed().as_secs_f32() < 10.0,
            "{:?}",
            started.elapsed()
        );
        r
    }

    /// An accent placed back over its letter, with no advance of its own: no space after it, and
    /// it goes with its letter.
    #[test]
    fn a_positioned_accent_adds_no_space() {
        let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 65 /LastChar 67 /Widths [667 0 722] /Encoding << /Differences [66 /acutecomb] >> >>".to_vec();
        let content = b"BT /F1 12 Tf 72 700 Td [(A) 333 (B) -333 (C)] TJ ET";
        let t = contained(page_of(content, HELVETICA, &[font])).unwrap();
        assert_eq!(t.text, "A\u{301}C");
        assert_eq!(t.joins, vec![false, true, false]);
    }

    /// After an accent, a real space or line break is still read: the gap is measured from the
    /// letter the accent sits on.
    #[test]
    fn after_an_accent_spaces_and_breaks_still_count() {
        let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 65 /LastChar 67 /Widths [667 0 722] /Encoding << /Differences [66 /acutecomb] >> >>".to_vec();
        let gap = b"BT /F1 12 Tf 72 700 Td [(A) 333 (B) -333 -500 (C)] TJ ET";
        let t = contained(page_of(gap, HELVETICA, std::slice::from_ref(&font))).unwrap();
        assert_eq!(t.text, "A\u{301} C");
        let next_line = b"BT /F1 12 Tf 72 700 Td [(A) 333 (B)] TJ 0 -20 Td (C) Tj ET";
        let t = contained(page_of(next_line, HELVETICA, &[font])).unwrap();
        assert_eq!(t.text, "A\u{301}\nC");
    }

    /// A long run of marks on one line is laid out in linear time (searching back for the last
    /// glyph that moved the pen was quadratic).
    #[test]
    fn a_long_run_of_marks_is_quick() {
        let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 65 /LastChar 66 /Widths [667 0] /Encoding << /Differences [66 /acutecomb] >> >>".to_vec();
        let mut content = b"BT /F1 12 Tf 72 700 Td (A".to_vec();
        content.extend(b"B".repeat(60_000));
        content.extend(b") Tj ET");
        let started = std::time::Instant::now();
        let _: Result<PageText, TextError> = contained(page_of(&content, HELVETICA, &[font]));
        assert!(
            started.elapsed().as_millis() < 1500,
            "{:?}",
            started.elapsed()
        );
    }

    /// A glyph mapped to a letter and a long run of spaces counts whole against the size limit,
    /// before layout builds anything for it.
    #[test]
    fn spaces_inside_a_glyph_count_against_the_size_limit() {
        let mut cmap =
            b"begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <41> <0041".to_vec();
        cmap.extend(b"0020".repeat(255));
        cmap.extend(b"> endbfchar");
        let font =
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_vec();
        let mut content = b"BT /F1 1 Tf 0 700 Td (".to_vec();
        content.extend(b"A".repeat(12_000));
        content.extend(b") Tj ET");
        assert_eq!(
            contained(page_of(&content, HELVETICA, &[font, stream("", &cmap)])),
            Err(TextError::TooComplex)
        );
    }

    /// A letter, a long run of space glyphs and another letter: the spaces collapse to one, so the
    /// page reads, though its glyphs number more than a layer's limit.
    #[test]
    fn a_long_run_of_space_glyphs_collapses_before_the_limit() {
        let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 66 /Widths [0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 667 667] >>".to_vec();
        let mut content = b"BT /F1 12 Tf 72 700 Td (A".to_vec();
        content.extend(b" ".repeat(70_000));
        content.extend(b"B) Tj ET");
        let t = contained(page_of(&content, HELVETICA, &[font])).unwrap();
        assert_eq!(t.text, "A B");
    }

    /// Long runs of spaces collapse, so they don't count against the size limit.
    #[test]
    fn runs_of_spaces_dont_count_against_the_size_limit() {
        let mut content = b"BT /F1 1 Tf 0 700 Td (A".to_vec();
        content.extend(b" ".repeat(140_000));
        content.extend(b"B) Tj ET");
        let t = contained(page_of(&content, HELVETICA, &[helvetica()])).unwrap();
        assert!(t.text.starts_with('A'));
    }

    /// Forms nested deeper than any real page are refused, not read without their text.
    #[test]
    fn forms_nested_too_deep_are_refused() {
        assert_eq!(contained(fan_out(13, 1)), Err(TextError::TooComplex));
    }

    /// A document that only talks about encryption is not encrypted.
    #[test]
    fn the_word_encrypt_in_a_page_is_not_encryption() {
        let content = b"BT /F1 12 Tf 72 700 Td (/Encrypt is a key) Tj ET";
        assert_eq!(
            contained(page_of(content, HELVETICA, &[helvetica()]))
                .unwrap()
                .text,
            "/Encrypt is a key"
        );
    }

    /// A hybrid file's cross-reference stream that names an encryption still counts when the
    /// stream itself can't be read: a damaged section mustn't drop the claim and with it the copy
    /// restriction.
    #[test]
    fn a_damaged_cross_reference_stream_keeps_its_encryption_claim() {
        let base = page_of(
            b"BT /F1 12 Tf 72 700 Td (Hidden) Tj ET",
            HELVETICA,
            &[helvetica()],
        );
        let text = String::from_utf8(base).unwrap();
        let x = text.rfind("xref\n0 ").unwrap();
        let (head, tail) = text.split_at(x);
        // Widths too few to read: the stream's rows are unreadable, its dictionary isn't.
        let stm = "9 0 obj\n<< /Type /XRef /W [1] /Size 1 /Length 0 /Encrypt << /Filter /Standard \
                   /V 1 /R 2 /O <00> /U <00> /P -4 >> >>\nstream\n\nendstream\nendobj\n";
        let tail = tail
            .replace(
                "/Root 1 0 R >>",
                &format!("/Root 1 0 R /XRefStm {} >>", head.len()),
            )
            .replace(
                &format!("startxref\n{x}\n"),
                &format!("startxref\n{}\n", x + stm.len()),
            );
        let pdf = format!("{head}{stm}{tail}").into_bytes();
        assert_eq!(contained(pdf), Err(TextError::NotAllowed));
    }

    /// The owner's password lifts the copy restriction, as PDFKit does.
    #[test]
    fn the_owner_password_lifts_the_restriction() {
        let bytes = fixture("text/encrypted-owner.pdf");
        let cancel = || Arc::new(AtomicBool::new(false));
        assert_eq!(
            page_text(bytes.clone(), 0, cancel(), &none),
            Err(TextError::NotAllowed)
        );
        let owner = |try_one: &mut dyn FnMut(&str) -> bool| {
            try_one("own");
        };
        assert_eq!(
            page_text(bytes, 0, cancel(), &owner).unwrap().text,
            "Owner may copy"
        );
    }

    /// Cancelling mid-read stops it at the next charge.
    #[test]
    fn a_read_cancelled_midway_stops_soon() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            std::time::Instant::now()
        });
        let r = super::read(Arc::new(fan_out(7, 10)), 0, cancel, &none);
        let done = std::time::Instant::now();
        let cancelled = stopper.join().unwrap();
        assert_eq!(r, Err(TextError::Cancelled));
        assert!(done.saturating_duration_since(cancelled).as_millis() < 500);
    }

    #[test]
    fn a_run_of_stray_delimiters_is_skipped_without_recursion() {
        let mut content = b"BT /F1 12 Tf 72 700 Td ".to_vec();
        content.extend(b")".repeat(2_000_000));
        content.extend(b" (A) Tj ET");
        assert_eq!(
            contained(page_of(&content, HELVETICA, &[helvetica()]))
                .unwrap()
                .text,
            "A"
        );
        let mut junk = b")".repeat(1_000_000);
        junk.extend(b">>");
        let mut objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        ];
        let mut page = b"<< /Type /Page /Parent 2 0 R /Junk ".to_vec();
        page.extend(junk);
        objs.push(page);
        assert!(contained(pdf_of(&objs)).is_err());
    }

    #[test]
    fn stream_lengths_that_refer_to_each_other_end() {
        let objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
            b"<< /Length 5 0 R >>\nstream\nBT ET\nendstream".to_vec(),
            b"<< /Length 4 0 R >>\nstream\nxx\nendstream".to_vec(),
        ];
        assert!(contained(pdf_of(&objs)).is_err());
    }

    /// Two object streams whose lengths are objects inside each other, read through the index
    /// rebuilt by scanning (no `startxref`).
    #[test]
    fn object_streams_inside_each_other_end() {
        let mut out = b"%PDF-1.7\n".to_vec();
        for (n, body) in [
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (
                3,
                b"<< /Type /Page /Parent 2 0 R /Contents 20 0 R >>".to_vec(),
            ),
            (
                10,
                b"<< /Type /ObjStm /N 1 /First 5 /Length 20 0 R >>\nstream\n21 0 5\nendstream"
                    .to_vec(),
            ),
            (
                11,
                b"<< /Type /ObjStm /N 1 /First 5 /Length 21 0 R >>\nstream\n20 0 5\nendstream"
                    .to_vec(),
            ),
        ] {
            out.extend(format!("{n} 0 obj\n").as_bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        out.extend(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
        assert!(contained(out).is_err());
    }

    /// An object stream claiming a quadrillion objects: reserving room for them aborted.
    #[test]
    fn an_absurd_object_count_is_bounded_by_the_data() {
        let header = b"7 0 ";
        let body = b"<< /Type /Catalog /Pages 2 0 R >>";
        let mut data = header.to_vec();
        data.extend(body);
        let mut out = b"%PDF-1.7\n".to_vec();
        out.extend(
            format!(
                "9 0 obj\n<< /Type /ObjStm /N 1000000000000000 /First {} /Length {} >>\nstream\n",
                header.len(),
                data.len()
            )
            .as_bytes(),
        );
        out.extend(&data);
        out.extend(b"\nendstream\nendobj\n");
        out.extend(b"trailer\n<< /Root 7 0 R >>\n%%EOF\n");
        let _: Result<PageText, TextError> = contained(out);
    }

    /// A page tree a hundred thousand levels deep: walking it by recursion overflowed the stack.
    #[test]
    fn a_deep_page_tree_is_walked_without_recursion() {
        const DEPTH: usize = 100_000;
        let mut objs = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()];
        for k in 0..DEPTH {
            objs.push(format!("<< /Type /Pages /Kids [{} 0 R] >>", k + 3).into_bytes());
        }
        objs.push(b"<< /Type /Page /Contents 99999999 0 R >>".to_vec());
        let _: Result<PageText, TextError> = contained(pdf_of(&objs));
    }

    /// RunLength turns two bytes into 128: past the read's memory budget it is refused before
    /// being decoded, not after.
    #[test]
    fn a_run_length_bomb_is_refused_before_it_is_decoded() {
        let data = [0x81u8, 0x00].repeat(((MEMORY_BUDGET as usize) / 128) + 1_000_000);
        let content = stream("/Filter /RunLengthDecode", &data);
        let objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
            content,
        ];
        assert_eq!(contained(pdf_of(&objs)), Err(TextError::TooComplex));
    }

    /// Every letter named its font with a copy of the name: a megabyte name drawn a hundred
    /// thousand times was 100 GB.
    #[test]
    fn a_long_font_name_is_shared_by_its_letters() {
        let name = "N".repeat(1 << 20);
        let font = format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>").into_bytes();
        let mut content = b"BT /F1 1 Tf 0 700 Td (".to_vec();
        content.extend(b"A".repeat(100_000));
        content.extend(b") Tj ET");
        let _: Result<PageText, TextError> = contained(page_of(&content, HELVETICA, &[font]));
    }

    /// A ToUnicode entry longer than the format allows is ignored, not copied into each letter.
    #[test]
    fn an_oversized_unicode_mapping_is_ignored() {
        let mut cmap =
            b"begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <41> <".to_vec();
        cmap.extend(b"0041".repeat(50_000));
        cmap.extend(b"> endbfchar");
        let font =
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_vec();
        let mut content = b"BT /F1 12 Tf 72 700 Td (".to_vec();
        content.extend(b"A".repeat(20_000));
        content.extend(b") Tj ET");
        let text = contained(page_of(&content, HELVETICA, &[font, stream("", &cmap)]))
            .unwrap()
            .text;
        // The letters on the page read as the font's own A, not the mapping.
        assert!(
            !text.is_empty() && text.chars().all(|c| c == 'A'),
            "{}",
            text.len()
        );
    }

    /// A TrueType program whose format 12 cmap claims four billion groups: a lookup that missed
    /// walked all of them.
    #[test]
    fn a_truetype_cmap_claiming_billions_of_groups_is_bounded() {
        let mut ttf = Vec::new();
        ttf.extend(0x0001_0000u32.to_be_bytes());
        ttf.extend(2u16.to_be_bytes());
        ttf.extend([0u8; 6]);
        let (cmap_at, head_at) = (12 + 32, 12 + 32 + 28);
        for (tag, at, len) in [(b"cmap", cmap_at, 28u32), (b"head", head_at, 54u32)] {
            ttf.extend(tag);
            ttf.extend(0u32.to_be_bytes());
            ttf.extend((at as u32).to_be_bytes());
            ttf.extend(len.to_be_bytes());
        }
        // cmap: one (3,1) subtable at 12, format 12 with 0xFFFFFFFF groups and none present.
        ttf.extend(0u16.to_be_bytes());
        ttf.extend(1u16.to_be_bytes());
        ttf.extend(3u16.to_be_bytes());
        ttf.extend(1u16.to_be_bytes());
        ttf.extend(12u32.to_be_bytes());
        ttf.extend(12u16.to_be_bytes());
        ttf.extend(0u16.to_be_bytes());
        ttf.extend(16u32.to_be_bytes());
        ttf.extend(0u32.to_be_bytes());
        ttf.extend(u32::MAX.to_be_bytes());
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        ttf.extend(head);
        let font =
            b"<< /Type /Font /Subtype /TrueType /BaseFont /T /FontDescriptor 6 0 R >>".to_vec();
        let descriptor = b"<< /Type /FontDescriptor /Flags 32 /FontFile2 7 0 R >>".to_vec();
        let content = b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET";
        let _: Result<PageText, TextError> = contained(page_of(
            content,
            HELVETICA,
            &[font, descriptor, stream("", &ttf)],
        ));
    }

    /// CID width ranges of 65,536 each add up: charged, so a page of them is refused rather
    /// than filling memory.
    #[test]
    fn cid_width_ranges_are_charged() {
        let w = "0 65535 500 ".repeat(20_000);
        let font = b"<< /Type /Font /Subtype /Type0 /BaseFont /C /Encoding /Identity-H /DescendantFonts [6 0 R] >>".to_vec();
        let cid =
            format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /C /W [{w}] >>").into_bytes();
        let content = b"BT /F1 12 Tf 72 700 Td <00410042> Tj ET";
        let _: Result<PageText, TextError> = contained(page_of(content, HELVETICA, &[font, cid]));
    }

    /// A glyph name with a character that isn't ASCII panicked when sliced by bytes.
    #[test]
    fn a_glyph_name_that_isnt_ascii_doesnt_panic() {
        let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Differences [65 /uniABC#C3#A9DEF] >> >>".to_vec();
        let content = b"BT /F1 12 Tf 72 700 Td (A) Tj ET";
        assert_ne!(
            contained(page_of(content, HELVETICA, &[font])),
            Err(TextError::Unreadable)
        );
    }

    #[test]
    fn saved_states_and_stray_operands_are_capped() {
        // Deeper than any real page saves is refused, not misread.
        let mut content = b"q ".repeat(3_000_000);
        content.extend(b"BT /F1 12 Tf 72 700 Td (A) Tj ET");
        assert_eq!(
            contained(page_of(&content, HELVETICA, &[helvetica()])),
            Err(TextError::TooComplex)
        );
        // Two hundred saves, each restored: the text lands where its transform puts it.
        let mut content = b"q 1 0 0 1 100 0 cm ".to_vec();
        content.extend(b"q ".repeat(200));
        content.extend(b"Q ".repeat(200));
        content.extend(b"BT /F1 12 Tf 0 700 Td (A) Tj ET Q");
        let t = contained(page_of(&content, HELVETICA, &[helvetica()])).unwrap();
        assert_eq!(t.text, "A");
        let left = t.boxes[0].unwrap()[0];
        assert!((left - 100.0 / 612.0).abs() < 0.01, "{left}");
        let mut content = b"1 ".repeat(5_000_000);
        content.extend(b"BT /F1 12 Tf 72 700 Td (A) Tj ET");
        assert_eq!(
            contained(page_of(&content, HELVETICA, &[helvetica()]))
                .unwrap()
                .text,
            "A"
        );
    }

    /// Cross-reference sections chained through `/Prev`, ten thousand deep.
    #[test]
    fn a_long_chain_of_xref_sections_is_cut_short() {
        let mut out = pdf_of(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        ]);
        let mut prev = out
            .windows(6)
            .rposition(|w| w == b"\nxref\n")
            .expect("an xref")
            + 1;
        for _ in 0..10_000 {
            let at = out.len();
            out.extend(format!("xref\n0 0\ntrailer\n<< /Root 1 0 R /Prev {prev} >>\n").as_bytes());
            prev = at;
        }
        out.extend(format!("startxref\n{prev}\n%%EOF\n").as_bytes());
        let _: Result<PageText, TextError> = contained(out);
    }

    /// A PDF whose page draws form `depth`, each form drawing the one below `fanout` times and
    /// the last showing one letter.
    fn fan_out(depth: usize, fanout: usize) -> Vec<u8> {
        let mut objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /X {} 0 R >> >> /Contents 5 0 R >>", 6 + depth).into_bytes(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            stream("", b"/X Do"),
        ];
        for k in 0..=depth {
            let (body, res) = if k == 0 {
                (
                    b"BT /F1 12 Tf 72 700 Td (A) Tj ET".to_vec(),
                    "/Font << /F1 4 0 R >>".to_owned(),
                )
            } else {
                (
                    b"/X Do\n".repeat(fanout),
                    format!("/XObject << /X {} 0 R >>", 6 + k - 1),
                )
            };
            objs.push(stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << {res} >>"
                ),
                &body,
            ));
        }
        pdf_of(&objs)
    }
}
