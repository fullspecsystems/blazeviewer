//! **Sound at the playback speed**, between a decoder and the speakers (task #201).
//!
//! The players keep up to a second of sound waiting, so a new speed would only be heard after that.
//! [`Paced`] remembers what the decoder gave last, and [`set_speed`](Paced::set_speed) goes back to
//! what is heard right now. The player drops its queue and plays on from there.

use std::collections::VecDeque;
use std::time::Duration;

use crate::speed::Stretch;

/// How much sound it remembers. Three quarters of a second can wait in a queue, and at four times the
/// speed that's three seconds of a film, with some more on its way to Bluetooth headphones.
const REMEMBERED: Duration = Duration::from_secs(5);
/// How far back a [`turn`](Paced::turn) can go in what was handed out, and how closely the states to
/// start from follow each other.
const TURNS_BACK: Duration = Duration::from_secs(2);
const BETWEEN_MARKS: Duration = Duration::from_millis(50);

/// The stretch as it was when `out` frames had been handed out and `fed` had gone into it.
struct Mark {
    out: u64,
    fed: u64,
    stretch: Stretch,
    /// How many turns there had been.
    turns: u32,
}

/// What a turn has replaced, in case it comes too late.
struct Before {
    now: Mark,
    flushed: bool,
    /// Those after its place.
    marks: VecDeque<Mark>,
}

/// Where a new speed begins, see [`Paced::turn`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// So many frames handed out since the start still have the old speed.
    pub after: u64,
    /// The place in the film that the next one belongs to.
    pub place: Duration,
}

/// Where in the film the sound is that's heard, while the speed changes on its way to the speakers.
#[derive(Clone, Debug)]
pub struct Places {
    /// From that much listening on: the place, and the speed.
    pieces: VecDeque<(Duration, Duration, f32)>,
}

impl Places {
    /// The player counts from zero here, as after a seek.
    pub fn new(start: Duration, speed: f32) -> Places {
        Places {
            pieces: [(Duration::ZERO, start, speed)].into(),
        }
    }

    /// The place and the speed after `heard` of listening.
    pub fn at(&self, heard: Duration) -> (Duration, f32) {
        let here = self.pieces.iter().rfind(|(from, ..)| *from <= heard);
        let &(from, place, speed) = here.unwrap_or(&self.pieces[0]);
        let since = heard.saturating_sub(from);
        let since = if speed == 1.0 {
            since
        } else {
            since.mul_f32(speed)
        };
        (place + since, speed)
    }

    /// [`Paced::turn`] said where `speed` begins, in frames at `rate`.
    pub fn turn(&mut self, turn: Turn, rate: u32, speed: f32) {
        let from = Duration::from_secs_f64(turn.after as f64 / f64::from(rate.max(1)));
        self.pieces.retain(|(other, ..)| *other < from);
        self.pieces.push_back((from, turn.place, speed));
        if self.pieces.len() > 16 {
            self.pieces.pop_front(); // long since heard
        }
    }
}

pub struct Paced {
    rate: u32,
    channels: usize,
    stretch: Stretch,
    /// Where the decoder came down after it was opened or moved.
    start: Duration,
    /// Frames the decoder has given since then. `past` ends there.
    given: u64,
    past: VecDeque<f32>,
    /// Samples at the end of `past` that are to be played again.
    again: usize,
    /// The decoder has nothing more.
    finished: bool,
    /// The stretch has been told so, and gave its rest.
    flushed: bool,
    /// Frames handed out since the last [`restart`](Self::restart) or [`set_speed`](Self::set_speed).
    out: u64,
    marks: VecDeque<Mark>,
    turns: u32,
    before: Option<Before>,
}

impl Paced {
    /// For a decoder at `start`, at normal speed.
    pub fn new(rate: u32, channels: u16, start: Duration) -> Paced {
        let channels = usize::from(channels);
        Paced {
            rate,
            channels,
            stretch: Stretch::new(rate, channels),
            start,
            given: 0,
            past: VecDeque::new(),
            again: 0,
            finished: false,
            flushed: false,
            out: 0,
            marks: VecDeque::new(),
            turns: 0,
            before: None,
        }
    }

    pub fn speed(&self) -> f32 {
        self.stretch.speed()
    }

    /// The decoder was moved to `start`, or replaced by one with this format. The speed stays.
    pub fn restart(&mut self, rate: u32, channels: u16, start: Duration) {
        let speed = self.speed();
        *self = Paced::new(rate, channels, start);
        self.stretch.set_speed(speed);
    }

