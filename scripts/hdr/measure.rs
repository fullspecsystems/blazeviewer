//! Measure the six patches in crates/blaze-decode/tests/fixtures/hdr.
//! Keep these independent of the shipping decoder and shader.
use std::io::{self, BufRead};

pub const PQ: [f32; 6] = [0., 100., 203., 400., 1000., 4000.];
pub const HLG: [f32; 6] = [0., 50., 100., 203., 400., 1000.];
pub type Samples = [[f32; 3]; 6];

pub fn mean(rgb: [f32; 3]) -> f32 {
    rgb.iter().sum::<f32>() / 3.
}

// Mirror the highlight shoulder in blaze-render's fs_present, in multiples of SDR
// white. Windows captures are divided by SDR white first. Neither model describes
// physical panel output.
pub fn expected(nits: [f32; 6], headroom: f32) -> [f32; 6] {
    nits.map(|n| {
        let v = n / 203.;
        if headroom <= 0. || v <= 1. {
            return v;
        }
        let m = headroom - 1.;
        1. + (v - 1.) * m / (v - 1. + m)
    })
}

pub fn failures(samples: &Samples, target: [f32; 6]) -> Vec<&'static str> {
    let mut faults = Vec::new();
    let levels = samples.map(mean);
    if levels
        .iter()
        .zip(target)
        .any(|(v, t)| (v - t).abs() > 0.02_f32.max(t * 0.06))
    {
        faults.push("scale");
    }
    if samples
        .iter()
        .zip(levels)
        .any(|(rgb, l)| rgb.iter().any(|v| (l - v).abs() > 0.015_f32.max(l * 0.03)))
    {
        faults.push("tint");
    }
    if (1..6).any(|i| target[i] - target[i - 1] > 0.015 && levels[i] - levels[i - 1] < 0.005) {
        faults.push("clipping");
    }
    faults
}

// macOS: current and potential EDR headroom. Windows: SDR white in scRGB units
// (0 with HDR off) and the panel's peak over SDR white (0 if unknown).
pub struct Display {
    pub id: String,
    pub current: f32,
    pub potential: f32,
}

impl Display {
    pub fn active(&self) -> bool {
        if cfg!(windows) {
            self.current >= 1.
        } else {
            self.potential > 1. && self.current > 1.
        }
    }
}

pub struct Measurement {
    pub samples: Samples,
    pub counter: Option<u8>,
}

pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 4]>,
}

// A line of ASCII followed by tightly packed, little-endian RGBA32F rows.
// Read one row of bytes at a time so even an 8K capture needs only one frame.
pub fn read_frame(reader: &mut impl BufRead) -> io::Result<(Display, Frame)> {
    let invalid = || io::Error::other("invalid capture header");
    let mut header = String::new();
    reader.read_line(&mut header)?;
    let fields = header.split_whitespace().collect::<Vec<_>>();
    let ["BH1", w, h, id, current, potential] = fields.as_slice() else {
        return Err(invalid());
    };
    let width: usize = w.parse().map_err(|_| invalid())?;
    let height: usize = h.parse().map_err(|_| invalid())?;
    if width < 48 || height < 8 || width > 32768 || height > 32768 || width * height > 48_000_000 {
        return Err(invalid());
    }
    let display = Display {
        id: id.to_string(),
        current: current.parse().map_err(|_| invalid())?,
        potential: potential.parse().map_err(|_| invalid())?,
    };
    if !display.current.is_finite() || !display.potential.is_finite() {
        return Err(invalid());
    }
    let mut row = vec![0; width * 16];
    let mut pixels = Vec::with_capacity(width * height);
    for _ in 0..height {
        reader.read_exact(&mut row)?;
        for p in row.chunks_exact(16) {
            pixels.push(std::array::from_fn(|i| {
                f32::from_le_bytes(p[4 * i..4 * i + 4].try_into().unwrap())
            }));
        }
    }
    Ok((
        display,
        Frame {
            width,
            height,
            pixels,
        },
    ))
}

