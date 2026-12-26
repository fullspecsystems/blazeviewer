//! **What's said, while a recording plays** (task #305): the words between its cover and its waveform, switched on
//! and off with C. Which recordings have them is decided in [`super::transcription`].

use super::*;
use crate::settings::SoundPicture;

/// How much of the window's height the words take from the cover: two lines, and some space around them.
const SHARE: f32 = 0.11;

/// Where a shell draws them, in points.
#[derive(Clone, Debug, PartialEq)]
pub struct SongWords {
    /// None while nobody speaks. The room stays, so nothing moves.
    pub lines: Vec<String>,
    pub height: f32,
    /// How far they are above the window's bottom.
    pub bottom: f32,
    pub font: f32,
}

impl AppCore {
    /// Where a song's cover or card goes: above the waveform, or in the middle if none is wanted, and above the
    /// words if there are any.
    pub(super) fn song_room(&self) -> blaze_render::Room {
        let mut room = match self.settings.sound_picture {
            SoundPicture::None => blaze_render::Room::SONG_ALONE,
            _ => blaze_render::Room::SONG,
        };
        if self.has_song_words() {
            room.height -= SHARE;
            room.lift += SHARE / 2.0;
        }
        room
    }

    /// Whether the song on screen shows its words, while it plays or before.
    pub(super) fn has_song_words(&self) -> bool {
        let item = self.displayed_item.filter(|&i| self.item_is_audio(i));
        item.is_some_and(|i| self.transcription_available() && self.words_shown(i))
    }

    /// Whether to offer them with a button. For a song C is enough.
    pub fn offers_song_words(&self) -> bool {
        let item = self.displayed_item.filter(|&i| self.item_is_audio(i));
        self.transcription_available()
            && item.is_some_and(|i| self.is_recording(i) && !self.is_module(i))
    }

    pub fn song_words(&self) -> Option<SongWords> {
        if !self.has_song_words() {
            return None;
        }
        let (above, bottom) = self.song_card_room();
        let all = above / self.song_room().height;
        let height = all * SHARE;
        Some(SongWords {
            lines: self.transcribed_cue().map_or_else(Vec::new, |c| c.lines),
            height,
            bottom: bottom - height,
            font: (all * 0.034).clamp(13.0, 26.0),
        })
    }

    /// Make room for them, or give it back, and wake when the next ones are said. The player reports its place
    /// only a few times a second.
    pub(super) fn tick_song_words(&mut self) -> Option<Instant> {
        let item = self.displayed_item.filter(|&i| self.item_is_audio(i))?;
        let room = Some(self.song_room());
        if self.view.room != room {
            self.view.room = room;
            self.push_view();
            self.draw();
            self.emit_panels_changed();
        }
        let (_, heard) = self.heard_now().filter(|(i, _)| *i == item)?;
        if !self.audio_playing() {
            return None;
        }
        let said = self
            .current_transcript()
            .filter(|_| self.transcription_shown(item))
            .and_then(|t| t.cue_track().next_boundary_after(heard));
        let read = self.transcript_page().next_after(heard);
        let next = [said, read].into_iter().flatten().min()?;
        // A little after it, or the clock may still be just before.
        let until =
            (next - heard).div_f32(self.playback_speed().max(0.1)) + Duration::from_millis(5);
        Some(self.now + until)
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio_play::tests::effects;
    use super::super::transcription::tests::{playing, until, FakeHost};
    use super::*;
    use crate::transcription::fake::Behaviour;

    #[test]
    fn the_cover_makes_room_for_the_words() {
        let host = FakeHost::new(Behaviour::Answers);
        let (mut core, _on, _) = playing(&host, 1.0);
        core.fit = Some(blaze_decode::FitBox {
            max_width: 1200,
            max_height: 800,
        });
        assert!(core.song_words().is_none());
        let (alone, below) = core.song_card_room();
        core.dispatch_action(Action::ToggleSubtitles);
        let words = core.song_words().expect("switched on");
        let (height, bottom) = core.song_card_room();
        let same = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(same(words.bottom, below), "where the cover ended");
        assert!(
            same(bottom, words.bottom + words.height),
            "it ends above them"
        );
        assert!(same(height + bottom, alone + below), "its top stays");
        assert!(words.height > 2.3 * words.font, "{words:?}");
        effects(&mut core);
        core.tick_song_words();
        assert_eq!(core.view.room, Some(core.song_room()));
        assert!(until(&mut core, |c| c
            .song_words()
            .is_some_and(|w| !w.lines.is_empty())));
        // The next look is when something else is said.
        let wake = core.tick_song_words().expect("it plays");
        assert!(wake > core.now && wake < core.now + Duration::from_secs(8));
        core.dispatch_action(Action::ToggleSubtitles);
        core.tick_song_words();
        assert!(core.song_words().is_none());
        assert_eq!(core.view.room, Some(blaze_render::Room::SONG));
    }
}
