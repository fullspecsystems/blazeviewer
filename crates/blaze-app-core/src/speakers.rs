//! **Who says what** (task #307): tells the speakers of a recording apart, "Speaker 1", "Speaker 2", from the sound
//! alone. It's a step of its own beside any speech engine, which only gives the words and their times.
//!
//! Two small networks listen, and a host runs them ([`VoiceNetworks`]): one hears where voices change in ten seconds
//! of sound, the other makes a voice print of each of them. [`listen`] leads them through the recording, [`group`]
//! finds the prints that belong to one person, [`turns`] says who speaks when, and [`of_words`] gives each word its
//! speaker.
//!
//! Voice prints are only in memory, and only while it listens. What stays is a number for each turn.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine as _;

use crate::transcription::text::ends_sentence;
use crate::transcription::{SoundSource, Word, RATE};

pub mod bands;
pub mod group;
pub mod turns;

pub use group::Plda;
pub use turns::Turn;
use turns::{Window, FRAMES, LOCAL, STEP, WINDOW};

/// The samples of a window.
pub const SAMPLES: usize = WINDOW.as_secs() as usize * RATE as usize;
/// How many windows are heard at once. More are hardly faster and need more memory.
pub const AT_ONCE: usize = 8;
/// A voice is heard alone in this part of a window, or it gets no print.
const ENOUGH: f64 = 0.2;
/// Who speaks for less than this in the whole recording isn't counted.
const LEAST: Duration = Duration::from_secs(3);
/// So many prints are compared with each other. In ten hours there are five times as many, and those are only
/// compared with the voices that were found.
const COMPARED: usize = 4000;

/// The two networks, on whatever a host runs them with.
pub trait VoiceNetworks {
    /// Up to [`AT_ONCE`] windows of [`SAMPLES`] samples, one after the other. For each window [`FRAMES`] classes:
    /// which of its voices are heard at that moment, as [`turns::voices_of`] has them.
    fn who(&mut self, sound: &[f32]) -> Result<Vec<u8>, String>;

    /// Voice prints from one window, given as [`bands::window`] has it: [`bands::BANDS`] times [`bands::STEPS`]
    /// numbers. One for each set of marks, from the moments that have a 1.
    fn prints(&mut self, window: &[f32], marked: &[[f32; FRAMES]])
        -> Result<Vec<Vec<f32>>, String>;
}

impl Plda {
    /// From community-1's two files.
    pub fn load(xvector: &Path, plda: &Path) -> Result<Plda, String> {
        let numbers = |file: &Path, name: &str, count: usize| -> Option<Vec<f64>> {
            let all: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
            let text = all["tensors"][name]["data_base64"].as_str()?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(text);
            let bytes = bytes.ok()?;
            let number = |b: &[u8]| f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let numbers: Vec<f64> = bytes.chunks_exact(4).map(number).collect();
            (numbers.len() == count).then_some(numbers)
        };
        let (long, short) = (256, 128);
        let load = || {
            Some(Plda {
                mean1: numbers(xvector, "mean1", long)?,
                lda: numbers(xvector, "lda", long * short)?,
                mean2: numbers(xvector, "mean2", short)?,
                mu: numbers(plda, "mu", short)?,
                tr: numbers(plda, "tr", short * short)?,
                psi: numbers(plda, "psi", short)?,
            })
        };
        load().ok_or_else(|| "The speaker models are damaged".to_string())
    }
}

