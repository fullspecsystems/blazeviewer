//! A streaming sample-rate converter for the audio engine's fallback path (`wasapi_audio.rs`): when an output refuses
//! the sound's own format, the engine writes in the device's mix format, and a 44.1 kHz song on a 48 kHz device played
//! 9% too fast and too high, since nothing converted it (review, 2026-12-28). The direct path needs none: Windows
//! converts there.
//!
//! A windowed sinc (Hann, 16 taps each side), with the cutoff below the lower of the two Nyquist limits, precomputed for
//! 1024 phases. It keeps what it needs of each chunk for the next, so chunks join without a seam, and it adds no delay
//! to the sound's timing: output frame `n` is the input at `n × in/out`.

/// Taps on each side of the point being made.
const HALF: usize = 16;
/// Phases the kernel is worked out for.
const PHASES: usize = 1024;

pub struct Resampler {
    channels: usize,
    /// Input frames per output frame, as `from / to`: the position is kept exactly, so chunks of any size give the same.
    from: u64,
    to: u64,
    /// `PHASES + 1` rows of `2 × HALF` weights.
    kernel: Vec<f32>,
    /// Input not yet used up, interleaved, `HALF` frames of the past before `at`.
    held: Vec<f32>,
    /// Where the next output frame is, in `1 / to` of an input frame from the start of `held`.
    at: u64,
}

