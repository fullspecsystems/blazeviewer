//! **Speech to words** (task #305): Whisper and Parakeet from whisper.cpp, run on the CPU (and on a
//! graphics card once a GPU backend is built in). The app adapts [`Engine`] to its `SpeechEngine`.
//!
//! An engine is one loaded model. It's not shared between threads: the transcription job owns it.
//! Without the `ggml` feature (or on a platform it isn't built for), [`available`] is false and
//! [`Engine::open`] says so.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// The sample rate the models take: mono `f32` from -1 to 1.
pub const RATE: u32 = 16_000;

/// Which family a model file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Whisper,
    Parakeet,
}

impl Family {
    /// A guess from the file's name: both families' files start the same way.
    pub fn from_name(path: &Path) -> Family {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if name.contains("parakeet") {
            Family::Parakeet
        } else {
            Family::Whisper
        }
    }
}

/// A word heard, with its times from the start of the sound given, and the space before it kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// Whether the engines are built in.
pub fn available() -> bool {
    cfg!(speech_ggml)
}

/// The engine's libraries. [`SHIM`] is the one the app loads; it needs the others, from its own folder.
/// ggml's backends (`ggml-cpu-*.dll`, `ggml-vulkan.dll`) are found in the same folder by ggml itself.
pub const LIBRARIES: [&str; 5] = ["ggml-base", "ggml", "whisper", "parakeet", SHIM];

/// The engine's own library (`csrc/speech_shim.c`): the only code that sees whisper.cpp's structures.
pub const SHIM: &str = "blaze-speech";

/// The number of the functions this Blaze asks the engine for (`bs_interface`). It changes only when
/// they do, not with whisper.cpp's version: an engine with another number is refused, and needs the
/// Blaze it was made for. `BS_INTERFACE` in `csrc/speech_shim.c` is the same.
pub const INTERFACE: u32 = 1;

/// Silero's voice detector (MIT), which comes with the engine: with it in the engine's folder, Whisper can hear only
/// where somebody speaks ([`Engine::set_only_speech`]) and make nothing up over music or silence. Not a speech model.
/// `csrc/speech_shim.c` and `build.rs` have the same name.
pub const VAD: &str = "ggml-silero-v6.2.0.bin";

#[cfg(speech_ggml)]
static API: std::sync::OnceLock<&'static ffi::Api> = std::sync::OnceLock::new();

/// Whether the engine has been loaded ([`install_from`]): until then no engine opens.
pub fn installed() -> bool {
    #[cfg(speech_ggml)]
    {
        API.get().is_some()
    }
    #[cfg(not(speech_ggml))]
    false
}

/// What the loaded engine says it is (whisper.cpp's version), once it's installed.
pub fn engine_version() -> Option<String> {
    #[cfg(speech_ggml)]
    {
        let api = API.get()?;
        // SAFETY: the engine's own function; it returns a static NUL-ended string or null.
        let v = unsafe { (api.engine_version)() };
        (!v.is_null()).then(|| {
            unsafe { std::ffi::CStr::from_ptr(v) }
                .to_string_lossy()
                .into_owned()
        })
    }
    #[cfg(not(speech_ggml))]
    None
}

/// Whether `dir` holds the engine: its libraries and at least one CPU backend.
pub fn found_in(dir: &Path) -> bool {
    let (prefix, suffix) = library_affixes();
    let has = |name: &str| dir.join(format!("{prefix}{name}{suffix}")).is_file();
    LIBRARIES.iter().all(|l| has(l))
        && std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                name.starts_with(&format!("{prefix}ggml-cpu")) && name.ends_with(suffix)
            })
        })
}

fn library_affixes() -> (&'static str, &'static str) {
    if cfg!(windows) {
        ("", ".dll")
    } else if cfg!(target_os = "macos") {
        ("lib", ".dylib")
    } else {
        ("lib", ".so")
    }
}

