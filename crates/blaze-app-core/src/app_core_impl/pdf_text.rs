//! **PDF text selection** — the `AppCore` half of [`crate::pdf_text`] (task #182; the two-halves
//! rule in `docs/where-code-goes.md`): when to read the displayed page's text, and how the
//! pointer, the clipboard, the context menu and the Text panel use it.
//!
//! A page's text is read on a worker only once someone may reach for it: the pointer has moved
//! over the page and it has stayed [`SETTLE`](crate::pdf_text::SETTLE), or the Text tab is open
//! (at once when it opens, after the settle when paging with it open). Blazing through a folder
//! of documents reads nothing, and there is never more than one reading thread: a read the page
//! turned away from is told to stop and waited for. Windows and Linux use this reader. The Mac selects with
//! PDFKit in its host, so there this state stays empty.

use super::*;
use crate::pdf_text::{PageKey, Placement, TextLayer};

/// `PB_TEXT_DIAG=1`: one stderr line per key change, read, result and press. Counts and
/// geometry only, never the text (privacy: no record of what was viewed).
fn diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PB_TEXT_DIAG").is_some_and(|v| v == "1"))
}

/// The reading thread's stack. The reader bounds its own recursion; this is room to spare.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
const WORKER_STACK: usize = 16 << 20;

impl AppCore {
    /// The displayed page a text layer would belong to: a drawn PDF page (not a lock card) that no
    /// Export preview covers.
    pub fn pdf_text_key(&self) -> Option<PageKey> {
        let item = self.displayed_item?;
        let drawn = self.current.as_ref().is_some_and(|m| m.pages.is_some());
        let covered = self.export.preview.last_target.is_some();
        (drawn && !covered).then(|| PageKey {
            generation: self.text_gen,
            item,
            page: self.source.page(item).unwrap_or(0),
        })
    }

    /// The layer, only while it belongs to the page on screen now. Between a page turn and the
    /// next tick the old page's layer is still held; nothing may hit, tint or copy it.
    fn text_layer(&self) -> Option<&Arc<TextLayer>> {
        let key = self.pdf_text.key?;
        if Some(key) != self.pdf_text_key() {
            return None;
        }
        self.pdf_text.layer.as_ref()
    }

    /// Where the displayed page is drawn, for the pointer and the highlights alike: the
    /// renderer's placement, or before it has a texture (and headless), the same view math on
    /// the decoded page's size.
    pub fn pdf_placement(&self) -> Option<Placement> {
        let (x, y, w, h, turns) = match self.video_placement() {
            Some(p) => p,
            None => {
                let (meta, fit) = (self.current.as_ref()?, self.fit?);
                let (w, h) = self.content_insets.content(fit.max_width, fit.max_height);
                let p = self.view.placement(meta.w, meta.h, w, h);
                let [left, top] = self.content_insets.origin();
                (p.x + left, p.y + top, p.w, p.h, self.view_turns())
            }
        };
        (w > 0.0 && h > 0.0).then_some(Placement { x, y, w, h, turns })
    }

    /// The viewer's clockwise quarter turns.
    fn view_turns(&self) -> u8 {
        match self.view.rotation {
            Rotation::R0 => 0,
            Rotation::R90 => 1,
            Rotation::R180 => 2,
            Rotation::R270 => 3,
        }
    }

    /// How far a press may land from text and still start on it, in physical pixels.
    fn press_reach(&self) -> f32 {
        crate::pdf_text::PRESS_REACH * self.viewport.scale_factor.max(1.0)
    }

