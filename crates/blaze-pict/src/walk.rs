//! A picture's commands, one after the other: what each is, how long it is, and what's drawn of it.
//!
//! The lengths are the whole of it. A command that isn't drawn still has to be stepped over exactly, or everything after it is
//! read as something else. Apple's table gives a length for every number a command can have, also for those it never used.

use crate::bits::{unpack_bytes, unpack_words, Pixels};
use crate::canvas::{Area, Canvas, Ink, Rect};
use crate::{Decoded, Embedded, Error, Limits, Notes, Picture};

/// The most a picture is drawn larger than its frame says, for bitmaps that have more pixels than the frame has points. A scan of
/// 300 to the inch in a frame of 72 has about four.
const MOST_DETAIL: f64 = 8.0;

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let got = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(got)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn rect(&mut self) -> Option<Rect> {
        let mut side = || self.i16().map(i32::from);
        Some(Rect {
            top: side()?,
            left: side()?,
            bottom: side()?,
            right: side()?,
        })
    }
    /// A region: its size, the rectangle around it, and the rows of its shape, which are stepped over. `true` when it's only
    /// the rectangle.
    fn region(&mut self) -> Option<(Rect, bool)> {
        let size = self.u16()? as usize;
        let around = self.rect()?;
        self.skip(size.checked_sub(10)?)?;
        Some((around, size == 10))
    }
}

/// Where a picture begins in a file.
struct Start {
    frame: Rect,
    version: u8,
    /// Its first command.
    at: usize,
    /// Its first byte. Commands of version 2 begin at even places from here.
    base: usize,
}

fn start_at(bytes: &[u8], base: usize) -> Option<Start> {
    let mut cur = Cursor {
        data: bytes,
        pos: base,
    };
    cur.skip(2)?; // the size, which has been wrong since pictures got larger than 32 KB
    let frame = cur.rect()?;
    let (version, at) = match bytes.get(cur.pos..)? {
        [0x00, 0x11, 0x02, 0xFF, ..] => (2, cur.pos + 4),
        [0x11, 0x01, ..] => (1, cur.pos + 2),
        _ => return None,
    };
    if frame.is_empty() {
        return None;
    }
    let frame = own_frame(bytes, at, &frame).unwrap_or(frame);
    Some(Start {
        frame,
        version,
        at,
        base,
    })
}

/// A picture of version 2 can say in its first command that it's finer than 72 points to the inch. Then everything in it is
/// placed in a frame of its own pixels, which that command gives, and the frame at the file's beginning is only how large it
/// is on paper. Whoever draws by the first frame gets the top left corner of a scan and nothing else.
///
/// It's taken only if it has the first frame's shape, give or take the point that the first one was rounded to. Some programs
/// wrote other things there.
fn own_frame(bytes: &[u8], at: usize, first: &Rect) -> Option<Rect> {
    let mut cur = Cursor {
        data: bytes,
        pos: at,
    };
    if cur.u16()? != 0x0C00 || cur.u16()? != 0xFFFE {
        return None;
    }
    cur.skip(2 + 4 + 4)?;
    let own = cur.rect()?;
    let (w, h, fw, fh) = (own.width(), own.height(), first.width(), first.height());
    let same_shape = w * (fh - 1) <= h * (fw + 1) && h * (fw - 1) <= w * (fh + 1);
    (!own.is_empty() && same_shape).then_some(own)
}

/// A file has 512 bytes before the picture that say nothing. A picture from elsewhere, such as a resource, has none.
fn start(bytes: &[u8]) -> Option<Start> {
    start_at(bytes, 512).or_else(|| start_at(bytes, 0))
}

/// Whether these bytes begin as a PICT does. For files without an ending, which is how the old Mac left most of them.
pub fn looks_like_pict(bytes: &[u8]) -> bool {
    start(bytes).is_some()
}

