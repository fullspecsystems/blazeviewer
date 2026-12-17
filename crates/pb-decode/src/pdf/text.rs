//! A PDF page's own text and where each character sits, for selecting it (task #182).
//!
//! Windows reads it with pdftext (`vendor/pdftext`, patched with a per-page budget), on a worker,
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
    /// top-left corner. `None` for a space or line break inferred from where letters sit.
    pub boxes: Vec<Option<[f32; 4]>>,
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
#[cfg(windows)]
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

/// The budget for one page. Over 60,117 pages of 985 local PDFs (`pdf_text_corpus`, 2026-12-17)
/// the heaviest used 590,491 operators, 96,975 letters and 15.4 MB decoded, and none was refused.
/// The hostile form fan-out that took 26 s and 4.2 GB unpatched is refused in well under a
/// second. A page over budget gets no layer, never a partial one.
#[cfg(windows)]
pub const OPERATOR_BUDGET: u64 = 4_000_000;
#[cfg(windows)]
pub const LETTER_BUDGET: u64 = 150_000;
#[cfg(windows)]
pub const DECODED_BUDGET: u64 = 128 << 20;

#[cfg(windows)]
fn read(
    bytes: std::sync::Arc<Vec<u8>>,
    page: u32,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    passwords: &Passwords<'_>,
) -> Result<PageText, TextError> {
    use pdftext::{Document, Error, Limits, Stop};
    let doc = match Document::open_shared(bytes.clone(), &[]) {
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
    if !copy_allowed(&doc) {
        return Err(TextError::NotAllowed);
    }
    let pages = doc.pages();
    let p = pages.get(page as usize).ok_or(TextError::NoText)?;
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
    let layer = layer(&content.letters, p.crop_box(), p.rotation());
    if layer.text.trim().is_empty() {
        return Err(TextError::NoText);
    }
    if layer.text.encode_utf16().count() > MAX_UTF16 {
        return Err(TextError::TooComplex);
    }
    Ok(layer)
}

/// The original file's permission to copy text: bit 5 of its `/P`. An encrypted file whose `/P`
/// can't be read counts as not allowed.
#[cfg(windows)]
fn copy_allowed(doc: &pdftext::Document) -> bool {
    let Some(encrypt) = doc.trailer().get(b"Encrypt") else {
        return true;
    };
    let encrypt = doc.resolve(encrypt);
    let p = encrypt
        .as_dict()
        .and_then(|d| d.get(b"P"))
        .map(|p| doc.resolve(p))
        .and_then(|p| p.as_i64());
    p.is_some_and(|p| p & 0b1_0000 != 0)
}

/// A box in normalized, top-left page coordinates: the crop box's corner at 0,0 and its far
/// corner at 1,1 after the page's `/Rotate` (clockwise, in degrees).
#[cfg(windows)]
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
#[cfg(windows)]
fn page_box(r: pdftext::Rect, crop: pdftext::Rect, rotate: i64) -> Option<[f32; 4]> {
    let a = normalize(r.left, r.bottom, crop, rotate);
    let b = normalize(r.right, r.top, crop, rotate);
    let (x0, x1) = (a.0.min(b.0).max(0.0), a.0.max(b.0).min(1.0));
    let (y0, y1) = (a.1.min(b.1).max(0.0), a.1.max(b.1).min(1.0));
    (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite()))
        .then_some([x0, y0, x1, y1])
}

/// How far a letter's box reaches below and above its baseline, in ems.
#[cfg(windows)]
const DESCENT: f64 = 0.2;
#[cfg(windows)]
const ASCENT: f64 = 0.8;

/// The box a pointer hits and a highlight tints, between baseline points `from` and `to` of a
/// line drawn at `size`: one em across the baseline, as PDF viewers draw a line, instead of the
/// glyph's ink, which leaves an "e" half the height of a "P" and gaps between letters. `None`
/// with no length along the baseline.
#[cfg(windows)]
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
#[cfg(windows)]
fn letter_box(l: &pdftext::Letter, crop: pdftext::Rect, rotate: i64) -> Option<[f32; 4]> {
    match band(l.start, l.end, l.point_size) {
        Some(r) => page_box(r, crop, rotate),
        None => page_box(l.bbox, crop, rotate),
    }
}

