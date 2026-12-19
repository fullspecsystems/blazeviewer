//! Measure the six patches in crates/blaze-decode/tests/fixtures/hdr.
//! Keep these independent of the shipping decoder and shader.
use std::io::{self, BufRead};

pub const PQ: [f32; 6] = [0., 100., 203., 400., 1000., 4000.];
pub const HLG: [f32; 6] = [0., 50., 100., 203., 400., 1000.];
pub type Samples = [[f32; 3]; 6];
// The colour cards' second row, under the grey one: linear BT.709 display light in
// multiples of SDR white. Keep in step with make_card.py and blaze-decode's hdr_audit.rs.
// Red, green, blue, a warm mid tone, orange above white, and BT.2020 green outside
// BT.709. HLG follows BT.2100's OOTF, which scales a pixel by its scene luminance.
pub const COLOR: Samples = [
    [0.75, 0., 0.],
    [0., 0.75, 0.],
    [0., 0., 0.75],
    [0.6, 0.4, 0.3],
    [2.4, 0.8, 0.],
    [-0.3526, 0.6797, -0.0603],
];

pub fn mean(rgb: [f32; 3]) -> f32 {
    rgb.iter().sum::<f32>() / 3.
}

fn peak(rgb: [f32; 3]) -> f32 {
    rgb.iter().fold(0., |m, v| m.max(v.abs()))
}

// Mirror the highlight shoulder in blaze-render's fs_present, in multiples of SDR
// white. Windows captures are divided by SDR white first. Neither model describes
// physical panel output.
fn rolloff(v: f32, headroom: f32) -> f32 {
    if headroom <= 0. || v <= 1. {
        return v;
    }
    let m = headroom - 1.;
    1. + (v - 1.) * m / (v - 1. + m)
}

pub fn expected(nits: [f32; 6], headroom: f32) -> [f32; 6] {
    nits.map(|n| rolloff(n / 203., headroom))
}

// fs_present rolls a colour off by its brightest channel and scales all three with it,
// so a highlight keeps its hue.
pub fn expected_colors(headroom: f32) -> Samples {
    COLOR.map(|rgb| {
        let m = rgb.iter().fold(0f32, |a, &b| a.max(b));
        rgb.map(|v| if m > 1. { v * rolloff(m, headroom) / m } else { v })
    })
}

// Each channel within 6% of the patch's largest channel, or 0.02. "gamut" means the
// colour outside BT.709 lost its negative red, as a clip to BT.709 would do.
pub fn color_failures(samples: &Samples, target: &Samples) -> Vec<&'static str> {
    let mut faults = Vec::new();
    if samples.iter().zip(target).any(|(rgb, t)| {
        let tolerance = 0.02_f32.max(peak(*t) * 0.06);
        rgb.iter().zip(t).any(|(v, t)| (v - t).abs() > tolerance)
    }) {
        faults.push("colour");
    }
    if target[5][0] < -0.1 && samples[5][0] > target[5][0] * 0.3 {
        faults.push("gamut");
    }
    faults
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
    // The colour row, when the card has one and it was asked for.
    pub colors: Option<Samples>,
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
    // With `colors`, a colour card's grey row and then the colour row below it. A colour
    // row read as a grey strip finds no colours under it, so the search moves on. --rect
    // frames the grey row.
    pub fn measure(
        &self,
        rect: Option<[usize; 4]>,
        colors: bool,
    ) -> Result<Measurement, &'static str> {
        if let Some([x, y, w, h]) = rect {
            if w < 48
                || h < 8
                || x.saturating_add(w) > self.width
                || y.saturating_add(h) > self.height
            {
                return Err("invalid --rect");
            }
            let mut m = self
                .sample(x as f32, w as f32 / 6., y + h / 2)
                .ok_or("invalid card in --rect")?;
            if colors {
                let row = y + h + h / 2;
                m.colors = Some(
                    self.color_row(x as f32, w as f32 / 6., row)
                        .ok_or("no colour row under --rect")?,
                );
            }
            return Ok(m);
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
                        let Some(mut s) = self.sample(left, pitch, y) else {
                            continue;
                        };
                        if !colors {
                            return Ok(s);
                        }
                        let below = self
                            .extent(left, pitch, y, s.samples[5][1])
                            .and_then(|(top, h)| self.color_row(left, pitch, top + h * 3 / 2));
                        if below.is_some() {
                            s.colors = below;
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
            *rgb = self.patch(left + (i as f32 + 0.5) * pitch, pitch, y)?;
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
        Some(Measurement {
            samples,
            counter,
            colors: None,
        })
    }

    // The per-channel median of a 3x3 grid around a patch centre, if the patch is flat.
    fn patch(&self, center: f32, pitch: f32, y: usize) -> Option<[f32; 3]> {
        let mut rgb = [0.; 3];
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
            if values[7] - values[1] > 0.02_f32.max(value.abs() * 0.04) {
                return None;
            }
        }
        Some(rgb)
    }

    // The colour row centred on `y`: six flat patches, not a blank background.
    fn color_row(&self, left: f32, pitch: f32, y: usize) -> Option<Samples> {
        if y < 1 || y + 1 >= self.height {
            return None;
        }
        let mut colors = [[0.; 3]; 6];
        for (i, rgb) in colors.iter_mut().enumerate() {
            *rgb = self.patch(left + (i as f32 + 0.5) * pitch, pitch, y)?;
        }
        (colors.iter().map(|c| peak(*c)).fold(0., f32::max) > 0.1).then_some(colors)
    }

    // The rows the grey strip spans, found down its solid brightest patch: the top row
    // and the height, which must match the pitch of a square patch.
    fn extent(&self, left: f32, pitch: f32, y: usize, peak: f32) -> Option<(usize, usize)> {
        let highlight = (left + 5.5 * pitch) as usize;
        if highlight >= self.width {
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
        Some((top, h))
    }

    // motion.sh encodes eight dark/light cells down the right edge.
    // Find their vertical extent on the neighbouring solid highlight.
    fn counter(&self, left: f32, pitch: f32, y: usize, peak: f32) -> Option<u8> {
        let marker = (left + 5.90 * pitch) as usize;
        if marker >= self.width {
            return None;
        }
        let (top, h) = self.extent(left, pitch, y, peak)?;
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
