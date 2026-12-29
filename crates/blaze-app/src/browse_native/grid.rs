//! The pictures of Browse's grid (task #260): an image list of square cells that the list control draws in its icon view.
//!
//! A file's cell is its small picture from the core, scaled into the cell and centred. Until that has come, and for a
//! folder, it's the system's large icon for the kind, which is read by the extension, never from the file. Cells are
//! made for the rows in sight only, and the list starts over once it holds as many as [`BUDGET`] allows (at least
//! [`FEWEST`], at most [`MOST`]), which keeps it to a few tens of megabytes at any size of folder or of cell.
//!
//! The list's rows use the same cells when they're larger than the system's small icons; a kind's icon fills its cell
//! there, as in Explorer's details, where in the grid it's smaller than a picture.

use std::collections::HashMap;

use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::Controls::{
    IImageList, ImageList_Add, ImageList_Create, ImageList_Destroy, ImageList_SetImageCount,
    HIMAGELIST, ILC_COLOR32, ILD_TRANSPARENT,
};
use windows::Win32::UI::Shell::{SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL};

/// How many cells the list holds before it starts over, at most and at least.
const MOST: usize = 240;
const FEWEST: usize = 24;
/// How much memory its cells take before it starts over, in bytes.
const BUDGET: usize = 64 << 20;

pub(super) struct Cells {
    list: HIMAGELIST,
    edge: i32,
    /// A kind's icon fills the cell, in the list's rows.
    whole: bool,
    most: usize,
    tiles: HashMap<u64, i32>,
    kinds: HashMap<String, i32>,
    count: usize,
}

impl Cells {
    pub fn new(edge: i32, whole: bool) -> Self {
        // It grows by a few cells at a time, so that what it holds stays within the budget: an image list's memory
        // grows by whole steps of so many cells.
        let most = most(edge);
        let step = (most / 8).clamp(4, 32) as i32;
        // SAFETY: an image list of 32-bit cells; it's destroyed in Drop.
        let list = unsafe { ImageList_Create(edge, edge, ILC_COLOR32, step, step) };
        Cells {
            list,
            edge,
            whole,
            most,
            tiles: HashMap::new(),
            kinds: HashMap::new(),
            count: 0,
        }
    }

    pub fn handle(&self) -> HIMAGELIST {
        self.list
    }

    pub fn edge(&self) -> i32 {
        self.edge
    }

    /// Whether it's full, and was emptied: every cell handed out before is gone.
    pub fn make_room(&mut self) -> bool {
        if self.count < self.most {
            return false;
        }
        // SAFETY: our own image list.
        unsafe {
            let _ = ImageList_SetImageCount(self.list, 0);
        }
        self.tiles.clear();
        self.kinds.clear();
        self.count = 0;
        true
    }

    /// The cell for a small picture, made once for each.
    pub fn tile(&mut self, key: u64, width: u32, height: u32, rgba: &[u8]) -> i32 {
        if let Some(&i) = self.tiles.get(&key) {
            return i;
        }
        let edge = self.edge;
        let i = self.add(|pixels| scale_into(pixels, edge, width, height, rgba));
        self.tiles.insert(key, i);
        i
    }

    /// The cell with the system's large icon for a kind of file, from the system's image list at `icon`.
    pub fn kind(&mut self, key: &str, icon: i32) -> i32 {
        if let Some(&i) = self.kinds.get(key) {
            return i;
        }
        let edge = self.edge;
        let side = if self.whole { edge } else { edge * 3 / 5 };
        // The system's icons nearest above that size, so that they're made smaller, never larger.
        let which = match side {
            ..=32 => SHIL_LARGE,
            33..=48 => SHIL_EXTRALARGE,
            _ => SHIL_JUMBO,
        };
        let i = self.add_drawn(|dc| {
            // SAFETY: the system's image list, and an icon from it that's given back at once.
            unsafe {
                let Ok(icons) = SHGetImageList::<IImageList>(which as i32) else {
                    return;
                };
                let Ok(hicon) = icons.GetIcon(icon, ILD_TRANSPARENT.0) else {
                    return;
                };
                let at = (edge - side) / 2;
                let _ = DrawIconEx(dc, at, at, hicon, side, side, 0, None, DI_NORMAL);
                let _ = DestroyIcon(hicon);
            }
        });
        self.kinds.insert(key.to_string(), i);
        i
    }

    /// A new cell from pixels written straight into it, BGRA, premultiplied, rows from the top.
    fn add(&mut self, fill: impl FnOnce(&mut [u8])) -> i32 {
        self.with_bitmap(|bits, _| fill(bits))
    }

