//! **Selecting a PDF page's own text** (task #182): where the page sits on screen, hit testing,
//! the selected run and its highlights. Pure and platform-neutral. `app_core_impl/pdf_text.rs`
//! decides when to read a page and wires this to the pointer, the clipboard and the panels.
//!
//! The layer comes from `pb_decode::pdf::text` (Windows; the Mac keeps PDFKit in its host, with
//! the same model in `mac/PbPDFText`). Its boxes are normalized to the displayed page, top-left
//! origin, so one [`Placement`] maps both the pointer and the highlights, and they can't drift
//! apart at any rotation, zoom or pan.

use std::time::{Duration, Instant};

pub use pb_decode::pdf::text::{PageText, TextError};

/// How long a page must stay on screen, with the pointer moving over the window, before its text
/// is read: the Mac's settle. Blazing by keyboard never reads any.
pub const SETTLE: Duration = Duration::from_millis(180);

/// How near a letter, in logical pixels, a press still lands on it: the fudge a phone gives a
/// tap near a small link. Text set small on a big page is only a few pixels tall, and a press
/// must not have to find it exactly. Blank paper beyond this still pans.
pub const PRESS_REACH: f32 = 8.0;

/// Where the displayed page is drawn: its rectangle in physical pixels and the viewer's own
/// clockwise quarter turns. The quadrants match `pb_render::view::Rotation`'s texture mapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub turns: u8,
}

impl Placement {
    /// A point of the page (0..1, top-left origin) on screen.
    pub fn to_screen(&self, u: f32, v: f32) -> (f32, f32) {
        let (s, t) = match self.turns % 4 {
            1 => (1.0 - v, u),
            2 => (1.0 - u, 1.0 - v),
            3 => (v, 1.0 - u),
            _ => (u, v),
        };
        (self.x + s * self.w, self.y + t * self.h)
    }

    /// A point on screen in page coordinates (0..1 inside the page, beyond it outside).
    pub fn to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let (s, t) = ((x - self.x) / self.w, (y - self.y) / self.h);
        match self.turns % 4 {
            1 => (t, 1.0 - s),
            2 => (1.0 - s, 1.0 - t),
            3 => (1.0 - t, s),
            _ => (s, t),
        }
    }

    /// `px` screen pixels as page distances, across and down the page.
    pub fn reach(&self, px: f32) -> (f32, f32) {
        let (across, down) = (px / self.w.max(1.0), px / self.h.max(1.0));
        if self.turns % 2 == 1 {
            (down, across)
        } else {
            (across, down)
        }
    }

    /// A page box on screen, as `[x0, y0, x1, y1]`.
    pub fn rect_to_screen(&self, b: [f32; 4]) -> [f32; 4] {
        let (ax, ay) = self.to_screen(b[0], b[1]);
        let (bx, by) = self.to_screen(b[2], b[3]);
        [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]
    }
}

/// How many horizontal bands index the boxes for hit testing, as on the Mac.
const BANDS: usize = 64;

/// One page's layer, indexed for the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    page: PageText,
    /// The chars whose boxes reach into each band of the page's height.
    bands: Vec<Vec<u32>>,
}

fn band(y: f32) -> usize {
    ((y * BANDS as f32) as isize).clamp(0, BANDS as isize - 1) as usize
}

impl TextLayer {
    pub fn new(page: PageText) -> Self {
        let mut bands = vec![Vec::new(); BANDS];
        for (i, b) in page.boxes.iter().enumerate() {
            if let Some(b) = b {
                for slot in &mut bands[band(b[1])..=band(b[3])] {
                    slot.push(i as u32);
                }
            }
        }
        Self { page, bands }
    }

    pub fn text(&self) -> &str {
        &self.page.text
    }

    /// Char `i`'s box on the page, if it has one.
    pub fn char_box(&self, i: usize) -> Option<[f32; 4]> {
        self.page.boxes.get(i).copied().flatten()
    }

