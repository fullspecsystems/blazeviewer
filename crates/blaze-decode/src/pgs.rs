//! HDMV presentation graphics. Both MKV and MPEG-TS carry segments, with
//! different packet boundaries. Keep one epoch of indexed artwork and
//! emit a replacement (or clear) at each composition's presentation time.
//! No font, OCR, filesystem or platform decoder dependency.
use std::collections::BTreeMap;

// A UHD plane plus headroom for an object split over several segments.
const MAX_PIXELS: usize = 4096 * 2160;
const CACHE_LIMIT: usize = 16 * 1024 * 1024;
type Palette = [[u8; 4]; 256];

#[derive(Debug)]
pub struct Picture {
    pub canvas_w: usize,
    pub canvas_h: usize,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// Tight rows, premultiplied sRGB.
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct Display {
    pub at_ms: u64,
    pub picture: Option<Picture>,
}

struct Object {
    w: usize,
    h: usize,
    version: u8,
    expected: usize,
    data: Vec<u8>,
    ready: bool,
}

#[derive(Default)]
struct Plane {
    w: usize,
    h: usize,
    palette: u8,
    parts: Vec<Part>,
}
struct Part {
    id: usize,
    x: usize,
    y: usize,
    crop: Option<[usize; 4]>,
    forced: bool,
}

#[derive(Default)]
pub struct Decoder {
    palettes: BTreeMap<u8, Palette>,
    objects: BTreeMap<usize, Object>,
    plane: Plane,
    at: Option<u64>,
    broken: bool,
    partial: Vec<u8>,
    anchor: u64,
}

fn word(s: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_be_bytes(s.get(offset..offset + 2)?.try_into().ok()?) as usize)
}

impl Decoder {
    /// Buffer at most one incomplete segment (16-bit length). Preserve the
    /// timestamp of the first byte even if the END packet has a different PTS.
    pub fn push(
        &mut self,
        ms: u64,
        mut bytes: &[u8],
        forced_only: bool,
        mut emit: impl FnMut(Display),
    ) {
        let mut seg = std::mem::take(&mut self.partial);
        while !bytes.is_empty() {
            if seg.is_empty() {
                self.anchor = ms;
            }
            if seg.len() < 3 {
                let n = bytes.len().min(3 - seg.len());
                seg.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                if seg.len() < 3 {
                    break;
                }
            }
            let left = 3 + usize::from(u16::from_be_bytes([seg[1], seg[2]])) - seg.len();
            let n = left.min(bytes.len());
            seg.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if n < left {
                break;
            }
            let payload = &seg[3..];
            let ok = match seg[0] {
                0x16 => {
                    self.at = Some(self.anchor);
                    self.broken = false;
                    self.composition(payload)
                }
                0x14 => self.palette(payload),
                0x15 => self.object(payload),
                0x80 => {
                    if let Some(at_ms) = self.at.take() {
                        let picture = if self.broken || !payload.is_empty() {
                            None
                        } else {
                            self.compose(forced_only)
                        };
                        emit(Display { at_ms, picture });
                    }
                    Some(())
                }
                _ => Some(()), // window definitions and extensions
            };
            if ok.is_none() {
                self.broken = true;
                self.plane = Plane::default();
                self.objects.clear();
                self.palettes.clear();
            }
            seg.clear();
        }
        self.partial = seg;
    }

    fn composition(&mut self, s: &[u8]) -> Option<()> {
        let w = word(s, 0)?;
        let h = word(s, 2)?;
        let n = usize::from(*s.get(10)?);
        if w == 0 || h == 0 || w > 4096 || h > 2160 || n > 64 {
            return None;
        }
        if s[7] & 0x80 != 0 {
            self.palettes.clear();
            self.objects.clear();
            self.plane = Plane::default();
        }
        if s[8] & 0x80 != 0 && n == 0 {
            if (w, h) != (self.plane.w, self.plane.h) {
                return None;
            }
            self.plane.palette = s[9];
            return Some(());
        }
        let mut plane = Plane {
            w,
            h,
            palette: s[9],
            parts: Vec::with_capacity(n),
        };
        let mut rest = &s[11..];
        for _ in 0..n {
            let id = word(rest, 0)?;
            let x = word(rest, 4)?;
            let y = word(rest, 6)?;
            let flags = rest[3];
            rest = &rest[8..];
            let crop = if flags & 0x80 != 0 {
                let rect = [
                    word(rest, 0)?,
                    word(rest, 2)?,
                    word(rest, 4)?,
                    word(rest, 6)?,
                ];
                rest = &rest[8..];
                Some(rect)
            } else {
                None
            };
            plane.parts.push(Part {
                id,
                x,
                y,
                crop,
                forced: flags & 0x40 != 0,
            });
        }
        self.plane = plane;
        Some(())
    }

