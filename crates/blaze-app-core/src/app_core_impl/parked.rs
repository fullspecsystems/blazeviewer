//! **Something that was left partway is shown as if it were paused there** (task #179). Coming back to a
//! film, a podcast or a long recording, its bar shows the place at once, and a film its picture. A song
//! that hasn't been played is paused at its beginning: there's no picture its controls could cover, and
//! a tracker module's notes don't push its card away when it starts.
//!
//! Until someone presses Play it's like any other item: Space and the arrows go on to the next one, a
//! slideshow passes, and media keys belong to other apps. A song has no decoder and no sound yet.

use super::*;
use crate::video_native::ActiveVideoBackend;

/// How long a film has to be on screen before it's opened. Browsing past one costs nothing.
const FILM_SETTLED: Duration = Duration::from_millis(400);

impl AppCore {
    /// Show the item on screen paused where it was left, once the deck is still.
    pub(super) fn tick_parked(&mut self, now: Instant, blazing: bool) -> Option<Instant> {
        if self.slideshow.on {
            if self.is_parked() {
                self.stop_playback();
            }
            return None;
        }
        let item = self.displayed_item?;
        let place = self.place_of(item);
        let song = self.item_is_audio(item);
        if place.is_none() && !song {
            return None;
        }
        if self.video.is_some() || self.audio_play.is_some() || self.pending_disc_play.is_some() {
            return None;
        }
        if blazing || self.held_nav().is_some() || !self.target_caught_up() {
            return None;
        }
        if song {
            self.park_audio(item, place.unwrap_or_default());
        } else if self.film_can_wait(item) {
            let due = self.last_present.unwrap_or(now) + FILM_SETTLED;
            if now < due {
                return Some(due);
            }
            self.park_film(item);
        }
        None
    }

    /// Whether `item` is a film that can be opened just to be looked at: a file, not one that has to be
    /// unpacked or downloaded, and not a title of a disc.
    fn film_can_wait(&self, item: usize) -> bool {
        self.item_is_video(item)
            && !self.source.remote()
            && self.source.media_path(item).is_some()
            && self.source.feature(item).is_none()
    }

    /// The film on screen is parked, or the song.
    pub(super) fn is_parked(&self) -> bool {
        self.film_is_parked() || self.audio_play.as_ref().is_some_and(|a| a.parked)
    }

    pub(super) fn film_is_parked(&self) -> bool {
        self.video.as_ref().is_some_and(ActiveVideoBackend::parked)
    }

    /// Its picture is up, so the bar can say where that is.
    pub(super) fn parked_film_is_up(&self) -> bool {
        let up = |v: &&ActiveVideoBackend| {
            v.parked() && v.state() == crate::video::VideoSessionState::Paused
        };
        self.displayed_movie().as_ref().is_some_and(up)
    }

