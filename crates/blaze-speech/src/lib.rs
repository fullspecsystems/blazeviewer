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

/// Where ggml's backend libraries are, when not beside the program (tests, a development run).
/// Call before the first [`Engine::open`]; later calls do nothing.
pub fn load_backends_from(dir: &Path) {
    #[cfg(speech_ggml)]
    if let Ok(dir) = std::ffi::CString::new(dir.to_string_lossy().as_bytes()) {
        // SAFETY: a valid C string; the shim loads once.
        unsafe { ffi::bs_load_backends(dir.as_ptr()) }
    }
    #[cfg(not(speech_ggml))]
    let _ = dir;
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

    pub type StopFn = extern "C" fn(*mut c_void) -> bool;

    extern "C" {
        pub fn bs_load_backends(dir: *const c_char);
        pub fn bs_open(path: *const c_char, kind: c_int, use_gpu: c_int) -> *mut c_void;
        pub fn bs_close(engine: *mut c_void);
        pub fn bs_multilingual(engine: *mut c_void) -> c_int;
        pub fn bs_detect(
            engine: *mut c_void,
            samples: *const c_float,
            n: c_int,
            threads: c_int,
            code: *mut c_char,
            code_len: c_int,
            p: *mut c_float,
        ) -> c_int;
        pub fn bs_run(
            engine: *mut c_void,
            samples: *const c_float,
            n: c_int,
            language: *const c_char,
            prompt: *const c_char,
            threads: c_int,
            stop: Option<StopFn>,
            stop_data: *mut c_void,
        ) -> c_int;
        pub fn bs_n_tokens(engine: *mut c_void) -> c_int;
        pub fn bs_token_at(
            engine: *mut c_void,
            i: c_int,
            len: *mut c_int,
            t0: *mut i64,
            t1: *mut i64,
            word_start: *mut c_int,
        ) -> *const c_char;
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
        unsafe { ffi::bs_close(self.raw.as_ptr()) }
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
                let raw = unsafe { ffi::bs_open(c.as_ptr(), kind, use_gpu as i32) };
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

    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
    }

    /// Whether it can tell the language from the sound (a multilingual Whisper). Parakeet v3 decides
    /// by itself without saying.
    pub fn multilingual(&self) -> bool {
        #[cfg(speech_ggml)]
        {
            // SAFETY: a live engine.
            unsafe { ffi::bs_multilingual(self.raw.as_ptr()) != 0 }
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
                ffi::bs_detect(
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
                ffi::bs_run(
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
            let n = unsafe { ffi::bs_n_tokens(self.raw.as_ptr()) };
            let mut out = Vec::with_capacity(n.max(0) as usize);
            for i in 0..n {
                let (mut len, mut t0, mut t1, mut start) = (0, 0i64, 0i64, 0);
                let p = unsafe {
                    ffi::bs_token_at(self.raw.as_ptr(), i, &mut len, &mut t0, &mut t1, &mut start)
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
