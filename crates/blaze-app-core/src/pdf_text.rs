//! **Selecting a PDF page's own text** (task #182): where the page sits on screen, hit testing,
//! the selected run and its highlights. Pure and platform-neutral. `app_core_impl/pdf_text.rs`
//! decides when to read a page and wires this to the pointer, the clipboard and the panels.
//!
//! Windows and Linux get the layer from `blaze_decode::pdf::text`. The Mac uses PDFKit in its host,
//! with the same model in `mac/BlazePDFText`. Boxes are normalized to the displayed page, top-left
//! origin, so one [`Placement`] maps both the pointer and the highlights, and they can't drift
//! apart at any rotation, zoom or pan.

use std::time::{Duration, Instant};

pub use blaze_decode::pdf::text::{PageText, TextError};

/// How long a page must stay on screen, with the pointer moving over the window, before its text
/// is read: the Mac's settle. Blazing by keyboard never reads any.
pub const SETTLE: Duration = Duration::from_millis(180);

/// How near a letter, in logical pixels, a press still lands on it: the fudge a phone gives a
/// tap near a small link. Text set small on a big page is only a few pixels tall, and a press
/// must not have to find it exactly. Blank paper beyond this still pans.
pub const PRESS_REACH: f32 = 8.0;

/// Where the displayed page is drawn: its rectangle in physical pixels and the viewer's own
/// clockwise quarter turns. The quadrants match `blaze_render::view::Rotation`'s texture mapping.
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

/// A box reaching across more bands than this is kept apart and checked on every hit, so a page of
/// boxes as tall as the page can't index each in every band (4 million entries at the size limit).
const MAX_BAND_SPAN: usize = 8;

/// One page's layer, indexed for the pointer. Built on the reading worker, never on the event
/// loop.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    /// Shared with the Text panel, which shows it whole.
    text: std::sync::Arc<str>,
    chars: Vec<char>,
    boxes: Vec<Option<[f32; 4]>>,
    joins: Vec<bool>,
    /// The page's width over its height, for distances: 1 when unknown.
    aspect: f32,
    /// The chars whose boxes reach into each band of the page's height.
    bands: Vec<Vec<u32>>,
    /// Chars whose boxes span more than [`MAX_BAND_SPAN`] bands.
    tall: Vec<u32>,
}

fn band(y: f32) -> usize {
    ((y * BANDS as f32) as isize).clamp(0, BANDS as isize - 1) as usize
}

