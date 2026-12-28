//! **Transcription on Windows and Linux** (task #305): whisper.cpp's Whisper and Parakeet from
//! `blaze-speech`, as the core's [`Transcriber`]. The models are the ggml files in the models folder
//! ([`blaze_app_core::models_dir`]); `PB_SPEECH_MODELS` names another folder for testing. Slice 3
//! fills that folder from Settings; until then a file put there by hand is used.
//!
//! The sound comes from the shared [`transcription::sound`] source, the words stay in RAM, and nothing
//! is sent anywhere.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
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

    /// The model files there are, when there's an engine to hear them with: none without it. The engine is loaded by the
    /// first transcription, so a computer that never transcribes never loads it.
    fn files(&self) -> Vec<PathBuf> {
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.0.is_none_or(|at| at.elapsed() > RESCAN) {
            let files = self.dir.as_deref().map(scan).unwrap_or_default();
            // Offered when the engine is there; it's loaded, and checked, by the first transcription.
            let engine = blaze_speech::installed() || engine_dir().is_some();
            seen.1 = if engine { files } else { Vec::new() };
            seen.0 = Some(Instant::now());
        }
        seen.1.clone()
    }
}

/// The engine as downloaded components, where there is one: the engine and its graphics-card part, in one folder. With the
/// files they have by now, which a signed list may have changed.
#[cfg(all(windows, target_arch = "x86_64"))]
fn parts() -> Option<[&'static blaze_app_core::components::Component; 2]> {
    use crate::speech_parts::{ENGINE, GPU};
    static PARTS: std::sync::LazyLock<Vec<&'static blaze_app_core::components::Component>> =
        std::sync::LazyLock::new(|| blaze_app_core::components::current(&[&ENGINE, &GPU]));
    PARTS.as_slice().try_into().ok()
}

// The engine this app downloads answers the interface it asks for: a new `blaze_speech::INTERFACE` needs a new engine
// published with it (`scripts/publish-speech-engine.ps1`), or nobody's transcription would start.
#[cfg(all(windows, target_arch = "x86_64"))]
const _: () = assert!(crate::speech_parts::INTERFACE == blaze_speech::INTERFACE);

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn parts() -> Option<[&'static blaze_app_core::components::Component; 2]> {
    None
}

/// The downloaded engine's folder, when all its files are there at their sizes: a look, no reading, so the list of
/// models can ask it often. What's in them is checked before they're loaded ([`verified`]).
fn downloaded() -> Option<PathBuf> {
    let [engine, _] = parts()?;
    let root = blaze_app_core::components_dir()?;
    let dir = root.join(engine.set.folder);
    let sized = |f: &blaze_app_core::model_files::ModelFile| {
        std::fs::metadata(dir.join(f.path)).is_ok_and(|m| m.len() == f.size)
    };
    engine.set.files.iter().all(sized).then_some(dir)
}

/// Where the speech engine is: the folder it's downloaded to (true), `PB_SPEECH_ENGINE` (tests), or beside the program,
/// where a development build puts it (and where ARM64 still has it).
fn engine_dir() -> Option<(PathBuf, bool)> {
    let local = [
        std::env::var_os("PB_SPEECH_ENGINE").map(PathBuf::from),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf)),
    ];
    downloaded().map(|dir| (dir, true)).or_else(|| {
        let mut local = local.into_iter().flatten();
        let dir = local.find(|d| blaze_speech::found_in(d))?;
        Some((dir, false))
    })
}

/// Load the engine, once. Downloaded code is loaded only when every file is the one this app expects (its SHA-256, compiled
/// in or from the signed list) and every DLL in the folder carries our signature (task #308). A graphics-card part that isn't right is
/// deleted rather than loaded (ggml loads every backend in the folder), and the engine runs on the processor: the
/// list then offers it again. Reads 44 MB, so on the transcription thread, never the UI's.
fn install() -> Result<(), String> {
    if blaze_speech::installed() {
        return Ok(());
    }
    let (dir, downloaded) = engine_dir().ok_or("the speech engine isn't installed")?;
    if downloaded {
        verified(&dir)?;
    }
    blaze_speech::install_from(&dir).map_err(|e| e.to_string())?;
    if downloaded {
        // verified() has checked the graphics-card part if it was there: then ggml has loaded it already.
        let card = parts().map(|[engine, gpu]| card_files(&dir, engine, gpu));
        let here = card.is_some_and(|card| card.iter().any(|f| f.exists()));
        CARD_CHECKED.store(here, Ordering::Relaxed);
        let _ = LOADED_FROM.set(dir);
    }
    Ok(())
}