    fn palette(&mut self, s: &[u8]) -> Option<()> {
        let entries = s.get(2..)?;
        if !entries.len().is_multiple_of(5) || entries.len() > 256 * 5 || s[0] >= 8 {
            return None;
        }
        let pal = self.palettes.entry(s[0]).or_insert([[0; 4]; 256]);
        for e in entries.chunks_exact(5) {
            let y = (i32::from(e[1]) - 16) * 298;
            let cr = i32::from(e[2]) - 128;
            let cb = i32::from(e[3]) - 128;
            let a = e[4];
            let channel =
                |ch: i32| ((((y + ch + 128) >> 8).clamp(0, 255) * i32::from(a) + 127) / 255) as u8;
            let (r, g, b) = if self.plane.h >= 720 {
                (459 * cr, -55 * cb - 136 * cr, 541 * cb)
            } else {
                (409 * cr, -100 * cb - 208 * cr, 516 * cb)
            };
            pal[e[0] as usize] = [channel(r), channel(g), channel(b), a];
        }
        Some(())
    }

    fn object(&mut self, s: &[u8]) -> Option<()> {
        let id = word(s, 0)?;
        let flags = *s.get(3)?;
        let chunk = if flags & 0x80 != 0 {
            let w = word(s, 7)?;
            let h = word(s, 9)?;
            let expected = ((usize::from(s[4]) << 16) + word(s, 5)?).checked_sub(4)?;
            self.objects.remove(&id);
            let used = self
                .objects
                .values()
                .map(|o| o.expected.max(o.w * o.h))
                .sum::<usize>();
            if self.objects.len() >= 64
                || w == 0
                || h == 0
                || w > self.plane.w
                || h > self.plane.h
                || used + expected.max(w * h) > CACHE_LIMIT
            {
                return None;
            }
            self.objects.insert(
                id,
                Object {
                    w,
                    h,
                    version: s[2],
                    expected,
                    data: Vec::new(),
                    ready: false,
                },
            );
            &s[11..]
        } else {
            &s[4..]
        };
        let o = self.objects.get_mut(&id)?;
        if o.ready || o.version != s[2] || o.data.len() + chunk.len() > o.expected {
            return None;
        }
        o.data.extend_from_slice(chunk);
        if flags & 0x40 != 0 {
            if o.data.len() != o.expected {
                return None;
            }
            o.data = indices(&o.data, o.w, o.h)?;
            o.ready = true;
        }
        Some(())
    }

    fn compose(&self, forced_only: bool) -> Option<Picture> {
        let p = &self.plane;
        let palette = self.palettes.get(&p.palette)?;
        let mut tiles = Vec::new();
        let (mut x, mut y, mut right, mut bottom) = (p.w, p.h, 0, 0);
        let mut budget = 2 * MAX_PIXELS;
        for part in p.parts.iter().filter(|part| !forced_only || part.forced) {
            let o = self.objects.get(&part.id)?;
            let [sx, sy, w, h] = part.crop.unwrap_or([0, 0, o.w, o.h]);
            if !o.ready || sx + w > o.w || sy + h > o.h {
                return None;
            }
            let w = w.min(p.w.saturating_sub(part.x));
            let h = h.min(p.h.saturating_sub(part.y));
            if w == 0 || h == 0 {
                continue;
            }
            budget = budget.checked_sub(w * h)?;
            x = x.min(part.x);
            y = y.min(part.y);
            right = right.max(part.x + w);
            bottom = bottom.max(part.y + h);
            tiles.push((part, o, sx, sy, w, h));
        }
        if tiles.is_empty() {
            return None;
        }
        let (w, h) = (right - x, bottom - y);
        let mut rgba = vec![0; w * h * 4];
        for (part, o, sx, sy, tw, th) in tiles {
            for row in 0..th {
                let src = (row + sy) * o.w + sx;
                let dst = ((part.y - y + row) * w + part.x - x) * 4;
                for (&i, pixel) in o.data[src..src + tw]
                    .iter()
                    .zip(rgba[dst..].chunks_exact_mut(4))
                {
                    let color = palette[i as usize];
                    let inv = 255 - u16::from(color[3]);
                    for (dst, c) in pixel.iter_mut().zip(color) {
                        *dst = c + ((u16::from(*dst) * inv + 127) / 255) as u8;
                    }
                }
            }
        }
        Some(Picture {
            canvas_w: p.w,
            canvas_h: p.h,
            x,
            y,
            w,
            h,
            rgba,
        })
    }
}

