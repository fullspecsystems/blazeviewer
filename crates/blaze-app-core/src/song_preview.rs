//! **A song for a look, outside the app** (task #303): what Quick Look shows and plays for the kinds that
//! macOS doesn't know. It's made of the app's own parts: the card, the cover, the waveform and, for a
//! tracker module, its notes.
//!
//! Nothing is written. As in the app, a long song on another computer isn't read through for its waveform
//! before it's played.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use blaze_decode::{DecodedImage, FitBox, SongCard, SoundDecoder};
use blaze_source::{FsSource, ItemSource};

use crate::module_notes::{Beginning, Notes, Shown, CARD, GAP};
use crate::song_file::SongFile;
use crate::waveform::{Maker, Song};

/// It's the only one there is.
const SONG: Song = (0, 0);

pub struct SongPreview {
    source: Arc<dyn ItemSource>,
    pub card: SongCard,
    pub cover: Option<DecodedImage>,
    pub length: Option<Duration>,
    /// A module's own words: the author's message, and the names of its instruments and samples, where many
    /// have greetings.
    pub message: String,
    pub instruments: Vec<String>,
    pub samples: Vec<String>,
    maker: Maker,
    waveform_due: bool,
    beginning: Beginning,
    notes: Option<Notes>,
}

impl SongPreview {
    /// Read what's needed to show it. `None` if it can't be read or isn't a song.
    pub fn open(path: &Path, cover: FitBox, cancel: &AtomicBool) -> Option<SongPreview> {
        let source: Arc<dyn ItemSource> = Arc::new(FsSource::new(vec![PathBuf::from(path)]));
        let song = SongFile::new(source.as_ref(), 0);
        let container = crate::audio::container_of(song.name())?;
        let (cover, card, facts) =
            crate::track_picture::for_a_look(song, container.name(), cover, cancel)?;
        let module = facts.module.as_deref();
        let notes = song.is_module().then(|| {
            let source = source.clone();
            Notes::open(move || {
                let input = SongFile::new(source.as_ref(), 0).input().ok()?;
                Some(input.whole(blaze_modules::LARGEST as u64).ok()?.to_vec())
            })
        });
        Some(SongPreview {
            card,
            cover,
            length: facts.duration,
            message: module.map_or_else(String::new, |m| m.message.clone()),
            instruments: module.map_or_else(Vec::new, |m| m.instruments.clone()),
            samples: module.map_or_else(Vec::new, |m| m.samples.clone()),
            source,
            maker: Maker::default(),
            waveform_due: true,
            beginning: Beginning::default(),
            notes,
        })
    }

    /// What plays it, for another thread. In stereo at most.
    pub fn sound(&self) -> Option<SoundDecoder> {
        let input = SongFile::new(self.source.as_ref(), 0).input().ok()?;
        SoundDecoder::open_audio(&input, 2).ok()
    }

    /// Go on with the waveform. Ask some 20 times a second while [`is_working`](Self::is_working). Whether
    /// there's more of it to draw.
    pub fn read_on(&mut self, played: bool) -> bool {
        if std::mem::take(&mut self.waveform_due) {
            self.maker.begin(SONG, self.source.clone(), 0, false);
        }
        if played {
            self.maker.played(SONG);
        }
        let news = self.maker.collect();
        let counted = self.maker.wave(SONG).and_then(|w| w.length);
        self.length = counted.or(self.length);
        news
    }

    /// Whether more of the waveform comes by itself.
    pub fn is_working(&self) -> bool {
        self.waveform_due || self.maker.is_working()
    }

    /// See [`heights`](crate::waveform::heights): one for each of `count` columns.
    pub fn waveform(&self, count: usize) -> Vec<[f32; 2]> {
        let wave = self.maker.wave(SONG);
        wave.map_or_else(Vec::new, |w| {
            crate::waveform::heights(&w.form.bars(count, w.total))
        })
    }

    /// What [`notes`](Self::notes) found last.
    pub fn shown(&self) -> Option<&Shown> {
        let read = self.notes.as_ref()?.shown();
        let shown = read.or_else(|| self.beginning.shown());
        shown.filter(|shown| shown.layout.card)
    }

