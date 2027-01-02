//! Regions: any shape at all, as QuickDraw stores it. For each row where the shape changes, the columns at which inside and
//! outside swap from there on down.

use crate::canvas::Rect;

/// The most numbers a region may come to once each of its bands has its own list of spans. A region of 64 KB can ask for
/// hundreds of millions, by swapping thousands of columns in its first row and one more in each row after it.
const MOST: usize = 2_000_000;

pub(crate) struct Region {
    pub around: Rect,
    /// From which row up to which a list of spans holds, and where that list is in `xs`.
    bands: Vec<(i32, i32, usize, usize)>,
    /// Pairs: where a span begins, and where it ends.
    xs: Vec<i32>,
}

impl Region {
    /// A region from the rectangle around it and the rows after that. `None` when the rows break off, go upwards, or come to
    /// more than is kept: whoever asked goes by the rectangle then.
    pub fn read(around: Rect, rows: &[u8]) -> Option<Region> {
        let mut region = Region {
            around,
            bands: Vec::new(),
            xs: Vec::new(),
        };
        if rows.is_empty() {
            // Nothing but its rectangle.
            if !around.is_empty() {
                region.xs.extend([around.left, around.right]);
                region.bands.push((around.top, around.bottom, 0, 2));
            }
            return Some(region);
        }
        let mut numbers = rows
            .chunks_exact(2)
            .map(|b| i32::from(i16::from_be_bytes([b[0], b[1]])));
        const END: i32 = 0x7FFF;
        let (mut inside, mut from): (Vec<i32>, Option<i32>) = (Vec::new(), None);
        let (mut swaps, mut next) = (Vec::new(), Vec::new());
        loop {
            let y = numbers.next()?;
            if y == END {
                break;
            }
            swaps.clear();
            loop {
                match numbers.next()? {
                    END => break,
                    x => swaps.push(x),
                }
            }
            if let Some(from) = from {
                if y < from {
                    return None;
                }
                let pairs = inside.len() & !1;
                if y > from && pairs > 0 {
                    if region.xs.len() + pairs > MOST {
                        return None;
                    }
                    region.bands.push((from, y, region.xs.len(), pairs));
                    region.xs.extend_from_slice(&inside[..pairs]);
                }
            }
            // Every column named swaps: those that were there go, and the others come.
            swaps.sort_unstable();
            next.clear();
            let (mut a, mut b) = (0, 0);
            while a < inside.len() || b < swaps.len() {
                match (inside.get(a), swaps.get(b)) {
                    (Some(x), Some(s)) if x == s => (a, b) = (a + 1, b + 1),
                    (Some(x), Some(s)) if x < s => {
                        next.push(*x);
                        a += 1;
                    }
                    (Some(x), None) => {
                        next.push(*x);
                        a += 1;
                    }
                    (_, Some(s)) => {
                        next.push(*s);
                        b += 1;
                    }
                    (None, None) => break,
                }
            }
            std::mem::swap(&mut inside, &mut next);
            from = Some(y);
        }
        Some(region)
    }

    /// The same region somewhere else.
    pub fn moved(mut self, dh: i32, dv: i32) -> Region {
        self.around = self.around.shifted(dh, dv);
        for band in &mut self.bands {
            (band.0, band.1) = (band.0.saturating_sub(dv), band.1.saturating_sub(dv));
        }
        for x in &mut self.xs {
            *x = x.saturating_sub(dh);
        }
        self
    }

    /// Whether it's a rectangle and nothing else.
    pub fn is_rect(&self) -> bool {
        self.bands.len() <= 1 && self.xs.len() <= 2
    }

    /// The spans of a row, as pairs. None outside the region.
    pub fn spans(&self, y: i32) -> &[i32] {
        let after = self.bands.partition_point(|band| band.0 <= y);
        match after.checked_sub(1).map(|i| self.bands[i]) {
            Some((_, to, start, len)) if y < to => &self.xs[start..start + len],
            _ => &[],
        }
    }

    /// Its bands from the top: the rows each holds for, and its spans.
    pub fn bands(&self) -> impl Iterator<Item = (i32, i32, &[i32])> {
        self.bands
            .iter()
            .map(|&(from, to, start, len)| (from, to, &self.xs[start..start + len]))
    }
}

/// The spans that are in both lists.
pub(crate) fn both(a: &[i32], b: &[i32], out: &mut Vec<i32>) {
    out.clear();
    let (mut i, mut j) = (0, 0);
    while i + 1 < a.len() && j + 1 < b.len() {
        let (from, to) = (a[i].max(b[j]), a[i + 1].min(b[j + 1]));
        if to > from {
            out.extend([from, to]);
        }
        match a[i + 1] < b[j + 1] {
            true => i += 2,
            false => j += 2,
        }
    }
}

/// What of `a` isn't in `b`.
pub(crate) fn without(a: &[i32], b: &[i32], out: &mut Vec<i32>) {
    out.clear();
    let mut j = 0;
    for span in a.chunks_exact(2) {
        let (mut from, to) = (span[0], span[1]);
        while j + 1 < b.len() && b[j + 1] <= from {
            j += 2;
        }
        let mut k = j;
        while k + 1 < b.len() && b[k] < to && from < to {
            if b[k] > from {
                out.extend([from, b[k]]);
            }
            from = from.max(b[k + 1]);
            k += 2;
        }
        if from < to {
            out.extend([from, to]);
        }
    }
}

/// Each span made narrower by `by` at both ends. Those that were no wider than that are gone.
pub(crate) fn narrower(a: &[i32], by: i32, out: &mut Vec<i32>) {
    out.clear();
    for span in a.chunks_exact(2) {
        let (from, to) = (span[0].saturating_add(by), span[1].saturating_sub(by));
        if to > from {
            out.extend([from, to]);
        }
    }
}