// Each zero escape encodes a row end, a short run, or a 14-bit run,
// optionally followed by an explicit palette index. Never cross a row.
fn indices(bytes: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(w * h);
    let mut stream = bytes.iter().copied();
    for row in 1..=h {
        let end = row * w;
        loop {
            let literal = stream.next()?;
            if literal != 0 {
                if out.len() >= end {
                    return None;
                }
                out.push(literal);
                continue;
            }
            let code = stream.next()?;
            if code == 0 {
                if out.len() != end {
                    return None;
                }
                break;
            }
            let mut n = usize::from(code & 63);
            if code & 64 != 0 {
                n = (n << 8) + usize::from(stream.next()?);
            }
            if n == 0 || out.len() + n > end {
                return None;
            }
            let index = if code & 128 != 0 { stream.next()? } else { 0 };
            out.resize(out.len() + n, index);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut s = vec![kind];
        s.extend((data.len() as u16).to_be_bytes());
        s.extend(data);
        s
    }
    fn sample() -> Vec<u8> {
        [
            // Two overlapping objects, the second a cropped, forced sign.
            segment(
                0x16,
                &[
                    0, 64, 0, 48, 0, 0, 0, 128, 0, 0, 2, 0, 1, 0, 0, 0, 5, 0, 2, 0, 1, 1, 192, 0,
                    6, 0, 2, 0, 0, 0, 0, 0, 1, 0, 1,
                ],
            ),
            segment(0x14, &[0, 0, 1, 235, 128, 128, 128, 2, 16, 128, 128, 255]),
            segment(0x15, &[0, 1, 0, 128, 0, 0, 8, 0, 2, 0, 1, 1]),
            segment(0x15, &[0, 1, 0, 64, 2, 0, 0]),
            segment(0x80, &[]),
        ]
        .concat()
    }
    #[test]
    fn hd_red_uses_cr_before_cb_and_clips_to_canvas() {
        let bytes = [
            segment(
                0x16,
                &[
                    7, 128, 4, 56, 0, 0, 0, 128, 0, 0, 1, 0, 1, 0, 0, 7, 127, 4, 55,
                ],
            ),
            segment(0x14, &[0, 0, 1, 63, 240, 102, 255]),
            segment(
                0x15,
                &[0, 1, 0, 192, 0, 0, 10, 0, 80, 0, 1, 0, 192, 80, 1, 0, 0],
            ),
            segment(0x80, &[]),
        ]
        .concat();
        let mut out = Vec::new();
        Decoder::default().push(95, &bytes, false, |d| out.push(d));
        let pic = out.pop().unwrap().picture.unwrap();
        assert_eq!((pic.x, pic.y, pic.w, pic.h), (1919, 1079, 1, 1));
        assert_eq!(pic.rgba, [255, 1, 0, 255]);
    }

    #[test]
    fn split_segments_crop_order_alpha_and_forced_filter() {
        for forced in [false, true] {
            let mut p = Decoder::default();
            let mut out = vec![];
            for (n, byte) in sample().iter().enumerate() {
                p.push(n as u64, &[*byte], forced, |e| out.push(e));
            }
            let e = out.pop().unwrap();
            assert_eq!(e.at_ms, 0);
            let pic = e.picture.unwrap();
            assert_eq!((pic.y, pic.h, pic.canvas_w, pic.canvas_h), (2, 1, 64, 48));
            if forced {
                assert_eq!((pic.x, pic.w), (6, 1));
                assert_eq!(pic.rgba, [128; 4]);
            } else {
                assert_eq!((pic.x, pic.w), (5, 2));
                assert_eq!(pic.rgba, [128, 128, 128, 128, 128, 128, 128, 255]);
            }
        }
    }
    #[test]
    fn palette_animation_reuses_objects_and_empty_set_clears() {
        let mut p = Decoder::default();
        p.push(0, &sample(), false, |_| {});
        let fade = [
            segment(0x16, &[0, 64, 0, 48, 0, 0, 1, 0, 128, 0, 0]),
            segment(0x14, &[0, 1, 1, 235, 128, 128, 0]),
            segment(0x80, &[]),
        ]
        .concat();
        let clear = [
            segment(0x16, &[0, 64, 0, 48, 0, 0, 2, 0, 0, 0, 0]),
            segment(0x80, &[]),
        ]
        .concat();
        let mut out = vec![];
        p.push(100, &fade, false, |e| out.push(e.picture));
        p.push(300, &clear, false, |e| out.push(e.picture));
        assert_eq!(out[0].as_ref().unwrap().rgba, [0, 0, 0, 0, 0, 0, 0, 255]);
        assert!(out[1].is_none());
    }
    #[test]
    fn corrupt_run_or_oversized_object_clears_without_partial_pixels() {
        for data in [
            &[0, 1, 0, 64, 0, 63, 0][..],
            &[0, 1, 0, 192, 0, 0, 5, 255, 255, 255, 255, 1],
        ] {
            let mut bad = sample();
            bad.truncate(bad.len() - 13);
            bad.extend(segment(0x15, data));
            bad.extend(segment(0x80, &[]));
            let mut count = 0;
            Decoder::default().push(0, &bad, false, |e| {
                count += 1;
                assert!(e.picture.is_none());
            });
            assert_eq!(count, 1);
        }
    }
}