/// Load the engine from `dir`, where it was downloaded (or put beside the program in a development
/// build). The app doesn't link it: [`SHIM`] is loaded here by its full path, its own libraries come
/// from its folder, and it's asked for the functions of [`INTERFACE`]. Then ggml's backends from the
/// same folder. Once only; later calls answer as the first did.
pub fn install_from(dir: &Path) -> Result<(), Error> {
    #[cfg(speech_ggml)]
    {
        static ONCE: std::sync::Mutex<Option<Result<(), Error>>> = std::sync::Mutex::new(None);
        let mut once = ONCE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(done) = once.as_ref() {
            return done.clone();
        }
        let done = load(dir).map(|api| {
            let _ = API.set(api);
        });
        *once = Some(done.clone());
        done
    }
    #[cfg(not(speech_ggml))]
    {
        let _ = dir;
        Err(Error::Unusable("speech engines aren't built in".into()))
    }
}

#[cfg(speech_ggml)]
fn load(dir: &Path) -> Result<&'static ffi::Api, Error> {
    if !found_in(dir) {
        return Err(Error::Unusable("the speech engine isn't installed".into()));
    }
    let (prefix, suffix) = library_affixes();
    let path = dir.join(format!("{prefix}{SHIM}{suffix}"));
    let interface = ffi::interface(&path).ok_or_else(|| {
        Error::Unusable(format!(
            "the speech engine's {SHIM} library couldn't be loaded"
        ))
    })?;
    // SAFETY: the engine's exported function, with the number it's asked for.
    let api = unsafe { interface(INTERFACE) };
    // SAFETY: null, or a table the engine keeps for as long as it's loaded (it's never unloaded).
    let api = unsafe { api.as_ref() }
        .filter(|api| {
            api.interface == INTERFACE && api.size as usize >= std::mem::size_of::<ffi::Api>()
        })
        .ok_or_else(|| {
            Error::Unusable("this speech engine is made for another version of Blaze".into())
        })?;
    let dir = std::ffi::CString::new(dir.to_string_lossy().as_bytes())
        .map_err(|_| Error::Unusable("the engine's folder has a NUL in its name".into()))?;
    // SAFETY: a valid C string; the engine is loaded.
    unsafe { (api.load_backends)(dir.as_ptr()) };
    Ok(api)
}

/// A token as the engine gave it: bytes (a Whisper token can be half a character), times in
/// centiseconds, and whether a word starts with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub bytes: Vec<u8>,
    pub t0: i64,
    pub t1: i64,
    pub word_start: bool,
}

/// Tokens into words: a word is the tokens from one word start to the next, its text their bytes put
/// together. A word's times run from its first token's start to its last token's end.
pub fn words(tokens: &[Token]) -> Vec<Word> {
    fn finish(out: &mut Vec<Word>, bytes: &mut Vec<u8>, t0: i64, t1: i64) {
        let text = String::from_utf8_lossy(bytes).into_owned();
        bytes.clear();
        if text.trim().is_empty() {
            return;
        }
        let cs = |t: i64| Duration::from_millis(t.max(0) as u64 * 10);
        out.push(Word {
            start: cs(t0),
            end: cs(t1.max(t0)),
            text,
        });
    }
    let mut out = Vec::new();
    let mut bytes = Vec::new();
    let (mut t0, mut t1) = (0, 0);
    for token in tokens {
        if token.word_start && !bytes.is_empty() {
            finish(&mut out, &mut bytes, t0, t1);
        }
        if bytes.is_empty() {
            t0 = token.t0;
        }
        bytes.extend_from_slice(&token.bytes);
        t1 = token.t1;
    }
    if !bytes.is_empty() {
        finish(&mut out, &mut bytes, t0, t1);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The model can't be opened: missing, damaged, or not one these engines know.
    Unusable(String),
    /// This piece failed.
    Failed(String),
    /// Stopped by its cancel flag.
    Cancelled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unusable(why) | Error::Failed(why) => f.write_str(why),
            Error::Cancelled => f.write_str("stopped"),
        }
    }
}

#[cfg(speech_ggml)]
mod ffi {
    use std::ffi::{c_char, c_float, c_int, c_void};
    use std::path::Path;

