//! **A transcript to read** (task #293): the words of a recording as sentences in paragraphs, with its
//! chapters as headings. The Transcript tab shows it, and a click on any word goes there.
//!
//! There's one layout for a podcast, a lecture and a film (the owner, 2026-12-26). It comes from what an engine
//! heard ([`Page::of_words`]) or from a film's own text subtitles ([`Page::of_cues`]), which need no engine.

use std::time::Duration;

use blaze_decode::chapters::Chapter;

use super::plan::Spans;
use super::Word;
use crate::cues::SubtitleCue;
use crate::speakers::Turn;

/// After a sentence, someone who's silent for this long begins a new paragraph.
const BREATH: Duration = Duration::from_millis(1200);
/// So does anyone after this long, even in the middle of a sentence.
const SILENCE: Duration = Duration::from_secs(4);
/// A paragraph of this many letters ends with the next sentence that has a short pause after it.
const LONG: usize = 450;
const SHORT_PAUSE: Duration = Duration::from_millis(450);
/// And one of this many ends with the next sentence.
const TOO_LONG: usize = 800;
/// How long before its mark a chapter may begin, and how long after it a sentence may still go on.
const NEAR: Duration = Duration::from_millis(500);
const LATE: Duration = Duration::from_secs(4);
/// Some models write no full stops. Then a sentence ends at a pause, or at last after a word.
const UNENDING: usize = 240;

/// Where a word begins in its sentence's text, with the space before it, in bytes. And when it's said.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub offset: usize,
    pub at: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub start: Duration,
    pub end: Duration,
    /// With the space before it, unless it's the paragraph's first: a paragraph is its sentences put
    /// together as they are.
    pub text: String,
    /// One for each word, in order.
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    /// The chapter that begins here, as its place in the list.
    pub chapter: Option<usize>,
    /// Who says it, when speakers are told apart ([`crate::speakers`]).
    pub voice: Option<usize>,
    pub sentences: Vec<Sentence>,
}

impl Paragraph {
    pub fn start(&self) -> Duration {
        self.sentences[0].start
    }

    pub fn text(&self) -> String {
        self.sentences.iter().map(|s| s.text.as_str()).collect()
    }

    /// When the word at `offset` bytes into [`text`](Self::text) is said.
    pub fn time_at(&self, offset: usize) -> Duration {
        let mut from = 0;
        for sentence in &self.sentences {
            if offset < from + sentence.text.len() {
                let marks = &sentence.marks;
                let after = marks.partition_point(|m| from + m.offset <= offset);
                return marks[after.saturating_sub(1)].at;
            }
            from += sentence.text.len();
        }
        let last = self.sentences.last().and_then(|s| s.marks.last());
        last.map_or(Duration::ZERO, |m| m.at)
    }
}

/// Where a search found something, in bytes of the paragraph's text.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub paragraph: usize,
    pub from: usize,
    pub to: usize,
    pub at: Duration,
}

/// A place in a list of them, with a little of what's said around it.
#[derive(Debug, Clone, PartialEq)]
pub struct Excerpt {
    /// The chapter it's in, unless the one before is in there too.
    pub chapter: Option<usize>,
    pub at: Duration,
    pub before: String,
    pub hit: String,
    pub after: String,
}

/// How many letters of a sentence an excerpt has before the place, and after it.
const BEFORE: usize = 24;
const AFTER: usize = 80;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub paragraphs: Vec<Paragraph>,
}

/// A word on its way into the text.
struct Piece {
    start: Duration,
    end: Duration,
    text: String,
    /// Someone else speaks from here on, as the subtitles say.
    other_voice: bool,
    voice: Option<usize>,
    /// What's between it and the one before hasn't been transcribed.
    after_gap: bool,
}

impl Page {
    /// From what an engine heard. `done` is what has been transcribed so far: what's missing in between
    /// divides paragraphs.
    pub fn of_words(words: &[Word], done: &Spans, chapters: &[Chapter]) -> Page {
        Page::of_talk(words, done, chapters, &[])
    }

    /// The same, with a new paragraph when somebody else speaks. `turns`: who speaks when.
    pub fn of_talk(words: &[Word], done: &Spans, chapters: &[Chapter], turns: &[Turn]) -> Page {
        let mut before = None;
        let voices = crate::speakers::of_words(words, turns);
        let pieces = words.iter().zip(voices);
        let pieces = pieces.filter(|(w, _)| !w.text.trim().is_empty());
        let mut spoke = None;
        let pieces = pieces.map(|(w, voice)| {
            let after_gap = before
                .replace(w.end)
                .is_some_and(|b| b < w.start && !done.covers(b, w.start));
            Piece {
                start: w.start,
                end: w.end.max(w.start),
                text: w.text.clone(),
                other_voice: std::mem::replace(&mut spoke, voice) != voice,
                voice,
                after_gap,
            }
        });
        Page::of(pieces, chapters)
    }

