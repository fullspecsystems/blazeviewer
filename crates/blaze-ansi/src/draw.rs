//! **Drawing the grid.** Any part of the picture, at any size, straight from the cells: the
//! whole picture in full never has to exist. One piece in the test corpus is 20,000 by 4,848
//! pixels, which would be 370 MB.
//!
//! Each pixel asked for gets the mean of what it covers of the font's own pixels. So:
//!
//! - **a whole multiple stays sharp:** every pixel then lies within one of the font's, and
//!   gets exactly its colour;
//! - **in between** (and the DOS screen's 35% or 20% of extra height never is a whole multiple)
//!   a pixel that straddles two gets their mix by its share of each. That's what enlarging by
//!   a large whole number and smoothing down to the final size comes to;
//! - **smaller** is the mean of all that a pixel covers, so nothing flickers or drops out.
//!
//! The mixing is done in linear light. Mixed as stored, a shade of half black and half white
//! would come out too dark, and a piece would change its brightness as it's made smaller.

use std::sync::OnceLock;

use crate::font::joins_its_neighbour;
use crate::grid::{Cell, Ink};
use crate::{Art, Error, Look};

/// The most pixels one call draws: 256 MB of them. Ask for a part, or for less.
pub const MAX_PIXELS: u64 = 64 << 20;

/// The longest a side may be. No screen and no texture comes near it, and what's kept for each
/// column and row while drawing stays small.
pub const MAX_SIDE: u32 = 1 << 16;

/// A colour in linear light.
type Light = [f32; 3];

/// The font's pixels that one pixel asked for covers along one axis: `first` to `last`, the
/// outer two only by the shares given.
#[derive(Clone, Copy, PartialEq)]
struct Span {
    first: u32,
    last: u32,
    first_share: f32,
    last_share: f32,
    /// One over the sum of all shares.
    scale: f32,
}

/// The spans of `count` pixels that together cover `from..to` of `size` pixels.
fn spans(from: f64, to: f64, count: u32, size: u32) -> Vec<Span> {
    let step = (to - from) / count as f64;
    // A share this small is a rounding error of the division, not a pixel's edge.
    const SLIVER: f64 = 1e-6;
    (0..count)
        .map(|i| {
            let a = from + i as f64 * step;
            let b = from + (i + 1) as f64 * step;
            let most = size - 1;
            let mut first = (a.floor().max(0.0) as u32).min(most);
            let mut last = ((b.ceil() - 1.0).max(0.0) as u32).clamp(first, most);
            let mut first_share = (first as f64 + 1.0 - a).clamp(0.0, 1.0);
            let mut last_share = (b - last as f64).clamp(0.0, 1.0);
            if first < last && first_share < SLIVER {
                first += 1;
                first_share = 1.0;
            }
            if first < last && last_share < SLIVER {
                last -= 1;
                last_share = 1.0;
            }
            if first == last {
                return Span {
                    first,
                    last,
                    first_share: 1.0,
                    last_share: 0.0,
                    scale: 1.0,
                };
            }
            let sum = first_share + last_share + (last - first - 1) as f64;
            Span {
                first,
                last,
                first_share: first_share as f32,
                last_share: last_share as f32,
                scale: (1.0 / sum) as f32,
            }
        })
        .collect()
}

/// A stored colour value as linear light.
fn to_light(value: u8) -> f32 {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })[value as usize]
}

/// Linear light as a stored colour value. Fine enough that every stored value comes back as
/// itself.
fn from_light(light: f32) -> u8 {
    const STEPS: usize = 1 << 16;
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..STEPS)
            .map(|i| {
                let v = i as f64 / (STEPS - 1) as f64;
                let c = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                (c * 255.0).round() as u8
            })
            .collect()
    });
    let at = (light.clamp(0.0, 1.0) * (STEPS - 1) as f32 + 0.5) as usize;
    table[at.min(STEPS - 1)]
}

fn light_of(rgb: [u8; 3]) -> Light {
    rgb.map(to_light)
}

