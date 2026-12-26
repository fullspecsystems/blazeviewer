//! How loud a voice is in each of 80 bands, a hundred times a second: what a network makes a voice print from.
//!
//! These are Kaldi's filter banks as WeSpeaker was trained with: 25 ms at a time, 10 ms apart, with a Hamming window,
//! and bands that are as wide as the ear hears them (the mel scale) from 20 Hz to 8 kHz.

/// Bands, and the steps in a window of ten seconds.
pub const BANDS: usize = 80;
pub const STEPS: usize = 998;
/// Samples from one step to the next, and as many as each looks at.
pub const APART: usize = 160;
const LOOK: usize = 400;
const SIZE: usize = 512;
/// Perfect silence is this and not less.
const LEAST: f32 = f32::EPSILON;

pub struct Bands {
    hamming: Vec<f32>,
    /// The circle's points for the Fourier transform, as cosine and sine.
    circle: Vec<(f32, f32)>,
    /// For each band its first frequency, and how much of that one and the next ones it has.
    bands: Vec<(usize, Vec<f32>)>,
}

impl Default for Bands {
    fn default() -> Bands {
        use std::f64::consts::TAU;
        let hamming = |i: usize| 0.54 - 0.46 * (TAU * i as f64 / (LOOK - 1) as f64).cos();
        let point = |i: usize| {
            let (sin, cos) = (-TAU * i as f64 / SIZE as f64).sin_cos();
            (cos as f32, sin as f32)
        };
        let mel = |hz: f64| 1127.0 * (1.0 + hz / 700.0).ln();
        let (low, high) = (mel(20.0), mel(8000.0));
        let wide = (high - low) / (BANDS + 1) as f64;
        let band = |b: usize| {
            let left = low + b as f64 * wide;
            let share = |f: usize| {
                let at = (mel(f as f64 * 16_000.0 / SIZE as f64) - left) / wide;
                at.min(2.0 - at).max(0.0) as f32
            };
            let first = (0..SIZE / 2).find(|f| share(*f) > 0.0).unwrap_or(0);
            let shares = (first..SIZE / 2).map(share);
            (first, shares.take_while(|s| *s > 0.0).collect())
        };
        Bands {
            hamming: (0..LOOK).map(|i| hamming(i) as f32).collect(),
            circle: (0..SIZE / 2).map(point).collect(),
            bands: (0..BANDS).map(band).collect(),
        }
    }
}

impl Bands {
    /// For each step in `sound` the loudness of all bands, as far as there's a whole look.
    pub fn of(&self, sound: &[f32]) -> Vec<[f32; BANDS]> {
        let steps = (sound.len() + APART).saturating_sub(LOOK) / APART;
        let mut all = vec![[LEAST.ln(); BANDS]; steps];
        let mut two = vec![(0.0f32, 0.0f32); SIZE];
        // Two steps at once, one as the real numbers and one as the imaginary ones.
        for (pair, out) in all.chunks_mut(2).enumerate() {
            two.fill((0.0, 0.0));
            for i in 0..out.len() {
                let from = (2 * pair + i) * APART;
                self.prepare(&sound[from..from + LOOK], |at, x| match i {
                    0 => two[at].0 = x,
                    _ => two[at].1 = x,
                });
            }
            self.transform(&mut two);
            let power = |f: usize| {
                let ((a, b), (c, d)) = (two[f], two[(SIZE - f) % SIZE]);
                let one = ((a + c) * (a + c) + (b - d) * (b - d)) / 4.0;
                let other = ((b + d) * (b + d) + (c - a) * (c - a)) / 4.0;
                [one, other]
            };
            for (b, (first, shares)) in self.bands.iter().enumerate() {
                let mut sums = [0.0f32; 2];
                for (f, share) in (*first..).zip(shares) {
                    let power = power(f);
                    sums[0] += share * power[0];
                    sums[1] += share * power[1];
                }
                for (out, sum) in out.iter_mut().zip(sums) {
                    out[b] = sum.max(LEAST).ln();
                }
            }
        }
        all
    }

    /// One look: without its mean, with high notes lifted, and soft at both ends.
    fn prepare(&self, look: &[f32], mut put: impl FnMut(usize, f32)) {
        // As 16-bit numbers, which it was trained with.
        let mean = look.iter().sum::<f32>() / LOOK as f32;
        let mut before = look[0] - mean;
        for (i, (x, h)) in look.iter().zip(&self.hamming).enumerate() {
            let x = x - mean;
            put(i, (x - 0.97 * before) * 32_768.0 * h);
            before = x;
        }
    }