    /// The rows around the one that's heard `at` a time, in `width` and `height` points, and how loud each
    /// channel is. `None` for a song without notes, or without room for them.
    pub fn notes(&mut self, at: Duration, width: f32, height: f32) -> Option<(&Shown, &[f32])> {
        // The card is somewhere else here. A layout without it would take its room as well.
        let height = height + CARD + GAP;
        let opening = self.card.opening.clone().map(|o| (o, (width, height)));
        self.beginning.show(opening, false);
        let notes = self.notes.as_mut()?;
        notes.follow(at, width, height);
        let levels = self.notes.as_ref()?.levels();
        Some((self.shown()?, levels))
    }

    /// Wait until its notes have been read, but not for long.
    #[cfg(test)]
    fn wait_for_notes(&mut self) {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < until {
            self.notes(Duration::ZERO, 700.0, 300.0);
            if self.notes.as_ref().unwrap().shown().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("they never came");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const COVER: FitBox = FitBox {
        max_width: 400,
        max_height: 400,
    };

    fn open(path: &Path) -> Option<SongPreview> {
        SongPreview::open(path, COVER, &AtomicBool::new(false))
    }

    fn drawn(song: &mut SongPreview) {
        let until = Instant::now() + Duration::from_secs(5);
        while song.is_working() && Instant::now() < until {
            song.read_on(false);
            std::thread::sleep(Duration::from_millis(2));
        }
        song.read_on(false);
    }

    #[test]
    fn a_module_with_everything() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("greetings.mod");
        std::fs::write(&path, blaze_modules::greetings()).unwrap();
        let mut song = open(&path).unwrap();
        assert_eq!(song.card.format, "MOD");
        assert!(song.cover.is_none() && song.length.unwrap() > Duration::from_secs(7));
        assert!(song.samples.iter().filter(|s| !s.is_empty()).count() > 1);
        // Its first notes are there at once, and stay where they are.
        let (first, levels) = song.notes(Duration::ZERO, 700.0, 300.0).unwrap();
        assert!(first.layout.rows * 21 + 28 <= 300, "{:?}", first.layout);
        assert!(
            levels.len() <= 1,
            "a quick thread has read all of it by now"
        );
        let first = (first.layout, first.rows.clone());
        song.wait_for_notes();
        let (read, levels) = song.notes(Duration::ZERO, 700.0, 300.0).unwrap();
        assert_eq!((read.layout, read.rows.clone()), first);
        assert_eq!(levels.len(), 1);
        let (later, _) = song
            .notes(Duration::from_millis(1930), 700.0, 300.0)
            .unwrap();
        assert_eq!(later.rows[later.rows.len() / 2].number, Some(16));
        assert!(song.notes(Duration::ZERO, 700.0, 60.0).is_none(), "no room");

        drawn(&mut song);
        let wave = song.waveform(300);
        assert!(wave.len() == 300 && wave.iter().all(|c| c[0] >= 0.0));
        let mut sound = song.sound().unwrap();
        assert!(sound.channels() == 2 && !sound.read(512).unwrap().is_empty());
        // Nothing was left beside it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_song_with_a_cover_has_a_card_as_well() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.wav");
        crate::waveform::tests::wav(&path, 80_000, |i| (i / 100 % 2) as f32 * 0.5);
        let cover = image::RgbImage::from_pixel(900, 900, image::Rgb([200, 30, 30]));
        cover.save(dir.path().join("cover.png")).unwrap();
        let mut song = open(&path).unwrap();
        let cover = song.cover.as_ref().unwrap();
        assert_eq!((cover.width, cover.height), (400, 400));
        assert_eq!(
            (song.card.title.as_str(), song.card.format.as_str()),
            ("song", "WAV")
        );
        assert_eq!(song.length, Some(Duration::from_secs(10)));
        assert!(song.notes(Duration::ZERO, 700.0, 300.0).is_none());
        drawn(&mut song);
        assert_eq!(song.waveform(100).len(), 100);
    }

    #[test]
    fn what_isnt_a_song() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"nothing to hear").unwrap();
            path
        };
        assert!(open(&file("notes.txt")).is_none());
        assert!(open(&file("broken.mod")).is_none());
        assert!(open(&file("broken.ape")).is_none());
        assert!(open(&dir.path().join("gone.ogg")).is_none());
    }
}
