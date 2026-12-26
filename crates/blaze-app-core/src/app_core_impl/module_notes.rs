//! **A tracker module's notes on screen** — the `AppCore` half of [`crate::module_notes`] (task #294).

use super::*;
use crate::module_notes::{Notes, NotesFrame, Shown, CARD, GAP};
use crate::song_file::SongFile;

/// How often they move while it plays. A row lasts for about a tenth of a second.
const STEP: Duration = Duration::from_millis(33);
/// To the title bar, and to the line for the place in the waveform.
const MARGIN: f32 = 18.0;

impl AppCore {
    pub(super) fn open_module_notes(&self, item: usize) -> Notes {
        let module = matches!(
            crate::video::item_kind(self.source.as_ref(), item),
            crate::video::LibraryItemKind::Audio(crate::audio::AudioContainer::Module)
        );
        if !module {
            return Notes::none();
        }
        let source = self.source.clone();
        Notes::open(move || {
            let input = SongFile::new(source.as_ref(), item).input().ok()?;
            Some(input.whole(blaze_modules::LARGEST as u64).ok()?.to_vec())
        })
    }

    /// The room above the waveform: how wide and high it is, and where it ends above the bottom.
    fn notes_room(&self) -> Option<(f32, f32, f32)> {
        let (_, _, sw, sh) = self.screen_and_image()?;
        let scale = self.viewport.scale_factor.max(0.1);
        let height = sh.saturating_sub(self.content_top_inset) as f32 / scale;
        let width = sw as f32 / scale;
        // Where the waveform goes, whether or not it's there yet, or else the bar.
        let top = match self.settings.sound_picture {
            crate::settings::SoundPicture::None => height - super::waveform::BAR,
            _ => crate::waveform::place(width, height, self.waveform_is_tall())?[1],
        };
        let room = top - 2.0 * MARGIN;
        Some((width, room, height - top + MARGIN))
    }

    /// The notes of the module on screen take the place of the big card, from the first row on, whether it
    /// plays or waits. So nothing moves when it starts or ends. The shells look for a change by
    /// themselves, thirty times a second while it plays.
    pub(super) fn tick_module_notes(&mut self, now: Instant) -> Option<Instant> {
        let works = |a: &audio_play::ActiveAudio| {
            !matches!(a.session.state(), crate::audio_session::State::Failed(_))
        };
        let engaged = self.audio_here().is_some_and(works) && self.song_card().is_some();
        let room = self.notes_room().filter(|_| engaged);
        let playing = self.audio_playing();
        let a = self.audio_play.as_mut()?;
        match room {
            Some((width, height, _)) => {
                let at = a.place_now(now);
                a.notes.follow(at, width, height);
            }
            None => {
                a.notes.hide();
            }
        }
        let busy = a.notes.is_opening() || playing && a.notes.shown().is_some();
        (engaged && busy).then(|| now + STEP)
    }

    /// The rows around the one that's heard.
    pub fn module_notes(&self) -> Option<&Shown> {
        self.audio_here()?.notes.shown()
    }

    /// How loud each channel that's shown is, from 0 to 1.
    pub fn module_levels(&self) -> &[f32] {
        self.audio_here().map_or(&[], |a| a.notes.levels())
    }

    pub fn module_notes_frame(&self) -> Option<NotesFrame> {
        let layout = self.module_notes()?.layout;
        let (width, height, bottom) = self.notes_room()?;
        // What's left over goes above and below.
        let bottom = bottom + ((height - layout.height()) / 2.0).max(0.0);
        let card = bottom + layout.height() - CARD;
        debug_assert!(!layout.card || card >= bottom + GAP);
        Some(NotesFrame {
            bottom,
            card_bottom: layout.card.then_some(card),
            card_width: (width - 48.0).min(640.0),
        })
    }

