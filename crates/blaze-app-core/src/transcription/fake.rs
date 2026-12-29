//! **Fake engines and sound** (task #305), for tests here and in the shells: an engine that answers
//! at once, late, wrongly or never, and a recording whose reads can be counted and whose end can be
//! seen. Nothing real is recognized: a fake engine "hears" one word every half second.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{EngineError, SoundSource, SpeechEngine, Word, RATE};

/// How a fake engine behaves.
#[derive(Debug, Clone, PartialEq)]
pub enum Behaviour {
    /// One word every half second of the piece, named for its time: `" w1500"` at 1.5 s.
    Answers,
    /// The same, after this long (or as soon as it's cancelled).
    Late(Duration),
    /// Words at the wrong times: before the piece, after it, overlapping, empty. A job must cope.
    Wrong,
    /// Never answers until it's cancelled.
    Never,
    /// Every piece fails.
    Fails,
    /// The model can't be used at all.
    Unusable,
}

/// A fake [`SpeechEngine`].
pub struct FakeEngine {
    pub model: String,
    pub behaviour: Behaviour,
    /// Pieces it was asked for.
    pub asked: Arc<AtomicUsize>,
    /// Pieces it saw cancelled.
    pub cancelled: Arc<AtomicUsize>,
    /// The names it was given.
    pub hinted: Arc<std::sync::Mutex<Option<String>>>,
    /// What it was told about hearing only where somebody speaks, in order.
    pub only_speech: Arc<std::sync::Mutex<Vec<bool>>>,
    /// Counted down when it's dropped, for a test of how many engines are open.
    pub alive: Option<Arc<AtomicUsize>>,
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        if let Some(alive) = &self.alive {
            alive.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl FakeEngine {
    pub fn new(model: &str, behaviour: Behaviour) -> FakeEngine {
        FakeEngine {
            model: model.into(),
            behaviour,
            asked: Arc::default(),
            cancelled: Arc::default(),
            hinted: Arc::default(),
            only_speech: Arc::default(),
            alive: None,
        }
    }

    fn words(sound: &[f32], at: Duration) -> Vec<Word> {
        let length = Duration::from_secs_f64(sound.len() as f64 / f64::from(RATE));
        let mut words = Vec::new();
        let mut t = Duration::ZERO;
        while t + Duration::from_millis(400) <= length {
            let start = at + t;
            words.push(Word {
                start,
                end: start + Duration::from_millis(400),
                text: format!(" w{}", start.as_millis()),
            });
            t += Duration::from_millis(500);
        }
        words
    }

    /// Wait `time`, or less if cancelled. True if it was.
    fn wait(&self, time: Duration, cancel: &AtomicBool) -> bool {
        let until = Instant::now() + time;
        while Instant::now() < until {
            if cancel.load(Ordering::Acquire) {
                self.cancelled.fetch_add(1, Ordering::AcqRel);
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }
}

impl SpeechEngine for FakeEngine {
    fn model(&self) -> &str {
        &self.model
    }

    fn hint(&mut self, names: &str) {
        *self.hinted.lock().unwrap_or_else(|e| e.into_inner()) = Some(names.to_string());
    }

    fn only_speech(&mut self, on: bool) {
        self.only_speech
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(on);
    }

    fn languages(&self) -> Vec<String> {
        vec!["en".into()]
    }

    fn detect(&mut self, _sound: &[f32]) -> Option<(String, f32)> {
        Some(("en".into(), 0.95))
    }

    fn transcribe(
        &mut self,
        sound: &[f32],
        at: Duration,
        _language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Word>, EngineError> {
        self.asked.fetch_add(1, Ordering::AcqRel);
        match &self.behaviour {
            Behaviour::Answers => Ok(Self::words(sound, at)),
            Behaviour::Late(time) => {
                if self.wait(*time, cancel) {
                    return Ok(Vec::new());
                }
                Ok(Self::words(sound, at))
            }
            Behaviour::Wrong => {
                let mut words = Self::words(sound, at);
                let early = Word {
                    start: at.saturating_sub(Duration::from_secs(5)),
                    end: at,
                    text: "before".into(),
                };
                let late = Word {
                    start: at + Duration::from_secs(3600),
                    end: at + Duration::from_secs(3601),
                    text: "after".into(),
                };
                let backwards = Word {
                    start: at + Duration::from_secs(1),
                    end: at,
                    text: "backwards".into(),
                };
                let empty = Word {
                    start: at,
                    end: at,
                    text: String::new(),
                };
                words.extend([early, late, backwards, empty]);
                words.reverse();
                Ok(words)
            }
            Behaviour::Never => {
                self.wait(Duration::from_secs(3600), cancel);
                Ok(Vec::new())
            }
            Behaviour::Fails => Err(EngineError::Failed("this piece failed".into())),
            Behaviour::Unusable => Err(EngineError::Unusable("no model".into())),
        }
    }
}

/// A fake recording of silence, `length` long.
pub struct FakeSound {
    pub length: Option<Duration>,
    /// It ends there, but doesn't say so beforehand, as some films.
    pub keeps_it_quiet: bool,
    /// So many reads fail before one works.
    pub lost: Arc<AtomicUsize>,
    /// Reads so far.
    pub reads: Arc<AtomicUsize>,
    /// Alive as long as this source is: `Arc::strong_count` shows whether a job still holds it.
    pub alive: Arc<()>,
    /// What its tags would say.
    pub names: Option<String>,
}

impl FakeSound {
    pub fn new(length: Duration) -> FakeSound {
        FakeSound {
            length: Some(length),
            keeps_it_quiet: false,
            lost: Arc::default(),
            reads: Arc::default(),
            alive: Arc::new(()),
            names: None,
        }
    }
}

impl SoundSource for FakeSound {
    fn length(&self) -> Option<Duration> {
        self.length.filter(|_| !self.keeps_it_quiet)
    }

    fn names(&self) -> Option<String> {
        self.names.clone()
    }

    fn read(
        &mut self,
        from: Duration,
        length: Duration,
        _cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        let less = |n: usize| n.checked_sub(1);
        let lost = (self.lost).fetch_update(Ordering::AcqRel, Ordering::Acquire, less);
        if lost.is_ok() {
            return Err("nothing came".into());
        }
        let end = self.length.unwrap_or(Duration::MAX);
        let to = (from + length).min(end);
        Ok(vec![0.0; super::samples(to.saturating_sub(from))])
    }
}
