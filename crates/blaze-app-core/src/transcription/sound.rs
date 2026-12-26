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

/// The sound of `item`: a song's own decoder, or a film's (or disc's) default audio track. `playing` is what a
/// film in an archive plays from: gigabytes that are in memory already.
pub fn open(
    source: &dyn ItemSource,
    item: usize,
    playing: Option<VideoInput>,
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
        SoundDecoder::open_movie(&input, 2, None, false)?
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
        if self.decoder.position().abs_diff(from) > Duration::from_millis(1) {
            self.decoder.seek(from).map_err(|e| e.to_string())?;
        }
        // It may have landed a little earlier.
        let rate = f64::from(self.decoder.rate());
        let channels = usize::from(self.decoder.channels().max(1));
        let early = from.saturating_sub(self.decoder.position());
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
    const HALF: i64 = 16;
    let width = step.max(1.0);
    let count = (sound.len() as f64 / step) as usize;
    let reach = (HALF as f64 * width) as i64;
    let one = |i: usize| {
        let at = i as f64 * step;
        let (mut sum, mut weights) = (0.0, 0.0);
        for k in at as i64 - reach..=at as i64 + reach + 1 {
            let Some(sample) = usize::try_from(k).ok().and_then(|k| sound.get(k)) else {
                continue;
            };
            let x = (k as f64 - at) / width;
            let y = x / (HALF + 1) as f64;
            if y.abs() >= 1.0 {
                continue;
            }
            let x = std::f64::consts::PI * x * 0.94;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
            let weight = sinc * (0.5 + 0.5 * (std::f64::consts::PI * y).cos());
            sum += f64::from(*sample) * weight;
            weights += weight;
        }
        if weights == 0.0 {
            0.0
        } else {
            (sum / weights) as f32
        }
    };
    (0..count).map(one).collect()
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
}
