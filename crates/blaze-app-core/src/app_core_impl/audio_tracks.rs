//! **Audio track selection** — the `AppCore` half of [`crate::tracks`] (task #125).
//!
//! The Playback menu's audio-track picker, and the row/locator plumbing that maps a chosen
//! row back onto a concrete stream — which is genuinely fiddly, because a track can be named
//! by an FFmpeg stream index, a Media Foundation stream index, or an AVFoundation property
//! list, depending on the route that opened the file.
//!
//! ⚠ Audio decodes **FFmpeg-first**: Media Foundation cannot decode AC-3, E-AC-3 or DTS
//! (`0xC00D36B4`), which is the #1 "no sound" trap on Windows. See the root `CLAUDE.md` on
//! building with the `ffprobe` feature — a bare `cargo run` omits it and every film with
//! those codecs plays silent.
//!
//! Every method moved byte-identically; see `scripts/verify-pure-move.py`.

use super::*;

impl AppCore {
    /// Has the track probe landed for the displayed video? The audio twin of
    /// [`subtitle_tracks_known`](Self::subtitle_tracks_known), minus its session gate.
    pub fn audio_tracks_known(&self) -> bool {
        self.displayed_video_item()
            .and_then(|item| self.exif_cache.get(&item))
            .is_some_and(|d| d.media.is_some())
    }

    /// The catalog for the displayed video, if its probe has landed.
    fn showing_catalog(&self) -> Option<&blaze_decode::MediaTrackCatalog> {
        self.displayed_video_item()
            .and_then(|item| self.exif_cache.get(&item))
            .and_then(|d| d.media.as_ref())
    }

    /// The Playback ▸ Audio flyout's rows. Empty = offer nothing (no video, or the probe
    /// hasn't landed — [`audio_tracks_known`](Self::audio_tracks_known) tells those
    /// apart).
    pub fn audio_picker_rows(&mut self) -> Vec<crate::tracks::PickerRow> {
        let Some(item) = self.displayed_video_item() else {
            return Vec::new();
        };
        self.ensure_exif_cached(item);
        self.cached_audio_rows()
    }

    /// The Windows menu refreshes passively on navigation. A loose movie's
    /// poster dwell will populate it. Preserve the archive menu's existing
    /// on-demand path, since those entries have no speculative probe.
    pub fn audio_menu_rows(&mut self) -> Vec<crate::tracks::PickerRow> {
        if self
            .displayed_item
            .is_some_and(|i| self.source.media_path(i).is_none())
        {
            return self.audio_picker_rows();
        }
        self.cached_audio_rows()
    }

    /// The player confirms a live switch. Before Play the tick describes
    /// which stream will open, including the decoder's default when known.
    pub fn audio_menu_choice(&self) -> Option<blaze_decode::TrackId> {
        if self.video.is_some() {
            return self.audio_active;
        }
        let c = self.showing_catalog()?;
        self.poster_audio
            .filter(|id| c.locator(*id).is_some())
            .or(c.initial_audio)
    }

    /// Leave live switches to the shell, which knows whether they succeeded.
    pub fn choose_poster_audio(&mut self, row: usize) -> bool {
        if self.video.is_some() {
            return false;
        }
        let Some(t) = self.showing_catalog().and_then(|c| c.audio.tracks.get(row)) else {
            return false;
        };
        if t.capability == blaze_decode::TrackCapability::Unsupported
            || self.audio_row_locator(row).is_none()
        {
            return false;
        }
        self.poster_audio = Some(t.id);
        true
    }

    #[cfg(any(test, windows, all(unix, feature = "ffvideo")))]
    pub(super) fn take_poster_audio(&mut self) -> Option<blaze_decode::TrackLocator> {
        let id = self.poster_audio.take()?;
        self.showing_catalog()?.locator(id).cloned()
    }

    #[cfg(any(windows, all(unix, feature = "ffvideo")))]
    pub(super) fn disc_audio_choice(&self) -> Option<blaze_decode::TrackLocator> {
        let catalog = self.showing_catalog()?;
        catalog
            .locator(self.audio_active.or(catalog.initial_audio)?)
            .cloned()
    }

