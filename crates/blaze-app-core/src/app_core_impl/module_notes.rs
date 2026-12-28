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
        if !SongFile::new(self.source.as_ref(), item).is_module() {
            return Notes::none();
        }
        let source = self.source.clone();
        Notes::open(move || {
            // An entry of an archive is unpacked for this, all of it.
            let most = blaze_modules::LARGEST as u64;
            if source.size_hint(item).is_some_and(|size| size > most) {
                return None;
            }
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

    /// The notes of the module on screen take the place of the big card, from the first moment, whether it
    /// plays, waits or goes by. So nothing moves when they've been read, when it starts or when it ends. The
    /// shells look for a change by themselves, thirty times a second while it plays.
    pub(super) fn tick_module_notes(&mut self, now: Instant) -> Option<Instant> {
        let room = self.notes_room().filter(|_| self.song_card().is_some());
        let opening = self.song_card().and_then(|c| c.opening.clone());
        let left = |i| self.place_of(i).is_some();
        let left_partway = self.displayed_item.is_some_and(left);
        let of = opening.zip(room.map(|(width, height, _)| (width, height)));
        self.module_beginning.show(of, left_partway);
        let works = |a: &audio_play::ActiveAudio| {
            !matches!(a.session.state(), crate::audio_session::State::Failed(_))
        };
        let engaged = room.is_some() && self.audio_here().is_some_and(works);
        let room = room.filter(|_| engaged);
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
        let read = self.audio_here().and_then(|a| a.notes.shown());
        read.or_else(|| self.module_beginning.shown())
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

    /// Under the title on the small card: "ProTracker MOD (M.K.), 4 channels · 1:01", and the file with its
    /// folders. Many modules have a joke for a title, or none, and a name as short as DOS allowed. The shells
    /// cut that line off on the left, so its name stays.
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
        let file = self.displayed_item.map(|i| self.path_to_read(i));
        [parts.join(" · "), file.unwrap_or_default()]
    }

    /// Where an item is, for people. In an archive, that's the archive's path and the one inside it.
    fn path_to_read(&self, item: usize) -> String {
        let home = cfg!(unix).then(|| std::env::var_os("HOME")).flatten();
        let home = home.filter(|h| !h.is_empty());
        let short = |path: &std::path::Path| {
            let inside = home.as_ref().and_then(|h| path.strip_prefix(h).ok());
            let path = inside.map_or_else(|| path.into(), |p| std::path::Path::new("~").join(p));
            path.display().to_string()
        };
        let text = match (self.source.path(item), self.source.container()) {
            (Some(path), _) => short(path),
            (None, Some(archive)) => {
                let name = self.source.name(item);
                format!("{}{}{name}", short(archive), std::path::MAIN_SEPARATOR)
            }
            (None, None) => self.source.name(item).into(),
        };
        text.replace(char::is_control, " ")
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
        read(&mut core);
        assert_eq!(core.tick_module_notes(core.now), Some(core.now + STEP));
        let shown = core.module_notes().unwrap();
        let middle = &shown.rows[shown.rows.len() / 2];
        assert_eq!(middle.number, Some(16), "two seconds in");
        assert_eq!(core.module_levels().len(), 1);
        let lines = core.module_card_lines();
        let facts = "ProTracker MOD (M.K.), 4 channels · 0:08";
        let path = core.source.path(0).unwrap().display().to_string();
        assert!(path.ends_with("mod.city lights") && path.len() > 20);
        assert_eq!(lines, [facts, path.as_str()]);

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
        // It can't be played. A message says so, and nothing else changes.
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
        assert_eq!(core.module_notes_frame().unwrap(), frame);
    }

    /// The player of a five-minute song says where it is four times a second. A row lasts less than half
    /// of that.
    #[test]
    fn every_row_shows_up_however_seldom_the_player_speaks() {
        let (mut core, _on, _dir) = module_core();
        let start = core.now;
        let now = core.now;
        core.tick_parked(now, false);
        read(&mut core);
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

    /// Wait for its notes.
    fn read(core: &mut AppCore) {
        for _ in 0..500 {
            core.tick_module_notes(core.now);
            if core.audio_here().unwrap().notes.shown().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("they never came");
    }

    /// The owner, 2026-12-25: "I don't like how the tracker music first shows a card, then shows a different
    /// smaller card on a different part of the screen after it loads."
    #[test]
    fn the_layout_stands_from_the_first_moment() {
        let (mut core, _on, _dir) = module_core();
        let look = |core: &AppCore| {
            let shown = core.module_notes().unwrap();
            let what = (shown.layout, shown.channels.clone(), shown.rows.clone());
            let lines = core.module_card_lines();
            (what, core.module_notes_frame().unwrap(), lines, shown.key)
        };
        // Nothing has been opened for it: it may only be going by.
        assert_eq!(core.tick_module_notes(core.now), None);
        assert!(core.audio_here().is_none());
        let first = look(&core);
        let middle = &first.0 .2[first.0 .2.len() / 2];
        assert!(middle.number == Some(0) && middle.text.contains(" 01"));
        core.tick_module_notes(core.now);
        assert_eq!(look(&core).3, first.3, "drawn once");

        core.tick_parked(core.now, false);
        assert_eq!(look(&core), first);
        read(&mut core);
        let read = look(&core);
        assert!(read.0 == first.0 && read.1 == first.1 && read.2 == first.2);
        assert_ne!(read.3, first.3);
        // In another size it's another layout, at once.
        core.fit = Some(FitBox {
            max_width: 1000,
            max_height: 1100,
        });
        core.viewport.width = 1000;
        core.tick_module_notes(core.now);
        assert!(core.module_notes().is_none_or(|n| n.layout != first.0 .0));
        // It goes with the module.
        core.current = None;
        core.tick_module_notes(core.now);
        assert!(core.module_notes().is_none());
    }

    /// The owner's New Year's song had no card and no notes, only its waveform and the bar (2026-12-25).
    #[test]
    fn its_card_comes_whichever_way_it_got_on_screen() {
        let (mut core, _on, _dir) = module_core();
        let shows = |core: &mut AppCore| {
            core.tick_module_notes(core.now);
            core.song_card().is_some() && core.module_notes().is_some()
        };
        // Put on screen at once, as at launch or out of an archive.
        core.playlist = Playlist::new(1, 0);
        core.current = None;
        core.load_current_sync();
        assert!(shows(&mut core));
        core.current = None;
        core.initial_image();
        assert!(shows(&mut core));
        // The window has another size: the picture is on its way, and the card stays.
        core.epoch += 1;
        assert!(shows(&mut core));
        core.presented_epoch = Some(core.epoch);

        // However it lost it, the next picture that lands brings it back.
        core.current.as_mut().unwrap().song = None;
        core.meta_cache.get_mut(&0).unwrap().song = None;
        assert!(!shows(&mut core));
        let song = SongFile::new(core.source.as_ref(), 0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let picture = crate::track_picture::on_screen(song, "Module", None, &cancel);
        core.ring = blaze_core::ResidentRing::new(4); // room for it
        core.targets = vec![0];
        core.pending_uploads
            .push(crate::decode_pool::Outcome::synthetic(
                0,
                core.epoch,
                core.content_gen,
                blaze_core::RepKind::Fit,
                picture,
            ));
        core.drain_results();
        assert!(shows(&mut core));
        assert!(core.meta_cache[&0].song.is_some(), "and it stays");
    }

    /// Its card comes with them out of an archive, too. And notes that can't be read are given up.
    #[test]
    fn wherever_it_is() {
        use std::io::Write;
        let (mut core, _on, dir) = module_core();
        let path = dir.path().join("songs.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("greetings.mod", options).unwrap();
        zip.write_all(&blaze_modules::greetings()).unwrap();
        zip.finish().unwrap();
        let known = crate::scan::is_supported_archive_entry;
        let source = blaze_source::ZipSource::open(path, None, known).unwrap();
        let song = SongFile::new(&source, 0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let picture = crate::track_picture::on_screen(song, "Module", None, &cancel).unwrap();
        let opening = picture.song.as_ref().unwrap().opening.as_ref().unwrap();
        assert_eq!((opening.used.clone(), opening.rows.len()), (vec![0], 21));
        let folder = std::mem::replace(&mut core.source, Arc::new(source));
        let file = core.path_to_read(0);
        let inside = Path::new("songs.zip").join("greetings.mod");
        assert!(Path::new(&file).ends_with(inside), "{file}");
        #[cfg(unix)]
        if let Some(home) = std::env::var_os("HOME") {
            let song = Path::new(&home).join("mods/a.mod");
            core.source = Arc::new(blaze_source::FsSource::new(vec![song]));
            assert_eq!(core.path_to_read(0), "~/mods/a.mod");
        }
        core.source = folder;

        std::fs::write(dir.path().join("mod.city lights"), b"no module").unwrap();
        core.tick_parked(core.now, false);
        for _ in 0..500 {
            if core.tick_module_notes(core.now).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            core.tick_module_notes(core.now),
            None,
            "it doesn't wait for ever"
        );
        assert!(
            core.module_notes().is_some(),
            "what the card came with stays"
        );
    }

    /// The greetings, playing. A row takes 120 ms.
    struct Player {
        core: AppCore,
        _on: crate::audio::Forced,
        _dir: tempfile::TempDir,
        start: Instant,
    }

    impl Player {
        fn new() -> Player {
            let (mut core, _on, _dir) = module_core();
            let start = core.now;
            core.tick_parked(start, false);
            read(&mut core);
            core.toggle_play_pause();
            core.effects.clear(); // the player has heard of it
            let mut player = Player {
                core,
                _on,
                _dir,
                start,
            };
            player.says(AudioClockState::Paused, 0);
            player.says(AudioClockState::Playing, 0);
            player
        }

        fn says(&mut self, state: AudioClockState, at: u64) {
            let session_id = self.core.audio_bar().unwrap().session;
            self.core.video_audio_clock(AudioClockSample {
                session_id,
                state,
                position: Duration::from_millis(at),
                sampled_at_monotonic: Duration::ZERO,
                output_latency: None,
                speed: Some(1.0),
            });
        }

        /// The row that's shown, so many milliseconds after the start.
        fn row(&mut self, at: u64) -> usize {
            self.core.now = self.start + Duration::from_millis(at);
            self.core.tick_module_notes(self.core.now);
            let rows = &self.core.module_notes().unwrap().rows;
            rows[rows.len() / 2].number.unwrap()
        }
    }

    /// The owner, 2026-12-25: "The note scrolling takes half a second or so to stop when you hit pause".
    #[test]
    fn they_stop_with_the_music() {
        let mut p = Player::new();
        p.row(2000);
        p.says(AudioClockState::Playing, 2000);
        assert_eq!(p.row(2150), 17);
        p.core.toggle_play_pause();
        p.core.effects.clear();
        for at in [2160, 2190, 2300, 2500] {
            assert_eq!(p.row(at), 17, "{at}");
        }
        // The player got a little further, into the next row. That's no reason to move, now or later.
        p.says(AudioClockState::Paused, 2165);
        assert_eq!((p.row(2510), p.row(9000)), (17, 17));
        p.core.toggle_play_pause();
        p.core.effects.clear();
        assert_eq!(p.row(9010), 17, "nothing has been heard yet");
        p.says(AudioClockState::Playing, 2170);
        assert_eq!((p.row(9010), p.row(9130)), (18, 19));
        // A report from before the pause that comes after it.
        p.core.toggle_play_pause();
        p.core.effects.clear();
        p.says(AudioClockState::Playing, 2280);
        assert_eq!((p.row(9200), p.row(9500)), (19, 19));
    }

    /// A player says that it plays before anything is heard. So it's asked often until it has moved, and
    /// the notes wait for that.
    #[test]
    fn they_start_with_the_music() {
        let mut p = Player::new();
        let wakes = |p: &Player| p.core.audio_wake(p.core.now).unwrap() - p.core.now;
        let often = Duration::from_millis(20);
        let long = p.core.audio_play.as_mut().unwrap();
        long.session.set_duration(Some(Duration::from_secs(600)));
        assert_eq!((p.row(110), p.row(130)), (0, 0));
        assert_eq!(wakes(&p), often);
        p.says(AudioClockState::Playing, 5);
        assert_eq!((p.row(130), p.row(250)), (0, 1));
        assert_eq!(wakes(&p), Duration::from_millis(250));

        p.core.toggle_play_pause();
        p.says(AudioClockState::Paused, 125);
        assert_eq!(wakes(&p), Duration::from_secs(1), "it isn't going anywhere");
        p.core.toggle_play_pause();
        p.core.effects.clear();
        assert_eq!(wakes(&p), often);
        for at in [1000, 1020, 1200] {
            p.says(AudioClockState::Playing, 125);
            assert_eq!((p.row(at), wakes(&p)), (1, often), "{at}");
        }
        p.says(AudioClockState::Playing, 130);
        assert_eq!((p.row(1200), p.row(1320)), (1, 2));
    }

    #[test]
    fn they_go_along_with_a_jump() {
        let mut p = Player::new();
        p.row(500);
        p.says(AudioClockState::Playing, 500);
        assert_eq!(p.row(610), 5);
        p.core.audio_go_to(0, Duration::from_millis(3000));
        assert_eq!(
            (p.row(620), p.row(700)),
            (25, 25),
            "right there, and waiting"
        );
        // It has been told, but this is still from before.
        p.core.effects.clear();
        p.says(AudioClockState::Playing, 720);
        assert_eq!((p.row(720), p.row(800)), (25, 25));
        p.says(AudioClockState::Playing, 3000);
        p.says(AudioClockState::Playing, 3005);
        assert_eq!((p.row(800), p.row(930)), (25, 26));
        // Waiting for the file, it stays where the music stopped.
        p.says(AudioClockState::Buffering, 3130);
        assert_eq!((p.row(940), p.row(1300)), (26, 26));
    }
}
