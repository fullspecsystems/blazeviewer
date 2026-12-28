//! **Subtitles** — the `AppCore` half of [`crate::subtitle`], [`crate::subtitle_engine`]
//! and [`crate::cues`] (task #125).
//!
//! Track selection, the picker rows, and the per-tick cue update.
//!
//! Text uses the cue timeline and font rasterizer. Picture streams
//! maintain their own bounded display state on the same playback clock.

use super::*;
use blaze_decode::tracks::{MediaBackend, MediaTrackCatalog, TrackSet};
use std::sync::OnceLock;

/// The tracks of `item`, once they're known. A video in Apple Photos has no list, because nobody can look into its
/// file. They come from cameras and phones, so it has no subtitles.
fn catalog_of(
    known: &std::collections::HashMap<usize, crate::app_core::ItemDetails>,
    item: usize,
    in_photos: bool,
) -> Option<&MediaTrackCatalog> {
    static NONE: OnceLock<MediaTrackCatalog> = OnceLock::new();
    let none = || {
        let set = || TrackSet::complete(Vec::new());
        MediaTrackCatalog::new(0, MediaBackend::AVFoundation, set(), set())
    };
    let found = known.get(&item).and_then(|d| d.media.as_ref());
    found.or_else(|| in_photos.then(|| NONE.get_or_init(none)))
}

impl AppCore {
    /// What there is to choose from for subtitles. `None`: nobody knows yet.
    pub(super) fn subtitle_catalog(&self, item: usize) -> Option<&MediaTrackCatalog> {
        catalog_of(&self.exif_cache, item, self.is_photos_video(item))
    }

    pub(super) fn is_photos_video(&self, item: usize) -> bool {
        self.source.remote() && self.item_is_video(item)
    }

    /// Rebuild the subtitle overlay against the playhead (task #90) — the one call that
    /// joins discovery, the cue track, placement, and the rasterizer to the screen. Runs
    /// every tick; both shells then read [`AppCore::subtitles`] and composite.
    ///
    /// The clock is [`video_position`](Self::video_position) — the playhead of whichever
    /// backend is live, so a subtitle can't drift from the picture and can't be silently
    /// switched off by a routing change. On `Session` that's the session's own
    /// `desired_position`; on `Native` (macOS AVPlayer *and* the sample-buffer route) it's
    /// the shell's ~20 Hz report, which is ~50 ms granular against cues that last seconds.
    /// `Shift+C` — the next subtitle *track* (#99).
    ///
    /// Tracks only: `Off` belongs to `C` now, and `Automatic` is not a step (it resolves to
    /// one of these tracks anyway, so it would show the same subtitles twice under two
    /// names). It also switches subtitles **on** — asking for the next track when they are
    /// off can only mean you want to see one.
    ///
    /// Toasts **optimistically**, which is safe here and would not be for audio: swapping a
    /// subtitle track only re-aims a cue reader, so there is no clock to re-prime and
    /// nothing to fail silently. (Task #99's rule that audio must toast only on a
    /// *confirmed* switch stands — it is a different risk, not the same one.)
    pub fn cycle_subtitle_track(&mut self) {
        let Some(item) = self.displayed_item.filter(|_| self.video_showing()) else {
            return; // not a video: `Shift+C` says nothing rather than lying
        };
        self.ensure_exif_cached(item);
        let Some(catalog) = self.subtitle_catalog(item) else {
            self.show_toast_icon("Reading tracks…", ToastIcon::Captions);
            return;
        };
        // What is *currently showing* — so the cycle advances from the track on screen
        // rather than jumping back to it (which is what Automatic would otherwise do).
        let showing = self
            .subtitles
            .selection
            .resolve(
                catalog,
                crate::subtitle::selected_audio_language(catalog, self.audio_active),
            )
            .map(|t| t.id);
        let Some(next) = crate::subtitle::next_track(catalog, showing) else {
            // Nothing to step through. Say so rather than no-op'ing: a key that does
            // nothing is indistinguishable from a key that is broken.
            self.show_toast_icon("No subtitle tracks", ToastIcon::CaptionsOff);
            return;
        };
        self.apply_subtitle_choice(crate::subtitle::SubtitleChoice::Track(next));
    }

