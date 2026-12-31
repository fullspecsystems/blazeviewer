//! **A song's waveform on screen** — the `AppCore` half of [`crate::waveform`] (task #179).

use super::*;
use crate::settings::SoundPicture;
use crate::spectrogram::Picture;
use crate::waveform::{place, STEP};

/// How long a song is on screen before it's read for its waveform.
const SETTLED: Duration = Duration::from_millis(120);

/// How far above and below it a click still counts, in points: as far as the line for the place reaches.
pub(super) const REACH: f32 = 8.0;
/// The height of the title of what's playing, below it, and the space between them.
const TITLE: f32 = 18.0;
const TITLE_GAP: f32 = 6.0;
/// How far the bar with the buttons reaches up from the window's bottom, and a little space.
pub(super) const BAR: f32 = 108.0;

/// Where a shell draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveformFrame {
    /// In points: the size, and how far its bottom is above the window's. It's in the middle.
    pub width: f32,
    pub height: f32,
    pub bottom: f32,
    /// The same for the title of what's playing, if it has one ([`AppCore::playing_title`]).
    pub title_bottom: f32,
    /// The cover reaches under it, so it needs a panel to be seen.
    pub over_cover: bool,
    /// It's drawn in the [`waveform_colors`](AppCore::waveform_colors).
    pub colored: bool,
}

impl AppCore {
    /// Read the song on screen once the deck is still, and stop when it's gone.
    pub(crate) fn tick_waveform(&mut self, now: Instant, blazing: bool) -> Option<Instant> {
        let wanted = self.settings.sound_picture;
        let here = self.displayed_item;
        let here = here.filter(|&i| wanted != SoundPicture::None && self.item_is_audio(i));
        if here.is_none() && !self.waveform.is_working() && self.waveform_drawn.is_none() {
            self.forget_waveform_zoom(None);
            return None;
        }
        let song = here.map(|i| (self.content_gen, i));
        let spectrogram = wanted.needs_frequencies();
        self.waveform.leave(song, spectrogram);
        // A zoom or another window size moves it.
        let news = self.waveform.collect();
        let news = self.correct_song_length() | news;
        let (zoomed, zoom_wake) = self.tick_waveform_zoom(now);
        let news = zoomed | news;
        let frame = self.waveform_frame();
        if news || frame != self.waveform_drawn {
            self.waveform_drawn = frame;
            self.emit_panels_changed();
        }
        if let (Some(item), Some(song)) = (here, song) {
            if self.audio_here().is_some_and(|a| !a.parked) {
                self.waveform.played(song);
            }
            let still = !blazing && self.held_nav().is_none() && self.target_caught_up();
            if still && !self.waveform.is_done(song, spectrogram) {
                let since = self.last_present.unwrap_or(now) + SETTLED;
                if now < since {
                    return Some(zoom_wake.map_or(since, |z| z.min(since)));
                }
                self.waveform
                    .begin(song, self.source.clone(), item, spectrogram);
            }
        }
        let working = self.waveform.is_working().then(|| now + STEP);
        [working, zoom_wake].into_iter().flatten().min()
    }

    /// How long the song on screen is, counted. `None` until all of it has been read.
    pub(super) fn counted_length(&self) -> Option<Duration> {
        let wave = self
            .waveform
            .wave((self.content_gen, self.displayed_item?))?;
        wave.length
    }

    /// Some files don't say how long they are, and FFmpeg's guess can be off by a quarter.
    fn correct_song_length(&mut self) -> bool {
        let Some((length, item)) = self.counted_length().zip(self.displayed_item) else {
            return false;
        };
        let corrected = self.exif_cache.change(item, |d| {
            d.track.as_mut().is_some_and(|t| t.correct(length))
        });
        let corrected = corrected == Some(true);
        let playing = self.audio_bar().map(|a| (a.session.0, a.length));
        if let Some((session, said)) = playing {
            self.audio_track_duration(session, said.or(Some(length)));
        }
        if corrected {
            self.draw();
        }
        corrected
    }