    pub type StopFn = extern "C" fn(*mut c_void) -> bool;
    pub type InterfaceFn = unsafe extern "C" fn(wanted: u32) -> *const Api;

    /// `bs_api` in `csrc/speech_shim.c`, field for field.
    #[repr(C)]
    pub struct Api {
        pub interface: u32,
        pub size: u32,
        pub engine_version: unsafe extern "C" fn() -> *const c_char,
        pub load_backends: unsafe extern "C" fn(dir: *const c_char),
        pub open:
            unsafe extern "C" fn(path: *const c_char, kind: c_int, use_gpu: c_int) -> *mut c_void,
        pub close: unsafe extern "C" fn(engine: *mut c_void),
        pub multilingual: unsafe extern "C" fn(engine: *mut c_void) -> c_int,
        pub detect: unsafe extern "C" fn(
            engine: *mut c_void,
            samples: *const c_float,
            n: c_int,
            threads: c_int,
            code: *mut c_char,
            code_len: c_int,
            p: *mut c_float,
        ) -> c_int,
        pub run: unsafe extern "C" fn(
            engine: *mut c_void,
            samples: *const c_float,
            n: c_int,
            language: *const c_char,
            prompt: *const c_char,
            threads: c_int,
            stop: Option<StopFn>,
            stop_data: *mut c_void,
        ) -> c_int,
        pub n_tokens: unsafe extern "C" fn(engine: *mut c_void) -> c_int,
        pub token_at: unsafe extern "C" fn(
            engine: *mut c_void,
            i: c_int,
            len: *mut c_int,
            t0: *mut i64,
            t1: *mut i64,
            word_start: *mut c_int,
        ) -> *const c_char,
    }

    // SAFETY: a table of function pointers and numbers that the engine never changes.
    unsafe impl Sync for Api {}

    /// The table as it grew after the first engines (`speech-1.9.6-x64-1` and `-2` end with [`Api::token_at`]). Read
    /// only when the engine's `size` reaches it ([`super::set_only_speech_fn`]).
    #[repr(C)]
    pub struct ApiOnlySpeech {
        pub first: Api,
        pub set_only_speech: unsafe extern "C" fn(engine: *mut c_void, on: c_int),
    }

    /// Load the library at `path` (never unloaded) and find its `bs_interface`.
    #[cfg(windows)]
    pub fn interface(path: &Path) -> Option<InterfaceFn> {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a NUL-ended path. Its own dependencies come from its folder, the program's folder or System32,
        // never from anywhere else on the search path (LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | _APPLICATION_DIR |
        // _SYSTEM32). The program's folder because the package carries the VC++ runtime there and no longer asks
        // Setup to install it: the engine's OpenMP runtime (vcomp140.dll) is the one part the app hasn't loaded
        // already, and a PC without Microsoft's package has it nowhere else.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x0000_0B00) };
        if module.is_null() {
            return None;
        }
        // SAFETY: a loaded module and a NUL-ended name.
        let f = unsafe { GetProcAddress(module, c"bs_interface".as_ptr()) };
        // SAFETY: `bs_interface` has this signature in every engine; null is handled.
        (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, InterfaceFn>(f) })
    }

    #[cfg(unix)]
    pub fn interface(path: &Path) -> Option<InterfaceFn> {
        use std::os::unix::ffi::OsStrExt;
        extern "C" {
            fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
            fn dlsym(module: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: a NUL-ended path; RTLD_NOW (2), so a missing library fails here.
        let module = unsafe { dlopen(path.as_ptr(), 2) };
        if module.is_null() {
            return None;
        }
        // SAFETY: a loaded module and a NUL-ended name.
        let f = unsafe { dlsym(module, c"bs_interface".as_ptr()) };
        // SAFETY: as on Windows.
        (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, InterfaceFn>(f) })
    }
}

#[cfg(speech_ggml)]
fn api() -> &'static ffi::Api {
    API.get()
        .expect("an engine opens only once the speech engine is installed")
}

