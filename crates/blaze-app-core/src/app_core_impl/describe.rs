//! **AI describe / ask** — the `AppCore` half of [`crate::describe`]
//! (task #125; the two-halves rule in `docs/where-code-goes.md`).
//!
//! `describe.rs` holds the endpoint client and the downscale/re-encode step; this file
//! holds the `impl AppCore` methods that arm a description for the displayed item, poll it,
//! and copy the result.
//!
//! ⚠ This is the one network-touching feature in the app. Re-read the Second Directive in
//! the root `CLAUDE.md` before changing what is sent or when: it goes only to the
//! user-configured endpoint, only on an explicit command or the opt-in auto-describe
//! toggle, downscaled and JPEG-re-encoded first, and the result is RAM-only.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

/// What to ask about a file with this name and this EXIF.
pub(super) fn file_prompt(
    name: &str,
    exif: &[(String, String)],
    settings: &crate::settings::Settings,
) -> String {
    // No calendar clock in the pure core → skip future-date filtering (the epoch-default
    // junk filter still applies); a stray future date is harmless (metadata is unverified).
    prompt_for(&crate::prompt::build_context(name, exif, None), settings)
}

fn prompt_for(
    ctx: &crate::prompt::DescribeContext,
    settings: &crate::settings::Settings,
) -> String {
    let template = settings.describe_prompt.as_deref();
    crate::prompt::build_prompt(ctx, template, settings.describe_max_tokens)
}

impl AppCore {
    /// **Describe image** (`D`, task #44): toggle the Inspector's Describe tab.
    /// Showing it kicks the vision-model describe for the displayed photo (no-op
    /// when cached / already running); `D` on an already-showing Describe tab closes
    /// the Inspector — unless the panel has nothing for what's on screen
    /// ([`describe_is_stale`](Self::describe_is_stale)), when it describes instead; while
    /// `Tab`-hidden it reveals (never closes).
    pub fn describe_image(&mut self) {
        if !self.inspector_tabs().contains(&InspectorTab::Describe) {
            self.show_toast("Describe is for photos, videos and text");
            return;
        }
        let was_showing = self.slot_content() == Some(SlotContent::Describe);
        if !(was_showing && self.describe_is_stale()) {
            self.panels.toggle_inspector(InspectorTab::Describe);
            if was_showing {
                self.refresh_slot(); // closed it
                return;
            }
        }
        // An explicit `D` retries a previously-failed describe (the endpoint may have come up,
        // or Local Network permission was just granted) — a cached *error* is cleared so the
        // scan re-runs; a cached success stays put (revisits are instant). This is why a
        // failure is never a dead end: press D again.
        if let Some(item) = self.displayed_item {
            if matches!(self.descriptions.get(&item), Some(Err(_))) {
                self.descriptions.remove(&item);
            }
        }
        self.ensure_describe_scan(None); // the selected description preset or custom prompt
        self.show_overlay();
        self.refresh_info_line_visibility(); // Tab-hidden reveals with the panel
    }

    /// Whether the open Describe panel has nothing for what's on screen, so `D` should
    /// describe rather than close it: a description (or one in flight) of a **different
    /// frame** — a video or animation that played on since (owner report 2026-11-14, #81;
    /// the Mac Inspector has no other "describe again" control) — or the idle "Press D to
    /// describe this image." invitation. A cached error for this frame is not stale: `D`
    /// closes it as before, and reopening retries.
    fn describe_is_stale(&self) -> bool {
        let Some(item) = self.displayed_item else {
            return false;
        };
        let key = self.frame_key(item);
        if let Some(scan) = self.describe_scan.as_ref().filter(|s| s.item == item) {
            return scan.frame != key;
        }
        match self.descriptions.get(&item) {
            // The idle "Press D" invitation. (One that waits for the model is as good as running.)
            None => self.waits_for_model(item).is_none(),
            // Keyed like `ensure_describe_scan`'s cache check (absent = the still).
            Some(_) => {
                self.frame_capture
                    .described
                    .get(&item)
                    .copied()
                    .unwrap_or_default()
                    != key
            }
        }
    }

    /// **Ask about image** (`Shift+D`, task #44 subtask 9): open the text-input dialog for a
    /// question about the current photo. The shell collects the (multi-line) text and returns
    /// it as [`contract::DialogResult::AskSubmitted`], which drives [`Self::ask_describe`].
    /// Nothing to ask about on the empty deck.
    pub fn ask_image(&mut self) {
        if self.reject_locked_pdf() {
            return;
        }
        if self.displayed_item.is_none() {
            self.show_toast("Nothing to ask about");
            return;
        }
        if self.says_its_a_text() {
            return;
        }
        if !self.library_photo_is_up() {
            return;
        }
        self.remember_asked_about();
        self.effects.push(contract::CoreEffect::ShowDialog(
            contract::DialogKind::AskImage,
        ));
    }

    /// Run a describe for the displayed photo with a caller-supplied question (from the
    /// Ask dialog). Bypasses the general-description cache so each question re-runs, and
    /// shows the answer in the same panel.
    pub fn ask_describe(&mut self, question: String) {
        let q = question.trim().to_string();
        if q.is_empty() || self.asked_about_is_gone() || self.says_its_a_text() {
            return;
        }
        if let Some(item) = self.displayed_item {
            // Force a fresh run for the question, replacing any cached general description.
            self.descriptions.remove(&item);
            if self.describe_scan.as_ref().is_some_and(|s| s.item == item) {
                self.describe_scan = None;
            }
            self.describe_wait = None;
        }
        // Showing an answer never *closes* the panel — open, not toggle.
        self.panels.open_inspector(InspectorTab::Describe);
        self.ensure_describe_scan(Some(q));
        self.show_overlay();
        self.refresh_info_line_visibility(); // Tab-hidden reveals with the panel
    }