    pub(super) fn take_poster_audio_row(&mut self) -> Option<usize> {
        let id = self.poster_audio.take()?;
        self.showing_catalog()?
            .audio
            .tracks
            .iter()
            .position(|t| t.id == id)
    }

    fn cached_audio_rows(&self) -> Vec<crate::tracks::PickerRow> {
        let active = self.audio_menu_choice();
        self.showing_catalog()
            .map(|c| crate::tracks::audio_picker_rows(c, active))
            .unwrap_or_default()
    }

    /// Row `row`'s track id, if it exists.
    fn audio_row_id(&self, row: usize) -> Option<blaze_decode::TrackId> {
        self.showing_catalog()
            .and_then(|c| c.audio.tracks.get(row))
            .map(|t| t.id)
    }

    /// Row `row`'s locator — **how the shell reaches this track on its route**.
    ///
    /// The two backends speak different currencies and this is the seam that hides it: the
    /// FFmpeg catalog locates a track by container stream index, AVFoundation by a
    /// serialized `AVMediaSelectionOption`. Even `local_id` means different things (a real
    /// stream index vs. a running counter), which is exactly why nothing outside may treat
    /// an id as a stream number.
    fn audio_row_locator(&self, row: usize) -> Option<&blaze_decode::tracks::TrackLocator> {
        let id = self.audio_row_id(row)?;
        self.showing_catalog()?.locator(id)
    }

    /// Row `row` as an FFmpeg stream index (`-1` = this row isn't FFmpeg-located) — the
    /// sample-buffer route's currency, fed straight to `session_audio_set_track`.
    pub fn audio_row_ff_stream(&self, row: usize) -> i64 {
        match self.audio_row_locator(row) {
            Some(blaze_decode::tracks::TrackLocator::FfStream(i)) => *i as i64,
            _ => -1,
        }
    }

    /// Row `row`'s serialized `AVMediaSelectionOption` (empty = this row isn't
    /// AVFoundation-located) — the AVPlayer route's currency. The spike proved this
    /// round-trips through `mediaSelectionOptionWithPropertyList:` to an option that
    /// `isEqual:` the original, which is what lets the shell re-find this exact option
    /// without trusting an ordinal.
    pub fn audio_row_av_plist(&self, row: usize) -> Vec<u8> {
        match self.audio_row_locator(row) {
            Some(blaze_decode::tracks::TrackLocator::AvOption { property_list, .. }) => {
                property_list.clone()
            }
            _ => Vec::new(),
        }
    }

    /// Row `row` as a **Media Foundation reader stream index** (`-1` = this row isn't
    /// MF-located) — one of the two currencies the Windows WASAPI engine accepts.
    /// Only MF's *own* catalog mints these, which on Windows means a no-`ffprobe`
    /// build: the usual `ffprobe` build runs FFmpeg's catalog with `FfStream`
    /// locators and the engine decodes those directly (FFmpeg-first). MF's stream
    /// order differs from the container's, which is why an MF index can never be a
    /// row or an FFmpeg index in disguise.
    pub fn audio_row_mf_stream(&self, row: usize) -> i64 {
        match self.audio_row_locator(row) {
            Some(blaze_decode::tracks::TrackLocator::MfStream(s)) => *s as i64,
            _ => -1,
        }
    }

    /// The picker row whose locator names MF reader stream `stream` (`-1` = none) —
    /// how the Windows shell translates the engine's "this is what is actually
    /// decoding" report into a row for [`set_active_audio_row`](Self::set_active_audio_row).
    /// The winit twin of the macOS host's `reportActiveAudioStream`.
    pub fn audio_row_for_mf_stream(&self, stream: i64) -> i64 {
        self.audio_row_for(|loc| {
            matches!(loc, blaze_decode::tracks::TrackLocator::MfStream(s) if *s as i64 == stream)
        })
    }

    /// The picker row whose locator names FFmpeg stream `stream` (`-1` = none) — the
    /// same translation for the Linux engine, whose currency is container stream
    /// indices end-to-end.
    pub fn audio_row_for_ff_stream(&self, stream: i64) -> i64 {
        self.audio_row_for(|loc| {
            matches!(loc, blaze_decode::tracks::TrackLocator::FfStream(i) if *i as i64 == stream)
        })
    }