/// The engine's `set_only_speech`, when it's one that has it.
#[cfg(speech_ggml)]
fn set_only_speech_fn() -> Option<unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int)> {
    let api = API.get()?;
    if (api.size as usize) < std::mem::size_of::<ffi::ApiOnlySpeech>() {
        return None;
    }
    // SAFETY: the engine says its table is at least this long, and it's laid out as `ApiOnlySpeech`.
    let longer = unsafe { &*(*api as *const ffi::Api).cast::<ffi::ApiOnlySpeech>() };
    Some(longer.set_only_speech)
}

/// Whether the loaded engine can hear only where somebody speaks ([`Engine::set_only_speech`]). An engine downloaded
/// before it could ([`INTERFACE`] 1, the first two builds) can't.
pub fn can_skip_music() -> bool {
    #[cfg(speech_ggml)]
    {
        set_only_speech_fn().is_some()
    }
    #[cfg(not(speech_ggml))]
    {
        false
    }
}

/// One loaded model.
pub struct Engine {
    family: Family,
    threads: usize,
    /// Words to expect (names from the tags), for Whisper's initial prompt.
    prompt: Option<std::ffi::CString>,
    #[cfg(speech_ggml)]
    raw: std::ptr::NonNull<std::ffi::c_void>,
}

// The engine is used by one thread at a time (the job's); it may move between threads.
#[cfg(speech_ggml)]
unsafe impl Send for Engine {}

#[cfg(speech_ggml)]
impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: `raw` came from bs_open and is closed once, here.
        unsafe { (api().close)(self.raw.as_ptr()) }
    }
}

#[cfg(speech_ggml)]
extern "C" fn stop_requested(flag: *mut std::ffi::c_void) -> bool {
    // SAFETY: `flag` is the `&AtomicBool` given to `transcribe`, alive for the whole call.
    let flag = unsafe { &*(flag as *const AtomicBool) };
    flag.load(std::sync::atomic::Ordering::Acquire)
}

/// Threads for an engine: half the cores, at least 1 and at most 8, so playback and the interface
/// keep theirs.
pub fn threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    (cores / 2).clamp(1, 8)
}

impl Engine {
    /// Load `path`: a Whisper or Parakeet ggml model. `family` is tried first, then the other.
    pub fn open(path: &Path, family: Family, use_gpu: bool) -> Result<Engine, Error> {
        #[cfg(speech_ggml)]
        {
            if !installed() {
                return Err(Error::Unusable("the speech engine isn't installed".into()));
            }
            let c = std::ffi::CString::new(path.to_string_lossy().as_bytes())
                .map_err(|_| Error::Unusable("the model's path has a NUL in it".into()))?;
            let other = match family {
                Family::Whisper => Family::Parakeet,
                Family::Parakeet => Family::Whisper,
            };
            for family in [family, other] {
                let kind = match family {
                    Family::Whisper => 0,
                    Family::Parakeet => 1,
                };
                // SAFETY: a valid C string; a null result is handled.
                let raw = unsafe { (api().open)(c.as_ptr(), kind, use_gpu as i32) };
                if let Some(raw) = std::ptr::NonNull::new(raw) {
                    return Ok(Engine {
                        family,
                        threads: threads(),
                        prompt: None,
                        raw,
                    });
                }
            }
            Err(Error::Unusable(format!(
                "{} isn't a Whisper or Parakeet model",
                path.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            )))
        }
        #[cfg(not(speech_ggml))]
        {
            let _ = (path, family, use_gpu);
            Err(Error::Unusable("speech engines aren't built in".into()))
        }
    }

    pub fn family(&self) -> Family {
        self.family
    }

    /// Words the recording is likely to have, such as its title and artist, so Whisper spells them as
    /// written. Parakeet takes no such hint.
    pub fn set_prompt(&mut self, words: Option<&str>) {
        self.prompt = words
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .and_then(|w| std::ffi::CString::new(w).ok());
    }