    /// From text subtitles, in order. They say when a line begins and ends, and its words are spread over
    /// that by their length.
    pub fn of_cues(cues: &[SubtitleCue], chapters: &[Chapter]) -> Page {
        let mut pieces = Vec::new();
        let mut last_line = String::new();
        for cue in cues {
            // Captions that roll up repeat the line above.
            let repeats = cue.lines.first().is_some_and(|l| *l == last_line);
            let lines = &cue.lines[usize::from(repeats)..];
            let all: usize = lines.iter().map(|l| l.chars().count() + 1).sum();
            let long = cue.end.saturating_sub(cue.start);
            let mut done = 0;
            for line in lines {
                let voice = line.trim_start().starts_with(['-', '–', '—']);
                let line = line.trim_start().trim_start_matches(['-', '–', '—']);
                for (i, word) in line.split_whitespace().enumerate() {
                    let letters = word.chars().count() + 1;
                    let time = |n: usize| cue.start + long.mul_f64(n as f64 / all.max(1) as f64);
                    pieces.push(Piece {
                        start: time(done),
                        end: time(done + letters),
                        text: format!(" {word}"),
                        other_voice: voice && i == 0,
                        voice: None,
                        after_gap: false,
                    });
                    done += letters;
                }
            }
            if let Some(line) = cue.lines.last() {
                last_line.clone_from(line);
            }
        }
        Page::of(pieces.into_iter(), chapters)
    }

    /// The words of a karaoke song: a sentence for each line, on a line of its own, and a paragraph for each verse. The disc doesn't say where a verse ends. A pause does, and so
    /// does the next screen, unless only one line of it was new.
    pub fn of_lyrics(lines: &[crate::karaoke_lyrics::SungLine]) -> Page {
        let mut paragraphs: Vec<Paragraph> = Vec::new();
        let (mut screen, mut heard) = (0, Duration::ZERO);
        for line in lines {
            let last = paragraphs.last_mut().filter(|p| {
                let next_screen = line.screen != screen && p.sentences.len() > 1;
                !next_screen && line.start().saturating_sub(heard) < SILENCE
            });
            let begins = if last.is_some() { "\n" } else { "" };
            let mut sentence = Sentence {
                start: line.start(),
                end: line.end,
                text: String::new(),
                marks: Vec::new(),
            };
            for (i, word) in line.words.iter().enumerate() {
                sentence.marks.push(Mark {
                    offset: sentence.text.len(),
                    at: word.at,
                });
                sentence.text.push_str(if i == 0 { begins } else { " " });
                sentence.text.push_str(&word.text);
            }
            match last {
                Some(paragraph) => paragraph.sentences.push(sentence),
                None => paragraphs.push(Paragraph {
                    chapter: None,
                    voice: None,
                    sentences: vec![sentence],
                }),
            }
            (screen, heard) = (line.screen, heard.max(line.end));
        }
        Page { paragraphs }
    }

