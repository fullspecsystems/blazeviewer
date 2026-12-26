//! **Play Folder** (task #179, audio plan §8.5): when a song or recording has played to its end, the
//! next one in the folder starts, and the view goes along to it. Which one is next is
//! [`crate::play_folder::next_track`]. A new open per track for now, so there's a short gap; gapless
//! joins come later. Moving on by hand still stops the music, as before.

use super::*;

impl AppCore {
    /// Playback ▸ Play Folder: on or off, and remembered.
    pub fn toggle_play_folder(&mut self) {
        let on = !self.settings.play_folder;
        self.settings.play_folder = on;
        if self.persist_prefs {
            self.settings.save();
        }
        self.show_toast(if on {
            "Play folder: on"
        } else {
            "Play folder: off"
        });
    }

    /// A song or recording played to its end: with Play Folder on, the next one starts, from where it
    /// was left if it's a long recording, and the view goes along as if Right had been pressed. `true`
    /// if one did.
    pub(super) fn play_next_track(&mut self) -> bool {
        if !self.settings.play_folder || self.slideshow.on {
            return false;
        }
        let next = crate::play_folder::next_track(&self.playlist, |i| self.item_is_audio(i));
        let Some(next) = next else {
            return false;
        };
        // In the random walk if that's how the person goes, so the one after comes after it.
        if self.playlist.last_direction() == blaze_core::Direction::Random {
            for _ in 0..self.playlist.len() {
                if self.playlist.current() == Some(next) {
                    break;
                }
                self.playlist.random_next();
            }
        } else {
            self.playlist.step_to(next, blaze_core::Direction::Forward);
        }
        self.follow_playlist();
        self.start_audio(next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::{effects, sample};
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::video::{AudioClockState, VideoSessionId};

    /// A folder of a song, a photo, a song and a song, on the first one.
    fn folder() -> (AppCore, crate::audio::Forced) {
        let on = crate::audio::force(true);
        let mut core = test_core();
        let dir = std::env::temp_dir().join(format!("blaze-play-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<_> = ["a.flac", "b.png", "c.flac", "d.flac"]
            .iter()
            .map(|name| dir.join(name))
            .collect();
        for f in &files {
            std::fs::write(f, b"fLaC").unwrap();
        }
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(files));
        core.playlist = blaze_core::Playlist::new(4, 1);
        core.displayed_item = Some(0);
        core.target_item = Some(0);
        core.settings.play_folder = true;
        (core, on)
    }

    /// The track that was started, and where.
    fn started(core: &mut AppCore) -> Option<(VideoSessionId, Duration)> {
        effects(core).into_iter().find_map(|e| match e {
            contract::CoreEffect::StartAudio {
                session_id, start, ..
            } => Some((session_id, start)),
            _ => None,
        })
    }

    /// Play what's started to its end.
    fn play_to_the_end(core: &mut AppCore, id: VideoSessionId) {
        core.audio_track_duration(id.0, Some(Duration::from_secs(30)));
        core.video_audio_clock(sample(id, AudioClockState::Paused, 0.0));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 12.0));
        effects(core);
        core.video_audio_clock(sample(id, AudioClockState::Ended, 30.0));
    }

    fn playing_item(core: &AppCore) -> Option<usize> {
        core.audio_play.as_ref().map(|a| a.item)
    }

    #[test]
    fn the_next_song_starts_when_one_has_played_to_its_end_and_the_view_goes_along() {
        let (mut core, _on) = folder();
        core.toggle_play_pause();
        let (id, _) = started(&mut core).expect("the first song");
        play_to_the_end(&mut core, id);
        let (next, at) = started(&mut core).expect("the next song");
        assert_ne!(next, id);
        assert_eq!(at, Duration::ZERO);
        assert_eq!(playing_item(&core), Some(2), "the photo is passed over");
        assert_eq!(core.playlist.current(), Some(2));
        assert_eq!(core.target_item, Some(2), "the view goes along");
        // And on to the last, where it stops.
        play_to_the_end(&mut core, next);
        let (last, _) = started(&mut core).expect("the last song");
        assert_eq!(playing_item(&core), Some(3));
        play_to_the_end(&mut core, last);
        assert_eq!(
            started(&mut core),
            None,
            "nothing after the end of the folder"
        );
        assert_eq!(core.playlist.current(), Some(3));
    }

    #[test]
    fn without_play_folder_a_song_just_ends() {
        let (mut core, _on) = folder();
        core.settings.play_folder = false;
        core.toggle_play_pause();
        let (id, _) = started(&mut core).unwrap();
        play_to_the_end(&mut core, id);
        assert_eq!(started(&mut core), None);
        assert_eq!(core.playlist.current(), Some(0));
    }

    #[test]
    fn a_seek_to_the_end_doesnt_go_on() {
        let (mut core, _on) = folder();
        core.toggle_play_pause();
        let (id, _) = started(&mut core).unwrap();
        core.audio_track_duration(id.0, Some(Duration::from_secs(30)));
        core.video_audio_clock(sample(id, AudioClockState::Playing, 12.0));
        assert!(core.audio_seek_fraction(1.0, false));
        effects(&mut core);
        core.video_audio_clock(sample(id, AudioClockState::Ended, 30.0));
        assert_eq!(started(&mut core), None);
        assert_eq!(playing_item(&core), Some(0));
    }

    #[test]
    fn a_long_recording_starts_where_it_was_left_and_a_song_at_normal_speed() {
        let (mut core, _on) = folder();
        core.keep_place(2, Duration::from_secs(600));
        core.toggle_play_pause();
        let (id, _) = started(&mut core).unwrap();
        core.set_playback_speed(2.0);
        play_to_the_end(&mut core, id);
        let (_, at) = started(&mut core).expect("the next one");
        assert_eq!(at, Duration::from_secs(600));
        assert_eq!(core.speeds.song, 1.0);
    }

    #[test]
    fn the_setting_is_turned_on_and_off() {
        let (mut core, _on) = folder();
        core.settings.play_folder = false;
        core.dispatch_action(Action::PlayFolder);
        assert!(core.settings.play_folder);
        core.dispatch_action(Action::PlayFolder);
        assert!(!core.settings.play_folder);
    }
}