    /// Play at `speed` from `heard` on. Returns the exact place, which the next [`read`](Self::read)
    /// starts at, or `None` if that's too long ago: then the decoder has to go there.
    pub fn set_speed(&mut self, speed: f32, heard: Duration) -> Option<Duration> {
        self.stretch.set_speed(speed);
        self.stretch.clear();
        self.out = 0;
        self.marks.clear();
        self.before = None;
        let since = heard.saturating_sub(self.start).as_secs_f64();
        let frame = ((since * f64::from(self.rate)).round() as u64).min(self.given);
        let back = (self.given - frame) as usize * self.channels;
        if back > self.past.len() || heard + Duration::from_millis(1) < self.start {
            return None;
        }
        self.again = back;
        self.flushed = false;
        Some(self.start + self.time(frame))
    }

    /// Go on at `speed` without a seam: what's read next follows the frame `at`, counted since the last
    /// [`restart`](Self::restart) or [`set_speed`](Self::set_speed). A player that can replace what
    /// waits in its queue says where, and one that can't says how many it got. A few more frames may
    /// have the old speed, up to one period of a low note. `None` if `at` is too long ago, and then
    /// nothing has changed.
    pub fn turn(&mut self, speed: f32, at: u64) -> Option<Turn> {
        let at = at.min(self.out);
        let mut before = Before {
            now: self.state(),
            flushed: self.flushed,
            marks: VecDeque::new(),
        };
        if at < self.out {
            let from = self.marks.iter().rposition(|m| m.out <= at)?;
            let again = (self.given - self.marks[from].fed) as usize * self.channels;
            if again > self.past.len() {
                return None;
            }
            before.marks = self.marks.split_off(from + 1);
            let mark = &self.marks[from];
            (self.out, self.stretch) = (mark.out, mark.stretch.clone());
            self.again = again;
            self.flushed = false;
            // The same frames as before. In small pieces, so that few are ready beyond them.
            let piece = (self.rate as usize / 100).max(1);
            while self.out < at {
                let frames = piece.min((at - self.out) as usize);
                let samples = self.read_on(frames, |_| Err(())).ok()?;
                if samples.is_empty() {
                    break;
                }
            }
        }
        self.before = Some(before);
        self.turns += 1;
        self.stretch.set_speed(speed);
        self.mark(); // the next turn mustn't start from before this one
        let fed = self.fed();
        let seconds = (fed as f64 - self.stretch.owes()) / f64::from(self.rate.max(1));
        Some(Turn {
            after: self.out + self.stretch.available() as u64,
            place: self.start + Duration::from_secs_f64(seconds.max(0.0)),
        })
    }

    /// Forget the last [`turn`](Self::turn) and what was read since. Its sound came too late to join
    /// what plays, which goes on as it was before, so there can be another further on. `false` if that
    /// was too long ago, or there is none.
    pub fn turn_back(&mut self) -> bool {
        let given = self.given;
        let again = |b: &Before| (given - b.now.fed) as usize * self.channels;
        let Some(before) = self.before.take_if(|b| again(b) <= self.past.len()) else {
            return false;
        };
        self.again = again(&before);
        self.marks.retain(|m| m.turns <= before.now.turns);
        self.marks.extend(before.marks);
        self.flushed = before.flushed;
        (self.out, self.stretch) = (before.now.out, before.now.stretch);
        true
    }

    /// Up to `frames` frames for the speakers. `decode` gets how many it should give and returns none
    /// at the end of the sound. After an error nothing is lost, and it can be asked again.
    pub fn read<E>(
        &mut self,
        frames: usize,
        decode: impl FnMut(usize) -> Result<Vec<f32>, E>,
    ) -> Result<Vec<f32>, E> {
        let frames_in = |d: Duration| (d.as_secs_f64() * f64::from(self.rate)) as u64;
        let (gap, kept) = (frames_in(BETWEEN_MARKS), frames_in(TURNS_BACK));
        if self.marks.back().is_none_or(|m| m.out + gap <= self.out) {
            // One from before that time has to stay.
            while self.marks.get(1).is_some_and(|m| m.out + kept <= self.out) {
                self.marks.pop_front();
            }
            self.mark();
        }
        self.read_on(frames, decode)
    }

    fn mark(&mut self) {
        let now = self.state();
        self.marks.push_back(now);
    }