impl Resampler {
    pub fn new(from: u32, to: u32, channels: usize) -> Resampler {
        let (from, to) = (u64::from(from.max(1)), u64::from(to.max(1)));
        let step = from as f64 / to as f64;
        // Below the lower Nyquist limit, with room for the window's slope.
        let cutoff = 0.92 * (1.0 / step).min(1.0);
        let mut kernel = Vec::with_capacity((PHASES + 1) * 2 * HALF);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let mut row: Vec<f64> = (0..2 * HALF)
                .map(|k| {
                    // Tap k is input frame floor(at) - HALF + 1 + k; its distance from `at`.
                    let x = (k as f64 - (HALF as f64 - 1.0)) - frac;
                    let window = 0.5 + 0.5 * (std::f64::consts::PI * x / HALF as f64).cos();
                    let y = std::f64::consts::PI * cutoff * x;
                    let sinc = if y.abs() < 1e-12 { 1.0 } else { y.sin() / y };
                    if x.abs() >= HALF as f64 {
                        0.0
                    } else {
                        cutoff * sinc * window
                    }
                })
                .collect();
            // Exactly unity gain at every phase, so a steady level stays steady.
            let sum: f64 = row.iter().sum();
            row.iter_mut().for_each(|w| *w /= sum);
            kernel.extend(row.into_iter().map(|w| w as f32));
        }
        Resampler {
            channels: channels.max(1),
            from,
            to,
            kernel,
            held: vec![0.0; HALF * channels.max(1)],
            at: HALF as u64 * to,
        }
    }

    /// Forget what's held: the sound starts again somewhere else.
    pub fn reset(&mut self) {
        self.held.clear();
        self.held.resize(HALF * self.channels, 0.0);
        self.at = HALF as u64 * self.to;
    }

    /// The converted frames that `input` (interleaved) makes ready.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let c = self.channels;
        self.held.extend_from_slice(input);
        let frames = self.held.len() / c;
        let ahead = (input.len() / c) as u64 * self.to / self.from + 1;
        let mut out = Vec::with_capacity(ahead as usize * c);
        while self.at / self.to + (HALF as u64) < frames as u64 {
            let whole = (self.at / self.to) as usize;
            let frac = (self.at % self.to) as f64 / self.to as f64;
            let phase = (frac * PHASES as f64).round() as usize;
            let row = &self.kernel[phase * 2 * HALF..(phase + 1) * 2 * HALF];
            let first = whole + 1 - HALF;
            for ch in 0..c {
                let mut sum = 0.0f32;
                for (k, w) in row.iter().enumerate() {
                    sum += self.held[(first + k) * c + ch] * w;
                }
                out.push(sum);
            }
            self.at += self.from;
        }
        // Keep HALF frames before the next point.
        let drop = ((self.at / self.to) as usize).saturating_sub(HALF);
        if drop > 0 {
            self.held.drain(..drop * c);
            self.at -= drop as u64 * self.to;
        }
        out
    }

    /// What's still held, made into frames: the sound has ended.
    pub fn flush(&mut self) -> Vec<f32> {
        let silence = vec![0.0; HALF * self.channels];
        let out = self.process(&silence);
        self.reset();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, rate: f64, seconds: f64, channels: usize) -> Vec<f32> {
        let n = (rate * seconds) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32 * 0.5;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    /// The pitch of a mono signal, from its zero crossings.
    fn pitch(s: &[f32], rate: f64) -> f64 {
        let ups: Vec<f64> = s
            .windows(2)
            .enumerate()
            .filter(|(_, p)| p[0] < 0.0 && p[1] >= 0.0)
            .map(|(i, p)| i as f64 + f64::from(p[0] / (p[0] - p[1])))
            .collect();
        (ups.len() - 1) as f64 * rate / (ups[ups.len() - 1] - ups[0])
    }

    /// 44.1 kHz on a 48 kHz device: the same pitch, the same length, not 9% higher.
    #[test]
    fn a_song_keeps_its_pitch_and_length_on_another_rate() {
        for (from, to) in [
            (44_100u32, 48_000u32),
            (48_000, 44_100),
            (22_050, 48_000),
            (96_000, 48_000),
        ] {
            let input = sine(1_000.0, f64::from(from), 1.0, 1);
            let mut r = Resampler::new(from, to, 1);
            let mut out = r.process(&input);
            out.extend(r.flush());
            let expected = f64::from(to);
            assert!(
                (out.len() as f64 - expected).abs() <= 2.0,
                "{from}->{to}: {} frames",
                out.len()
            );
            let p = pitch(&out[200..out.len() - 200], f64::from(to));
            assert!((p - 1_000.0).abs() < 1.0, "{from}->{to}: {p:.2} Hz");
        }
    }

    /// In chunks of any size, the same as in one go: no seam where chunks meet.
    #[test]
    fn chunks_join_without_a_seam() {
        let input = sine(3_000.0, 44_100.0, 0.5, 2);
        let mut whole = Resampler::new(44_100, 48_000, 2);
        let mut one = whole.process(&input);
        one.extend(whole.flush());
        let mut pieces = Resampler::new(44_100, 48_000, 2);
        let mut many = Vec::new();
        for chunk in input.chunks(2 * 441 + 6) {
            many.extend(pieces.process(chunk));
        }
        many.extend(pieces.flush());
        assert_eq!(one.len(), many.len());
        let worst = one
            .iter()
            .zip(&many)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 1e-5, "{worst}");
    }

    /// The level stays where it was, and the start isn't shifted in time.
    #[test]
    fn level_and_timing_are_kept() {
        let input = sine(440.0, 44_100.0, 1.0, 1);
        let mut r = Resampler::new(44_100, 48_000, 1);
        let out = r.process(&input);
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        let (a, b) = (rms(&input[4410..39690]), rms(&out[4800..43200]));
        assert!((a - b).abs() < 0.005, "{a} {b}");
        // Frame n of the output is the input at n × 44100/48000: compare with the sine itself there.
        for n in [1_000usize, 20_000, 40_000] {
            let t = n as f64 * 44_100.0 / 48_000.0;
            let want = (std::f64::consts::TAU * 440.0 * t / 44_100.0).sin() as f32 * 0.5;
            assert!(
                (out[n] - want).abs() < 0.01,
                "frame {n}: {} vs {want}",
                out[n]
            );
        }
    }
}