    fn of(pieces: impl Iterator<Item = Piece>, chapters: &[Chapter]) -> Page {
        // One chapter for all of it isn't worth a heading.
        let chapters = if chapters.len() > 1 { chapters } else { &[] };
        let mut paragraphs: Vec<Paragraph> = Vec::new();
        let mut pieces = pieces.peekable();
        let mut next_chapter = 0;
        // The end of the last word, whether it ended a sentence, and how long the paragraph is.
        let (mut heard, mut ended, mut letters) = (Duration::ZERO, true, 0);
        while let Some(piece) = pieces.next() {
            let pause = piece.start.saturating_sub(heard);
            // Chapters are often marked by hand, a little early or late. So one begins with the sentence that's
            // about there, and only cuts one that goes on for long.
            let coming = &chapters[next_chapter..];
            let near = if ended { NEAR } else { Duration::ZERO };
            let mut begun = coming.partition_point(|c| c.start <= piece.start + near);
            if begun > 0 && !ended && piece.start < coming[0].start + LATE {
                begun = 0;
            }
            let chapter = (begun > 0).then(|| next_chapter + begun - 1);
            next_chapter += begun;
            let new_paragraph = paragraphs.is_empty()
                || chapter.is_some()
                || piece.other_voice
                || piece.after_gap
                || pause >= SILENCE
                || ended
                    && (pause >= BREATH
                        || letters >= LONG && pause >= SHORT_PAUSE
                        || letters >= TOO_LONG);
            if new_paragraph {
                paragraphs.push(Paragraph {
                    chapter,
                    voice: piece.voice,
                    sentences: Vec::new(),
                });
                letters = 0;
            }
            let sentences = &mut paragraphs.last_mut().expect("just made").sentences;
            let long = sentences.last().map_or(0, |s| s.text.len());
            let runs_on = long >= UNENDING && pause >= SHORT_PAUSE || long >= 2 * UNENDING;
            let text = match new_paragraph {
                true => piece.text.trim_start(),
                false => &piece.text,
            };
            if new_paragraph || ended || runs_on {
                sentences.push(Sentence {
                    start: piece.start,
                    end: piece.end,
                    text: String::new(),
                    marks: Vec::new(),
                });
            }
            let sentence = sentences.last_mut().expect("just made");
            sentence.marks.push(Mark {
                offset: sentence.text.len(),
                at: piece.start,
            });
            sentence.text.push_str(text.trim_end());
            sentence.end = sentence.end.max(piece.end);
            letters += text.chars().count();
            heard = heard.max(piece.end);
            ended = ends_sentence(&piece.text, pieces.peek().map(|p| p.text.as_str()));
        }
        Page { paragraphs }
    }

    pub fn is_empty(&self) -> bool {
        self.paragraphs.is_empty()
    }

    /// The sentence that's spoken at `time`, or the last one before: its paragraph and its place in there.
    pub fn at(&self, time: Duration) -> Option<(usize, usize)> {
        let paragraph = self.paragraphs.partition_point(|p| p.start() <= time);
        let paragraph = paragraph.checked_sub(1)?;
        let sentences = &self.paragraphs[paragraph].sentences;
        let sentence = sentences.partition_point(|s| s.start <= time);
        Some((paragraph, sentence.saturating_sub(1)))
    }

    /// When the sentence after `time` begins.
    pub fn next_after(&self, time: Duration) -> Option<Duration> {
        let next = self.paragraphs.partition_point(|p| p.start() <= time);
        let here = next.checked_sub(1).map(|p| &self.paragraphs[p].sentences);
        let sentence = here.and_then(|s| s.iter().map(|s| s.start).find(|s| *s > time));
        sentence.or_else(|| Some(self.paragraphs.get(next)?.start()))
    }

    /// Every place where `what` is said. Capitals and the kind of apostrophe don't matter.
    pub fn find(&self, what: &str) -> Vec<Place> {
        let same = |c: char| match c {
            '’' | '‘' => '\'',
            '\u{a0}' => ' ',
            c => c,
        };
        let fold = |text: &str| -> Vec<(char, usize)> {
            let letters = text.char_indices();
            letters
                .flat_map(|(i, c)| c.to_lowercase().map(move |c| (same(c), i)))
                .collect()
        };
        let wanted: Vec<char> = fold(what.trim()).into_iter().map(|(c, _)| c).collect();
        let mut places = Vec::new();
        if wanted.is_empty() {
            return places;
        }
        for (paragraph, p) in self.paragraphs.iter().enumerate() {
            let text = p.text();
            let letters = fold(&text);
            let mut i = 0;
            while i + wanted.len() <= letters.len() {
                let here = &letters[i..i + wanted.len()];
                if !here.iter().map(|l| l.0).eq(wanted.iter().copied()) {
                    i += 1;
                    continue;
                }
                let from = here[0].1;
                i += wanted.len();
                places.push(Place {
                    paragraph,
                    from,
                    to: letters.get(i).map_or(text.len(), |l| l.1),
                    at: p.time_at(from),
                });
            }
        }
        places
    }

