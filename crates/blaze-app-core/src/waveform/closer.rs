//! A closer look at a waveform (task #326). [`Waveform`](super::Waveform) has a few thousand bars for a whole
//! recording, more than a second each in a podcast. Zoomed in, that would be blocks. So there's a value for every
//! hundredth of a second as well: 1.4 MB for an hour, from the same samples.

use std::sync::Arc;

use super::{Bar, Bin};

/// In a second.
const CELLS: u32 = 100;
/// So many belong together, and those are shared by every copy.
const PART: usize = 4096;

/// It grows at its end while others look at it, and a copy costs next to nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Long<T> {
    full: Vec<Arc<[T]>>,
    last: Vec<T>,
}

impl<T> Default for Long<T> {
    fn default() -> Self {
        let (full, last) = (Vec::new(), Vec::new());
        Long { full, last }
    }
}

impl<T: Copy> Long<T> {
    pub(crate) fn push(&mut self, one: T) {
        self.last.push(one);
        if self.last.len() == PART {
            self.full.push(self.last.as_slice().into());
            self.last.clear();
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.full.len() * PART + self.last.len()
    }

    /// Those from `from` on that come before `to`.
    pub(crate) fn between(&self, from: usize, to: usize) -> impl Iterator<Item = T> + '_ {
        let to = to.min(self.len());
        let parts = from / PART..to.div_ceil(PART).max(from / PART);
        parts.flat_map(move |i| {
            let part = self.full.get(i).map_or(&self.last[..], |p| p);
            let begins = i * PART;
            let (a, b) = (from.max(begins) - begins, to - begins);
            part[a.min(part.len())..b.min(part.len())].iter().copied()
        })
    }
}

/// How loud a hundredth of a second is, its peak and its level, from 0 to 65535.
type Cell = [u16; 2];

/// So many cells together, for a wide view of a long recording: ten hours are 3.6 million cells.
const MANY: usize = 64;

#[derive(Clone, Debug)]
pub struct Closer {
    cells: Long<Cell>,
    /// Each stands for [`MANY`] of those.
    wide: Long<Cell>,
    /// Frames.
    per_cell: u64,
    /// The one that isn't full yet, and how many frames it has.
    open: Bin,
    has: u64,
    channels: usize,
}

impl Closer {
    pub fn new(channels: usize, rate: u32) -> Closer {
        Closer {
            cells: Long::default(),
            wide: Long::default(),
            per_cell: u64::from((rate / CELLS).max(1)),
            open: Bin::default(),
            has: 0,
            channels,
        }
    }

    /// How many frames still go into the same cell.
    pub(super) fn room(&self) -> u64 {
        self.per_cell - self.has
    }

    /// The next `frames`, no more than there's [`room`](Self::room) for.
    pub(super) fn add(&mut self, bin: Bin, frames: u64) {
        self.open = self.open.and(bin);
        self.has += frames;
        if self.has >= self.per_cell {
            self.cells.push(self.cell());
            (self.open, self.has) = (Bin::default(), 0);
            if self.cells.len().is_multiple_of(MANY) {
                let last = self.cells.len() - MANY;
                self.wide
                    .push(together(self.cells.between(last, last + MANY)));
            }
        }
    }

    fn cell(&self) -> Cell {
        let mean = self.open.sum / (self.has.max(1) * self.channels as u64) as f64;
        [self.open.peak, mean.sqrt() as f32].map(|x| (x * 65_535.0).round() as u16)
    }

    /// `count` bars from the one with the number `first` on. Each covers `per_bar` frames, and the first of all begins
    /// where the recording does. So a bar stays the same wherever the view is, and nothing flickers when it moves.
    /// `None` is what hasn't been read yet.
    pub fn bars(&self, first: usize, count: usize, per_bar: f64) -> Vec<Option<Bar>> {
        let per_cell = self.per_cell as f64;
        let all = self.cells.len() + usize::from(self.has > 0);
        let bar = |i: usize| {
            let from = (i as f64 * per_bar / per_cell) as usize;
            let to = ((i + 1) as f64 * per_bar / per_cell).ceil() as usize;
            let to = to.max(from + 1);
            if from >= all {
                return None;
            }
            let open = (to > self.cells.len() && self.has > 0).then(|| self.cell());
            // Whole groups in the middle, and single ones at both ends.
            let (first, last) = (from.div_ceil(MANY), (to / MANY).min(self.wide.len()));
            let bar = if last > first + 1 {
                let before = self.cells.between(from, first * MANY);
                let after = self.cells.between(last * MANY, to).chain(open);
                let sides = before.chain(after).map(|c| (c, 1));
                let groups = self.wide.between(first, last).map(|c| (c, MANY));
                weighed(groups.chain(sides))
            } else {
                together(self.cells.between(from, to).chain(open))
            };
            let [peak, level] = bar.map(|x| f32::from(x) / 65_535.0);
            Some(Bar { peak, level })
        };
        (first..first + count).map(bar).collect()
    }
}

/// As one: the highest peak, and how loud they are together.
fn together(cells: impl Iterator<Item = Cell>) -> Cell {
    weighed(cells.map(|c| (c, 1)))
}

/// The same for some that stand for several.
fn weighed(cells: impl Iterator<Item = (Cell, usize)>) -> Cell {
    let (mut highest, mut sum, mut n) = (0, 0.0, 0);
    for ([peak, level], times) in cells {
        highest = highest.max(peak);
        sum += f64::from(level) * f64::from(level) * times as f64;
        n += times;
    }
    [highest, (sum / n.max(1) as f64).sqrt().round() as u16]
}