/// Reads a PICT and draws what can be drawn of it. `decode` is asked for each picture in another format that's in it, and may
/// say no.
pub fn read(
    bytes: &[u8],
    limits: &Limits,
    decode: &mut dyn FnMut(&Embedded) -> Option<Decoded>,
) -> Result<Picture, Error> {
    let start = start(bytes).ok_or(Error::NotPict)?;
    let (width, height) = (start.frame.width(), start.frame.height());
    let named = |mut notes: Notes| {
        (notes.version, notes.frame) = (start.version, (width as u32, height as u32));
        notes
    };
    // Once through to see what there is to draw and how much detail it has. No picture is made for a file with nothing to draw
    // in it, whatever size its frame says.
    let mut look = Walk::new(limits, &start, 1.0, None, decode);
    look.run(bytes, &start);
    if look.notes.bitmaps == 0 && !look.hopeful {
        return Err(Error::NothingDrawn(named(look.notes)));
    }
    // A picture of nothing but bitmaps is as large as they are. With lines or text in it, it's never smaller than its frame.
    let only_pictures = look.notes.shapes == 0 && look.notes.texts == 0;
    let least = if only_pictures { 0.0 } else { 1.0 };
    let mut scale = match look.detail > 0.0 {
        true => look.detail.clamp(least, MOST_DETAIL),
        false => 1.0,
    };
    let fits = |scale: f64| {
        let (w, h) = (width as f64 * scale, height as f64 * scale);
        let side = limits.max_side as f64;
        (w <= side && h <= side && w * h <= limits.max_pixels as f64) || scale < 1e-6
    };
    while !fits(scale) {
        scale *= 0.9;
    }
    let size = |side: i64| ((side as f64 * scale).round() as u32).clamp(1, limits.max_side.max(1));
    let (w, mut h) = (size(width), size(height));
    while u64::from(w) * u64::from(h) > limits.max_pixels && h > 1 {
        h -= 1;
    }
    // Then once more to draw at that size.
    let canvas = Canvas::new(w, h, limits.max_work);
    let mut draw = Walk::new(limits, &start, scale, Some(canvas), look.decode);
    draw.run(bytes, &start);
    let notes = named(draw.notes);
    let canvas = draw.canvas.take().ok_or(Error::NotPict)?;
    if notes.bitmaps == 0 && notes.embedded == 0 {
        return Err(Error::NothingDrawn(notes));
    }
    Ok(Picture {
        width: canvas.width,
        height: canvas.height,
        rgba: canvas.rgba,
        notes,
    })
}

struct Walk<'l, 'd> {
    limits: &'l Limits,
    frame: Rect,
    /// Pixels of the canvas for each point of the frame.
    scale: f64,
    /// How far the coordinates have been moved by the picture's own commands.
    origin: (i32, i32),
    /// Nothing is drawn outside of it, in the frame's coordinates.
    clip: Rect,
    notes: Notes,
    /// `None`: only looking at what there is to draw, and how much detail it has.
    canvas: Option<Canvas>,
    /// The most pixels a bitmap has for each point of where it goes. Nought if there's no bitmap.
    detail: f64,
    /// There's a picture in another format that a decoder may be able to read.
    hopeful: bool,
    /// Rows left to step over or unpack before the file has asked for too much. Rows can take no bytes at all, so the
    /// file's length doesn't count them.
    steps: u64,
    decode: &'d mut dyn FnMut(&Embedded) -> Option<Decoded>,
    /// An embedded picture was just drawn, and what follows is what a Mac without QuickTime drew in its place: a note that
    /// QuickTime is needed, or a coarse bitmap. It's left out until the picture sets its clip again or brings the next one.
    stand_in: bool,
    row: Vec<u8>,
    colours: Vec<[u8; 3]>,
}

/// What a command leaves to do.
enum Next {
    Go,
    End,
}