    /// Whether the video has subtitles of its own to show, were they on, going by what's chosen. `None`: nobody knows yet.
    pub(super) fn has_own_subtitles(&self, item: usize) -> Option<bool> {
        let catalog = self.subtitle_catalog(item)?;
        let audio = crate::subtitle::selected_audio_language(catalog, self.audio_active);
        // It says "none" while they're off.
        let mut selection = self.subtitles.selection.clone();
        selection.enabled = true;
        Some(selection.resolve(catalog, audio).is_some())
    }

    /// `C` on a video: subtitles, for the next ones too until Blaze quits. A video that has none of its own gets the
    /// transcription. Nobody should have to press it again and again (the owner, 2026-12-26).
    pub(super) fn toggle_subtitles(&mut self) {
        let video = self.displayed_item.filter(|&i| self.item_is_video(i));
        let video = video.filter(|_| self.transcription_available());
        let own = video.and_then(|i| self.has_own_subtitles(i));
        let shown = video.is_some_and(|i| self.transcription_shown(i));
        // Subtitles may be on already, with nothing to see.
        let on = !self.subtitles.selection.enabled || (own == Some(false) && !shown);
        // Flips on/off ONLY. It must not touch which track you picked — that was the defect: `C` used to set the
        // mode to Automatic on the way back on, so picking Chinese and pressing `C` twice returned English.
        self.subtitles.selection.enabled = on;
        self.settings.subtitles = on;
        self.transcription.films = on && video.is_some();
        self.transcription.wanted_for = video.filter(|_| on && own == Some(false));
        // Gated on `persist_prefs`, unlike the older toggles that call `save()` straight — so a unit test can
        // dispatch this without writing the real settings.toml. A live host sets the flag; headless/tests don't.
        if self.persist_prefs {
            self.settings.save();
        }
        // "Subtitles on" is no help where nothing can come.
        let film = self.displayed_item.filter(|&i| self.item_is_video(i));
        let bare = film.is_some_and(|i| self.has_own_subtitles(i) == Some(false));
        let how = self.needs_a_model().filter(|_| bare);
        let (label, icon) = match on {
            true if how.is_some() => (how.unwrap_or_default().into(), ToastIcon::Captions),
            true if video.is_some_and(|i| own.is_some() && self.transcription_shown(i)) => {
                (self.transcribed_label(), ToastIcon::Captions)
            }
            true => ("Subtitles on".into(), ToastIcon::Captions),
            false => ("Subtitles off".into(), ToastIcon::CaptionsOff),
        };
        self.show_toast_icon(&label, icon);
    }