    /// Under the title on the small card: "ProTracker MOD (M.K.), 4 channels · 1:01", and the file's
    /// name. Many modules have a joke for a title, or none.
    pub fn module_card_lines(&self) -> [String; 2] {
        let Some(card) = self.song_card() else {
            return Default::default();
        };
        let row = |label| {
            card.rows
                .iter()
                .find(|r| r.0 == label)
                .map(|r| r.1.as_str())
        };
        let artist = Some(card.artist.as_str()).filter(|a| !a.is_empty());
        let parts = [artist, row("Format"), row("Duration")];
        let parts: Vec<_> = parts.into_iter().flatten().collect();
        [parts.join(" · "), row("File").unwrap_or_default().into()]
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::video::{AudioClockSample, AudioClockState, VideoSessionId};

    fn module_core() -> (AppCore, crate::audio::Forced, tempfile::TempDir) {
        let on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mod.city lights");
        std::fs::write(&file, blaze_modules::greetings()).unwrap();
        let mut core = test_core();
        core.source = Arc::new(blaze_source::FsSource::new(vec![file]));
        core.viewport.scale_factor = 2.0;
        core.content_top_inset = 100;
        core.fit = Some(FitBox {
            max_width: 2560,
            max_height: 1640,
        });
        core.nav_tip.image = Some((1, 1));
        (core.displayed_item, core.target_item) = (Some(0), Some(0));
        core.presented_epoch = Some(core.epoch);
        let song = SongFile::new(core.source.as_ref(), 0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let picture = crate::track_picture::on_screen(song, "Module", None, &cancel).unwrap();
        core.current = Some(crate::meta::PhotoMeta {
            rel: "mod.city lights".into(),
            w: 1,
            h: 1,
            size: None,
            codec: "Module",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            song: picture.song,
        });
        (core, on, dir)
    }

    #[test]
    fn a_modules_notes_are_there_from_the_start() {
        let (mut core, _on, _dir) = module_core();
        assert_eq!(core.tick_module_notes(core.now), None);
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session;
        let clock = |core: &mut AppCore, state, secs: f64| {
            core.video_audio_clock(AudioClockSample {
                session_id: VideoSessionId(id.0),
                state,
                position: Duration::from_secs_f64(secs),
                sampled_at_monotonic: Duration::ZERO,
                output_latency: None,
                speed: None,
            })
        };
        clock(&mut core, AudioClockState::Paused, 0.0);
        clock(&mut core, AudioClockState::Playing, 2.0);
        for _ in 0..500 {
            let wake = core.tick_module_notes(core.now);
            assert_eq!(wake, Some(core.now + STEP));
            if core.module_notes().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let shown = core.module_notes().unwrap();
        let middle = &shown.rows[shown.rows.len() / 2];
        assert_eq!(middle.number, Some(16), "two seconds in");
        assert_eq!(core.module_levels().len(), 1);
        let lines = core.module_card_lines();
        let facts = "ProTracker MOD (M.K.), 4 channels · 0:08";
        assert_eq!(lines, [facts, "mod.city lights"]);

        // The card is above the notes, and they're above the waveform.
        let frame = core.module_notes_frame().unwrap();
        let height = core.module_notes().unwrap().layout.height();
        let card = frame.card_bottom.unwrap();
        assert!(
            (frame.bottom + height - CARD - card).abs() < 0.1,
            "{frame:?}"
        );
        let content = (1640 - 100) as f32 / 2.0;
        assert!(card + CARD < content);
        let wave = crate::waveform::place(1280.0, content, false);
        assert!(frame.bottom > content - wave.unwrap()[1] + 8.0);

        // After the end they stay, and nothing has to be drawn any more.
        clock(&mut core, AudioClockState::Ended, 7.68);
        assert_eq!(core.tick_module_notes(core.now), None);
        assert!(core.module_notes().is_some());
        // It can't be played: that's for the card to say.
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session;
        core.video_audio_clock(AudioClockSample {
            session_id: VideoSessionId(id.0),
            state: AudioClockState::Failed,
            position: Duration::ZERO,
            sampled_at_monotonic: Duration::ZERO,
            output_latency: None,
            speed: None,
        });
        core.tick_module_notes(core.now);
        assert!(core.module_notes().is_none() && core.song_card().is_some());
    }

    /// The player of a five-minute song says where it is four times a second. A row lasts less than half
    /// of that.
    #[test]
    fn every_row_shows_up_however_seldom_the_player_speaks() {
        let (mut core, _on, _dir) = module_core();
        let start = core.now;
        let now = core.now;
        core.tick_parked(now, false);
        for _ in 0..500 {
            core.tick_module_notes(core.now);
            if core.module_notes().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let row = |core: &AppCore| {
            let rows = &core.module_notes().unwrap().rows;
            rows[rows.len() / 2].number.unwrap()
        };
        assert_eq!(row(&core), 0, "it waits on the first");
        assert_eq!(core.tick_module_notes(core.now), None, "and costs nothing");
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session;
        core.effects.clear(); // the player has heard of it
        let mut seen = Vec::new();
        for tick in 0..200u64 {
            let at = STEP * tick as u32;
            core.now = start + at;
            if tick % 8 == 0 || tick == 1 {
                // One as it starts, then seldom, and they waver by a few milliseconds.
                let wavers = Duration::from_millis(tick / 8 * 7 % 20);
                core.video_audio_clock(AudioClockSample {
                    session_id: VideoSessionId(id.0),
                    state: if tick == 0 {
                        AudioClockState::Paused
                    } else {
                        AudioClockState::Playing
                    },
                    position: at.saturating_sub(wavers),
                    sampled_at_monotonic: Duration::ZERO,
                    output_latency: None,
                    speed: Some(1.0),
                });
            }
            core.tick_module_notes(core.now);
            if core.module_notes().is_some() {
                seen.push(row(&core));
            }
        }
        seen.dedup();
        assert!(seen.len() > 40, "{seen:?}");
        let next = |w: &[usize]| w[1] == w[0] + 1 || w[1] == 0;
        assert!(seen.windows(2).all(next), "{seen:?}");
    }
}