/// Whether a letter shows within the crop box: its box overlaps it, or, for a glyph with no
/// area (a space), its baseline start lies in it.
#[cfg(windows)]
fn shows(l: &pdftext::Letter, crop: pdftext::Rect) -> bool {
    let b = l.bbox;
    if b.right > b.left && b.top > b.bottom {
        b.right > crop.left && b.left < crop.right && b.top > crop.bottom && b.bottom < crop.top
    } else {
        let (x, y) = (l.start.x, l.start.y);
        x >= crop.left && x <= crop.right && y >= crop.bottom && y <= crop.top
    }
}

#[cfg(windows)]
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

/// The layer for one page's letters, in content order. See the module docs.
#[cfg(windows)]
fn layer(letters: &[pdftext::Letter], crop: pdftext::Rect, rotate: i64) -> PageText {
    let mut order: Vec<&pdftext::Letter> = letters
        .iter()
        .filter(|l| !l.text.is_empty() && shows(l, crop))
        .collect();
    order.sort_by_key(|l| l.sequence);
    let mut text = String::new();
    let mut boxes: Vec<Option<[f32; 4]>> = Vec::new();
    let mut prev: Option<&pdftext::Letter> = None;
    for l in order {
        let space = l.text.chars().all(char::is_whitespace);
        if let Some(p) = prev {
            // Distance across and along the previous glyph's baseline.
            let (dx, dy) = (p.end.x - p.start.x, p.end.y - p.start.y);
            let len = (dx * dx + dy * dy).sqrt().max(1e-9);
            let (ux, uy) = (dx / len, dy / len);
            let size = p.point_size.max(l.point_size).max(1e-6);
            let (rx, ry) = (l.start.x - p.end.x, l.start.y - p.end.y);
            let across = (rx * -uy + ry * ux).abs();
            let along = rx * ux + ry * uy;
            let last = text.chars().last();
            if across > 0.5 * size || along < -0.5 * size {
                if last == Some(' ') {
                    text.pop();
                    boxes.pop();
                }
                if !text.ends_with('\n') {
                    text.push('\n');
                    boxes.push(None);
                }
            } else if along > f64::from(WORD_GAP) * size && !space && last != Some(' ') {
                // The gap between words is part of the line: hittable, and tinted when
                // selected, so a selection reads as one band.
                text.push(' ');
                boxes.push(band(p.end, l.start, size).and_then(|r| page_box(r, crop, rotate)));
            }
        }
        let b = letter_box(l, crop, rotate);
        if space {
            if !matches!(text.chars().last(), Some(' ') | Some('\n') | None) {
                text.push(' ');
                boxes.push(b);
            }
        } else {
            for c in l.text.chars() {
                match ligature(c) {
                    Some(letters) => {
                        for c in letters.chars() {
                            text.push(c);
                            boxes.push(b);
                        }
                    }
                    None => {
                        text.push(c);
                        boxes.push(b);
                    }
                }
            }
        }
        prev = Some(l);
    }
    logical_order(PageText { text, boxes })
}

#[cfg(windows)]
fn rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

#[cfg(windows)]
fn ltr(c: char) -> bool {
    c.is_alphanumeric() && !rtl(c)
}