    /// Each tick: follow the displayed page, read its text once someone may reach for it, and
    /// land a finished read. A result for any page but the displayed one is dropped.
    pub(super) fn tick_pdf_text(&mut self, now: Instant) {
        if !cfg!(any(
            windows,
            all(target_os = "linux", feature = "linux-pdf")
        )) {
            return;
        }
        use std::sync::mpsc::TryRecvError;
        self.retire_idle_pdf_text_helper(now);
        if let Some(stopping) = &self.pdf_text.draining {
            // A stopped read normally ends within its budget. One that doesn't is abandoned
            // ABANDON after it was told to stop: one stuck read must not leave every later page
            // without text.
            let since = stopping.stopped.unwrap_or(stopping.started);
            let stuck = now.saturating_duration_since(since) > crate::pdf_text::ABANDON;
            if stuck || !matches!(stopping.rx.try_recv(), Err(TryRecvError::Empty)) {
                if stuck && diag() {
                    eprintln!("pdf-text: abandoned a read that wouldn't stop");
                }
                self.pdf_text.draining = None;
            }
        }
        let key = self.pdf_text_key();
        if key != self.pdf_text.key {
            if diag() {
                eprintln!("pdf-text: page {key:?}");
            }
            self.pdf_text.reset();
            self.pdf_text.key = key;
            self.pdf_text.since = key.map(|_| now);
            self.refresh_cursor();
        }
        // Somebody chose the Text tool. One that a layout put there reads no page by itself.
        let text_tab =
            self.tool_up(crate::tools::Tool::Text) == Some(crate::tools::Shown::ByCommand);
        let opened_tab = text_tab && !self.pdf_text.text_tab;
        self.pdf_text.text_tab = text_tab;
        let Some(key) = key else { return };
        if let Some(job) = &self.pdf_text.job {
            match job.rx.try_recv() {
                Ok((k, result, timing)) if k == key => {
                    let started = self.pdf_text.job.take().map(|j| j.started);
                    if timing.reader == crate::pdf_text::Reader::Helper && timing.contacted {
                        self.pdf_text.helper_used = Some(now);
                    }
                    self.record_pdf_text_read(started, &timing);
                    if diag() {
                        match &result {
                            Ok(l) => eprintln!("pdf-text: read {} chars", l.text().chars().count()),
                            Err(e) => eprintln!("pdf-text: no layer ({e:?})"),
                        }
                    }
                    match result {
                        Ok(layer) => self.pdf_text.layer = Some(Arc::new(layer)),
                        Err(e) => self.pdf_text.failed = Some(e),
                    }
                    self.refresh_cursor();
                    self.emit_panels_changed();
                }
                Ok(_) | Err(TryRecvError::Disconnected) => self.pdf_text.job = None,
                Err(TryRecvError::Empty)
                    if now.saturating_duration_since(job.started) > crate::pdf_text::JOB_LIMIT =>
                {
                    // A file that never finishes loading: the page goes without text rather than
                    // being polled for ever. Its thread is told to stop and keeps its place in
                    // the count until it does.
                    if diag() {
                        eprintln!("pdf-text: gave up on a read that never finished");
                    }
                    if let Some(job) = self.pdf_text.job.take() {
                        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    self.pdf_text.failed = Some(crate::pdf_text::TextError::Unreadable);
                    self.refresh_cursor();
                    self.emit_panels_changed();
                }
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if self.pdf_text.layer.is_some() {
            // A zoom, pan or turn under a still pointer can move text under it, or away.
            let place = self.pdf_placement();
            if place != self.pdf_text.cursor_place {
                self.pdf_text.cursor_place = place;
                self.refresh_cursor();
            }
            return;
        }
        if self.pdf_text.failed.is_some() || self.pdf_text.draining.is_some() {
            return;
        }
        let settled = self
            .pdf_text
            .since
            .is_some_and(|t| now.saturating_duration_since(t) >= crate::pdf_text::SETTLE);
        if opened_tab || (settled && (self.pdf_text.pointer || text_tab)) {
            if diag() {
                eprintln!("pdf-text: reading (text tab {text_tab})");
            }
            self.start_pdf_text(key);
        }
    }

    /// Time a landed read: request to landed into `--metrics` under its reader, and with
    /// `PB_PERF` a line with its parts. Durations and sizes only.
    fn record_pdf_text_read(
        &mut self,
        started: Option<Instant>,
        timing: &crate::pdf_text::ReadTiming,
    ) {
        let Some(started) = started else { return };
        let landed = started.elapsed();
        self.metrics.record(timing.reader.stage(), landed);
        if crate::perf::env_enabled() {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            eprintln!(
                "perf: {}: {:.1} ms request to landed (file {:.1}, read {:.1}, helper start {}, send {:.1} of {} KB){}",
                timing.reader.stage(),
                ms(landed),
                ms(timing.bytes),
                ms(timing.read),
                timing.spawn.map_or("-".to_owned(), |d| format!("{:.1}", ms(d))),
                ms(timing.send),
                timing.sent / 1024,
                if timing.failed { ", the helper failed" } else { "" },
            );
        }
    }

    /// When the tick must run next for the page's text: polling a read in flight or one being
    /// stopped, or the end of the settle.
    pub(super) fn pdf_text_wake(&self, now: Instant) -> Option<Instant> {
        let s = &self.pdf_text;
        if s.job.is_some() || s.draining.is_some() {
            return Some(now + Duration::from_millis(16));
        }
        if s.at_capacity && s.key.is_some() && s.layer.is_none() && s.failed.is_none() {
            return Some(now + crate::pdf_text::WORKER_RETRY);
        }
        // An idle helper's retirement, retried a second later if the helper was busy.
        let retire = s
            .helper_used
            .map(|t| (t + crate::pdf_text::HELPER_IDLE).max(now + Duration::from_secs(1)));
        let waiting =
            s.key.is_some() && s.layer.is_none() && s.failed.is_none() && (s.pointer || s.text_tab);
        let settle = waiting
            .then(|| s.since.map(|t| t + crate::pdf_text::SETTLE))
            .flatten();
        match (settle, retire) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Read the page on a worker, which also indexes it. The bytes are the original file's
    /// (`pdf_bytes`, shared for a page deck), and only passwords proven this session are tried.
    fn start_pdf_text(&mut self, key: PageKey) {
        #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
        {
            use crate::pdf_text::{ReadTiming, Reader, SharedHelper, TextError, Worker};
            use std::sync::atomic::AtomicBool;
            // A place for the thread first: past MAX_WORKERS the read waits for one to end.
            let Some(worker) = Worker::enter(&self.pdf_text.workers) else {
                if diag() && !self.pdf_text.at_capacity {
                    eprintln!("pdf-text: waiting for a reading thread to end");
                }
                self.pdf_text.at_capacity = true;
                return;
            };
            self.pdf_text.at_capacity = false;
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = std::sync::mpsc::channel::<crate::pdf_text::JobResult>();
            let source = Arc::clone(&self.source);
            let flag = Arc::clone(&cancel);
            // The A/B seam: the helper when chosen and this executable can be found, else here.
            let helper = match Reader::chosen() {
                Reader::Helper => match self.pdf_text_helper() {
                    Some(h) => {
                        self.pdf_text.helper_used = Some(Instant::now());
                        Some(h)
                    }
                    // Chosen and not to be had: no text, never a silent fall back to reading
                    // here, which the choice was made to avoid.
                    None => {
                        self.pdf_text.failed = Some(TextError::Unreadable);
                        return;
                    }
                },
                Reader::InProcess => None,
            };
            let spawned = std::thread::Builder::new()
                .name("pdf-text".into())
                .stack_size(WORKER_STACK)
                .spawn(move || {
                    // Counted until this thread's last line, whatever it ends on.
                    let _worker = worker;
                    let reader = if helper.is_some() {
                        Reader::Helper
                    } else {
                        Reader::InProcess
                    };
                    let mut timing = ReadTiming {
                        reader,
                        bytes: Duration::ZERO,
                        read: Duration::ZERO,
                        spawn: None,
                        send: Duration::ZERO,
                        sent: 0,
                        failed: false,
                        contacted: false,
                    };
                    let t = Instant::now();
                    let bytes = crate::pdf::pdf_bytes_until(source.as_ref(), key.item, &flag);
                    timing.bytes = t.elapsed();
                    let result = match (bytes, helper) {
                        (Err(_), _) => Err(TextError::Unreadable),
                        (Ok(bytes), Some(SharedHelper(helper))) => {
                            let mut helper = helper
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            // One deadline for the whole read, its password retry included.
                            let deadline = blaze_decode::pdf::text_helper::deadline();
                            timing.contacted = true;
                            // First without passwords: only a document that needs one is sent
                            // them, and only those proven this session, wiped when done.
                            let (mut result, t) =
                                helper.read(&bytes, key.page, &[], &flag, deadline);
                            timing.read = t.read;
                            timing.spawn = t.spawn;
                            timing.send = t.send;
                            timing.sent = t.sent;
                            timing.failed = t.failed;
                            if matches!(result, Err(TextError::Locked | TextError::NotAllowed)) {
                                let mut proven: Vec<zeroize::Zeroizing<String>> = Vec::new();
                                if let Some(cache) = source
                                    .document_passwords()
                                    .and_then(std::sync::OnceLock::get)
                                {
                                    cache.try_each(&mut |pw| {
                                        proven.push(zeroize::Zeroizing::new(pw.to_owned()));
                                        false
                                    });
                                }
                                if !proven.is_empty() {
                                    let (again, t) =
                                        helper.read(&bytes, key.page, &proven, &flag, deadline);
                                    result = again;
                                    timing.read += t.read;
                                    timing.send += t.send;
                                    timing.failed |= t.failed;
                                }
                            }
                            result.map(TextLayer::new)
                        }
                        (Ok(bytes), None) => {
                            let cache = source
                                .document_passwords()
                                .and_then(std::sync::OnceLock::get)
                                .cloned();
                            let passwords = |try_one: &mut dyn FnMut(&str) -> bool| {
                                if let Some(cache) = &cache {
                                    cache.try_each(try_one);
                                }
                            };
                            let t = Instant::now();
                            let result = blaze_decode::pdf::text::page_text(
                                bytes, key.page, flag, &passwords,
                            );
                            timing.read = t.elapsed();
                            result.map(TextLayer::new)
                        }
                    };
                    let _ = tx.send((key, result, timing));
                });
            match spawned {
                Ok(_) => {
                    self.pdf_text.job = Some(crate::pdf_text::Job {
                        key,
                        cancel,
                        rx,
                        started: Instant::now(),
                        stopped: None,
                    })
                }
                Err(_) => self.pdf_text.failed = Some(TextError::Unreadable),
            }
        }
        #[cfg(not(any(windows, all(target_os = "linux", feature = "linux-pdf"))))]
        let _ = key;
    }

    /// End a helper unused for [`HELPER_IDLE`](crate::pdf_text::HELPER_IDLE), and with it the
    /// document it holds. Never waits: a helper busy with a read (its lock held) is left to it.
    /// A read still loading its file doesn't hold the helper, so it doesn't keep the last
    /// document alive; it starts a helper again when it gets there.
    fn retire_idle_pdf_text_helper(&mut self, now: Instant) {
        #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
        {
            let idle = self
                .pdf_text
                .helper_used
                .is_some_and(|t| now.saturating_duration_since(t) > crate::pdf_text::HELPER_IDLE);
            if idle {
                if let Some(helper) = &self.pdf_text.helper {
                    let locked = match helper.0.try_lock() {
                        Ok(h) => Some(h),
                        Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner()),
                        Err(std::sync::TryLockError::WouldBlock) => None,
                    };
                    if let Some(mut helper) = locked {
                        helper.stop();
                        self.pdf_text.helper_used = None;
                    }
                }
            }
        }
        #[cfg(not(any(windows, all(target_os = "linux", feature = "linux-pdf"))))]
        let _ = now;
    }

    /// The session's helper process, made on first use: this executable, started with
    /// `--pdf-text-helper`. `None` when the executable can't be found.
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
    fn pdf_text_helper(&mut self) -> Option<crate::pdf_text::SharedHelper> {
        if self.pdf_text.helper.is_none() {
            let exe = std::env::current_exe().ok()?;
            let helper =
                blaze_decode::pdf::text_helper::Helper::new(exe, vec!["--pdf-text-helper".into()]);
            self.pdf_text.helper = Some(crate::pdf_text::SharedHelper(Arc::new(
                std::sync::Mutex::new(helper),
            )));
        }
        self.pdf_text.helper.clone()
    }

    /// The char a press at the pointer would start on: under it, or within
    /// [`PRESS_REACH`](crate::pdf_text::PRESS_REACH) of it.
    pub(super) fn pdf_text_hit(&self) -> Option<usize> {
        let layer = self.text_layer()?;
        let place = self.pdf_placement()?;
        let [x, y] = self.last_cursor?;
        let (u, v) = place.to_page(x, y);
        layer.hit_near(u, v, place.reach(self.press_reach()))
    }

    /// The pointer moved. Over the page, someone may reach for its text; a drag over it extends
    /// the selection to the nearest char.
    pub(super) fn pdf_text_pointer_moved(&mut self, x: f32, y: f32) {
        // Only over a PDF page: a photo's pointer moves cost nothing here.
        if !cfg!(any(
            windows,
            all(target_os = "linux", feature = "linux-pdf")
        )) || self.pdf_text.key.is_none()
        {
            return;
        }
        let Some(place) = self.pdf_placement() else {
            return;
        };
        let (u, v) = place.to_page(x, y);
        if !self.pdf_text.pointer {
            let (ru, rv) = place.reach(self.press_reach());
            self.pdf_text.pointer = (-ru..=1.0 + ru).contains(&u) && (-rv..=1.0 + rv).contains(&v);
        }
        if !self.pdf_text.selecting {
            return;
        }
        let (Some(layer), Some(anchor)) = (self.text_layer().cloned(), self.pdf_text.anchor) else {
            return;
        };
        // The shell redraws the highlight when it changes (`pdf_text_highlight_sig`): drawing here
        // too would present a frame with the old one first.
        if let Some(end) = layer.nearest(u, v) {
            self.pdf_text.selection = Some((anchor, end));
        }
    }

    /// A press over the picture: on or near text, without Alt, it starts a selection instead of a
    /// pan (`true`). Anywhere, it clears the selection there was.
    pub(super) fn pdf_text_press(&mut self) -> bool {
        if !cfg!(any(
            windows,
            all(target_os = "linux", feature = "linux-pdf")
        )) {
            return false;
        }
        self.pdf_text.anchor = None;
        self.pdf_text.selecting = false;
        self.pdf_text.selection = None;
        if self.mods.alt {
            return false;
        }
        let hit = self.pdf_text_hit();
        if diag() {
            eprintln!(
                "pdf-text: press at {:?} on {:?}, layer {}, hit {hit:?}",
                self.last_cursor,
                self.pdf_placement(),
                self.text_layer().is_some()
            );
        }
        let Some(hit) = hit else {
            return false;
        };
        self.pdf_text.anchor = Some(hit);
        self.pdf_text.selecting = true;
        true
    }

    /// The button came up, or focus went: a selecting drag ends, keeping what it selected.
    pub(super) fn pdf_text_release(&mut self) {
        self.pdf_text.selecting = false;
    }

    /// Whether the pointer should be an I-beam: near the page's text, or selecting.
    pub(super) fn pdf_text_cursor(&self) -> bool {
        self.pdf_text.selecting || (!self.mods.alt && self.pdf_text_hit().is_some())
    }

    /// The selection's rectangles on screen, in physical pixels, for the shell to tint.
    pub fn pdf_text_highlights(&self) -> Vec<[f32; 4]> {
        let (Some((a, b)), Some(layer), Some(place)) = (
            self.pdf_text.selection,
            self.text_layer(),
            self.pdf_placement(),
        ) else {
            return Vec::new();
        };
        layer
            .highlights(a, b)
            .into_iter()
            .map(|r| place.rect_to_screen(r))
            .collect()
    }

    /// What the selection's highlight shows now, without building it: `None` with nothing
    /// selected. The winit shell redraws its overlay when this changes and keeps it up while
    /// there is one, chrome or not.
    pub fn pdf_text_highlight_sig(&self) -> Option<crate::pdf_text::HighlightSig> {
        let ends = self.pdf_text.selection?;
        self.text_layer()?;
        Some(crate::pdf_text::HighlightSig {
            key: self.pdf_text.key?,
            ends,
            place: self.pdf_placement()?,
        })
    }

    /// The shell's overlay now shows `sig`'s highlight (`None`: none). A shell that draws the
    /// highlight in a retained overlay reports each redraw of it, and from then on a present whose
    /// highlight the overlay doesn't show yet waits for it ([`pdf_text_hold_present`]), so a zoom,
    /// turn or page change never shows the highlight in its old place for a frame.
    ///
    /// [`pdf_text_hold_present`]: Self::pdf_text_hold_present
    pub fn pdf_text_overlay_drawn(&mut self, sig: Option<crate::pdf_text::HighlightSig>) {
        self.pdf_text.overlay_drawn = Some(sig);
    }

    /// Whether `draw` should hold this present for the overlay: it shows a highlight, and not
    /// the selection's as it is now (moved, changed or gone). An overlay showing none has nothing
    /// stale to show, so a new selection never holds the picture; it appears a refresh later.
    /// Held at most [`OVERLAY_WAIT`](crate::pdf_text::OVERLAY_WAIT) from the first held present,
    /// then presented anyway. Cheap with nothing drawn.
    pub(super) fn pdf_text_hold_present(&mut self, now: Instant) -> bool {
        let Some(Some(drawn)) = self.pdf_text.overlay_drawn else {
            self.pdf_text.overlay_wait = None;
            return false;
        };
        if Some(drawn) == self.pdf_text_highlight_sig() {
            self.pdf_text.overlay_wait = None;
            return false;
        }
        let since = *self.pdf_text.overlay_wait.get_or_insert(now);
        now.saturating_duration_since(since) < crate::pdf_text::OVERLAY_WAIT
    }

    /// A selection with something in it: cheap, for menus and Copy.
    pub fn has_pdf_text_selection(&self) -> bool {
        let (Some((a, b)), Some(layer)) = (self.pdf_text.selection, self.text_layer()) else {
            return false;
        };
        layer.has_text(a, b)
    }

    /// Copy the selected PDF text, if there is a selection: Ctrl+C, Edit ▸ Copy and the
    /// context menu's Copy Text. `false` when there's none, so Copy falls back to the image.
    pub fn copy_pdf_text(&mut self) -> bool {
        if !self.has_pdf_text_selection() {
            return false;
        }
        let Some(text) = self.pdf_text.selected_text() else {
            return false;
        };
        self.write_pdf_text(text);
        true
    }

    /// Copy all of the page's own text: the Text panel's Copy.
    pub fn copy_pdf_page_text(&mut self) {
        if let Some(text) = self.text_layer().map(|l| l.text().to_owned()) {
            self.write_pdf_text(text);
        }
    }

    fn write_pdf_text(&mut self, text: String) {
        // The context menu and Text panel can also copy directly, outside dispatch_action.
        self.frame_capture.copy = None;
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text {
                text,
                toast: Some("Copied PDF text".to_string()),
            },
        ));
    }

    /// The page's own text for the Text panel, or why it has none to show, once read.
    pub(super) fn pdf_page_text(&self) -> (Option<Arc<str>>, Option<&'static str>) {
        use crate::pdf_text::TextError as E;
        if let Some(layer) = self.text_layer() {
            return (Some(layer.shared_text()), None);
        }
        if self.pdf_text.key.is_none() || self.pdf_text.key != self.pdf_text_key() {
            return (None, None);
        }
        let note = match self.pdf_text.failed {
            Some(E::NotAllowed) => Some("This PDF doesn't allow copying its text."),
            Some(E::TooComplex) => Some("This page is too complex to read its text."),
            _ => None,
        };
        (None, note)
    }
}

#[cfg(all(test, any(windows, all(target_os = "linux", feature = "linux-pdf"))))]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures")
            .join(name)
    }

    /// A core showing `name`'s page `page` in a 1000×1000 window, the pointer resting off it.
    fn showing(name: &str) -> AppCore {
        let mut c = test_core();
        let path = fixture(name);
        c.rebuild_playlist(
            Arc::new(FsSource::new(vec![path.clone()])),
            path.parent().unwrap().to_owned(),
            None,
            false,
            0,
        );
        let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
        c.displayed_item = Some(0);
        c.current = Some(meta_for(c.source.as_ref(), 0, path.parent().unwrap(), &img));
        c.resize(1000, 1000, 1.0);
        // The page lands: from here, the pointer moving means someone may reach for its text.
        c.tick_pdf_text(Instant::now());
        c
    }

    /// Tick until the read lands (it runs on a worker).
    fn settle(c: &mut AppCore) {
        let start = Instant::now();
        loop {
            c.now = Instant::now() + Duration::from_secs(1);
            c.tick_pdf_text(c.now);
            if c.pdf_text.job.is_none()
                && (c.pdf_text.layer.is_some() || c.pdf_text.failed.is_some())
            {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the read never landed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The screen point over char `i`'s box.
    fn over(c: &AppCore, i: usize) -> (f32, f32) {
        let b = c
            .pdf_text
            .layer
            .as_ref()
            .unwrap()
            .char_box(i)
            .expect("char has a box");
        c.pdf_placement()
            .unwrap()
            .to_screen((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
    }

    fn point(c: &mut AppCore, (x, y): (f32, f32)) {
        c.handle(contract::CoreEvent::PointerMoved { x, y });
    }

    /// Move the pointer to blank paper at the foot of the page.
    fn to_blank(c: &mut AppCore) {
        let at = c.pdf_placement().unwrap().to_screen(0.5, 0.97);
        point(c, at);
    }

    /// A read that never finishes until its sender is dropped.
    fn stuck_read(
        key: PageKey,
    ) -> (
        crate::pdf_text::Job,
        std::sync::mpsc::Sender<crate::pdf_text::JobResult>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started = Instant::now();
        (
            crate::pdf_text::Job {
                key,
                cancel,
                rx,
                started,
                stopped: None,
            },
            tx,
        )
    }

    #[test]
    fn a_pointer_off_the_page_reads_nothing() {
        let mut c = showing("text/two-columns.pdf");
        point(&mut c, (1.0, 1.0));
        c.tick_pdf_text(Instant::now() + Duration::from_secs(5));
        assert!(c.pdf_text.job.is_none() && !c.pdf_text.pointer);
    }

    /// The Text tab reads at once when it opens; paging with it open waits for the settle, so
    /// holding a key through a run of documents reads none of them.
    #[test]
    fn paging_with_the_text_tab_open_waits_for_the_settle() {
        let mut c = showing("text/two-columns.pdf");
        c.panels.open_inspector(crate::overlay::InspectorTab::Text);
        c.tick_pdf_text(Instant::now());
        assert!(c.pdf_text.job.is_some(), "opening the tab reads at once");
        settle(&mut c);
        // Another page (here: the deck moved on).
        c.text_gen += 1;
        let t0 = Instant::now();
        c.tick_pdf_text(t0);
        c.tick_pdf_text(t0 + Duration::from_millis(50));
        assert!(c.pdf_text.job.is_none(), "not while pages are turning");
        c.tick_pdf_text(t0 + crate::pdf_text::SETTLE + Duration::from_millis(1));
        assert!(c.pdf_text.job.is_some() || c.pdf_text.draining.is_some());
    }

    /// With two tools at once (task #351), a Text tool that a layout put on screen reads no page by itself, at
    /// once or after the settle. One that somebody chose reads as the tab does.
    #[test]
    fn a_text_tool_that_a_layout_put_there_reads_no_page() {
        use crate::tools::{Shown, Tool};
        let mut c = showing("text/two-columns.pdf");
        c.native_inspector = true;
        c.present_tools(&[(Tool::Text, Shown::ByLayout)]);
        let t0 = Instant::now();
        c.tick_pdf_text(t0);
        c.tick_pdf_text(t0 + crate::pdf_text::SETTLE + Duration::from_millis(1));
        assert!(c.pdf_text.job.is_none() && c.pdf_text.layer.is_none());
        c.present_tools(&[(Tool::Text, Shown::ByCommand)]);
        c.tick_pdf_text(t0 + crate::pdf_text::SETTLE + Duration::from_millis(2));
        assert!(c.pdf_text.job.is_some(), "somebody asked");
    }

    /// A read the page turned away from is told to stop and waited for: never two at once.
    #[test]
    fn one_reading_thread_at_a_time() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        let key = c.pdf_text.key.unwrap();
        let (job, tx) = stuck_read(key);
        let cancel = job.cancel.clone();
        c.pdf_text.job = Some(job);
        c.text_gen += 1; // the page changes under it
        let later = Instant::now() + Duration::from_secs(5);
        c.tick_pdf_text(later);
        assert!(
            cancel.load(std::sync::atomic::Ordering::Relaxed),
            "told to stop"
        );
        to_blank(&mut c);
        let settled = later + Duration::from_secs(1);
        c.tick_pdf_text(settled);
        assert!(
            c.pdf_text.job.is_none(),
            "no second read while the first winds down"
        );
        assert!(
            c.pdf_text_wake(settled).is_some(),
            "and the tick keeps watching it"
        );
        drop(tx);
        c.tick_pdf_text(settled);
        assert!(c.pdf_text.draining.is_none());
        assert!(
            c.pdf_text.job.is_some() || c.pdf_text.layer.is_some(),
            "then the new page is read"
        );
    }

    /// Reads given up on whose threads never end (a share that stopped answering) hold their
    /// places: past MAX_WORKERS the next page waits, polled, and reads once one ends.
    #[test]
    fn reading_threads_are_capped_and_a_page_waits_for_one() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        let held: Vec<_> = (0..crate::pdf_text::MAX_WORKERS)
            .map(|_| crate::pdf_text::Worker::enter(&c.pdf_text.workers).unwrap())
            .collect();
        assert!(crate::pdf_text::Worker::enter(&c.pdf_text.workers).is_none());
        let settled = Instant::now() + Duration::from_secs(1);
        c.tick_pdf_text(settled);
        assert!(c.pdf_text.job.is_none(), "no thread past the cap");
        assert!(c.pdf_text.at_capacity);
        assert_eq!(
            c.pdf_text_wake(settled),
            Some(settled + crate::pdf_text::WORKER_RETRY),
            "and it tries again"
        );
        drop(held);
        c.tick_pdf_text(settled);
        assert!(c.pdf_text.job.is_some(), "a place came free");
        settle(&mut c);
        assert!(c.pdf_text.layer.is_some());
        // The thread sends its result and then ends: its place comes back just after.
        let start = Instant::now();
        while c
            .pdf_text
            .workers
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
        {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the thread gave its place back"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A read that never finishes (its file never loads) is given up on: the page goes without
    /// text instead of being polled for ever, and the thread is told to stop.
    #[test]
    fn a_read_that_never_finishes_is_given_up() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        let key = c.pdf_text.key.unwrap();
        let (job, _tx) = stuck_read(key);
        let cancel = job.cancel.clone();
        c.pdf_text.job = Some(job);
        c.tick_pdf_text(Instant::now() + Duration::from_secs(1));
        assert!(c.pdf_text.job.is_some(), "still waiting");
        c.tick_pdf_text(Instant::now() + crate::pdf_text::JOB_LIMIT + Duration::from_secs(1));
        assert!(c.pdf_text.job.is_none());
        assert_eq!(
            c.pdf_text.failed,
            Some(crate::pdf_text::TextError::Unreadable)
        );
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    }

    /// An idle helper is retired even while a read is still loading its file: that read doesn't
    /// hold the helper, so it mustn't keep the last document in it alive.
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
    #[test]
    fn an_idle_helper_retires_while_a_read_loads_its_file() {
        let mut c = showing("text/two-columns.pdf");
        let key = c.pdf_text.key.unwrap();
        let helper = blaze_decode::pdf::text_helper::Helper::new("unused.exe".into(), Vec::new());
        c.pdf_text.helper = Some(crate::pdf_text::SharedHelper(Arc::new(
            std::sync::Mutex::new(helper),
        )));
        let t0 = Instant::now();
        c.pdf_text.helper_used = Some(t0);
        let (job, _tx) = stuck_read(key);
        c.pdf_text.job = Some(job);
        c.tick_pdf_text(t0 + crate::pdf_text::HELPER_IDLE + Duration::from_secs(1));
        assert!(c.pdf_text.helper_used.is_none(), "retired");
        // Held by a read: left alone.
        c.pdf_text.helper_used = Some(t0);
        let shared = c.pdf_text.helper.clone().unwrap();
        let _busy = shared.0.lock().unwrap();
        c.tick_pdf_text(t0 + crate::pdf_text::HELPER_IDLE + Duration::from_secs(1));
        assert!(c.pdf_text.helper_used.is_some());
    }

    /// Between a page turn and the next tick the old layer is still held: nothing copies it.
    #[test]
    fn a_selection_is_never_copied_from_a_page_no_longer_shown() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let at = over(&c, 0);
        point(&mut c, at);
        assert!(c.pdf_text_press());
        let at = over(&c, 3);
        point(&mut c, at);
        c.set_dragging_at(false, Instant::now());
        assert!(c.has_pdf_text_selection());
        c.text_gen += 1; // turned, no tick yet
        assert!(!c.has_pdf_text_selection() && !c.copy_pdf_text());
        assert!(c.pdf_text_highlights().is_empty() && c.pdf_text_highlight_sig().is_none());
    }

    #[test]
    fn losing_focus_ends_a_selecting_drag_and_keeps_the_selection() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let at = over(&c, 0);
        point(&mut c, at);
        assert!(c.pdf_text_press());
        let at = over(&c, 3);
        point(&mut c, at);
        c.handle(contract::CoreEvent::FocusLost);
        assert!(!c.pdf_text.selecting);
        assert_eq!(c.pdf_text.selection, Some((0, 3)));
        to_blank(&mut c);
        assert_eq!(
            c.pdf_text.selection,
            Some((0, 3)),
            "moving after doesn't drag it"
        );
    }

    /// An Export preview drawn over the page hides it, as on the Mac.
    #[test]
    fn an_export_preview_covering_the_page_has_no_text() {
        let mut c = showing("text/two-columns.pdf");
        assert!(c.pdf_text_key().is_some());
        c.export.preview.last_target = Some((0, 100, 100));
        assert!(c.pdf_text_key().is_none());
    }

    #[test]
    fn blazing_by_keyboard_reads_no_text() {
        let mut c = showing("text/two-columns.pdf");
        let later = Instant::now() + Duration::from_secs(5);
        c.tick_pdf_text(Instant::now());
        c.tick_pdf_text(later);
        assert!(
            c.pdf_text.job.is_none() && c.pdf_text.layer.is_none(),
            "no pointer, no read"
        );
        assert_eq!(c.pdf_text_wake(later), None, "and nothing to wake for");
    }

    #[test]
    fn the_pointer_and_a_settled_page_read_it() {
        let mut c = showing("text/two-columns.pdf");
        let t0 = c.pdf_text.since.unwrap();
        to_blank(&mut c);
        c.tick_pdf_text(t0 + Duration::from_millis(50));
        assert!(c.pdf_text.job.is_none(), "not before the settle");
        assert_eq!(c.pdf_text_wake(t0), Some(t0 + crate::pdf_text::SETTLE));
        settle(&mut c);
        assert!(c
            .pdf_text
            .layer
            .as_ref()
            .unwrap()
            .text()
            .starts_with("Left one\n"));
    }

    #[test]
    fn opening_the_text_tab_reads_at_once_and_shows_the_page_text() {
        let mut c = showing("text/one-space.pdf");
        c.panels.open_inspector(crate::overlay::InspectorTab::Text);
        c.tick_pdf_text(Instant::now());
        assert!(c.pdf_text.job.is_some(), "no settle and no pointer needed");
        settle(&mut c);
        assert_eq!(c.text_panel().page_text.as_deref(), Some("Test document"));
    }

    /// The handoff's check: drag down the left column, in either direction, and copy only it.
    #[test]
    fn dragging_down_the_left_column_copies_only_it() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let text = c.pdf_text.layer.as_ref().unwrap().text().to_owned();
        let first = text.find("Left one").unwrap();
        let last = text[..text.find("Right one").unwrap()]
            .trim_end()
            .chars()
            .count()
            - 1;
        for (from, to) in [(first, last), (last, first)] {
            let at = over(&c, from);
            point(&mut c, at);
            assert!(c.pdf_text_cursor(), "an I-beam over text");
            assert!(
                c.pdf_text_press(),
                "a press on text selects instead of panning"
            );
            let at = over(&c, to);
            point(&mut c, at);
            c.set_dragging_at(false, Instant::now());
            assert!(!c.pdf_text.selecting);
            c.effects.clear();
            c.dispatch_action(Action::Copy);
            assert!(
                c.effects.iter().any(|e| matches!(e,
                contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text { text, .. })
                    if text == "Left one\nLeft two\nLeft three")),
                "{:?}",
                c.effects
            );
            assert!(!c.pdf_text_highlights().is_empty());
        }
    }

    /// A press a few pixels above a line still starts on it; well clear of the text it pans.
    #[test]
    fn a_press_just_off_the_text_still_selects() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let b = c.pdf_text.layer.as_ref().unwrap().char_box(0).unwrap();
        let place = c.pdf_placement().unwrap();
        let (x, top) = place.to_screen((b[0] + b[2]) / 2.0, b[1]);
        point(&mut c, (x, top - 5.0));
        assert!(c.pdf_text_cursor(), "an I-beam just above the line");
        assert!(c.pdf_text_press(), "and a press there selects");
        c.set_dragging_at(false, Instant::now());
        point(&mut c, (x, top - 40.0));
        assert!(!c.pdf_text_press(), "blank paper well above pans");
    }

    /// The shell redraws its retained highlight when this moves: on selecting, on zooming, and
    /// on clearing.
    #[test]
    fn the_highlight_signature_follows_the_selection_and_the_view() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        assert_eq!(c.pdf_text_highlight_sig(), None, "nothing selected");
        let at = over(&c, 0);
        point(&mut c, at);
        assert!(c.pdf_text_press());
        let at = over(&c, 3);
        point(&mut c, at);
        c.set_dragging_at(false, Instant::now());
        let selected = c.pdf_text_highlight_sig().expect("a highlight");
        assert_eq!(selected.ends, (0, 3));
        c.view.zoom = 2.0;
        assert_ne!(
            c.pdf_text_highlight_sig(),
            Some(selected),
            "zooming moves it"
        );
        to_blank(&mut c);
        c.set_dragging_at(true, Instant::now());
        assert_eq!(
            c.pdf_text_highlight_sig(),
            None,
            "a press elsewhere clears it"
        );
    }

    /// A zoom moves the highlight: the present waits for the overlay to redraw it, never showing
    /// it where the text was, and never longer than OVERLAY_WAIT. A shell that doesn't report
    /// its overlay is never waited on.
    #[test]
    fn a_present_waits_for_the_overlay_to_move_the_highlight() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let t0 = Instant::now();
        assert!(!c.pdf_text_hold_present(t0), "no shell has reported");
        c.pdf_text_overlay_drawn(None);
        let at = over(&c, 0);
        point(&mut c, at);
        assert!(c.pdf_text_press());
        let at = over(&c, 3);
        point(&mut c, at);
        c.set_dragging_at(false, Instant::now());
        assert!(
            !c.pdf_text_hold_present(t0),
            "a new selection: nothing stale to hide"
        );
        let sig = c.pdf_text_highlight_sig();
        c.pdf_text_overlay_drawn(sig);
        assert!(!c.pdf_text_hold_present(t0), "the overlay shows it");
        c.view.zoom = 2.0;
        assert!(c.pdf_text_hold_present(t0), "held for the redraw");
        let later = t0 + crate::pdf_text::OVERLAY_WAIT + Duration::from_millis(1);
        assert!(!c.pdf_text_hold_present(later), "but not for ever");
        c.pdf_text_overlay_drawn(c.pdf_text_highlight_sig());
        assert!(!c.pdf_text_hold_present(later), "redrawn: presented");
        // A page turn clears the selection: held until the overlay drops the highlight too, and
        // paging on doesn't restart the wait.
        c.text_gen += 1;
        c.tick_pdf_text(later);
        assert!(c.pdf_text_hold_present(later));
        c.text_gen += 1;
        let next = later + Duration::from_millis(60);
        c.tick_pdf_text(next);
        assert!(c.pdf_text_hold_present(next));
        let past = later + crate::pdf_text::OVERLAY_WAIT + Duration::from_millis(1);
        assert!(
            !c.pdf_text_hold_present(past),
            "one wait, from the first hold"
        );
        c.pdf_text_overlay_drawn(None);
        assert!(!c.pdf_text_hold_present(past));
    }

    #[test]
    fn alt_drags_pan_and_blank_paper_pans() {
        let mut c = showing("text/two-columns.pdf");
        to_blank(&mut c);
        settle(&mut c);
        let at = over(&c, 0);
        point(&mut c, at);
        c.mods.alt = true;
        assert!(
            !c.pdf_text_cursor() && !c.pdf_text_press(),
            "Alt over text pans"
        );
        c.mods.alt = false;
        let place = c.pdf_placement().unwrap();
        point(&mut c, place.to_screen(0.5, 0.95));
        assert!(!c.pdf_text_press(), "blank paper pans");
    }

    #[test]
    fn copy_without_a_selection_copies_the_image() {
        let mut c = showing("text/one-space.pdf");
        assert!(!c.copy_pdf_text());
    }

    /// Handoff check 2: a read for one document can't land on another, even at the same page
    /// number, because the deck generation is part of its key.
    #[test]
    fn a_late_read_never_lands_on_another_document() {
        let mut c = showing("text/two-columns.pdf");
        c.panels.open_inspector(crate::overlay::InspectorTab::Text);
        c.tick_pdf_text(Instant::now());
        let stale = c.pdf_text.job.as_ref().unwrap().key;
        let other = fixture("text/one-space.pdf");
        c.rebuild_playlist(
            Arc::new(FsSource::new(vec![other.clone()])),
            other.parent().unwrap().to_owned(),
            None,
            false,
            0,
        );
        let img = decode_item(c.source.as_ref(), 0, None, false).unwrap();
        c.displayed_item = Some(0);
        c.current = Some(meta_for(
            c.source.as_ref(),
            0,
            other.parent().unwrap(),
            &img,
        ));
        settle(&mut c);
        assert_ne!(c.pdf_text.key, Some(stale));
        assert_eq!(c.pdf_text.layer.as_ref().unwrap().text(), "Test document");
    }

    #[test]
    fn a_copy_restricted_pdf_says_so_in_the_text_panel() {
        let mut c = showing("text/encrypted-no-copy.pdf");
        c.panels.open_inspector(crate::overlay::InspectorTab::Text);
        settle(&mut c);
        let panel = c.text_panel();
        assert_eq!(panel.page_text, None);
        assert_eq!(
            panel.page_text_note,
            Some("This PDF doesn't allow copying its text.")
        );
    }
}
