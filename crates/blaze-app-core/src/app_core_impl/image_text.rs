//! **Text in image (OCR)** — the `AppCore` half of [`crate::image_text`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `image_text.rs` holds the recognition backends; this file holds the `impl AppCore`
//! methods that arm a scan for the displayed item, poll it, and copy what it found.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;
use crate::library_fetch::Errand;

impl AppCore {
    /// **Copy Text from Image** (Edit / context menu, task #45): put the text
    /// recognized *in* the displayed photo — on-device OCR lines plus QR-code
    /// payloads — on the clipboard. Uses the cached scan when present; otherwise
    /// kicks the off-thread scan and copies when it lands (`copy_when_done`). An
    /// explicit user command; the scan never leaves the machine and the result is
    /// RAM-only (privacy #2).
    ///
    /// On a video or a playing animation it reads **the frame on screen** (task #81), and a
    /// cached reading is reused only if it came from that same frame.
    pub fn copy_image_text(&mut self) {
        self.scene_art.copies_words_of = None;
        if self.reject_locked_pdf() {
            return;
        }
        let Some(item) = self.displayed_item else {
            self.show_toast("Nothing to copy");
            return;
        };
        if self.song_card().is_some() {
            self.show_toast(panels::NO_COVER);
            return;
        }
        let key = self.frame_key(item);
        if self
            .recognized_text
            .get(&item)
            .is_some_and(|r| r.frame == key)
        {
            self.copy_recognized(item);
            return;
        }
        if !self
            .text_scan
            .as_ref()
            .is_some_and(|s| s.item == item && s.frame == key)
        {
            let frame = self.frame_target(item);
            let rot = self.capture_rotation(item, &frame);
            if self.file_not_here(item) && self.run_errand(item, Errand::CopyText(rot)) {
                return;
            }
            self.start_text_scan(item, frame);
        }
        if let Some(scan) = self.text_scan.as_mut() {
            scan.copy_when_done = true;
            // Feedback that a scan is running; the result toast replaces it.
            self.show_toast("Reading text…");
        }
    }

    /// **Show text in image** (`T`, task #45): toggle the Inspector's Text tab.
    /// Opens the Inspector on Text, switches to Text if it's open elsewhere, closes
    /// it if Text is already showing; while `Tab`-hidden it reveals (never closes).
    pub fn toggle_image_text(&mut self) {
        if self.displayed_item.is_some_and(|i| self.item_is_text(i)) {
            return self.show_toast("This file is text already");
        }
        // A song has no picture to read, but words.
        if !self.inspector_tabs().contains(&InspectorTab::Text) {
            return self.toggle_transcript();
        }
        self.panels.toggle_inspector(InspectorTab::Text);
        self.refresh_slot();
    }

    /// Kick the off-thread text scan for the displayed photo unless its result is
    /// already cached or that same scan is already in flight. Replacing a stale
    /// in-flight scan (another item's) drops its receiver — the worker's send fails
    /// and its thread exits quietly. Decode + OCR + QR all run on the worker; the
    /// event loop never blocks.
    ///
    /// The automatic run (the `T` panel open): on a video or animation it reads the frame on
    /// screen once it **stops** — a playing one isn't chased frame by frame (task #81).
    pub(super) fn ensure_text_scan(&mut self) {
        if self.no_picture().is_some() {
            return;
        }
        let Some(item) = self.displayed_item else {
            return;
        };
        // An open tab is no reason to download each photo that goes by.
        if self.frame_is_moving(item) || self.file_not_here(item) {
            return;
        }
        let key = self.frame_key(item);
        if self
            .recognized_text
            .get(&item)
            .is_some_and(|r| r.frame == key)
            || self
                .text_scan
                .as_ref()
                .is_some_and(|s| s.item == item && s.frame == key)
        {
            return;
        }
        let frame = self.frame_target(item);
        self.start_text_scan(item, frame);
    }

