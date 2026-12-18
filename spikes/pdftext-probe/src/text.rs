//! A page's text layer from pdftext's letters: the text in content order, one optional
//! normalized box per char (top-left origin, crop and /Rotate applied), as the Mac's PageText.

use pdftext::{Letter, Rect};
use unicode_normalization::UnicodeNormalization;

pub struct PageText {
    pub text: String,
    /// One per `char` of `text`; `None` for a break or space inferred from geometry.
    pub boxes: Vec<Option<[f64; 4]>>,
}

/// Map a user-space point into normalized, top-left page coordinates.
pub fn normalize(x: f64, y: f64, crop: Rect, rotate: i64) -> (f64, f64) {
    let (w, h) = (crop.right - crop.left, crop.top - crop.bottom);
    let (u, v) = ((x - crop.left) / w, (crop.top - y) / h);
    match rotate.rem_euclid(360) {
        90 => (1.0 - v, u),
        180 => (1.0 - u, 1.0 - v),
        270 => (v, 1.0 - u),
        _ => (u, v),
    }
}

fn norm_rect(r: Rect, crop: Rect, rotate: i64) -> Option<[f64; 4]> {
    let a = normalize(r.left, r.bottom, crop, rotate);
    let b = normalize(r.right, r.top, crop, rotate);
    let (x0, x1) = (a.0.min(b.0).max(0.0), a.0.max(b.0).min(1.0));
    let (y0, y1) = (a.1.min(b.1).max(0.0), a.1.max(b.1).min(1.0));
    (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite())).then_some([x0, y0, x1, y1])
}

/// Text in content order. A new line when the baseline moves off this one or jumps back; a
/// space where a gap of more than `GAP` em separates two glyphs and neither is a space.
pub fn page_text(letters: &[Letter], crop: Rect, rotate: i64) -> PageText {
    page_text_gap(letters, crop, rotate, 0.1)
}

pub fn page_text_gap(letters: &[Letter], crop: Rect, rotate: i64, gap: f64) -> PageText {
    #[allow(non_snake_case)]
    let GAP = gap;
    let mut order: Vec<&Letter> = letters.iter().collect();
    order.sort_by_key(|l| l.sequence);
    let mut text = String::new();
    let mut boxes = Vec::new();
    let mut prev: Option<&Letter> = None;
    for l in order {
        if l.text.is_empty() {
            continue;
        }
        let space = l.text.chars().all(char::is_whitespace);
        if let Some(p) = prev {
            let (dx, dy) = (p.end.x - p.start.x, p.end.y - p.start.y);
            let len = (dx * dx + dy * dy).sqrt().max(1e-9);
            let (ux, uy) = (dx / len, dy / len);
            let size = p.point_size.max(l.point_size).max(1e-6);
            // Distance across and along the previous glyph's baseline.
            let (rx, ry) = (l.start.x - p.end.x, l.start.y - p.end.y);
            let across = (rx * -uy + ry * ux).abs();
            let along = rx * ux + ry * uy;
            let last = text.chars().last();
            if across > 0.5 * size || along < -0.5 * size {
                if last != Some('\n') {
                    if last == Some(' ') {
                        text.pop();
                        boxes.pop();
                    }
                    text.push('\n');
                    boxes.push(None);
                }
            } else if along > GAP * size && !space && last != Some(' ') {
                text.push(' ');
                boxes.push(None);
            }
        }
        let last = text.chars().last();
        if space {
            if !matches!(last, Some(' ') | Some('\n') | None) {
                text.push(' ');
                boxes.push(norm_rect(l.bbox, crop, rotate));
            }
        } else {
            let b = norm_rect(l.bbox, crop, rotate);
            for c in l.text.chars() {
                // Latin and Armenian ligatures (U+FB00..FB17) copy as their letters.
                if ('\u{FB00}'..='\u{FB17}').contains(&c) {
                    for d in std::iter::once(c).nfkc() {
                        text.push(d);
                        boxes.push(b);
                    }
                } else {
                    text.push(c);
                    boxes.push(b);
                }
            }
        }
        prev = Some(l);
    }
    logical_order(PageText { text, boxes })
}

fn rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

fn ltr(c: char) -> bool {
    c.is_alphanumeric() && !rtl(c)
}