    /// Kick the off-thread describe for the displayed photo unless its result is cached or
    /// that same describe is already running. `prompt_override` is the Ask question; `None`
    /// builds the configured description prompt from salient EXIF (`prompt::build_prompt`).
    /// A misconfigured backend caches a one-line error rather than a description.
    ///
    /// On a video or a playing animation it describes **the frame on screen** (task #81); a
    /// cached description is reused only for that same frame. (The automatic run — the
    /// opt-in auto-describe with the panel open — waits for playback to stop: the tick
    /// checks [`frame_is_moving`](Self::frame_is_moving) before calling this.)
    pub(super) fn ensure_describe_scan(&mut self, prompt_override: Option<String>) {
        if self.nothing_to_describe().is_some() {
            return;
        }
        let Some(item) = self.displayed_item else {
            return;
        };
        let text = self.item_is_text(item);
        // A folder or an archive has just been opened: the last photo is still on screen, and this would be about the first one in there, which nobody has seen.
        // That matters most with a service somewhere else. It begins once it's there (`tick_tools`).
        if self.target_pending() && self.next_not_shown_yet() && !self.source.remote() {
            self.frame_capture.describe_soon = Some(prompt_override);
            return;
        }
        // A text is on the screen as soon as its first lines have come, and only then is it known how to read it.
        let open = self.text_view.open.as_ref().filter(|o| o.item == item);
        if text && open.is_none_or(|o| o.of_the_file().1.window().is_none()) {
            self.frame_capture.describe_soon = Some(None);
            return;
        }
        self.frame_capture.describe_soon = None;
        if !self.library_photo_is_up() || self.waits_for_model(item).is_some() {
            return;
        }
        let key = self.frame_key(item);
        let cached_key = self
            .frame_capture
            .described
            .get(&item)
            .copied()
            .unwrap_or_default();
        if (self.descriptions.contains_key(&item) && cached_key == key)
            || self
                .describe_scan
                .as_ref()
                .is_some_and(|s| s.item == item && s.frame == key)
        {
            return;
        }
        // A description of a different frame is stale: drop it so the panel shows the
        // describing state, not the old frame's text.
        self.descriptions.remove(&item);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let describer = match self.describer_from_settings(&cancel) {
            Ok(describer) => describer,
            Err(why) => {
                if perf_on() {
                    eprintln!("[perf] describe: asked, and there's no model to ask");
                }
                if self.wait_for_model(item, prompt_override.clone(), &why) {
                    return;
                }
                self.descriptions.insert(item, Err(why));
                self.frame_capture.described.insert(item, key);
                return;
            }
        };
        if text {
            return self.summarize(item, describer, cancel);
        }
        let question = prompt_override.clone();
        let frame = self.frame_target(item);
        // A photo's file is read for its pixels anyway, so the worker takes what it says from the same read. Then both
        // are about the same file, too.
        let still = matches!(frame, crate::frame_capture::FrameSource::Still)
            && crate::media_details::is_photo(self.source.as_ref(), item)
            && !self.source.remote()
            && !self.item_is_model(item);
        let prompt = match prompt_override {
            None if still => None,
            None => self.default_describe_prompt(item),
            asked => asked,
        };
        let settings = (prompt.is_none()).then(|| self.settings.clone());
        let gen = self.describe_gen;
        // Bake the in-RAM rotation override: the model should see the pixels upright.
        let rot = self.capture_rotation(item, &frame);
        let coming = self.library_picture_to_describe(item, &frame, &cancel);
        let (source, at) = self.deck_to_read(item);
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_cancel = cancel.clone();
        let clock = perf_on().then(Instant::now);
        std::thread::spawn(move || {
            let (describer, cancel) = (describer.as_ref(), &worker_cancel);
            let ask = |facts: Option<&crate::app_core::ItemDetails>| {
                prompt.unwrap_or_else(|| {
                    let facts = facts.map_or(&[][..], |d| &d.fields);
                    file_prompt(source.name(at), facts, &settings.unwrap_or_default())
                })
            };
            let answer = match coming {
                Some(picture) => {
                    let prompt = ask(None);
                    crate::describe::describe_arrival(&picture, rot, &prompt, describer, cancel)
                }
                None => {
                    let deck = source.as_ref();
                    let prompt = |img: &blaze_decode::DecodedImage| {
                        let facts = img.facts.as_ref();
                        ask(facts.and_then(|f| f.downcast_ref()))
                    };
                    crate::describe::describe_job(deck, at, &frame, rot, prompt, describer, cancel)
                }
            };
            // Times only: what's in the photo is nobody's business.
            if let Some(clock) = clock {
                let ms = clock.elapsed().as_millis();
                let what = match (&answer, cancel.load(std::sync::atomic::Ordering::Relaxed)) {
                    (_, true) => "called off",
                    (Ok(_), _) => "an answer",
                    (Err(_), _) => "no answer",
                };
                eprintln!("[perf] describe: {what} after {ms} ms");
            }
            let _ = tx.send(answer);
        });
        self.describe_scan = Some(crate::describe::DescribeScan {
            gen,
            item,
            frame: key,
            question,
            backend: self.settings.describe_backend,
            copy_when_done: false,
            partly: Default::default(),
            cancel,
            rx,
        });
    }

    /// Ask for a summary of the text on the screen, or of its beginning. Somebody has asked for it just now.
    fn summarize(
        &mut self,
        item: usize,
        describer: Box<dyn crate::describe::Describer>,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let open = self.text_view.open.as_ref().filter(|o| o.item == item);
        let Some((session, view)) = open.map(|o| o.of_the_file()) else {
            return;
        };
        let Some(window) = view.window() else {
            return;
        };
        let (beginning, more) = session.beginning(window, crate::summary::BYTES);
        let name = self.source.name(item).to_string();
        let long = self.settings.describe_max_tokens;
        let partly = Arc::<std::sync::atomic::AtomicBool>::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let (cuts, stop) = (partly.clone(), cancel.clone());
        std::thread::spawn(move || {
            let text = || beginning.poll(None);
            let about = (name.as_str(), long);
            let flags = (&*cuts, &*stop);
            let by = describer.as_ref();
            let _ = tx.send(crate::describe::summary_job(text, more, about, by, flags));
        });
        self.describe_scan = Some(crate::describe::DescribeScan {
            gen: self.describe_gen,
            item,
            frame: self.frame_key(item),
            question: None,
            backend: self.settings.describe_backend,
            copy_when_done: false,
            partly,
            cancel,
            rx,
        });
    }

    /// Pick up a finished describe (called each tick). A result from before a playlist
    /// rebuild is dropped. Cache completed results, but disconnect a still-running request
    /// after navigation unless the user explicitly asked to copy its answer.
    pub fn poll_describe_scan(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let outcome = {
            let Some(s) = self.describe_scan.as_mut() else {
                return;
            };
            match s.rx.try_recv() {
                Ok(result) => {
                    match s.partly.load(std::sync::atomic::Ordering::Relaxed) {
                        true => self.text_view.partly.insert(s.item),
                        false => self.text_view.partly.remove(&s.item),
                    };
                    let asked = (s.question.take(), s.backend);
                    Some((s.gen, s.item, s.frame, s.copy_when_done, asked, result))
                }
                // Nothing is on screen for a moment while a library's album is put up again.
                Err(TryRecvError::Empty)
                    if !s.copy_when_done
                        && self.displayed_item.or(self.target_item) != Some(s.item) =>
                {
                    None
                }
                Err(TryRecvError::Empty) => return, // still describing
                Err(TryRecvError::Disconnected) => None, // worker died
            }
        };
        self.describe_scan = None;
        let Some((gen, item, frame, copy, (question, backend), result)) = outcome else {
            return;
        };
        if gen != self.describe_gen {
            return; // deck rebuilt while describing — stale indices
        }
        if let (Err(crate::describe::DescribeError::NothingSetUp(why)), false) = (&result, copy) {
            if backend != self.settings.describe_backend {
                return; // it was about a server that nobody wants any more
            }
            // The attempt took a while, and the model may have come in the meantime.
            let here = self.displayed_item == Some(item) && self.frame_key(item) == frame;
            if here && self.host_model_is_ready() {
                self.ensure_describe_scan(question);
                return;
            }
            if self.wait_for_model(item, question, why) {
                return;
            }
        }
        // Store the description, or the backend error as a one-line user message.
        self.descriptions
            .insert(item, result.map_err(|e| e.user_message()));
        self.frame_capture.described.insert(item, frame);
        if self.slot_content() == Some(SlotContent::Describe) && self.displayed_item == Some(item) {
            self.show_overlay();
        }
        // A deferred Copy AI description: copy the text now, or toast the error.
        if copy {
            match self.descriptions.get(&item) {
                Some(Ok(text)) => {
                    self.effects.push(contract::CoreEffect::WriteClipboard(
                        contract::ClipboardPayload::Text {
                            text: text.clone(),
                            toast: Some(self.copied_description(item).to_string()),
                        },
                    ));
                }
                Some(Err(msg)) => {
                    let msg = msg.clone();
                    self.show_toast(&msg);
                }
                None => {}
            }
        }
    }

    /// **Speak descriptions** (task #159), level-triggered from the tick: speak what the
    /// Describe tab shows for the parked photo (a description, an Ask answer, or the error a
    /// listener would otherwise never hear), once; stop the moment that stops being true
    /// (navigation, a held nav key, the tab closing, the setting turned off). Coming back to a
    /// described photo speaks it again. Shells use the OS's own on-device voice, so nothing
    /// leaves the machine (Second Directive); Linux has no speech and hides the setting.
    ///
    /// Cheap enough for every tick: one settings check while off, a few lookups and a string
    /// compare while on. It allocates only when it actually speaks.
    pub(super) fn update_speech(&mut self) {
        let target = if self.settings.speak_descriptions
            && self.held_nav().is_none()
            && self.tool_up(crate::tools::Tool::Describe).is_some()
        {
            self.displayed_item.and_then(|item| {
                let said = self.descriptions.get(&item);
                let said = said.map(|r| r.as_ref().unwrap_or_else(|e| e));
                let said = said.or_else(|| self.waits_for_model(item).map(|w| &w.text));
                said.map(|text| (item, text))
            })
        } else {
            None
        };
        let current = self.spoken.as_ref().map(|(i, t)| (*i, t));
        if target == current {
            return;
        }
        match target {
            Some((item, text)) => {
                let text = text.clone();
                self.effects
                    .push(contract::CoreEffect::Speak(crate::describe::speakable(
                        &text,
                    )));
                self.spoken = Some((item, text));
            }
            None => {
                self.effects.push(contract::CoreEffect::StopSpeech);
                self.spoken = None;
            }
        }
    }