    /// Where the waveform goes, when there is one.
    pub fn waveform_frame(&self) -> Option<WaveformFrame> {
        let karaoke = self.displayed_item.is_some_and(|i| self.is_karaoke(i));
        if self.settings.sound_picture == SoundPicture::None || karaoke {
            return None;
        }
        self.waveform
            .wave((self.content_gen, self.displayed_item?))?;
        let scale = self.viewport.scale_factor.max(0.1);
        let (iw, ih, sw, sh) = self.screen_and_image()?;
        let h = sh as f32 / scale;
        let tall = self.waveform_is_tall();
        let [_, y, width, mut height] = place(sw as f32 / scale, h, tall)?;
        let cover = self.view.placement(iw, ih, sw, sh);
        // The title keeps its row below the times of a zoomed waveform and above the bar, also in a small window: the
        // waveform gives up height for it, and its top stays where it is.
        let below = REACH + TITLE_GAP + TITLE;
        let short = BAR + below - (h - y - height);
        if short > 0.0 {
            height -= short;
            if height < 16.0 {
                return None; // as `place` does
            }
        }
        let bottom = h - y - height;
        Some(WaveformFrame {
            width,
            height,
            bottom,
            title_bottom: (bottom - below).max(BAR),
            over_cover: self.song_card().is_none() && (cover.y + cover.h) / scale > y - 1.0,
            colored: self.settings.sound_picture == SoundPicture::ColoredWaveform,
        })
    }

    pub(super) fn waveform_is_tall(&self) -> bool {
        self.settings.sound_picture == SoundPicture::Spectrogram
    }

    /// How far along the waveform the pointer is, from 0 to 1. `None` if it isn't on it. While it's
    /// held, it may be anywhere.
    fn waveform_under_pointer(&self) -> Option<f32> {
        let held = self.waveform_is_held();
        let (along, on) = self.waveform_pointer()?;
        (on || held).then_some(along.clamp(0.0, 1.0))
    }

    /// Whether the pointer is dragging along the waveform.
    pub fn waveform_is_held(&self) -> bool {
        self.waveform_grabbed().is_some()
            || self.audio_play.as_ref().is_some_and(|a| a.holds_waveform)
    }

    /// What a click would do: go somewhere in the song, or grab it, once it's zoomed in.
    pub(super) fn waveform_cursor(&self) -> Option<contract::CursorKind> {
        use contract::CursorKind;
        if self.dragging || self.waveform_under_pointer().is_none() {
            return None;
        }
        Some(match (self.waveform_is_zoomed(), self.waveform_grabbed()) {
            (_, Some(true)) => CursorKind::Grabbing,
            (true, _) => CursorKind::Grab,
            _ => CursorKind::Pointer,
        })
    }

    /// A press on the waveform goes to that place, and starts the song there if it isn't playing yet. Zoomed in, it may be
    /// the beginning of a drag, so that waits until the button is up.
    pub(super) fn waveform_press(&mut self) -> bool {
        if self.waveform_grab() {
            return true;
        }
        let shown = self.waveform_pressed_on_the_way_out();
        let Some((at, item)) = self.waveform_under_pointer().zip(self.displayed_item) else {
            return false;
        };
        if self.audio_bar().is_none() || self.is_parked() {
            let wave = self.waveform.wave((self.content_gen, item));
            let read = |w: &crate::waveform::Wave| w.total as f64 / f64::from(w.rate.max(1));
            let read = wave.map(|w| Duration::from_secs_f64(read(w)));
            let length = self.song_length().or(read).unwrap_or_default();
            self.audio_go_to(item, shown.unwrap_or(length.mul_f32(at)));
        } else if let Some(shown) = shown {
            self.audio_go_to(item, shown);
        } else {
            self.audio_seek_fraction(at, false);
        }
        if let Some(a) = self.audio_play.as_mut() {
            a.holds_waveform = true;
        }
        true
    }

