//! Plays sound faster or slower and keeps its pitch (task #201).
//!
//! This is a port of the speed change in Sonic, <https://github.com/waywardgeek/sonic>, commit
//! b93885dcb70aae50c6f76b0fe4e0868f029a077e. Copyright 2010 Bill Cox, licensed under the Apache
//! License, Version 2.0, <http://www.apache.org/licenses/LICENSE-2.0>.
//!
//! Sonic finds the pitch period of the sound, then leaves out or repeats whole periods with a
//! linear cross-fade. In between it copies the sound as it is, until the output is on time.
//!
//! Changed from the original C:
//! - Rust, with only the speed change. Pitch, rate, volume, resampling, the coarse search and the
//!   spectrogram are gone.
//! - The sound stays f32, so nothing is rounded to 16 bits or clipped. The pitch search still runs
//!   on 16-bit integers, so that it chooses the same periods.
//! - The lowest pitch looked for is 40 Hz instead of 65 Hz.
//! - The time error is counted in frames of input, as f64. For any one speed that sum is exact, so
//!   it can't drift. It includes the fractions of a frame that the original drops at every period
//!   from 2x up and from 0.5x down.
//! - A new speed also counts for the input already held.
//! - Sound to be copied goes out at once instead of waiting for two more long periods, so the
//!   result doesn't depend on how the input is cut up.
//! - The channels are mixed for the search once, when they arrive.
//! - [`Stretch::finish`] plays the sound still held at the speed asked for. The original doesn't
//!   count the silence it adds there, and so plays the last 50 ms several times too fast. It also
//!   forgets the last period.

use std::collections::VecDeque;

/// The pitches looked for, in Hz. 40 was chosen by ear: Sonic's 65 made low notes waver.
const LOWEST_PITCH: u32 = 40;
const HIGHEST_PITCH: u32 = 400;

/// Changes the speed of interleaved f32 sound and keeps its pitch.
///
/// Every frame that comes out stands for [`speed`](Self::speed) frames of input, by the speed when
/// it was made. The sum is never off by more than one period of the lowest pitch (25 ms), however
/// long the sound is or how often the speed changes.
///
/// At any speed but 1 up to 50 ms of input is held, until there is enough to search.
#[derive(Clone)]
pub struct Stretch {
    channels: usize,
    speed: f32,
    /// Pitch periods, in frames.
    shortest: usize,
    longest: usize,
    /// Input not used yet, and the same frames mixed to one 16-bit channel for the search.
    input: Vec<f32>,
    mix: Vec<i16>,
    output: VecDeque<f32>,
    /// How many frames of input were used beyond what the output so far stands for.
    ahead: f64,
    /// Frames still to be copied before the next period is changed.
    copying: usize,
    last: Option<Match>,
}

/// The period at which the sound repeats best, with the mean difference there and at the period
/// where it repeats worst.
#[derive(Clone, Copy)]
struct Match {
    period: usize,
    least: u64,
    most: u64,
}

impl Stretch {
    /// Starts at speed 1. With a `rate` or `channels` of 0 nothing ever comes out.
    pub fn new(rate: u32, channels: usize) -> Stretch {
        // Sonic's own limits. They keep a period from being empty or enormous.
        let hertz = rate.clamp(1000, 500_000);
        Stretch {
            channels: if rate == 0 { 0 } else { channels },
            speed: 1.0,
            shortest: (hertz / HIGHEST_PITCH) as usize,
            longest: (hertz / LOWEST_PITCH) as usize,
            input: Vec::new(),
            mix: Vec::new(),
            output: VecDeque::new(),
            ahead: 0.0,
            copying: 0,
            last: None,
        }
    }

