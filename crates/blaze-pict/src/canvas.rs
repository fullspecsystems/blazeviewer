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
    /// far as `clip` lets it. A source that's larger than where it goes loses rows and pixels, and a smaller one repeats them.
    pub fn row(
        &mut self,
        row: &[[u8; 3]],
        rel: i64,
        part: (i64, i64, i64),
        to: Area,
        clip: Area,
        ink: Ink,
    ) -> Result<(), Spent> {
        let (skip, src_w, src_h) = part;
        let (dst_w, dst_h) = (to.x1 - to.x0, to.y1 - to.y0);
        if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 || rel < 0 || rel >= src_h {
            return Ok(());
        }
        let clip = clip.within(&self.all()).within(&to);
        if clip.is_empty() {
            return Ok(());
        }
        let y_from = (to.y0 + rel * dst_h / src_h).max(clip.y0);
        let y_to = (to.y0 + (rel + 1) * dst_h / src_h).min(clip.y1);
        if y_to <= y_from {
            return Ok(());
        }
        self.spend((y_to - y_from) as u64 * (clip.x1 - clip.x0) as u64)?;
        for y in y_from..y_to {
            let line = y as usize * self.width as usize * 4;
            for x in clip.x0..clip.x1 {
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