    /// The char under a page point: a strict hit, so blank paper and pictures stay for panning.
    pub fn hit(&self, u: f32, v: f32) -> Option<usize> {
        if !(0.0..=1.0).contains(&v) {
            return None;
        }
        self.bands[band(v)].iter().map(|&i| i as usize).find(|&i| {
            self.char_box(i)
                .is_some_and(|b| u >= b[0] && u <= b[2] && v >= b[1] && v <= b[3])
        })
    }

    /// The char nearest a page point, for the end of a drag that strays between lines or off
    /// the page. `None` only for a layer with no boxes.
    pub fn hit_near(&self, u: f32, v: f32, reach: (f32, f32)) -> Option<usize> {
        if let Some(i) = self.hit(u, v) {
            return Some(i);
        }
        let (ru, rv) = reach;
        if !(ru > 0.0 && rv > 0.0) || !(-rv..=1.0 + rv).contains(&v) {
            return None;
        }
        let mut best: Option<(f32, usize)> = None;
        for row in &self.bands[band(v - rv)..=band(v + rv)] {
            for &i in row {
                let i = i as usize;
                let Some(b) = self.char_box(i) else { continue };
                let dx = (b[0] - u).max(u - b[2]).max(0.0) / ru;
                let dy = (b[1] - v).max(v - b[3]).max(0.0) / rv;
                let d = dx * dx + dy * dy;
                if d <= 1.0 && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, i));
                }
            }
        }
        best.map(|(_, i)| i)
    }

    pub fn nearest(&self, u: f32, v: f32) -> Option<usize> {
        if let Some(i) = self.hit(u, v) {
            return Some(i);
        }
        let mut best: Option<(f32, usize)> = None;
        for (i, b) in self.page.boxes.iter().enumerate() {
            let Some(b) = b else { continue };
            let dx = (b[0] - u).max(u - b[2]).max(0.0);
            let dy = (b[1] - v).max(v - b[3]).max(0.0);
            let d = dx * dx + dy * dy;
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// The selected text, chars `a` to `b` in either order. Combining marks stay with their
    /// letter: an end on a base letter takes its marks too.
    pub fn selection(&self, a: usize, b: usize) -> String {
        let chars: Vec<char> = self.page.text.chars().collect();
        if chars.is_empty() {
            return String::new();
        }
        let (mut lo, mut hi) = (a.min(b).min(chars.len() - 1), a.max(b).min(chars.len() - 1));
        while lo > 0 && combining(chars[lo]) {
            lo -= 1;
        }
        while hi + 1 < chars.len() && combining(chars[hi + 1]) {
            hi += 1;
        }
        chars[lo..=hi].iter().collect()
    }

    /// The selection's boxes, merged into one rectangle per run on a line, in page coordinates.
    pub fn highlights(&self, a: usize, b: usize) -> Vec<[f32; 4]> {
        let (lo, hi) = (a.min(b), a.max(b));
        let mut out: Vec<[f32; 4]> = Vec::new();
        for i in lo..=hi.min(self.page.boxes.len().saturating_sub(1)) {
            let Some(r) = self.char_box(i) else { continue };
            if let Some(last) = out.last_mut() {
                let (lh, rh) = (last[3] - last[1], r[3] - r[1]);
                let same_line =
                    ((last[1] + last[3]) - (r[1] + r[3])).abs() / 2.0 < lh.max(rh) * 0.3;
                let near = (r[0] - last[2]).max(last[0] - r[2]) < (r[2] - r[0]).max(rh);
                if same_line && near {
                    *last = [
                        last[0].min(r[0]),
                        last[1].min(r[1]),
                        last[2].max(r[2]),
                        last[3].max(r[3]),
                    ];
                    continue;
                }
            }
            out.push(r);
        }
        out
    }
}

/// A combining mark that belongs with the char before it.
fn combining(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2
        | 0x05C4..=0x05C5 | 0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670
        | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200D | 0x20D0..=0x20FF | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F)
}

