//! The picture that's drawn into, and the one way anything gets there: a row of a source picture, stretched or shrunk into the
//! rectangle it's meant for.

/// A rectangle in a picture's own coordinates, as QuickDraw writes it: top, left, bottom, right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Rect {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

impl Rect {
    pub fn width(&self) -> i64 {
        self.right as i64 - self.left as i64
    }
    pub fn height(&self) -> i64 {
        self.bottom as i64 - self.top as i64
    }
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
    pub fn shifted(&self, dh: i32, dv: i32) -> Rect {
        Rect {
            top: self.top.saturating_sub(dv),
            left: self.left.saturating_sub(dh),
            bottom: self.bottom.saturating_sub(dv),
            right: self.right.saturating_sub(dh),
        }
    }
    pub fn within(&self, other: &Rect) -> Rect {
        Rect {
            top: self.top.max(other.top),
            left: self.left.max(other.left),
            bottom: self.bottom.min(other.bottom),
            right: self.right.min(other.right),
        }
    }
}

/// A rectangle of the canvas, in its pixels: from (x0, y0) up to, not including, (x1, y1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl Area {
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn within(&self, other: &Area) -> Area {
        Area {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }
}

/// How a picture's own pixels are laid onto the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ink {
    /// Every pixel as it is.
    Copy,
    /// Only the dark pixels of a black and white bitmap: the white ones leave what's there.
    Or,
    /// Every pixel but the white ones.
    Transparent,
}

pub(crate) struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Pixels left to unpack or draw before the file has asked for too much.
    pub work: u64,
}

/// The work allowed for one file is used up.
#[derive(Debug)]
pub(crate) struct Spent;

impl Canvas {
    pub fn new(width: u32, height: u32, work: u64) -> Canvas {
        Canvas {
            width,
            height,
            rgba: vec![255; width as usize * height as usize * 4],
            work,
        }
    }

    pub fn all(&self) -> Area {
        Area {
            x0: 0,
            y0: 0,
            x1: self.width as i64,
            y1: self.height as i64,
        }
    }

    pub fn spend(&mut self, pixels: u64) -> Result<(), Spent> {
        self.work = self.work.checked_sub(pixels).ok_or(Spent)?;
        Ok(())
    }

    /// Draws one row of a source picture. `row` are its pixels from the source's left edge, `rel` which row of the part to draw
    /// it is (0 is the first), and `part` that part: how far from the row's start it begins, and its size. It goes into `to`, as
    /// far as `masks` let it. A source that's larger than where it goes loses rows and pixels, and a smaller one repeats them.
    pub fn row(
        &mut self,
        row: &[[u8; 3]],
        rel: i64,
        part: (i64, i64, i64),
        to: Area,
        ink: Ink,
        masks: &Masks,
    ) -> Result<(), Spent> {
        let (skip, src_w, src_h) = part;
        let (dst_w, dst_h) = (to.x1 - to.x0, to.y1 - to.y0);
        if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 || rel < 0 || rel >= src_h {
            return Ok(());
        }
        let clip = masks.clip.within(&self.all()).within(&to);
        if clip.is_empty() {
            return Ok(());
        }
        let y_from = (to.y0 + rel * dst_h / src_h).max(clip.y0);
        let y_to = (to.y0 + (rel + 1) * dst_h / src_h).min(clip.y1);
        if y_to <= y_from {
            return Ok(());
        }
        self.spend((y_to - y_from) as u64 * (clip.x1 - clip.x0) as u64)?;
        let (mut runs, mut cut) = (Vec::new(), Vec::new());
        for y in y_from..y_to {
            self.runs(y, (clip.x0, clip.x1), masks, &mut runs, &mut cut)?;
            let line = y as usize * self.width as usize * 4;
            for x in runs.iter().flat_map(|&(from, to)| from..to) {
                let from = skip + (x - to.x0) * src_w / dst_w;
                let Some(&[r, g, b]) = usize::try_from(from).ok().and_then(|i| row.get(i)) else {
                    continue;
                };
                let skip_it = match ink {
                    Ink::Copy => false,
                    Ink::Or => r as u32 + g as u32 + b as u32 > 384,
                    Ink::Transparent => [r, g, b] == [255, 255, 255],
                };
                if !skip_it {
                    let at = line + x as usize * 4;
                    self.rgba[at..at + 3].copy_from_slice(&[r, g, b]);
                }
            }
        }
        Ok(())
    }
}

/// How a run of text's letters are laid on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lettering {
    /// In this colour, as much as each pixel is covered.
    Colour([u8; 3]),
    /// Turning over what's under the letters.
    Invert,
}