    /// The places as a list to choose from.
    pub fn excerpts(&self, places: &[Place]) -> Vec<Excerpt> {
        let mut chapter = None;
        let mut next = 0;
        let mut excerpts = Vec::with_capacity(places.len());
        for place in places {
            let begun = self.paragraphs[next..=place.paragraph].iter();
            let another = begun.filter_map(|p| p.chapter).next_back();
            next = place.paragraph + 1;
            // The first place in a chapter has its heading.
            let heading = another.filter(|c| Some(*c) != chapter);
            chapter = another.or(chapter);
            let paragraph = &self.paragraphs[place.paragraph];
            let (mut from, mut to) = (0, 0);
            for sentence in &paragraph.sentences {
                (from, to) = (to, to + sentence.text.len());
                if place.from < to {
                    break;
                }
            }
            let text = paragraph.text();
            let before = text[from..place.from].trim_start();
            // From the beginning of a word, unless that's far.
            let before = match before.char_indices().rev().nth(BEFORE) {
                Some((i, _)) => {
                    let short = &before[i..];
                    let word = short.find(' ').map_or(0, |space| space + 1);
                    format!("…{}", &short[word..])
                }
                None => before.to_string(),
            };
            let after = &text[place.to..to.max(place.to)];
            excerpts.push(Excerpt {
                chapter: heading,
                at: place.at,
                before,
                hit: text[place.from..place.to].to_string(),
                after: after.chars().take(AFTER).collect(),
            });
        }
        excerpts
    }

    /// All of it as plain text, for Copy: headings, names and times on lines of their own.
    pub fn to_text(&self, chapters: &[Chapter], name: &dyn Fn(usize) -> String) -> String {
        let mut all = String::new();
        for p in &self.paragraphs {
            if !all.is_empty() {
                all.push('\n');
            }
            if let Some(chapter) = p.chapter.and_then(|c| chapters.get(c)) {
                all += &format!("{}\n", chapter.title);
            }
            let time = crate::video::format_video_duration(p.start());
            let who = p.voice.map_or(String::new(), |v| format!("{}, ", name(v)));
            all += &format!("{who}{time}\n{}\n", p.text());
        }
        all
    }
}

