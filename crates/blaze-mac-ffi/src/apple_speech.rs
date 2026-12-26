//! macOS's own speech engine as the core's [`SpeechEngine`] (task #305, macOS 26 and later). The engine is Swift's
//! alone, so `BlazeSpeechShim` in `mac/Sources/BlazeViewerMac/SpeechShim.swift` is called by name through the
//! Objective-C runtime, as in [`crate::on_device`], on the job's own thread, which waits for the answer. ⚠ The
//! class name and the selectors must match the Swift file.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use blaze_app_core::app_core_impl::transcription::Transcriber;
use blaze_app_core::frame_capture::video_input;
use blaze_app_core::song_file::SongFile;
use blaze_app_core::transcription::{EngineError, SoundSource, SpeechEngine, Word, RATE};
use blaze_app_core::video::{item_kind, LibraryItemKind};
use blaze_app_core::SoundDecoder;
use blaze_source::ItemSource;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyClass;
use objc2_foundation::{NSData, NSError, NSString};

const SHIM: &std::ffi::CStr = c"BlazeSpeechShim";
/// What the core calls it, and the list of models.
pub const APPLE: &str = "apple";

/// What this Mac offers.
pub struct MacSpeech;

fn shim() -> Option<&'static AnyClass> {
    AnyClass::get(SHIM)
}

impl Transcriber for MacSpeech {
    fn models(&self) -> Vec<String> {
        // Asked many times a second, and it's always the same. A virtual Mac hasn't got it, for one.
        static HERE: OnceLock<bool> = OnceLock::new();
        let here = *HERE.get_or_init(|| {
            // SAFETY: `+[BlazeSpeechShim isAvailable]` takes nothing and returns a BOOL.
            shim().is_some_and(|cls| unsafe { msg_send![cls, isAvailable] })
        });
        here.then(|| APPLE.to_string()).into_iter().collect()
    }

    fn engine(&self, _: &str) -> Result<Box<dyn SpeechEngine>, EngineError> {
        Ok(Box::new(AppleSpeech))
    }

    fn sound(
        &self,
        source: &Arc<dyn ItemSource>,
        item: usize,
    ) -> Result<Box<dyn SoundSource>, String> {
        let song = matches!(item_kind(source.as_ref(), item), LibraryItemKind::Audio(_));
        // The bytes would be unpacked, or downloaded from a library, a second time.
        if !song && source.media_path(item).is_none() {
            return Err("Only videos in folders can be transcribed so far.".into());
        }
        let decoder = if !song {
            let input = video_input(source.as_ref(), item).map_err(|e| e.to_string())?;
            SoundDecoder::open_movie(&input, 2, None, false)?
        } else {
            let input = SongFile::new(source.as_ref(), item).input();
            let input = input.map_err(|e| e.to_string())?;
            SoundDecoder::open_audio(&input, 2).map_err(|e| e.to_string())?
        };
        Ok(Box::new(Sound {
            length: decoder.facts().and_then(|f| f.duration),
            decoder,
        }))
    }
}

struct AppleSpeech;

fn data(sound: &[f32]) -> Retained<NSData> {
    let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_ne_bytes()).collect();
    NSData::with_bytes(&bytes)
}

impl SpeechEngine for AppleSpeech {
    fn model(&self) -> &str {
        APPLE
    }

    fn languages(&self) -> Vec<String> {
        let Some(cls) = shim() else {
            return Vec::new();
        };
        autoreleasepool(|_| {
            // SAFETY: `+[BlazeSpeechShim languages]` takes nothing and returns an NSString, one tag a line.
            let all: Retained<NSString> = unsafe { msg_send![cls, languages] };
            all.to_string().lines().map(str::to_string).collect()
        })
    }

    fn detect(&mut self, sound: &[f32]) -> Option<(String, f32)> {
        let cls = shim()?;
        autoreleasepool(|_| {
            let sound = data(sound);
            // SAFETY: `+[BlazeSpeechShim languageOf:]` takes NSData and returns an NSString: a tag, a tab and a
            // number, or nothing.
            let said: Retained<NSString> = unsafe { msg_send![cls, languageOf: &*sound] };
            let said = said.to_string();
            let (language, sure) = said.split_once('\t')?;
            Some((language.to_string(), sure.parse().ok()?))
        })
    }

    fn transcribe(
        &mut self,
        sound: &[f32],
        at: Duration,
        language: &str,
        _cancel: &AtomicBool, // 30 s take it less than a second
    ) -> Result<Vec<Word>, EngineError> {
        let gone = || EngineError::Unusable("Apple's speech engine isn't in this build.".into());
        let cls = shim().ok_or_else(gone)?;
        autoreleasepool(|_| {
            let sound = data(sound);
            let language = NSString::from_str(language);
            // SAFETY: `+ (NSString *)wordsIn:(NSData *)language:(NSString *)error:(NSError **)`: a line for each
            // word, or nil and an error.
            let said: Result<Retained<NSString>, Retained<NSError>> =
                unsafe { msg_send![cls, wordsIn: &*sound, language: &*language, error: _] };
            match said {
                Ok(lines) => Ok(words(&lines.to_string(), at)),
                Err(e) => {
                    let why = e.localizedDescription().to_string();
                    // 1: this language can't be had here, so the next piece wouldn't go better.
                    Err(match e.code() {
                        1 => EngineError::Unusable(why),
                        _ => EngineError::Failed(why),
                    })
                }
            }
        })
    }
}