impl TextLayer {
    pub fn new(mut page: PageText) -> Self {
        // A box the reader couldn't have made (not finite, inside out, off the page) is dropped
        // here, so nothing downstream meets one.
        for b in &mut page.boxes {
            if b.is_some_and(|b| {
                !b.iter()
                    .all(|v| v.is_finite() && (-0.01..=1.01).contains(v))
                    || b[0] > b[2]
                    || b[1] > b[3]
            }) {
                *b = None;
            }
        }
        let mut bands = vec![Vec::new(); BANDS];
        let mut tall = Vec::new();
        for (i, b) in page.boxes.iter().enumerate() {
            if let Some(b) = b {
                let (from, to) = (band(b[1]), band(b[3]));
                if to - from >= MAX_BAND_SPAN {
                    tall.push(i as u32);
                } else {
                    for slot in &mut bands[from..=to] {
                        slot.push(i as u32);
                    }
                }
            }
        }
        let chars: Vec<char> = page.text.chars().collect();
        let aspect = if page.aspect.is_finite() && page.aspect > 0.0 {
            page.aspect
        } else {
            1.0
        };
        Self {
            text: page.text.into(),
            chars,
            boxes: page.boxes,
            joins: page.joins,
            aspect,
            bands,
            tall,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The whole text, shared rather than copied.
    pub fn shared_text(&self) -> std::sync::Arc<str> {
        self.text.clone()
    }

    /// Char `i`'s box on the page, if it has one.
    pub fn char_box(&self, i: usize) -> Option<[f32; 4]> {
        self.boxes.get(i).copied().flatten()
    }

    /// The chars whose boxes may hold a point at `v`: its band's and the tall ones.
    fn near_band(&self, v: f32) -> impl Iterator<Item = usize> + '_ {
        self.bands[band(v)]
            .iter()
            .chain(&self.tall)
            .map(|&i| i as usize)
    }

    /// The char under a page point: a strict hit, so blank paper and pictures stay for panning.
    pub fn hit(&self, u: f32, v: f32) -> Option<usize> {
        if !(0.0..=1.0).contains(&v) {
            return None;
        }
        self.near_band(v)
            .filter(|&i| {
                self.char_box(i)
                    .is_some_and(|b| u >= b[0] && u <= b[2] && v >= b[1] && v <= b[3])
            })
            .min()
    }

    /// The char a press at a page point starts on: one under it, else the nearest within `reach`
    /// (page units across, down), as a phone takes a tap near a small link. Blank paper beyond
    /// the reach stays for panning.
    pub fn hit_near(&self, u: f32, v: f32, reach: (f32, f32)) -> Option<usize> {
        if let Some(i) = self.hit(u, v) {
            return Some(i);
        }
        let (ru, rv) = reach;
        if !(ru > 0.0 && rv > 0.0) || !(-rv..=1.0 + rv).contains(&v) {
            return None;
        }
        let mut best: Option<(f32, usize)> = None;
        let rows = self.bands[band(v - rv)..=band(v + rv)].iter().flatten();
        for &i in rows.chain(&self.tall) {
            let i = i as usize;
            let Some(b) = self.char_box(i) else { continue };
            let dx = (b[0] - u).max(u - b[2]).max(0.0) / ru;
            let dy = (b[1] - v).max(v - b[3]).max(0.0) / rv;
            let d = dx * dx + dy * dy;
            if d <= 1.0 && best.is_none_or(|(bd, bi)| d < bd || (d == bd && i < bi)) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// The char nearest a page point, for the end of a drag that strays between lines or off the
    /// page, by distance on the page as drawn (across counts by the page's width, down by its
    /// height). Searches outward from the point's band. `None` only for a layer with no boxes.
    pub fn nearest(&self, u: f32, v: f32) -> Option<usize> {
        if let Some(i) = self.hit(u, v) {
            return Some(i);
        }
        let a = self.aspect;
        let mut best: Option<(f32, usize)> = None;
        let consider = |i: usize, best: &mut Option<(f32, usize)>| {
            let Some(b) = self.char_box(i) else { return };
            let dx = (b[0] - u).max(u - b[2]).max(0.0) * a;
            let dy = (b[1] - v).max(v - b[3]).max(0.0);
            let d = dx * dx + dy * dy;
            if best.is_none_or(|(bd, bi)| d < bd || (d == bd && i < bi)) {
                *best = Some((d, i));
            }
        };
        for &i in &self.tall {
            consider(i as usize, &mut best);
        }
        let home = band(v) as isize;
        for k in 0..BANDS as isize {
            // No unvisited band is nearer than its edge.
            if k > 0 {
                let edge = (k - 1) as f32 / BANDS as f32;
                let gap = ((v - (home as f32 + 0.5) / BANDS as f32).abs() - 0.5 / BANDS as f32)
                    .max(0.0)
                    .max(edge);
                if best.is_some_and(|(bd, _)| gap * gap > bd) {
                    break;
                }
            }
            let rows = if k == 0 {
                [home, -1]
            } else {
                [home - k, home + k]
            };
            for row in rows {
                if (0..BANDS as isize).contains(&row) {
                    for &i in &self.bands[row as usize] {
                        consider(i as usize, &mut best);
                    }
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// Chars `a` to `b`, in either order, widened so neither end splits a glyph or a grapheme.
    fn span(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let last = self.chars.len().checked_sub(1)?;
        let (mut lo, mut hi) = (a.min(b).min(last), a.max(b).min(last));
        let joins = |i: usize| self.joins.get(i).copied().unwrap_or(false);
        while lo > 0 && joins(lo) {
            lo -= 1;
        }
        while hi < last && joins(hi + 1) {
            hi += 1;
        }
        Some((lo, hi))
    }

    /// The selected text, chars `a` to `b` in either order, whole glyphs and graphemes.
    pub fn selection(&self, a: usize, b: usize) -> String {
        self.span(a, b)
            .map(|(lo, hi)| self.chars[lo..=hi].iter().collect())
            .unwrap_or_default()
    }

    /// Whether chars `a` to `b` hold anything but whitespace, without copying them.
    pub fn has_text(&self, a: usize, b: usize) -> bool {
        self.span(a, b)
            .is_some_and(|(lo, hi)| self.chars[lo..=hi].iter().any(|c| !c.is_whitespace()))
    }

    /// The selection's boxes, merged into one rectangle per run on a line (or down a column, for
    /// text set vertically), in page coordinates.
    pub fn highlights(&self, a: usize, b: usize) -> Vec<[f32; 4]> {
        let Some((lo, hi)) = self.span(a, b) else {
            return Vec::new();
        };
        let mut out: Vec<[f32; 4]> = Vec::new();
        // The char before, while the run continues: a break or a gutter (no box) ends it, and each
        // char is compared with its neighbour, never with the run grown so far.
        let mut prev: Option<[f32; 4]> = None;
        for i in lo..=hi {
            let Some(r) = self.char_box(i) else {
                prev = None;
                continue;
            };
            if let (Some(p), Some(last)) = (prev, out.last_mut()) {
                let (pw, rw) = (p[2] - p[0], r[2] - r[0]);
                let (ph, rh) = (p[3] - p[1], r[3] - r[1]);
                // Across: centres level, and the boxes touch or nearly.
                let level = ((p[1] + p[3]) - (r[1] + r[3])).abs() / 2.0 < ph.max(rh) * 0.3;
                let beside = (r[0] - p[2]).max(p[0] - r[2]) < rw.max(rh);
                // Down (text set vertically): centres in line, the boxes touch or nearly.
                let aligned = ((p[0] + p[2]) - (r[0] + r[2])).abs() / 2.0 < pw.max(rw) * 0.3;
                let below = (r[1] - p[3]).max(p[1] - r[3]) < rh.max(rw);
                if (level && beside) || (aligned && below && !level) {
                    *last = [
                        last[0].min(r[0]),
                        last[1].min(r[1]),
                        last[2].max(r[2]),
                        last[3].max(r[3]),
                    ];
                    prev = Some(r);
                    continue;
                }
            }
            out.push(r);
            prev = Some(r);
        }
        out
    }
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

/// Which reader reads a page's text: an A/B seam, measured (`PB_PERF`, `--metrics`,
/// `blaze-decode`'s `pdf_text_bench`). The helper process is the default (owner, 2026-12-17): nothing
/// a file does can end the viewer, for about 0.3 ms a page. `PB_PDF_TEXT=inprocess` reads here
/// instead, for measuring and development.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    InProcess,
    Helper,
}

impl Reader {
    /// The reader `PB_PDF_TEXT` picks, read once. Unit tests read in-process: a test binary can't
    /// serve as the helper.
    pub fn chosen() -> Self {
        if cfg!(test) {
            return Reader::InProcess;
        }
        static CHOSEN: std::sync::OnceLock<Reader> = std::sync::OnceLock::new();
        *CHOSEN.get_or_init(|| match std::env::var("PB_PDF_TEXT").as_deref() {
            Ok("inprocess") => Reader::InProcess,
            _ => Reader::Helper,
        })
    }

    /// The `--metrics` stage this reader's reads are timed under.
    pub fn stage(self) -> &'static str {
        match self {
            Reader::InProcess => "pdf-text (in-process)",
            Reader::Helper => "pdf-text (helper)",
        }
    }
}

/// What one read cost, for the A/B between readers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadTiming {
    pub reader: Reader,
    /// Reading the file, or taking the page deck's buffer.
    pub bytes: Duration,
    /// The read itself (in the helper, as the helper measured it).
    pub read: Duration,
    /// Starting the helper, when this read had to.
    pub spawn: Option<Duration>,
    /// Sending the helper its request, and the document when it was new to it.
    pub send: Duration,
    /// Bytes of document sent to the helper.
    pub sent: usize,
    /// The helper failed (couldn't start, crashed, hung, answered wrongly), as opposed to reading
    /// the page and finding it unreadable.
    pub failed: bool,
    /// The helper was asked to read: the file was read and the helper was free. A read that
    /// failed before that never touched the helper, so it doesn't count as the helper's use.
    pub contacted: bool,
}

/// What a read sends back: the page it was for, its layer (built on the worker), and its cost.
pub type JobResult = (PageKey, Result<TextLayer, TextError>, ReadTiming);

/// The helper process, shared by reads one at a time (Windows and Linux). Kept for the session: a page turn
/// doesn't end it, and teardown does.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
#[derive(Clone, Debug)]
pub struct SharedHelper(
    pub std::sync::Arc<std::sync::Mutex<blaze_decode::pdf::text_helper::Helper>>,
);

/// How long a stopped read may take to finish before it is abandoned: well past the reader's own
/// five-second budget.
pub const ABANDON: Duration = Duration::from_secs(10);

/// How long a read may run before its page is given up on: a file that never finishes loading,
/// such as one on a stalled network share. The reader's own limits end every other kind well
/// before this.
pub const JOB_LIMIT: Duration = Duration::from_secs(20);

/// The most reading threads alive at once: the displayed page's read and one that was given up on
/// and hasn't ended yet. Past it the next read waits for one to end ([`Worker::enter`]): each holds
/// a document and a 16 MiB stack, and a share that stops answering mustn't leave one per page.
pub const MAX_WORKERS: usize = 2;

/// How often a read waiting for a reading thread to end tries again.
pub const WORKER_RETRY: Duration = Duration::from_millis(250);

/// A live reading thread, counted from before it starts until its last line runs (the count is
/// [`TextState::workers`], kept across pages). Dropping it, as the thread ends or its start fails,
/// frees the place.
#[derive(Debug)]
pub struct Worker(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Worker {
    /// A place for one more reading thread, unless [`MAX_WORKERS`] are alive.
    pub fn enter(count: &std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Option<Self> {
        use std::sync::atomic::Ordering;
        count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_WORKERS).then_some(n + 1)
            })
            .ok()
            .map(|_| Self(std::sync::Arc::clone(count)))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// The longest a present is held for the overlay to redraw a moved highlight: a shell that
/// stopped reporting must never freeze the picture.
pub const OVERLAY_WAIT: Duration = Duration::from_millis(100);

/// How long an unused helper process is kept, holding the last document it read.
pub const HELPER_IDLE: Duration = Duration::from_secs(30);

/// A read in flight.
#[derive(Debug)]
pub struct Job {
    pub key: PageKey,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub rx: std::sync::mpsc::Receiver<JobResult>,
    /// When it started.
    pub started: Instant,
    /// When it was told to stop, for [`ABANDON`].
    pub stopped: Option<Instant>,
}

/// The displayed page's text layer and its selection. RAM only: dropped with the page, never
/// kept as history.
#[derive(Debug, Default)]
pub struct TextState {
    /// The page the rest belongs to, while a PDF page is displayed and nothing covers it.
    pub key: Option<PageKey>,
    /// When `key` last changed.
    pub since: Option<Instant>,
    /// The pointer has moved over the page since `key` changed: someone may be reaching for its
    /// text.
    pub pointer: bool,
    pub job: Option<Job>,
    /// A read that was cancelled and hasn't finished yet. No other starts until it has: there is
    /// never more than one reading thread, however fast pages turn.
    pub draining: Option<Job>,
    pub layer: Option<std::sync::Arc<TextLayer>>,
    /// Why the page has no layer, once read.
    pub failed: Option<TextError>,
    /// The press point's char and the drag's end, both chars of `layer`.
    pub anchor: Option<usize>,
    pub selection: Option<(usize, usize)>,
    /// A drag over text is extending the selection (instead of panning).
    pub selecting: bool,
    /// The Text tab was open last tick: opening it reads the page at once, while paging with it
    /// open waits for the settle like the pointer does.
    pub text_tab: bool,
    /// Where the page was drawn when the cursor was last decided, so a zoom or turn under a still
    /// pointer updates it.
    pub cursor_place: Option<Placement>,
    /// The helper process, once one has been used.
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
    pub helper: Option<SharedHelper>,
    /// Reading threads alive, this page's and any given up on ([`Worker`]). Kept across pages.
    pub workers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// The page's read is waiting for a reading thread to end ([`MAX_WORKERS`]).
    pub at_capacity: bool,
    /// The highlight the shell's overlay shows, as it last reported (`None` until a shell
    /// reports: then nothing waits on it). Kept across pages: it is the overlay's.
    pub overlay_drawn: Option<Option<HighlightSig>>,
    /// Since when a present has been held for the overlay to catch up ([`OVERLAY_WAIT`]). Kept
    /// across pages too, so paging faster than the wait can't restart it.
    pub overlay_wait: Option<Instant>,
    /// When the helper last read a page, for [`HELPER_IDLE`].
    pub helper_used: Option<Instant>,
}

impl TextState {
    /// Forget the page, stopping its read. A read still running is kept until it finishes, so a
    /// new one waits for it.
    pub fn reset(&mut self) {
        if let Some(mut job) = self.job.take() {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            job.stopped = Some(Instant::now());
            self.draining = Some(job);
        }
        let draining = self.draining.take();
        let text_tab = self.text_tab;
        let helper_used = self.helper_used;
        let workers = std::sync::Arc::clone(&self.workers);
        let overlay_drawn = self.overlay_drawn;
        let overlay_wait = self.overlay_wait;
        #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
        let helper = self.helper.take();
        *self = Self {
            draining,
            text_tab,
            helper_used,
            workers,
            overlay_drawn,
            overlay_wait,
            #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
            helper,
            ..Self::default()
        };
    }

    /// Forget everything, a read in flight included (it is told to stop): the app is closing or
    /// the session is being cleared.
    pub fn clear(&mut self) {
        for job in [self.job.take(), self.draining.take()]
            .into_iter()
            .flatten()
        {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        *self = Self::default();
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let layer = self.layer.as_ref()?;
        layer.has_text(a, b).then(|| layer.selection(a, b))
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
            ..Default::default()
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

    /// The adapter marks which chars can't be parted from the one before: a letter's marks, a
    /// ligature's letters. A selection takes them whole from either end, and so does its tint.
    #[test]
    fn a_selection_never_splits_a_glyph_or_grapheme() {
        let b = |x: f32| Some([x, 0.1, x + 0.1, 0.2]);
        // "Cafe" + combining acute, then the "fi" of one ligature glyph, then "!".
        let l = TextLayer::new(PageText {
            text: "Cafe\u{301}fi!".into(),
            boxes: vec![
                b(0.0),
                b(0.1),
                b(0.2),
                b(0.3),
                b(0.3),
                b(0.4),
                b(0.4),
                b(0.5),
            ],
            joins: vec![false, false, false, false, true, false, true, false],
            ..Default::default()
        });
        assert_eq!(
            l.selection(0, 3),
            "Cafe\u{301}",
            "ending on the e takes its accent"
        );
        assert_eq!(
            l.selection(4, 7),
            "e\u{301}fi!",
            "starting on the accent takes its e"
        );
        assert_eq!(
            l.selection(0, 5),
            "Cafe\u{301}fi",
            "half a ligature is all of it"
        );
        assert_eq!(l.highlights(5, 5).len(), 1);
        assert!(l.has_text(5, 5));
    }

    #[test]
    fn nothing_but_spaces_is_no_selection() {
        let b = Some([0.1, 0.1, 0.2, 0.2]);
        let l = TextLayer::new(PageText {
            text: "a  b".into(),
            boxes: vec![b; 4],
            ..Default::default()
        });
        assert!(!l.has_text(1, 2));
        assert!(l.has_text(0, 2));
    }

    /// On a page twice as tall as wide, a fifth of the width across is nearer than three twentieths
    /// of the height down.
    #[test]
    fn nearest_measures_the_page_as_drawn() {
        let boxes = vec![Some([0.5, 0.28, 0.55, 0.32]), Some([0.28, 0.45, 0.32, 0.5])];
        let page = |aspect| PageText {
            text: "ab".into(),
            boxes: boxes.clone(),
            aspect,
            ..Default::default()
        };
        assert_eq!(
            TextLayer::new(page(0.5)).nearest(0.3, 0.3),
            Some(0),
            "0.1 of the height across"
        );
        assert_eq!(
            TextLayer::new(page(1.0)).nearest(0.3, 0.3),
            Some(1),
            "on a square page, down is nearer"
        );
    }

    /// Boxes as tall as the page are checked on every hit rather than indexed in every band.
    #[test]
    fn tall_boxes_are_found_without_filling_the_index() {
        let l = TextLayer::new(PageText {
            text: "|".into(),
            boxes: vec![Some([0.4, 0.0, 0.6, 1.0])],
            ..Default::default()
        });
        assert!(l.bands.iter().all(Vec::is_empty));
        assert_eq!(l.hit(0.5, 0.9), Some(0));
        assert_eq!(l.nearest(0.9, 0.1), Some(0));
    }

    /// Vertical text tints as one column, not a box per letter.
    #[test]
    fn highlights_follow_a_column_of_vertical_text() {
        let boxes = (0..4)
            .map(|i| Some([0.5, 0.1 + i as f32 * 0.05, 0.53, 0.15 + i as f32 * 0.05]))
            .collect();
        let l = TextLayer::new(PageText {
            text: "abcd".into(),
            boxes,
            ..Default::default()
        });
        assert_eq!(l.highlights(0, 3).len(), 1);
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
    /// `blaze_render`'s corner UVs put it at, and the inverse returns it, at every rotation.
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
                started: Instant::now(),
                stopped: None,
            }),
            layer: Some(std::sync::Arc::new(layer())),
            selection: Some((0, 4)),
            ..Default::default()
        };
        assert_eq!(s.selected_text().as_deref(), Some("Hello"));
        s.reset();
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(s.layer.is_none() && s.selection.is_none() && s.key.is_none());
        assert!(
            s.draining.is_some(),
            "the stopped read is waited for, not orphaned"
        );
        s.clear();
        assert!(s.draining.is_none());
    }
}
