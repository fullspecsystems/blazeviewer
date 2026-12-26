//! Which frequencies are in a song over its length (task #179, audio plan §7), from the same samples as
//! its waveform. Someone who prefers it sees it in the waveform's place.
//!
//! Like the waveform's bins, every column covers the same time, and when there are too many, each two
//! become one. The colours are here, too, so that every shell shows the same picture.

use std::sync::Arc;

/// From bottom to top.
pub const BANDS: usize = 128;
/// Enough for one per pixel in the largest place it gets.
const COLUMNS: usize = 2048;
/// Frames in a column to begin with, and the most between two looks, at 44.1 and 48 kHz.
#[cfg(feature = "ffprobe")]
const FINEST: u64 = 256;
#[cfg(feature = "ffprobe")]
const HOP: u64 = 1024;
/// The lowest and the highest frequency shown.
const RANGE: (f32, f32) = (50.0, 20_000.0);
/// What's so much quieter than the loudest isn't shown.
const DEPTH: f32 = 75.0;
/// A level is a step of so many dB, and the first is silence.
const STEP: f32 = 0.5;

/// What there is of it. Cheap to hand around.
#[derive(Clone, Debug, PartialEq)]
pub struct Spectrogram {
    /// [`BANDS`] for each column, from the lowest.
    levels: Arc<[u8]>,
    per_column: u64,
}

/// Pixels from the top left, with red, green, blue and alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Spectrogram {
    /// For a song of `total` frames. What hasn't been read yet is clear.
    pub fn picture(&self, total: u64) -> Picture {
        let columns = self.levels.len() / BANDS;
        // At first a column is so short that the whole song would have far too many. Several share a
        // pixel then, so that everything is where it belongs from the start.
        let all = (total.div_ceil(self.per_column.max(1)) as usize).max(columns.max(1));
        let width = all.min(COLUMNS);
        let shown = self.shared(columns, all, width);
        let levels = shown.as_deref().unwrap_or(&self.levels);
        // A quiet song uses all of the colours, but near silence stays dark.
        let loudest = self.levels.iter().copied().max().unwrap_or(0).max(150);
        let colors: Vec<[u8; 4]> = (0..=255_u8)
            .map(|level| {
                let below = f32::from(loudest.saturating_sub(level)) * STEP;
                color(1.0 - below / DEPTH)
            })
            .collect();
        let mut rgba = vec![0; width * BANDS * 4];
        for (x, column) in levels.chunks_exact(BANDS).enumerate() {
            for (band, &level) in column.iter().enumerate() {
                let at = ((BANDS - 1 - band) * width + x) * 4;
                rgba[at..at + 4].copy_from_slice(&colors[usize::from(level)]);
            }
        }
        Picture {
            width,
            height: BANDS,
            rgba,
        }
    }

    /// How high the song sounds in each of `count` equal parts, from 0 for a deep bass to 1 for a hiss
    /// (task #301). It's the middle of what's heard, weighed by loudness, and high tones count for more,
    /// as they do for people. Neighbours are averaged, or it would flicker like a barcode. What hasn't
    /// been read yet has the last one's.
    pub fn heights(&self, total: u64, count: usize) -> Vec<f32> {
        /// The lowest and the highest that have a color of their own.
        const SHOWN: (f32, f32) = (110.0, 2600.0);
        /// It makes up for a band being the strongest tone in it, not all of them: with this the colors are
        /// those of the pictures the owner chose from.
        const TILT: f32 = 1.12;
        /// Of the whole width, one standard deviation.
        const BLUR: f32 = 0.0035;
        let (low, high) = (RANGE.0.log2(), RANGE.1.log2());
        let pitch = |band: usize| low + (high - low) * (band as f32 + 0.5) / BANDS as f32;
        let weights: Vec<(f32, f32)> = (0..BANDS)
            .map(|band| {
                (
                    pitch(band),
                    2f32.powf((pitch(band) - 1000f32.log2()) * TILT),
                )
            })
            .collect();
        let powers: Vec<f32> = (0..=255_u8)
            .map(|l| {
                if l == 0 {
                    0.0
                } else {
                    10f32.powf(f32::from(l) * STEP / 10.0)
                }
            })
            .collect();
        // For each column its loudness, and that times its pitch.
        let sums: Vec<[f32; 2]> = self
            .levels
            .chunks_exact(BANDS)
            .map(|column| {
                let bands = column.iter().zip(&weights);
                bands.fold([0.0; 2], |[all, high], (&level, (pitch, weight))| {
                    let power = powers[usize::from(level)] * weight;
                    [all + power, high + power * pitch]
                })
            })
            .collect();
        let columns = (total as f32 / self.per_column.max(1) as f32).max(sums.len() as f32);
        let blur = (BLUR * columns).max(0.3);
        let mut last = 0.5;
        (0..count)
            .map(|i| {
                let middle = (i as f32 + 0.5) / count as f32 * columns - 0.5;
                let from = (middle - 3.0 * blur).ceil().max(0.0) as usize;
                let to = ((middle + 3.0 * blur) as usize + 1).min(sums.len());
                let mut near = [0.0f32; 2];
                for (c, sum) in sums.iter().enumerate().take(to).skip(from) {
                    let away = (c as f32 - middle) / blur;
                    let share = (-0.5 * away * away).exp();
                    near = [near[0] + sum[0] * share, near[1] + sum[1] * share];
                }
                if near[0] > 0.0 {
                    let (low, high) = (SHOWN.0.log2(), SHOWN.1.log2());
                    last = ((near[1] / near[0] - low) / (high - low)).clamp(0.0, 1.0);
                }
                last
            })
            .collect()
    }

    /// The mean of those columns that share a pixel, when `all` of them would need more than `width`.
    fn shared(&self, columns: usize, all: usize, width: usize) -> Option<Vec<u8>> {
        if all <= width {
            return None;
        }
        let power = |level: u8| 10f32.powf(f32::from(level) * STEP / 10.0);
        let powers: Vec<f32> = (0..=255).map(power).collect();
        let pixels = (columns * width).div_ceil(all);
        let mut levels = Vec::with_capacity(pixels * BANDS);
        for x in 0..pixels {
            let from = (x * all).div_ceil(width);
            let to = ((x + 1) * all).div_ceil(width).min(columns);
            let share = &self.levels[from.min(columns) * BANDS..to * BANDS];
            for band in 0..BANDS {
                let loud = share.iter().skip(band).step_by(BANDS);
                let sum: f32 = loud.map(|&l| powers[usize::from(l)]).sum();
                let mean = sum / (to - from).max(1) as f32;
                levels.push((mean.max(1.0).log10() * 10.0 / STEP).round() as u8);
            }
        }
        Some(levels)
    }
}