/// `a` and `b`, each by its share.
fn mixed(a: Light, a_share: f32, b: Light, b_share: f32) -> Light {
    std::array::from_fn(|channel| a[channel] * a_share + b[channel] * b_share)
}

/// Draws one row of the font's pixels at a time.
struct Painter<'a> {
    art: &'a Art,
    look: Look,
    cell_width: u32,
    palette: [Light; 16],
    /// The first and last of the font's pixel columns that are needed.
    left: u32,
    right: u32,
    /// Those columns of the row last asked for.
    line: Vec<Light>,
}

impl Painter<'_> {
    /// A cell's two colours as they show: text first.
    fn inks(&self, cell: &Cell) -> (Light, Light) {
        // The blink bit is a bright background with iCE colours, and blinking without.
        let bright = if cell.blink && self.look.ice { 8 } else { 0 };
        let bg = match cell.bg {
            Ink::Palette(index) => self.palette[((index | bright) & 15) as usize],
            Ink::Rgb(rgb) => light_of(rgb),
        };
        let fg = match cell.fg {
            _ if cell.blink && !self.look.ice && self.look.blink_off => bg,
            Ink::Palette(index) => self.palette[(index & 15) as usize],
            Ink::Rgb(rgb) => light_of(rgb),
        };
        (fg, bg)
    }

    /// Fills `line` with row `y` of the font's pixels.
    fn paint(&mut self, y: u32) {
        let art = self.art;
        let font = &art.font;
        let (row, scan) = (y / font.height(), (y % font.height()) as usize);
        let cells = art.grid.row(row);
        let width = self.cell_width;
        for column in self.left / width..=self.right / width {
            let cell = cells.get(column as usize).copied().unwrap_or(Cell::BLANK);
            let (fg, bg) = self.inks(&cell);
            let bits = font.glyph(cell.glyph, self.look.nine)[scan];
            for pixel in 0..width {
                let x = column * width + pixel;
                if x < self.left || x > self.right {
                    continue;
                }
                let on = match pixel {
                    0..=7 => bits & (0x80 >> pixel) != 0,
                    // The ninth column: the eighth again for lines and solid blocks, else empty.
                    _ => bits & 1 != 0 && joins_its_neighbour(cell.glyph),
                };
                self.line[(x - self.left) as usize] = if on { fg } else { bg };
            }
        }
    }
}

/// The mean of `line` over each span.
fn squeeze(line: &[Light], left: u32, columns: &[Span], out: &mut [Light]) {
    for (span, out) in columns.iter().zip(out) {
        let (first, last) = ((span.first - left) as usize, (span.last - left) as usize);
        if first == last {
            *out = line[first];
            continue;
        }
        let mut sum = mixed(line[first], span.first_share, line[last], span.last_share);
        for &pixel in &line[first + 1..last] {
            sum = mixed(sum, 1.0, pixel, 1.0);
        }
        *out = sum.map(|s| s * span.scale);
    }
}