/// What a selection's highlight shows, compared rather than drawn: a shell that keeps its
/// highlight in a retained layer redraws it when this changes (a drag, a zoom, a resize).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightSig {
    pub key: PageKey,
    pub ends: (usize, usize),
    pub place: Placement,
}

/// The displayed page a layer belongs to. A result for any other key is stale and dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageKey {
    /// `AppCore::text_gen`, which moves with the deck: a page of another document never matches.
    pub generation: u64,
    pub item: usize,
    pub page: u32,
}

/// A read in flight.
#[derive(Debug)]
pub struct Job {
    pub key: PageKey,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub rx: std::sync::mpsc::Receiver<(PageKey, Result<PageText, TextError>)>,
}

/// The displayed page's text layer and its selection. RAM only: dropped with the page, never
/// kept as history.
#[derive(Debug, Default)]
pub struct TextState {
    /// The page the rest belongs to, while a PDF page is displayed and nothing covers it.
    pub key: Option<PageKey>,
    /// When `key` last changed.
    pub since: Option<Instant>,
    /// The pointer has moved since `key` changed: someone may be reaching for the text.
    pub pointer: bool,
    pub job: Option<Job>,
    pub layer: Option<std::sync::Arc<TextLayer>>,
    /// Why the page has no layer, once read.
    pub failed: Option<TextError>,
    /// The press point's char and the drag's end, both chars of `layer`.
    pub anchor: Option<usize>,
    pub selection: Option<(usize, usize)>,
    /// A drag over text is extending the selection (instead of panning).
    pub selecting: bool,
}

