//! **Changing the playback speed** — the `AppCore` half of [`crate::playback_speed`] (task #201).

use super::*;
use crate::playback_speed::{is_book, step};
use crate::video_native::ActiveVideoBackend;

impl AppCore {
    /// How fast what's playing plays. The bar shows it.
    pub fn playback_speed(&self) -> f32 {
        if let Some(a) = &self.audio_play {
            if a.is_song {
                return self.speeds.song;
            }
        } else if self
            .video
            .as_ref()
            .is_some_and(ActiveVideoBackend::is_live_photo)
        {
            return 1.0; // a moment, not a film
        }
        self.speeds.kept
    }

    pub(super) fn step_playback_speed(&mut self, faster: bool) {
        self.set_playback_speed(step(self.playback_speed(), faster));
    }

    /// Play faster or slower from here on. Nothing happens without a film or a song: the speed isn't
    /// shown then.
    pub fn set_playback_speed(&mut self, speed: f32) {
        if !self.has_playback_bar() || !speed.is_finite() {
            return;
        }
        let speed = speed.clamp(0.5, 4.0);
        // Said again at the end of the list, too: the bar shows itself, so the key did something.
        if speed != self.playback_speed() {
            match &self.audio_play {
                Some(a) if a.is_song => self.speeds.song = speed,
                _ => self.speeds.kept = speed,
            }
            let now = self.now;
            if let Some(v) = self.session_mut() {
                v.session.set_speed(speed, now);
            }
            self.effects
                .push(contract::CoreEffect::SetPlaybackSpeed(speed));
        }
        self.arm_video_line_flash();
        self.update_video_progress();
        self.draw();
    }

    /// The film stands still until the sound has started at its new speed.
    pub fn picture_waits_for_sound(&self) -> bool {
        self.session_ref()
            .is_some_and(|v| v.session.waits_for_sound())
    }

    /// Tell a player that was just started how fast to go. It starts at normal speed by itself.
    pub(super) fn start_at_speed(&mut self) {
        let speed = self.playback_speed();
        if speed != 1.0 {
            self.effects
                .push(contract::CoreEffect::SetPlaybackSpeed(speed));
        }
    }

    /// Whether the audio file `item` is a song, as far as it's known when it starts.
    pub(super) fn is_song(&self, item: usize) -> bool {
        let details = self.exif_cache.get(&item);
        let spoken = details
            .and_then(|d| d.track.as_ref())
            .is_some_and(|t| t.spoken);
        !spoken && !is_book(self.source.name(item))
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::{effects, sample, song_core};
    use super::*;
    use crate::video::{AudioClockState, VideoSessionId};
    use contract::CoreEffect;

    fn told(core: &mut AppCore) -> Vec<f32> {
        let all = effects(core).into_iter().filter_map(|e| match e {
            CoreEffect::SetPlaybackSpeed(s) => Some(s),
            _ => None,
        });
        all.collect()
    }

    fn spoken(core: &mut AppCore) {
        let track = crate::track_details::Track {
            spoken: true,
            ..Default::default()
        };
        let details = crate::app_core::ItemDetails {
            track: Some(track),
            ..Default::default()
        };
        core.exif_cache.insert(0, details);
    }

    fn play(core: &mut AppCore) {
        core.toggle_play_pause();
        let id = VideoSessionId(core.audio_bar().unwrap().session.0);
        core.video_audio_clock(sample(id, AudioClockState::Playing, 0.0));
    }

    #[test]
    fn a_song_starts_at_normal_speed_and_a_podcast_at_the_last_one() {
        let (mut core, _on) = song_core();
        play(&mut core);
        assert!(told(&mut core).is_empty(), "nothing to say at normal speed");
        core.dispatch_action(Action::SpeedFaster);
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!(told(&mut core), [1.25, 1.5]);
        assert_eq!(core.playback_speed(), 1.5);
        core.stop_audio();
        play(&mut core);
        assert_eq!((told(&mut core), core.playback_speed()), (vec![], 1.0));

        core.stop_audio();
        spoken(&mut core);
        play(&mut core);
        assert_eq!(core.playback_speed(), 1.0, "a song's speed is its own");
        core.set_playback_speed(1.5);
        assert_eq!(told(&mut core), [1.5]);
        core.stop_audio();
        play(&mut core);
        assert_eq!(told(&mut core), [1.5], "after the player was started");
        core.dispatch_action(Action::SpeedNormal);
        assert_eq!((told(&mut core), core.playback_speed()), (vec![1.0], 1.0));
    }

    #[test]
    fn the_ends_of_the_list_and_no_player_change_nothing() {
        let (mut core, _on) = song_core();
        core.dispatch_action(Action::SpeedFaster);
        assert_eq!((told(&mut core), core.playback_speed()), (vec![], 1.0));
        play(&mut core);
        core.set_playback_speed(9.0);
        assert_eq!(told(&mut core), [4.0]);
        core.dispatch_action(Action::SpeedFaster);
        core.set_playback_speed(f32::NAN);
        assert_eq!((told(&mut core), core.playback_speed()), (vec![], 4.0));
    }
}