    /// The Fourier transform, in place.
    fn transform(&self, x: &mut [(f32, f32)]) {
        let bits = SIZE.trailing_zeros();
        for i in 0..SIZE {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                x.swap(i, j);
            }
        }
        let mut half = 1;
        while half < SIZE {
            let by = SIZE / (2 * half);
            for part in x.chunks_exact_mut(2 * half) {
                let (a, b) = part.split_at_mut(half);
                for ((a, b), w) in a.iter_mut().zip(b).zip(self.circle.iter().step_by(by)) {
                    let turned = (b.0 * w.0 - b.1 * w.1, b.0 * w.1 + b.1 * w.0);
                    *b = (a.0 - turned.0, a.1 - turned.1);
                    *a = (a.0 + turned.0, a.1 + turned.1);
                }
            }
            half *= 2;
        }
    }
}

/// A window's steps as the network wants them: band by band, each without its mean. Perfect silence, as after the end of
/// a file, is far below everything else and doesn't count for that.
pub fn window(steps: &[[f32; BANDS]]) -> Vec<f32> {
    let floor = LEAST.ln();
    let loud = |s: &&[f32; BANDS]| s.iter().any(|x| *x > floor);
    let count = steps.iter().filter(loud).count().max(1) as f32;
    let mut all = Vec::with_capacity(BANDS * steps.len());
    for band in 0..BANDS {
        let mean = steps.iter().filter(loud).map(|s| s[band]).sum::<f32>() / count;
        all.extend(steps.iter().map(|s| s[band] - mean));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, samples: usize) -> Vec<f32> {
        let at = |i: usize| (std::f32::consts::TAU * hz * i as f32 / 16_000.0).sin() * 0.3;
        (0..samples).map(at).collect()
    }

    /// The band of `hz`, as the ear hears it.
    fn band(hz: f32) -> usize {
        let mel = |hz: f32| (1.0 + hz / 700.0).ln();
        let part = (mel(hz) - mel(20.0)) / (mel(8000.0) - mel(20.0));
        (part * (BANDS + 1) as f32).round() as usize - 1
    }

    #[test]
    fn a_tone_is_loud_in_its_band_at_every_step() {
        let bands = Bands::default();
        for hz in [200.0, 440.0, 1000.0, 3000.0, 7000.0] {
            // An odd number of steps too: they're worked out in pairs.
            for steps in [1, 2, 7] {
                let all = bands.of(&tone(hz, LOOK + (steps - 1) * APART));
                assert_eq!(all.len(), steps);
                for step in &all {
                    let loudest = (0..BANDS).max_by(|a, b| step[*a].total_cmp(&step[*b]));
                    assert!(loudest.unwrap().abs_diff(band(hz)) <= 1, "{hz} Hz");
                }
            }
        }
        assert!(bands.of(&tone(200.0, LOOK - 1)).is_empty());
    }

    /// Ten times as loud is a hundredfold power, whatever the band. What it is exactly was compared with the original
    /// (#307): the same to five decimals.
    #[test]
    fn its_as_loud_as_it_is() {
        let bands = Bands::default();
        let (loud, soft): (Vec<f32>, Vec<f32>) =
            tone(440.0, 800).iter().map(|x| (*x, x / 10.0)).unzip();
        let at = band(440.0);
        let apart = bands.of(&loud)[1][at] - bands.of(&soft)[1][at];
        assert!((apart - 100f32.ln()).abs() < 1e-3, "{apart}");
        assert_eq!(bands.of(&[0.0; LOOK])[0], [LEAST.ln(); BANDS]);
    }

    #[test]
    fn silence_doesnt_change_what_the_rest_is_compared_with() {
        let bands = Bands::default();
        let mut sound = tone(440.0, 80_000);
        sound
            .iter_mut()
            .enumerate()
            .for_each(|(i, x)| *x *= 1.0 + (i / 9000) as f32);
        let alone = bands.of(&sound);
        sound.resize(160_000, 0.0);
        let padded = window(&bands.of(&sound));
        assert_eq!(padded.len(), BANDS * STEPS);
        let alone = window(&alone);
        let steps = alone.len() / BANDS;
        for band in [10, 40] {
            let (a, b) = (alone[band * steps + 100], padded[band * STEPS + 100]);
            assert!((a - b).abs() < 0.1, "{a} {b}");
        }
    }
}