impl<'l, 'd> Walk<'l, 'd> {
    fn new(
        limits: &'l Limits,
        start: &Start,
        scale: f64,
        canvas: Option<Canvas>,
        decode: &'d mut dyn FnMut(&Embedded) -> Option<Decoded>,
    ) -> Self {
        Walk {
            limits,
            frame: start.frame,
            scale,
            origin: (0, 0),
            clip: start.frame,
            notes: Notes::default(),
            canvas,
            detail: 0.0,
            hopeful: false,
            steps: limits.max_work,
            decode,
            stand_in: false,
            row: Vec::new(),
            colours: Vec::new(),
        }
    }

    fn run(&mut self, bytes: &[u8], start: &Start) {
        let mut cur = Cursor {
            data: bytes,
            pos: start.at,
        };
        let wide = start.version == 2;
        for _ in 0..self.limits.max_ops {
            if wide && (cur.pos - start.base) % 2 == 1 {
                cur.pos += 1;
            }
            let op = match wide {
                true => cur.u16(),
                false => cur.u8().map(u16::from),
            };
            match op.and_then(|op| self.command(&mut cur, op, wide)) {
                Some(Next::Go) => {}
                Some(Next::End) => return,
                None => break,
            }
        }
        self.notes.cut_short = true;
    }

    /// A rectangle of the picture on the canvas.
    fn area(&self, r: Rect) -> Area {
        let at = |v: i32, from: i32| ((v as f64 - from as f64) * self.scale).round() as i64;
        Area {
            x0: at(r.left, self.frame.left),
            y0: at(r.top, self.frame.top),
            x1: at(r.right, self.frame.left),
            y1: at(r.bottom, self.frame.top),
        }
    }

    fn here(&self, r: Rect) -> Rect {
        r.shifted(self.origin.0, self.origin.1)
    }

    /// Counts work on a bitmap's rows. `None` when one file has asked for too much of it.
    fn step(&mut self, count: u64) -> Option<()> {
        self.steps = self.steps.checked_sub(count)?;
        Some(())
    }

    /// One command. `None`: the file ended in it, or it's one whose length nobody can know.
    fn command(&mut self, cur: &mut Cursor, op: u16, wide: bool) -> Option<Next> {
        // What isn't drawn yet, unless it's cut away anyway: a picture with a QuickTime picture in it carries a note for readers
        // that can't show that, with everything cut away for those that can.
        if !self.clip.is_empty() && !self.stand_in {
            match op {
                0x20..=0x23
                | 0x30..=0x34
                | 0x38..=0x3C
                | 0x40..=0x44
                | 0x48..=0x4C
                | 0x50..=0x54
                | 0x58..=0x5C
                | 0x60..=0x64
                | 0x68..=0x6C
                | 0x70..=0x74
                | 0x78..=0x7C
                | 0x80..=0x84
                | 0x88..=0x8C => self.notes.shapes += 1,
                0x28..=0x2B => self.notes.texts += 1,
                _ => {}
            }
        }
        match op {
            0xFF => return Some(Next::End),
            0x01 => {
                let (around, plain) = cur.region()?;
                self.clip = self.here(around);
                self.stand_in = false;
                self.notes.simplified |= !plain && !around.is_empty();
            }
            0x0C => {
                let (dh, dv) = (cur.i16()?, cur.i16()?);
                self.origin = (
                    self.origin.0.saturating_add(dh.into()),
                    self.origin.1.saturating_add(dv.into()),
                );
            }
            0x11 => cur.skip(if wide { 2 } else { 1 })?,
            0x12..=0x14 => self.pattern(cur)?,
            0x28 => {
                cur.skip(4)?;
                let count = cur.u8()?;
                cur.skip(count.into())?;
            }
            0x29 | 0x2A => {
                cur.skip(1)?;
                let count = cur.u8()?;
                cur.skip(count.into())?;
            }
            0x2B => {
                cur.skip(2)?;
                let count = cur.u8()?;
                cur.skip(count.into())?;
            }
            0x70..=0x77 | 0x80..=0x87 => {
                let size = cur.u16()? as usize;
                cur.skip(size.checked_sub(2)?)?;
            }
            0x90 | 0x91 | 0x98 | 0x99 | 0x9A | 0x9B => self.bitmap(cur, op)?,
            0xA1 => {
                cur.skip(2)?;
                let size = cur.u16()?;
                cur.skip(size.into())?;
            }
            0x24..=0x27 | 0x2C..=0x2F | 0x92..=0x97 | 0x9C..=0x9F | 0xA2..=0xAF => {
                let size = cur.u16()?;
                cur.skip(size.into())?;
            }
            0x8200 => self.embedded(cur)?,
            0x8201 => self.uncompressed(cur)?,
            0xD0..=0xFE | 0x8100..=0xFFFF => {
                let size = cur.u32()?;
                cur.skip(size as usize)?;
            }
            _ => cur.skip(plain(op)?)?,
        }
        Some(Next::Go)
    }

