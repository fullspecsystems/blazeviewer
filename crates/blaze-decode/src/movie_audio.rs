//! Movie PCM before the player's volume and mute. Only stereo-only sinks
//! need a fold. A native sink keeps the original speakers and samples unless
//! the listener explicitly enables volume leveling.

const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
const CEILING: f32 = 0.89125; // -1 dBFS sample peak, leaving some reconstruction headroom
const TARGET_POWER: f32 = 0.012589; // -19 dBFS mean square

/// Channel positions in FFmpeg native / WAVE mask order. Match a float stereo
/// mix: keep the fronts, split dialogue at equal power, send each surround
/// to its own side. LFE is a separate effects feed, not a bass management mix.
fn weights(speaker: u32) -> [f32; 2] {
    match speaker {
        0 => [1., 0.],
        1 => [0., 1.],
        2 => [SIDE, SIDE],
        3 | 35 => [0., 0.], // LFE / LFE2
        4 | 6 | 9 | 12 | 15 | 29 | 31 | 33 | 36 | 39 | 41 | 43 | 61 => [SIDE, 0.],
        5 | 7 | 10 | 14 | 17 | 30 | 32 | 34 | 37 | 40 | 42 | 44 | 62 => [0., SIDE],
        _ => [0.5, 0.5], // back centre, heights on the centre line, unknown
    }
}

fn stereo_matrix(channels: usize, mask: Option<u64>) -> Vec<[f32; 2]> {
    let mut mask = mask
        .filter(|m| m.count_ones() as usize == channels)
        .unwrap_or(match channels {
            3 => 0x7,
            4 => 0x33,
            5 => 0x37,
            6 => 0x3f,
            7 => 0x13f,
            _ => 0x63f,
        });
    (0..channels)
        .map(|i| {
            if mask == 0 {
                return weights(4 + (i % 2) as u32);
            }
            let speaker = mask.trailing_zeros();
            mask &= mask - 1;
            weights(speaker)
        })
        .collect()
}

/// Per-track state. The caller owns the interleaved FIFO and fills it with
/// a few extra frames before pulling. No delay samples, clock shift or lost
/// tail at EOF. All channels share a gain to preserve the sound stage.
pub struct MovieMix {
    matrix: Vec<[f32; 2]>,
    channels: usize,
    night_mode: bool,
    ahead: usize,
    attack: f32,
    release: f32,
    power_attack: f32,
    power_release: f32,
    power: f32,
    limit: f32,
    target: f32,
    hold: usize,
}