    fn state(&self) -> Mark {
        Mark {
            out: self.out,
            fed: self.fed(),
            stretch: self.stretch.clone(),
            turns: self.turns,
        }
    }

    /// Frames from the decoder that have gone into the stretch.
    fn fed(&self) -> u64 {
        self.given - (self.again / self.channels.max(1)) as u64
    }

    fn read_on<E>(
        &mut self,
        frames: usize,
        mut decode: impl FnMut(usize) -> Result<Vec<f32>, E>,
    ) -> Result<Vec<f32>, E> {
        while self.stretch.available() < frames {
            if self.again > 0 {
                // Small pieces: what's ready before it's asked for keeps its speed in a turn.
                let piece = (self.rate as usize / 50).clamp(1, frames.max(1));
                let count = self.again.min(piece * self.channels);
                let from = self.past.len() - self.again;
                let samples: Vec<f32> = self.past.range(from..from + count).copied().collect();
                self.again -= count;
                self.stretch.push(&samples);
            } else if self.finished {
                if std::mem::replace(&mut self.flushed, true) {
                    break;
                }
                self.stretch.finish();
            } else {
                let samples = decode(frames)?;
                if samples.is_empty() {
                    self.finished = true;
                    continue;
                } else {
                    self.give(&samples);
                }
                // The decoder's own amounts are fine at normal speed.
                if self.speed() == 1.0 {
                    break;
                }
            }
        }
        let samples = self.stretch.take(frames);
        self.out += (samples.len() / self.channels.max(1)) as u64;
        Ok(samples)
    }

    /// Samples that were already decoded, to see where the decoder came down.
    pub fn give(&mut self, samples: &[f32]) {
        let channels = self.channels.max(1);
        self.given += (samples.len() / channels) as u64;
        self.past.extend(samples);
        let keep = REMEMBERED.as_secs() as usize * self.rate as usize * channels;
        let old = self.past.len().saturating_sub(keep);
        self.past.drain(..old);
        self.stretch.push(samples);
    }

    /// Whether some sound is still to come that the decoder has already given.
    pub fn holds_some(&self) -> bool {
        self.again > 0 || self.stretch.available() > 0
    }

