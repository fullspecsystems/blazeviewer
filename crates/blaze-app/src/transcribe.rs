//! **Transcription on Windows and Linux** (task #305): whisper.cpp's Whisper and Parakeet from
//! `blaze-speech`, as the core's [`Transcriber`]. The models are the ggml files in the models folder
//! ([`blaze_app_core::models_dir`]); `PB_SPEECH_MODELS` names another folder for testing. Slice 3
//! fills that folder from Settings; until then a file put there by hand is used.
//!
//! The sound comes from the shared [`transcription::sound`] source, the words stay in RAM, and nothing
//! is sent anywhere.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blaze_app_core::app_core_impl::transcription::{NoSound, SoundAccess, Transcriber};
use blaze_app_core::transcription::{self, EngineError, SoundSource, SpeechEngine, Word};
use blaze_source::ItemSource;
use blaze_speech::{Engine, Family};

/// How often the models folder is looked at again: the list is asked for many times a second.
const RESCAN: Duration = Duration::from_secs(3);

/// Whisper's languages (`whisper_lang_str`), for a multilingual model.
const WHISPER: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su", "yue",
];

/// Parakeet TDT 0.6B v3's 25 European languages. It tells which by itself.
const PARAKEET: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// The engines this computer has: one for each model file.
pub struct GgmlSpeech {
    dir: Option<PathBuf>,
    seen: Mutex<(Option<Instant>, Vec<PathBuf>)>,
}

impl GgmlSpeech {
    /// `None` when the engines aren't built in.
    pub fn new() -> Option<GgmlSpeech> {
        if !blaze_speech::available() {
            return None;
        }
        let dir = std::env::var_os("PB_SPEECH_MODELS")
            .map(PathBuf::from)
            .or_else(blaze_app_core::models_dir);
        Some(GgmlSpeech {
            dir,
            seen: Mutex::default(),
        })
    }

    /// The model files there are, once the engine is loaded: none without it. The engine is loaded the
    /// first time there's a model to use it with, so a computer with no models never loads it.
    fn files(&self) -> Vec<PathBuf> {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.0.is_none_or(|at| at.elapsed() > RESCAN) {
            let files = self.dir.as_deref().map(scan).unwrap_or_default();
            let engine = blaze_speech::installed()
                || (!files.is_empty()
                    && engine_dir().is_some_and(|d| blaze_speech::install_from(&d).is_ok()));
            seen.1 = if engine { files } else { Vec::new() };
            seen.0 = Some(Instant::now());
        }
        seen.1.clone()
    }
}

/// Where the speech engine is: `PB_SPEECH_ENGINE` (tests), the folder it's downloaded to
/// (`components/speech-<version>-<arch>` in the local data folder), or beside the program, where a
/// development build puts it. Downloaded code loads only when every DLL there carries our signature
/// (task #308): beside the program it's the build's own, unsigned in development.
fn engine_dir() -> Option<PathBuf> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let downloaded = blaze_app_core::components_dir()
        .map(|c| c.join(format!("speech-{ENGINE}-{arch}")))
        .filter(|d| blaze_speech::found_in(d));
    if let Some(dir) = downloaded {
        // Refused once, refused until the folder changes (a new download): the check reads every DLL.
        static REFUSED: Mutex<Option<(PathBuf, Option<std::time::SystemTime>)>> = Mutex::new(None);
        let changed = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
        let mut refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
        if refused.as_ref() != Some(&(dir.clone(), changed)) {
            match ours(&dir) {
                Ok(()) => return Some(dir),
                Err(why) => {
                    eprintln!("transcription: the downloaded engine isn't loaded: {why}");
                    *refused = Some((dir, changed));
                }
            }
        }
    }
    let local = [
        std::env::var_os("PB_SPEECH_ENGINE").map(PathBuf::from),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf)),
    ];
    local
        .into_iter()
        .flatten()
        .find(|d| blaze_speech::found_in(d))
}

/// Every DLL in `dir` is signed by us.
fn ours(dir: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let entries = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
        for path in entries.flatten().map(|e| e.path()) {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
            {
                crate::code_trust::signed_by_us(&path)?;
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}

/// The whisper.cpp release the engine is built from (`scripts/setup-whisper.ps1`).
const ENGINE: &str = "1.9.6";

/// The model files in `dir`, the suggested one first: Parakeet, which is quick on any computer, then
/// the others by name.
fn scan(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("bin") || e.eq_ignore_ascii_case("gguf")
                })
                && !name(p).contains("silero") // a voice detector, not a speech model
        })
        .collect();
    files.sort_by_key(|p| (Family::from_name(p) != Family::Parakeet, name(p)));
    files
}