impl Canvas {
    /// What of a row of the canvas the masks' shapes leave, between two columns: all of it when there are none.
    fn runs(
        &mut self,
        y: i64,
        between: (i64, i64),
        masks: &Masks,
        runs: &mut Vec<(i64, i64)>,
        cut: &mut Vec<(i64, i64)>,
    ) -> Result<(), Spent> {
        runs.clear();
        runs.push(between);
        for shape in masks.shapes.iter().flatten() {
            let row_of_picture =
                ((y as f64 + 0.5) / masks.at.scale).floor() as i64 + i64::from(masks.at.top);
            let spans = shape.spans(row_of_picture.clamp(i32::MIN.into(), i32::MAX.into()) as i32);
            self.spend(spans.len() as u64 * runs.len() as u64)?;
            cut.clear();
            for span in spans.chunks_exact(2) {
                let (a, b) = (masks.at.col(span[0]), masks.at.col(span[1]));
                cut.extend(
                    runs.iter()
                        .map(|&(c, d)| (a.max(c), b.min(d)))
                        .filter(|(e, f)| f > e),
                );
            }
            std::mem::swap(runs, cut);
        }
        Ok(())
    }

    /// Lays a run of text on: `cover` says how much of each pixel its letters take, in a box of `size` with its corner at
    /// `corner` on the canvas.
    pub fn letters(
        &mut self,
        corner: (i64, i64),
        size: (u32, u32),
        cover: &[u8],
        lettering: Lettering,
        masks: &Masks,
    ) -> Result<(), Spent> {
        let (width, height) = (i64::from(size.0), i64::from(size.1));
        let clip = masks.clip.within(&self.all()).within(&Area {
            x0: corner.0,
            y0: corner.1,
            x1: corner.0.saturating_add(width),
            y1: corner.1.saturating_add(height),
        });
        if clip.is_empty() {
            return Ok(());
        }
        self.spend((clip.y1 - clip.y0) as u64 * (clip.x1 - clip.x0) as u64)?;
        let (mut runs, mut cut) = (Vec::new(), Vec::new());
        for y in clip.y0..clip.y1 {
            self.runs(y, (clip.x0, clip.x1), masks, &mut runs, &mut cut)?;
            let line = y as usize * self.width as usize * 4;
            let row = ((y - corner.1) * width) as usize;
            for x in runs.iter().flat_map(|&(from, to)| from..to) {
                let Some(&covered) = cover.get(row + (x - corner.0) as usize) else {
                    continue;
                };
                let at = line + x as usize * 4;
                let under = &mut self.rgba[at..at + 3];
                match lettering {
                    Lettering::Colour(colour) => {
                        let part = u32::from(covered);
                        for (v, c) in under.iter_mut().zip(colour) {
                            *v = ((u32::from(c) * part + u32::from(*v) * (255 - part) + 127) / 255)
                                as u8;
                        }
                    }
                    Lettering::Invert if covered >= 128 => {
                        under.iter_mut().for_each(|v| *v = 255 - *v)
                    }
                    Lettering::Invert => {}
                }
            }
        }
        Ok(())
    }
}

/// What a bitmap is cut to: a rectangle of the canvas, and the shapes of the clip and of the bitmap itself, which are in the
/// frame's coordinates.
pub(crate) struct Masks<'a> {
    pub clip: Area,
    pub at: At,
    pub shapes: [Option<&'a crate::region::Region>; 2],
}

/// Where the picture's own coordinates are on the canvas.
#[derive(Debug, Clone, Copy)]
pub(crate) struct At {
    /// The frame's corner.
    pub left: i32,
    pub top: i32,
    /// Pixels of the canvas for each point of the picture.
    pub scale: f64,
}

impl At {
    pub fn col(&self, x: i32) -> i64 {
        ((f64::from(x) - f64::from(self.left)) * self.scale).round() as i64
    }
    pub fn row(&self, y: i32) -> i64 {
        ((f64::from(y) - f64::from(self.top)) * self.scale).round() as i64
    }
}

/// What a shape is filled with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pattern {
    /// Eight rows of eight bits: a set bit is the colour in front, a clear one the colour behind.
    Bits([u8; 8]),
    /// One colour.
    Colour([u8; 3]),
    /// A small picture, repeated.
    Tile {
        width: usize,
        height: usize,
        pixels: Vec<[u8; 3]>,
    },
}

impl Pattern {
    pub const BLACK: Pattern = Pattern::Bits([0xFF; 8]);
    pub const WHITE: Pattern = Pattern::Bits([0; 8]);
}

/// How a shape's pixels are laid on what's there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Paint<'a> {
    pub pattern: &'a Pattern,
    /// QuickDraw's number for the way of drawing: 8 copies the pattern, 9 lays only its set bits, 10 turns over what's under
    /// them, and so on.
    pub mode: u16,
    pub front: [u8; 3],
    pub back: [u8; 3],
    /// How much of the new colour a blend takes.
    pub weight: [u8; 3],
    pub highlight: [u8; 3],
    /// Turn over what's there, whatever the pattern.
    pub invert: bool,
}