    fn time(&self, frames: u64) -> Duration {
        Duration::from_secs_f64(frames as f64 / f64::from(self.rate.max(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 1000;

    /// A decoder whose samples count up, in stereo.
    struct Counter {
        at: usize,
        end: usize,
        stalls: usize,
    }

    impl Counter {
        fn new(at: usize, end: usize) -> Counter {
            let stalls = 0;
            Counter { at, end, stalls }
        }

        fn read(&mut self, frames: usize) -> Result<Vec<f32>, ()> {
            if self.stalls > 0 {
                self.stalls -= 1;
                return Err(());
            }
            let to = (self.at + frames.min(70)).min(self.end);
            let all = (self.at..to).flat_map(|i| [i as f32, -(i as f32)]);
            self.at = to;
            Ok(all.collect())
        }
    }

    fn left(samples: &[f32]) -> Vec<f32> {
        samples.chunks(2).map(|f| f[0]).collect()
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn normal_speed_is_the_decoder_itself() {
        let mut decoder = Counter::new(0, 200);
        let mut paced = Paced::new(RATE, 2, Duration::ZERO);
        let mut all = Vec::new();
        loop {
            let some = paced.read(100, |n| decoder.read(n)).unwrap();
            if some.is_empty() {
                break;
            }
            all.extend(some);
        }
        let want: Vec<f32> = (0..200).map(|i| i as f32).collect();
        assert_eq!(left(&all), want);
        assert!(!paced.holds_some());
    }

    #[test]
    fn a_new_speed_starts_from_what_is_heard() {
        let mut decoder = Counter::new(3000, 100_000);
        let mut paced = Paced::new(RATE, 2, ms(3000));
        while decoder.at < 4000 {
            paced.read(100, |n| decoder.read(n)).unwrap();
        }
        // 400 ms wait in the player.
        assert_eq!(paced.set_speed(1.0, ms(3600)), Some(ms(3600)));
        assert!(paced.holds_some());
        let next = paced.read(100, |n| decoder.read(n)).unwrap();
        assert_eq!(left(&next)[..3], [3600.0, 3601.0, 3602.0]);
        // The rest follows without a gap, and then the decoder's own.
        let mut last = 3699.0;
        while last < 4500.0 {
            for x in left(&paced.read(100, |n| decoder.read(n)).unwrap()) {
                assert_eq!(x, last + 1.0);
                last = x;
            }
        }
    }

    #[test]
    fn twice_the_speed_takes_twice_the_sound() {
        let mut decoder = Counter::new(0, 100_000);
        let mut paced = Paced::new(RATE, 2, Duration::ZERO);
        assert_eq!(paced.set_speed(2.0, Duration::ZERO), Some(Duration::ZERO));
        let mut frames = 0;
        for _ in 0..50 {
            let some = paced.read(100, |n| decoder.read(n)).unwrap();
            assert_eq!(some.len(), 200, "a full read each time");
            frames += some.len() / 2;
        }
        assert!(decoder.at.abs_diff(2 * frames) < 200, "{}", decoder.at);
        // And back, 300 ms of sound before what was read: 600 ms of the film.
        let heard = ms(2 * frames as u64 - 600);
        assert_eq!(paced.set_speed(1.0, heard), Some(heard));
        let next = paced.read(100, |n| decoder.read(n)).unwrap();
        assert_eq!(left(&next)[0], heard.as_millis() as f32);
    }

    #[test]
    fn what_was_forgotten_needs_a_seek() {
        let mut decoder = Counter::new(0, 100_000);
        let mut paced = Paced::new(RATE, 2, ms(0));
        while decoder.at < 8000 {
            paced.read(100, |n| decoder.read(n)).unwrap();
        }
        assert!(paced.past.len() <= 5000 * 2, "it forgets");
        assert_eq!(paced.set_speed(1.5, ms(3500)), Some(ms(3500)));
        assert_eq!(paced.set_speed(1.5, ms(2500)), None);
        paced.restart(RATE, 2, ms(2500));
        assert_eq!(paced.speed(), 1.5, "the speed stays");
        assert_eq!(paced.set_speed(2.0, ms(1000)), None, "before it started");
        // Past what was read there's nothing yet to go back over.
        paced.restart(RATE, 2, ms(2500));
        assert_eq!(paced.set_speed(2.0, ms(9000)), Some(ms(2500)));
    }

    #[test]
    fn an_error_loses_nothing_and_the_end_comes_once_all_is_played() {
        let mut decoder = Counter::new(0, 500);
        let mut paced = Paced::new(RATE, 2, Duration::ZERO);
        paced.set_speed(0.5, Duration::ZERO);
        let mut frames = 0;
        let mut errors = 0;
        for turn in 0.. {
            decoder.stalls = usize::from(turn % 3 == 0);
            match paced.read(64, |n| decoder.read(n)) {
                Ok(some) if some.is_empty() => break,
                Ok(some) => frames += some.len() / 2,
                Err(()) => errors += 1,
            }
            assert!(turn < 200);
        }
        assert!(errors > 0);
        assert!((950..=1050).contains(&frames), "{frames}");
        // Going back after the end plays that part again.
        assert_eq!(paced.set_speed(1.0, ms(400)), Some(ms(400)));
        let next = paced.read(64, |n| decoder.read(n)).unwrap();
        assert_eq!(left(&next)[0], 400.0);
        paced.set_speed(2.0, ms(400));
        let mut rest = 0;
        loop {
            let some = paced.read(64, |n| decoder.read(n)).unwrap();
            rest += some.len() / 2;
            if some.is_empty() {
                break;
            }
        }
        assert!((40..=60).contains(&rest), "all of the last 100: {rest}");
    }

    /// A queue in front of the speakers, whose end can be replaced.
    struct Player {
        paced: Paced,
        sound: Vec<f32>,
        at: usize,
        queue: Vec<f32>,
        turns: Vec<(Turn, f32)>,
    }

    const HZ: u32 = 48_000;

    impl Player {
        fn new(sound: Vec<f32>) -> Player {
            Player {
                paced: Paced::new(HZ, 1, Duration::ZERO),
                sound,
                at: 0,
                queue: Vec::new(),
                turns: Vec::new(),
            }
        }

        /// Read on until `frames` are in the queue, or to the end.
        fn fill(&mut self, frames: usize) {
            while self.queue.len() < frames {
                let decode = |n: usize| {
                    let to = (self.at + n.min(1024)).min(self.sound.len());
                    let some = self.sound[self.at..to].to_vec();
                    self.at = to;
                    Ok::<_, ()>(some)
                };
                let some = self.paced.read(12_000, decode).unwrap();
                if some.is_empty() {
                    break;
                }
                self.queue.extend(some);
            }
        }

        /// A new speed from `at` on. What waits after that is replaced.
        fn turn(&mut self, speed: f32, at: usize) -> Turn {
            let turn = self.paced.turn(speed, at as u64).unwrap();
            self.queue.truncate(at);
            self.turns.push((turn, speed));
            turn
        }

        /// Where in the film the frame `at` of the queue is, in seconds.
        fn place(&self, at: usize) -> f64 {
            let before = |(turn, _): &&(Turn, f32)| turn.after <= at as u64;
            let (from, place, speed) = self
                .turns
                .iter()
                .rfind(before)
                .map_or((0, 0.0, 1.0), |(turn, speed)| {
                    (turn.after, turn.place.as_secs_f64(), *speed)
                });
            place + (at as f64 - from as f64) / f64::from(HZ) * f64::from(speed)
        }
    }

    fn steepest(sound: &[f32]) -> f32 {
        sound
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    /// A voice-like tone that glides, for `seconds`.
    fn tone(seconds: usize) -> Vec<f32> {
        let mut phase = 0.0f64;
        let mut one = |i: usize| {
            let t = i as f64 / f64::from(HZ);
            phase += (110.0 + 30.0 * (t * 0.7).sin()) / f64::from(HZ);
            let wave = |n: f64| (phase * n * std::f64::consts::TAU).sin() / n;
            ((wave(1.0) + wave(2.0) + wave(3.0)) * 0.3) as f32
        };
        (0..seconds * HZ as usize).map(&mut one).collect()
    }

    #[test]
    fn a_turn_has_no_seam() {
        let sound = tone(20);
        let natural = steepest(&sound);
        let mut player = Player::new(sound);
        player.fill(40_000);
        // 750 ms wait. Each time all but the next 100 ms is replaced.
        for (i, speed) in [1.25, 1.5, 2.0, 1.0, 0.5, 4.0, 1.0].into_iter().enumerate() {
            let before = player.queue.clone();
            let at = player.queue.len() - 31_111 + i;
            let turn = player.turn(speed, at);
            let late = turn.after as i64 - at as i64;
            println!(
                "to {speed}: {:.1} ms after the place asked for",
                late as f64 / 48.0
            );
            assert!((0..4800).contains(&late), "soon: {late}");
            player.fill(at + 40_000);
            // What had been replaced goes on the same way until the new speed begins.
            let same = turn.after as usize;
            assert_eq!(player.queue[..same], before[..same]);
        }
        let steepest = steepest(&player.queue);
        assert!(steepest < natural * 1.3, "{steepest}, by itself {natural}");
    }

    #[test]
    fn a_turn_repeats_nothing_and_leaves_nothing_out() {
        let clicks = |speeds: &[f32]| {
            // One in every second of a quiet tone.
            let mut sound: Vec<f32> = tone(60).iter().map(|s| s * 0.05).collect();
            for second in 1..60 {
                sound[second * HZ as usize] = 0.9;
            }
            let mut player = Player::new(sound);
            player.fill(48_000);
            for &speed in speeds {
                player.turn(speed, player.queue.len() - 30_000);
                player.fill(player.queue.len() + 80_000);
            }
            let mut found: Vec<i32> = Vec::new();
            for (i, _) in player.queue.iter().enumerate().filter(|(_, s)| **s > 0.15) {
                let place = player.place(i);
                assert!((place - place.round()).abs() < 0.03, "{place}");
                // The fade between two periods can show one click twice in a row.
                if found.last() != Some(&(place.round() as i32)) {
                    found.push(place.round() as i32);
                }
            }
            found
        };
        let slow = clicks(&[
            0.75, 1.0, 0.5, 0.9, 1.0, 0.75, 0.5, 1.0, 0.75, 1.0, 0.6, 1.0,
        ]);
        let all: Vec<i32> = (1..=slow.len() as i32).collect();
        assert!(slow == all && all.len() > 8, "{slow:?}");
        // Faster, a click can fall into what's left out.
        let fast = clicks(&[1.5, 2.0, 3.0, 1.0, 4.0, 1.5, 4.0, 1.0]);
        assert!(fast.windows(2).all(|w| w[0] < w[1]), "{fast:?}");
    }

    #[test]
    fn quick_turns_each_count() {
        let sound = tone(20);
        let natural = steepest(&sound);
        let mut player = Player::new(sound);
        player.fill(40_000);
        // Held down: a new speed every 30 ms, always 100 ms ahead, then the same place twice.
        let mut at = 10_000;
        for speed in [1.25, 1.5, 1.75, 2.0, 3.0] {
            player.turn(speed, at);
            player.fill(at + 36_000);
            at += 1440;
        }
        player.turn(1.0, at);
        let turn = player.turn(2.0, at);
        player.fill(at + 96_000);
        assert!(steepest(&player.queue) < natural * 1.3);
        // Two seconds of sound at twice the speed.
        let place = player.place(turn.after as usize + 96_000) - turn.place.as_secs_f64();
        assert!((place - 4.0).abs() < 1e-6);
        let read = player.at as f64 / f64::from(HZ);
        let there = player.place(player.queue.len());
        assert!((read - there).abs() < 0.6, "read {read}, at {there}");
    }

    #[test]
    fn the_places_change_their_speed_when_its_heard() {
        let mut places = Places::new(ms(20_000), 1.0);
        let turn = |after, place| Turn {
            after,
            place: ms(place),
        };
        places.turn(turn(420, 20_420), RATE, 2.0);
        assert_eq!(places.at(ms(400)), (ms(20_400), 1.0));
        assert_eq!(places.at(ms(520)), (ms(20_620), 2.0));
        // Changed again before that was heard, then a little later.
        places.turn(turn(420, 20_420), RATE, 4.0);
        assert_eq!(places.at(ms(520)), (ms(20_820), 4.0));
        places.turn(turn(500, 20_740), RATE, 0.5);
        assert_eq!(places.at(ms(499)).1, 4.0);
        assert_eq!(places.at(ms(700)), (ms(20_840), 0.5));
        for i in 0..100 {
            places.turn(turn(1000 + i, 21_000), RATE, 1.0);
        }
        assert!(places.pieces.len() <= 16);
        assert_eq!(places.at(ms(1099)), (ms(21_000), 1.0));
    }

    #[test]
    fn a_turn_that_came_too_late_can_be_taken_back() {
        let mut player = Player::new(tone(20));
        player.fill(40_000);
        for (at, speed) in [(20_000, 1.5), (45_000, 3.0), (70_000, 0.5), (70_000, 2.0)] {
            player.turn(speed, at);
            player.fill(at + 36_000);
        }
        let queue = player.queue.clone();
        // Read a little or a lot of it, and take it back: all is as before.
        for (at, read) in [
            (80_000, 0),
            (75_000, 12_000),
            (70_010, 40_000),
            (106_000, 500),
        ] {
            player.paced.turn(4.0, at).unwrap();
            player.queue.truncate(at as usize);
            player.fill(at as usize + read);
            assert!(player.paced.turn_back());
            player.queue.clone_from(&queue);
        }
        assert!(!player.paced.turn_back(), "only the last one");
        let mut same = Player::new(tone(20));
        same.fill(40_000);
        for (at, speed) in [(20_000, 1.5), (45_000, 3.0), (70_000, 0.5), (70_000, 2.0)] {
            same.turn(speed, at);
            same.fill(at + 36_000);
        }
        for player in [&mut player, &mut same] {
            player.turn(1.25, 90_000);
            player.fill(200_000);
        }
        assert_eq!(player.queue[..150_000], same.queue[..150_000]);
        // Too much was read since.
        player.turn(4.0, 200_000);
        player.fill(300_000);
        assert!(!player.paced.turn_back());
        player.fill(320_000);
    }

    #[test]
    fn a_turn_at_the_end_and_one_too_far_back() {
        let mut player = Player::new(tone(4));
        player.turn(2.0, 0);
        player.fill(usize::MAX);
        let all = player.queue.len();
        assert!(all.abs_diff(2 * HZ as usize) < 2400, "{all}");
        // Half a second before the end at half the speed: that's two seconds.
        player.turn(0.5, all - 24_000);
        player.fill(usize::MAX);
        let rest = player.queue.len() - (all - 24_000);
        assert!(rest.abs_diff(96_000) < 7200, "{rest}");
        let mut player = Player::new(tone(30));
        player.fill(10 * HZ as usize);
        let before = player.queue.len();
        assert_eq!(player.paced.turn(2.0, 48_000), None);
        player.fill(before + 48_000);
        assert_eq!(
            player.queue[..],
            player.sound[..player.queue.len()],
            "nothing changed"
        );
    }
}