    /// The pointer moved. Whether that moved the place in the song.
    pub(super) fn waveform_drag(&mut self) -> bool {
        if self.waveform_pull() {
            return true;
        }
        let held = self.waveform_is_held();
        let at = self.waveform_under_pointer().filter(|_| held);
        at.is_some_and(|at| self.audio_seek_fraction(at, true))
    }

    /// The button came up. Whether it had been holding the waveform.
    pub(super) fn waveform_release(&mut self) -> bool {
        if self.waveform_drop() {
            return true;
        }
        let held = self.audio_play.as_mut();
        let held = held.is_some_and(|a| std::mem::take(&mut a.holds_waveform));
        if held {
            self.audio_drop_knob();
        }
        held
    }

    /// The card in place of a cover, for a song that has none. While it moves by, too: it came with
    /// what stands in for the picture. In a window of another size it stays while that's made again, which
    /// can take a while from a share.
    pub fn song_card(&self) -> Option<&blaze_decode::SongCard> {
        // A chapter's picture takes its place.
        let picture = self.chapter_art.is_up(self.displayed_item?);
        self.current.as_ref()?.song.as_deref().filter(|_| !picture)
    }

    /// Another choice of what's drawn for a song's sound: the cover on screen moves at once.
    pub(super) fn sound_picture_changed(&mut self) {
        if self.displayed_item.is_some_and(|i| self.item_is_audio(i)) {
            self.view.room = self.displayed_item.and_then(|i| self.room_for(i));
            self.push_view();
        }
    }

    /// Where the card may go, in points: the height, and how far it is above the window's bottom.
    pub fn song_card_room(&self) -> (f32, f32) {
        let room = self.song_room();
        let scale = self.viewport.scale_factor.max(0.1);
        let height = self.fit.map_or(0, |f| {
            self.content_insets.content(f.max_width, f.max_height).1
        });
        let height = height as f32 / scale;
        let bottom = 0.5 + room.lift - room.height / 2.0;
        (height * room.height, height * bottom)
    }

    /// The spectrogram that goes there instead of bars, if that's what's wanted: a number that's
    /// another one whenever the picture is, and how to draw it. Making it takes a moment.
    pub fn spectrogram(&self) -> Option<(u64, impl FnOnce() -> Picture + '_)> {
        let wanted = self.settings.sound_picture == SoundPicture::Spectrogram;
        let song = (self.content_gen, self.displayed_item.filter(|_| wanted)?);
        let wave = self.waveform.wave(song)?;
        let spectrogram = wave.spectrogram.as_ref()?;
        // Songs one after the other don't always bring news.
        let key = self.waveform.news() << 24 | song.1 as u64 & 0xFF_FFFF;
        Some((key, move || spectrogram.picture(wave.total)))
    }

    /// The colors of the strip from left to right, evenly spread, for the colored waveform. None if it isn't wanted.
    pub fn waveform_colors(&self, dark: bool) -> Vec<[u8; 3]> {
        if self.settings.sound_picture != SoundPicture::ColoredWaveform {
            return Vec::new();
        }
        let heights = self.waveform_strip().heights.iter();
        heights
            .map(|h| crate::spectrogram::height_color(*h, dark))
            .collect()
    }

    pub(super) fn waveform_pixels(&self) -> Option<usize> {
        let width = self.waveform_frame()?.width;
        Some((width * self.viewport.scale_factor.max(0.1)).round() as usize)
    }
}