    /// Commit a picker choice: the state, the persisted on/off preference, and the toast.
    ///
    /// Shared by `Shift+C` and the picker (#99) so a choice made either way behaves
    /// identically — the alternative is two paths that agree until one of them is edited.
    ///
    /// The picker toasts too, even though its tick already moved: a track can be silent for
    /// half a minute, so without it "did that work?" has no answer until a cue happens to be
    /// due.
    fn apply_subtitle_choice(&mut self, choice: crate::subtitle::SubtitleChoice) {
        use crate::subtitle::SubtitleChoice;

        let Some(item) = self.displayed_item else {
            return;
        };
        let in_photos = self.is_photos_video(item);
        let Some(catalog) = catalog_of(&self.exif_cache, item, in_photos) else {
            return; // nothing to choose from, and no catalog to read a preference out of
        };
        // Use the exact menu label so cycling between duplicate languages
        // also announces the track number.
        let label = match choice {
            SubtitleChoice::Off => "Subtitles off".to_string(),
            SubtitleChoice::Automatic => "Subtitles automatic".to_string(),
            SubtitleChoice::Track(_) => crate::subtitle::picker_choices(catalog)
                .into_iter()
                .zip(crate::tracks::subtitle_picker_rows(
                    catalog,
                    &self.subtitles.selection,
                    None,
                ))
                .find_map(|(c, row)| (c == choice).then_some(row.label))
                .unwrap_or_else(|| "Subtitles on".into()),
        };
        self.subtitles.selection.apply(choice, catalog);
        // Another track says nothing about later videos without subtitles.
        self.transcription.films &= choice != SubtitleChoice::Off;
        self.transcription.showing = false;

        let on = self.subtitles.selection.enabled;
        // `settings.subtitles` is the on/off preference `C` persists; keep it honest when a
        // picker row turns them off, or `C` would come back on to a state the file no
        // longer describes.
        self.settings.subtitles = on;
        if self.persist_prefs {
            self.settings.save();
        }
        self.show_toast_icon(
            &label,
            if on {
                ToastIcon::Captions
            } else {
                ToastIcon::CaptionsOff
            },
        );
    }

    /// The subtitle picker's rows for the video on screen (#99) — the playback bar's
    /// popover and the Playback ▸ Subtitles flyout read this.
    ///
    /// Empty means "offer nothing": no video, or the track probe hasn't landed yet. The
    /// shells distinguish those with [`subtitle_tracks_known`](Self::subtitle_tracks_known)
    /// rather than reading an empty list as "this file has none".
    pub fn subtitle_picker_rows(&mut self) -> Vec<crate::tracks::PickerRow> {
        let Some(item) = self.displayed_item.filter(|_| self.video_showing()) else {
            return Vec::new();
        };
        self.ensure_exif_cached(item);
        let Some(catalog) = self.subtitle_catalog(item) else {
            return Vec::new();
        };
        let mut rows = crate::tracks::subtitle_picker_rows(
            catalog,
            &self.subtitles.selection,
            crate::subtitle::selected_audio_language(catalog, self.audio_active),
        );
        // The transcription's row comes last, and only when there's an engine (task #305). While
        // it shows, nothing else is ticked.
        if self.transcription_available() {
            let shown = self.transcription_shown(item);
            if shown {
                rows.iter_mut().for_each(|r| r.active = false);
            }
            rows.push(crate::tracks::PickerRow {
                label: self.transcribed_label(),
                active: shown,
            });
        }
        rows
    }

    /// Are subtitles switched on — the `C` state?
    ///
    /// The playback bar's picker button fills its icon on this, so the control reports its
    /// own state the way play/pause does. Not the same question as "is a cue on screen":
    /// subtitles are on through every silent gap between cues.
    pub fn subtitles_on(&self) -> bool {
        let song = self.displayed_item.filter(|&i| self.item_is_audio(i));
        if song.is_some() && self.transcription_available() {
            return self.has_song_words();
        }
        self.subtitles.selection.enabled
    }

    /// Has the track probe landed for the video on screen? `false` = "still reading", which
    /// is not the same answer as "no tracks" and must not be drawn as one.
    pub fn subtitle_tracks_known(&self) -> bool {
        self.displayed_item
            .filter(|_| self.video_showing())
            .is_some_and(|item| self.subtitle_catalog(item).is_some())
    }

    /// Apply picker row `row` — an index into the very list
    /// [`subtitle_picker_rows`](Self::subtitle_picker_rows) returned.
    ///
    /// Out-of-range is ignored rather than clamped: the only way to get one is a list that
    /// changed under the user (a nav mid-popover), and silently selecting *a different
    /// track than the one clicked* is the worst available answer.
    pub fn select_subtitle_row(&mut self, row: usize) {
        let Some(item) = self.displayed_item.filter(|_| self.video_showing()) else {
            return;
        };
        let Some(catalog) = self.subtitle_catalog(item) else {
            return;
        };
        let choices = crate::subtitle::picker_choices(catalog);
        if row == choices.len() && self.transcription_available() {
            self.show_transcription();
            return;
        }
        let Some(&next) = choices.get(row) else {
            return;
        };
        self.apply_subtitle_choice(next);
    }