#[cfg(windows)]
/// Glyphs come in visual order, left to right. A line whose strong letters are mostly
/// right-to-left reads backwards, keeping each left-to-right run (Latin, digits) in its own
/// order; in a left-to-right line only the right-to-left runs turn around. A heuristic, not the
/// Unicode bidi algorithm run in reverse: mixed lines need more tests (task #182).
fn logical_order(t: PageText) -> PageText {
    let chars: Vec<(char, Option<[f32; 4]>)> = t.text.chars().zip(t.boxes).collect();
    let mut out: Vec<(char, Option<[f32; 4]>)> = Vec::with_capacity(chars.len());
    for (n, line) in chars.split(|(c, _)| *c == '\n').enumerate() {
        if n > 0 {
            out.push(('\n', None));
        }
        let (r, l) = line.iter().fold((0, 0), |(r, l), (c, _)| {
            (r + usize::from(rtl(*c)), l + usize::from(ltr(*c)))
        });
        if r == 0 {
            out.extend_from_slice(line);
            continue;
        }
        let base_rtl = r >= l;
        let mut line = line.to_vec();
        if base_rtl {
            line.reverse();
        }
        // The runs that read against the line's direction turn around. Punctuation and spaces
        // between two of a run's letters belong to it.
        let against = |c: char| if base_rtl { ltr(c) } else { rtl(c) };
        let mut i = 0;
        while i < line.len() {
            if against(line[i].0) {
                let (mut j, mut end) = (i, i);
                while j < line.len() && (against(line[j].0) || !line[j].0.is_alphanumeric()) {
                    if against(line[j].0) {
                        end = j;
                    }
                    j += 1;
                }
                line[i..=end].reverse();
                i = end + 1;
            } else {
                i += 1;
            }
        }
        out.extend(line);
    }
    PageText {
        text: out.iter().map(|(c, _)| *c).collect(),
        boxes: out.into_iter().map(|(_, b)| b).collect(),
    }
}

#[cfg(all(test, windows))]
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
    /// selects only its lines (the selection itself is pb-app-core's; see its tests).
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
    }

    #[test]
    fn hebrew_drawn_in_visual_order_reads_in_logical_order() {
        assert_eq!(text("hebrew-visual.pdf"), "שלום עולם");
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

    /// The budget against real documents: every page of every file listed in `PB_PDF_TEXT_LIST`,
    /// read with no practical limit, reporting the heaviest use of each count and how many pages
    /// the real budget would refuse. Run:
    /// `PB_PDF_TEXT_LIST=<file of paths> cargo test --release -p pb-decode --lib pdf_text_corpus -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn pdf_text_corpus() {
        let Ok(list) = std::env::var("PB_PDF_TEXT_LIST") else {
            return;
        };
        let (mut ops, mut letters, mut bytes, mut slow) = (vec![], vec![], vec![], vec![]);
        let (mut pages, mut refused) = (0usize, 0usize);
        for path in std::fs::read_to_string(list).unwrap().lines() {
            let Ok(data) = std::fs::read(path) else {
                continue;
            };
            let Ok(doc) = pdftext::Document::open_shared(Arc::new(data), &[]) else {
                continue;
            };
            for p in doc.pages() {
                let mut l = pdftext::Limits {
                    operators: u64::MAX,
                    letters: u64::MAX,
                    decoded_bytes: u64::MAX,
                    cancel: None,
                };
                let t = std::time::Instant::now();
                let _ = p.content_limited(&mut l);
                slow.push(t.elapsed().as_secs_f64() * 1e3);
                let (o, n, b) = (
                    u64::MAX - l.operators,
                    u64::MAX - l.letters,
                    u64::MAX - l.decoded_bytes,
                );
                refused +=
                    usize::from(o > OPERATOR_BUDGET || n > LETTER_BUDGET || b > DECODED_BUDGET);
                ops.push(o);
                letters.push(n);
                bytes.push(b);
                pages += 1;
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
        slow.sort_by(f64::total_cmp);
        println!("{pages} pages; the budget refuses {refused}");
        println!("operators: {}", top(&mut ops));
        println!("letters:   {}", top(&mut letters));
        println!("decoded:   {}", top(&mut bytes));
        println!(
            "ms/page:   p99 {:.1} max {:.1}",
            slow[(slow.len() - 1) * 99 / 100],
            slow[slow.len() - 1]
        );
    }

    /// A PDF whose page draws form `depth`, each form drawing the one below `fanout` times and
    /// the last showing one letter.
    fn fan_out(depth: usize, fanout: usize) -> Vec<u8> {
        let stream = |dict: &str, data: &[u8]| {
            let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
            v.extend(data);
            v.extend(b"\nendstream");
            v
        };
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
}