/// The ways of drawing that [`Paint`] knows. Another one is drawn as a copy.
///
/// 23 is in no book. Drawing programs set it for what only a PostScript printer should draw, such as the outline that cuts a
/// gradient to a star: QuickDraw draws nothing with it.
pub(crate) fn knows_mode(mode: u16) -> bool {
    matches!(mode, 0..=15 | 23 | 32..=39 | 50)
}

impl Paint<'_> {
    /// What a pixel of the picture becomes, from what it is. `x` and `y` are counted from the frame's corner.
    fn over(&self, x: i64, y: i64, under: [u8; 3]) -> [u8; 3] {
        if self.invert {
            return under.map(|v| 255 - v);
        }
        const WHITE: [u8; 3] = [255; 3];
        // A pattern of bits says front or back. A pattern of colours says the colour, and counts as set where it isn't white.
        let (colour, mut set) = match self.pattern {
            Pattern::Bits(rows) => {
                let set = rows[y.rem_euclid(8) as usize] >> (7 - x.rem_euclid(8)) & 1 == 1;
                (None, set)
            }
            Pattern::Colour(colour) => (Some(*colour), *colour != WHITE),
            Pattern::Tile {
                width,
                height,
                pixels,
            } => {
                let at = y.rem_euclid(*height as i64) as usize * width
                    + x.rem_euclid(*width as i64) as usize;
                let colour = pixels.get(at).copied().unwrap_or(WHITE);
                (Some(colour), colour != WHITE)
            }
        };
        // 12 to 15 are 8 to 11 with the pattern's bits turned over.
        if matches!(self.mode, 4..=7 | 12..=15) && colour.is_none() {
            set = !set;
        }
        let new = colour.unwrap_or(if set { self.front } else { self.back });
        let each = |f: fn(u8, u8) -> u8| {
            [
                f(under[0], new[0]),
                f(under[1], new[1]),
                f(under[2], new[2]),
            ]
        };
        match self.mode {
            0..=15 => match (self.mode % 4, set) {
                (0, _) => new,
                (1, true) => colour.unwrap_or(self.front),
                (2, true) => under.map(|v| 255 - v),
                (3, true) => self.back,
                _ => under,
            },
            32 => {
                let mix = |i: usize| {
                    let w = u32::from(self.weight[i]);
                    ((u32::from(new[i]) * w + u32::from(under[i]) * (255 - w) + 127) / 255) as u8
                };
                [mix(0), mix(1), mix(2)]
            }
            33 | 34 => each(|a, b| a.saturating_add(b)),
            35 | 38 => each(|a, b| a.saturating_sub(b)),
            36 if new == self.back => under,
            37 => each(|a, b| a.max(b)),
            39 => each(|a, b| a.min(b)),
            23 => under,
            50 if !set => under,
            50 if under == self.back => self.highlight,
            50 if under == self.highlight => self.back,
            50 => under,
            _ => new,
        }
    }
}

impl Canvas {
    /// Paints a span of the picture: row `y`, from column `x0` up to `x1`, in the picture's own coordinates.
    pub fn paint(&mut self, y: i32, x0: i32, x1: i32, at: &At, paint: &Paint) -> Result<(), Spent> {
        let (rows_from, rows_to) = (
            at.row(y).max(0),
            at.row(y.saturating_add(1)).min(self.height as i64),
        );
        if rows_to <= rows_from || x1 <= x0 {
            return Ok(());
        }
        // Only the columns that are on the canvas: a span may be as long as a file likes.
        let back = |column: i64| (column as f64 / at.scale).floor() as i64 + i64::from(at.left);
        let first = i64::from(x0).max(back(0) - 1);
        let last = i64::from(x1).min(back(self.width as i64) + 2);
        let mut spent = 0u64;
        for x in first..last {
            let x = x as i32;
            let (from, to) = (
                at.col(x).max(0),
                at.col(x.saturating_add(1)).min(self.width as i64),
            );
            if to <= from {
                continue;
            }
            let (px, py) = (
                i64::from(x) - i64::from(at.left),
                i64::from(y) - i64::from(at.top),
            );
            // Every pixel of the canvas that this one of the picture covers starts from what's under its first.
            for row in rows_from..rows_to {
                let line = row as usize * self.width as usize * 4;
                for column in from..to {
                    let i = line + column as usize * 4;
                    let under = [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]];
                    self.rgba[i..i + 3].copy_from_slice(&paint.over(px, py, under));
                }
            }
            spent += ((rows_to - rows_from) * (to - from)) as u64 + 1;
        }
        self.spend(spent.max(1))
    }
}