    pub fn tick_subtitles(&mut self) {
        // The time label moves immediately. Let the new track data load in
        // parallel, but never draw its cue over the old frame or a preview.
        let waiting = self
            .displayed_video()
            .and_then(ActiveVideoBackend::as_session)
            .is_some_and(|v| {
                v.session.awaiting_seek_frame()
                    || (v.part.is_some() && (v.resume_to.is_some() || !v.session.has_started()))
            });
        self.subtitles.set_awaiting_picture(waiting);
        self.subtitles.poll(self.details_gen);

        // Every "nothing should be on screen" case leaves through HERE, and this exit
        // always clears. Off used to get its own early `return` — which skipped the clear,
        // so pressing `C` left the last cue frozen on screen forever. One exit, one rule:
        // an overlay can never outlive the state that produced it.
        let (displayed, active) = (self.displayed_item, self.video_showing());
        let on = self.subtitles.selection.enabled;
        // `|| always_forced` (task #99): with dialogue subtitles off we must still get far
        // enough to look for a *forced* track, because forced signs are part of the film —
        // `resolve_display` is what decides, and it can't decide from behind this gate.
        let forced = self.subtitles.selection.always_forced;
        let Some(item) = displayed.filter(|_| active && (on || forced)) else {
            self.subtitles.trace(|| {
                format!(
                    "idle: displayed_item={displayed:?} session_active={active} on={on} \
                     always_forced={forced}"
                )
            });
            self.subtitles.clear_item();
            return;
        };
        // The track catalog is the Details probe's, and it is what holds the container's
        // own subtitle streams *and* the sidecars beside it in one id namespace — so
        // subtitles cannot select anything until it lands. Drive the probe rather than
        // waiting for someone to open the Inspector: idempotent, guarded by its own
        // `Loading` placeholder, ~20 ms of container header, and only ever reached with
        // subtitles on and a video playing.
        self.ensure_exif_cached(item);
        let source = Arc::clone(&self.source);
        let deck_gen = self.details_gen;
        // `ensure_loaded` needs `&mut self.subtitles` while it reads the catalog out of
        // `self.exif_cache`: disjoint fields.
        let catalog = catalog_of(&self.exif_cache, item, self.is_photos_video(item));
        let audio_lang =
            catalog.and_then(|c| crate::subtitle::selected_audio_language(c, self.audio_active));
        let part = self
            .video
            .as_ref()
            .and_then(|v| v.as_session())
            .and_then(|v| v.part)
            .and_then(|p| source.feature(item)?.parts.get(p.index));
        let transcribed = self.transcription_shown(item);
        if transcribed {
            // The transcription's cues, as far as it's heard (task #305); none yet reads as "no cue".
            match self.current_transcript().map(|t| (t.version(), t)) {
                Some((version, t)) if !self.subtitles.shows_transcribed(item, version) => {
                    let cues = t.cue_track().clone();
                    self.subtitles.show_transcribed(item, version, || cues);
                }
                Some(_) => {}
                None => self.subtitles.clear_item(),
            }
        } else if part.is_some_and(|p| !p.has_pgs)
            && catalog
                .and_then(|c| self.subtitles.selection.resolve_display(c, audio_lang))
                .is_some_and(|t| t.capability == blaze_decode::tracks::TrackCapability::Picture)
        {
            self.subtitles.hide();
            return;
        } else {
            let media = self.video.as_ref().and_then(|v| v.input());
            self.subtitles.ensure_loaded(
                &source,
                item,
                deck_gen,
                catalog,
                audio_lang,
                media.as_ref(),
            );
        }

        let Some((x, y, w, h, _rot)) = self.video_placement() else {
            self.subtitles
                .trace(|| "no video_placement — the still geometry isn't up yet".into());
            // Hide, don't just leave: with no geometry there is nowhere correct to draw,
            // and a kept overlay would hang at its last position — the same defect the
            // exit above had.
            self.subtitles.hide();
            return;
        };
        let Some(t) = self.video_position() else {
            self.subtitles
                .trace(|| "no playhead yet — the shell hasn't reported one".into());
            self.subtitles.hide();
            return;
        };
        // Sidecars use the movie clock. Embedded graphics use this clip's PTS.
        let t = if self.subtitles.showing_pictures() {
            t.saturating_sub(part.map_or(Duration::ZERO, |p| p.start))
        } else {
            t
        };
        let vp = (self.viewport.width as f32, self.viewport.height as f32);
        let video = crate::subtitle::Rect { x, y, w, h };
        // A hidden overlay may stop rendering altogether, with its last measured
        // bounds still cached. Drop the lift as soon as the controls hide.
        let bar = self
            .movie_bar
            .filter(|_| (self.info_line || self.video_osd.is_some()) && !self.panels.hidden);
        self.subtitles
            .update(t, vp, video, bar, self.viewport.scale_factor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{
        core_with_a_native_video, seed_details, test_core, track,
    };

    /// The same rule for the other way out: a video that stops must not leave its last cue
    /// hanging over whatever is on screen next.
    #[test]
    fn a_stale_overlay_is_cleared_when_nothing_is_playing() {
        let mut core = test_core(); // no session
        core.subtitles.selection = crate::subtitle::SubtitleSelection::automatic();
        core.subtitles.force_showing_for_test();
        core.tick_subtitles();
        assert!(core.subtitles.bitmap().is_none());
    }

    /// A subtitle track on the catalog the picker reads.
    fn sub(local_id: u64, lang: &str) -> blaze_decode::MediaTrack {
        blaze_decode::MediaTrack {
            id: blaze_decode::TrackId {
                catalog_generation: 1,
                local_id,
            },
            kind: blaze_decode::TrackKind::Subtitle,
            language: Some(lang.into()),
            title: None,
            codec_raw: "subrip".into(),
            codec: "SubRip".into(),
            capability: blaze_decode::TrackCapability::SupportedText,
            flags: blaze_decode::TrackFlags::none(),
            audio: None,
            external: false,
        }
    }

    /// A playing MKV whose catalog carries `subs`.
    fn core_with_subtitle_tracks(subs: Vec<blaze_decode::MediaTrack>) -> AppCore {
        let mut core = core_with_a_native_video();
        core.native_toast = true;
        let catalog = blaze_decode::MediaTrackCatalog::new(
            1,
            blaze_decode::MediaBackend::FFmpeg,
            blaze_decode::TrackSet::complete(vec![track("AAC", "eng")]),
            blaze_decode::TrackSet::complete(subs),
        );
        seed_details(&mut core, 0, Some(catalog), Some(true));
        core
    }

    fn labels(core: &mut AppCore) -> Vec<String> {
        core.subtitle_picker_rows()
            .iter()
            .map(|r| format!("{}{}", if r.active { "✓ " } else { "" }, r.label))
            .collect()
    }

    #[test]
    fn identical_pgs_rows_are_distinguishable_even_in_the_toast() {
        let mut first = sub(1, "eng");
        first.codec = "PGS".into();
        first.capability = blaze_decode::TrackCapability::Picture;
        let mut second = first.clone();
        second.id.local_id = 2;
        let mut core = core_with_subtitle_tracks(vec![first, second]);
        core.select_subtitle_row(3);
        assert_eq!(core.toast_native.unwrap().message, "English · PGS 2");
    }

    /// The picker lists Off, Automatic, then the file's tracks; selecting a row applies it.
    #[test]
    fn selecting_a_picker_row_applies_that_track() {
        use crate::subtitle::SubtitleWant;
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng"), sub(1, "fra")]);
        assert_eq!(
            labels(&mut core),
            vec!["✓ Off", "Automatic", "English · SubRip", "French · SubRip"]
        );

        core.select_subtitle_row(3); // French
        assert!(core.subtitles.selection.enabled);
        assert_eq!(
            core.subtitles.selection.want,
            SubtitleWant::Track(blaze_decode::TrackId {
                catalog_generation: 1,
                local_id: 1
            }),
        );
        assert!(core.settings.subtitles, "the preference follows the choice");
        // The tick moves with it, and the toast names what was picked.
        assert_eq!(
            labels(&mut core),
            vec!["Off", "Automatic", "English · SubRip", "✓ French · SubRip"]
        );
        let t = core.toast_native.as_ref().expect("the user is told");
        assert_eq!(
            (t.message.as_str(), t.icon),
            ("French · SubRip", ToastIcon::Captions)
        );

        // ...and row 0 is a real way back to off.
        core.select_subtitle_row(0);
        assert!(!core.subtitles.selection.enabled);
        assert!(!core.settings.subtitles);
        assert_eq!(labels(&mut core)[0], "✓ Off");
    }

    /// An engine that's there, for the picker: nothing is transcribed in these tests.
    struct AnEngine;

    impl crate::app_core_impl::transcription::Transcriber for AnEngine {
        fn models(&self) -> Vec<String> {
            vec!["fast".into()]
        }
        fn engine(
            &self,
            model: &str,
        ) -> Result<Box<dyn crate::transcription::SpeechEngine>, crate::transcription::EngineError>
        {
            use crate::transcription::fake::{Behaviour, FakeEngine};
            Ok(Box::new(FakeEngine::new(model, Behaviour::Never)))
        }
        fn sound(
            &self,
            _source: &Arc<dyn ItemSource>,
            _item: usize,
            _how: crate::app_core_impl::transcription::SoundAccess,
        ) -> Result<
            Box<dyn crate::transcription::SoundSource>,
            crate::app_core_impl::transcription::NoSound,
        > {
            Err("not in these tests".to_string().into())
        }
    }

    /// With an engine, the picker offers the transcription last; it's a choice like a track, and
    /// `C` keeps it (task #305). Without one, the rows are as they were (the tests above).
    #[test]
    fn the_transcribed_row_comes_last_and_c_keeps_it() {
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng"), sub(1, "fra")]);
        core.set_transcriber(Some(Arc::new(AnEngine)));
        assert_eq!(
            labels(&mut core),
            vec![
                "✓ Off",
                "Automatic",
                "English · SubRip",
                "French · SubRip",
                "Transcribed (English)"
            ]
        );
        core.select_subtitle_row(4);
        assert!(core.subtitles.selection.enabled && core.settings.subtitles);
        assert_eq!(
            core.toast_native.as_ref().unwrap().message,
            "Transcribed (English)"
        );
        assert_eq!(
            labels(&mut core),
            vec![
                "Off",
                "Automatic",
                "English · SubRip",
                "French · SubRip",
                "✓ Transcribed (English)"
            ],
            "nothing else is ticked while it shows"
        );

        core.dispatch_action(Action::ToggleSubtitles);
        assert_eq!(labels(&mut core)[0], "✓ Off");
        core.dispatch_action(Action::ToggleSubtitles);
        assert_eq!(
            labels(&mut core)[4],
            "✓ Transcribed (English)",
            "C brings it back"
        );

        core.select_subtitle_row(3);
        assert_eq!(
            labels(&mut core)[3],
            "✓ French · SubRip",
            "a track replaces it"
        );
        assert_eq!(labels(&mut core)[4], "Transcribed (English)");
    }

    /// The owner, 2026-12-26: "the ability to hit C and use the transcriptions as subtitles on the videos". It said
    /// "Subtitles on" there, and nothing came.
    #[test]
    fn c_shows_the_transcription_where_the_file_has_no_subtitles() {
        let with = |tracks| {
            let mut core = core_with_subtitle_tracks(tracks);
            core.native_toast = true;
            core.set_transcriber(Some(Arc::new(AnEngine)));
            core
        };
        let c = |core: &mut AppCore| {
            core.dispatch_action(Action::ToggleSubtitles);
            core.toast_native.take().unwrap().message
        };
        // Whether subtitles were off or already on, without anything to see.
        for on in [false, true] {
            let mut core = with(vec![]);
            core.subtitles.selection.enabled = on;
            assert!(!core.transcription_shown(0));
            assert_eq!(c(&mut core), "Transcribed (English)");
            assert!(core.transcription_shown(0) && core.settings.subtitles);
            assert_eq!(c(&mut core), "Subtitles off");
            assert!(!core.transcription_shown(0) && !core.subtitles_on());
            assert_eq!(c(&mut core), "Transcribed (English)");
        }
        // It holds for the next ones, until Blaze quits. The owner: "not force the user to keep pressing it over and
        // over again". One with its own shows those, and whatever is done there, the one after it has them again.
        let next = |core: &mut AppCore, tracks| core.exif_cache = with(tracks).exif_cache;
        let on_the_way: [fn(&mut AppCore); 4] = [
            |_| (),
            |core| {
                core.dispatch_action(Action::ToggleSubtitles);
                core.dispatch_action(Action::ToggleSubtitles);
            },
            |core| core.select_subtitle_row(2), // English
            |core| core.cycle_subtitle_track(),
        ];
        for (i, does) in on_the_way.into_iter().enumerate() {
            let mut core = with(vec![]);
            c(&mut core);
            next(&mut core, vec![sub(0, "eng")]);
            assert!(!core.transcription_shown(0), "{i}: its own");
            does(&mut core);
            assert!(!core.transcription_shown(0), "{i}: its own still");
            next(&mut core, vec![]);
            assert!(core.transcription_shown(0), "{i}: without pressing C");
        }
        // The first one may have its own, too.
        let mut core = with(vec![sub(0, "eng")]);
        assert_eq!(c(&mut core), "Subtitles on");
        next(&mut core, vec![]);
        assert!(core.transcription_shown(0));
        // Turned off, it's off for the next ones, with C and in the menu.
        for off in [
            |core: &mut AppCore| core.dispatch_action(Action::ToggleSubtitles),
            |core: &mut AppCore| core.select_subtitle_row(0),
        ] {
            let mut core = with(vec![sub(0, "eng")]);
            c(&mut core);
            off(&mut core);
            next(&mut core, vec![]);
            assert!(!core.transcription_shown(0) && !core.transcription.films);
        }
        // Subtitles that are on from the last time don't have anything transcribed by themselves.
        let mut core = with(vec![]);
        core.subtitles.selection.enabled = true;
        assert!(!core.transcription_shown(0));
        // Without an engine it's what it was.
        let mut core = with(vec![]);
        core.set_transcriber(None);
        assert_eq!(c(&mut core), "Subtitles on");
        assert_eq!(c(&mut core), "Subtitles off");
    }

    /// Automatic transcription shows only where the file has no subtitles of its own.
    #[test]
    fn automatic_transcription_shows_only_where_the_file_has_none() {
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng")]);
        core.set_transcriber(Some(Arc::new(AnEngine)));
        core.settings.automatic_transcription = true;
        core.subtitles.selection.enabled = true;
        assert!(!core.transcription_shown(0), "the file's English shows");

        let mut core = core_with_subtitle_tracks(vec![]);
        core.set_transcriber(Some(Arc::new(AnEngine)));
        core.settings.automatic_transcription = true;
        core.subtitles.selection.enabled = true;
        assert!(core.transcription_shown(0));
        core.subtitles.selection.enabled = false;
        assert!(!core.transcription_shown(0), "subtitles off is off");
    }

    /// **The owner's bug, pinned** (2026-07-15, on Ad Astra): pick Chinese, press `C` twice,
    /// and English came back. `C` set the mode to `Automatic` on the way back on, because
    /// one enum held both "are subtitles on" and "which one" — so turning them off *had* to
    /// destroy the choice.
    ///
    /// `C` must flip exactly one of those and leave the other alone.
    #[test]
    fn c_toggles_without_forgetting_the_picked_track() {
        use crate::subtitle::SubtitleWant;
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng"), sub(1, "zho")]);
        core.select_subtitle_row(3); // Chinese — not what Automatic would choose
        let picked = core.subtitles.selection.want;
        assert!(matches!(picked, SubtitleWant::Track(_)));

        core.dispatch_action(Action::ToggleSubtitles); // off
        assert!(!core.subtitles.selection.enabled);
        assert_eq!(
            core.subtitles.selection.want, picked,
            "off must not destroy the choice"
        );

        core.dispatch_action(Action::ToggleSubtitles); // on again
        assert!(core.subtitles.selection.enabled);
        assert_eq!(
            core.subtitles.selection.want, picked,
            "and on must bring back what was picked, not Automatic"
        );
        assert_eq!(
            labels(&mut core),
            vec!["Off", "Automatic", "English · SubRip", "✓ Chinese · SubRip"],
            "Chinese is back on screen — this is the bug the owner reported"
        );
    }

    /// **The point of the shared list.** `Shift+C` steps through *tracks* — the very rows the
    /// picker draws, in its order. Off is `C`'s job and Automatic is not a step (it resolves
    /// to one of these tracks, so it would show the same subtitles twice under two names).
    #[test]
    fn shift_c_walks_the_pickers_track_rows() {
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng"), sub(1, "fra")]);
        let rows: Vec<String> = core
            .subtitle_picker_rows()
            .iter()
            .map(|r| r.label.clone())
            .collect();

        // From off, three presses: first track, second track, wrap to the first.
        let mut visited = Vec::new();
        for _ in 0..3 {
            core.dispatch_action(Action::SubtitleCycle);
            let ticked = core
                .subtitle_picker_rows()
                .into_iter()
                .find(|r| r.active)
                .expect("something is always ticked");
            visited.push(ticked.label);
        }
        assert_eq!(
            visited,
            vec![rows[2].clone(), rows[3].clone(), rows[2].clone()],
            "the track rows, in the picker's order, wrapping"
        );
        assert!(
            core.subtitles.selection.enabled,
            "asking for the next track when they're off can only mean you want to see one"
        );
    }

    /// An index that no longer exists (the list changed under an open popover) must be
    /// ignored — never clamped onto a neighbouring track the user did not click.
    #[test]
    fn an_out_of_range_row_selects_nothing() {
        let mut core = core_with_subtitle_tracks(vec![sub(0, "eng")]);
        core.select_subtitle_row(99);
        assert!(!core.subtitles.selection.enabled, "unchanged");
        assert!(core.toast_native.is_none(), "and says nothing");
    }

    /// "Still reading the tracks" and "this file has none" are different answers, and an
    /// empty list must not be drawn as the second one.
    #[test]
    fn an_unprobed_video_is_not_the_same_as_a_video_with_no_tracks() {
        let mut core = core_with_a_native_video();
        assert!(core.subtitle_picker_rows().is_empty());
        assert!(!core.subtitle_tracks_known(), "the probe has not landed");

        let mut probed = core_with_subtitle_tracks(vec![]);
        assert!(probed.subtitle_tracks_known(), "it landed, and said none");
        assert_eq!(labels(&mut probed), vec!["✓ Off"], "just the Off row");
    }

    /// A still is not a video: the picker offers nothing rather than the last film's tracks.
    #[test]
    fn a_still_offers_no_picker_rows() {
        let mut core = test_core();
        core.displayed_item = Some(0);
        assert!(core.subtitle_picker_rows().is_empty());
        assert!(!core.subtitle_tracks_known());
    }
}
