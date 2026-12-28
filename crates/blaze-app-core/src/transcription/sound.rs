//! **The sound of an item, for an engine** (task #305): a decoder of its own beside the one that plays,
//! read in pieces, mixed to mono and brought to [`RATE`]. Films, discs and songs alike, on every host
//! that has FFmpeg (`ffprobe`). Rowan wrote it for the Mac first (`apple_speech.rs`); it lives here so
//! Windows, Linux and the Mac share one.
//!
//! Read-only and in RAM, like playback: nothing is written, and dropping it closes the file.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use blaze_source::ItemSource;

use super::{SoundSource, RATE};
use crate::video::{item_kind, LibraryItemKind, VideoInput};
use blaze_decode::SoundDecoder;

/// The sound of `item`: a song's own decoder, or a film's (or disc's) audio track: `track`, or the default. `playing` is
/// what a film in an archive plays from: gigabytes that are in memory already.
pub fn open(
    source: &dyn ItemSource,
    item: usize,
    playing: Option<VideoInput>,
    track: Option<usize>,
) -> Result<Box<dyn SoundSource>, String> {
    let song = matches!(item_kind(source, item), LibraryItemKind::Audio(_));
    // A song's title and artist, from its tags: the file's name would only mislead.
    let names = song
        .then(|| {
            let file = crate::song_file::SongFile::new(source, item);
            let mut file = file.open(crate::metered::Budget::DETAILS, None).ok()?;
            let tags = blaze_tags::tags(file.as_mut());
            let field = |f| tags.joined(f);
            super::names(
                field(blaze_tags::Field::Title).as_deref(),
                field(blaze_tags::Field::Artist).as_deref(),
            )
        })
        .flatten();
    let mut decoder = if song {
        let input = crate::song_file::SongFile::new(source, item).input();
        let input = input.map_err(|e| e.to_string())?;
        SoundDecoder::open_audio(&input, 2).map_err(|e| e.to_string())?
    } else {
        let disc = source.feature(item).is_some_and(|f| f.dvd.is_some());
        let input = match playing {
            Some(input) => input,
            None if source.media_path(item).is_some() || disc => {
                crate::frame_capture::video_input(source, item).map_err(|e| e.to_string())?
            }
            None if source.remote() => {
                return Err("Videos in Apple Photos can't be transcribed yet".into())
            }
            // It would be unpacked a second time.
            None => return Err("This video isn't playing".into()),
        };
        SoundDecoder::open_movie(&input, 2, track, false)?
    };
    Ok(Box::new(Sound {
        length: decoder.length(),
        decoder,
        names,
    }))
}

struct Sound {
    decoder: SoundDecoder,
    length: Option<Duration>,
    names: Option<String>,
}

impl SoundSource for Sound {
    fn length(&self) -> Option<Duration> {
        self.length
    }

    fn names(&self) -> Option<String> {
        self.names.clone()
    }

    fn read(
        &mut self,
        from: Duration,
        length: Duration,
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        // A film's or a song's decoder only knows where it is once it has read on, but says where it will be.
        let mut at = self.decoder.position();
        if at.abs_diff(from) > Duration::from_millis(1) {
            at = self.decoder.seek(from).map_err(|e| e.to_string())?;
        }
        // It may have landed a little earlier.
        let rate = f64::from(self.decoder.rate());
        let channels = usize::from(self.decoder.channels().max(1));
        let early = from.saturating_sub(at);
        let mut skip = (early.as_secs_f64() * rate).round() as usize;
        let wanted = (length.as_secs_f64() * rate).round() as usize;
        let mut mono: Vec<f32> = Vec::with_capacity(wanted);
        while mono.len() < wanted && !cancel.load(Ordering::Relaxed) {
            let left = wanted - mono.len() + skip;
            let read = self
                .decoder
                .read(left.min(1 << 14))
                .map_err(|e| e.to_string())?;
            if read.is_empty() {
                break;
            }
            let frames = read.chunks_exact(channels);
            let count = frames.len();
            let mix = frames.map(|f| f.iter().sum::<f32>() / channels as f32);
            mono.extend(mix.skip(skip.min(count)));
            skip = skip.saturating_sub(count);
        }
        Ok(resampled(&mono, rate))
    }
}