    /// Build the describer from settings (task #44, the owner-accepted policy):
    ///
    /// - **Auto** → the host's on-device model ([`AppCore::host_describer`] — Apple's on
    ///   macOS 27+) when it's available, since it is private by construction and needs no
    ///   setup; else the configured endpoint.
    /// - **Apple on-device** → only the host's model; never falls through to a server.
    /// - **Local endpoint** → only the endpoint.
    ///
    /// `Err` is the one-line message the panel shows instead (no backend, or why Apple's
    /// model can't be used right now).
    fn describer_from_settings(
        &self,
        cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Box<dyn crate::describe::Describer>, String> {
        use crate::describe::{Describer, LocalEndpoint, OnHost, Untouched};
        use crate::settings::DescribeBackend;
        const NO_BACKEND: &str = "No description backend is set up (Settings ▸ AI).";
        let on_host = |host: &Arc<dyn crate::describe::HostDescriber>| -> Box<dyn Describer> {
            Box::new(OnHost {
                host: Arc::clone(host),
                max_tokens: self.settings.describe_max_tokens,
            })
        };
        let endpoint = || {
            let url = self.settings.describe_endpoint.trim();
            (!url.is_empty()).then(|| {
                let mut backend = LocalEndpoint::new(
                    url.to_string(),
                    self.settings.describe_model.clone(),
                    self.settings.describe_max_tokens,
                );
                backend.cancel = cancel.clone();
                backend
            })
        };
        let host = self.host_describer.as_ref();
        match self.settings.describe_backend {
            DescribeBackend::AppleOnDevice => match host {
                Some(h) => h.availability().map(|()| on_host(h)),
                None => Err(
                    "Apple's on-device model needs a Mac with macOS 27 or later and \
                             Apple Intelligence."
                        .to_string(),
                ),
            },
            DescribeBackend::LocalEndpoint => match endpoint() {
                Some(server) => Ok(Box::new(server)),
                None => Err(NO_BACKEND.to_string()),
            },
            DescribeBackend::Auto => {
                let host_status = host.map(|h| (h, h.availability()));
                if let Some((h, Ok(()))) = host_status {
                    return Ok(on_host(h));
                }
                // Say why the on-device model is out, rather than only "set something up".
                let setup = match host_status {
                    Some((_, Err(why))) => format!(
                        "{why} You can also connect your own model server in Settings ▸ AI."
                    ),
                    _ => "AI descriptions need a model server, such as LM Studio. Connect one in \
                          Settings ▸ AI."
                        .to_string(),
                };
                match endpoint() {
                    None => Err(setup),
                    Some(server) if self.nothing_set_up() => {
                        Ok(Box::new(Untouched { server, setup }))
                    }
                    Some(server) => Ok(Box::new(server)),
                }
            }
        }
    }

    /// The description of `item` that waits for the host's model.
    pub(super) fn waits_for_model(&self, item: usize) -> Option<&crate::describe::WaitingForModel> {
        self.describe_wait.as_ref().filter(|w| w.item == item)
    }

    fn host_model_is_ready(&self) -> bool {
        let host = self.host_describer.as_ref();
        host.is_some_and(|h| h.availability().is_ok())
    }

    /// Why the host's model can't describe now, in the words for the backend that's chosen.
    fn why_no_model(&self) -> String {
        match self.describer_from_settings(&Default::default()) {
            Err(why) => why,
            Ok(server) => server.setup_hint().unwrap_or_default().to_string(),
        }
    }

    /// Someone wants `item` described, and there's no model for it: `why`. If the host's own can still
    /// come, the description waits for that. Returns false when there's nothing to wait for.
    fn wait_for_model(&mut self, item: usize, question: Option<String>, why: &str) -> bool {
        let backend = self.settings.describe_backend;
        let host = self.host_describer.as_ref();
        let host = host.filter(|_| backend != crate::settings::DescribeBackend::LocalEndpoint);
        let coming = host.and_then(|h| h.coming());
        // What moves will be another picture by then.
        let here = self.displayed_item == Some(item) && !self.frame_is_moving(item);
        let Some(by_itself) = coming.filter(|_| here) else {
            return false;
        };
        let then = match question {
            Some(_) => "Your answer comes by itself once the model is ready.",
            None if self.item_is_text(item) => {
                "Your summary starts by itself once the model is ready."
            }
            None => "Your description starts by itself once the model is ready.",
        };
        self.describe_wait = Some(crate::describe::WaitingForModel {
            item,
            frame: self.frame_key(item),
            question,
            text: format!("{why} {then}"),
            by_itself,
            backend,
            look: self.now + crate::describe::MODEL_LOOK,
        });
        if self.slot_content() == Some(SlotContent::Describe) {
            self.show_overlay();
        }
        true
    }

    /// Start a description that waits for the host's model once that's there, and keep what the panel says
    /// about it up to date.
    pub(super) fn tick_model_wait(&mut self) {
        let Some(wait) = self.describe_wait.as_ref() else {
            return;
        };
        // Someone on the way to another photo still has this one on screen.
        let leaving = self.target_item.is_some_and(|t| t != wait.item);
        let gone = self.displayed_item.is_some_and(|d| d != wait.item);
        // Moving the tool to another place doesn't end the wait. Taking it away does.
        let open = self.tool_kept(crate::tools::Tool::Describe);
        let same = wait.backend == self.settings.describe_backend;
        // A library's album that's put up again has nothing on screen for a moment.
        let up = self.displayed_item.is_some() && self.library_photo_is_up();
        let moved = up && self.frame_key(wait.item) != wait.frame;
        if leaving || gone || moved || !open || !same {
            self.describe_wait = None;
            return;
        }
        if self.now < wait.look {
            return;
        }
        if !up {
            let soon = self.now + Duration::from_millis(250);
            self.describe_wait.as_mut().unwrap().look = soon;
            return;
        }
        let (item, question) = (wait.item, wait.question.clone());
        self.describe_wait = None;
        if self.host_model_is_ready() {
            self.ensure_describe_scan(question);
        } else {
            let why = self.why_no_model();
            if !self.wait_for_model(item, question, &why) {
                let key = self.frame_key(item);
                self.descriptions.insert(item, Err(why));
                self.frame_capture.described.insert(item, key);
            }
        }
        if self.slot_content() == Some(SlotContent::Describe) {
            self.show_overlay();
        }
    }

    /// Whether the AI settings are still the ones Blaze comes with.
    fn nothing_set_up(&self) -> bool {
        let (now, ours) = (&self.settings, crate::settings::Settings::default());
        now.describe_backend == ours.describe_backend
            && now.describe_endpoint.trim() == ours.describe_endpoint
            && now.describe_model.trim().is_empty()
    }

    /// The default describe prompt for `item`: salient EXIF + filename/folder framed as
    /// unverified (`prompt::build_prompt`), honoring a `describe_prompt` custom template. `None`
    /// when a photo's facts would have to be read from its file first, which takes a worker.
    pub(super) fn default_describe_prompt(&mut self, item: usize) -> Option<String> {
        if self.source.remote() {
            let ctx = self.library_context(item);
            return Some(prompt_for(&ctx, &self.settings));
        }
        let known = |d: &crate::app_core::ItemDetails| {
            d.probe_state != crate::media_details::ProbeState::Loading
        };
        if crate::media_details::is_photo(self.source.as_ref(), item)
            && !self.item_is_model(item)
            && !self.exif_cache.get(&item).is_some_and(known)
        {
            return None;
        }
        self.ensure_exif_cached(item);
        let exif = self.exif_cache.get(&item).map(|d| d.fields.as_slice());
        let name = self.source.name(item);
        Some(file_prompt(name, exif.unwrap_or(&[]), &self.settings))
    }

    /// A cached reply or a worker using the previous budget would mask a length
    /// change on the same image. Leave regeneration to D or opt-in auto-describe.
    pub(super) fn apply_description_length(&mut self, previous: u32) {
        if self.settings.describe_max_tokens != previous {
            self.descriptions.clear();
            self.frame_capture.described.clear();
            self.describe_scan = None;
        }
    }

    /// What's being read or sent for a description goes no further once somebody has chosen another model or server, or no
    /// descriptions by themselves.
    pub(super) fn apply_description_server(&mut self, old: &crate::settings::Settings) {
        let new = &self.settings;
        let elsewhere = (
            old.describe_backend,
            &old.describe_endpoint,
            &old.describe_model,
        ) != (
            new.describe_backend,
            &new.describe_endpoint,
            &new.describe_model,
        );
        let off = old.describe_auto && !new.describe_auto;
        let by_itself = |s: &crate::describe::DescribeScan| s.question.is_none();
        if elsewhere || off && self.describe_scan.as_ref().is_some_and(by_itself) {
            self.describe_scan = None;
        }
    }

    fn copied_description(&self, item: usize) -> &'static str {
        match self.item_is_text(item) {
            true => "Copied summary",
            false => "Copied description",
        }
    }

