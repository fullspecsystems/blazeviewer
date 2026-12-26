//! **Play Folder** (task #179, audio plan §8.5): when a song or recording has played to its end, the
//! next one in the folder starts, and the view goes along to it. Which one is next is
//! [`crate::play_folder::next_track`]. A new open per track for now, so there's a short gap; gapless
//! joins come later.
//!
//! Moving on by hand while it plays is the next track button of a CD player (the owner, 2026-12-25): the
//! next song in that direction plays, past photos and videos. A click on a thumbnail plays that song. A
//! photo that's clicked, or anything done while it's paused, leaves it silent, as without Play Folder.

use super::*;
use crate::audio_session::Intent;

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

    /// Whether a folder's music plays right now, so moving on goes from song to song.
    pub(super) fn folder_plays(&self) -> bool {
        let here = self.playlist.current();
        let plays = self.audio_play.as_ref().is_some_and(|a| {
            let live = a.session.state().is_live() && a.session.intent() == Intent::Play;
            live && !a.parked && here == Some(a.item)
        });
        plays && self.settings.play_folder && !self.slideshow.on
    }

    /// The playlist made one step with `nav`, away from the song `from`. Go further to the next song that
    /// way. With no other song there, it stays with that step, or the photos couldn't be reached.
    pub(super) fn go_on_to_a_song(&mut self, nav: Nav, from: Option<usize>) -> bool {
        let one_step = self.playlist.clone();
        for _ in 0..self.source.len() {
            match self.playlist.current() {
                here if here == from => break,
                Some(item) if self.item_is_audio(item) => return true,
                _ => self.move_playlist(nav),
            }
        }
        self.playlist = one_step;
        false
    }

    /// The view has moved on. Play what's there, if it's a song.
    pub(super) fn play_song_here(&mut self) {
        let song = self.playlist.current().filter(|&i| self.item_is_audio(i));
        if let Some(song) = song {
            self.start_audio(song);
        }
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

    /// What's on screen arrives at once here.
    fn press(core: &mut AppCore, action: Action) -> Option<(VideoSessionId, Duration)> {
        effects(core);
        core.displayed_item = core.target_item;
        core.nav_press(BlazeKey::Space, action);
        started(core)
    }

    fn playing_folder() -> (AppCore, crate::audio::Forced) {
        let (mut core, on) = folder();
        core.toggle_play_pause();
        let (id, _) = started(&mut core).unwrap();
        core.video_audio_clock(sample(id, AudioClockState::Playing, 2.0));
        (core, on)
    }

    /// The owner, 2026-12-25: "like clicking the next track button on a CD player".
    #[test]
    fn moving_on_by_hand_keeps_the_music_going() {
        let (mut core, _on) = playing_folder();
        core.set_playback_speed(2.0);
        let (id, at) = press(&mut core, Action::SkipNext).expect("the next song");
        assert_eq!((playing_item(&core), at), (Some(2), Duration::ZERO));
        assert_eq!(core.target_item, Some(2), "past the photo, with the view");
        assert_eq!(core.speeds.song, 1.0);
        assert!(core.held.is_empty(), "holding the key is still one song");
        // It hasn't been heard yet, and that's fine.
        let (next, _) = press(&mut core, Action::SkipNext).expect("the one after it");
        assert!(next != id && playing_item(&core) == Some(3));
        press(&mut core, Action::Prev).expect("and back");
        assert_eq!(playing_item(&core), Some(2));
        press(&mut core, Action::Prev).expect("past the photo again");
        assert_eq!(playing_item(&core), Some(0));
        press(&mut core, Action::Prev).expect("round, as browsing goes");
        assert_eq!(playing_item(&core), Some(3));
        press(&mut core, Action::Random).expect("any other song");
        assert!(matches!(playing_item(&core), Some(0 | 2)));
    }

    #[test]
    fn a_click_on_another_song_plays_it_and_one_on_a_photo_stops() {
        let (mut core, _on) = playing_folder();
        core.thumb_jump(3);
        assert!(started(&mut core).is_some());
        assert_eq!(playing_item(&core), Some(3));
        core.displayed_item = core.target_item;
        core.thumb_jump(1);
        assert!(started(&mut core).is_none());
        assert_eq!((playing_item(&core), core.target_item), (None, Some(1)));
    }

    #[test]
    fn moving_on_stays_silent_unless_a_folder_plays() {
        // Paused: the next item is the photo, as always.
        let (mut core, _on) = playing_folder();
        core.toggle_play_pause();
        assert!(press(&mut core, Action::SkipNext).is_none());
        assert_eq!((playing_item(&core), core.target_item), (None, Some(1)));
        // Without Play Folder.
        let (mut core, _on2) = playing_folder();
        core.settings.play_folder = false;
        assert!(press(&mut core, Action::SkipNext).is_none());
        assert_eq!((playing_item(&core), core.target_item), (None, Some(1)));
        // At the end of the last song nothing plays any more.
        let (mut core, _on3) = playing_folder();
        core.thumb_jump(3);
        let (id, _) = started(&mut core).unwrap();
        play_to_the_end(&mut core, id);
        assert!(press(&mut core, Action::Prev).is_none());
        assert_eq!(core.target_item, Some(2));
    }

    #[test]
    fn with_a_single_song_the_photos_are_still_reached() {
        let (mut core, _on) = playing_folder();
        let photos: Vec<_> = (0..3)
            .map(|i| std::path::PathBuf::from(format!("{i}.png")))
            .collect();
        let song = core.source.path(0).unwrap().to_path_buf();
        core.source =
            std::sync::Arc::new(blaze_source::FsSource::new([vec![song], photos].concat()));
        assert!(press(&mut core, Action::SkipNext).is_none());
        assert_eq!((playing_item(&core), core.target_item), (None, Some(1)));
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
