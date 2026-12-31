//! An icon beside words, at the height of their capitals.
//!
//! `DT_VCENTER` centres the whole line, with its room for accents above and for a g below. The room above is the larger one, so the capitals stand a little
//! lower than the middle, and an icon in the middle of the box a little higher than the words: nothing at 100 %, two pixels at 200 % (JD saw it, Armin
//! measured it, 2026-12-31). So the icon goes where the capitals are.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetGlyphOutlineW, GetTextMetricsW, SelectObject, FIXED, GDI_ERROR, GGO_METRICS, GLYPHMETRICS,
    HDC, HGDIOBJ, MAT2, TEXTMETRICW,
};

/// A line of a font, in pixels: how tall it is, how far its letters stand below its top, and how tall a capital is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    height: i32,
    ascent: i32,
    capital: i32,
}

impl Line {
    /// SAFETY: `hdc` is a device context somebody may draw into, and `font` a font that's still there.
    pub(super) unsafe fn of(hdc: HDC, font: isize) -> Line {
        let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut tm);
        let one = FIXED { fract: 0, value: 1 };
        let as_it_is = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };
        let mut h = GLYPHMETRICS::default();
        let size = GetGlyphOutlineW(hdc, u32::from('H'), GGO_METRICS, &mut h, 0, None, &as_it_is);
        SelectObject(hdc, old);
        // A font of pixels has no outlines. Then the icon stays in the middle.
        let capital = match size == GDI_ERROR as u32 || h.gmBlackBoxY == 0 {
            true => 2 * tm.tmAscent - tm.tmHeight,
            false => h.gmBlackBoxY as i32,
        };
        Line {
            height: tm.tmHeight,
            ascent: tm.tmAscent,
            capital,
        }
    }

    /// `r`, moved so that an icon `side` pixels tall in its middle has the capitals' middle, when `DT_VCENTER` draws the words in `r`. Half a pixel is rounded to
    /// where it was.
    pub(super) fn beside(self, r: RECT, side: i32) -> RECT {
        let room = r.bottom - r.top;
        let usual = (room - side) / 2;
        let words = (room - self.height) / 2;
        let twice = 2 * (words + self.ascent) - self.capital - side;
        let (above, below) = (twice.div_euclid(2), (twice + 1).div_euclid(2));
        let nearer = match (above - usual).abs() <= (below - usual).abs() {
            true => above,
            false => below,
        };
        RECT {
            top: r.top + nearer - usual,
            bottom: r.bottom + nearer - usual,
            ..r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::*;

    fn a_box(top: i32, height: i32) -> RECT {
        RECT {
            left: 3,
            top,
            right: 40,
            bottom: top + height,
        }
    }

    #[test]
    fn an_icon_goes_where_the_capitals_are() {
        // A line of 32 with its letters 25 below the top and capitals of 18: their middle is 16 below, just the line's.
        let even = Line {
            height: 32,
            ascent: 25,
            capital: 18,
        };
        assert_eq!(even.beside(a_box(10, 60), 28), a_box(10, 60));
        // Letters that stand two pixels lower take the icon along.
        let low = Line { ascent: 27, ..even };
        assert_eq!(low.beside(a_box(10, 60), 28), a_box(12, 60));
        // Half a pixel changes nothing, in either direction.
        for capital in [17, 19] {
            let half = Line { capital, ..even };
            assert_eq!(half.beside(a_box(10, 60), 28), a_box(10, 60), "{capital}");
        }
    }

    /// Drawn as the pane draws, at every scale people use: the middle of an H and that of the icon are at most half a pixel apart.
    #[test]
    fn at_every_scale_the_capitals_are_beside_the_icon() {
        for percent in [100, 125, 150, 175, 200, 225, 250, 300, 350] {
            let (side_of_box, icon) = (30 * percent / 100, 14 * percent / 100);
            // SAFETY: a bitmap, a font and a device context of our own, given back below.
            unsafe {
                let font = CreateFontW(
                    -12 * percent / 100,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    w!("Segoe UI"),
                );
                let dc = CreateCompatibleDC(None);
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: side_of_box,
                        biHeight: -side_of_box,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap =
                    CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
                let was = SelectObject(dc, HGDIOBJ(bitmap.0));
                let was_font = SelectObject(dc, HGDIOBJ(font.0));
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, windows::Win32::Foundation::COLORREF(0xFFFFFF));
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: side_of_box,
                    bottom: side_of_box,
                };
                let place = r;
                let mut h = [u16::from(b'H')];
                DrawTextW(
                    dc,
                    &mut h,
                    &mut r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                let _ = GdiFlush();
                let n = side_of_box as usize;
                let pixels = std::slice::from_raw_parts(bits as *const u32, n * n);
                let inked = |y: &usize| pixels[y * n..(y + 1) * n].iter().any(|p| p & 0xFF > 0x80);
                let (first, last) = (
                    (0..n).find(inked).unwrap() as f64,
                    (0..n).rev().find(inked).unwrap() as f64 + 1.0,
                );
                let at = Line::of(dc, font.0 as isize).beside(place, icon);
                let top = f64::from(at.top + ((at.bottom - at.top) - icon) / 2);
                let apart = (first + last) / 2.0 - (top + f64::from(icon) / 2.0);
                SelectObject(dc, was_font);
                SelectObject(dc, was);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(dc);
                assert!(apart.abs() <= 0.5, "{percent} %: {apart} pixels apart");
            }
        }
    }
}