    fn unread(&mut self, codec: [u8; 4]) {
        if !self.notes.unread.contains(&codec) && self.notes.unread.len() < 16 {
            self.notes.unread.push(codec);
        }
    }

    /// A colour table: for each number a pixel can have, its colour.
    fn colour_table(cur: &mut Cursor) -> Option<Vec<[u8; 3]>> {
        cur.skip(4)?;
        let by_place = cur.u16()? & 0x8000 != 0;
        let count = cur.u16()? as usize + 1;
        let mut colours = vec![[0u8; 3]; count.min(256)];
        for place in 0..count {
            let value = cur.u16()? as usize;
            let rgb = [cur.u16()?, cur.u16()?, cur.u16()?].map(|v| (v >> 8) as u8);
            let index = if by_place { place } else { value };
            if let Some(slot) = colours.get_mut(index) {
                *slot = rgb;
            }
        }
        Some(colours)
    }

    /// What comes after a pixel map's row bytes and bounds: how it's packed, how many bits a pixel has, and how many parts.
    fn pixel_map(cur: &mut Cursor) -> Option<(u16, u16, u16)> {
        cur.skip(2)?;
        let pack_type = cur.u16()?;
        cur.skip(14)?;
        let pixel_size = cur.u16()?;
        let parts = cur.u16()?;
        cur.skip(14)?;
        Some((pack_type, pixel_size, parts))
    }

    /// A pattern made of pixels, which fills shapes. Nothing of it is drawn, but it has to be stepped over.
    fn pattern(&mut self, cur: &mut Cursor) -> Option<()> {
        let kind = cur.u16()?;
        cur.skip(8)?;
        match kind {
            2 => cur.skip(6),
            1 => {
                let row_bytes = (cur.u16()? & 0x7FFF) as usize;
                let bounds = cur.rect()?;
                Self::pixel_map(cur)?;
                Self::colour_table(cur)?;
                for _ in 0..bounds.height().max(0) {
                    self.step(1)?;
                    stored_row(cur, row_bytes, row_bytes, row_bytes >= 8)?;
                }
                Some(())
            }
            _ => None,
        }
    }

    /// A picture that QuickTime put in without packing it: a bitmap like any other, behind where it goes. What follows it is a
    /// stand-in too.
    fn uncompressed(&mut self, cur: &mut Cursor) -> Option<()> {
        let size = cur.u32()? as usize;
        let mut q = Cursor {
            data: cur.take(size)?,
            pos: 0,
        };
        let inside = |q: &mut Cursor| {
            q.skip(2 + 36)?;
            let matte = q.u32()? as usize;
            q.skip(8)?;
            q.skip(matte)?;
            q.u16()
        };
        let before = self.notes.bitmaps;
        match inside(&mut q) {
            Some(op @ (0x90 | 0x91 | 0x98 | 0x99 | 0x9A | 0x9B)) if !self.stand_in => {
                // Cut off inside, it's a damaged bitmap and the picture goes on after it.
                if self.bitmap(&mut q, op).is_none() {
                    self.notes.bad_bitmaps += 1;
                }
            }
            _ if !self.stand_in && !self.clip.is_empty() => self.unread(*b"raw "),
            _ => {}
        }
        self.stand_in |= self.notes.bitmaps > before;
        Some(())
    }