/// The downloaded engine's folder, once the engine is loaded from there.
static LOADED_FROM: OnceLock<PathBuf> = OnceLock::new();
/// The graphics-card part in that folder has been checked in this run: it was there when the engine was loaded, or
/// came later and was checked before a model could load it.
static CARD_CHECKED: AtomicBool = AtomicBool::new(false);

/// The graphics-card part's own files in the engine's folder `dir`.
fn card_files(
    dir: &Path,
    engine: &blaze_app_core::components::Component,
    gpu: &blaze_app_core::components::Component,
) -> Vec<PathBuf> {
    let of_the_engine = |path: &str| engine.set.files.iter().any(|f| f.path == path);
    let card = gpu.set.files.iter().map(|f| f.path);
    card.filter(|f| !of_the_engine(f))
        .map(|f| dir.join(f))
        .collect()
}

/// Whether a model that wants the graphics card may ask for it: only when its part has been checked. The engine loads
/// a part that came after it was loaded in `bs_open`, so it's checked first, as [`verified`] checks one that's there at
/// the start. Not there yet, deleted, or wrong and still there (it couldn't be deleted): no, and the model runs on the
/// processor, so the engine never looks at the file (nor at one that comes between this look and its own). An engine
/// that isn't a downloaded one (a development build's): yes.
fn card_before_loading() -> bool {
    let parts = parts().zip(blaze_app_core::components_dir());
    card_may_load(
        &CARD_CHECKED,
        LOADED_FROM.get().map(PathBuf::as_path),
        parts,
    )
}

fn card_may_load(
    checked: &AtomicBool,
    loaded_from: Option<&Path>,
    parts: Option<([&blaze_app_core::components::Component; 2], PathBuf)>,
) -> bool {
    if checked.load(Ordering::Relaxed) {
        return true;
    }
    let Some(dir) = loaded_from else {
        return true; // not a downloaded engine
    };
    let Some(([engine, gpu], root)) = parts else {
        return false;
    };
    let right = card_checked(dir, &root, engine, gpu);
    checked.store(right, Ordering::Relaxed);
    right
}

/// Whether the graphics-card part in `dir` is there and right: every file the one this app expects (its SHA-256) and
/// every DLL of it signed by us. One that isn't is deleted, so the engine can't load it, and the model runs on the
/// processor; the list then offers the part again. Not there yet: false, and asked again next time. Downloads come in
/// under another name (`.part`) and are renamed only when their checksum is right, so a file under its own name is
/// never one that's still coming.
fn card_checked(
    dir: &Path,
    root: &Path,
    engine: &blaze_app_core::components::Component,
    gpu: &blaze_app_core::components::Component,
) -> bool {
    let card = card_files(dir, engine, gpu);
    if !card.iter().any(|f| f.exists()) {
        return false;
    }
    let dll = |f: &&PathBuf| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"));
    let right = gpu
        .set
        .check(root)
        .and_then(|()| card.iter().filter(dll).try_for_each(|f| signed(f)));
    if let Err(why) = right {
        eprintln!("transcription: the graphics-card part isn't right, so it's deleted: {why}");
        for file in card.iter().filter(|f| f.exists()) {
            if let Err(e) = std::fs::remove_file(file) {
                eprintln!("transcription: {}: {e}", file.display());
            }
        }
        return false;
    }
    true
}

