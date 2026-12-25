//! How loud a song is over its length (task #179, audio plan §7): collected from the samples while
//! they're decoded, and read back as bars for any width.
//!
//! How long the song is needn't be known: every bin covers the same time, and when there are too
//! many, each two become one.

/// Enough for a bar per pixel in a wide window.
const BINS: usize = 4096;
/// Frames in a bin to begin with.
const FINEST: u64 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bin {
    peak: f32,
    /// Of the squares of all its samples.
    sum: f64,
}

impl Bin {
    fn and(self, other: Bin) -> Bin {
        Bin {
            peak: self.peak.max(other.peak),
            sum: self.sum + other.sum,
        }
    }
}

/// Part of a song: 0 is silence, and 1 as loud as it gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub peak: f32,
    /// How loud it sounds: the root mean square.
    pub level: f32,
}

#[derive(Clone, Debug)]
pub struct Waveform {
    channels: usize,
    bins: Vec<Bin>,
    per_bin: u64,
    frames: u64,
}

impl Waveform {
    pub fn new(channels: u16) -> Waveform {
        Waveform {
            channels: usize::from(channels.max(1)),
            bins: Vec::with_capacity(BINS),
            per_bin: FINEST,
            frames: 0,
        }
    }

    /// How much of the song is in it.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The samples that come next, all channels of a frame together.
    pub fn add(&mut self, mut samples: &[f32]) {
        while samples.len() >= self.channels {
            let used = self.frames % self.per_bin;
            if used == 0 {
                if self.bins.len() == BINS {
                    self.halve();
                    continue;
                }
                self.bins.push(Bin::default());
            }
            let room = usize::try_from(self.per_bin - used).unwrap_or(usize::MAX);
            let frames = room.min(samples.len() / self.channels);
            let (now, later) = samples.split_at(frames * self.channels);
            if let Some(bin) = self.bins.last_mut() {
                *bin = bin.and(measure(now));
            }
            self.frames += frames as u64;
            samples = later;
        }
    }

    fn halve(&mut self) {
        let two = |b: &[Bin]| b.iter().fold(Bin::default(), |a, &b| a.and(b));
        self.bins = self.bins.chunks(2).map(two).collect();
        self.bins.reserve(BINS - self.bins.len());
        self.per_bin *= 2;
    }

    /// `count` bars for a song of `total` frames. `None` is what hasn't been read yet.
    pub fn bars(&self, count: usize, total: u64) -> Vec<Option<Bar>> {
        let total = u128::from(total.max(self.frames));
        let edge = |i: usize| (i as u128 * total / count.max(1) as u128) as u64;
        let bar = |i: usize| {
            let (from, to) = (edge(i), edge(i + 1).max(edge(i) + 1));
            if from >= self.frames {
                return None;
            }
            let to = to.min(self.frames);
            let (first, last) = (from / self.per_bin, (to - 1) / self.per_bin);
            let bins = &self.bins[first as usize..=last as usize];
            let all = bins.iter().fold(Bin::default(), |a, &b| a.and(b));
            let frames = ((last + 1) * self.per_bin).min(self.frames) - first * self.per_bin;
            let mean = all.sum / (frames * self.channels as u64) as f64;
            Some(Bar {
                peak: all.peak,
                level: mean.sqrt() as f32,
            })
        };
        (0..count).map(bar).collect()
    }
}

impl Bar {
    /// How high it's drawn, from 0 to 1. The level alone leaves all but the loudest music flat, and
    /// the peaks alone make a solid block of it.
    pub fn height(self) -> f32 {
        (1.5 * self.level.powf(0.6)).min(1.0)
    }
}

/// Where the waveform goes in the window's content, in points: x, y, width and height. Its place
/// depends on the window only, not on the cover's shape or zoom. `None` in a window that's too small.
pub fn place(width: f32, height: f32) -> Option<[f32; 4]> {
    /// The info line and the play hint, with their gaps.
    const BELOW: f32 = 126.0;
    const GAP: f32 = 22.0;
    let room = blaze_render::Room::SONG;
    let top = height * (0.5 - room.lift + room.height / 2.0);
    let space = height - BELOW - top;
    let h = (space - 12.0).min(64.0);
    let w = (width - 48.0).min(640.0);
    let gap = GAP.min((space - h) / 2.0);
    (h >= 16.0 && w >= 120.0).then(|| [(width - w) / 2.0, top + gap, w, h])
}