impl MovieMix {
    pub fn new(
        rate: u32,
        channels: usize,
        mask: Option<u64>,
        stereo: bool,
        night_mode: bool,
    ) -> Self {
        let fold = stereo && channels > 2;
        let hz = rate.clamp(1, 384000) as f32;
        let ahead = if fold || night_mode {
            (hz * 0.005).round().max(1.) as usize
        } else {
            0
        };
        Self {
            matrix: if fold {
                stereo_matrix(channels, mask)
            } else {
                vec![]
            },
            channels: if fold { 2 } else { channels.max(1) },
            night_mode,
            ahead,
            attack: (7.0 / ahead.max(1) as f32).min(1.),
            release: (1. / (0.12 * hz)).min(1.),
            power_attack: (1. / (0.08 * hz)).min(1.),
            power_release: (1. / (1.5 * hz)).min(1.),
            power: TARGET_POWER,
            limit: 1.,
            target: 1.,
            hold: 0,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn night_mode(&self) -> bool {
        self.night_mode
    }
    pub fn lookahead_samples(&self) -> usize {
        self.ahead * self.channels
    }
    pub fn reset(&mut self) {
        self.power = TARGET_POWER;
        self.limit = 1.;
        self.target = 1.;
        self.hold = 0;
    }

    /// Append full frames to the caller's pending buffer at unclipped float levels.
    pub fn append(&self, src: &[f32], out: &mut Vec<f32>) {
        if self.matrix.is_empty() {
            out.extend_from_slice(src);
            return;
        }
        let n = self.matrix.len();
        out.reserve(src.len() / n * 2);
        for frame in src.chunks_exact(n) {
            let mut lr = [0., 0.];
            for (&s, &[l, r]) in frame.iter().zip(&self.matrix) {
                lr[0] += l * s;
                lr[1] += r * s;
            }
            out.extend_from_slice(&lr);
        }
    }

    /// Process exactly the first 'take' samples. Look ahead into the remaining
    /// unprocessed frames. At EOF (or on the very first frame), the instantaneous
    /// linked ceiling also catches peaks with less than a full attack window.
    pub fn process(&mut self, pending: &mut [f32], take: usize) {
        if self.ahead == 0 {
            return;
        }
        let ch = self.channels;
        let ahead = self.lookahead_samples();
        for i in (0..take).step_by(ch) {
            let future = pending.get(i + ahead..i + ahead + ch).map_or(0., peak);
            let frame = &mut pending[i..i + ch];
            let gain = if self.night_mode {
                // Roughly 2:1 around the reference level. The slow return and
                // +9 dB maximum keep quiet gaps from turning into a noise swell.
                let energy = frame.iter().map(|s| s * s).sum::<f32>() / ch as f32;
                let c = if energy > self.power {
                    self.power_attack
                } else {
                    self.power_release
                };
                self.power += c * (energy.min(64.) - self.power);
                (TARGET_POWER / self.power.max(0.00001))
                    .sqrt()
                    .sqrt()
                    .clamp(0.5, 2.818)
            } else {
                1.
            };
            // Hold a reduction until the peak it protects has passed. The
            // attack covers seven time constants before that sample arrives.
            let next = ceiling_gain(future * gain);
            if self.hold == 0 || next <= self.target {
                self.hold = self.ahead;
                self.target = next;
            }
            self.hold -= 1;
            let c = if self.target < self.limit {
                self.attack
            } else {
                self.release
            };
            self.limit += (self.target - self.limit) * c;
            self.limit = self.limit.min(ceiling_gain(peak(frame) * gain));
            let scale = gain * self.limit;
            for s in frame {
                *s = if s.is_finite() { *s * scale } else { 0. };
            }
        }
    }
}

fn peak(frame: &[f32]) -> f32 {
    frame.iter().fold(0.0, |p, x| p.max(x.abs()))
}
fn ceiling_gain(peak: f32) -> f32 {
    if peak > CEILING {
        CEILING / peak
    } else {
        1.
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn render(mix: &mut MovieMix, src: &[f32], frames: usize) -> Vec<f32> {
        let mut data = vec![];
        mix.append(src, &mut data);
        let step = frames * mix.channels();
        for i in (0..data.len()).step_by(step) {
            let take = step.min(data.len() - i);
            mix.process(&mut data[i..], take);
        }
        data
    }

    #[test]
    fn isolated_speakers_match_float_stereo_including_side_back_and_quad() {
        let left = [1., 0.];
        let right = [0., 1.];
        let center = [SIDE, SIDE];
        let sub = [0., 0.];
        let sl = [SIDE, 0.];
        let sr = [0., SIDE];
        for (mask, matrix) in [
            (0x60f, vec![left, right, center, sub, sl, sr]),
            (0x3f, vec![left, right, center, sub, sl, sr]),
            (0x63f, vec![left, right, center, sub, sl, sr, sl, sr]),
            (0x37, vec![left, right, center, sl, sr]),
            (0x33, vec![left, right, sl, sr]),
            (0xb, vec![left, right, sub]),
            (0x107, vec![left, right, center, [0.5, 0.5]]),
        ] {
            let n = matrix.len();
            let mut mix = MovieMix::new(48000, n, Some(mask), true, false);
            for (ch, pair) in matrix.iter().enumerate() {
                let mut src = vec![0.; n * 480];
                for (i, f) in src.chunks_exact_mut(n).enumerate() {
                    f[ch] = 0.4 * (i as f32 * 0.108).sin();
                }
                let out = render(&mut mix, &src, 35);
                for (s, o) in src.chunks_exact(n).zip(out.chunks_exact(2)) {
                    assert!(
                        (o[0] - pair[0] * s[ch]).abs() < 1e-6
                            && (o[1] - pair[1] * s[ch]).abs() < 1e-6,
                        "{mask:x} speaker {ch}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_processing_or_extra_buffering_for_native_output_by_default() {
        for n in [1, 2, 6, 8] {
            let mut m = MovieMix::new(44100, n, None, n <= 2, false);
            let src = vec![0.985; n * 4096];
            assert_eq!(m.lookahead_samples(), 0);
            assert_eq!(render(&mut m, &src, 129), src);
        }
    }

    #[test]
    fn peaks_are_anticipated_linked_chunk_independent_and_recover_after_a_cut() {
        let mut m = MovieMix::new(48000, 8, None, true, false);
        let mut src = [0.25, -0.125, 0., 0., 0., 0., 0., 0.].repeat(96000);
        src[8000..8008].copy_from_slice(&[1., -0.5, 0., 0., 1., -0.5, 1., -0.5]);
        src[8 * 90000..].fill(-1.);
        let out = render(&mut m, &src, 31);
        assert_eq!(out.len(), 192000);
        assert_eq!(out[0], 0.25);
        assert!(out[1998] < 0.2, "attack before the peak");
        assert!(out[2000] > 0.84 && (out[2000] + 2. * out[2001]).abs() < 1e-6);
        assert!(out.iter().all(|s| s.abs() <= 0.892));
        assert!((out[170000] - 0.25).abs() < 0.001);
        m.reset();
        assert_eq!(render(&mut m, &src, 2048), out);
        m.reset();
        let hot = render(&mut m, &[1.; 8], 1);
        assert!(hot[0] > 0.8 && hot[0] <= 0.892);
    }

    #[test]
    fn leveling_lifts_soft_scenes_controls_loud_ones_and_preserves_silence() {
        for rate in [44100, 48000, 96000] {
            let mut m = MovieMix::new(rate, 2, Some(3), false, true);
            let src = [0.02, -0.02].repeat(rate as usize * 7);
            let quiet = render(&mut m, &src, 4096);
            let q = *quiet.last().unwrap();
            assert!((-0.057..-0.043).contains(&q), "quiet {q}");
            let loud = render(&mut m, &[0.75, -0.75].repeat(rate as usize), 1024);
            assert!(loud.iter().all(|x| x.abs() <= 0.892));
            assert!(loud.last().unwrap().abs() < 0.55);
            m.reset();
            assert_eq!(render(&mut m, &[0.; 128], 1), vec![0.; 128]);
        }
    }
}
