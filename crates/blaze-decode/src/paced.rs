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

    /// Up to `frames` frames for the speakers. `decode` gets how many it should give and returns none
    /// at the end of the sound. After an error nothing is lost, and it can be asked again.
    pub fn read<E>(
        &mut self,
        frames: usize,
        mut decode: impl FnMut(usize) -> Result<Vec<f32>, E>,
    ) -> Result<Vec<f32>, E> {
        while self.stretch.available() < frames {
            if self.again > 0 {
                let count = self.again.min(frames.max(1) * self.channels);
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
        Ok(self.stretch.take(frames))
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
}