/// Who speaks when in the whole recording. The voices are numbered in the order in which they first speak. Nothing at
/// all if it's one voice from beginning to end: then there's nobody to tell apart. It says how far it has listened. Then
/// the voices are compared, which takes a moment more.
pub fn listen(
    sound: &mut dyn SoundSource,
    networks: &mut dyn VoiceNetworks,
    plda: &Plda,
    stop: &AtomicBool,
    heard_to: &dyn Fn(Duration),
) -> Result<Vec<Turn>, String> {
    let step = STEP.as_secs() as usize * RATE as usize;
    let mut windows: Vec<Window> = Vec::new();
    // Each print, and the window and the local voice it's of.
    let mut prints: Vec<(usize, usize, Vec<f32>)> = Vec::new();
    // The sound from the next window on, and where to read on.
    let (mut here, mut read): (Vec<f32>, Duration) = (Vec::new(), Duration::ZERO);
    let mut ended = false;
    let filters = bands::Bands::default();
    while !ended || !here.is_empty() {
        if !ended {
            let wanted = (AT_ONCE - 1) * step + SAMPLES - here.len();
            let long = Duration::from_secs_f64(wanted as f64 / f64::from(RATE));
            let more = sound.read(read, long, stop)?;
            ended = more.len() + RATE as usize / 10 < wanted;
            read += long;
            here.extend(more);
        }
        if stop.load(Ordering::Acquire) {
            return Err("stopped".into());
        }
        // The last ones go beyond the end, into silence.
        let count = here.len().div_ceil(step).min(AT_ONCE);
        if count == 0 {
            break;
        }
        let real = here.len();
        here.resize(here.len().max((count - 1) * step + SAMPLES), 0.0);
        let window = |w: usize| &here[w * step..w * step + SAMPLES];
        let together: Vec<f32> = (0..count).flat_map(window).copied().collect();
        // The windows overlap, and each moment is only worked out once.
        let steps = filters.of(&here);
        let classes = networks.who(&together)?;
        if classes.len() != count * FRAMES {
            return Err("The speaker models answered something else".into());
        }
        for (w, classes) in classes.chunks_exact(FRAMES).enumerate() {
            let heard: Vec<u8> = classes.iter().map(|c| turns::voices_of(*c)).collect();
            // Each voice where it's heard alone.
            let (mut whose, mut marks) = (Vec::new(), Vec::new());
            for voice in 0..LOCAL {
                let mut alone = [0.0; FRAMES];
                for (a, _) in alone
                    .iter_mut()
                    .zip(&heard)
                    .filter(|(_, h)| **h == 1 << voice)
                {
                    *a = 1.0;
                }
                if f64::from(alone.iter().sum::<f32>()) >= ENOUGH * FRAMES as f64 {
                    whose.push(voice);
                    marks.push(alone);
                }
            }
            if !marks.is_empty() {
                let from = w * step / bands::APART;
                let bands = bands::window(&steps[from..from + bands::STEPS]);
                let found = networks.prints(&bands, &marks)?;
                if found.len() != marks.len() {
                    return Err("The speaker models answered something else".into());
                }
                let found = whose.into_iter().zip(found);
                let good = found.filter(|(_, print)| print.iter().all(|x| x.is_finite()));
                prints.extend(good.map(|(voice, print)| (windows.len(), voice, print)));
            }
            if stop.load(Ordering::Acquire) {
                return Err("stopped".into());
            }
            windows.push(Window {
                heard,
                whose: [None; LOCAL],
            });
        }
        here.truncate(real);
        here.drain(..(count * step).min(real));
        heard_to(STEP * windows.len() as u32);
    }
    let apart = prints.len().div_ceil(COMPARED).max(1);
    let some: Vec<&[f32]> = prints.iter().step_by(apart).map(|p| &p.2[..]).collect();
    let mut voices = group::voices(&some, plda);
    loop {
        for together in prints.chunk_by(|a, b| a.0 == b.0) {
            let these: Vec<&[f32]> = together.iter().map(|p| &p.2[..]).collect();
            for (print, who) in together.iter().zip(group::whose(&these, &voices)) {
                windows[print.0].whose[print.1] = who;
            }
        }
        let found = turns::turns(&windows, voices.len());
        // A voice that hardly says anything is a cough, or two people at once.
        let says = |v: usize| -> Duration {
            let own = found.iter().filter(|t| t.voice == v);
            own.map(|t| t.end - t.start).sum()
        };
        let least = (0..voices.len()).min_by_key(|v| says(*v));
        match least.filter(|v| voices.len() > 1 && says(*v) < LEAST) {
            Some(voice) => voices.remove(voice),
            None => return Ok(in_order(found)),
        };
    }
}

/// Voices numbered as they come.
fn in_order(mut turns: Vec<Turn>) -> Vec<Turn> {
    let mut order: Vec<usize> = Vec::new();
    for turn in &mut turns {
        let place = order.iter().position(|v| *v == turn.voice);
        turn.voice = place.unwrap_or_else(|| {
            order.push(turn.voice);
            order.len() - 1
        });
    }
    if order.len() < 2 {
        turns.clear();
    }
    turns
}