    fn bitmap(&mut self, cur: &mut Cursor, op: u16) -> Option<()> {
        let direct = matches!(op, 0x9A | 0x9B);
        if direct {
            cur.skip(4)?;
        }
        let first = cur.u16()?;
        let row_bytes = (first & 0x7FFF) as usize;
        let bounds = cur.rect()?;
        let (mut pack_type, mut pixel_size, mut parts) = (0, 1, 1);
        let mut colours = vec![[255u8; 3], [0u8; 3]];
        if direct || first & 0x8000 != 0 {
            (pack_type, pixel_size, parts) = Self::pixel_map(cur)?;
            if !direct {
                colours = Self::colour_table(cur)?;
            }
        }
        let (src, dst, mode) = (cur.rect()?, cur.rect()?, cur.u16()?);
        let mut clip = self.clip;
        if matches!(op, 0x91 | 0x99 | 0x9B) {
            let (around, plain) = cur.region()?;
            clip = clip.within(&self.here(around));
            self.notes.simplified |= !plain;
        }
        let (width, height) = (bounds.width().max(0) as usize, bounds.height().max(0));
        let pixels = match pixel_size {
            1 | 2 | 4 | 8 if !direct => Some(Pixels::Indexed {
                bits: pixel_size.into(),
                colours,
            }),
            16 => Some(Pixels::Words),
            32 => Some(match pack_type {
                1 => Pixels::Long,
                2 => Pixels::Triple,
                _ if row_bytes < 8 => Pixels::Long,
                _ => Pixels::Planes(if parts == 4 { 4 } else { 3 }),
            }),
            _ => None,
        };
        // How a row is stored: as it is, or packed behind its length.
        let packed = row_bytes >= 8 && !(direct && matches!(pack_type, 1 | 2));
        let stored = match &pixels {
            Some(Pixels::Triple) => width * 3,
            _ => row_bytes,
        };
        let want = match &pixels {
            Some(p @ (Pixels::Planes(_) | Pixels::Triple)) => p.row_bytes(width),
            _ => row_bytes,
        };
        let drawable =
            pixels.is_some() && width > 0 && !src.is_empty() && !dst.is_empty() && !self.stand_in;
        if drawable {
            let most = (src.width() as f64 / dst.width() as f64)
                .max(src.height() as f64 / dst.height() as f64);
            self.detail = self.detail.max(most);
        }
        let to = self.area(self.here(dst));
        let clip = self.area(clip);
        let ink = match (mode, &pixels) {
            (1, Some(Pixels::Indexed { bits: 1, .. })) => Ink::Or,
            (36, _) => Ink::Transparent,
            (0 | 1 | 64, _) => Ink::Copy,
            _ => {
                self.notes.simplified = true;
                Ink::Copy
            }
        };
        let part = (
            src.left as i64 - bounds.left as i64,
            src.width(),
            src.height(),
        );
        let by_words = matches!(pixels, Some(Pixels::Words));
        let mut drew = false;
        for line in 0..height {
            self.step(1)?;
            let bytes = stored_row(cur, row_bytes, stored, packed)?;
            let rel = bounds.top as i64 + line - src.top as i64;
            if !drawable || rel < 0 || rel >= src.height() || clip.is_empty() {
                continue;
            }
            self.step(width as u64)?;
            let (Some(canvas), Some(pixels)) = (self.canvas.as_mut(), &pixels) else {
                // Only looking: it would be drawn.
                drew = true;
                continue;
            };
            match (packed, by_words) {
                (true, true) => unpack_words(bytes, &mut self.row, want),
                (true, false) => unpack_bytes(bytes, &mut self.row, want),
                (false, _) => {
                    self.row.clear();
                    self.row.extend_from_slice(bytes);
                }
            }
            pixels.colours(&self.row, width, &mut self.colours);
            canvas.row(&self.colours, rel, part, to, clip, ink).ok()?;
            drew = true;
        }
        if !self.stand_in {
            match (drew, pixels.is_some() || clip.is_empty()) {
                (true, _) => self.notes.bitmaps += 1,
                (false, false) => self.notes.bad_bitmaps += 1,
                (false, true) => {}
            }
        }
        Some(())
    }

