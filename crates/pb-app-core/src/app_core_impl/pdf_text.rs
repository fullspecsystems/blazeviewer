//! **PDF text selection** — the `AppCore` half of [`crate::pdf_text`] (task #182; the two-halves
//! rule in `docs/where-code-goes.md`): when to read the displayed page's text, and how the
//! pointer, the clipboard, the context menu and the Text panel use it.
//!
//! A page's text is read on a worker only once someone may reach for it: the pointer has moved
//! over the window and the page has stayed [`SETTLE`](crate::pdf_text::SETTLE), or the Text tab is
//! open. Blazing through a folder of documents by keyboard reads nothing. Windows only for now:
//! the Mac selects with PDFKit in its host, so there this state stays empty.

use super::*;
use crate::pdf_text::{PageKey, Placement, TextLayer};

/// `PB_TEXT_DIAG=1`: one stderr line per key change, read, result and press. Counts and
/// geometry only, never the text (privacy: no record of what was viewed).
fn diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PB_TEXT_DIAG").is_some())
}

impl AppCore {
    /// The displayed page a text layer would belong to: a drawn PDF page (not a lock card), with
    /// nothing covering it.
    pub fn pdf_text_key(&self) -> Option<PageKey> {
        let item = self.displayed_item?;
        let drawn = self.current.as_ref().is_some_and(|m| m.pages.is_some());
        (drawn && !self.panels.export).then(|| PageKey {
            generation: self.text_gen,
            item,
            page: self.source.page(item).unwrap_or(0),
        })
    }