    /// **Copy AI description** (Edit / context menu, task #44): put the current photo's
    /// description on the clipboard. Uses the cached description when present; otherwise
    /// kicks the describe off-thread and copies when it lands (`copy_when_done`, the
    /// Copy-Text-from-Image shape). A cached *error* is cleared and retried (conditions may
    /// have changed). An explicit user command; the result is RAM-only (privacy #2).
    pub fn copy_description(&mut self) {
        if self.reject_locked_pdf() {
            return;
        }
        let Some(item) = self.displayed_item else {
            self.show_toast("Nothing to copy");
            return;
        };
        let copied = self.copied_description(item);
        if let Some(Ok(text)) = self.descriptions.get(&item) {
            self.effects.push(contract::CoreEffect::WriteClipboard(
                contract::ClipboardPayload::Text {
                    text: text.clone(),
                    toast: Some(copied.to_string()),
                },
            ));
            return;
        }
        // No usable description yet (never generated, or a stale error) — generate one and
        // copy when it lands.
        self.descriptions.remove(&item);
        self.ensure_describe_scan(None);
        match self.describe_scan.as_mut() {
            Some(scan) if scan.item == item => {
                scan.copy_when_done = true;
                let text = self.item_is_text(item);
                self.show_toast(if text {
                    "Summarizing…"
                } else {
                    "Describing…"
                });
            }
            // No backend → `ensure_describe_scan` cached the setup-hint error instead of
            // spawning; surface it rather than leaving the user without feedback.
            _ => {
                if let Some(Err(msg)) = self.descriptions.get(&item) {
                    let msg = msg.clone();
                    self.show_toast(&msg);
                } else if self.waits_for_model(item).is_some() {
                    let msg = self.why_no_model();
                    self.show_toast(&msg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{clipboard_text_effects, test_core};

    fn feed_describe(
        core: &mut AppCore,
        item: usize,
        r: Result<String, crate::describe::DescribeError>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(r).unwrap();
        core.describe_scan = Some(crate::describe::DescribeScan {
            gen: core.describe_gen,
            cancel: Default::default(),
            item,
            frame: Default::default(),
            question: None,
            partly: Default::default(),
            backend: core.settings.describe_backend,
            copy_when_done: false,
            rx,
        });
    }

    #[test]
    fn response_length_selects_the_instruction_and_keeps_unverified_context() {
        let mut core = test_core();
        core.source = crate::app_core_impl::test_support::five_photos();
        core.exif_cache
            .insert(0, crate::app_core::ItemDetails::ready(10, vec![]));
        for (limit, cue) in [
            (256, "one short sentence"),
            (512, "two or three concise sentences"),
            (1024, "one short paragraph"),
        ] {
            core.settings.describe_max_tokens = limit;
            let prompt = core.default_describe_prompt(0).unwrap();
            assert!(prompt.contains(cue), "{limit}: {prompt}");
            assert!(!prompt.contains("mood"));
            assert!(prompt.contains(crate::prompt::CONTEXT_PREAMBLE));
            assert!(prompt.contains("Filename: a.jpg"));
            core.settings.describe_prompt = Some("Read {filename}.".into());
            assert_eq!(core.default_describe_prompt(0).unwrap(), "Read a.jpg.");
            core.settings.describe_prompt = None;
        }
    }

    #[test]
    fn response_length_change_discards_old_results_without_starting_a_request() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        core.descriptions.insert(0, Ok("old text".into()));
        core.frame_capture
            .described
            .insert(0, crate::frame_capture::FrameKey::Page(2));
        feed_describe(&mut core, 1, Ok("late text".into()));
        let old = core.settings.clone();
        core.settings.speak_descriptions = !old.speak_descriptions;
        core.apply_description_length(old.describe_max_tokens);
        assert_eq!(core.descriptions[&0].as_deref(), Ok("old text"));
        assert!(core.describe_scan.is_some());

        core.settings.describe_max_tokens = 1024;
        core.apply_description_length(old.describe_max_tokens);
        assert!(core.describe_scan.is_none());
        core.poll_describe_scan();
        assert!(core.descriptions.is_empty());
        assert!(core.frame_capture.described.is_empty());
        assert!(core.describe_is_stale());
    }

    /// ⛔ **Privacy (Second Directive), task #137.** A generation prompt must never
    /// reach the describe context. Describe can post the image and its context to a
    /// **user-configured endpoint** — so leaking the prompt here would ship the
    /// user's own (often personal) prompt text to a server as a silent byproduct of
    /// pressing `D`, with no opt-in and no warning.
    ///
    /// `build_context` happens to read only `ItemDetails::fields` today, so this
    /// passes by construction — which is exactly why it needs a test. That is an
    /// accident of the current code, not a guarantee, and the obvious "improvement"
    /// of feeding richer metadata to the describer would silently break it.
    #[test]
    fn a_generation_prompt_never_reaches_the_describe_prompt() {
        use crate::genmeta::{GenTool, GenerationMeta};
        let mut core = test_core();
        core.displayed_item = Some(0);
        // Seed the cache directly: `ensure_exif_cached` returns early when the
        // entry exists, so this is the item's metadata as far as describe is
        // concerned — no filesystem needed.
        let mut gen = GenerationMeta {
            tool: GenTool::ComfyUI,
            positive: None,
            negative: None,
            model: Some("SECRETMODEL".into()),
            loras: Vec::new(),
            params: vec![("Seed".into(), "SECRETSEED".into())],
            passes: Vec::new(),
            has_payload: true,
        };
        gen.positive = Some(crate::genmeta::PromptText {
            text: Some("SECRETPROMPT a very private thing".into()),
            source: crate::genmeta::PromptSource::Literal,
        });
        core.exif_cache.insert(
            0,
            crate::app_core::ItemDetails::ready(10, vec![("Make".into(), "Canon".into())])
                .with_gen(Some(gen)),
        );

        let prompt = core.default_describe_prompt(0).unwrap();
        for secret in ["SECRETPROMPT", "SECRETMODEL", "SECRETSEED"] {
            assert!(
                !prompt.contains(secret),
                "generation metadata leaked into the describe prompt ({secret}): {prompt}"
            );
        }
        // The ordinary EXIF path still works, so this is a real boundary rather
        // than an empty context that would pass vacuously.
        assert!(
            prompt.contains("Canon"),
            "the EXIF camera fact should still reach the describer: {prompt}"
        );
    }

    /// A stand-in for Apple's on-device model: `availability` as given; `describe` answers
    /// "on-device" and records the length cap it was handed.
    struct FakeHost {
        availability: Result<(), String>,
        asked_max_tokens: std::sync::Mutex<Option<u32>>,
    }

    impl crate::describe::HostDescriber for FakeHost {
        fn availability(&self) -> Result<(), String> {
            self.availability.clone()
        }
        fn describe(
            &self,
            _about: crate::describe::About,
            _prompt: &str,
            max_tokens: u32,
        ) -> Result<String, crate::describe::DescribeError> {
            *self.asked_max_tokens.lock().unwrap() = Some(max_tokens);
            Ok("on-device".to_string())
        }
    }

    fn with_host(availability: Result<(), String>) -> (AppCore, Arc<FakeHost>) {
        let mut core = test_core();
        let host = Arc::new(FakeHost {
            availability,
            asked_max_tokens: Default::default(),
        });
        core.host_describer = Some(host.clone());
        // A configured endpoint nothing listens on: refused at once, so a test can tell
        // which backend the policy picked without a network round trip.
        core.settings.describe_endpoint = "http://127.0.0.1:1/v1".to_string();
        (core, host)
    }

    /// Run whichever describer the policy picked on an empty image.
    fn describe_with_policy(core: &AppCore) -> Result<Result<String, DescribeError>, String> {
        let image = crate::describe::PreparedImage { jpeg: Vec::new() };
        core.describer_from_settings(&Default::default())
            .map(|d| d.describe((&image).into(), "Describe it."))
    }

    use crate::describe::DescribeError;
    use crate::settings::DescribeBackend;

    #[test]
    fn auto_prefers_the_on_device_model_when_it_is_available() {
        let (mut core, host) = with_host(Ok(()));
        core.settings.describe_max_tokens = 1024;
        assert_eq!(describe_with_policy(&core), Ok(Ok("on-device".to_string())));
        assert_eq!(
            *host.asked_max_tokens.lock().unwrap(),
            Some(1024),
            "the length preset reaches the on-device model"
        );
    }

    #[test]
    fn auto_falls_back_to_the_endpoint_when_the_on_device_model_is_out() {
        let (core, _) = with_host(Err("Apple Intelligence is turned off.".to_string()));
        assert_eq!(
            describe_with_policy(&core),
            Ok(Err(DescribeError::Unreachable)),
            "the endpoint was tried"
        );
        // …and with no endpoint either, the panel says why the on-device model is out.
        let (mut core, _) = with_host(Err("Apple Intelligence is turned off.".to_string()));
        core.settings.describe_endpoint = String::new();
        let why = describe_with_policy(&core).unwrap_err();
        assert!(
            why.starts_with("Apple Intelligence is turned off."),
            "{why}"
        );
        assert!(why.contains("model server"), "{why}");
    }

    /// Nothing set up, and nothing at the address Blaze comes with: say what's needed, not that
    /// a server the person never heard of is down.
    #[test]
    fn with_nothing_set_up_it_says_what_descriptions_need() {
        use crate::describe::{Describer, PreparedImage, Untouched};
        let ours = crate::settings::Settings::default().describe_endpoint;
        let refused = |core: &AppCore, setup: &str| {
            let server = crate::describe::LocalEndpoint::new("http://127.0.0.1:1/v1", "", 64);
            let setup = setup.to_string();
            let image = PreparedImage { jpeg: Vec::new() };
            let told = Untouched { server, setup }
                .describe((&image).into(), "?")
                .unwrap_err();
            // The same words as with no address at all.
            assert_eq!(told.user_message(), describe_with_policy(core).unwrap_err());
        };
        let (mut core, _) = with_host(Err("Apple's on-device model needs macOS 27.".to_string()));
        core.settings.describe_endpoint = String::new();
        let mac = "Apple's on-device model needs macOS 27. You can also connect your own model \
                   server in Settings ▸ AI.";
        refused(&core, mac);
        let mut core = test_core();
        core.settings.describe_endpoint = String::new();
        let others = "AI descriptions need a model server, such as LM Studio. Connect one in \
                      Settings ▸ AI.";
        refused(&core, others);

        // Only while nothing was changed. Someone's own server that's off is still "can't reach".
        for (url, model, backend, untouched) in [
            (ours.as_str(), "", DescribeBackend::Auto, true),
            ("http://127.0.0.1:1/v1", "", DescribeBackend::Auto, false),
            (ours.as_str(), "gemma", DescribeBackend::Auto, false),
            (ours.as_str(), "", DescribeBackend::LocalEndpoint, false),
        ] {
            core.settings.describe_endpoint = url.to_string();
            core.settings.describe_model = model.to_string();
            core.settings.describe_backend = backend;
            let picked = core.describer_from_settings(&Default::default()).unwrap();
            let hint = picked.setup_hint();
            assert_eq!(
                hint,
                untouched.then_some(others),
                "{url} {model} {backend:?}"
            );
        }
    }

    // --- waiting for the host's model (task #296) ---

    /// Apple's model on a Mac that doesn't have it yet.
    struct Late {
        now: std::sync::Mutex<(Result<(), String>, Option<bool>)>,
        prompts: std::sync::Mutex<Vec<String>>,
        looks: std::sync::atomic::AtomicUsize,
    }

    impl Late {
        fn is(&self, state: Result<(), &str>, coming: Option<bool>) {
            *self.now.lock().unwrap() = (state.map_err(str::to_string), coming);
        }
    }

    impl crate::describe::HostDescriber for Late {
        fn availability(&self) -> Result<(), String> {
            self.looks
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.now.lock().unwrap().0.clone()
        }
        fn coming(&self) -> Option<bool> {
            self.now.lock().unwrap().1
        }
        fn describe(
            &self,
            _about: crate::describe::About,
            prompt: &str,
            _: u32,
        ) -> Result<String, crate::describe::DescribeError> {
            self.prompts.lock().unwrap().push(prompt.into());
            Ok("on-device".to_string())
        }
    }

    /// A photo on screen, D pressed, and Apple's model still on its way.
    fn asked_too_early(backend: DescribeBackend) -> (AppCore, Arc<Late>) {
        let mut core = test_core();
        core.source = crate::app_core_impl::test_support::five_photos();
        core.displayed_item = Some(0);
        core.native_toast = true;
        let host = Arc::new(Late {
            now: std::sync::Mutex::new((Err("Not ready.".into()), Some(true))),
            prompts: Default::default(),
            looks: Default::default(),
        });
        core.host_describer = Some(host.clone());
        core.settings.describe_backend = backend;
        core.settings.describe_endpoint = String::new();
        core.describe_image();
        assert!(core.describe_scan.is_none());
        (core, host)
    }

    fn waits(core: &AppCore) -> Option<(String, bool)> {
        match core.describe_panel().body {
            crate::panels::DescribeBody::Waiting(text, by_itself) => Some((text, by_itself)),
            _ => None,
        }
    }

    fn later(core: &mut AppCore) {
        core.now += crate::describe::MODEL_LOOK;
        core.tick_model_wait();
    }

    #[test]
    fn a_description_waits_for_the_model_and_starts_by_itself() {
        for backend in [DescribeBackend::AppleOnDevice, DescribeBackend::Auto] {
            let (mut core, host) = asked_too_early(backend);
            let (text, by_itself) = waits(&core).expect("not an error");
            assert!(text.starts_with("Not ready."), "{text}");
            assert!(text.ends_with("Your description starts by itself once the model is ready."));
            assert!(by_itself);
            // Something is in the way, and then not any more.
            host.is(Err("Siri speaks another language."), Some(false));
            later(&mut core);
            let (text, by_itself) = waits(&core).unwrap();
            assert!(text.starts_with("Siri speaks"), "{text}");
            assert!(!by_itself);
            host.is(Ok(()), None);
            later(&mut core);
            let scan = core.describe_scan.as_ref().expect("it starts");
            assert_eq!((scan.item, scan.copy_when_done), (0, false));
            assert!(core.describe_wait.is_none());
        }
    }

    #[test]
    fn a_question_isnt_forgotten() {
        let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
        core.ask_describe("What bird is this?".into());
        let (text, _) = waits(&core).unwrap();
        assert!(text.ends_with("Your answer comes by itself once the model is ready."));
        host.is(Ok(()), None);
        later(&mut core);
        let scan = core.describe_scan.as_ref().unwrap();
        assert_eq!(scan.question.as_deref(), Some("What bird is this?"));
    }

    /// Nothing is described that nobody is waiting for.
    #[test]
    fn moving_on_closing_the_panel_and_another_backend_call_it_off() {
        let leave: [fn(&mut AppCore); 4] = [
            |core| core.displayed_item = Some(1),
            |core| core.describe_image(), // D closes the tab
            |core| core.panels.inspector = Some(InspectorTab::Details),
            |core| core.settings.describe_backend = DescribeBackend::LocalEndpoint,
        ];
        for (n, leave) in leave.into_iter().enumerate() {
            let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
            leave(&mut core);
            core.tick_model_wait();
            assert!(core.describe_wait.is_none(), "{n}");
            // Back again, it's not remembered.
            core.displayed_item = Some(0);
            core.panels.inspector = Some(InspectorTab::Describe);
            host.is(Ok(()), None);
            later(&mut core);
            assert!(core.describe_scan.is_none(), "{n}");
        }
    }

    /// With two tools at once (task #351), moving Describe to another place doesn't call the wait off. Taking
    /// it away does, as closing the panel did.
    #[test]
    fn a_wait_goes_on_when_the_tool_only_moves() {
        use crate::tools::{Shown, Tool};
        let (mut core, _host) = asked_too_early(DescribeBackend::AppleOnDevice);
        // The shell says what's on screen: Describe beside Details, and the Inspector's own tab is Details now.
        let (details, describe) = (Tool::Details, Tool::Describe);
        core.present_tools(&[(details, Shown::ByCommand), (describe, Shown::ByCommand)]);
        core.panels.inspector = Some(InspectorTab::Details);
        core.tick_model_wait();
        assert!(core.describe_wait.is_some(), "it's still on screen");
        // A layout puts it somewhere else.
        core.present_tools(&[(describe, Shown::ByLayout)]);
        core.tick_model_wait();
        assert!(core.describe_wait.is_some(), "moved, not taken away");
        core.present_tools(&[(details, Shown::ByCommand)]);
        core.tick_model_wait();
        assert!(core.describe_wait.is_none(), "gone from the screen");
    }

    #[test]
    fn the_model_is_asked_after_now_and_then() {
        use std::sync::atomic::Ordering;
        let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
        let before = host.looks.load(Ordering::Relaxed);
        let look = core.describe_wait.as_ref().unwrap().look;
        assert_eq!(look, core.now + crate::describe::MODEL_LOOK);
        for _ in 0..100 {
            core.now += Duration::from_millis(8);
            core.ensure_describe_scan(None); // as an automatic description would
            core.tick_model_wait();
        }
        assert_eq!(host.looks.load(Ordering::Relaxed), before);
        later(&mut core);
        assert!(host.looks.load(Ordering::Relaxed) > before);
        assert!(waits(&core).is_some());
    }

    /// D, or a question, right after a folder was opened: its first photo isn't on screen yet, and the last one still is. Nothing leaves the computer about a
    /// photo nobody has seen. It begins by itself once that's there, and not at all if the tool has been closed by then.
    #[test]
    fn nothing_is_described_before_its_on_screen() {
        use crate::tools::{Shown, Tool};
        let opened = || {
            let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
            core.describe_wait = None;
            host.is(Ok(()), None);
            core.target_item = Some(0);
            core.displayed_item = Some(0);
            (core.current, core.presented_epoch) = (None, None);
            core.native_inspector = true;
            core
        };
        let comes_up = |core: &mut AppCore| {
            core.current = Some(crate::meta::PhotoMeta {
                rel: "a.jpg".into(),
                w: 100,
                h: 80,
                size: None,
                codec: "PNG",
                animated: None,
                pages: None,
                model: None,
                recovered: None,
                taken: None,
                song: None,
                karaoke: false,
            });
            core.mark_resolved(0);
        };
        for question in [None, Some("Who is that?".to_string())] {
            let mut core = opened();
            core.ensure_describe_scan(question.clone());
            assert!(core.describe_scan.is_none() && core.describe_wait.is_none());
            assert!(!core.descriptions.contains_key(&0));
            assert_eq!(core.frame_capture.describe_soon, Some(question.clone()));
            core.present_tools(&[(Tool::Describe, Shown::ByCommand)]);
            core.tick_tools(false);
            assert!(core.describe_scan.is_none(), "still not there");
            comes_up(&mut core);
            core.tick_tools(false);
            assert!(core.frame_capture.describe_soon.is_none());
            let begun = core.describe_scan.is_some() || core.descriptions.contains_key(&0);
            assert!(begun, "{question:?}");
        }
        let mut core = opened();
        core.ensure_describe_scan(None);
        comes_up(&mut core);
        core.present_tools(&[(Tool::Details, Shown::ByCommand)]);
        core.tick_tools(false);
        assert!(core.frame_capture.describe_soon.is_none());
        assert!(core.describe_scan.is_none(), "nobody wants it any more");
    }

    /// Someone turns Apple Intelligence off for good, or this Mac can't.
    #[test]
    fn without_hope_its_an_error() {
        let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
        host.is(Err("This Mac can't."), None);
        later(&mut core);
        assert!(core.describe_wait.is_none());
        let body = core.describe_panel().body;
        let wrong = crate::panels::DescribeBody::Error("This Mac can't.".into());
        assert_eq!(body, wrong);
    }

    /// Automatic, with LM Studio's usual address and nobody there: only that attempt tells.
    #[test]
    fn it_waits_as_well_after_nobody_answers_at_the_usual_address() {
        let (mut core, _host) = asked_too_early(DescribeBackend::Auto);
        core.describe_wait = None;
        let why = "Not ready. You can also connect your own.".to_string();
        feed_describe(&mut core, 0, Err(DescribeError::NothingSetUp(why.clone())));
        core.describe_scan.as_mut().unwrap().question = Some("Who?".into());
        core.poll_describe_scan();
        let (text, _) = waits(&core).unwrap();
        assert!(
            text.starts_with(&why) && text.contains("Your answer"),
            "{text}"
        );
        assert!(core.descriptions.is_empty());
        // Someone's own server that's off is an error, whatever Apple's model does.
        core.describe_wait = None;
        feed_describe(&mut core, 0, Err(DescribeError::Unreachable));
        core.poll_describe_scan();
        assert!(waits(&core).is_none() && core.descriptions[&0].is_err());
    }

    /// That attempt takes a few seconds, and a lot can happen meanwhile.
    #[test]
    fn what_changed_during_the_attempt_counts() {
        let nothing = || Err(DescribeError::NothingSetUp("Nobody there.".into()));
        // The model has come.
        let (mut core, host) = asked_too_early(DescribeBackend::Auto);
        core.describe_wait = None;
        feed_describe(&mut core, 0, nothing());
        core.describe_scan.as_mut().unwrap().question = Some("Who?".into());
        host.is(Ok(()), None);
        core.poll_describe_scan();
        let scan = core
            .describe_scan
            .as_ref()
            .expect("it asks the model at once");
        assert_eq!(scan.question.as_deref(), Some("Who?"));
        // Another backend was chosen.
        let (mut core, _host) = asked_too_early(DescribeBackend::Auto);
        core.describe_wait = None;
        feed_describe(&mut core, 0, nothing());
        core.settings.describe_backend = DescribeBackend::AppleOnDevice;
        core.poll_describe_scan();
        assert!(core.describe_wait.is_none() && core.describe_scan.is_none());
        assert!(core.descriptions.is_empty());
    }

    /// B is still loading, so A is on screen, and nobody is interested in A any more.
    #[test]
    fn whoever_is_on_the_way_to_another_photo_doesnt_wait() {
        let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
        core.target_item = Some(1);
        host.is(Ok(()), None);
        later(&mut core);
        assert!(core.describe_wait.is_none() && core.describe_scan.is_none());
    }

    /// A question about a paused frame is never asked about another one, and one about a video that's
    /// playing isn't kept at all.
    #[test]
    fn a_video_that_goes_on_calls_the_wait_off() {
        use crate::video::VideoSessionState as S;
        let at = |core: &mut AppCore, state: S, secs: u64| {
            let id = crate::video::VideoSessionId(7);
            let mut p = crate::video_native::NativeVideoProxy::new(0, id, true);
            p.on_state_changed(id, state);
            p.set_position(Duration::from_secs(secs));
            core.video = Some(crate::video_native::ActiveVideoBackend::Native(p));
        };
        let ask = |core: &mut AppCore| {
            core.describe_wait = None;
            core.descriptions.clear();
            core.ask_describe("What happens here?".into());
        };
        let (mut core, host) = asked_too_early(DescribeBackend::AppleOnDevice);
        at(&mut core, S::Paused, 3);
        ask(&mut core);
        later(&mut core);
        assert!(waits(&core).is_some(), "it stays while the video does");
        at(&mut core, S::Paused, 9);
        host.is(Ok(()), None);
        later(&mut core);
        assert!(core.describe_wait.is_none() && core.describe_scan.is_none());

        host.is(Err("Not ready."), Some(true));
        at(&mut core, S::Playing, 3);
        ask(&mut core);
        assert!(core.describe_wait.is_none());
        let body = core.describe_panel().body;
        assert_eq!(
            body,
            crate::panels::DescribeBody::Error("Not ready.".into())
        );
    }

    /// Copying says why not, and doesn't wait where nobody sees it.
    #[test]
    fn copying_a_description_says_that_the_model_isnt_ready() {
        let (mut core, _host) = asked_too_early(DescribeBackend::AppleOnDevice);
        core.describe_image(); // closes the tab
        core.tick_model_wait();
        core.copy_description();
        let said = core.toast_native.as_ref().map(|t| t.message.clone());
        assert_eq!(said.as_deref(), Some("Not ready."));
        core.tick_model_wait();
        assert!(core.describe_wait.is_none());
    }

    #[test]
    fn the_apple_backend_never_falls_through_to_a_server() {
        let (mut core, _) = with_host(Err("The model is still downloading.".to_string()));
        core.settings.describe_backend = DescribeBackend::AppleOnDevice;
        assert_eq!(
            describe_with_policy(&core),
            Err("The model is still downloading.".to_string())
        );
        // No host at all (Windows, Linux, or a hand-edited settings file).
        let mut core = test_core();
        core.settings.describe_backend = DescribeBackend::AppleOnDevice;
        let why = describe_with_policy(&core).unwrap_err();
        assert!(why.contains("macOS 27"), "{why}");
        // Available: it's used.
        let (mut core, _) = with_host(Ok(()));
        core.settings.describe_backend = DescribeBackend::AppleOnDevice;
        assert_eq!(describe_with_policy(&core), Ok(Ok("on-device".to_string())));
    }

    #[test]
    fn the_endpoint_backend_ignores_the_on_device_model() {
        let (mut core, _) = with_host(Ok(()));
        core.settings.describe_backend = DescribeBackend::LocalEndpoint;
        assert_eq!(
            describe_with_policy(&core),
            Ok(Err(DescribeError::Unreachable))
        );
    }

    /// A core showing one video, paused at `at` on the AVPlayer-style (native) route, with
    /// no endpoint configured so a describe runs synchronously (it caches the setup hint).
    fn paused_video_core(at: std::time::Duration) -> AppCore {
        use crate::video::{VideoSessionId, VideoSessionState as S};
        use crate::video_native::{ActiveVideoBackend, NativeVideoProxy};
        let mut core = test_core();
        core.settings.describe_endpoint = String::new(); // keep it thread-free
        core.displayed_item = Some(0);
        let id = VideoSessionId(7);
        let mut p = NativeVideoProxy::new(0, id, true);
        p.on_state_changed(id, S::Paused);
        p.set_position(at);
        core.video = Some(ActiveVideoBackend::Native(p));
        core
    }

    fn seek_to(core: &mut AppCore, at: std::time::Duration) {
        match core.video.as_mut() {
            Some(crate::video_native::ActiveVideoBackend::Native(p)) => p.set_position(at),
            _ => unreachable!("paused_video_core installs a native player"),
        }
    }

    /// Owner report 2026-11-14 (#81 follow-up): describe a video frame, play on, and `D`
    /// must describe the frame now on screen — it used to close the panel, and the Mac
    /// Inspector has no other "describe again" control. `D` still closes the panel once it
    /// shows the frame on screen.
    #[test]
    fn d_on_an_open_panel_describes_a_new_frame_instead_of_closing() {
        use crate::frame_capture::FrameKey;
        use std::time::Duration;
        let mut core = paused_video_core(Duration::from_secs(1));
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(core.panels.inspector, Some(InspectorTab::Describe));
        // The 1 s frame is described.
        core.descriptions.insert(0, Ok("A grey frame.".to_string()));
        core.frame_capture
            .described
            .insert(0, FrameKey::Video { millis: 1000 });

        // Play on to 5 s, pause, press D: the panel stays open and the 5 s frame is described.
        seek_to(&mut core, Duration::from_secs(5));
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(
            core.panels.inspector,
            Some(InspectorTab::Describe),
            "D re-describes rather than closing over a stale description"
        );
        assert_eq!(
            core.frame_capture.described.get(&0),
            Some(&FrameKey::Video { millis: 5000 })
        );
        assert!(
            !matches!(core.descriptions.get(&0), Some(Ok(t)) if t == "A grey frame."),
            "the 1 s description isn't shown as the 5 s frame's"
        );

        // Same frame now: D closes as it always has.
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(core.panels.inspector, None);
    }

    /// The open panel inviting "Press D to describe this image." (auto-describe off, a new
    /// item) means `D` describes — it doesn't close the panel that asked for it.
    #[test]
    fn d_on_an_open_idle_panel_describes() {
        let mut core = test_core();
        core.settings.describe_endpoint = String::new();
        core.displayed_item = Some(0);
        core.panels.open_inspector(InspectorTab::Describe);
        assert!(matches!(
            core.describe_panel().body,
            crate::panels::DescribeBody::Idle(_)
        ));
        core.dispatch_action(Action::DescribeImage);
        assert_eq!(core.panels.inspector, Some(InspectorTab::Describe));
        assert!(core.descriptions.contains_key(&0), "the describe ran");
    }

    // Start a real request, read it in full, then leave the worker awaiting the model.
    // Only the checked-in test JPEG ever goes to this loopback socket.
    fn stalled_describe() -> (AppCore, std::net::TcpStream) {
        use std::io::{BufRead, BufReader, Read};
        use std::time::{Duration, Instant};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![std::path::Path::new(
            env!("CARGO_MANIFEST_DIR"),
        )
        .join("tests/fixtures/orient6.jpg")]));
        core.settings.describe_backend = DescribeBackend::LocalEndpoint;
        core.settings.describe_endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        core.displayed_item = Some(0);
        core.ensure_describe_scan(Some("Describe it".into()));
        let end = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            if let Ok((stream, _)) = listener.accept() {
                break stream;
            }
            assert!(Instant::now() < end, "no request from the describe worker");
            std::thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = BufReader::new(&stream);
        let mut len = None;
        for line in request.by_ref().lines() {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        request.read_exact(&mut vec![0; len.unwrap()]).unwrap();
        (core, stream)
    }

    /// Somebody writes a question, and another photo comes up before it's finished.
    #[test]
    fn a_question_is_never_asked_about_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let photos = ["a.jpg", "b.jpg"].map(|n| dir.path().join(n));
        for photo in &photos {
            std::fs::write(photo, include_bytes!("../../tests/fixtures/orient6.jpg")).unwrap();
        }
        for (then, asked) in [(0, true), (1, false)] {
            let mut core = test_core();
            core.source = Arc::new(blaze_source::FsSource::new(photos.to_vec()));
            core.settings.describe_backend = DescribeBackend::LocalEndpoint;
            core.settings.describe_endpoint = "http://127.0.0.1:9/v1".into();
            core.displayed_item = Some(0);
            core.ask_image();
            core.displayed_item = Some(then);
            core.ask_describe("What is it?".into());
            assert_eq!(core.describe_scan.is_some(), asked, "{then}");
        }
    }

    /// Whoever chooses another model or server doesn't want the old one to get this photo.
    #[test]
    fn another_server_calls_off_what_was_on_its_way() {
        let change: [fn(&mut crate::settings::Settings); 4] = [
            |s| s.describe_backend = DescribeBackend::AppleOnDevice,
            |s| s.describe_endpoint = "http://127.0.0.1:9/v1".into(),
            |s| s.describe_model = "another".into(),
            |s| s.slideshow_interval_secs += 1.0,
        ];
        for (i, change) in change.into_iter().enumerate() {
            let (mut core, _stream) = stalled_describe();
            let cancel = Arc::clone(&core.describe_scan.as_ref().unwrap().cancel);
            let mut new = core.settings.clone();
            change(&mut new);
            core.apply_settings(new);
            let off = cancel.load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!((off, core.describe_scan.is_none()), (i < 3, i < 3), "{i}");
        }
    }

    #[test]
    fn describe_navigation_disconnects_an_abandoned_model_request() {
        use std::io::Read;
        let (mut core, mut stream) = stalled_describe();
        core.displayed_item = Some(1);
        core.poll_describe_scan();
        assert_eq!(stream.read(&mut [0]).unwrap(), 0, "the model must see EOF");
        assert!(core.describe_scan.is_none() && core.descriptions.is_empty());
    }

    #[test]
    fn describe_requested_copy_survives_navigation_and_a_slow_response() {
        use std::io::Write;
        use std::time::{Duration, Instant};
        let (mut core, mut stream) = stalled_describe();
        core.dispatch_action(Action::CopyDescription);
        core.displayed_item = Some(1);
        core.poll_describe_scan();
        std::thread::sleep(Duration::from_millis(350));
        let body = r#"{"choices":[{"message":{"content":"Bicycle"},"finish_reason":"stop"}]}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        while core.describe_scan.is_some() {
            core.poll_describe_scan();
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(clipboard_text_effects(&core)[0].0, "Bicycle");
    }

    #[test]
    fn describe_result_caches_by_item() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_describe(&mut core, 0, Ok("A red bicycle.".to_string()));
        core.poll_describe_scan();
        assert!(core.describe_scan.is_none(), "job consumed");
        assert_eq!(core.descriptions[&0].as_deref(), Ok("A red bicycle."));
    }

    #[test]
    fn describe_result_from_before_a_rebuild_is_dropped() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_describe(&mut core, 0, Ok("stale".to_string()));
        core.describe_gen += 1; // deck rebuilt while describing
        core.poll_describe_scan();
        assert!(
            core.descriptions.is_empty(),
            "stale-generation result must not cache under a recycled index"
        );
    }

