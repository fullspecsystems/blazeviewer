//! **Transcription** (task #305): words recognized in a recording, made into subtitle cues while it plays.
//! The plan is `.taskmaster/docs/transcription-plan.md`.
//!
//! The rules, each testable on its own: the boundary every engine sits behind ([`SpeechEngine`]) and
//! the sound it's given ([`SoundSource`]); [`cues`] turns words into subtitle-sized cues; [`plan`] says
//! which piece of the recording to transcribe next; [`store`] keeps what each model heard, in RAM only.
//! The job that runs an engine on its own thread is `app_core_impl/transcription.rs`.
//!
//! Nothing here touches the disk or the network. A transcript lives as long as the folder is open.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub mod catalog;
pub mod cues;
pub mod cut;
pub mod fake;
pub mod plan;
#[cfg(feature = "ffprobe")]
pub mod sound;
pub mod store;
pub mod text;

/// The sound engines are given: mono, at this rate, as `f32` from -1 to 1.
pub const RATE: u32 = 16_000;

/// A word recognized in a piece of sound. Times are from the start of the recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: Duration,
    pub end: Duration,
    /// As the engine wrote it, with the space before it and any punctuation after (`" tired,"`): a
    /// line is its words put together as they are. Languages without spaces (Chinese, Japanese) have
    /// none to add.
    pub text: String,
}

/// Why an engine couldn't transcribe a piece.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineError {
    /// The model can't be used at all (missing, damaged, not supported here). The job stops.
    Unusable(String),
    /// This piece failed. The job can go on with the next.
    Failed(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::Unusable(e) | EngineError::Failed(e) => f.write_str(e),
        }
    }
}

/// What every engine sits behind: ggml (Whisper, Parakeet) on Windows and Linux, Apple's
/// SpeechAnalyzer on the Mac (through the Mac bridge, answering on the job's thread).
pub trait SpeechEngine: Send {
    /// Which model this is, so what each model heard is kept apart (`"parakeet-tdt-0.6b-v3-q4_0"`,
    /// `"apple"`).
    fn model(&self) -> &str;

    /// The languages it takes, as BCP 47 tags (`"en"`, `"fr"`). Empty: it finds the language itself.
    fn languages(&self) -> Vec<String>;

    /// The language spoken in `sound`, and how sure the engine is of it (0 to 1). [`language`] decides
    /// with one rule for every engine.
    fn detect(&mut self, sound: &[f32]) -> Option<(String, f32)>;

    /// The words in `sound` ([`RATE`] Hz mono, which begins at `at` in the recording). Returns early,
    /// with whatever it has, once `cancel` is set.
    fn transcribe(
        &mut self,
        sound: &[f32],
        at: Duration,
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Word>, EngineError>;

    /// Names the recording is likely to have, as a sentence ("Night Ferries, by Siobhan Quigley."), so they're
    /// spelled as written. Whisper takes them as its prompt; an engine that can't use them ignores them.
    fn hint(&mut self, _names: &str) {}

    /// Hear only where somebody speaks ([`Settings::whisper_only_speech`](crate::settings::Settings::whisper_only_speech)),
    /// for what's transcribed from now on. An engine that doesn't make words up over music ignores it.
    fn only_speech(&mut self, _on: bool) {}
}

/// Where a job gets its sound: a decoder of its own, apart from the one that plays, so it can read
/// ahead (slice 2). Dropped with the job, which stops the reading.
pub trait SoundSource: Send {
    /// How long the recording is, once that's known.
    fn length(&self) -> Option<Duration>;

    /// [`RATE`] Hz mono for `[from, from + length)`: shorter at the end, empty past it.
    fn read(
        &mut self,
        from: Duration,
        length: Duration,
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String>;

    /// The names its tags give, for [`SpeechEngine::hint`].
    fn names(&self) -> Option<String> {
        None
    }
}

/// A recording's title and artist as a sentence, for an engine's hint: "Night Ferries, by Siobhan Quigley."
/// A sentence, not a list: Whisper writes the way its prompt is written, and a bare list cost it its
/// punctuation in a test (2026-12-26).
pub fn names(title: Option<&str>, artist: Option<&str>) -> Option<String> {
    fn clean(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|s| !s.is_empty())
    }
    let sentence = match (clean(title), clean(artist)) {
        (Some(t), Some(a)) => format!("{t}, by {a}"),
        (Some(one), None) | (None, Some(one)) => one.to_string(),
        (None, None) => return None,
    };
    let ends = sentence.ends_with(['.', '!', '?']);
    Some(if ends {
        sentence
    } else {
        format!("{sentence}.")
    })
}

/// How sure an engine has to be before the sound wins over the file's language tag.
pub const SURE: f32 = 0.8;

/// The language to transcribe in: one chosen in the menu always; otherwise what the sound is, when the
/// engine is sure of it (tags are often wrong); otherwise the tag; otherwise what the sound probably
/// is; and English when nothing is known.
pub fn language(
    chosen: Option<&str>,
    tag: Option<&str>,
    detected: Option<(String, f32)>,
) -> String {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        return chosen.to_string();
    }
    match (detected, tag.filter(|t| !t.is_empty())) {
        (Some((heard, sure)), _) if sure >= SURE => heard,
        (_, Some(tag)) => tag.to_string(),
        (Some((heard, _)), None) => heard,
        (None, None) => "en".into(),
    }
}

/// Samples in `time` at [`RATE`].
pub fn samples(time: Duration) -> usize {
    (time.as_secs_f64() * f64::from(RATE)).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_one_sentence() {
        let n = |t, a| names(t, a);
        assert_eq!(
            n(Some("Night Ferries"), Some("Siobhan Quigley")).as_deref(),
            Some("Night Ferries, by Siobhan Quigley.")
        );
        assert_eq!(
            n(Some("Who's There?"), None).as_deref(),
            Some("Who's There?")
        );
        assert_eq!(n(None, Some(" Siobhan ")).as_deref(), Some("Siobhan."));
        assert_eq!(n(Some(""), None), None);
    }

    #[test]
    fn the_menu_wins_then_a_sure_ear_then_the_tag() {
        let heard = |l: &str, sure: f32| Some((l.to_string(), sure));
        assert_eq!(language(Some("de"), Some("en"), heard("fr", 0.99)), "de");
        assert_eq!(
            language(None, Some("en"), heard("fr", 0.95)),
            "fr",
            "the tag was wrong"
        );
        assert_eq!(
            language(None, Some("en"), heard("fr", 0.4)),
            "en",
            "not sure enough"
        );
        assert_eq!(language(None, None, heard("fr", 0.4)), "fr");
        assert_eq!(language(None, Some("ja"), None), "ja");
        assert_eq!(language(None, None, None), "en");
    }
}