    fn audio_row_for(
        &self,
        mut hit: impl FnMut(&blaze_decode::tracks::TrackLocator) -> bool,
    ) -> i64 {
        let Some(catalog) = self.showing_catalog() else {
            return -1;
        };
        catalog
            .audio
            .tracks
            .iter()
            .position(|t| catalog.locator(t.id).is_some_and(&mut hit))
            .map_or(-1, |r| r as i64)
    }

    /// The shell reports which row it is **actually playing** (`-1` = unknown/none).
    ///
    /// Called on open and after every switch — including a *refused* one, where it re-states
    /// the unchanged track. That is what keeps the tick honest rather than optimistic.
    pub fn set_active_audio_row(&mut self, row: i64) {
        self.audio_active = usize::try_from(row).ok().and_then(|r| self.audio_row_id(r));
    }

    /// `A` / `Shift+A` — step to the next/previous audio track (task #99).
    ///
    /// **Emits an effect rather than switching**, because the core cannot switch audio: the
    /// player lives in the shell, the two routes reach a track by different locators, and
    /// the switch can fail. So this only decides *which row*, and the shell does it and
    /// reports back through the same `audio_track_switched` path the menu uses — one route
    /// in, one route out, so a key and a menu click cannot behave differently.
    ///
    /// Steps from **what is playing**, not from a remembered request: `audio_active` is the
    /// shell's report, so a stale pick that quietly fell back to the policy still advances
    /// from the track you can actually hear.
    pub fn cycle_audio_track(&mut self, forward: bool) {
        let Some(item) = self.displayed_video_item() else {
            return; // not a video: the key says nothing rather than lying
        };
        self.ensure_exif_cached(item);
        let Some(catalog) = self.showing_catalog() else {
            self.show_toast_icon("Reading tracks…", ToastIcon::AudioTrack);
            return;
        };
        // Only tracks we can actually play are steps — one we'd refuse would be a dead stop
        // in the rotation.
        let rows: Vec<usize> = catalog
            .audio
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.capability != blaze_decode::TrackCapability::Unsupported)
            .map(|(i, _)| i)
            .collect();
        if rows.len() < 2 {
            // Nothing to step to. Say so rather than no-op: a key that does nothing is
            // indistinguishable from a key that is broken.
            let msg = if rows.is_empty() {
                "No audio tracks"
            } else {
                "Only one audio track"
            };
            self.show_toast_icon(msg, ToastIcon::AudioTrackFailed);
            return;
        }
        let here = self
            .audio_menu_choice()
            .and_then(|id| catalog.audio.tracks.iter().position(|t| t.id == id))
            .and_then(|i| rows.iter().position(|r| *r == i));
        let next = match here {
            Some(i) if forward => rows[(i + 1) % rows.len()],
            Some(i) => rows[(i + rows.len() - 1) % rows.len()],
            // Not told what is playing yet (the probe or the open is still landing) — start
            // at the first rather than guessing at the policy's pick.
            None => rows[0],
        };
        self.effects
            .push(crate::contract::CoreEffect::SelectAudioTrack { row: next });
    }

    /// The shell reports the outcome of a switch it attempted: toast, and re-state the tick.
    ///
    /// **Only on a confirmed switch** (#99's rule, and the asymmetry with subtitles is
    /// deliberate). Swapping a subtitle track only re-aims a cue reader, so it can toast
    /// optimistically; audio re-opens a decoder and rebuilds a format, and either can fail
    /// while the previous track plays on. A toast naming a track over unchanged audio would
    /// teach the user to distrust every other toast in the app.
    pub fn audio_track_switched(&mut self, row: usize, ok: bool) {
        if !ok {
            self.show_toast_icon("Couldn't switch audio track", ToastIcon::AudioTrackFailed);
            return;
        }
        let stream = self.audio_row_locator(row).cloned();
        if let Some(v) = self
            .video
            .as_mut()
            .and_then(|v| v.as_session_mut())
            .filter(|v| v.part.is_some())
        {
            v.audio_choice = stream;
        }
        // The row the shell actually landed on is re-reported separately by
        // `set_active_audio_row`, so read the label back from the catalog rather than
        // trusting the request: a stale pick falls back to the policy inside the decoder,
        // and the toast must name what is *playing*.
        let label = self
            .audio_active
            .and_then(|id| {
                self.showing_catalog()?
                    .audio
                    .tracks
                    .iter()
                    .find(|t| t.id == id)
            })
            .map(crate::tracks::track_summary)
            .or_else(|| {
                self.showing_catalog()?
                    .audio
                    .tracks
                    .get(row)
                    .map(crate::tracks::track_summary)
            })
            .unwrap_or_else(|| "Audio track changed".into());
        self.show_toast_icon(&label, ToastIcon::AudioTrack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{
        core_with_a_native_video, five_photos, seed_details, test_core, track,
    };

    /// A playing video whose catalog carries `n` audio tracks.
    fn core_with_audio_tracks(n: u64) -> AppCore {
        let mut core = core_with_a_native_video();
        core.native_toast = true;
        let tracks: Vec<blaze_decode::MediaTrack> = (0..n)
            .map(|i| {
                let mut t = track("AAC", if i == 0 { "eng" } else { "fra" });
                t.id.local_id = i;
                t
            })
            .collect();
        let catalog = blaze_decode::MediaTrackCatalog::new(
            1,
            blaze_decode::MediaBackend::FFmpeg,
            blaze_decode::TrackSet::complete(tracks),
            blaze_decode::TrackSet::complete(vec![]),
        );
        seed_details(&mut core, 0, Some(catalog), Some(true));
        core
    }

    fn selected_audio_rows(core: &mut AppCore) -> Vec<usize> {
        core.effects
            .drain(..)
            .filter_map(|e| match e {
                crate::contract::CoreEffect::SelectAudioTrack { row } => Some(row),
                _ => None,
            })
            .collect()
    }

    /// **The core cannot switch audio — only ask for it.** The player is the shell's, the
    /// two routes reach a track by different locators, and the switch can be refused. So the
    /// key emits an effect and nothing else; the shell reports the outcome back through the
    /// same path the menu uses.
    #[test]
    fn audio_cycling_asks_the_shell_rather_than_switching() {
        let mut core = core_with_audio_tracks(3);
        core.set_active_audio_row(0);

        core.dispatch_action(Action::AudioNext);
        assert_eq!(selected_audio_rows(&mut core), vec![1], "asked for row 1");
        assert!(
            core.toast_native.is_none(),
            "and said NOTHING — the toast is the shell's to trigger once the switch is real"
        );
    }

    /// Steps wrap in both directions, from **what is playing** rather than a remembered ask.
    #[test]
    fn audio_cycling_steps_from_what_is_playing_and_wraps() {
        let mut core = core_with_audio_tracks(3);

        core.set_active_audio_row(2); // the shell reports the last track
        core.dispatch_action(Action::AudioNext);
        assert_eq!(selected_audio_rows(&mut core), vec![0], "wraps forward");

        core.set_active_audio_row(0);
        core.dispatch_action(Action::AudioPrev);
        assert_eq!(selected_audio_rows(&mut core), vec![2], "wraps backward");

        core.set_active_audio_row(1);
        core.dispatch_action(Action::AudioPrev);
        assert_eq!(selected_audio_rows(&mut core), vec![0]);
    }

    /// Before the shell has reported anything, start at the first track rather than guess
    /// which one the decoder's policy chose.
    #[test]
    fn audio_cycling_with_nothing_reported_starts_at_the_first() {
        let mut core = core_with_audio_tracks(2);
        assert!(core.audio_active.is_none());
        core.dispatch_action(Action::AudioNext);
        assert_eq!(selected_audio_rows(&mut core), vec![0]);
    }

    /// One track is not a rotation. Say so — a key that silently does nothing is
    /// indistinguishable from a key that is broken.
    #[test]
    fn audio_cycling_a_single_track_says_so_instead_of_no_oping() {
        let mut core = core_with_audio_tracks(1);
        core.dispatch_action(Action::AudioNext);
        assert!(
            selected_audio_rows(&mut core).is_empty(),
            "asks for nothing"
        );
        let t = core.toast_native.as_ref().expect("the user is told");
        assert_eq!(t.message, "Only one audio track");
    }

    /// A still is not a video: the key says nothing rather than lying about a photo.
    #[test]
    fn audio_cycling_on_a_still_is_silent() {
        let mut core = test_core();
        core.native_toast = true;
        core.displayed_item = Some(0);
        core.dispatch_action(Action::AudioNext);
        assert!(selected_audio_rows(&mut core).is_empty());
        assert!(core.toast_native.is_none());
    }

    #[test]
    fn poster_audio_selection_is_scoped_and_uses_the_decoder_stream() {
        let mut core = core_with_audio_tracks(2);
        core.video = None;
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("films/movie.mkv")]));
        let streams = |details: &mut crate::app_core::ItemDetails| {
            let c = details.media.as_mut().unwrap();
            c.set_locator(0, blaze_decode::TrackLocator::FfStream(3));
            c.set_locator(1, blaze_decode::TrackLocator::FfStream(7));
            c.initial_audio = Some(c.audio.tracks[0].id);
        };
        core.exif_cache.change(0, streams).unwrap();
        assert!(core.audio_menu_rows()[0].active);
        assert!(core.choose_poster_audio(1));
        core.set_active_audio_row(-1);
        assert!(core.audio_menu_rows()[1].active);
        assert!(core.audio_active.is_none());
        core.cycle_audio_track(true);
        assert_eq!(selected_audio_rows(&mut core), [0]);
        assert_eq!(
            core.take_poster_audio(),
            Some(blaze_decode::TrackLocator::FfStream(7))
        );
        assert_eq!(core.take_poster_audio(), None);
        assert!(core.choose_poster_audio(1));
        core.mark_resolved(1);
        core.mark_resolved(0);
        assert!(core.take_poster_audio().is_none());
    }

    #[test]
    fn native_open_only_consumes_the_poster_choice_on_the_matching_callback() {
        let mut core = core_with_audio_tracks(2);
        core.poster_audio = core.audio_row_id(1);
        core.native_video_opened(6, 10000, true);
        assert!(selected_audio_rows(&mut core).is_empty());
        core.native_video_opened(7, 10000, true);
        core.native_video_opened(7, 10000, true);
        assert_eq!(selected_audio_rows(&mut core), [1]);
        assert!(core.poster_audio.is_none());
    }

    /// The flyout must list tracks over the **poster** too (owner, 2026-07-17): the
    /// catalog belongs to the item, not to a session, so a video that isn't playing
    /// still offers its tracks — gating on `video_showing()` claimed "No Video" over
    /// a film sitting at its poster.
    #[test]
    fn audio_rows_show_for_a_displayed_video_without_a_session() {
        let mut core = test_core();
        core.source = Arc::new(FsSource::new(vec![PathBuf::from("films/movie.mkv")]));
        core.displayed_item = Some(0);
        assert!(core.video.is_none(), "no session in this test");
        let mut a0 = track("AAC", "eng");
        a0.id.local_id = 1;
        let mut a1 = track("AC-3", "fra");
        a1.id.local_id = 2;
        let catalog = blaze_decode::MediaTrackCatalog::new(
            1,
            blaze_decode::MediaBackend::FFmpeg,
            blaze_decode::TrackSet::complete(vec![a0, a1]),
            blaze_decode::TrackSet::complete(vec![]),
        );
        seed_details(&mut core, 0, Some(catalog), Some(true));

        assert!(core.displayed_is_video());
        assert!(core.audio_tracks_known());
        assert_eq!(core.audio_picker_rows().len(), 2);
        assert_eq!(core.audio_menu_rows().len(), 2);
        // ...and a still keeps offering nothing.
        core.source = five_photos();
        assert!(!core.displayed_is_video());
        assert!(core.audio_picker_rows().is_empty());
    }
}