/// `start\tend\ttext`, in seconds from the beginning of the piece.
fn words(lines: &str, at: Duration) -> Vec<Word> {
    let word = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let mut time = || Duration::try_from_secs_f64(parts.next()?.parse().ok()?).ok();
        let (start, end) = (time()?, time()?);
        Some(Word {
            start: at + start,
            end: at + end,
            text: parts.next()?.to_string(),
        })
    };
    let mut words: Vec<Word> = lines.lines().filter_map(word).collect();
    // Apple's first word has no space before it, whatever was said before this piece.
    if let Some(first) = words.first_mut().filter(|w| needs_space(&w.text)) {
        first.text.insert(0, ' ');
    }
    words
}

/// Whether a word in this script has a space before it. Chinese, Japanese, Thai, Lao, Burmese and Khmer have none.
fn needs_space(word: &str) -> bool {
    let without = |c| matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}');
    let first = word.chars().next();
    first.is_some_and(|c| !c.is_whitespace() && !without(c))
}

/// A decoder of its own beside the one that plays, in mono and at the engine's rate.
struct Sound {
    decoder: SoundDecoder,
    length: Option<Duration>,
}

impl SoundSource for Sound {
    fn length(&self) -> Option<Duration> {
        self.length
    }

    fn read(
        &mut self,
        from: Duration,
        length: Duration,
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        let at = self.decoder.position();
        if at.abs_diff(from) > Duration::from_millis(1) {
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
            let read = self.decoder.read(left.min(1 << 14));
            let read = read.map_err(|e| e.to_string())?;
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

/// To the engine's rate. What's above half of that is taken out first, or it would come back as other tones.
fn resampled(sound: &[f32], rate: f64) -> Vec<f32> {
    let step = rate / f64::from(RATE);
    if (step - 1.0).abs() < 1e-9 {
        return sound.to_vec();
    }
    const HALF: i64 = 16;
    let width = step.max(1.0);
    let count = (sound.len() as f64 / step) as usize;
    let one = |i: usize| {
        let at = i as f64 * step;
        let (mut sum, mut weights) = (0.0, 0.0);
        let reach = (HALF as f64 * width) as i64;
        for k in at as i64 - reach..=at as i64 + reach + 1 {
            let Some(sample) = usize::try_from(k).ok().and_then(|k| sound.get(k)) else {
                continue;
            };
            let x = (k as f64 - at) / width;
            let y = x / (HALF + 1) as f64;
            if y.abs() >= 1.0 {
                continue;
            }
            // A sinc in a Hann window, a little below the limit.
            let x = std::f64::consts::PI * x * 0.94;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
            let weight = sinc * (0.5 + 0.5 * (std::f64::consts::PI * y).cos());
            sum += f64::from(*sample) * weight;
            weights += weight;
        }
        (sum / weights) as f32
    };
    (0..count).map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_swift_host_there_is_none() {
        assert!(MacSpeech.models().is_empty());
        let mut engine = MacSpeech.engine(APPLE).unwrap();
        assert!(engine.languages().is_empty() && engine.detect(&[0.0; 10]).is_none());
        let none = AtomicBool::new(false);
        let said = engine.transcribe(&[0.0; 10], Duration::ZERO, "en", &none);
        assert!(matches!(said, Err(EngineError::Unusable(_))));
    }

    /// A film can be tens of gigabytes. Its bytes are never asked for.
    #[test]
    fn a_film_in_an_archive_isnt_unpacked_again() {
        struct Archive;
        impl ItemSource for Archive {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "film.mp4"
            }
            fn path(&self, _: usize) -> Option<&std::path::Path> {
                None
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                panic!("the film was read")
            }
        }
        let source: Arc<dyn ItemSource> = Arc::new(Archive);
        let sound = MacSpeech.sound(&source, 0);
        assert!(sound.err().unwrap().contains("folders"));
    }

    #[test]
    fn words_from_lines() {
        let found = words(
            "0.5\t0.9\tAlice\n1\t1.25\t was,\nbroken\n",
            Duration::from_secs(30),
        );
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].start, Duration::from_secs(31));
        assert_eq!(
            (found[0].text.as_str(), found[1].text.as_str()),
            (" Alice", " was,")
        );
    }

    /// Speech keeps its level, and tones that are too high for the rate go instead of coming back lower.
    #[test]
    fn to_sixteen_thousand_a_second() {
        let tone = |hertz: f64, rate: f64| -> Vec<f32> {
            let at = |i: usize| (i as f64 * hertz * std::f64::consts::TAU / rate).sin() as f32;
            (0..rate as usize).map(at).collect()
        };
        let loud = |sound: &[f32]| {
            let inside = &sound[1_000..sound.len() - 1_000];
            (inside.iter().map(|s| s * s).sum::<f32>() / inside.len() as f32).sqrt()
        };
        for rate in [44_100.0, 48_000.0, 22_050.0] {
            let out = resampled(&tone(1_000.0, rate), rate);
            assert!(out.len().abs_diff(16_000) <= 1, "{}", out.len());
            assert!((loud(&out) - 0.707).abs() < 0.01, "{rate}: {}", loud(&out));
            let same = out
                .iter()
                .zip(tone(1_000.0, 16_000.0))
                .skip(1_000)
                .take(14_000);
            assert!(
                same.into_iter().all(|(a, b)| (a - b).abs() < 0.02),
                "{rate}"
            );
        }
        assert!(loud(&resampled(&tone(12_000.0, 48_000.0), 48_000.0)) < 0.01);
    }
}