#[cfg(test)]
mod tests {
    use super::super::Waveform;
    use super::*;

    #[test]
    fn a_long_list() {
        let mut long = Long::default();
        assert_eq!(long.between(0, 10).count(), 0);
        for i in 0..PART * 2 + 100 {
            long.push(i);
        }
        assert_eq!((long.len(), long.full.len()), (PART * 2 + 100, 2));
        for (from, to) in [
            (0, 1),
            (PART - 2, PART + 2),
            (5, PART * 2 + 50),
            (PART, PART * 2),
            (PART * 2 + 90, PART * 9),
            (PART * 3, PART * 9),
            (7, 7),
        ] {
            let all: Vec<usize> = long.between(from, to).collect();
            let should: Vec<usize> = (from..to.min(long.len())).collect();
            assert_eq!(all, should, "{from} {to}");
        }
        // What's full is shared.
        assert!(Arc::ptr_eq(&long.full[1], &long.clone().full[1]));
    }

    /// Two short sounds a tenth of a second apart, an hour and a bit into a recording.
    fn hour() -> Waveform {
        let mut w = Waveform::new(1).in_detail(8000);
        let quiet = vec![0.0; 8000];
        for second in 0..4000 {
            let mut part = quiet.clone();
            if second == 3700 {
                part[2000..2080].fill(0.5);
                part[2800..2880].fill(0.25);
            }
            // However it arrives.
            for piece in part.chunks(if second % 2 == 0 { 8000 } else { 777 }) {
                w.add(piece);
            }
        }
        w
    }

    #[test]
    fn a_short_sound_is_there_at_every_zoom() {
        let w = hour();
        let close = w.closer().unwrap();
        assert_eq!(close.cells.len(), 400_000);
        for across in [4000.0, 1000.0, 60.0, 10.0] {
            let per_bar = across * 8000.0 / 1280.0;
            // The view somewhere around it.
            let first = ((3700.25 * 8000.0) / per_bar) as usize;
            let first = first.saturating_sub(640);
            let bars = close.bars(first, 1280, per_bar);
            let loud: Vec<usize> = (0..1280)
                .filter(|i| bars[*i].is_some_and(|b| b.peak > 0.4))
                .collect();
            assert!(!loud.is_empty(), "{across}");
            for i in &loud {
                let at = (first + i) as f64 * per_bar / 8000.0;
                let near = across / 1280.0 + 0.011;
                assert!((at - 3700.25).abs() <= near, "{across}: {at}");
            }
            // Close enough, they're two, with silence in between.
            if across == 10.0 {
                let end = loud.last().unwrap();
                let rest = &bars[end + 1..];
                let next = rest.iter().position(|b| b.unwrap().peak > 0.2).unwrap();
                assert!((8..=13).contains(&next), "{next}");
                assert_eq!(rest[next / 2].unwrap().peak, 0.0);
            }
        }
    }

    /// Groups of cells are only quicker: the bars are the same as from single ones.
    #[test]
    fn a_wide_view_is_the_same() {
        let mut w = Waveform::new(1).in_detail(8000);
        let samples: Vec<f32> = (0..4_000_000)
            .map(|i| (i / 977 * 7919 % 1000) as f32 / 1000.0)
            .collect();
        w.add(&samples);
        let close = w.closer().unwrap();
        assert_eq!(close.wide.len(), close.cells.len() / MANY);
        let single = Closer {
            wide: Long::default(),
            ..close.clone()
        };
        for per_bar in [80.0, 5_000.0, 11_000.5, 150_000.0, 4_000_000.0] {
            let count = (4_100_000.0 / per_bar) as usize + 1;
            let (a, b) = (
                close.bars(0, count.min(2000), per_bar),
                single.bars(0, count.min(2000), per_bar),
            );
            for (a, b) in a.iter().zip(&b) {
                let same = match (a, b) {
                    (Some(a), Some(b)) => a.peak == b.peak && (a.level - b.level).abs() < 1e-4,
                    _ => a == b,
                };
                assert!(same, "{per_bar}: {a:?} {b:?}");
            }
        }
    }

    /// Moving the view moves the bars, and none of them changes.
    #[test]
    fn a_bar_stays_the_same_wherever_the_view_is() {
        let mut w = Waveform::new(1).in_detail(8000);
        let samples: Vec<f32> = (0..160_000)
            .map(|i| (i * 7919 % 1000) as f32 / 1000.0)
            .collect();
        w.add(&samples);
        let close = w.closer().unwrap();
        let all = close.bars(0, 1000, 160.7);
        for first in [1, 13, 500] {
            assert_eq!(close.bars(first, 100, 160.7), all[first..first + 100]);
        }
        // Past what's been read there's nothing. The last bar may be a part of one.
        let ends = (160_000.0_f64 / 160.7).ceil() as usize;
        assert!(close.bars(ends - 1, 1, 160.7)[0].is_some());
        assert_eq!(close.bars(ends, 2, 160.7), [None, None]);
    }

    /// The end of a recording isn't a whole hundredth of a second.
    #[test]
    fn the_last_bit_counts() {
        let mut w = Waveform::new(2).in_detail(48_000);
        w.add(&[0.5; 2 * 700]);
        let close = w.closer().unwrap();
        let bars = close.bars(0, 3, 480.0);
        assert!((bars[1].unwrap().level - 0.5).abs() < 1e-3, "{bars:?}");
        assert_eq!(bars[2], None);
    }
}