    #[test]
    fn describe_backend_error_caches_a_one_line_user_message() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        feed_describe(
            &mut core,
            0,
            Err(crate::describe::DescribeError::Unreachable),
        );
        core.poll_describe_scan();
        let msg = core.descriptions[&0].as_ref().unwrap_err();
        assert!(msg.contains("model server"), "actionable message: {msg}");
    }

    #[test]
    fn copy_description_defers_the_copy_until_the_describe_lands() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        core.settings.describe_endpoint = "http://localhost:1234/v1".to_string();
        // Nothing cached → the copy arms `copy_when_done` on the in-flight scan.
        core.dispatch_action(Action::CopyDescription);
        assert!(
            core.describe_scan
                .as_ref()
                .is_some_and(|s| s.copy_when_done),
            "copy is deferred to the scan result"
        );
        // Simulate the result landing.
        feed_describe(&mut core, 0, Ok("A late description.".to_string()));
        core.describe_scan.as_mut().unwrap().copy_when_done = true;
        core.poll_describe_scan();
        let got = clipboard_text_effects(&core);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "A late description.");
        assert_eq!(got[0].1.as_deref(), Some("Copied description"));
    }

    // ---- Speak descriptions (task #159) ------------------------------------------------

    /// The speech effects since the last call, drained: `Some(text)` = Speak, `None` = Stop.
    fn speech(core: &mut AppCore) -> Vec<Option<String>> {
        core.effects
            .drain(..)
            .filter_map(|e| match e {
                contract::CoreEffect::Speak(t) => Some(Some(t)),
                contract::CoreEffect::StopSpeech => Some(None),
                _ => None,
            })
            .collect()
    }

    /// Parked on item 0 with the Describe tab open and Speak descriptions on.
    fn speaking_core() -> AppCore {
        let mut core = test_core();
        core.settings.describe_endpoint = String::new(); // keep it thread-free
        core.settings.speak_descriptions = true;
        core.displayed_item = Some(0);
        core.panels.open_inspector(InspectorTab::Describe);
        core
    }

    #[test]
    fn the_description_on_screen_is_spoken_once() {
        let mut core = speaking_core();
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        assert_eq!(speech(&mut core), vec![Some("A red bicycle.".to_string())]);
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "level-triggered: no repeat");
    }

    /// With two tools at once (task #351), the description is spoken while its tool is on screen, whichever tab
    /// the Inspector calls its own, and not once the tool is gone.
    #[test]
    fn the_description_is_spoken_for_its_tool_wherever_that_is() {
        use crate::tools::{Shown, Tool};
        let mut core = speaking_core();
        core.native_inspector = true;
        core.panels.inspector = Some(InspectorTab::Details);
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "the one panel shows Details");
        core.present_tools(&[
            (Tool::Details, Shown::ByCommand),
            (Tool::Describe, Shown::ByLayout),
        ]);
        core.update_speech();
        assert_eq!(speech(&mut core), vec![Some("A red bicycle.".to_string())]);
        core.present_tools(&[(Tool::Details, Shown::ByCommand)]);
        core.update_speech();
        assert_eq!(speech(&mut core), vec![None], "it stops with its tool");
    }

    #[test]
    fn a_result_landing_in_the_tick_is_spoken() {
        let mut core = speaking_core();
        feed_describe(&mut core, 0, Ok("A blue door.".to_string()));
        core.tick();
        assert_eq!(speech(&mut core), vec![Some("A blue door.".to_string())]);
    }

    #[test]
    fn nothing_is_spoken_with_the_setting_off() {
        let mut core = speaking_core();
        core.settings.speak_descriptions = false;
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        assert!(speech(&mut core).is_empty());
    }

    #[test]
    fn nothing_is_spoken_unless_the_describe_tab_is_showing() {
        let mut core = speaking_core();
        core.panels.open_inspector(InspectorTab::Details);
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "another tab");
        core.panels.inspector = None;
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "panel closed");
    }

    #[test]
    fn moving_on_stops_speech_and_coming_back_speaks_again() {
        let mut core = speaking_core();
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        speech(&mut core);
        core.displayed_item = Some(1); // nothing described there yet
        core.update_speech();
        assert_eq!(speech(&mut core), vec![None], "navigation stops speech");
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "one stop, not one per tick");
        core.displayed_item = Some(0);
        core.update_speech();
        assert_eq!(speech(&mut core), vec![Some("A red bicycle.".to_string())]);
    }

    #[test]
    fn nothing_is_spoken_while_blazing() {
        let mut core = speaking_core();
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.held.insert(BlazeKey::Space, Action::Next);
        core.update_speech();
        assert!(speech(&mut core).is_empty(), "a held nav key never speaks");
        core.held.clear();
        core.update_speech();
        assert_eq!(speech(&mut core), vec![Some("A red bicycle.".to_string())]);
        core.held.insert(BlazeKey::Space, Action::Next);
        core.update_speech();
        assert_eq!(
            speech(&mut core),
            vec![None],
            "pressing on stops it at once"
        );
    }

    #[test]
    fn turning_the_setting_off_stops_speech() {
        let mut core = speaking_core();
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        speech(&mut core);
        core.settings.speak_descriptions = false;
        core.update_speech();
        assert_eq!(speech(&mut core), vec![None]);
    }

    #[test]
    fn a_new_answer_is_spoken_in_place_of_the_description() {
        let mut core = speaking_core();
        core.descriptions
            .insert(0, Ok("A red bicycle.".to_string()));
        core.update_speech();
        speech(&mut core);
        core.descriptions
            .insert(0, Ok("It was taken in 1998.".to_string()));
        core.update_speech();
        assert_eq!(
            speech(&mut core),
            vec![Some("It was taken in 1998.".to_string())],
            "Speak replaces what is playing; no separate stop"
        );
    }

    #[test]
    fn an_error_is_spoken_so_a_listener_is_not_left_in_silence() {
        let mut core = speaking_core();
        core.descriptions.insert(
            0,
            Err("No description backend is set up (Settings ▸ AI).".to_string()),
        );
        core.update_speech();
        assert_eq!(
            speech(&mut core),
            vec![Some(
                "No description backend is set up (Settings, AI).".to_string()
            )]
        );
    }

    #[test]
    fn ask_describe_bypasses_the_general_description_cache() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        core.settings.describe_endpoint = String::new(); // keep it thread-free
        core.descriptions
            .insert(0, Ok("old general description".to_string()));
        core.ask_describe("What year is this?".to_string());
        // The cached general description was dropped and a fresh run attempted (which,
        // with no endpoint, resolves to the setup hint rather than the stale text).
        assert!(
            core.descriptions[&0].is_err(),
            "the question re-ran instead of returning the cached description"
        );
        assert_eq!(core.panels.inspector, Some(InspectorTab::Describe));
    }
}