/// To the engine's rate. What's above half of that is taken out first, or it would come back as other
/// tones: a windowed sinc a little below the limit.
pub fn resampled(sound: &[f32], rate: f64) -> Vec<f32> {
    let step = rate / f64::from(RATE);
    if (step - 1.0).abs() < 1e-9 {
        return sound.to_vec();
    }
    // Between two samples there are only so many places where one of the new ones can be: 160 for 44.1 kHz. What each
    // of them takes from the samples around it is worked out once.
    let whole = rate.round() as u32;
    let places = RATE / gcd(whole, RATE);
    let reach = (HALF as f64 * step.max(1.0)) as usize;
    let tables: Vec<Vec<f32>> = (0..places)
        .map(|p| shares(f64::from(p) / f64::from(places), step.max(1.0), reach))
        .collect();
    let count = (sound.len() as f64 / step) as usize;
    let mut out = Vec::with_capacity(count);
    let (jump, by) = (u64::from(whole / gcd(whole, RATE)), u64::from(places));
    for i in 0..count as u64 {
        let at = i * jump;
        let (first, table) = ((at / by) as usize, &tables[(at % by) as usize]);
        // From `reach` before it to one more after it.
        let last = first + reach + 2;
        if first >= reach && last <= sound.len() {
            let near = &sound[first - reach..last];
            out.push(near.iter().zip(table).map(|(s, t)| s * t).sum());
        } else {
            // At the beginning and the end some are missing.
            let there = |k: usize| (first + k).checked_sub(reach).and_then(|k| sound.get(k));
            let near = table.iter().enumerate();
            let near = near.filter_map(|(k, t)| Some((there(k)?, t)));
            let (sum, weights) = near.fold((0.0, 0.0), |(s, w), (x, t)| (s + x * t, w + t));
            out.push(if weights == 0.0 { 0.0 } else { sum / weights });
        }
    }
    out
}

/// How far it looks to each side, in samples of the lower rate.
const HALF: i64 = 16;

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// What a new sample at `at`, between two old ones, takes from those around it. Together they're 1.
fn shares(at: f64, width: f64, reach: usize) -> Vec<f32> {
    let share = |k: usize| {
        let x = (k as f64 - reach as f64 - at) / width;
        let y = x / (HALF + 1) as f64;
        if y.abs() >= 1.0 {
            return 0.0;
        }
        let x = std::f64::consts::PI * x * 0.94;
        let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
        sinc * (0.5 + 0.5 * (std::f64::consts::PI * y).cos())
    };
    let all: Vec<f64> = (0..2 * reach + 2).map(share).collect();
    let sum: f64 = all.iter().sum();
    all.iter().map(|s| (s / sum) as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: f64, seconds: f64) -> Vec<f32> {
        (0..(rate * seconds) as usize)
            .map(|i| (2.0 * std::f64::consts::PI * hz * i as f64 / rate).sin() as f32 * 0.5)
            .collect()
    }

    fn loudness(s: &[f32]) -> f32 {
        let middle = &s[s.len() / 4..s.len() * 3 / 4];
        (middle.iter().map(|x| x * x).sum::<f32>() / middle.len() as f32).sqrt()
    }

    #[test]
    fn speech_frequencies_come_through_and_what_cant_be_kept_is_taken_out() {
        let speech = resampled(&tone(1000.0, 48_000.0, 1.0), 48_000.0);
        assert_eq!(speech.len(), 16_000);
        assert!(
            (loudness(&speech) - 0.354).abs() < 0.02,
            "{}",
            loudness(&speech)
        );
        let high = resampled(&tone(12_000.0, 48_000.0, 1.0), 48_000.0);
        assert!(
            loudness(&high) < 0.01,
            "a 12 kHz tone would fold back to 4 kHz: {}",
            loudness(&high)
        );
        assert_eq!(resampled(&[0.1, 0.2], 16_000.0), vec![0.1, 0.2]);
    }

    /// A decoder only knows where it is once it has read something after a jump.
    #[cfg(feature = "ffprobe")]
    #[test]
    fn after_a_jump_its_the_sound_from_there() {
        let _on = crate::audio::force(true);
        // Ten seconds each of three tones.
        let rate = 8_000_u32;
        let sound = [300.0, 900.0, 2_700.0].map(|hz| tone(hz, f64::from(rate), 10.0));
        let samples = sound.iter().flatten().map(|s| (s * 30_000.0) as i16);
        let samples: Vec<u8> = samples.flat_map(i16::to_le_bytes).collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tones.wav");
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav[4..8].copy_from_slice(&(36 + samples.len() as u32).to_le_bytes());
        wav.extend([rate, rate * 2].map(u32::to_le_bytes).concat());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        std::fs::write(&path, wav).unwrap();
        let source = blaze_source::FsSource::new(vec![path]);
        let go = AtomicBool::new(false);
        let second = Duration::from_secs(1);
        let mut sound = open(&source, 0, None, None).unwrap();
        // On from the beginning, forward, on from there, back, and forward again.
        for (from, hz) in [
            (0, 300),
            (12, 900),
            (13, 900),
            (4, 300),
            (25, 2_700),
            (15, 900),
        ] {
            let heard = sound.read(second * from, second, &go).unwrap();
            assert_eq!(heard.len(), RATE as usize, "at {from} s");
            let up = heard
                .windows(2)
                .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
                .count();
            assert!(
                up.abs_diff(hz) < 10,
                "at {from} s it's {up} Hz and not {hz}"
            );
        }
    }
}