    /// Start reading `frame` of `item` on a worker, replacing any scan in flight. A reading
    /// cached from a *different* frame is dropped first, so the panel shows "Reading text…"
    /// rather than the old frame's text.
    fn start_text_scan(&mut self, item: usize, frame: crate::frame_capture::FrameSource) {
        // Bake the in-RAM rotation override: OCR wants the pixels upright as shown.
        let rot = self.capture_rotation(item, &frame);
        let (deck, at) = self.deck_to_read(item);
        self.scan_text_in(deck, at, item, frame, rot);
    }

    /// Read photo `at` of `source`, for `item` of the deck on screen.
    pub(super) fn scan_text_in(
        &mut self,
        source: Arc<dyn ItemSource>,
        at: usize,
        item: usize,
        frame: crate::frame_capture::FrameSource,
        rot: Rotation,
    ) {
        let key = frame.key();
        if self
            .recognized_text
            .get(&item)
            .is_some_and(|r| r.frame != key)
        {
            self.recognized_text.remove(&item);
        }
        let gen = self.text_gen;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::image_text::scan_job(
                source.as_ref(),
                at,
                &frame,
                rot,
            ));
        });
        self.text_scan = Some(crate::image_text::TextScan {
            gen,
            item,
            frame: key,
            copy_when_done: false,
            rx,
        });
    }

    /// Pick up a finished text scan (called each tick). A result from before a
    /// playlist rebuild is dropped — the indices were reassigned — but a result for
    /// an item the user merely navigated away from still caches (it's item-keyed, so
    /// the revisit is instant).
    pub fn poll_text_scan(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let outcome = {
            let Some(s) = self.text_scan.as_ref() else {
                return;
            };
            match s.rx.try_recv() {
                Ok(result) => Some((s.gen, s.item, s.copy_when_done, result)),
                Err(TryRecvError::Empty) => return, // still scanning
                Err(TryRecvError::Disconnected) => None, // worker died
            }
        };
        self.text_scan = None;
        let Some((gen, item, copy, result)) = outcome else {
            return;
        };
        if gen != self.text_gen {
            return; // deck rebuilt while scanning — stale indices
        }
        self.recognized_text.insert(item, result);
        // The `T` panel may be sitting on its "Reading text…" state for this item.
        if self.slot_content() == Some(SlotContent::Text) && self.displayed_item == Some(item) {
            self.show_overlay();
        }
        // The tab's button was pressed while it was being read: then it's what the tab shows now.
        let words = self.scene_art.copies_words_of.take() == Some(item);
        match (copy, words) {
            (true, true) => self.copy_shown_of(item),
            (true, false) => self.copy_recognized(item),
            (false, _) => {}
        }
    }

    /// Push a cached scan result to the clipboard seam with its specific toast
    /// ("Copied 214 characters" / "Copied text + 1 QR code"), or toast why there is
    /// nothing to copy.
    fn copy_recognized(&mut self, item: usize) {
        let Some(r) = self.recognized_text.get(&item) else {
            return;
        };
        // All of a piece of scene art, also one that says nothing: it's made of characters, and somebody may want them.
        let Some(text) = r.text_to_copy() else {
            let msg = r
                .ocr_error
                .clone()
                .unwrap_or_else(|| "No text found".to_string());
            self.show_toast(&msg);
            return;
        };
        let toast = Some(r.command_toast());
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text { text, toast },
        ));
    }

    /// The Text tab's own Copy: what the tab shows. For a piece of scene art that's what it says, where the command
    /// [`Self::copy_image_text`] copies all of it. For anything else the two are the same.
    ///
    /// It's a copy like any other: one that's still on its way from before is called off, and doesn't replace this one
    /// when it's done. While the piece is still being read, what's wanted is kept with the reading.
    pub fn copy_text_shown(&mut self) {
        self.forget_other_copies();
        self.scene_art.copies_words_of = None;
        let Some(item) = self.displayed_item else {
            return self.copy_image_text();
        };
        let read = self.recognized_text.get(&item);
        if read.is_some_and(|read| read.frame == self.frame_key(item)) {
            return self.copy_shown_of(item);
        }
        // Nothing is read yet. The command begins it, and says to copy when it's done: here that's the tab's words.
        self.copy_image_text();
        let waits = |s: &crate::image_text::TextScan| s.item == item && s.copy_when_done;
        if self.text_scan.as_ref().is_some_and(waits) {
            self.scene_art.copies_words_of = Some(item);
        }
    }

    /// What the tab shows of `item`, which has been read: its words if it's a piece of scene art, and "No text found" for one that
    /// says nothing. Anything else as the command copies it.
    fn copy_shown_of(&mut self, item: usize) {
        let Some(read) = self.recognized_text.get(&item) else {
            return;
        };
        if read.whole.is_none() {
            return self.copy_recognized(item);
        }
        if read.is_empty() {
            return self.show_toast("No text found");
        }
        let (text, toast) = (read.clipboard_text(), Some(read.copy_toast()));
        self.effects.push(contract::CoreEffect::WriteClipboard(
            contract::ClipboardPayload::Text { text, toast },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{clipboard_text_effects, test_core, text_result};

    /// A piece of scene art has two texts: what it says, which the Text tab shows, and all of its characters. The tab's
    /// button copies what the tab shows, and the command Copy Text all of it. A piece that says nothing has nothing in
    /// its tab, and the command still copies it.
    #[test]
    fn the_tab_copies_what_it_shows_and_the_command_all_of_a_piece() {
        let piece = |lines: &[&str], whole: &str| crate::image_text::ImageText {
            whole: Some(whole.into()),
            ..text_result(&[], lines)
        };
        let mut core = test_core();
        core.displayed_item = Some(0);
        let whole = "██ hello  there ██";
        core.recognized_text
            .insert(0, piece(&["hello there"], whole));
        core.copy_text_shown();
        core.copy_image_text();
        let copied: Vec<String> = clipboard_text_effects(&core)
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(copied, ["hello there", whole]);
        // Only drawn: the tab says that there's no text, and so does its button.
        core.effects.clear();
        core.recognized_text.insert(0, piece(&[], "████"));
        core.copy_text_shown();
        assert!(clipboard_text_effects(&core).is_empty());
        core.copy_image_text();
        let copied: Vec<String> = clipboard_text_effects(&core)
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(copied, ["████"]);
        // A photo: both copy the same.
        core.effects.clear();
        core.recognized_text
            .insert(0, text_result(&[], &["Pier 4"]));
        core.copy_text_shown();
        core.copy_image_text();
        let copied: Vec<String> = clipboard_text_effects(&core)
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(copied, ["Pier 4", "Pier 4"]);
    }

    /// The tab's button while the piece is still being read: what's copied once it's there is what the tab shows then. It
    /// was all of the piece, as only "copy when done" was kept, and that's the command's way (the third look at the
    /// repairs, 2027-01-01). A piece that says nothing copies nothing, as its tab says.
    #[test]
    fn the_tabs_button_pressed_early_copies_what_the_tab_will_show() {
        let piece = |lines: &[&str], whole: &str| crate::image_text::ImageText {
            whole: Some(whole.into()),
            ..text_result(&[], lines)
        };
        let copied = |core: &AppCore| -> Vec<String> {
            clipboard_text_effects(core)
                .into_iter()
                .map(|c| c.0)
                .collect()
        };
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_scan(
            &mut core,
            0,
            false,
            piece(&["hello there"], "██ hello  there ██"),
        );
        core.copy_text_shown();
        core.poll_text_scan();
        assert_eq!(copied(&core), ["hello there"]);
        // Only drawn.
        core.effects.clear();
        core.recognized_text.remove(&0);
        feed_scan(&mut core, 0, false, piece(&[], "████"));
        core.copy_text_shown();
        core.poll_text_scan();
        assert!(copied(&core).is_empty());
        // The command pressed early still copies all of it, also after the tab's button had been.
        core.effects.clear();
        core.recognized_text.remove(&0);
        feed_scan(
            &mut core,
            0,
            false,
            piece(&["hello there"], "██ hello  there ██"),
        );
        core.copy_text_shown();
        core.dispatch_action(Action::CopyImageText);
        core.poll_text_scan();
        assert_eq!(copied(&core), ["██ hello  there ██"]);
    }

    /// Another picture's words are still being read for Copy Text when somebody presses the tab's button on this one:
    /// that's the newer copy, and the older one doesn't replace it when it's done at last.
    #[test]
    fn the_tabs_button_calls_off_an_older_copy_thats_still_being_read() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        let words = crate::image_text::ImageText {
            whole: Some("██ these ██".into()),
            ..text_result(&[], &["these"])
        };
        core.recognized_text.insert(0, words);
        feed_scan(&mut core, 1, true, text_result(&[], &["the other photo's"]));
        core.copy_text_shown();
        core.poll_text_scan();
        let copied: Vec<String> = clipboard_text_effects(&core)
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(copied, ["these"]);
        assert!(
            core.recognized_text.contains_key(&1),
            "it's kept for the panel"
        );
    }

    /// Install an in-flight scan whose result is already sitting in the channel.
    fn feed_scan(core: &mut AppCore, item: usize, copy: bool, r: crate::image_text::ImageText) {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(r).unwrap();
        core.text_scan = Some(crate::image_text::TextScan {
            gen: core.text_gen,
            item,
            frame: Default::default(),
            copy_when_done: copy,
            rx,
        });
    }

    /// Reading takes a while, and someone copies something else meanwhile.
    #[test]
    fn slow_text_never_replaces_a_newer_copy() {
        let mut core = test_core();
        core.source = crate::app_core_impl::test_support::five_photos();
        core.displayed_item = Some(0);
        feed_scan(&mut core, 0, true, text_result(&[], &["older"]));
        core.dispatch_action(Action::CopyPath);
        assert_eq!(clipboard_text_effects(&core).len(), 1);
        core.poll_text_scan();
        assert_eq!(clipboard_text_effects(&core).len(), 1, "the path stays");
        assert_eq!(
            core.recognized_text[&0].lines,
            vec!["older"],
            "for the panel"
        );
    }

    #[test]
    fn text_scan_result_caches_by_item() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_scan(&mut core, 0, false, text_result(&[], &["Hello"]));
        core.poll_text_scan();
        assert!(core.text_scan.is_none(), "job consumed");
        assert_eq!(core.recognized_text[&0].lines, vec!["Hello"]);
        assert!(
            clipboard_text_effects(&core).is_empty(),
            "no copy was requested"
        );
    }

    #[test]
    fn a_result_from_before_a_rebuild_is_dropped() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_scan(&mut core, 0, false, text_result(&[], &["stale"]));
        core.text_gen += 1; // the deck was rebuilt while the scan ran
        core.poll_text_scan();
        assert!(
            core.recognized_text.is_empty(),
            "stale-generation result must not cache under a recycled index"
        );
    }

    #[test]
    fn a_result_for_a_left_item_still_caches_for_the_revisit() {
        let mut core = test_core();
        core.displayed_item = Some(3); // user moved on mid-scan
        feed_scan(&mut core, 0, false, text_result(&[], &["kept"]));
        core.poll_text_scan();
        assert_eq!(
            core.recognized_text[&0].lines,
            vec!["kept"],
            "item-keyed result is still valid — revisits are instant"
        );
    }

    #[test]
    fn copy_requested_mid_scan_copies_when_the_result_lands() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_scan(&mut core, 0, true, text_result(&[], &["late"]));
        core.poll_text_scan();
        let got = clipboard_text_effects(&core);
        assert_eq!(got.len(), 1, "deferred copy fired on landing");
        assert_eq!(got[0].0, "late");
    }

    #[test]
    fn an_empty_scan_result_never_writes_the_clipboard() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_scan(&mut core, 0, true, text_result(&[], &[]));
        core.poll_text_scan();
        assert!(
            clipboard_text_effects(&core).is_empty(),
            "nothing found → toast only, no clipboard write"
        );
    }

    #[test]
    fn rebuild_playlist_drops_text_results_and_bumps_the_generation() {
        let mut core = test_core();
        core.recognized_text.insert(0, text_result(&[], &["old"]));
        let gen = core.text_gen;
        let dir = std::env::temp_dir();
        let source: Arc<dyn ItemSource> = Arc::new(FsSource::new(vec![dir.join("a.png")]));
        core.rebuild_playlist(source, dir.clone(), Some(dir), true, 0);
        assert!(core.recognized_text.is_empty());
        assert!(core.text_gen > gen);
    }
}