/// So many words, and so long, a change of speaker may be moved to where a sentence ends.
const NEAR: usize = 10;
const NEAR_TIME: Duration = Duration::from_secs(2);

/// Who says each word. Changes are heard to within half a second or so, so one in the middle of a sentence is moved to
/// the nearest end of one.
pub fn of_words(words: &[Word], turns: &[Turn]) -> Vec<Option<usize>> {
    if turns.is_empty() {
        return vec![None; words.len()];
    }
    let mut speaks: Vec<Option<usize>> = Vec::with_capacity(words.len());
    for word in words {
        // The turns don't overlap. The one with most of the word, or else the closest.
        let next = turns.partition_point(|t| t.end <= word.start);
        let near = turns[next.saturating_sub(1)..].iter().take(4);
        let shared = |t: &Turn| word.end.min(t.end).saturating_sub(word.start.max(t.start));
        let away = |t: &Turn| {
            let (after, before) = (
                word.start.saturating_sub(t.end),
                t.start.saturating_sub(word.end),
            );
            after.max(before)
        };
        let best = near.min_by_key(|t| (std::cmp::Reverse(shared(t)), away(t)));
        speaks.push(best.map(|t| t.voice));
    }
    let ends = |i: usize| ends_sentence(&words[i].text, words.get(i + 1).map(|w| w.text.as_str()));
    let heard = speaks.clone();
    for i in 1..words.len() {
        if heard[i] == heard[i - 1] || ends(i - 1) {
            continue;
        }
        let near = |j: &usize| {
            (1..words.len()).contains(j)
                && ends(j - 1)
                && words[*j].start.abs_diff(words[i].start) < NEAR_TIME
        };
        let places = (1..=NEAR).flat_map(|by| [Some(i + by), i.checked_sub(by)]);
        match places.flatten().find(near) {
            Some(j) if j > i => speaks[i..j].fill(heard[i - 1]),
            Some(j) => speaks[j..i].fill(heard[i]),
            None => {}
        }
    }
    speaks
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Voices are tones here: each has one of its own. The networks hear which is there from the sound itself, and
    /// number the voices of a window anew each time, as the real ones do.
    #[derive(Default)]
    pub struct FakeNetworks {
        pub asked: usize,
        /// What was heard in the windows that may still be asked about, and whose voices those were.
        windows: std::collections::VecDeque<(Vec<u8>, Vec<i32>)>,
    }

    /// A voice's samples: a value of its own, so that it's found again.
    pub fn said(voice: usize) -> f32 {
        0.1 * (voice + 1) as f32
    }

    impl VoiceNetworks for FakeNetworks {
        fn who(&mut self, sound: &[f32]) -> Result<Vec<u8>, String> {
            self.asked += 1;
            let mut classes = Vec::new();
            for window in sound.chunks_exact(SAMPLES) {
                let mut met: Vec<i32> = Vec::new();
                let from = classes.len();
                for f in 0..FRAMES {
                    let sample = window[f * SAMPLES / FRAMES];
                    let voice = (sample * 100.0).round() as i32;
                    if voice != 0 && !met.contains(&voice) {
                        met.push(voice);
                    }
                    let place = met.iter().position(|v| *v == voice);
                    classes.push(place.map_or(0, |p| p.min(2) as u8 + 1));
                }
                self.windows.push_back((classes[from..].to_vec(), met));
            }
            Ok(classes)
        }

        fn prints(
            &mut self,
            bands: &[f32],
            marked: &[[f32; FRAMES]],
        ) -> Result<Vec<Vec<f32>>, String> {
            assert_eq!(bands.len(), bands::BANDS * bands::STEPS);
            // They're asked about in order, but not about silence.
            let is = |classes: &[u8], class: u8, marks: &[f32; FRAMES]| {
                (classes.iter().zip(marks)).all(|(c, m)| (*c == class) == (*m > 0.0))
            };
            let class =
                |classes: &[u8], marks: &[f32; FRAMES]| (1..4u8).find(|c| is(classes, *c, marks));
            let (classes, met) = loop {
                let window = self.windows.pop_front().expect("a window that was heard");
                if class(&window.0, &marked[0]).is_some() {
                    break window;
                }
            };
            let print = |marks: &[f32; FRAMES]| {
                let class = class(&classes, marks).unwrap();
                let f = marks.iter().position(|m| *m > 0.0).unwrap();
                print_of(met[usize::from(class) - 1] as usize / 10, f)
            };
            Ok(marked.iter().map(print).collect())
        }
    }

    /// In some direction of its own, and never quite the same.
    fn print_of(voice: usize, vary: usize) -> Vec<f32> {
        let mut print = vec![0.0; 256];
        print[voice * 3] = 1.0;
        print[100 + vary % 50] = 0.15;
        print
    }

    /// It knows nothing, but that voices differ more than one voice does.
    pub fn plda() -> Plda {
        let one = |n: usize, m: usize| (0..n * m).map(move |i| f64::from(u8::from(i / m == i % m)));
        Plda {
            mean1: vec![0.0; 256],
            lda: one(256, 128).collect(),
            mean2: vec![0.0; 128],
            mu: vec![0.0; 128],
            tr: one(128, 128).collect(),
            psi: vec![4.0; 128],
        }
    }

    pub struct Recording(pub Vec<f32>);

    impl SoundSource for Recording {
        fn length(&self) -> Option<Duration> {
            None
        }

        fn read(
            &mut self,
            from: Duration,
            length: Duration,
            _: &AtomicBool,
        ) -> Result<Vec<f32>, String> {
            let at = |t: Duration| {
                ((t.as_secs_f64() * f64::from(RATE)).round() as usize).min(self.0.len())
            };
            Ok(self.0[at(from)..at(from + length)].to_vec())
        }
    }

    /// Who speaks for how many seconds. `None` is silence.
    pub fn talk(parts: &[(Option<usize>, u64)]) -> Recording {
        let part = |(who, long): &(Option<usize>, u64)| {
            vec![who.map_or(0.0, said); *long as usize * RATE as usize]
        };
        Recording(parts.iter().flat_map(part).collect())
    }

    fn heard(parts: &[(Option<usize>, u64)]) -> Vec<(u64, u64, usize)> {
        let mut networks = FakeNetworks::default();
        let go = AtomicBool::new(false);
        // It says how far it is after every piece, and in the end that's all of it.
        let told = std::cell::RefCell::new(Vec::new());
        let tell = |at| told.borrow_mut().push(at);
        let turns = listen(&mut talk(parts), &mut networks, &plda(), &go, &tell).unwrap();
        let told = told.into_inner();
        let long: u64 = parts.iter().map(|p| p.1).sum();
        assert!(told.is_sorted_by(|a, b| a < b), "{told:?}");
        assert_eq!(
            told.len(),
            (long as usize).div_ceil(AT_ONCE * STEP.as_secs() as usize)
        );
        assert!(
            told.last().is_none_or(|t| *t >= Duration::from_secs(long)),
            "{told:?}"
        );
        let second = |d: Duration| d.as_secs_f64().round() as u64;
        turns
            .iter()
            .map(|t| (second(t.start), second(t.end), t.voice))
            .collect()
    }

    #[test]
    fn a_conversation() {
        let parts = [
            (None, 3),
            (Some(4), 20),
            (Some(1), 6),
            (Some(4), 10),
            (None, 5),
            (Some(2), 90),
            (Some(1), 12),
        ];
        let turns = [
            (3, 23, 0),
            (23, 29, 1),
            (29, 39, 0),
            (44, 134, 2),
            (134, 146, 1),
        ];
        assert_eq!(heard(&parts), turns);
    }

    #[test]
    fn one_voice_or_none_needs_no_names() {
        assert_eq!(heard(&[(Some(3), 200)]), []);
        assert_eq!(heard(&[(None, 70)]), []);
        assert_eq!(heard(&[]), []);
        assert_eq!(heard(&[(Some(0), 1)]), []);
        assert_eq!(heard(&[(Some(3), 20), (Some(1), 20)]).len(), 2);
    }

    #[test]
    fn a_single_sentence_counts_and_a_cough_doesnt() {
        let turns = heard(&[(Some(0), 30), (Some(1), 5), (Some(0), 40)]);
        assert_eq!(turns, [(0, 30, 0), (30, 35, 1), (35, 75, 0)]);
        assert_eq!(heard(&[(Some(0), 31), (Some(1), 2), (Some(0), 40)]), []);
    }

    #[test]
    fn however_long_it_is() {
        // About as long as what's heard at once, and just beyond.
        for long in [70, 71, 72, 73, 74, 144] {
            let turns = heard(&[(Some(0), long - 8), (Some(1), 8)]);
            assert_eq!(turns, [(0, long - 8, 0), (long - 8, long, 1)], "{long}");
        }
    }

    #[test]
    fn it_stops_when_nobody_wants_it() {
        struct Stops(FakeNetworks, std::sync::Arc<AtomicBool>);
        impl VoiceNetworks for Stops {
            fn who(&mut self, sound: &[f32]) -> Result<Vec<u8>, String> {
                self.0.who(sound)
            }
            fn prints(&mut self, w: &[f32], m: &[[f32; FRAMES]]) -> Result<Vec<Vec<f32>>, String> {
                self.1.store(true, Ordering::Release);
                self.0.prints(w, m)
            }
        }
        let go = std::sync::Arc::new(AtomicBool::new(false));
        let mut networks = Stops(FakeNetworks::default(), go.clone());
        let mut sound = talk(&[(Some(0), 300), (Some(1), 300)]);
        assert!(listen(&mut sound, &mut networks, &plda(), &go, &|_| ()).is_err());
        assert_eq!(networks.0.asked, 1);
    }

    fn turn(start: u64, end: u64, voice: usize) -> Turn {
        let ms = Duration::from_millis;
        Turn {
            start: ms(start),
            end: ms(end),
            voice,
        }
    }

    /// Words of `text`, one every 300 ms, and how many each speaker says in a row.
    fn shared(text: &str, turns: &[Turn]) -> Vec<(Option<usize>, String)> {
        let ms = |n: usize| Duration::from_millis(n as u64);
        let words = text.split_whitespace().enumerate();
        let words: Vec<Word> = words
            .map(|(i, w)| Word {
                start: ms(i * 300),
                end: ms(i * 300 + 250),
                text: format!(" {w}"),
            })
            .collect();
        let mut said: Vec<(Option<usize>, String)> = Vec::new();
        for (word, who) in words.iter().zip(of_words(&words, turns)) {
            match said.last_mut().filter(|s| s.0 == who) {
                Some(last) => last.1 += &word.text,
                None => said.push((who, word.text.trim().to_string())),
            }
        }
        said
    }

    #[test]
    fn a_change_waits_for_the_end_of_the_sentence() {
        let text = "Are you driving the whole way? It's funny you ask. I always do.";
        let who = |s: &[(Option<usize>, String)]| {
            s.iter()
                .map(|s| (s.0.unwrap(), s.1.len()))
                .collect::<Vec<_>>()
        };
        let right = who(&[
            (Some(0), "Are you driving the whole way?".into()),
            (Some(1), "It's funny you ask. I always do.".into()),
        ]);
        // On time, two words early and one late.
        for change in [1750, 1200, 2050] {
            let turns = [turn(0, change, 0), turn(change, 5000, 1)];
            assert_eq!(who(&shared(text, &turns)), right, "{change}");
        }
        // Far from any end it stays where it was heard.
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        let turns = [turn(0, 2400, 0), turn(2400, 5000, 1)];
        assert_eq!(shared(long, &turns)[1].1.split(' ').next(), Some("nine"));
    }

    #[test]
    fn words_between_the_turns_go_to_the_nearest() {
        let turns = [turn(0, 600, 0), turn(2400, 3000, 1)];
        let said = shared(
            "One two. Three four. Five six. Seven eight. Nine ten.",
            &turns,
        );
        assert_eq!(said[0], (Some(0), "One two. Three four. Five six.".into()));
        assert_eq!(said[1].0, Some(1));
        assert_eq!(shared("One two.", &[]), [(None, "One two.".to_string())]);
    }
}