/// A file can hold samples over full scale, and ones that aren't numbers.
fn measure(samples: &[f32]) -> Bin {
    const LANES: usize = 8;
    let (mut peak, mut sum) = ([0f32; LANES], [0f32; LANES]);
    let mut total = 0f64;
    // Short enough that adding up in single precision stays exact enough.
    for part in samples.chunks(LANES * 512) {
        for eight in part.chunks(LANES) {
            for (i, x) in eight.iter().enumerate() {
                let x = if x.is_nan() { 0.0 } else { x.abs().min(1.0) };
                peak[i] = peak[i].max(x);
                sum[i] += x * x;
            }
        }
        total += f64::from(sum.iter().sum::<f32>());
        sum = [0.0; LANES];
    }
    Bin {
        peak: peak.into_iter().fold(0.0, f32::max),
        sum: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `frames` of a square wave as loud as `level` says for each frame.
    fn stereo(frames: u64, level: impl Fn(u64) -> f32) -> Vec<f32> {
        (0..frames).flat_map(|f| [level(f), -level(f)]).collect()
    }

    #[test]
    fn bars_show_what_was_loud() {
        // A quarter each: silence, half, full, and a click in silence.
        let n = 1_000_000;
        let song = stereo(n, |f| match f * 4 / n {
            0 => 0.0,
            1 => 0.5,
            2 => 1.0,
            _ => f32::from(f == n - 1),
        });
        // However it arrives, the result is the same.
        for piece in [7, 1024, 100_000, song.len() / 2] {
            let mut w = Waveform::new(2);
            for part in song.chunks(piece * 2) {
                w.add(part);
            }
            assert_eq!(w.frames(), n);
            assert!(w.bins.len() > BINS / 2 && w.bins.len() <= BINS);
            let bars: Vec<Bar> = w.bars(4, n).into_iter().flatten().collect();
            let near = |i: usize, peak: f32, level: f32| {
                let b = bars[i];
                assert!((b.peak - peak).abs() < 1e-6, "{piece} {i} {b:?}");
                assert!((b.level - level).abs() < 0.03, "{piece} {i} {b:?}");
            };
            // A bin at an edge belongs to both sides, so only the middles are exact.
            assert!(bars[0].level < 0.03);
            near(2, 1.0, 1.0);
            near(3, 1.0, 0.0);
            let fine = w.bars(400, n);
            assert_eq!(fine[50].unwrap().peak, 0.0);
            assert_eq!(fine[150].unwrap().peak, 0.5);
            assert_eq!(fine[350].unwrap().peak, 0.0);
            assert_eq!(fine[399].unwrap().peak, 1.0);
        }
    }

    #[test]
    fn what_isnt_read_yet_has_no_bar() {
        let mut w = Waveform::new(2);
        assert_eq!(w.bars(3, 900), [None, None, None]);
        w.add(&stereo(300, |_| 0.25));
        let bar = Some(Bar {
            peak: 0.25,
            level: 0.25,
        });
        assert_eq!(w.bars(3, 900), [bar, None, None]);
        // Longer than it said, or without saying.
        assert_eq!(w.bars(2, 10), [bar, bar]);
        assert_eq!(w.bars(2, 0), [bar, bar]);
        assert!(w.bars(0, 900).is_empty());
        // Fewer frames than bars.
        let mut short = Waveform::new(1);
        short.add(&[1.0, 1.0]);
        assert_eq!(short.bars(8, 2).iter().flatten().count(), 8);
    }

    /// As in the approved mockup, and never over the cover's room or the info line.
    #[test]
    fn its_place() {
        let [x, y, w, h] = place(1280.0, 770.0).unwrap();
        assert_eq!((x, w, h), (320.0, 640.0, 64.0));
        assert!((y - 504.0).abs() < 1.0, "{y}");
        for height in (200..2000).step_by(10) {
            let height = height as f32;
            let Some([x, y, w, h]) = place(500.0, height) else {
                assert!(height < 420.0, "{height}");
                continue;
            };
            assert_eq!((x, w), (24.0, 452.0));
            assert!(y >= height * 0.626 && y + h <= height - 126.0, "{height}");
        }
        assert_eq!(place(100.0, 770.0), None);
    }

    #[test]
    fn louder_is_higher() {
        let bar = |level| Bar { peak: 1.0, level }.height();
        assert_eq!((bar(0.0), bar(1.0)), (0.0, 1.0));
        let heights: Vec<f32> = (0..50).map(|i| bar(i as f32 / 100.0)).collect();
        assert!(heights.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    #[ignore = "a measurement"]
    fn an_hour_takes() {
        let second = stereo(44_100, |f| (f % 100) as f32 / 100.0);
        let start = std::time::Instant::now();
        let mut w = Waveform::new(2);
        for _ in 0..3600 {
            for part in second.chunks(2 * 1152) {
                w.add(part);
            }
        }
        println!("an hour: {:?}", start.elapsed());
        let start = std::time::Instant::now();
        std::hint::black_box(w.bars(640, w.frames()));
        println!("bars: {:?}", start.elapsed());
    }

    #[test]
    fn broken_samples_are_harmless() {
        let mut w = Waveform::new(1);
        w.add(&[f32::NAN, f32::INFINITY, -7.0, 0.5]);
        let bar = w.bars(1, 4)[0].unwrap();
        assert_eq!(bar.peak, 1.0);
        assert!((bar.level - 0.75).abs() < 1e-6);
        // Half a frame at the end is left out.
        let mut w = Waveform::new(2);
        w.add(&[0.5, 0.5, 0.5]);
        assert_eq!(w.frames(), 1);
    }
}