    /// A picture in another format, as QuickTime wrote it into the picture.
    fn embedded(&mut self, cur: &mut Cursor) -> Option<()> {
        let size = cur.u32()? as usize;
        let mut q = Cursor {
            data: cur.take(size)?,
            pos: 0,
        };
        q.skip(2)?;
        let mut matrix = [0i32; 9];
        for m in &mut matrix {
            *m = q.u32()? as i32;
        }
        let matte = q.u32()? as usize;
        q.skip(8 + 2)?;
        let src = q.rect()?;
        q.skip(4)?;
        let mask = q.u32()? as usize;
        q.skip(matte)?;
        q.skip(mask)?;
        // What the picture is: the length of this description, its format, and in it its size and how many bytes it has.
        let about = q.pos;
        let about_len = q.u32()? as usize;
        let codec: [u8; 4] = q.take(4)?.try_into().ok()?;
        let word = |at: usize| {
            q.data
                .get(about + at..about + at + 2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]))
        };
        let (width, height) = (word(32)?, word(34)?);
        let data_len = q
            .data
            .get(about + 44..about + 48)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))? as usize;
        q.pos = about.checked_add(about_len.max(86))?;
        let rest = q.data.get(q.pos..)?;
        let data = match data_len {
            0 => rest,
            n => rest.get(..n).unwrap_or(rest),
        };
        // Where it goes: moved and stretched. Turned or slanted it's drawn upright.
        let fixed = |v: i32| v as f64 / 65536.0;
        let (mut sx, mut sy) = (fixed(matrix[0]), fixed(matrix[4]));
        if matrix[1] != 0 || matrix[3] != 0 || sx <= 0.0 || sy <= 0.0 {
            self.notes.simplified |= matrix[1] != 0 || matrix[3] != 0;
            (sx, sy) = (sx.abs().max(1.0), sy.abs().max(1.0));
        }
        let (tx, ty) = (fixed(matrix[6]), fixed(matrix[7]));
        let src = match src.is_empty() {
            true => Rect {
                top: 0,
                left: 0,
                bottom: height.into(),
                right: width.into(),
            },
            false => src,
        };
        let at = |v: i32, by: f64, moved: f64| {
            (v as f64 * by + moved).round().clamp(-65536.0, 65536.0) as i32
        };
        let dst = self.here(Rect {
            top: at(src.top, sy, ty),
            left: at(src.left, sx, tx),
            bottom: at(src.bottom, sy, ty),
            right: at(src.right, sx, tx),
        });
        if dst.is_empty() || width == 0 || height == 0 {
            return Some(());
        }
        self.detail = self
            .detail
            .max((width as f64 / dst.width() as f64).max(height as f64 / dst.height() as f64));
        let (to, clip) = (self.area(dst), self.area(self.clip));
        self.stand_in = false;
        if clip.is_empty() {
            return Some(());
        }
        if self.canvas.is_none() {
            self.hopeful = true;
            return Some(());
        }
        // QuickTime's own "no packing at all" needs no decoder: its pixels are there as they are.
        let depth = word(82).unwrap_or(0);
        let plain = (codec == *b"raw ")
            .then(|| unpacked(depth, width, height, data))
            .flatten();
        let decoded = plain.or_else(|| {
            (self.decode)(&Embedded {
                codec,
                data,
                width,
                height,
            })
        });
        let good = decoded.filter(|d| {
            d.width > 0
                && d.height > 0
                && d.rgba.len() as u64 == d.width as u64 * d.height as u64 * 4
        });
        let (Some(picture), Some(canvas)) = (good, self.canvas.as_mut()) else {
            self.unread(codec);
            return Some(());
        };
        let (w, h) = (picture.width as usize, picture.height as i64);
        for (line, row) in picture.rgba.chunks_exact(w * 4).enumerate() {
            canvas.spend(w as u64).ok()?;
            self.colours.clear();
            self.colours
                .extend(row.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
            canvas
                .row(
                    &self.colours,
                    line as i64,
                    (0, w as i64, h),
                    to,
                    clip,
                    Ink::Copy,
                )
                .ok()?;
        }
        self.notes.embedded += 1;
        self.stand_in = true;
        Some(())
    }
}