impl Frame {
    // Find the first two rising edges on a scanline.
    // The other three may be absent in clipped screenshots. Sample only the flat
    // interiors so window decorations, resampling and one bad pixel don't count.
    pub fn measure(&self, rect: Option<[usize; 4]>) -> Result<Measurement, &'static str> {
        if let Some([x, y, w, h]) = rect {
            if w < 48
                || h < 8
                || x.saturating_add(w) > self.width
                || y.saturating_add(h) > self.height
            {
                return Err("invalid --rect");
            }
            return self
                .sample(x as f32, w as f32 / 6., y + h / 2)
                .ok_or("invalid card in --rect");
        }
        let step = (self.height / 48).max(1);
        // Try strong edges first. A very dim SDR fallback can have steps
        // smaller than the texture noise on an HDR movie.
        for threshold in [0.025, 0.0015] {
            for offset in 0..=18 {
                for y in [
                    self.height / 2 + offset * step,
                    (self.height / 2).saturating_sub(offset * step),
                ] {
                    if y < 3 || y + 3 >= self.height {
                        continue;
                    }
                    let row = &self.pixels[y * self.width..(y + 1) * self.width];
                    let mut first = 0;
                    for x in 2..self.width - 2 {
                        if row[x + 2][1] - row[x - 2][1] < threshold || x < first + 8 {
                            continue;
                        }
                        let pitch = (x - first) as f32;
                        let left = first as f32 + 2. - pitch;
                        first = x;
                        if let Some(s) = self.sample(left, pitch, y) {
                            return Ok(s);
                        }
                    }
                }
            }
        }
        Err("six-patch card not found (flat, obstructed or still loading)")
    }

    fn sample(&self, left: f32, pitch: f32, y: usize) -> Option<Measurement> {
        if left < -pitch * 0.1 || left + 5.8 * pitch > self.width as f32 {
            return None;
        }
        let mut samples = [[0.; 3]; 6];
        for (i, rgb) in samples.iter_mut().enumerate() {
            let center = left + (i as f32 + 0.5) * pitch;
            for (channel, value) in rgb.iter_mut().enumerate() {
                let mut values = [0.; 9];
                for (j, v) in values.iter_mut().enumerate() {
                    let x = (center + ((j % 3) as f32 - 1.) * pitch * 0.18) as usize;
                    let pixel = self.pixels[(y + j / 3 - 1) * self.width + x];
                    if !(pixel[3] >= 0.99 && pixel[channel].is_finite()) {
                        return None;
                    }
                    *v = pixel[channel];
                }
                values.sort_by(f32::total_cmp);
                *value = values[4];
                if values[7] - values[1] > 0.02_f32.max(*value * 0.04) {
                    return None;
                }
            }
        }
        let levels = samples.map(mean);
        if levels[0].abs() > 0.10
            || levels[1] < levels[0] + 0.002
            || levels[2] < levels[1] + 0.002
            || levels[3] < levels[2] - 0.01
            || levels[4] < levels[3] - 0.01
            || levels[5] < levels[4] - 0.01
        {
            return None;
        }
        let counter = self.counter(left, pitch, y, levels[5]);
        Some(Measurement { samples, counter })
    }

    // motion.sh encodes eight dark/light cells down the right edge.
    // Find their vertical extent on the neighbouring solid highlight.
    fn counter(&self, left: f32, pitch: f32, y: usize, peak: f32) -> Option<u8> {
        let highlight = (left + 5.5 * pitch) as usize;
        let marker = (left + 5.90 * pitch) as usize;
        if marker >= self.width {
            return None;
        }
        let bright = |row: usize| self.pixels[row * self.width + highlight][1] > peak * 0.8;
        let mut top = y;
        while top > 0 && bright(top - 1) {
            top -= 1
        }
        let mut bottom = y;
        while bottom < self.height && bright(bottom) {
            bottom += 1
        }
        let h = bottom - top;
        if (h as f32 - pitch).abs() > pitch * 0.06 + 2. || h < 24 {
            return None;
        }
        let mut counter = 0;
        for bit in 0..8 {
            let row = top + h * (2 * bit + 1) / 16;
            let ratio = self.pixels[row * self.width + marker][1] / peak;
            if ratio < 0.2 {
                counter |= 1 << bit;
            } else if !(0.8..1.2).contains(&ratio) {
                return None;
            }
        }
        Some(counter)
    }
}