    /// A new cell from what's drawn into it with GDI.
    fn add_drawn(&mut self, draw: impl FnOnce(windows::Win32::Graphics::Gdi::HDC)) -> i32 {
        self.with_bitmap(|_, bitmap| {
            // SAFETY: a memory DC for our own bitmap, put back as it was.
            unsafe {
                let dc = CreateCompatibleDC(None);
                let old = SelectObject(dc, HGDIOBJ(bitmap.0));
                draw(dc);
                SelectObject(dc, old);
                let _ = DeleteDC(dc);
            }
        })
    }

    fn with_bitmap(&mut self, fill: impl FnOnce(&mut [u8], HBITMAP)) -> i32 {
        let edge = self.edge;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: edge,
                biHeight: -edge, // from the top
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: a DIB section of the size described, whose pixels are ours until it's deleted; the image list copies it.
        unsafe {
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return -1;
            };
            let pixels =
                std::slice::from_raw_parts_mut(bits as *mut u8, (edge * edge * 4) as usize);
            pixels.fill(0);
            fill(pixels, bitmap);
            let i = ImageList_Add(self.list, bitmap, None);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            if i >= 0 {
                self.count += 1;
            }
            i
        }
    }
}

impl Drop for Cells {
    fn drop(&mut self) {
        // SAFETY: our own image list, which the list control doesn't own (LVS_SHAREIMAGELISTS).
        unsafe {
            let _ = ImageList_Destroy(Some(self.list));
        }
    }
}

/// How many cells of `edge` pixels fit the budget.
fn most(edge: i32) -> usize {
    let cell = (edge.max(1) as usize).pow(2) * 4;
    (BUDGET / cell).clamp(FEWEST, MOST)
}

/// A picture of `width` by `height` (RGBA) into a square cell of `edge` (BGRA, premultiplied), whole and centred, with a
/// box filter where it's made smaller.
pub(super) fn scale_into(cell: &mut [u8], edge: i32, width: u32, height: u32, rgba: &[u8]) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return;
    }
    let edge_f = edge as f32;
    let scale = (edge_f / w.max(h) as f32).min(1.0);
    let (dw, dh) = (
        ((w as f32 * scale).round() as usize).max(1),
        ((h as f32 * scale).round() as usize).max(1),
    );
    let (ox, oy) = ((edge as usize - dw) / 2, (edge as usize - dh) / 2);
    for y in 0..dh {
        let sy0 = y * h / dh;
        let sy1 = ((y + 1) * h / dh).max(sy0 + 1).min(h);
        for x in 0..dw {
            let sx0 = x * w / dw;
            let sx1 = ((x + 1) * w / dw).max(sx0 + 1).min(w);
            let mut sum = [0u32; 4];
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let p = (sy * w + sx) * 4;
                    let a = u32::from(rgba[p + 3]);
                    sum[0] += u32::from(rgba[p]) * a / 255;
                    sum[1] += u32::from(rgba[p + 1]) * a / 255;
                    sum[2] += u32::from(rgba[p + 2]) * a / 255;
                    sum[3] += a;
                }
            }
            let n = ((sy1 - sy0) * (sx1 - sx0)) as u32;
            let q = ((oy + y) * edge as usize + ox + x) * 4;
            cell[q] = (sum[2] / n) as u8;
            cell[q + 1] = (sum[1] / n) as u8;
            cell[q + 2] = (sum[0] / n) as u8;
            cell[q + 3] = (sum[3] / n) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_picture_is_centred_and_whole() {
        // 4 by 2, red, into a cell of 4: two empty rows above and below... one each.
        let rgba = [255u8, 0, 0, 255].repeat(8);
        let mut cell = vec![0u8; 4 * 4 * 4];
        scale_into(&mut cell, 4, 4, 2, &rgba);
        let row = |y: usize| &cell[y * 16..y * 16 + 16];
        assert!(row(0).iter().all(|&b| b == 0), "above it is empty");
        assert_eq!(&row(1)[..4], &[0, 0, 255, 255], "BGRA");
        assert!(row(3).iter().all(|&b| b == 0), "and below");
    }

    #[test]
    fn large_cells_are_fewer() {
        assert_eq!(most(28), MOST, "small ones as many as ever");
        assert_eq!(most(1024), FEWEST, "the largest at 400% within the floor");
        assert!(
            most(448) * 448 * 448 * 4 <= BUDGET,
            "256 points at 175% within the budget"
        );
        assert!(most(300) < MOST && most(300) > FEWEST);
    }

    #[test]
    fn a_larger_picture_is_averaged() {
        // 2 by 2 into 1: black and white make grey.
        let rgba = [
            0u8, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255,
        ];
        let mut cell = vec![0u8; 4];
        scale_into(&mut cell, 1, 2, 2, &rgba);
        assert_eq!(cell, [127, 127, 127, 255]);
    }
}
