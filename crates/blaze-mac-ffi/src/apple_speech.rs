//! macOS's own speech engine as the core's [`SpeechEngine`] (task #305, macOS 26 and later). The engine is Swift's
//! alone, so `BlazeSpeechShim` in `mac/Sources/BlazeViewerMac/SpeechShim.swift` is called by name through the
//! Objective-C runtime, as in [`crate::on_device`], on the job's own thread, which waits for the answer. ⚠ The
//! class name and the selectors must match the Swift file.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use blaze_app_core::app_core_impl::speakers::SpeakerEngine;
use blaze_app_core::app_core_impl::transcription::{NoSound, SoundAccess, Transcriber};
use blaze_app_core::speakers::Plda;
use blaze_app_core::transcription::{EngineError, SoundSource, SpeechEngine, Word};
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
        how: SoundAccess,
    ) -> Result<Box<dyn SoundSource>, NoSound> {
        if let Some(photo) = source.stable_id(item).filter(|_| source.remote()) {
            return crate::library_sound::open(photo, &how);
        }
        let (playing, track) = (how.playing, how.track);
        Ok(blaze_app_core::transcription::sound::open(
            source.as_ref(),
            item,
            playing,
            track,
        )?)
    }

    fn speaker_models(&self) -> Option<&'static str> {
        Some(crate::voice_networks::MODELS.id)
    }

    fn speaker_engine(&self, folder: &Path) -> Result<SpeakerEngine, String> {
        let file = |name: &str| folder.join(name);
        let plda = Plda::load(
            &file("xvector-transform.json"),
            &file("plda-parameters.json"),
        )?;
        let networks = crate::voice_networks::CoreMl::open(folder)?;
        Ok((Box::new(networks), plda))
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
        let how = SoundAccess {
            playing: None,
            track: None,
            fetch: false,
            fetching: &|| (),
            stop: &AtomicBool::new(false),
        };
        let sound = MacSpeech.sound(&source, 0, how);
        assert_eq!(sound.err().unwrap().to_string(), "This video isn't playing");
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
}