/// From the panels' dark over violet to Blaze's orange. `v` is from 0 to 1.
fn color(v: f32) -> [u8; 4] {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (0.0, [22.0, 22.0, 22.0]),
        (0.25, [42.0, 20.0, 66.0]),
        (0.5, [150.0, 34.0, 86.0]),
        (0.75, [255.0, 73.0, 21.0]),
        (0.92, [255.0, 170.0, 70.0]),
        (1.0, [255.0, 240.0, 200.0]),
    ];
    let v = v.clamp(0.0, 1.0);
    let upper = STOPS.iter().position(|s| s.0 >= v).unwrap_or(5).max(1);
    let ((from, a), (to, b)) = (STOPS[upper - 1], STOPS[upper]);
    let part = (v - from) / (to - from);
    let mix = |i: usize| (a[i] + (b[i] - a[i]) * part).round() as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// Which of the transform's frequencies a band is made of.
#[cfg(feature = "ffprobe")]
#[derive(Clone, Copy, Debug)]
enum Band {
    /// The strongest of several.
    Most(usize, usize),
    /// Between two, where they're further apart than the bands.
    Between(usize, f32),
}

#[cfg(feature = "ffprobe")]
fn bands(rate: f32, window: usize) -> Vec<Band> {
    let (low, high) = (RANGE.0, RANGE.1.min(rate / 2.0));
    let edge = |i: usize| {
        let hertz = low * (high / low).powf(i as f32 / BANDS as f32);
        (hertz * window as f32 / rate).min((window / 2) as f32)
    };
    let band = |i: usize| {
        let (from, to) = (edge(i), edge(i + 1));
        if to - from < 1.0 {
            let middle = ((from + to) / 2.0).min((window / 2) as f32 - 0.001);
            Band::Between(middle as usize, middle.fract())
        } else {
            Band::Most(from as usize, to.ceil() as usize)
        }
    };
    (0..BANDS).map(band).collect()
}