    /// Takes 0.25 to 4 and brings anything else into that range. NaN and infinity count as 1.
    /// Sound that is ready already keeps its speed.
    pub fn set_speed(&mut self, speed: f32) {
        let speed = if speed.is_finite() {
            speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        if speed != self.speed {
            self.speed = speed;
            // Counted for the old speed.
            self.copying = 0;
        }
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Adds interleaved samples. An incomplete frame at the end is dropped, so push whole frames.
    pub fn push(&mut self, samples: &[f32]) {
        let frames = samples.len().checked_div(self.channels).unwrap_or(0);
        if frames == 0 {
            return;
        }
        let samples = &samples[..frames * self.channels];
        if self.is_normal() {
            self.release();
            self.output.extend(samples);
            return;
        }
        self.input.extend_from_slice(samples);
        let channels = self.channels as i32;
        self.mix
            .extend(samples.chunks_exact(self.channels).map(|frame| {
                let sum = frame.iter().fold(0i32, |sum, &sample| {
                    sum.wrapping_add(i32::from((sample * 32767.0) as i16))
                });
                (sum / channels) as i16
            }));
        self.stretch();
    }

    /// How many whole frames are ready.
    pub fn available(&self) -> usize {
        self.output.len().checked_div(self.channels).unwrap_or(0)
    }

    /// How many frames of input everything that is ready or was taken doesn't stand for yet. Below zero
    /// for a moment when a period was repeated.
    pub fn owes(&self) -> f64 {
        self.mix.len() as f64 + self.ahead
    }

    /// Up to `max_frames` finished frames, interleaved.
    pub fn take(&mut self, max_frames: usize) -> Vec<f32> {
        let frames = max_frames.min(self.available());
        self.output.drain(..frames * self.channels).collect()
    }

    /// Finishes the sound still held, at the end of a file. What is pushed next starts afresh.
    pub fn finish(&mut self) {
        if self.is_normal() {
            self.release();
        } else if !self.mix.is_empty() {
            let more = (self.mix.len() as f64 / f64::from(self.speed)).round() as usize;
            let end = self.output.len() + more * self.channels;
            // Silence pushes the rest through. What it adds at the end is cut off again.
            let frames = self.mix.len() + 4 * self.longest;
            self.mix.resize(frames, 0);
            self.input.resize(frames * self.channels, 0.0);
            self.stretch();
            self.output.truncate(end);
        }
        self.forget();
    }

    /// Forgets all sound, also what is ready. The speed stays.
    pub fn clear(&mut self) {
        self.output.clear();
        self.forget();
    }

    fn forget(&mut self) {
        self.input.clear();
        self.mix.clear();
        self.ahead = 0.0;
        self.copying = 0;
        self.last = None;
    }

    /// Within Sonic's own margin, where a period would be changed once in minutes at most.
    fn is_normal(&self) -> bool {
        (self.speed - 1.0).abs() < 1e-5
    }

    /// Hands out the input held, unchanged.
    fn release(&mut self) {
        self.output.extend(&self.input);
        self.input.clear();
        self.mix.clear();
    }

    /// Stretches as much of the input as can be searched. Not for speed 1.
    fn stretch(&mut self) {
        let channels = self.channels;
        let speed = f64::from(self.speed);
        let mut at = 0;
        loop {
            // Copying this many frames would put the output on time.
            let owed = self.ahead / (speed - 1.0);
            if self.copying == 0 && owed > 0.0 && speed > 0.5 && speed < 2.0 {
                self.copying = (1.0 + owed) as usize;
            }
            if self.copying > 0 {
                let frames = self.copying.min(self.mix.len() - at);
                let end = at + frames;
                self.output
                    .extend(&self.input[at * channels..end * channels]);
                at = end;
                self.ahead += frames as f64 * (1.0 - speed);
                self.copying -= frames;
                if self.copying > 0 {
                    break;
                }
                continue;
            }

            let Some(mix) = self.mix.get(at..at + 2 * self.longest) else {
                break;
            };
            let found = find_period(mix, self.shortest, self.longest);
            let period = match self.last {
                Some(last) if last.fits_better_than(found) => last.period,
                _ => found.period,
            };
            self.last = Some(found);

            // From 2x up and 0.5x down there is nothing to copy in between, so the cross-fade gets
            // shorter instead. Its length has a fraction, which `owed` carries to the next period.
            let shorter = |frames: f64| ((frames + owed.clamp(-1.0, 1.0)) as usize).min(period);
            let length = period as f64;
            let first = &self.input[at * channels..];
            let second = &first[period * channels..];
            let (used, made) = if speed > 1.0 {
                let fade = if speed >= 2.0 {
                    shorter(length / (speed - 1.0))
                } else {
                    period
                };
                cross_fade(&mut self.output, first, second, fade, channels);
                (period + fade, fade)
            } else {
                let fade = if speed <= 0.5 {
                    shorter(length * speed / (1.0 - speed))
                } else {
                    period
                };
                self.output.extend(&first[..period * channels]);
                cross_fade(&mut self.output, second, first, fade, channels);
                (fade, period + fade)
            };
            at += used;
            self.ahead += used as f64 - made as f64 * speed;
        }
        // Less than two long periods are left, so this move is short.
        self.mix.drain(..at);
        self.input.drain(..at * channels);
    }

    #[cfg(test)]
    fn held(&self) -> usize {
        self.mix.len()
    }
}

impl Match {
    /// Where a voice stops abruptly, the period before can fit better than a poor new match.
    fn fits_better_than(self, new: Match) -> bool {
        new.least != 0 && new.most <= new.least * 3 && new.least * 2 > self.least * 3
    }
}

/// Compares each stretch of `shortest` to `longest` frames with the one right after it. Integers
/// throughout, with the original's rounding, because its choices depend on it.
fn find_period(mix: &[i16], shortest: usize, longest: usize) -> Match {
    let (mut best, mut least) = (0, 1);
    let (mut worst, mut most) = (255, 0);
    for period in shortest..=longest {
        let (one, two) = mix[..2 * period].split_at(period);
        let sum: u32 = one
            .iter()
            .zip(two)
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .sum();
        let (sum, length) = (u64::from(sum), period as u64);
        // The smallest and largest mean, compared without dividing.
        if best == 0 || sum * best < least * length {
            (best, least) = (length, sum);
        }
        if sum * worst > most * length {
            (worst, most) = (length, sum);
        }
    }
    Match {
        period: best as usize,
        least: least / best,
        most: most / worst,
    }
}

/// Fades from `down` to `up` over the first `frames` of both.
fn cross_fade(
    output: &mut VecDeque<f32>,
    down: &[f32],
    up: &[f32],
    frames: usize,
    channels: usize,
) {
    let pairs = down.chunks_exact(channels).zip(up.chunks_exact(channels));
    for (i, (down, up)) in pairs.take(frames).enumerate() {
        let part = i as f32 / frames as f32;
        output.extend(down.iter().zip(up).map(|(d, u)| d + (u - d) * part));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEEDS: [f32; 14] = [
        0.25, 0.4, 0.5, 0.6, 0.75, 0.9, 1.1, 1.25, 1.5, 1.9, 2.0, 2.7, 3.0, 4.0,
    ];

    /// The longest pitch period, in frames: the lowest pitch looked for is 40 Hz.
    fn longest(rate: u32) -> f64 {
        f64::from(rate) / 40.0
    }

    /// Mono sound with a pitch that glides between 45 and 180 Hz, like a voice. A sawtooth from an
    /// integer phase, because ten minutes of sines would take longer to make than to stretch.
    fn voice(rate: u32, frames: usize) -> impl Iterator<Item = f32> {
        let mut phase = 0u32;
        (0..frames).map(move |i| {
            let around = (i % (rate as usize * 3)) as f32 / (rate as f32 * 3.0);
            let hertz = 45.0 + 135.0 * (1.0 - (2.0 * around - 1.0).abs());
            phase = phase.wrapping_add((hertz / rate as f32 * u32::MAX as f32) as u32);
            phase as i32 as f32 / i32::MAX as f32 * 0.6
        })
    }

    fn sine(rate: u32, hertz: f32, height: f32, frames: usize) -> Vec<f32> {
        let step = std::f32::consts::TAU * hertz / rate as f32;
        (0..frames)
            .map(|i| height * (i as f32 * step).sin())
            .collect()
    }

    /// Everything that comes out for `samples` in one push.
    fn stretched(rate: u32, channels: usize, speed: f32, samples: &[f32]) -> Vec<f32> {
        let mut stretch = Stretch::new(rate, channels);
        stretch.set_speed(speed);
        stretch.push(samples);
        stretch.finish();
        stretch.take(usize::MAX)
    }

    #[track_caller]
    fn assert_length(got: usize, frames: usize, speed: f32, rate: u32) {
        let want = frames as f64 / f64::from(speed);
        assert!(
            (got as f64 - want).abs() <= longest(rate),
            "{frames} frames at {rate} Hz and {speed}x: {got}, wanted about {want}"
        );
    }

    #[test]
    fn normal_speed_changes_nothing() {
        let mut samples: Vec<f32> = voice(48_000, 5000).collect();
        samples[7] = 3.5;
        samples[8] = f32::NAN;
        samples[9] = f32::NEG_INFINITY;
        let mut stretch = Stretch::new(48_000, 2);
        assert_eq!(stretch.speed(), 1.0);
        let mut out = Vec::new();
        for part in samples.chunks(734) {
            stretch.push(part);
            // Nothing waits for more.
            assert_eq!(stretch.available(), part.len() / 2);
            out.extend(stretch.take(usize::MAX));
        }
        stretch.finish();
        assert_eq!(stretch.available(), 0);
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&out), bits(&samples));
    }

    #[test]
    fn back_to_normal_speed_plays_what_was_held() {
        let samples: Vec<f32> = voice(8000, 3000).collect();
        let mut stretch = Stretch::new(8000, 1);
        stretch.set_speed(1.5);
        stretch.push(&samples[..1000]);
        let held = stretch.held();
        assert!(held > 0);
        stretch.take(usize::MAX);
        stretch.set_speed(1.0);
        stretch.push(&samples[1000..]);
        assert_eq!(stretch.take(usize::MAX), samples[1000 - held..]);
        // The same without another push before the end.
        stretch.set_speed(1.5);
        stretch.push(&samples[..100]);
        stretch.set_speed(1.0);
        stretch.finish();
        assert_eq!(stretch.take(usize::MAX), samples[..100]);
    }

    #[test]
    fn length_follows_the_speed() {
        for (rate, seconds) in [(8000, 1.0), (44_100, 0.3), (48_000, 0.3)] {
            let frames = (f64::from(rate) * seconds) as usize;
            let samples: Vec<f32> = voice(rate, frames).collect();
            for speed in SPEEDS {
                let out = stretched(rate, 1, speed, &samples);
                assert_length(out.len(), frames, speed, rate);
            }
        }
        let samples: Vec<f32> = voice(192_000, 30_000).collect();
        assert_length(
            stretched(192_000, 1, 1.3, &samples).len(),
            30_000,
            1.3,
            192_000,
        );
    }

    /// Ten minutes in tenths of a second. A fraction of a frame lost per pitch period would add up
    /// to far more than one period.
    #[track_caller]
    fn ten_minutes(speed: f32) {
        const RATE: u32 = 4000;
        const FRAMES: usize = RATE as usize * 600;
        let mut stretch = Stretch::new(RATE, 1);
        stretch.set_speed(speed);
        let (mut part, mut got) = (Vec::with_capacity(400), 0);
        for sample in voice(RATE, FRAMES) {
            part.push(sample);
            if part.len() == 400 {
                stretch.push(&part);
                part.clear();
                got += stretch.take(usize::MAX).len();
            }
        }
        stretch.finish();
        got += stretch.available();
        assert_length(got, FRAMES, speed, RATE);
    }

    #[test]
    fn ten_minutes_at_a_third() {
        ten_minutes(0.33);
    }

    #[test]
    fn ten_minutes_at_half() {
        ten_minutes(0.5);
    }

    #[test]
    fn ten_minutes_at_four_fifths() {
        ten_minutes(0.8);
    }

    #[test]
    fn ten_minutes_at_one_and_a_bit() {
        ten_minutes(1.3);
    }

    #[test]
    fn ten_minutes_at_twice() {
        ten_minutes(2.0);
    }

    #[test]
    fn ten_minutes_at_three_times() {
        ten_minutes(3.0);
    }

    #[test]
    fn ten_minutes_at_four_times() {
        ten_minutes(4.0);
    }

    /// Every frame out stands for `speed` frames in, however often the speed changes. A film's
    /// clock can count on that.
    #[test]
    fn changing_the_speed_keeps_the_time() {
        const RATE: u32 = 8000;
        let samples: Vec<f32> = voice(RATE, 60_000).collect();
        let mut stretch = Stretch::new(RATE, 1);
        let (mut heard, mut pushed) = (0.0, 0);
        for (i, part) in samples.chunks(431).enumerate() {
            let speed = [1.5, 0.75, 2.7, 1.0, 0.3, 1.1, 0.5, 2.0, 0.9][i / 2 % 9];
            stretch.set_speed(speed);
            stretch.push(part);
            pushed += part.len();
            heard += stretch.take(usize::MAX).len() as f64 * f64::from(speed);
            let off = pushed as f64 - stretch.held() as f64 - heard;
            assert!(off.abs() <= longest(RATE), "{off} frames off at push {i}");
        }
    }

    #[test]
    fn a_note_keeps_its_pitch() {
        for speed in [0.75, 1.5, 2.0] {
            let out = stretched(48_000, 1, speed, &sine(48_000, 220.0, 0.5, 48_000));
            // The very end can fade into the silence that finish() adds.
            let out = &out[..out.len() - 1200];
            let crossings = out.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0));
            let hertz = crossings.count() as f64 / 2.0 / (out.len() as f64 / 48_000.0);
            assert!((hertz - 220.0).abs() < 2.0, "{hertz} Hz at {speed}x");
        }
    }

    /// Whatever happens to be under way when the sound ends.
    #[test]
    fn the_size_of_a_push_does_not_matter() {
        let samples: Vec<f32> = voice(8000, 8000).collect();
        for speed in SPEEDS {
            for end in [8000, 7600, 7100, 6500] {
                let samples = &samples[..end];
                let whole = stretched(8000, 2, speed, samples);
                assert!(!whole.is_empty());
                for sizes in [&[1][..], &[1, 7, 0, 480, 3, 1024, 401, 2]] {
                    let mut stretch = Stretch::new(8000, 2);
                    stretch.set_speed(speed);
                    let (mut rest, mut out) = (samples, Vec::new());
                    let mut sizes = sizes.iter().cycle();
                    while !rest.is_empty() {
                        let frames = *sizes.next().unwrap();
                        let (part, after) = rest.split_at(rest.len().min(frames * 2));
                        stretch.push(part);
                        out.extend(stretch.take(frames));
                        rest = after;
                    }
                    stretch.finish();
                    out.extend(stretch.take(usize::MAX));
                    assert!(out == whole, "{speed}x differs");
                }
            }
        }
    }

    /// A slope has no period, so a fade that begins or ends in the wrong place shows as a step.
    #[test]
    fn joins_do_not_click() {
        let slope: Vec<f32> = (0..4000).map(|i| i as f32 / 4400.0).collect();
        for speed in SPEEDS {
            let mut stretch = Stretch::new(8000, 1);
            stretch.set_speed(speed);
            stretch.push(&slope);
            let out = stretch.take(usize::MAX);
            assert_eq!(out[0], 0.0);
            // In steps of the slope. A fade covers what it leaves out or repeats, so it is steeper,
            // and a click would be 20 or more.
            let steepest = out
                .windows(2)
                .fold(0.0f32, |most, w| most.max((w[1] - w[0]).abs() * 4400.0));
            let limit = speed.max(1.0 / speed) + 1.0;
            assert!(steepest < limit, "{steepest} at {speed}x");
        }
    }

    #[test]
    fn finds_the_period() {
        // 100 frames, over and over.
        let mix: Vec<i16> = (0..400).map(|i| (i % 100) * (i % 100)).collect();
        let found = find_period(&mix, 20, 200);
        assert_eq!((found.period, found.least), (100, 0));
        assert!(found.most > 1000);
        // The largest difference there is.
        let mix: Vec<i16> = (0..8)
            .map(|i| if i < 2 { i16::MIN } else { i16::MAX })
            .collect();
        let found = find_period(&mix, 2, 2);
        assert_eq!((found.least, found.most), (65_535, 65_535));
    }

    #[test]
    fn a_poor_match_keeps_the_last_period() {
        let found = |least, most| Match {
            period: 1,
            least,
            most,
        };
        let last = found(10, 0);
        assert!(last.fits_better_than(found(16, 48)));
        assert!(!last.fits_better_than(found(15, 45)), "not much worse");
        assert!(!last.fits_better_than(found(16, 49)), "a clear match");
        assert!(!last.fits_better_than(found(0, 0)), "a perfect match");
    }

    #[test]
    fn channels_stay_together_and_apart() {
        for speed in [0.4, 0.75, 1.5, 2.7] {
            let tone = sine(48_000, 220.0, 0.5, 20_000);
            let samples: Vec<f32> = tone.iter().flat_map(|&x| [x, 0.0, x * 0.5]).collect();
            let out = stretched(48_000, 3, speed, &samples);
            assert!(out.iter().any(|&x| x > 0.4));
            for frame in out.chunks(3) {
                assert_eq!(frame[1], 0.0);
                assert_eq!(frame[2], frame[0] * 0.5);
            }
        }
    }

    #[test]
    fn silence_stays_silent() {
        for speed in SPEEDS {
            let out = stretched(8000, 2, speed, &[0.0; 16_000]);
            assert_length(out.len() / 2, 8000, speed, 8000);
            assert!(out.iter().all(|&x| x == 0.0));
        }
    }

    #[test]
    fn loud_sound_is_not_clipped() {
        for speed in [0.4, 0.75, 1.5, 2.7] {
            let out = stretched(8000, 1, speed, &sine(8000, 100.0, 4.0, 8000));
            let peak = out.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
            assert!((3.9..=4.0).contains(&peak), "{peak} at {speed}x");
        }
    }

    /// Noise matches itself so poorly that a period remembered from the silence would be used.
    #[test]
    fn clear_and_finish_start_over() {
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..5000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                seed as i32 as f32 / i32::MAX as f32
            })
            .collect();
        for speed in SPEEDS {
            let fresh = stretched(8000, 1, speed, &noise);
            let mut stretch = Stretch::new(8000, 1);
            stretch.set_speed(speed);
            stretch.push(&[0.0; 3333]);
            stretch.clear();
            assert_eq!((stretch.available(), stretch.held()), (0, 0));
            stretch.finish();
            assert_eq!(stretch.available(), 0);
            assert_eq!(stretch.speed(), speed);
            stretch.push(&noise);
            stretch.finish();
            assert_eq!(stretch.held(), 0);
            // A second end adds nothing.
            stretch.finish();
            assert!(stretch.take(usize::MAX) == fresh, "{speed}x after clear");
            stretch.push(&[0.0; 3333]);
            stretch.finish();
            stretch.take(usize::MAX);
            stretch.push(&noise);
            stretch.finish();
            assert!(stretch.take(usize::MAX) == fresh, "{speed}x after finish");
        }
    }

    #[test]
    fn holds_no_more_than_two_long_periods() {
        for speed in SPEEDS {
            let mut stretch = Stretch::new(8000, 1);
            stretch.set_speed(speed);
            for part in voice(8000, 8000).collect::<Vec<_>>().chunks(333) {
                stretch.push(part);
                assert!(stretch.held() < 400, "{} at {speed}x", stretch.held());
            }
        }
    }

    #[test]
    fn speed_has_limits() {
        let mut stretch = Stretch::new(48_000, 2);
        for (asked, got) in [
            (1.5, 1.5),
            (0.0, 0.25),
            (-3.0, 0.25),
            (100.0, 4.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
            (f32::NEG_INFINITY, 1.0),
        ] {
            stretch.set_speed(asked);
            assert_eq!(stretch.speed(), got, "{asked}");
        }
    }

    #[test]
    fn odd_input_is_harmless() {
        let samples: Vec<f32> = voice(8000, 4001).collect();
        // No rate or no channels: nothing comes out.
        for (rate, channels) in [(0, 2), (48_000, 0), (0, 0)] {
            assert!(stretched(rate, channels, 1.5, &samples).is_empty());
            assert!(stretched(rate, channels, 1.0, &samples).is_empty());
        }
        // Rates and channel counts that no file has.
        stretched(u32::MAX, 1, 4.0, &samples);
        for (rate, channels) in [(1, 1), (8000, 8), (8000, usize::MAX)] {
            for speed in [0.25, 0.75, 1.0, 1.1, 4.0] {
                stretched(rate, channels, speed, &samples);
            }
        }
        // Half a frame at the end of a push is dropped.
        let whole = stretched(8000, 2, 1.5, &samples[..4000]);
        assert!(!whole.is_empty());
        assert_eq!(stretched(8000, 2, 1.5, &samples), whole);
        // Nothing at all.
        assert!(stretched(8000, 2, 1.5, &[]).is_empty());
        // Damaged sound is still the right length.
        for bad in [f32::NAN, f32::INFINITY, f32::MIN, f32::MAX] {
            let mut samples = samples.clone();
            samples[500..1500].fill(bad);
            samples[2000] = bad;
            for speed in SPEEDS {
                let out = stretched(8000, 1, speed, &samples);
                assert_length(out.len(), samples.len(), speed, 8000);
            }
        }
    }
}