#[cfg(all(test, feature = "ffprobe"))]
pub(super) mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    /// Ten seconds of sound, on screen.
    fn song() -> (crate::audio::Forced, tempfile::TempDir, AppCore) {
        long_song(10)
    }

    pub(in crate::app_core_impl) fn long_song(
        seconds: u32,
    ) -> (crate::audio::Forced, tempfile::TempDir, AppCore) {
        let on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("song.wav");
        crate::waveform::tests::wav(&song, seconds * 8000, |i| (i / 100 % 2) as f32 * 0.5);
        let mut core = test_core();
        let photo = dir.path().join("photo.jpg");
        core.source = Arc::new(blaze_source::FsSource::new(vec![song, photo]));
        core.fit = Some(FitBox {
            max_width: 2560,
            max_height: 1640,
        });
        core.viewport.scale_factor = 2.0;
        core.content_insets.top = 100;
        core.nav_tip.image = Some((1024, 1024));
        core.target_item = Some(0);
        core.mark_resolved(0);
        core.displayed_item = Some(0);
        core.view_for(0);
        core.last_present = Some(core.now);
        (on, dir, core)
    }

    /// In a small window the title was kept above the bar by moving it up, into the row where a zoomed waveform shows its
    /// times: "3:50" printed over "3 of 6" (Windows, 900 × 585 at 175%, 0.11.1 review). The waveform gives up some height
    /// instead.
    #[test]
    fn in_a_small_window_the_title_keeps_its_row_below_the_times() {
        let (_on, _dir, mut core) = song();
        let now = core.now;
        read(&mut core, now + SETTLED, false);
        core.viewport.scale_factor = 1.75;
        let mut seen = 0;
        for tall in (380..=1100).step_by(15) {
            let inset = 160;
            core.fit = Some(FitBox {
                max_width: (900.0 * 1.75) as u32,
                max_height: (tall as f32 * 1.75) as u32 + inset,
            });
            core.content_insets.top = inset;
            let Some(frame) = core.waveform_frame() else {
                continue;
            };
            seen += 1;
            let room = frame.bottom - frame.title_bottom;
            assert!(room >= REACH + TITLE_GAP + TITLE, "{tall}: {frame:?}");
            assert!(
                frame.title_bottom >= BAR && frame.height >= 16.0,
                "{tall}: {frame:?}"
            );
        }
        assert!(seen > 20, "{seen}");
    }

    /// Someone who wants none has none, and the song isn't read for it.
    #[test]
    fn none_is_none() {
        let (_on, _dir, mut core) = song();
        core.settings.sound_picture = SoundPicture::None;
        for _ in 0..20 {
            let now = core.now + SETTLED * 2;
            assert_eq!(core.tick_waveform(now, false), None);
        }
        assert!(!core.waveform.is_working() && core.waveform_frame().is_none());
        // Chosen while there was one, it goes.
        core.settings.sound_picture = SoundPicture::Waveform;
        let now = core.now + SETTLED;
        read(&mut core, now, false);
        assert!(core.waveform_frame().is_some());
        let (height, bottom) = core.song_card_room();
        let mut settings = core.settings.clone();
        settings.sound_picture = SoundPicture::None;
        core.effects.clear();
        core.apply_settings(settings);
        core.tick_waveform(now, false);
        // The cover, or the card, comes down into the middle and keeps its size.
        assert_eq!(core.view.room, Some(blaze_render::Room::SONG_ALONE));
        let alone = core.song_card_room();
        assert!(
            alone.0 == height && alone.1 < bottom - 20.0,
            "{alone:?} {bottom}"
        );
        let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(core.waveform_frame().is_none() && core.effects.iter().any(told));
    }

    /// Wait until it has been read.
    pub(in crate::app_core_impl) fn read(core: &mut AppCore, now: Instant, spectrogram: bool) {
        for _ in 0..500 {
            core.tick_waveform(now, false);
            if core.waveform.is_done((core.content_gen, 0), spectrogram) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        core.tick_waveform(now, false);
    }

    /// It comes by itself once a song is on screen, and goes with it.
    #[test]
    fn a_song_gets_its_waveform() {
        let (_on, _dir, mut core) = song();
        let now = core.now;
        assert_eq!(core.tick_waveform(now, false), Some(now + SETTLED));
        assert!(!core.waveform.is_working(), "not while it's going by");
        assert_eq!(core.tick_waveform(now + SETTLED, true), None, "blazing");
        read(&mut core, now + SETTLED, false);
        let (frame, bars) = (
            core.waveform_frame().unwrap(),
            core.waveform_strip().columns.clone(),
        );
        let key = core.waveform_strip().key;
        assert_eq!((bars.len(), frame.width, frame.height), (1280, 640.0, 64.0));
        // It's on and off, faster than a pixel most of the time.
        let high = bars.iter().filter(|b| b[0] > 0.99 && b[1] > 0.6).count();
        assert!(high > 1200 && key > 0, "{high}");
        let low = (frame.bottom - 202.0).abs() < 1.5;
        assert!(low && !frame.over_cover, "{frame:?}");
        // A title fits between it and the bar.
        let title = frame.bottom - REACH - frame.title_bottom;
        assert!(title > TITLE && frame.title_bottom > 104.0, "{frame:?}");

        // The other one takes its place, once the song has been read for it.
        assert!(core.spectrogram().is_none());
        core.settings.sound_picture = SoundPicture::Spectrogram;
        read(&mut core, now + SETTLED, true);
        let (key, picture) = core.spectrogram().unwrap();
        let picture = picture();
        assert!(key > 0 && picture.width > 100, "{}", picture.width);
        assert!(core.waveform_frame().unwrap().height > 64.0);
        // Nor for the colors, which need the same.
        core.settings.sound_picture = SoundPicture::ColoredWaveform;
        core.tick_waveform(now + SETTLED, false);
        assert!(core.waveform_frame().unwrap().colored && core.spectrogram().is_none());
        assert_eq!(core.waveform_colors(true).len(), 256);
        assert_ne!(core.waveform_colors(true), core.waveform_colors(false));
        assert_eq!(core.waveform_strip().columns, bars);
        core.settings.sound_picture = SoundPicture::Waveform;
        assert!(core.spectrogram().is_none() && core.waveform_strip().columns == bars);
        assert!(core.waveform_colors(true).is_empty());
        core.tick_waveform(now + SETTLED, false);

        // The shell hears of every change, once.
        let told = |core: &mut AppCore| {
            core.effects.clear();
            core.tick_waveform(now + SETTLED, false);
            core.effects.len()
        };
        core.view.zoom = 2.0;
        assert!(core.waveform_frame().unwrap().over_cover);
        assert_eq!((told(&mut core), told(&mut core)), (1, 0));
        core.displayed_item = Some(1);
        assert_eq!(
            (core.waveform_frame(), core.waveform_strip().columns.len()),
            (None, 0)
        );
        assert_eq!((told(&mut core), told(&mut core)), (1, 0));
    }
    /// A song that doesn't say how long it is: the guess goes once all of it has been read.
    #[test]
    fn a_guessed_length_is_corrected() {
        let (_on, _dir, mut core) = song();
        let now = core.now + SETTLED;
        core.toggle_play_pause();
        let id = core.audio_bar().unwrap().session.0;
        let guess = Some(Duration::from_secs(7));
        core.audio_track_duration(id, guess);
        let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(crate::track_details::Track {
            facts: Some(blaze_decode::AudioFacts {
                duration: guess,
                estimated: true,
                ..Default::default()
            }),
            rows: vec![DetailRow::Pair {
                label: "Duration".into(),
                value: "about 0:07".into(),
            }],
            ..Default::default()
        });
        core.exif_cache.insert(0, details);
        assert_eq!(core.song_length(), guess);
        read(&mut core, now, false);
        let ten = Some(Duration::from_secs(10));
        assert_eq!(core.audio_bar().unwrap().length, ten);
        let track = core.exif_cache[&0].track.as_ref().unwrap();
        assert_eq!(
            crate::track_details::length(track.facts.as_ref().unwrap()).unwrap(),
            "0:10"
        );
        assert!(matches!(&track.rows[0], DetailRow::Pair { value, .. } if value == "0:10"));
        // The engine repeats what the file said, and rounding is no reason for another length.
        core.audio_track_duration(id, guess);
        assert_eq!(core.audio_bar().unwrap().length, ten);
        let close = Some(Duration::from_millis(10_020));
        core.audio_track_duration(id, close);
        assert_eq!(core.audio_bar().unwrap().length, close);
    }
    /// The bar and Details say the same, whether the file is off by a rest that fades out or by more.
    #[test]
    fn a_length_that_was_counted_agrees_everywhere() {
        for (said, right) in [(9_600, 9_600), (7_000, 10_000)] {
            let (_on, _dir, mut core) = song();
            let now = core.now + SETTLED;
            let said = Duration::from_millis(said);
            let mut details = crate::app_core::ItemDetails::ready(0, Vec::new());
            details.track = Some(crate::track_details::Track {
                facts: Some(blaze_decode::AudioFacts {
                    duration: Some(said),
                    ..Default::default()
                }),
                ..Default::default()
            });
            core.exif_cache.insert(0, details);
            core.toggle_play_pause();
            let id = core.audio_bar().unwrap().session.0;
            core.audio_track_duration(id, Some(said));
            read(&mut core, now, false);
            let right = Some(Duration::from_millis(right));
            let track = core.exif_cache[&0].track.as_ref().unwrap();
            let details = track.facts.as_ref().unwrap().duration;
            assert_eq!((core.audio_bar().unwrap().length, details), (right, right));
        }
    }

    /// A press goes there, a drag follows the pointer, and before the song plays it starts there.
    #[test]
    fn a_click_on_the_waveform_goes_there() {
        let (_on, _dir, mut core) = song();
        let now = core.now + SETTLED;
        read(&mut core, now, false);
        let frame = core.waveform_frame().unwrap();
        let (w, h) = (core.viewport.width as f32, core.viewport.height as f32);
        let to = |core: &mut AppCore, along: f32, up: f32| {
            let x = w / 2.0 + (along - 0.5) * frame.width * 2.0;
            let y = h - (frame.bottom + up) * 2.0;
            core.handle(contract::CoreEvent::PointerMoved { x, y });
        };
        let secs = |core: &AppCore| core.audio_bar().map(|b| b.position.as_secs_f32());
        // Beside it a press pans, as everywhere.
        to(&mut core, 0.5, frame.height + 30.0);
        assert_eq!(core.waveform_cursor(), None);
        core.set_dragging(true);
        assert!(core.dragging && core.audio_bar().is_none());
        core.set_dragging(false);

        to(&mut core, 0.25, 10.0);
        assert_eq!(core.waveform_cursor(), Some(contract::CursorKind::Pointer));
        core.set_dragging(true);
        assert!(!core.dragging);
        let start = core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::StartAudio { start, .. } => Some(start.as_secs_f32()),
            _ => None,
        });
        assert!((start.unwrap() - 2.5).abs() < 0.01, "{start:?}");
        core.set_dragging(false);

        let id = core.audio_bar().unwrap().session.0;
        core.audio_track_duration(id, Some(Duration::from_secs(10)));
        to(&mut core, 0.5, 10.0);
        assert!(
            (secs(&core).unwrap() - 2.5).abs() < 0.1,
            "only a press does that"
        );
        core.set_dragging(true);
        assert!((secs(&core).unwrap() - 5.0).abs() < 0.01);
        // It follows the pointer, wherever that is.
        to(&mut core, 0.8, 300.0);
        assert!((secs(&core).unwrap() - 8.0).abs() < 0.01);
        to(&mut core, 1.7, 0.0);
        core.set_dragging(false);
        assert!((secs(&core).unwrap() - 10.0).abs() < 0.01);
        to(&mut core, 0.1, 10.0);
        assert!((secs(&core).unwrap() - 10.0).abs() < 0.01, "it was let go");
    }
}