/// A picture that QuickTime stored without packing it: 16, 24 or 32 bits a pixel, row after row. `None` for fewer bits, which
/// need a colour table, and when there are fewer bytes than the picture needs.
fn unpacked(depth: u16, width: u16, height: u16, data: &[u8]) -> Option<Decoded> {
    let each = match depth {
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let (w, h) = (width as usize, height as usize);
    let pixels = data.get(..w * h * each)?;
    let five = |v: u16| ((v << 3) | (v >> 2)) as u8;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in pixels.chunks_exact(each) {
        let rgb = match each {
            2 => {
                let v = u16::from_be_bytes([p[0], p[1]]);
                [five((v >> 10) & 31), five((v >> 5) & 31), five(v & 31)]
            }
            3 => [p[0], p[1], p[2]],
            _ => [p[1], p[2], p[3]],
        };
        rgba.extend([rgb[0], rgb[1], rgb[2], 255]);
    }
    Some(Decoded {
        width: width.into(),
        height: height.into(),
        rgba,
    })
}

/// One row of a bitmap as it's stored: `stored` bytes as they are, or packed behind a length that's one byte, or two for rows of
/// more than 250 bytes.
fn stored_row<'a>(
    cur: &mut Cursor<'a>,
    row_bytes: usize,
    stored: usize,
    packed: bool,
) -> Option<&'a [u8]> {
    if !packed {
        return cur.take(stored);
    }
    let count = match row_bytes > 250 {
        true => cur.u16()? as usize,
        false => cur.u8()? as usize,
    };
    cur.take(count)
}

/// How many bytes follow a command that's stepped over whole. `None` for a number that no picture may have.
fn plain(op: u16) -> Option<usize> {
    Some(match op {
        0x00
        | 0x17..=0x19
        | 0x1C
        | 0x1E
        | 0x38..=0x3F
        | 0x48..=0x4F
        | 0x58..=0x5F
        | 0x78..=0x7F
        | 0x88..=0x8F
        | 0xB0..=0xCF
        | 0x8000..=0x80FF => 0,
        0x04 => 1,
        0x03 | 0x05 | 0x08 | 0x0D | 0x15 | 0x16 | 0x23 | 0xA0 | 0x0100..=0x01FF | 0x02FF => 2,
        0x06 | 0x07 | 0x0B | 0x0E | 0x0F | 0x21 | 0x68..=0x6F | 0x0200..=0x02FE => 4,
        0x1A | 0x1B | 0x1D | 0x1F | 0x22 => 6,
        0x02 | 0x09 | 0x0A | 0x10 | 0x20 | 0x30..=0x37 | 0x40..=0x47 | 0x50..=0x57 => 8,
        0x60..=0x67 => 12,
        0x0C00 => 24,
        0x7F00..=0x7FFF => 254,
        0x0300..=0x0BFF | 0x0C01..=0x7EFF => (op >> 8) as usize * 2,
        _ => return None,
    })
}