    /// `P` on a parked film. `true` if that was all there is to do.
    pub(super) fn play_parked_film(&mut self) -> bool {
        use crate::video::VideoSessionState::*;
        let Some(film) = self.video.as_mut().filter(|v| v.parked()) else {
            return false;
        };
        film.park(false);
        let state = film.state();
        match film {
            // It's still looking for its place, and was to stop there.
            ActiveVideoBackend::Session(v) if matches!(state, Seeking | Buffering) => {
                if !v.session.play_intent() {
                    v.session.turn_intent();
                }
            }
            ActiveVideoBackend::Session(_) if state == Opening => {}
            ActiveVideoBackend::Native(p) if state != Paused => {
                let session_id = p.session_id;
                self.effects
                    .push(contract::CoreEffect::ResumeVideo { session_id });
            }
            _ => return false,
        }
        self.arm_video_line_flash();
        self.draw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::{effects, sample, song_core};
    use super::*;
    use crate::app_core_impl::test_support::core_with_a_native_video;
    use crate::video::{AudioClockState, VideoSessionState};
    use contract::CoreEffect;

    const PLACE: Duration = Duration::from_secs(1200);

    /// A long recording that was left at 20 minutes, back on screen.
    fn podcast() -> (AppCore, crate::audio::Forced) {
        let (mut core, on) = song_core();
        core.native_info = true;
        core.current = Some(crate::meta::PhotoMeta {
            rel: "song.flac".into(),
            w: 1,
            h: 1,
            size: None,
            codec: "FLAC",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: None,
            karaoke: false,
        });
        core.presented_epoch = Some(core.epoch);
        core.keep_place(0, PLACE);
        (core, on)
    }

    fn still(core: &mut AppCore) -> Option<Instant> {
        let now = core.now;
        core.tick_parked(now, false)
    }

    /// The owner, 2026-12-25: places last until Blaze quits, whatever else is opened.
    #[test]
    fn a_place_is_there_after_another_folder() {
        let (mut core, _on) = song_core();
        let folder = |name: &str| -> Arc<dyn blaze_source::ItemSource> {
            let song = std::path::PathBuf::from(format!("/{name}/01.mp3"));
            Arc::new(blaze_source::FsSource::new(vec![song]))
        };
        let (books, music) = (folder("books"), folder("music"));
        let open = |core: &mut AppCore, source, root: &str| {
            core.rebuild_playlist(source, root.into(), None, false, 0);
        };
        open(&mut core, books.clone(), "/books");
        core.keep_place(0, PLACE);
        open(&mut core, music, "/music");
        assert_eq!(core.place_of(0), None, "that's another 01.mp3");
        core.enter_empty_state();
        assert_eq!(core.place_of(0), None);
        open(&mut core, books, "/books");
        assert_eq!(core.place_of(0), Some(PLACE));
        core.forget_place(0);
        assert!(core.video_resume.is_empty());
    }

    /// It's often on screen before its tags have been read.
    #[test]
    fn its_length_is_there_as_soon_as_its_known() {
        let (mut core, _on) = podcast();
        still(&mut core);
        assert!(core.audio_bar().unwrap().length.is_none());
        let hour = Some(Duration::from_secs(3600));
        let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(crate::track_details::Track {
            facts: Some(blaze_decode::AudioFacts {
                duration: hour,
                ..Default::default()
            }),
            ..Default::default()
        });
        core.exif_cache.insert(0, details);
        assert_eq!(core.audio_bar().unwrap().length, hour);
        let row = core.audio_progress_row().unwrap();
        assert!(row.total.is_some() && row.fraction > 0.3);
    }

    #[test]
    fn a_podcast_shows_its_place_before_it_plays() {
        let (mut core, _on) = podcast();
        core.info_line = false;
        let now = core.now;
        core.tick_parked(now, true);
        assert!(core.audio_bar().is_none(), "not while moving past");
        still(&mut core);
        let bar = core.audio_bar().unwrap();
        assert_eq!((bar.position, bar.shows_pause), (PLACE, false));
        assert!(core.info_line_visible());
        let fx = effects(&mut core);
        assert!(fx.iter().any(|e| matches!(e, CoreEffect::PanelsChanged)));
        let sounds = |e: &CoreEffect| {
            matches!(
                e,
                CoreEffect::StartAudio { .. } | CoreEffect::ResumeVideoAudio
            )
        };
        assert!(!fx.iter().any(sounds), "no player yet");
        // Everything but Play is as on any other item.
        assert!(!core.space_toggles_video() && core.media_session_id() == 0);
        assert!(!core.audio_engaged() && core.audio_wake(now).is_none());
        for _ in 0..5 {
            core.now += Duration::from_secs(60);
            core.poll_audio();
        }
        assert_eq!(core.audio_bar().unwrap().position, PLACE, "it stays there");

        core.toggle_play_pause();
        let started = effects(&mut core).into_iter().find_map(|e| match e {
            CoreEffect::StartAudio {
                session_id, start, ..
            } => Some((session_id, start)),
            _ => None,
        });
        let (id, start) = started.unwrap();
        assert_eq!(start, PLACE);
        assert!(core.space_toggles_video(), "now Space pauses");
        core.video_audio_clock(sample(id, AudioClockState::Paused, 1200.0));
        assert!(core.audio_bar().unwrap().shows_pause);
    }

    #[test]
    fn coming_back_again_and_again_keeps_the_place() {
        let (mut core, _on) = podcast();
        for _ in 0..5 {
            still(&mut core);
            assert_eq!(core.audio_bar().unwrap().position, PLACE);
            core.stop_audio();
        }
        // Moved in the bar without playing it.
        still(&mut core);
        let audio = core.audio_play.as_mut().unwrap();
        audio.session.set_duration(Some(Duration::from_secs(3600)));
        assert!(core.audio_seek_fraction(0.5, false));
        assert_eq!(core.audio_bar().unwrap().position.as_secs(), 1800);
        effects(&mut core);
        core.stop_audio();
        assert!(!effects(&mut core)
            .iter()
            .any(|e| matches!(e, CoreEffect::StopVideoAudio)));
        still(&mut core);
        assert_eq!(core.audio_bar().unwrap().position.as_secs(), 1800);
        assert!(!core.audio_bar().unwrap().shows_pause);
    }

    #[test]
    fn a_song_waits_at_its_beginning() {
        let (mut core, _on) = podcast();
        core.video_resume.clear();
        still(&mut core);
        let bar = core.audio_bar().unwrap();
        assert_eq!((bar.position, bar.shows_pause), (Duration::ZERO, false));
        assert!(!core.space_toggles_video());
        core.stop_audio();
        assert!(core.video_resume.is_empty(), "nothing to remember");
        // Moved in the bar, a short song still starts over when someone comes back.
        still(&mut core);
        let audio = core.audio_play.as_mut().unwrap();
        audio.session.set_duration(Some(Duration::from_secs(200)));
        core.audio_seek_fraction(0.5, false);
        core.stop_audio();
        assert!(core.video_resume.is_empty());
        // A speed chosen before pressing Play counts.
        still(&mut core);
        core.set_playback_speed(1.5);
        effects(&mut core);
        core.toggle_play_pause();
        let speed = |e: &CoreEffect| matches!(e, CoreEffect::SetPlaybackSpeed(s) if *s == 1.5);
        assert!(effects(&mut core).iter().any(speed));
        // A click on the waveform, or on a chapter, plays from there.
        core.stop_audio();
        still(&mut core);
        core.audio_go_to(0, Duration::from_secs(90));
        let starts = |e: &CoreEffect| matches!(e, CoreEffect::StartAudio { start, .. } if start.as_secs() == 90);
        assert!(effects(&mut core).iter().any(starts));
    }

    #[test]
    fn a_slideshow_does_not_stop_at_something_parked() {
        let (mut core, _on) = podcast();
        still(&mut core);
        assert!(core.is_parked());
        core.slideshow.on = true;
        still(&mut core);
        assert!(!core.is_parked() && core.audio_play.is_none());
        assert_eq!(core.place_of(0), Some(PLACE), "still known");
    }

    #[test]
    fn a_parked_film_leaves_the_keys_alone_until_play() {
        let mut core = core_with_a_native_video();
        let film = core.video.as_mut().unwrap();
        film.park(true);
        let native = film.as_native_mut().unwrap();
        native.on_state_changed(native.session_id, VideoSessionState::Buffering);
        assert!(!core.parked_film_is_up(), "nothing to see yet");
        core.native_video_progress(7, 0.0, 7200.0);
        assert!(core.video_resume.is_empty(), "that isn't its place");
        core.native_video_state_changed(7, 3);
        assert!(core.parked_film_is_up());
        assert!(!core.space_toggles_video() && core.media_session_id() == 0);
        assert!(core.video_controls_session_id() != 0, "the bar is there");
        // Its place is its place, however often it's said.
        for _ in 0..3 {
            core.native_video_progress(7, 1200.0, 7200.0);
        }
        assert_eq!(core.place_of(0), Some(PLACE));

        core.effects.clear();
        core.video_play_pause(0);
        assert!(core
            .effects
            .iter()
            .any(|e| matches!(e, CoreEffect::ResumeVideo { .. })));
        assert!(!core.is_parked());
        core.native_video_state_changed(7, 2);
        assert!(core.space_toggles_video());
        core.native_video_progress(7, 1300.0, 7200.0);
        let place = core.place_of(0).unwrap();
        assert_eq!(place.as_secs(), 1298, "a moment before, as ever");
    }

    /// A film on a drive that has gone was opened again and again, with a message each time.
    #[cfg(all(target_os = "macos", feature = "ffvideo"))]
    #[test]
    fn a_parked_film_that_cant_be_opened_is_left_alone() {
        let mut core = crate::app_core_impl::test_support::test_core();
        let film = std::path::PathBuf::from("/nope/film.mkv");
        core.source = Arc::new(blaze_source::FsSource::new(vec![film]));
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.native_toast = true;
        core.last_present = Some(core.now);
        core.keep_place(0, PLACE);
        core.park_film(0);
        assert!(core.film_is_parked());
        let opened = core.video_seq;
        let end = Instant::now() + Duration::from_secs(5);
        while core.video.is_some() && Instant::now() < end {
            core.now = Instant::now();
            core.poll_video();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(core.video.is_none(), "it can't be opened");
        assert!(core.toast_native.is_none() && core.toast.is_none());
        core.now += Duration::from_secs(10);
        still(&mut core);
        assert_eq!(core.video_seq, opened, "it isn't tried again by itself");
    }

    #[test]
    fn play_counts_while_a_parked_film_is_still_opening() {
        let mut core = core_with_a_native_video();
        let film = core.video.as_mut().unwrap();
        film.park(true);
        let native = film.as_native_mut().unwrap();
        native.on_state_changed(native.session_id, VideoSessionState::Opening);
        core.effects.clear();
        core.video_play_pause(0);
        let plays = |e: &CoreEffect| matches!(e, CoreEffect::ResumeVideo { .. });
        assert!(core.effects.iter().any(plays) && !core.is_parked());
    }
}