/// Glyphs arrive in visual order, left to right. A line whose strong letters are mostly
/// right-to-left reads backwards, keeping each left-to-right run (Latin, digits) in its own
/// order. In a left-to-right line only the right-to-left runs turn around.
fn logical_order(t: PageText) -> PageText {
    let chars: Vec<(char, Option<[f64; 4]>)> = t.text.chars().zip(t.boxes).collect();
    let mut out: Vec<(char, Option<[f64; 4]>)> = Vec::with_capacity(chars.len());
    for (n, line) in chars.split(|(c, _)| *c == '\n').enumerate() {
        if n > 0 {
            out.push(('\n', None));
        }
        let (r, l) = line.iter().fold((0, 0), |(r, l), (c, _)| (r + rtl(*c) as usize, l + ltr(*c) as usize));
        if r == 0 {
            out.extend_from_slice(line);
            continue;
        }
        let (flip, keep): (fn(char) -> bool, fn(char) -> bool) = if r >= l { (|_| true, ltr) } else { (rtl, |_| false) };
        let mut line = line.to_vec();
        if r >= l {
            line.reverse();
        }
        // Turn around each maximal run that reads the other way (neutrals between two of its
        // letters belong to the run).
        let other = |c: char| if r >= l { keep(c) } else { flip(c) };
        let mut i = 0;
        while i < line.len() {
            if other(line[i].0) {
                let mut j = i;
                let mut end = i;
                while j < line.len() && (other(line[j].0) || !line[j].0.is_alphanumeric()) {
                    if other(line[j].0) {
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
    PageText { text: out.iter().map(|(c, _)| *c).collect(), boxes: out.into_iter().map(|(_, b)| b).collect() }
}

impl PageText {
    /// A strict hit, for starting a selection.
    pub fn hit(&self, x: f64, y: f64) -> Option<usize> {
        self.boxes.iter().position(|b| b.is_some_and(|b| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3]))
    }
    /// The chars from `a` to `b` inclusive, either direction.
    pub fn selection(&self, a: usize, b: usize) -> String {
        self.text.chars().skip(a.min(b)).take(a.abs_diff(b) + 1).collect()
    }
    pub fn find(&self, needle: &str) -> Option<usize> {
        self.text.find(needle).map(|byte| self.text[..byte].chars().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use unicode_normalization::UnicodeNormalization;

    fn layer(name: &str, page: usize) -> Option<PageText> {
        let bytes = std::fs::read(Path::new("fixtures").join(name)).unwrap();
        let doc = pdftext::Document::open(bytes).unwrap();
        let pages = doc.pages();
        let p = pages.get(page)?;
        let t = page_text(&p.content().letters, p.crop_box(), p.rotation());
        (!t.text.is_empty()).then_some(t)
    }

    fn center(t: &PageText, i: usize) -> (f64, f64) {
        let b = t.boxes[i].unwrap();
        ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
    }

    #[test]
    fn one_explicit_space_stays_one_space() {
        assert_eq!(layer("one-space.pdf", 0).unwrap().text, "Test document");
    }

    #[test]
    fn a_gap_without_a_space_glyph_reads_as_one_space() {
        assert_eq!(layer("gap-space.pdf", 0).unwrap().text, "Test document\nSecond line");
    }

    #[test]
    fn dragging_down_the_left_column_copies_only_it_either_way() {
        let t = layer("two-columns.pdf", 0).unwrap();
        let first = t.hit(center(&t, t.find("Left one").unwrap()).0, center(&t, 0).1).unwrap();
        let end = t.find("Left three").unwrap() + "Left three".len() - 1;
        let last = t.hit(center(&t, end).0, center(&t, end).1).unwrap();
        assert_eq!(t.selection(first, last), "Left one\nLeft two\nLeft three");
        assert_eq!(t.selection(last, first), "Left one\nLeft two\nLeft three");
    }

    /// Informational: content order interleaves the columns here, so a run of text can't
    /// separate them. PDFKit has the same input; see what it does on the Mac.
    #[test]
    fn rowwise_columns_follow_content_order() {
        let t = layer("two-columns-rowwise.pdf", 0).unwrap();
        assert_eq!(t.text, "Left one Right one\nLeft two Right two\nLeft three Right three");
    }

    #[test]
    fn cropped_rotated_page_hits_like_the_mac() {
        let t = layer("crop-rotate.pdf", 0).unwrap();
        assert_eq!(t.text, "Hello world");
        assert_eq!(t.hit(286.0 / 350.0, 35.0 / 250.0), Some(0));
        assert_eq!(t.hit(0.05, 0.05), None);
    }

    #[test]
    fn crop_alone_and_rotation_alone_keep_the_text() {
        assert_eq!(layer("crop-only.pdf", 0).unwrap().text, "Hello world");
        assert_eq!(layer("rotate-only.pdf", 0).unwrap().text, "Hello world");
    }

    #[test]
    fn only_the_displayed_page() {
        assert!(layer("blank-then-text.pdf", 0).is_none());
        assert_eq!(layer("blank-then-text.pdf", 1).unwrap().text, "Hello world");
        assert!(layer("blank-then-text.pdf", 2).is_none());
    }

    fn expected(name: &str) -> String {
        std::fs::read_to_string(Path::new("html").join(format!("{name}.txt"))).unwrap()
    }

    #[test]
    fn ligatures_expand_to_their_letters() {
        assert_eq!(layer("ligatures.pdf", 0).unwrap().text, expected("ligatures"));
    }

    #[test]
    fn cjk() {
        assert_eq!(layer("cjk.pdf", 0).unwrap().text, expected("cjk"));
    }

    #[test]
    fn combining_marks_compose() {
        let got: String = layer("combining.pdf", 0).unwrap().text.nfc().collect();
        assert_eq!(got, expected("combining").nfc().collect::<String>());
    }

    #[test]
    fn hebrew_reads_in_logical_order() {
        assert_eq!(layer("hebrew.pdf", 0).unwrap().text, expected("hebrew"));
    }

    #[test]
    fn arabic_reads_in_logical_order() {
        let got: String = layer("arabic.pdf", 0).unwrap().text.nfkc().collect();
        assert_eq!(got, expected("arabic").nfkc().collect::<String>());
    }

    #[test]
    fn css_columns_read_column_by_column() {
        let t = layer("css-columns.pdf", 0).unwrap().text;
        let (l6, r1) = (t.find("Left6").unwrap(), t.find("Right1").unwrap());
        assert!(l6 < r1, "{t}");
    }
}

#[cfg(test)]
mod passwords {
    use std::path::Path;
    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(Path::new("../../crates/blaze-decode/tests/fixtures").join(name)).unwrap()
    }
    fn letters(name: &str, pw: &[&str]) -> Result<usize, String> {
        let doc = pdftext::Document::open_with_passwords(fixture(name), pw).map_err(|e| e.to_string())?;
        Ok(doc.pages().iter().map(|p| p.content().letters.len()).sum())
    }

    #[test]
    fn report() {
        for name in ["locked.pdf", "locked-pages.pdf", "aes256-locked.pdf", "owner.pdf", "aes256-owner.pdf"] {
            println!("{name:<20} no password: {:?}   'blaze': {:?}", letters(name, &[]), letters(name, &["blaze"]));
        }
    }
}
