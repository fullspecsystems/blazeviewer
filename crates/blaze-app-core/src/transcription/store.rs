//! **What each model heard** (task #305), in RAM only.
//!
//! A transcript belongs to one recording, one of its audio tracks, a language and a model, so two
//! models can be compared, and going back to one is instant. The words are kept by their time, with
//! the spans that have been transcribed. Nothing here is ever written to disk; it's dropped when the
//! folder is left, and the oldest go first when there are too many.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use super::plan::Spans;
use super::Word;
use crate::cues::CueTrack;

/// Which transcript: the recording (its place in the deck, in that deck), its audio track, the
/// language and the model.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub item: usize,
    pub deck_gen: u64,
    /// The audio stream, when the recording has several; `None` for the default.
    pub track: Option<usize>,
    pub language: String,
    pub model: String,
}

fn next_version() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// One recording's words, as far as they've been heard.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    words: Vec<Word>,
    done: Spans,
    /// Another one with every change, so the page and the cues are made again only when needed. 0 is an empty one, and
    /// no two transcripts have the same: whoever goes back to another language sees its words.
    version: u64,
    /// Made when somebody asks, and again after a change: a song's card asks with every frame.
    cues: OnceLock<CueTrack>,
}

impl Transcript {
    /// The words of the piece `[from, to)`. Words that start outside it are another piece's.
    pub fn add(&mut self, from: Duration, to: Duration, words: Vec<Word>) {
        self.words.retain(|w| w.start < from || w.start >= to);
        self.words.extend(
            words
                .into_iter()
                .filter(|w| w.start >= from && w.start < to),
        );
        self.words.sort_by_key(|w| w.start);
        self.done.add(from, to);
        self.version = next_version();
        self.cues = OnceLock::new();
    }

    pub fn words(&self) -> &[Word] {
        &self.words
    }

    pub fn done(&self) -> &Spans {
        &self.done
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// The cues, for the subtitle engine and for a song's card.
    pub fn cue_track(&self) -> &CueTrack {
        let make = || CueTrack::from_cues(super::cues::cues(&self.words));
        self.cues.get_or_init(make)
    }
}

/// Every transcript of the open folder.
#[derive(Debug, Default)]
pub struct Store {
    transcripts: HashMap<Key, (Transcript, u64)>,
    used: u64,
}

/// How many transcripts are kept before the one used longest ago goes.
pub const KEPT: usize = 32;

impl Store {
    /// Whether anything has been heard of this item, in any language or with any model.
    pub fn has(&self, item: usize, deck_gen: u64) -> bool {
        let of_it = |key: &Key| key.item == item && key.deck_gen == deck_gen;
        self.transcripts.keys().any(of_it)
    }

    pub fn get(&self, key: &Key) -> Option<&Transcript> {
        self.transcripts.get(key).map(|(t, _)| t)
    }

    /// The transcript for `key`, made if it's new. The oldest goes past [`KEPT`].
    pub fn entry(&mut self, key: &Key) -> &mut Transcript {
        self.used += 1;
        let used = self.used;
        if !self.transcripts.contains_key(key) && self.transcripts.len() >= KEPT {
            let oldest = self
                .transcripts
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.transcripts.remove(&oldest);
            }
        }
        let slot = self.transcripts.entry(key.clone()).or_default();
        slot.1 = used;
        &mut slot.0
    }

    /// Everything, as when the folder is left.
    pub fn clear(&mut self) {
        self.transcripts.clear();
    }

    pub fn len(&self) -> usize {
        self.transcripts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.transcripts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn word(at: u64, text: &str) -> Word {
        Word {
            start: s(at),
            end: s(at) + Duration::from_millis(400),
            text: text.into(),
        }
    }

    fn key(model: &str) -> Key {
        Key {
            item: 3,
            deck_gen: 1,
            track: None,
            language: "en".into(),
            model: model.into(),
        }
    }

    #[test]
    fn pieces_add_up_and_a_piece_done_again_replaces_its_words() {
        let mut t = Transcript::default();
        t.add(
            s(0),
            s(10),
            vec![word(1, "one"), word(9, "nine"), word(12, "stray")],
        );
        t.add(s(10), s(20), vec![word(11, "eleven")]);
        let texts: Vec<&str> = t.words().iter().map(|w| w.text.as_str()).collect();
        assert_eq!(
            texts,
            ["one", "nine", "eleven"],
            "a word outside its piece is dropped"
        );
        assert_eq!(t.done().as_slice(), &[(s(0), s(20))]);
        t.add(s(0), s(10), vec![word(2, "two")]);
        let texts: Vec<&str> = t.words().iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["two", "eleven"]);
        assert!(!t.cue_track().is_empty());
    }

    #[test]
    fn two_models_are_kept_apart() {
        let mut store = Store::default();
        store
            .entry(&key("a"))
            .add(s(0), s(5), vec![word(1, "alpha")]);
        store
            .entry(&key("b"))
            .add(s(0), s(5), vec![word(1, "beta")]);
        assert_eq!(store.get(&key("a")).unwrap().words()[0].text, "alpha");
        assert_eq!(store.get(&key("b")).unwrap().words()[0].text, "beta");
    }

    #[test]
    fn the_one_used_longest_ago_goes_first() {
        let mut store = Store::default();
        for i in 0..KEPT {
            store.entry(&Key {
                item: i,
                ..key("a")
            });
        }
        store.entry(&Key {
            item: 0,
            ..key("a")
        }); // used again
        store.entry(&Key {
            item: 999,
            ..key("a")
        });
        assert_eq!(store.len(), KEPT);
        assert!(store
            .get(&Key {
                item: 0,
                ..key("a")
            })
            .is_some());
        assert!(store
            .get(&Key {
                item: 1,
                ..key("a")
            })
            .is_none());
    }
}