    /// Where the displayed page is drawn, for the pointer and the highlights alike: the
    /// renderer's placement, or before it has a texture (and headless), the same view math on
    /// the decoded page's size.
    pub fn pdf_placement(&self) -> Option<Placement> {
        let (x, y, w, h, turns) = match self.video_placement() {
            Some(p) => p,
            None => {
                let (meta, fit) = (self.current.as_ref()?, self.fit?);
                let content_h = fit.max_height.saturating_sub(self.content_top_inset).max(1);
                let mut p = self
                    .view
                    .placement(meta.w, meta.h, fit.max_width, content_h);
                p.y += self.content_top_inset as f32;
                (p.x, p.y, p.w, p.h, self.view_turns())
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

    /// Each tick: follow the displayed page, read its text once someone may reach for it, and
    /// land a finished read. A result for any page but the displayed one is dropped.
    pub(super) fn tick_pdf_text(&mut self, now: Instant) {
        if !cfg!(windows) {
            return;
        }
        let key = self.pdf_text_key();
        if key != self.pdf_text.key {
            if diag() {
                eprintln!("pdf-text: page {key:?}");
            }
            let shown = self.pdf_text.selection.is_some();
            self.pdf_text.reset();
            self.pdf_text.key = key;
            self.pdf_text.since = key.map(|_| now);
            self.refresh_cursor();
            if shown {
                self.draw();
            }
        }
        let Some(key) = key else { return };
        if let Some(job) = &self.pdf_text.job {
            use std::sync::mpsc::TryRecvError;
            match job.rx.try_recv() {
                Ok((k, result)) if k == key => {
                    self.pdf_text.job = None;
                    if diag() {
                        match &result {
                            Ok(p) => eprintln!("pdf-text: read {} chars", p.text.chars().count()),
                            Err(e) => eprintln!("pdf-text: no layer ({e:?})"),
                        }
                    }
                    match result {
                        Ok(page) => self.pdf_text.layer = Some(Arc::new(TextLayer::new(page))),
                        Err(e) => self.pdf_text.failed = Some(e),
                    }
                    self.refresh_cursor();
                    self.emit_panels_changed();
                }
                Ok(_) | Err(TryRecvError::Disconnected) => self.pdf_text.job = None,
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if self.pdf_text.layer.is_some() || self.pdf_text.failed.is_some() {
            return;
        }
        let text_tab = self.slot_content() == Some(SlotContent::Text);
        let settled = self.pdf_text.pointer
            && self
                .pdf_text
                .since
                .is_some_and(|t| now.saturating_duration_since(t) >= crate::pdf_text::SETTLE);
        if text_tab || settled {
            if diag() {
                eprintln!("pdf-text: reading (text tab {text_tab})");
            }
            self.start_pdf_text(key);
        }
    }

    /// When the tick must run next for the page's text: polling a read in flight, or the end of
    /// the settle.
    pub(super) fn pdf_text_wake(&self, now: Instant) -> Option<Instant> {
        let s = &self.pdf_text;
        if s.job.is_some() {
            return Some(now + Duration::from_millis(16));
        }
        let waiting = s.key.is_some() && s.layer.is_none() && s.failed.is_none() && s.pointer;
        waiting.then(|| s.since.map(|t| t + crate::pdf_text::SETTLE))?
    }

    /// Read the page on a worker. The bytes are the original file's (`pdf_bytes`, shared for a
    /// page deck), and only passwords proven this session are tried.
    fn start_pdf_text(&mut self, key: PageKey) {
        #[cfg(windows)]
        {
            use std::sync::atomic::AtomicBool;
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = std::sync::mpsc::channel();
            let source = Arc::clone(&self.source);
            let flag = Arc::clone(&cancel);
            let spawned = std::thread::Builder::new()
                .name("pdf-text".into())
                .spawn(move || {
                    let result = match crate::pdf::pdf_bytes(source.as_ref(), key.item) {
                        Ok(bytes) => {
                            let cache = source
                                .document_passwords()
                                .and_then(std::sync::OnceLock::get)
                                .cloned();
                            let passwords = |try_one: &mut dyn FnMut(&str) -> bool| {
                                if let Some(cache) = &cache {
                                    cache.try_each(try_one);
                                }
                            };
                            pb_decode::pdf::text::page_text(bytes, key.page, flag, &passwords)
                        }
                        Err(_) => Err(crate::pdf_text::TextError::Unreadable),
                    };
                    let _ = tx.send((key, result));
                });
            match spawned {
                Ok(_) => self.pdf_text.job = Some(crate::pdf_text::Job { key, cancel, rx }),
                Err(_) => self.pdf_text.failed = Some(crate::pdf_text::TextError::Unreadable),
            }
        }
        #[cfg(not(windows))]
        let _ = key;
    }

    /// The char a press at the pointer would start on: under it, or within
    /// [`PRESS_REACH`](crate::pdf_text::PRESS_REACH) of it.
    pub(super) fn pdf_text_hit(&self) -> Option<usize> {
        let layer = self.pdf_text.layer.as_ref()?;
        let place = self.pdf_placement()?;
        let [x, y] = self.last_cursor?;
        let (u, v) = place.to_page(x, y);
        let px = crate::pdf_text::PRESS_REACH * self.viewport.scale_factor.max(1.0);
        layer.hit_near(u, v, place.reach(px))
    }

    /// The pointer moved: someone may reach for the text, and a drag over it extends the
    /// selection to the nearest char.
    pub(super) fn pdf_text_pointer_moved(&mut self, x: f32, y: f32) {
        self.pdf_text.pointer = true;
        if !self.pdf_text.selecting {
            return;
        }
        let (Some(layer), Some(place), Some(anchor)) = (
            self.pdf_text.layer.clone(),
            self.pdf_placement(),
            self.pdf_text.anchor,
        ) else {
            return;
        };
        let (u, v) = place.to_page(x, y);
        if let Some(end) = layer.nearest(u, v) {
            if self.pdf_text.selection != Some((anchor, end)) {
                self.pdf_text.selection = Some((anchor, end));
                self.draw();
            }
        }
    }

    /// A press over the picture: on text, without Alt, it starts a selection instead of a pan
    /// (`true`). Anywhere, it clears the selection there was.
    pub(super) fn pdf_text_press(&mut self) -> bool {
        self.pdf_text.anchor = None;
        if self.pdf_text.selection.take().is_some() {
            self.draw();
        }
        if self.mods.alt {
            return false;
        }
        let hit = self.pdf_text_hit();
        if diag() {
            eprintln!(
                "pdf-text: press at {:?} on {:?}, layer {}, hit {hit:?}",
                self.last_cursor,
                self.pdf_placement(),
                self.pdf_text.layer.is_some()
            );
        }
        let Some(hit) = hit else {
            return false;
        };
        self.pdf_text.anchor = Some(hit);
        self.pdf_text.selecting = true;
        true
    }

    /// Whether the pointer should be an I-beam: over the page's text, or selecting.
    pub(super) fn pdf_text_cursor(&self) -> bool {
        self.pdf_text.selecting || (!self.mods.alt && self.pdf_text_hit().is_some())
    }

    /// The selection's rectangles on screen, in physical pixels, for the shell to tint.
    pub fn pdf_text_highlights(&self) -> Vec<[f32; 4]> {
        let (Some((a, b)), Some(layer), Some(place)) = (
            self.pdf_text.selection,
            self.pdf_text.layer.as_ref(),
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
    /// selected. The Windows shell redraws its overlay when this changes and keeps it up while
    /// there is one, chrome or not.
    pub fn pdf_text_highlight_sig(&self) -> Option<crate::pdf_text::HighlightSig> {
        let ends = self.pdf_text.selection?;
        self.pdf_text.layer.as_ref()?;
        Some(crate::pdf_text::HighlightSig {
            key: self.pdf_text.key?,
            ends,
            place: self.pdf_placement()?,
        })
    }

    pub fn has_pdf_text_selection(&self) -> bool {
        self.pdf_text.selected_text().is_some()
    }

    /// Copy the selected PDF text, if there is a selection: Ctrl+C, Edit ▸ Copy and the
    /// context menu's Copy Text. `false` when there's none, so Copy falls back to the image.
    pub fn copy_pdf_text(&mut self) -> bool {
        let Some(text) = self.pdf_text.selected_text() else {
            return false;
        };
        self.write_pdf_text(text);
        true
    }

    /// Copy all of the page's own text: the Text panel's Copy.
    pub fn copy_pdf_page_text(&mut self) {
        if let Some(text) = self.pdf_text.layer.as_ref().map(|l| l.text().to_owned()) {
            self.write_pdf_text(text);
        }
    }

    fn write_pdf_text(&mut self, text: String) {
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text {
                text,
                toast: Some("Copied PDF text".to_string()),
            },
        ));
    }

    /// The page's own text for the Text panel, or why it has none to show, once read.
    pub(super) fn pdf_page_text(&self) -> (Option<String>, Option<&'static str>) {
        use crate::pdf_text::TextError as E;
        if let Some(layer) = &self.pdf_text.layer {
            return (Some(layer.text().to_owned()), None);
        }
        let note = match self.pdf_text.failed {
            Some(E::NotAllowed) => Some("This PDF doesn't allow copying its text."),
            Some(E::TooComplex) => Some("This page is too complex to read its text."),
            _ => None,
        };
        (None, note)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../pb-decode/tests/fixtures")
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
        point(&mut c, (1.0, 1.0));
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
        point(&mut c, (1.0, 1.0));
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
        point(&mut c, (1.0, 1.0));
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
        point(&mut c, (1.0, 1.0));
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
        point(&mut c, (1.0, 1.0));
        c.set_dragging_at(true, Instant::now());
        assert_eq!(
            c.pdf_text_highlight_sig(),
            None,
            "a press elsewhere clears it"
        );
    }

    #[test]
    fn alt_drags_pan_and_blank_paper_pans() {
        let mut c = showing("text/two-columns.pdf");
        point(&mut c, (1.0, 1.0));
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