/// Whether `word` is the last of a sentence, as far as it and the `next` one show. "Dr. Lee" and "at 3.
/// something" go on.
pub fn ends_sentence(word: &str, next: Option<&str>) -> bool {
    let closing = ['"', '\'', ')', '”', '’', '»', '」'];
    let word = word.trim().trim_end_matches(closing);
    if word.ends_with(['。', '？', '！', '?', '!']) {
        return true;
    }
    if !word.ends_with(['.', '…']) {
        return false;
    }
    let opening = ['"', '\'', '(', '“', '‘', '«', '¿', '¡'];
    let aside = next.is_some_and(|n| n.trim_start().starts_with(['(', '[', '♪']));
    let next = next.map(|n| n.trim().trim_start_matches(opening));
    // "(door slams)" is something of its own, though it begins small.
    if !aside && next.is_some_and(|n| n.starts_with(char::is_lowercase)) {
        return false;
    }
    const SHORTENED: &[&str] = &[
        "mr", "mrs", "ms", "dr", "prof", "st", "jr", "sr", "vs", "no", "gen", "sen", "rep", "gov",
        "sgt", "capt", "lt", "mme", "mlle", "hr", "fr", "bzw", "z.b", "d.h", "e.g", "i.e",
    ];
    let bare = word.trim_end_matches(['.', '…']);
    let bare = bare.trim_start_matches(opening).to_lowercase();
    // "J. K. Rowling", but "Plan B." only where nothing follows.
    let initial = bare.chars().count() == 1 && bare.chars().all(char::is_alphabetic);
    let shortened = SHORTENED.contains(&bare.as_str()) || initial && bare != "i";
    !(shortened && next.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Words of `text`, one every 300 ms. `~` is a second and a half of silence, and `~~~~` six.
    fn said(text: &str) -> Vec<Word> {
        let mut at = 0;
        let mut words = Vec::new();
        for w in text.split_whitespace() {
            if w.starts_with('~') {
                at += 1500 * w.len() as u64;
                continue;
            }
            words.push(Word {
                start: ms(at),
                end: ms(at + 250),
                text: format!(" {w}"),
            });
            at += 300;
        }
        words
    }

    fn all() -> Spans {
        let mut done = Spans::default();
        done.add(ms(0), ms(1 << 40));
        done
    }

    fn page(text: &str) -> Page {
        Page::of_words(&said(text), &all(), &[])
    }

    fn texts(page: &Page) -> Vec<String> {
        page.paragraphs.iter().map(Paragraph::text).collect()
    }

    #[test]
    fn a_pause_after_a_sentence_begins_a_paragraph() {
        let p =
            page("It was sealed. We opened it. ~ The other half took ~ three weeks. ~~~~ And then");
        assert_eq!(
            texts(&p),
            [
                "It was sealed. We opened it.",
                "The other half took three weeks.",
                "And then"
            ]
        );
        assert_eq!(p.paragraphs[0].sentences.len(), 2);
        assert_eq!(p.paragraphs[0].sentences[1].text, " We opened it.");
        assert_eq!(p.paragraphs[1].start(), ms(6 * 300 + 1500));
        assert!(page("").is_empty() && page("  ").is_empty());
    }

    #[test]
    fn someone_who_never_pauses_gets_paragraphs_too() {
        let p = page(&"This is a sentence with exactly nine words in it. ".repeat(60));
        let long: Vec<usize> = texts(&p).iter().map(String::len).collect();
        assert!(long.iter().all(|l| *l <= TOO_LONG + 60), "{long:?}");
        assert!(long.len() == 4, "{long:?}");
        // And one that writes no full stops still has something to click.
        let p = page(&"and so on ".repeat(300));
        assert_eq!(p.paragraphs.len(), 1);
        let sentences = &p.paragraphs[0].sentences;
        assert!(sentences.iter().all(|s| s.text.len() <= 2 * UNENDING + 10));
    }

    #[test]
    fn every_word_knows_its_time() {
        let p = page("It was sealed. We opened it. ~ Then we read it.");
        let first = &p.paragraphs[0];
        let word = |w: &str| first.time_at(first.text().find(w).unwrap());
        assert_eq!(
            (word("It"), word("sealed"), word("opened")),
            (ms(0), ms(600), ms(1200))
        );
        // In the middle of a word, on the space before it, and past the end.
        assert_eq!(first.time_at("It was sea".len()), ms(600));
        assert_eq!(first.time_at("It was".len()), ms(600));
        assert_eq!(first.time_at(1000), ms(1500));
        assert_eq!(p.at(ms(0)), Some((0, 0)));
        assert_eq!(p.at(ms(1000)), Some((0, 1)));
        assert_eq!(
            p.at(ms(2500)),
            Some((0, 1)),
            "in the pause, it's the last one"
        );
        assert_eq!(p.at(ms(90_000)), Some((1, 0)));
        assert_eq!(
            p.next_after(ms(100)),
            Some(p.paragraphs[0].sentences[1].start)
        );
        assert_eq!(p.next_after(ms(1_500)), Some(p.paragraphs[1].start()));
        assert_eq!(p.next_after(ms(90_000)), None);
        assert_eq!(
            Page::of_words(&said("~ Late."), &all(), &[]).at(ms(100)),
            None
        );
    }

    #[test]
    fn chapters_are_headings() {
        let chapters = [
            (0, "Welcome"),
            (900, "Half a Word"),
            (1000, "The Manual"),
            (90_000, "Letters"),
        ];
        let chapters = chapters.map(|(at, title)| Chapter::new(ms(at), title));
        let words = said("Hello and welcome. It was still sealed.");
        let p = Page::of_words(&words, &all(), &chapters);
        assert_eq!(texts(&p), ["Hello and welcome.", "It was still sealed."]);
        let begins: Vec<_> = p.paragraphs.iter().map(|p| p.chapter).collect();
        assert_eq!(
            begins,
            [Some(0), Some(2)],
            "nothing is said in the second, and the last isn't there yet"
        );
        assert_eq!(
            p.to_text(&chapters, &|_| unreachable!()),
            "Welcome\n0:00\nHello and welcome.\n\nThe Manual\n0:01\nIt was still sealed.\n"
        );
        // Marked in the middle of a sentence: it waits for the next one, unless that's far away.
        let late = [(0, "Welcome"), (550, "The Manual")].map(|(at, t)| Chapter::new(ms(at), t));
        let p = Page::of_words(&words, &all(), &late);
        assert_eq!(texts(&p), ["Hello and welcome.", "It was still sealed."]);
        let endless = said(&"and so on ".repeat(20));
        let p = Page::of_words(&endless, &all(), &late);
        assert_eq!(p.paragraphs.len(), 2);
        assert!(p.paragraphs[1].start() < ms(550) + LATE + ms(301));
        let one = Page::of_words(&words, &all(), &chapters[..1]);
        assert_eq!(one.paragraphs[0].chapter, None);
    }

    #[test]
    fn what_hasnt_been_transcribed_yet_divides_it() {
        let mut words = said("Hello and");
        words.push(Word {
            start: ms(2_000),
            end: ms(2_200),
            text: " opened".into(),
        });
        let mut done = Spans::default();
        done.add(ms(0), ms(800));
        done.add(ms(1_900), ms(9_000));
        assert_eq!(
            texts(&Page::of_words(&words, &done, &[])),
            ["Hello and", "opened"]
        );
        assert_eq!(
            texts(&Page::of_words(&words, &all(), &[])),
            ["Hello and opened"]
        );
    }

    fn cue(start: u64, end: u64, lines: &[&str]) -> SubtitleCue {
        SubtitleCue {
            start: ms(start),
            end: ms(end),
            lines: lines.iter().map(|l| l.to_string()).collect(),
            forced: false,
            source_order: 0,
        }
    }

    #[test]
    fn a_films_own_subtitles_read_the_same_way() {
        let p = Page::of_cues(
            &[
                cue(
                    1_000,
                    3_000,
                    &["I told you the ferry", "wouldn't wait for us."],
                ),
                cue(3_100, 4_000, &["It's still there."]),
                cue(9_000, 11_000, &["- Return?", "- No. Just one way."]),
            ],
            &[],
        );
        assert_eq!(
            texts(&p),
            [
                "I told you the ferry wouldn't wait for us. It's still there.",
                "Return?",
                "No. Just one way."
            ]
        );
        let first = &p.paragraphs[0];
        let wait = first.time_at(first.text().find("wait").unwrap());
        assert!(wait > ms(2_000) && wait < ms(3_000), "{wait:?}");
        assert_eq!(p.at(ms(3_500)), Some((0, 1)));
    }

    #[test]
    fn captions_that_roll_up_are_said_once() {
        let p = Page::of_cues(
            &[
                cue(0, 2_000, &["so the first thing"]),
                cue(2_000, 4_000, &["so the first thing", "we noticed was that"]),
                cue(4_000, 6_000, &["we noticed was that", "nobody had read it"]),
            ],
            &[],
        );
        assert_eq!(
            texts(&p),
            ["so the first thing we noticed was that nobody had read it"]
        );
    }

    #[test]
    fn searching() {
        let p = page("The Manual was sealed. It’s MY manual. ~ Nobody's manuals");
        let found = |what: &str| {
            let places = p.find(what);
            let text = |f: &Place| p.paragraphs[f.paragraph].text()[f.from..f.to].to_string();
            places.iter().map(|f| (text(f), f.at)).collect::<Vec<_>>()
        };
        let manual = |s: &str, at| (s.to_string(), ms(at));
        assert_eq!(
            found("manual"),
            [
                manual("Manual", 300),
                manual("manual", 1_800),
                manual("manual", 3_900)
            ]
        );
        assert_eq!(found("sealed. it's my"), [manual("sealed. It’s MY", 900)]);
        assert_eq!(found("  ").len() + found("ferry").len(), 0);
        // A capital that's two letters as a small one doesn't move what comes after it.
        let turkish = page("İstanbul is far");
        let place = &turkish.find("far")[0];
        assert_eq!(&turkish.paragraphs[0].text()[place.from..place.to], "far");
    }

    #[test]
    fn places_make_a_list_by_chapter() {
        let chapters = [(0, "Welcome"), (4_000, "The Manual"), (90_000, "Letters")];
        let chapters = chapters.map(|(at, title)| Chapter::new(ms(at), title));
        let words = said(
            "Nobody read the manual. The manual was sealed. ~ We opened it, and then half of it was about \
             the manual itself.",
        );
        let p = Page::of_words(&words, &all(), &chapters);
        let list = p.excerpts(&p.find("manual"));
        let rows: Vec<_> = list
            .iter()
            .map(|e| (e.chapter, format!("{}[{}]{}", e.before, e.hit, e.after)))
            .collect();
        assert_eq!(
            rows,
            [
                (Some(0), "Nobody read the [manual].".to_string()),
                (None, "The [manual] was sealed.".to_string()),
                (Some(1), "…of it was about the [manual] itself.".to_string()),
            ]
        );
        assert!(p.excerpts(&[]).is_empty());
        let without = page("Nobody read the manual.");
        assert_eq!(without.excerpts(&without.find("read"))[0].chapter, None);
    }

    #[test]
    fn where_a_sentence_ends() {
        let ends = |word: &str, next: &str| ends_sentence(word, Some(next));
        assert!(ends(" tired.", " Once") && ends("read?\"", " He") && ends("了。", "我"));
        assert!(ends("sealed.", " (door slams)") && ends("sealed.", " [music]"));
        assert!(ends("…so…", " Then") && ends_sentence("Plan B.", None));
        assert!(!ends("Dr.", " Lee") && !ends("J.", " K.") && !ends("wait…", " what"));
        assert!(!ends("3.", " something") && !ends("tired,", " Once"));
    }
}