fn verified(dir: &Path) -> Result<(), String> {
    let Some([engine, gpu]) = parts() else {
        return Ok(());
    };
    let root = blaze_app_core::components_dir().ok_or("no folder for components")?;
    engine
        .set
        .check(&root)
        .map_err(|why| format!("the downloaded speech engine isn't right: {why}"))?;
    let card = card_files(dir, engine, gpu);
    if card.iter().any(|f| f.exists()) {
        if let Err(why) = gpu.set.check(&root) {
            eprintln!("transcription: the graphics-card part isn't right, so it's deleted: {why}");
            for file in card.iter().filter(|f| f.exists()) {
                // One that's still there would be loaded, too.
                std::fs::remove_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
            }
        }
    }
    ours(dir)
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
                signed(&path)?;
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

/// `path` is signed by us. Only Windows has the engine as downloaded code.
fn signed(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    return crate::code_trust::signed_by_us(path);
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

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

    fn speech_parts(&self, gpu: bool) -> &'static [&'static str] {
        match (parts().is_some(), gpu) {
            (false, _) => &[],
            (true, false) => &["speech-engine"],
            (true, true) => &["speech-engine", "speech-gpu"],
        }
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
        install().map_err(EngineError::Unusable)?;
        let family = Family::from_name(&path);
        let gpu = wants_gpu(&path, family) && card_before_loading();
        let engine =
            Engine::open(&path, family, gpu).map_err(|e| EngineError::Unusable(e.to_string()))?;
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
            how.track,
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

    fn only_speech(&mut self, on: bool) {
        // Whisper only: Parakeet doesn't make words up over music, and ignores it.
        self.engine.set_only_speech(on);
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

    /// A graphics-card part that comes after the engine was loaded is checked before a model can load it (the engine
    /// loads it in `bs_open`): a changed one, or one without our signature, is deleted; one that isn't there yet is
    /// asked about again; the engine's own files in the folder are left alone.
    #[test]
    fn a_graphics_card_part_that_comes_later_is_checked_before_it_can_be_loaded() {
        use blaze_app_core::components::{Component, Kind};
        use blaze_app_core::model_files::{ModelFile, ModelSet};
        const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let file = |path, sha256| ModelFile {
            path,
            size: 0,
            sha256,
            packed: None,
        };
        let part = |id, files: Vec<ModelFile>| -> &'static Component {
            Box::leak(Box::new(Component {
                id,
                kind: Kind::Code(1),
                needs: &[],
                set: ModelSet {
                    folder: "speech",
                    address: "https://example.invalid",
                    files: files.leak(),
                },
            }))
        };
        let engine = part("speech-engine", vec![file("blaze-speech.dll", EMPTY)]);
        let root = std::env::temp_dir().join(format!("blaze-late-card-{}", std::process::id()));
        let dir = root.join("speech");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("blaze-speech.dll"), b"").unwrap();
        let card = dir.join("ggml-vulkan.dll");

        let published = part("speech-gpu", vec![file("ggml-vulkan.dll", EMPTY)]);
        assert!(
            !card_checked(&dir, &root, engine, published),
            "not there yet"
        );

        std::fs::write(&card, b"not what we published").unwrap();
        assert!(!card_checked(&dir, &root, engine, published));
        assert!(
            !card.exists(),
            "a changed one is deleted before the engine can load it"
        );

        std::fs::write(&card, b"").unwrap(); // the published bytes
        let checked = card_checked(&dir, &root, engine, published);
        // On Windows it must carry our signature too, and this one carries none.
        assert_eq!(checked, cfg!(not(windows)));
        assert_eq!(card.exists(), cfg!(not(windows)));
        assert!(
            dir.join("blaze-speech.dll").exists(),
            "the engine's own files stay"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The card is asked for only when its part has been checked: a wrong part that can't be deleted (held open, or in a
    /// folder that can't be written) would otherwise be loaded by the engine as it is.
    #[test]
    fn the_card_is_asked_for_only_when_its_part_has_been_checked() {
        use blaze_app_core::components::{Component, Kind};
        use blaze_app_core::model_files::{ModelFile, ModelSet};
        const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let part = |id, path| -> &'static Component {
            let files = vec![ModelFile {
                path,
                size: 0,
                sha256: EMPTY,
                packed: None,
            }];
            Box::leak(Box::new(Component {
                id,
                kind: Kind::Code(1),
                needs: &[],
                set: ModelSet {
                    folder: "speech",
                    address: "https://example.invalid",
                    files: files.leak(),
                },
            }))
        };
        let parts = [
            part("speech-engine", "blaze-speech.dll"),
            part("speech-gpu", "ggml-vulkan.dll"),
        ];
        let root = std::env::temp_dir().join(format!("blaze-card-gate-{}", std::process::id()));
        let dir = root.join("speech");
        std::fs::create_dir_all(&dir).unwrap();
        let card = dir.join("ggml-vulkan.dll");
        let ask =
            |checked: &AtomicBool| card_may_load(checked, Some(&dir), Some((parts, root.clone())));

        assert!(
            card_may_load(&AtomicBool::new(false), None, None),
            "a development build's engine"
        );
        assert!(
            card_may_load(&AtomicBool::new(true), Some(&dir), None),
            "checked already"
        );
        assert!(!ask(&AtomicBool::new(false)), "not there yet");

        std::fs::write(&card, b"not what we published").unwrap();
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1; // no FILE_SHARE_DELETE: it can't be deleted while this is open
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&card)
                .unwrap()
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        let checked = AtomicBool::new(false);
        assert!(!ask(&checked), "wrong and still there");
        assert!(!checked.load(Ordering::Relaxed));
        #[cfg(windows)] // as root a Unix folder without write permission can still lose it, and that's fine too
        assert!(card.exists(), "it couldn't be deleted");
        #[cfg(windows)]
        drop(held);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The downloaded engine has the library the app loads.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_downloaded_engine_has_the_library_the_app_loads() {
        let shim = format!("{}.dll", blaze_speech::SHIM);
        let has = |name: &str| {
            crate::speech_parts::ENGINE
                .set
                .files
                .iter()
                .any(|f| f.path == name)
        };
        assert!(has(&shim));
        assert!(
            has(blaze_speech::VAD),
            "and the voice detector Skip music and silence needs"
        );
    }

    /// The entries the publish script writes for the signed list (`speech_parts_x64.json`) say what the compiled-in
    /// table says, in a folder named like the end of the address, and a list made of them has nothing wrong with it.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_list_entries_beside_the_table_match_it() {
        use blaze_app_core::parts_list::{List, Part, BUILT_IN};
        let parts: Vec<Part> =
            serde_json::from_str(include_str!("speech_parts_x64.json")).expect("it can be read");
        let table = [&crate::speech_parts::ENGINE, &crate::speech_parts::GPU];
        assert_eq!(parts.len(), table.len());
        for (part, c) in parts.iter().zip(table) {
            assert_eq!(part.id, c.id);
            assert_eq!(part.platform, "windows-x86_64");
            assert_eq!(part.interface, Some(crate::speech_parts::INTERFACE));
            assert_eq!(part.address, c.set.address);
            assert_eq!(Some(&*part.folder), c.set.address.rsplit('/').next());
            let compiled: Vec<_> = c
                .set
                .files
                .iter()
                .map(|f| {
                    let packed = f.packed.as_ref().map(|p| (p.size, p.sha256.to_string()));
                    (f.path.to_string(), f.size, f.sha256.to_string(), packed)
                })
                .collect();
            let listed: Vec<_> = part
                .files
                .iter()
                .map(|f| (f.path.clone(), f.size, f.sha256.clone(), f.packed.clone()))
                .collect();
            assert_eq!(listed, compiled, "{}", part.id);
        }
        let list = List {
            number: BUILT_IN + 1,
            parts,
        };
        assert_eq!(list.faults(), Vec::<String>::new());
    }

    /// The engine on our server, end to end: downloaded by the component layer into a throwaway profile, checked
    /// against the compiled-in table and our signature, and loaded. Uses the network and changes this process's
    /// `LOCALAPPDATA`, so it's run by itself: `cargo test -p blaze-app --features speech -- --ignored published`.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    #[ignore]
    fn the_published_engine_downloads_checks_and_loads() {
        use blaze_app_core::components::{Components, Roots, State};
        let home = std::env::temp_dir().join(format!("blaze-engine-{}", std::process::id()));
        // SAFETY: an ignored test run alone; nothing else reads the environment meanwhile.
        unsafe { std::env::set_var("LOCALAPPDATA", &home) };
        let known = vec![&crate::speech_parts::ENGINE, &crate::speech_parts::GPU];
        let mut c = Components::new(known, Roots::own().unwrap());
        c.get("speech-gpu", Instant::now());
        let end = Instant::now() + Duration::from_secs(300);
        while (c.state("speech-engine"), c.state("speech-gpu")) != (State::Ready, State::Ready) {
            assert!(
                Instant::now() < end,
                "{:?}",
                c.trouble("speech-gpu", Instant::now())
            );
            c.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(50));
        }
        let dir = downloaded().expect("all the engine's files, at their sizes");
        assert!(dir.join("ggml-vulkan.dll").exists());
        // A changed byte is refused before anything loads.
        let engine = dir.join("whisper.dll");
        let good = std::fs::read(&engine).unwrap();
        let mut bad = good.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(&engine, &bad).unwrap();
        let refused = verified(&dir).unwrap_err();
        assert!(refused.contains("whisper.dll"), "{refused}");
        std::fs::write(&engine, &good).unwrap();
        verified(&dir).unwrap();
        let gpu = dir.join("ggml-vulkan.dll");
        assert!(gpu.exists(), "the graphics-card part passed too");
        let root = blaze_app_core::components_dir().unwrap();
        let (engine, card) = (&crate::speech_parts::ENGINE, &crate::speech_parts::GPU);
        assert!(
            card_checked(&dir, &root, engine, card),
            "the published part passes the check one that comes later gets"
        );
        install().unwrap();
        assert!(blaze_speech::installed());
        assert!(
            blaze_speech::can_skip_music(),
            "the published engine has Skip music and silence"
        );
        drop(c);
        let _ = std::fs::remove_dir_all(&home);
    }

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