pub(crate) fn draw(
    art: &Art,
    look: Look,
    part: [f64; 4],
    out: (u32, u32),
) -> Result<Vec<u8>, Error> {
    let (native_width, native_height) = art.native_size(look);
    let [u0, v0, u1, v1] = part;
    let drawable = part.iter().all(|v| (0.0..=1.0).contains(v))
        && u0 < u1
        && v0 < v1
        && out.0 > 0
        && out.1 > 0
        && out.0 as u64 * out.1 as u64 <= MAX_PIXELS
        && out.0 <= MAX_SIDE
        && out.1 <= MAX_SIDE
        && native_width > 0
        && native_height > 0;
    if !drawable {
        return Err(Error::BadRegion);
    }
    let (width, height) = (out.0 as usize, out.1 as usize);
    let columns = spans(
        u0 * native_width as f64,
        u1 * native_width as f64,
        out.0,
        native_width,
    );
    let rows = spans(
        v0 * native_height as f64,
        v1 * native_height as f64,
        out.1,
        native_height,
    );
    let (left, right) = (columns[0].first, columns[width - 1].last);
    let mut painter = Painter {
        art,
        look,
        cell_width: if look.nine { 9 } else { 8 },
        palette: art.palette.map(light_of),
        left,
        right,
        line: vec![[0.0; 3]; (right - left + 1) as usize],
    };
    let mut pixels = vec![255u8; width * height * 4];
    // One row of the font's pixels, squeezed to the width asked for. Rows are asked for in
    // rising order, and a row that two output rows share is the last of one and the first of
    // the next, so keeping one is enough.
    let mut squeezed = vec![[0.0f32; 3]; width];
    let mut kept = None;
    let mut sum = vec![[0.0f32; 3]; width];
    for (y, span) in rows.iter().enumerate() {
        // The same as the row above, as happens when enlarging: copy it.
        if y > 0 && rows[y - 1] == *span && span.first == span.last {
            pixels.copy_within((y - 1) * width * 4..y * width * 4, y * width * 4);
            continue;
        }
        for row in span.first..=span.last {
            if kept != Some(row) {
                painter.paint(row);
                squeeze(&painter.line, left, &columns, &mut squeezed);
                kept = Some(row);
            }
            let share = match row {
                _ if span.first == span.last => 1.0,
                r if r == span.first => span.first_share * span.scale,
                r if r == span.last => span.last_share * span.scale,
                _ => span.scale,
            };
            // The first row starts the sum, and the others add to it.
            let so_far = if row == span.first { 0.0 } else { 1.0 };
            for (sum, &pixel) in sum.iter_mut().zip(&squeezed) {
                *sum = mixed(*sum, so_far, pixel, share);
            }
        }
        let line = &mut pixels[y * width * 4..(y + 1) * width * 4];
        for (rgba, light) in line.chunks_exact_mut(4).zip(&sum) {
            rgba[0] = from_light(light[0]);
            rgba[1] = from_light(light[1]);
            rgba[2] = from_light(light[2]);
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stored_value_comes_back_from_linear_light() {
        for value in 0..=255u8 {
            assert_eq!(from_light(to_light(value)), value);
        }
        assert_eq!(from_light(-1.0), 0);
        assert_eq!(from_light(9.0), 255);
        assert_eq!(from_light(f32::NAN), 0);
    }

    /// Half black and half white is the grey that looks half as bright, which is stored as 188
    /// and not as 128.
    #[test]
    fn a_mix_is_made_in_linear_light() {
        assert_eq!(from_light((to_light(0) + to_light(255)) / 2.0), 188);
    }

    #[test]
    fn a_whole_multiple_gives_every_pixel_one_source_pixel() {
        for times in [1u32, 2, 3, 7] {
            let all = spans(0.0, 10.0, 10 * times, 10);
            for (i, span) in all.iter().enumerate() {
                let want = i as u32 / times;
                assert_eq!((span.first, span.last), (want, want), "x{times} at {i}");
            }
        }
        // A part that starts and ends between cells, enlarged three times.
        let part = spans(2.0, 7.0, 15, 10);
        assert_eq!(part[0].first, 2);
        assert_eq!(part[14].last, 6);
        assert!(part.iter().all(|s| s.first == s.last));
    }

    #[test]
    fn shares_of_a_span_add_up_to_what_it_covers() {
        // Ten pixels into four: each covers two and a half.
        let smaller = spans(0.0, 10.0, 4, 10);
        let covered: Vec<(u32, u32)> = smaller.iter().map(|s| (s.first, s.last)).collect();
        assert_eq!(covered, [(0, 2), (2, 4), (5, 7), (7, 9)]);
        for span in &smaller {
            let sum = span.first_share + span.last_share + (span.last - span.first - 1) as f32;
            assert!((sum - 2.5).abs() < 1e-5, "{sum}");
            assert!((span.scale * sum - 1.0).abs() < 1e-5);
        }
        // 35% taller: a pixel lies in one source pixel or straddles two, never more.
        let taller = spans(0.0, 400.0, 540, 400);
        assert!(taller.iter().all(|s| s.last - s.first <= 1));
        assert_eq!(taller[539].last, 399);
    }
}