/// Makes one while the song is read.
#[cfg(feature = "ffprobe")]
pub struct Maker {
    spectrum: blaze_decode::Spectrum,
    bands: Vec<Band>,
    channels: usize,
    /// One channel, from half a window before the next look on.
    samples: Vec<f32>,
    /// Where the next look is, in frames.
    next: u64,
    hop: u64,
    /// The most a hop may be.
    longest: u64,
    per_column: u64,
    /// The sum of each band's powers in a column, and how many looks are in it.
    sums: Vec<f32>,
    looks: Vec<u32>,
}

#[cfg(feature = "ffprobe")]
impl Maker {
    pub fn new(rate: u32, channels: u16) -> Option<Maker> {
        // The same time at every rate: 2048 samples at 44.1 kHz.
        let window = (rate as f32 / 25.0) as usize;
        let window = window.next_power_of_two().clamp(256, 32_768);
        let scale = |n: u64| (n * window as u64 / 2048).max(16);
        Some(Maker {
            spectrum: blaze_decode::Spectrum::new(window)?,
            bands: bands(rate.max(1) as f32, window),
            channels: usize::from(channels.max(1)),
            samples: vec![0.0; window / 2],
            next: 0,
            hop: scale(FINEST),
            longest: scale(HOP),
            per_column: scale(FINEST),
            sums: Vec::with_capacity(COLUMNS * BANDS),
            looks: Vec::with_capacity(COLUMNS),
        })
    }

