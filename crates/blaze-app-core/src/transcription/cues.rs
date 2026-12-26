//! **From words to cues** (task #305): subtitle-sized pieces of what was said.
//!
//! Engines give words, or sentences that can last 25 s (Apple's). A cue ends at whichever comes
//! first: the end of a sentence, a pause, two lines of [`LINE`] characters, or [`LONGEST`]. It's shown
//! for at least [`SHORTEST`], a moment past its last word, and never into the next cue.

use std::time::Duration;

use super::Word;
use crate::cues::SubtitleCue;

/// The longest line, in characters.
pub const LINE: usize = 42;
/// How long a cue may last.
pub const LONGEST: Duration = Duration::from_secs(7);
/// How short a cue may be shown.
pub const SHORTEST: Duration = Duration::from_secs(1);
/// A pause this long starts a new cue.
pub const PAUSE: Duration = Duration::from_millis(600);
/// How long a cue stays after its last word.
pub const LINGER: Duration = Duration::from_millis(300);

/// The cues for `words`, which are in order of their start.
pub fn cues(words: &[Word]) -> Vec<SubtitleCue> {
    let mut groups: Vec<Vec<&Word>> = Vec::new();
    for word in words.iter().filter(|w| !w.text.trim().is_empty()) {
        let starts_new = match groups.last() {
            None => true,
            Some(group) => {
                let first = group[0];
                let last = group[group.len() - 1];
                let pause = word.start.saturating_sub(last.end) >= PAUSE;
                let sentence = ends_sentence(&last.text);
                let too_long = word.end.saturating_sub(first.start) > LONGEST;
                let mut text: Vec<&str> = group.iter().map(|w| w.text.as_str()).collect();
                text.push(&word.text);
                pause || sentence || too_long || lines(&text).len() > 2
            }
        };
        if starts_new {
            groups.push(vec![word]);
        } else if let Some(group) = groups.last_mut() {
            group.push(word);
        }
    }
    let mut out: Vec<SubtitleCue> = Vec::with_capacity(groups.len());
    for (i, group) in groups.iter().enumerate() {
        let start = group[0].start;
        let spoken = group[group.len() - 1].end.max(start);
        let mut end = (spoken + LINGER).max(start + SHORTEST);
        if let Some(next) = groups.get(i + 1) {
            end = end.min(next[0].start).max(start + Duration::from_millis(1));
        }
        let text: Vec<&str> = group.iter().map(|w| w.text.as_str()).collect();
        out.push(SubtitleCue {
            start,
            end,
            lines: lines(&text),
            forced: false,
            source_order: i,
        });
    }
    out
}

/// Whether a word ends a sentence ("tired." "pegs?" "said!" "so…" "了。").
fn ends_sentence(word: &str) -> bool {
    let word = word
        .trim_end()
        .trim_end_matches(['"', '\'', ')', '”', '’', '」']);
    if word.ends_with(['。', '？', '！']) {
        return true;
    }
    word.ends_with(['.', '?', '!', '…'])
}

/// The words put together as they are (each keeps the space before it), wrapped into lines of at
/// most [`LINE`] characters; a longer word has a line to itself. A line starts without a space.
fn lines(words: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in words {
        match out.last_mut() {
            Some(line) if line.chars().count() + word.trim_end().chars().count() <= LINE => {
                line.push_str(word);
            }
            _ => out.push(word.trim_start().to_string()),
        }
    }
    out.into_iter()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Words of `text`, one every 300 ms from `at`, each 250 ms long.
    fn said(at: u64, text: &str) -> Vec<Word> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, w)| Word {
                start: ms(at + 300 * i as u64),
                end: ms(at + 300 * i as u64 + 250),
                text: format!(" {w}"),
            })
            .collect()
    }

    #[test]
    fn a_sentence_is_a_cue_and_the_next_starts_a_new_one() {
        let words = said(0, "Alice was tired. She looked at the book.");
        let cues = cues(&words);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].lines, vec!["Alice was tired."]);
        assert_eq!(cues[1].lines, vec!["She looked at the book."]);
        assert_eq!(cues[0].start, ms(0));
        assert_eq!(cues[1].start, ms(900));
        assert!(cues[0].end <= cues[1].start, "never into the next cue");
    }

    #[test]
    fn a_pause_starts_a_new_cue() {
        let mut words = said(0, "once upon a time");
        words.extend(said(2_000, "there was a king"));
        let cues = cues(&words);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[1].start, ms(2_000));
    }

    #[test]
    fn at_most_two_lines_of_42_characters() {
        let text = "the quick brown fox jumps over the lazy dog and then it runs far away into the woods where nobody can find it";
        let cues = cues(&said(0, text));
        assert!(cues.len() >= 2, "{cues:?}");
        for c in &cues {
            assert!(c.lines.len() <= 2, "{:?}", c.lines);
            assert!(
                c.lines.iter().all(|l| l.chars().count() <= LINE),
                "{:?}",
                c.lines
            );
        }
        let all: Vec<String> = cues.iter().flat_map(|c| c.lines.clone()).collect();
        assert_eq!(all.join(" "), text, "nothing lost or repeated");
    }

    #[test]
    fn no_cue_lasts_more_than_seven_seconds() {
        // A slow speaker: a word every 900 ms, no punctuation, no pauses over 0.6 s.
        let words: Vec<Word> = (0..20)
            .map(|i| Word {
                start: ms(900 * i),
                end: ms(900 * i + 600),
                text: "la".into(),
            })
            .collect();
        for c in cues(&words) {
            assert!(c.end - c.start <= LONGEST + LINGER, "{c:?}");
        }
    }

    #[test]
    fn a_single_short_word_stays_up_for_a_second() {
        let cues = cues(&said(5_000, "Yes."));
        assert_eq!(cues[0].start, ms(5_000));
        assert_eq!(cues[0].end, ms(6_000));
    }

    #[test]
    fn words_without_spaces_are_put_together_as_they_are() {
        // Chinese has no spaces to add; each "word" is what the engine gave.
        let words: Vec<Word> = ["我们", "今天", "去", "公园。", "好的"]
            .iter()
            .enumerate()
            .map(|(i, w)| Word {
                start: ms(300 * i as u64),
                end: ms(300 * i as u64 + 250),
                text: (*w).into(),
            })
            .collect();
        let cues = cues(&words);
        assert_eq!(cues[0].lines, vec!["我们今天去公园。"]);
        assert_eq!(cues[1].lines, vec!["好的"]);
    }

    #[test]
    fn nothing_from_nothing() {
        assert!(cues(&[]).is_empty());
        let blank = vec![Word {
            start: ms(0),
            end: ms(100),
            text: "  ".into(),
        }];
        assert!(cues(&blank).is_empty());
    }
}