    /// Whisper hears only where somebody speaks, from the next transcription on, so it writes nothing over music or
    /// silence (and leaves out singing). Needs [`VAD`] in the engine's folder and an engine that has the function
    /// ([`can_skip_music`]); otherwise nothing changes. Parakeet ignores it. Off when an engine opens.
    pub fn set_only_speech(&mut self, on: bool) {
        #[cfg(speech_ggml)]
        if let Some(f) = set_only_speech_fn() {
            // SAFETY: a live engine.
            unsafe { f(self.raw.as_ptr(), std::ffi::c_int::from(on)) };
        }
        #[cfg(not(speech_ggml))]
        let _ = on;
    }

    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
    }

    /// Whether it can tell the language from the sound (a multilingual Whisper). Parakeet v3 decides
    /// by itself without saying.
    pub fn multilingual(&self) -> bool {
        #[cfg(speech_ggml)]
        {
            // SAFETY: a live engine.
            unsafe { (api().multilingual)(self.raw.as_ptr()) != 0 }
        }
        #[cfg(not(speech_ggml))]
        false
    }

    /// The language spoken in `samples`, and how sure the model is (0 to 1).
    pub fn detect(&mut self, samples: &[f32]) -> Option<(String, f32)> {
        #[cfg(speech_ggml)]
        {
            let mut code = [0 as std::ffi::c_char; 16];
            let mut p = 0f32;
            // SAFETY: a live engine, a valid slice and buffer.
            let id = unsafe {
                (api().detect)(
                    self.raw.as_ptr(),
                    samples.as_ptr(),
                    i32::try_from(samples.len()).ok()?,
                    self.threads as i32,
                    code.as_mut_ptr(),
                    code.len() as i32,
                    &mut p,
                )
            };
            if id < 0 {
                return None;
            }
            // SAFETY: NUL-ended by the shim.
            let code = unsafe { std::ffi::CStr::from_ptr(code.as_ptr()) };
            Some((code.to_string_lossy().into_owned(), p))
        }
        #[cfg(not(speech_ggml))]
        {
            let _ = samples;
            None
        }
    }

    /// The tokens in `samples`, in `language` (empty: the model decides).
    pub fn tokens(
        &mut self,
        samples: &[f32],
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Token>, Error> {
        #[cfg(speech_ggml)]
        {
            let n = i32::try_from(samples.len())
                .map_err(|_| Error::Failed("too long a piece".into()))?;
            let language = std::ffi::CString::new(language).unwrap_or_default();
            let prompt = self
                .prompt
                .as_ref()
                .map_or(std::ptr::null(), |p| p.as_ptr());
            // SAFETY: a live engine; `cancel` outlives the call, which is all the callback reads.
            let r = unsafe {
                (api().run)(
                    self.raw.as_ptr(),
                    samples.as_ptr(),
                    n,
                    language.as_ptr(),
                    prompt,
                    self.threads as i32,
                    Some(stop_requested),
                    cancel as *const AtomicBool as *mut std::ffi::c_void,
                )
            };
            match r {
                0 => {}
                1 => return Err(Error::Cancelled),
                _ => {
                    return Err(Error::Failed(
                        "the engine couldn't transcribe this piece".into(),
                    ))
                }
            }
            // SAFETY: a live engine; each pointer is read before the next call into it.
            let n = unsafe { (api().n_tokens)(self.raw.as_ptr()) };
            let mut out = Vec::with_capacity(n.max(0) as usize);
            for i in 0..n {
                let (mut len, mut t0, mut t1, mut start) = (0, 0i64, 0i64, 0);
                let p = unsafe {
                    (api().token_at)(self.raw.as_ptr(), i, &mut len, &mut t0, &mut t1, &mut start)
                };
                if p.is_null() || len <= 0 {
                    continue;
                }
                let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), len as usize) };
                out.push(Token {
                    bytes: bytes.to_vec(),
                    t0,
                    t1,
                    word_start: start != 0,
                });
            }
            Ok(out)
        }
        #[cfg(not(speech_ggml))]
        {
            let _ = (samples, language, cancel);
            Err(Error::Unusable("speech engines aren't built in".into()))
        }
    }

    /// The words in `samples`, timed from their start.
    pub fn transcribe(
        &mut self,
        samples: &[f32],
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Word>, Error> {
        self.tokens(samples, language, cancel).map(|t| words(&t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, t0: i64, t1: i64) -> Token {
        Token {
            bytes: text.as_bytes().to_vec(),
            t0,
            t1,
            word_start: text.starts_with(' '),
        }
    }

    /// The engine looks for the voice detector by the name the build and the publish script give it.
    #[test]
    fn the_voice_detector_has_one_name() {
        let shim = include_str!("../csrc/speech_shim.c");
        assert!(shim.contains(&format!("#define BS_VAD_MODEL \"{VAD}\"")));
        assert!(include_str!("../build.rs").contains(&format!("const VAD: &str = \"{VAD}\";")));
    }

    #[test]
    fn tokens_join_into_words_with_their_space_and_times() {
        let words = words(&[
            token(" Al", 0, 20),
            token("ice", 20, 40),
            token(" was", 45, 60),
            token(",", 60, 62),
        ]);
        let got: Vec<_> = words
            .iter()
            .map(|w| (w.text.as_str(), w.start.as_millis(), w.end.as_millis()))
            .collect();
        assert_eq!(got, vec![(" Alice", 0, 400), (" was,", 450, 620)]);
    }

    #[test]
    fn a_character_split_across_tokens_comes_back_whole() {
        let e = "é".as_bytes();
        let mut a = token(" caf", 0, 10);
        a.bytes.push(e[0]);
        let b = Token {
            bytes: vec![e[1]],
            t0: 10,
            t1: 20,
            word_start: false,
        };
        assert_eq!(words(&[a, b])[0].text, " café");
    }

    /// The build puts the engine beside the test binary. `BLAZE_SPEECH_ENGINE` names another folder with a copy of it,
    /// such as one with é or 中 in its path.
    fn install_beside_the_test() {
        let dir = std::env::var_os("BLAZE_SPEECH_ENGINE").map(std::path::PathBuf::from);
        let exe = std::env::current_exe().unwrap();
        let dir = dir.unwrap_or_else(|| exe.parent().unwrap().to_path_buf());
        install_from(&dir).expect("the engine");
    }

    #[test]
    fn without_the_engine_nothing_opens() {
        let empty = std::env::temp_dir().join(format!("blaze-no-engine-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        assert!(!found_in(&empty));
        std::fs::remove_dir_all(&empty).unwrap();
        if !installed() {
            let opened = Engine::open(Path::new("model.bin"), Family::Whisper, false);
            assert!(matches!(opened, Err(Error::Unusable(_))));
        }
    }

    /// The app and the engine agree on the functions between them, and the engine says what it is.
    #[cfg(speech_ggml)]
    #[test]
    fn the_engine_beside_the_test_answers_this_interface() {
        install_beside_the_test();
        assert!(installed());
        let version = engine_version().unwrap();
        assert!(version.starts_with("1.9."), "{version}");
        assert!(can_skip_music(), "this engine has set_only_speech");
    }

    #[test]
    fn the_family_is_guessed_from_the_name() {
        assert_eq!(
            Family::from_name(Path::new("ggml-parakeet-v3-q4_0.bin")),
            Family::Parakeet
        );
        assert_eq!(
            Family::from_name(Path::new("ggml-large-v3-turbo.bin")),
            Family::Whisper
        );
    }

    /// A real run, when a model and speech are given: `BLAZE_SPEECH_MODEL` and `BLAZE_SPEECH_WAV`
    /// (16 kHz mono 16-bit). Synthetic or freely licensed speech only.
    #[test]
    #[ignore = "needs a model file and a recording"]
    fn a_real_model_hears_real_words() {
        let model = std::env::var("BLAZE_SPEECH_MODEL").expect("BLAZE_SPEECH_MODEL");
        let wav =
            std::fs::read(std::env::var("BLAZE_SPEECH_WAV").expect("BLAZE_SPEECH_WAV")).unwrap();
        let samples: Vec<f32> = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();
        let path = Path::new(&model);
        install_beside_the_test();
        let gpu = std::env::var_os("BLAZE_SPEECH_GPU").is_some();
        let opening = std::time::Instant::now();
        let mut engine = Engine::open(path, Family::from_name(path), gpu).unwrap();
        eprintln!("opened in {:?} (gpu asked: {gpu})", opening.elapsed());
        engine.set_prompt(std::env::var("BLAZE_SPEECH_PROMPT").ok().as_deref());
        let piece = &samples[..samples.len().min(30 * RATE as usize)];
        let started = std::time::Instant::now();
        let words = engine
            .transcribe(piece, "en", &AtomicBool::new(false))
            .unwrap();
        let took = started.elapsed();
        let text: String = words.iter().map(|w| w.text.as_str()).collect();
        eprintln!(
            "{:?} {} words in {took:?}: {text}",
            engine.family(),
            words.len()
        );
        let again = std::time::Instant::now();
        engine
            .transcribe(piece, "en", &AtomicBool::new(false))
            .unwrap();
        eprintln!("the same piece again in {:?}", again.elapsed());
        assert!(words.len() > 20);
        assert!(words.windows(2).all(|w| w[0].start <= w[1].start));
        let cancel = AtomicBool::new(true);
        assert_eq!(
            engine.transcribe(piece, "en", &cancel),
            Err(Error::Cancelled)
        );
        if engine.multilingual() {
            let (code, p) = engine.detect(piece).unwrap();
            eprintln!("detected {code} at {p:.2}");
            assert_eq!(code, "en");
        }
    }

    /// Skip music and silence: with a Whisper model (`BLAZE_SPEECH_MODEL`), synthetic silence and chords give no words
    /// once asked, and speech (`BLAZE_SPEECH_WAV`, if given) still does. Without it Whisper wrote "Thank you." and
    /// "We'll see you next time." over exactly these (2026-12-27); that's printed, not asserted. Run it once more with
    /// `BLAZE_SPEECH_ENGINE` on a copy of the engine in a folder named with é and 中: the engine looked for the detector
    /// with fopen, which on Windows misses such a path, and Whisper then heard everything (2026-12-28).
    #[test]
    #[ignore = "needs a Whisper model file"]
    fn skipping_music_and_silence_hears_nothing_in_them() {
        let model = std::env::var("BLAZE_SPEECH_MODEL").expect("BLAZE_SPEECH_MODEL");
        let path = Path::new(&model);
        install_beside_the_test();
        let mut engine = Engine::open(path, Family::Whisper, true).unwrap();
        let silence = vec![0f32; 10 * RATE as usize];
        let chords: Vec<f32> = (0..7 * RATE as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let chord = [[220.0, 277.0, 330.0], [196.0, 247.0, 294.0]][(t * 2.0) as usize % 2];
                let tone: f32 = chord
                    .iter()
                    .map(|f| (std::f32::consts::TAU * f * t).sin())
                    .sum();
                0.15 * tone
            })
            .collect();
        let heard = |engine: &mut Engine, s: &[f32]| {
            let words = engine.transcribe(s, "en", &AtomicBool::new(false)).unwrap();
            words.iter().map(|w| w.text.as_str()).collect::<String>()
        };
        for (name, sound) in [("silence", &silence), ("chords", &chords)] {
            eprintln!("{name}, everything: {:?}", heard(&mut engine, sound));
        }
        engine.set_only_speech(true);
        for (name, sound) in [("silence", &silence), ("chords", &chords)] {
            assert_eq!(heard(&mut engine, sound), "", "{name}, only speech");
        }
        if let Ok(wav) = std::env::var("BLAZE_SPEECH_WAV") {
            let wav = std::fs::read(wav).unwrap();
            let speech: Vec<f32> = wav[44..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .take(30 * RATE as usize)
                .collect();
            let words = heard(&mut engine, &speech);
            assert!(words.split_whitespace().count() > 20, "{words}");
        }
    }

    /// The graphics-card part downloaded after the engine was loaded (Parakeet first, then Whisper Turbo) is used without a
    /// restart (review, 2026-12-28), also from a folder named with é or 中. `BLAZE_SPEECH_ENGINE`: a copy of the engine
    /// without `ggml-vulkan.dll`; `BLAZE_SPEECH_CARD`: that file, still named `ggml-vulkan.dll`, copied in after the engine
    /// has loaded; `BLAZE_SPEECH_PARAKEET` and `BLAZE_SPEECH_MODEL` (Whisper Turbo); `BLAZE_SPEECH_WAV`. On the card Turbo
    /// takes about half a second for 30 s of speech, on the processor 4 to 11 s.
    #[test]
    #[ignore = "needs models, a graphics card and a copy of the engine"]
    fn a_graphics_card_part_that_comes_later_is_used() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k}"));
        let dir = std::path::PathBuf::from(var("BLAZE_SPEECH_ENGINE"));
        let card = std::path::PathBuf::from(var("BLAZE_SPEECH_CARD"));
        let in_dir = dir.join(card.file_name().unwrap());
        let _ = std::fs::remove_file(&in_dir);
        install_beside_the_test();
        let parakeet = Path::new(&var("BLAZE_SPEECH_PARAKEET")).to_path_buf();
        drop(Engine::open(&parakeet, Family::Parakeet, false).unwrap());
        std::fs::copy(&card, &in_dir).unwrap(); // it has just been downloaded
        let wav = std::fs::read(var("BLAZE_SPEECH_WAV")).unwrap();
        let speech: Vec<f32> = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .take(30 * RATE as usize)
            .collect();
        let model = var("BLAZE_SPEECH_MODEL");
        let mut turbo = Engine::open(Path::new(&model), Family::Whisper, true).unwrap();
        turbo
            .transcribe(&speech[..RATE as usize], "en", &AtomicBool::new(false))
            .unwrap(); // warm
        let started = std::time::Instant::now();
        let words = turbo
            .transcribe(&speech, "en", &AtomicBool::new(false))
            .unwrap();
        let took = started.elapsed();
        eprintln!("{} words in {took:?}", words.len());
        drop(turbo);
        let _ = std::fs::remove_file(&in_dir);
        assert!(
            took < std::time::Duration::from_secs(3),
            "{took:?}: on the processor, not the card"
        );
    }

    /// Whether a prompt with names helps, and whether it makes up words where nobody speaks:
    /// `BLAZE_SPEECH_MODEL`, `BLAZE_SPEECH_WAV`, `BLAZE_SPEECH_PROMPT`, and `BLAZE_SPEECH_QUIET` as
    /// "from-to" seconds. Synthetic or freely licensed speech only. Prints; asserts nothing about quality.
    #[test]
    #[ignore = "needs a model file and a recording"]
    fn a_prompt_with_and_without() {
        let model = std::env::var("BLAZE_SPEECH_MODEL").expect("BLAZE_SPEECH_MODEL");
        let wav =
            std::fs::read(std::env::var("BLAZE_SPEECH_WAV").expect("BLAZE_SPEECH_WAV")).unwrap();
        let samples: Vec<f32> = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();
        let piece = &samples[..samples.len().min(30 * RATE as usize)];
        let quiet = std::env::var("BLAZE_SPEECH_QUIET").ok().and_then(|q| {
            let (a, b) = q.split_once('-')?;
            Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
        });
        install_beside_the_test();
        let path = Path::new(&model);
        let mut engine = Engine::open(path, Family::from_name(path), false).unwrap();
        let prompt = std::env::var("BLAZE_SPEECH_PROMPT").unwrap_or_default();
        for with in [false, true] {
            engine.set_prompt(with.then_some(prompt.as_str()));
            let words = engine
                .transcribe(piece, "en", &AtomicBool::new(false))
                .unwrap();
            let text: String = words.iter().map(|w| w.text.as_str()).collect();
            eprintln!("{} prompt:{text}", if with { "with" } else { "without" });
            if let Some((a, b)) = quiet {
                let inside: Vec<_> = words
                    .iter()
                    .filter(|w| (a..b).contains(&w.start.as_secs_f64()))
                    .map(|w| format!("{}@{:.1}", w.text.trim(), w.start.as_secs_f64()))
                    .collect();
                eprintln!("  words in the quiet {a}-{b} s: {inside:?}");
            }
        }
    }
}