/// Whether a model runs on the graphics card, when there is one ggml can use (Vulkan). Measured on Gremlin
/// (RTX 5090, 2026-12-26): Turbo does 30 s in 0.39 s there, against 8.6 s on 8 CPU threads. The first time a
/// model runs on a PC (and after a driver or app update) ggml's GPU programs are built, 6 to 8 s, which the
/// driver then keeps in its own cache: the next runs had first words in 0.3 s. Parakeet and the small
/// Whispers are quick on the CPU anyway (Parakeet 0.65 s for 30 s, first words in a quarter of a second), so
/// they stay there and leave the card alone.
const GPU_ABOVE: u64 = 400_000_000;

fn wants_gpu(path: &Path, family: Family) -> bool {
    family == Family::Whisper && std::fs::metadata(path).is_ok_and(|m| m.len() > GPU_ABOVE)
}

fn name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Transcriber for GgmlSpeech {
    fn speech_downloads(&self) -> &'static [blaze_app_core::transcription::catalog::SpeechModel] {
        &blaze_app_core::transcription::catalog::SPEECH_MODELS
    }

    fn models(&self) -> Vec<String> {
        self.files().iter().map(|p| name(p)).collect()
    }

    fn engine(&self, model: &str) -> Result<Box<dyn SpeechEngine>, EngineError> {
        // A model that has just come may not be in the last look at the folder: look again before giving up.
        let find = || self.files().into_iter().find(|p| name(p) == model);
        let path = find()
            .or_else(|| {
                self.seen.lock().unwrap_or_else(|e| e.into_inner()).0 = None;
                find()
            })
            .ok_or_else(|| {
                EngineError::Unusable(format!("{model} is no longer in the models folder"))
            })?;
        let family = Family::from_name(&path);
        let engine = Engine::open(&path, family, wants_gpu(&path, family))
            .map_err(|e| EngineError::Unusable(e.to_string()))?;
        Ok(Box::new(GgmlEngine {
            model: model.to_string(),
            english_only: name(&path).ends_with(".en"),
            engine,
        }))
    }

    fn sound(
        &self,
        source: &Arc<dyn ItemSource>,
        item: usize,
        how: SoundAccess,
    ) -> Result<Box<dyn SoundSource>, NoSound> {
        Ok(transcription::sound::open(
            source.as_ref(),
            item,
            how.playing,
        )?)
    }
}

struct GgmlEngine {
    model: String,
    english_only: bool,
    engine: Engine,
}

impl SpeechEngine for GgmlEngine {
    fn model(&self) -> &str {
        &self.model
    }

    fn languages(&self) -> Vec<String> {
        let all: &[&str] = match self.engine.family() {
            Family::Parakeet => PARAKEET,
            Family::Whisper if self.english_only || !self.engine.multilingual() => &["en"],
            Family::Whisper => WHISPER,
        };
        all.iter().map(|l| l.to_string()).collect()
    }

    fn hint(&mut self, names: &str) {
        // Whisper takes them as its prompt: measured, it spells them as written, and wrote no words into
        // 15 s of silence (2026-12-26). Parakeet has nothing to take them with.
        self.engine.set_prompt(Some(names));
    }

    fn detect(&mut self, sound: &[f32]) -> Option<(String, f32)> {
        self.engine
            .multilingual()
            .then(|| self.engine.detect(sound))?
    }

    fn transcribe(
        &mut self,
        sound: &[f32],
        at: Duration,
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Word>, EngineError> {
        // Whisper takes a language it knows, or decides itself; Parakeet decides itself.
        let language = match self.engine.family() {
            Family::Whisper if WHISPER.contains(&language) => language,
            _ => "",
        };
        let words = self
            .engine
            .transcribe(sound, language, cancel)
            .map_err(|e| match e {
                blaze_speech::Error::Unusable(why) => EngineError::Unusable(why),
                other => EngineError::Failed(other.to_string()),
            })?;
        Ok(words
            .into_iter()
            .map(|w| Word {
                start: at + w.start,
                end: at + w.end,
                text: w.text,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parakeet_is_suggested_first_and_other_files_are_left_out() {
        let dir = std::env::temp_dir().join(format!("blaze-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "ggml-base.en.bin",
            "ggml-parakeet-v3-q4_0.bin",
            "ggml-silero-v6.2.0.bin",
            "notes.txt",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let names: Vec<String> = scan(&dir).iter().map(|p| name(p)).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, vec!["ggml-parakeet-v3-q4_0", "ggml-base.en"]);
    }
}