    /// The samples that come next, all channels of a frame together.
    pub fn add(&mut self, samples: &[f32]) {
        let share = 1.0 / self.channels as f32;
        let clean = |s: &f32| {
            if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let mixed = samples.chunks_exact(self.channels);
        self.samples
            .extend(mixed.map(|f| f.iter().map(clean).sum::<f32>() * share));
        let (window, mut at) = (self.spectrum.len(), 0);
        while self.samples.len() >= at + window {
            self.look(at);
            at += self.hop as usize;
            self.next += self.hop;
        }
        self.samples.drain(..at.min(self.samples.len()));
    }

    /// That was all. The last looks go half a window past the end.
    pub fn finish(&mut self) {
        let rest = self.spectrum.len() / 2 * self.channels;
        self.add(&vec![0.0; rest]);
    }

    fn look(&mut self, at: usize) {
        if self.next / self.per_column >= COLUMNS as u64 {
            self.halve();
        }
        let column = (self.next / self.per_column) as usize;
        if self.looks.len() <= column {
            self.looks.resize(column + 1, 0);
            self.sums.resize((column + 1) * BANDS, 0.0);
        }
        self.looks[column] += 1;
        let powers = self
            .spectrum
            .powers(&self.samples[at..at + self.spectrum.len()]);
        let sums = &mut self.sums[column * BANDS..][..BANDS];
        for (sum, band) in sums.iter_mut().zip(&self.bands) {
            *sum += match *band {
                Band::Most(from, to) => powers[from..to].iter().copied().fold(0.0, f32::max),
                Band::Between(i, part) => powers[i] * (1.0 - part) + powers[i + 1] * part,
            };
        }
    }

    fn halve(&mut self) {
        let columns = self.looks.len();
        for to in 0..columns.div_ceil(2) {
            let (a, b) = (to * 2, to * 2 + 1);
            self.looks[to] = self.looks[a] + self.looks.get(b).copied().unwrap_or(0);
            for i in 0..BANDS {
                let other = self.sums.get(b * BANDS + i).copied().unwrap_or(0.0);
                self.sums[to * BANDS + i] = self.sums[a * BANDS + i] + other;
            }
        }
        self.looks.truncate(columns.div_ceil(2));
        self.sums.truncate(columns.div_ceil(2) * BANDS);
        self.per_column *= 2;
        self.hop = (self.hop * 2).min(self.longest);
    }

    pub fn so_far(&self) -> Spectrogram {
        let mut levels = Vec::with_capacity(self.sums.len());
        for (sums, looks) in self.sums.chunks_exact(BANDS).zip(&self.looks) {
            let share = 1.0 / (*looks).max(1) as f32;
            levels.extend(sums.iter().map(|&sum| level(sum * share)));
        }
        Spectrogram {
            levels: levels.into(),
            per_column: self.per_column,
        }
    }
}

/// A full-scale tone is 240, and 120 dB below that is 0.
#[cfg(feature = "ffprobe")]
fn level(power: f32) -> u8 {
    let db = 10.0 * power.max(1e-12).log10();
    (240.0 + db / STEP).clamp(0.0, 255.0) as u8
}

/// The color for how high a song sounds, from [`Spectrogram::heights`]: red over yellow, green and blue to
/// violet, darker on a light background.
pub fn height_color(height: f32, dark: bool) -> [u8; 3] {
    const DARK: [u32; 6] = [0xFF4A2E, 0xFF9D2E, 0xF4E04D, 0x5FD38A, 0x4AA8FF, 0x9A7BFF];
    const LIGHT: [u32; 6] = [0xD62F12, 0xD97706, 0xA48A00, 0x1F9D57, 0x1F78D1, 0x6D48D6];
    let stops = if dark { DARK } else { LIGHT };
    let at = height.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (at as usize).min(stops.len() - 2);
    let light = |color: u32, shift: u32| ((color >> shift & 0xFF) as f32 / 255.0).powf(2.2);
    [16, 8, 0].map(|shift| {
        let (a, b) = (light(stops[i], shift), light(stops[i + 1], shift));
        ((a + (b - a) * (at - i as f32)).powf(1.0 / 2.2) * 255.0).round() as u8
    })
}

#[cfg(all(test, feature = "ffprobe"))]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f32, hertz: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut turn = 0.0_f64;
        let frames = (rate as f32 * seconds) as usize;
        let one = |i: usize| {
            let now = hertz(i as f32 / rate as f32);
            turn += f64::from(now) * std::f64::consts::TAU / f64::from(rate);
            (turn.sin() * 0.5) as f32
        };
        (0..frames).map(one).flat_map(|s| [s, s]).collect()
    }

    fn make(rate: u32, samples: &[f32], piece: usize) -> Spectrogram {
        let mut maker = Maker::new(rate, 2).unwrap();
        for part in samples.chunks(piece * 2) {
            maker.add(part);
        }
        maker.finish();
        maker.so_far()
    }

    /// The band where a column is loudest.
    fn highest(s: &Spectrogram, column: usize) -> usize {
        let column = &s.levels[column * BANDS..][..BANDS];
        (0..BANDS).max_by_key(|&i| column[i]).unwrap()
    }

    #[test]
    fn a_tone_is_a_line_at_its_height() {
        // Half way up is the middle between 50 Hz and 20 kHz as people hear it: 1 kHz.
        for (rate, seconds) in [(44_100, 3.0), (192_000, 1.0), (48_000, 0.3), (44_100, 60.0)] {
            let song = tone(rate, seconds, |_| 1000.0);
            let s = make(rate, &song, 8192);
            let columns = s.levels.len() / BANDS;
            assert!((40..=COLUMNS).contains(&columns), "{columns}");
            for column in columns / 9..columns * 8 / 9 {
                assert!(highest(&s, column).abs_diff(BANDS / 2) <= 1);
                let quiet = &s.levels[column * BANDS..][..BANDS / 4];
                assert!(quiet.iter().all(|&l| l < 90), "{quiet:?}");
            }
            let covered = columns as u64 * s.per_column;
            let frames = song.len() as u64 / 2;
            assert!(
                covered.abs_diff(frames) <= s.per_column,
                "{covered} of {frames}"
            );
        }
    }

    #[test]
    fn however_the_samples_arrive() {
        let song = tone(44_100, 40.0, |t| 100.0 + 100.0 * t);
        let one = make(44_100, &song, 8192);
        assert_eq!(one, make(44_100, &song, 777));
        assert_eq!(one, make(44_100, &song, song.len()));
        let columns = one.levels.len() / BANDS;
        let up: Vec<usize> = (0..columns).step_by(50).map(|c| highest(&one, c)).collect();
        assert!(up.windows(2).all(|w| w[0] <= w[1]), "{up:?}");
    }

    #[test]
    fn a_picture_of_what_there_is() {
        let song = tone(44_100, 10.0, |_| 1000.0);
        let half = make(44_100, &song[..song.len() / 2], 8192);
        let p = half.picture(441_000);
        assert_eq!((p.height, p.rgba.len()), (BANDS, p.width * BANDS * 4));
        let pixel = |x: usize, y: usize| &p.rgba[(y * p.width + x) * 4..][..4];
        assert_eq!(pixel(p.width * 3 / 4, 64)[3], 0, "not read yet");
        assert_eq!(
            pixel(p.width / 4, 10),
            [22, 22, 22, 255],
            "nothing up there"
        );
        assert!(pixel(p.width / 4, 63)[0] > 250, "the tone");
        // Silence is dark, whatever the loudest is.
        let silence = make(44_100, &[0.0; 88_200], 8192).picture(44_100);
        assert!(silence.rgba.chunks(4).all(|p| p[0] == 22));
        // A song that turns out longer than was said.
        let more = half.picture(1000);
        assert_eq!(more.width, half.levels.len() / BANDS);
    }

    /// The columns are fine to begin with, far more than there's room for if the whole song had them.
    #[test]
    fn it_fills_from_left_to_right_and_nothing_moves() {
        let rate = 44_100;
        let seconds = 120.0;
        let song = tone(rate, seconds, |t| 200.0 + 40.0 * t);
        let total = song.len() as u64 / 2;
        let mut maker = Maker::new(rate, 2).unwrap();
        // Where each column's tone is, and how far the picture goes.
        let look = |p: &Picture| -> Vec<Option<usize>> {
            let row = |x: usize, y: usize| &p.rgba[(y * p.width + x) * 4..][..4];
            let brightest = |x: usize| (0..BANDS).max_by_key(|&y| row(x, y)[0]);
            (0..p.width)
                .map(|x| brightest(x).filter(|_| row(x, 0)[3] > 0))
                .collect()
        };
        let mut before = 0.0;
        let mut pictures = Vec::new();
        for (i, part) in song.chunks(song.len() / 60).enumerate() {
            maker.add(part);
            let seen = look(&maker.so_far().picture(total));
            let filled = seen.iter().take_while(|s| s.is_some()).count();
            assert!(seen[filled..].iter().all(|s| s.is_none()), "no holes");
            let share = filled as f64 / seen.len() as f64;
            let read = (i + 1) as f64 / 60.0;
            assert!((share - read).abs() < 0.02, "{share} after {read}");
            assert!(share >= before - 0.001, "it never goes back");
            before = share;
            pictures.push(seen);
        }
        // What's at a place early on is the same as in the end.
        let last = pictures.last().unwrap();
        for seen in &pictures {
            let read = seen.iter().flatten().count();
            for x in (8..read.saturating_sub(8)).step_by(37) {
                let same = last[x * last.len() / seen.len()].unwrap();
                assert!(seen[x].unwrap().abs_diff(same) <= 1, "at {x}");
            }
        }
    }

    #[test]
    fn high_tones_and_low_ones_have_their_colors() {
        // Ten seconds of bass, ten of a middle tone and ten of a high one, the bass much louder.
        let hertz = |t: f32| [80.0, 520.0, 3000.0][(t / 10.0) as usize % 3];
        let mut song = tone(44_100, 30.0, hertz);
        let third = song.len() / 3;
        song[third..].iter_mut().for_each(|s| *s *= 0.1);
        let total = song.len() as u64 / 2;
        let s = make(44_100, &song, 8192);
        let heights = s.heights(total, 300);
        assert_eq!(heights.len(), 300);
        for (range, want) in [(5..95, 0.0), (105..195, 0.49), (205..295, 1.0)] {
            assert!(heights[range].iter().all(|h| (h - want).abs() < 0.06));
        }
        // With only the beginning read, it's the same there, and goes on in the last color.
        let early = make(44_100, &song[..third + third / 2], 8192).heights(total, 300);
        for i in (5..95).chain(105..140) {
            assert!((early[i] - heights[i]).abs() < 0.06, "at {i}");
        }
        assert_eq!(early[160], early[299]);
        // Silence, and nothing at all.
        assert_eq!(
            make(44_100, &[0.0; 88_200], 8192).heights(44_100, 4),
            [0.5; 4]
        );
        assert!(make(44_100, &[], 8192).heights(44_100, 0).is_empty());

        assert_eq!(height_color(0.0, true), [0xFF, 0x4A, 0x2E]);
        assert_eq!(height_color(1.0, false), [0x6D, 0x48, 0xD6]);
        assert_eq!(height_color(0.4, true), [0xF4, 0xE0, 0x4D]);
        assert_eq!(height_color(f32::NAN, true).len(), 3);
    }

    #[test]
    fn samples_that_arent_numbers() {
        let mut song = vec![f32::NAN, f32::INFINITY, -7e30, 0.1];
        song.resize(40_000, 9.0);
        let s = make(8000, &song, 100);
        assert!(!s.levels.is_empty());
    }
}