impl TextState {
    /// Forget everything about the page, stopping its read.
    pub fn reset(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        *self = Self::default();
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        Some(self.layer.as_ref()?.selection(a, b)).filter(|s| !s.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Hello world" across the top of the page, and "two" on a second line.
    fn layer() -> TextLayer {
        let mut boxes = Vec::new();
        for i in 0..11 {
            let x = 0.1 + i as f32 * 0.05;
            boxes.push((i != 5).then_some([x, 0.10, x + 0.045, 0.14]));
        }
        boxes.push(None); // the line break
        for i in 0..3 {
            let x = 0.1 + i as f32 * 0.05;
            boxes.push(Some([x, 0.20, x + 0.045, 0.24]));
        }
        TextLayer::new(PageText {
            text: "Hello world\ntwo".into(),
            boxes,
        })
    }

    #[test]
    fn a_strict_hit_starts_a_selection_and_blank_paper_doesnt() {
        let l = layer();
        assert_eq!(l.hit(0.12, 0.12), Some(0));
        assert_eq!(l.hit(0.12, 0.5), None, "below the text");
        assert_eq!(l.hit(0.9, 0.12), None, "beyond the line's end");
    }

    #[test]
    fn a_press_near_text_lands_on_the_nearest_letter() {
        let l = layer();
        let reach = (0.02, 0.02);
        assert_eq!(l.hit_near(0.12, 0.12, reach), Some(0), "on a letter");
        assert_eq!(l.hit_near(0.12, 0.085, reach), Some(0), "just above it");
        assert_eq!(
            l.hit_near(0.09, 0.12, reach),
            Some(0),
            "just left of the line"
        );
        assert_eq!(
            l.hit_near(0.12, 0.155, reach),
            Some(0),
            "below the first line"
        );
        assert_eq!(l.hit_near(0.12, 0.185, reach), Some(12), "above the second");
        assert_eq!(
            l.hit_near(0.12, 0.05, reach),
            None,
            "well above: blank paper pans"
        );
        assert_eq!(
            l.hit_near(0.9, 0.12, reach),
            None,
            "well past the line's end"
        );
        assert_eq!(
            l.hit_near(0.12, 0.085, (0.0, 0.0)),
            None,
            "no reach is strict"
        );
    }

    #[test]
    fn reach_follows_the_view_turned_or_not() {
        let place = Placement {
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 800.0,
            turns: 0,
        };
        assert_eq!(place.reach(8.0), (0.02, 0.01));
        let turned = Placement { turns: 1, ..place };
        assert_eq!(
            turned.reach(8.0),
            (0.01, 0.02),
            "page across runs down the screen"
        );
    }

    #[test]
    fn a_drag_snaps_to_the_nearest_char_between_lines_or_off_the_page() {
        let l = layer();
        assert_eq!(l.nearest(0.9, 0.12), Some(10), "past the end of the line");
        assert_eq!(
            l.nearest(0.12, 0.18),
            Some(12),
            "between the lines, nearer the second"
        );
        assert_eq!(
            l.nearest(-1.0, 2.0),
            Some(12),
            "off the page, below the left"
        );
    }

    #[test]
    fn selection_reads_the_same_in_either_direction() {
        let l = layer();
        assert_eq!(l.selection(0, 4), "Hello");
        assert_eq!(l.selection(4, 0), "Hello");
        assert_eq!(l.selection(6, 14), "world\ntwo");
        assert_eq!(
            l.selection(0, 99),
            "Hello world\ntwo",
            "clamped to the text"
        );
    }

    #[test]
    fn combining_marks_stay_with_their_letter() {
        let b = Some([0.1, 0.1, 0.2, 0.2]);
        let l = TextLayer::new(PageText {
            text: "Cafe\u{301}!".into(),
            boxes: vec![b; 6],
        });
        assert_eq!(l.selection(0, 3), "Cafe\u{301}");
        assert_eq!(l.selection(4, 5), "e\u{301}!");
    }

    #[test]
    fn highlights_merge_into_one_rectangle_per_line() {
        let l = layer();
        let h = l.highlights(0, 14);
        assert_eq!(
            h.len(),
            3,
            "{h:?}: 'Hello', 'world' past the space's gap, and 'two'"
        );
        let one = l.highlights(0, 4);
        assert_eq!(one.len(), 1);
        assert!((one[0][0] - 0.1).abs() < 1e-6 && (one[0][2] - 0.345).abs() < 1e-6);
    }

    /// The quadrants match the renderer's: each corner of the page lands on the screen corner
    /// `pb_render`'s corner UVs put it at, and the inverse returns it, at every rotation.
    #[test]
    fn placement_matches_the_renderer_and_inverts() {
        let corners_uv = [
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
            [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]],
        ];
        let screen = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        for turns in 0..4u8 {
            let p = Placement {
                x: -85.0,
                y: 42.0,
                w: 600.0,
                h: 500.0,
                turns,
            };
            for (uv, st) in corners_uv[turns as usize].iter().zip(screen) {
                let (x, y) = p.to_screen(uv[0], uv[1]);
                assert!((x - (p.x + st[0] * p.w)).abs() < 1e-3, "turns {turns}");
                assert!((y - (p.y + st[1] * p.h)).abs() < 1e-3, "turns {turns}");
            }
            let (u, v) = p.to_page(p.to_screen(0.3, 0.7).0, p.to_screen(0.3, 0.7).1);
            assert!(
                (u - 0.3).abs() < 1e-5 && (v - 0.7).abs() < 1e-5,
                "turns {turns}"
            );
        }
    }

    #[test]
    fn reset_stops_the_read_and_forgets_the_page() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (_tx, rx) = std::sync::mpsc::channel();
        let key = PageKey {
            generation: 1,
            item: 0,
            page: 0,
        };
        let mut s = TextState {
            key: Some(key),
            job: Some(Job {
                key,
                cancel: cancel.clone(),
                rx,
            }),
            layer: Some(std::sync::Arc::new(layer())),
            selection: Some((0, 4)),
            ..Default::default()
        };
        assert_eq!(s.selected_text().as_deref(), Some("Hello"));
        s.reset();
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(s.layer.is_none() && s.selection.is_none() && s.key.is_none());
    }
}
