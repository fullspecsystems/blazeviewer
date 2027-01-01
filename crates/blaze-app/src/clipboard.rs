//! Copy the current photo to the OS clipboard (tasks.json #27).
//!
//! The photo's pixels always go on the clipboard. The original file goes along only when the
//! person chose that (`CopyPhoto::WithFile`, task #107), because it carries the photo's location
//! and camera details. Then a paste does the right thing wherever it lands:
//! - **CF_DIBV5** — the (rotation-baked) pixels, for pasting into image editors,
//!   documents, and chat. (Windows synthesizes CF_DIB / CF_BITMAP from it for older
//!   consumers.)
//! - **CF_HDROP** — a file-drop *reference* to the original file, for pasting into
//!   Explorer / another folder or attaching in email — preserving the original bytes
//!   (EXIF / ICC / quality), and instant (no decode).
//!
//! The pure pixel transforms — [`to_clipboard_rgba8`] (format convert) and
//! [`rotate_rgba8`] (bake the in-RAM rotation) — are unit-tested here; the Win32
//! clipboard write is the platform shell.
//!
//! Note: a *pending* in-RAM rotation (rotated with `r`, not yet saved to the file via
//! Save Rotation) shows in the bitmap but not in the file the CF_HDROP points at —
//! save first if you need them to match (expected; rotation is RAM-only until saved).
//!
//! Privacy (tasks.json #2): the clipboard is an explicit, user-initiated command —
//! not a passive viewing trace — so it's outside the no-trace guarantee.

// The pure pixel transforms migrated to blaze-app-core::engine (NS0 5.5 / Phase B) with the
// `copy_image` orchestration method; the shell keeps only the Win32/arboard writes here.

/// The Windows pasteboard carries both the pixels and an optional source file.
#[cfg(windows)]
pub use win::set as set_image;

/// arboard takes untagged pixels. The capture worker converts them to sRGB.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn set_image(
    width: u32,
    height: u32,
    rgba: &[u8],
    _path: Option<&std::path::Path>,
    icc: Option<&[u8]>,
    _gif: Option<&[u8]>,
) -> Result<(), String> {
    debug_assert!(icc.is_none());
    let image = arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: std::borrow::Cow::Borrowed(rgba),
    };
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_image(image))
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::w;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, POINT};
    use windows::Win32::Graphics::Gdi::{BITMAPV5HEADER, BI_RGB};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::{CF_DIBV5, CF_HDROP};
    use windows::Win32::UI::Shell::DROPFILES;

    /// `'sRGB'` little-endian — `LCS_sRGB` for `BITMAPV5HEADER::bV5CSType`.
    const LCS_SRGB: u32 = 0x7352_4742;

    /// `gif` is the whole animation the picture is a frame of (task #282), under the registered
    /// format "GIF". Word pastes it whole; an app that doesn't know it takes the picture as before.
    /// Tried in Word and Edge: Chromium reads no "GIF" and keeps pasting the picture. Teams and
    /// the new Outlook, which are built on it, haven't been tried.
    pub fn set(
        width: u32,
        height: u32,
        rgba: &[u8],
        path: Option<&Path>,
        icc: Option<&[u8]>,
        gif: Option<&[u8]>,
    ) -> Result<(), String> {
        let dib = dibv5_blob(width, height, rgba, icc);
        // Archive entries have no file on disk, so there's no CF_HDROP to offer.
        let hdrop = path.map(hdrop_blob);
        // SAFETY: standard clipboard sequence; every HGLOBAL handed to a successful
        // SetClipboardData is owned by the system thereafter (see `put`).
        unsafe {
            OpenClipboard(None).map_err(|e| format!("OpenClipboard: {e}"))?;
            let r = set_formats(&dib, gif, hdrop.as_deref());
            let _ = CloseClipboard();
            r
        }
    }

    /// Inside an open clipboard: empty it, then set the picture, the animation and the file ref,
    /// those there are. The picture leads: Word took the GIF with it first.
    unsafe fn set_formats(
        dib: &[u8],
        gif: Option<&[u8]>,
        hdrop: Option<&[u8]>,
    ) -> Result<(), String> {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard: {e}"))?;
        put(CF_DIBV5.0 as u32, dib).map_err(|e| format!("CF_DIBV5: {e}"))?;
        if let Some(gif) = gif {
            let format = RegisterClipboardFormatW(w!("GIF"));
            if format == 0 {
                return Err("RegisterClipboardFormat GIF".to_string());
            }
            put(format, gif).map_err(|e| format!("GIF: {e}"))?;
        }
        if let Some(hdrop) = hdrop {
            put(CF_HDROP.0 as u32, hdrop).map_err(|e| format!("CF_HDROP: {e}"))?;
        }
        Ok(())
    }

    /// Move `bytes` into a moveable HGLOBAL and hand it to `SetClipboardData`. On
    /// success the system owns the memory; on failure we free it ourselves.
    unsafe fn put(format: u32, bytes: &[u8]) -> Result<(), String> {
        let hmem = hglobal_from(bytes)?;
        match SetClipboardData(format, Some(HANDLE(hmem.0))) {
            Ok(_) => Ok(()),
            Err(e) => {
                let _ = GlobalFree(Some(hmem));
                Err(e.to_string())
            }
        }
    }

    /// Allocate a `GMEM_MOVEABLE` HGLOBAL and copy `bytes` into it.
    unsafe fn hglobal_from(bytes: &[u8]) -> Result<HGLOBAL, String> {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| e.to_string())?;
        let p = GlobalLock(hmem);
        if p.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err("GlobalLock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(hmem);
        Ok(hmem)
    }

    #[test]
    fn clipboard_profile_follows_bottom_up_pixels() {
        let profile = [9, 8, 7, 6];
        let blob = dibv5_blob(1, 2, &[1, 2, 3, 255, 4, 5, 6, 255], Some(&profile));
        let field = |i| u32::from_le_bytes(blob[i..i + 4].try_into().unwrap());
        assert_eq!(field(56), 0x4d42_4544);
        assert_eq!(field(112), 124 + 8);
        assert_eq!(field(116), 4);
        assert_eq!(&blob[124..132], &[6, 5, 4, 255, 3, 2, 1, 255]);
        assert_eq!(&blob[132..], &profile);
    }

    /// `BITMAPV5HEADER` + bottom-up, opaque BGRA pixels. Forced opaque (alpha = 255)
    /// for broad paste compatibility — clipboard transparency is unreliable across
    /// apps, and photos are opaque anyway.
    fn dibv5_blob(width: u32, height: u32, rgba: &[u8], icc: Option<&[u8]>) -> Vec<u8> {
        // Packed DIBs put embedded profile data AFTER the bitmap bits.
        // https://learn.microsoft.com/windows/win32/api/wingdi/ns-wingdi-bitmapv5header
        const PROFILE_EMBEDDED: u32 = 0x4d42_4544; // 'MBED'
        let header_len = std::mem::size_of::<BITMAPV5HEADER>();
        let profile = icc.unwrap_or_default();
        let (w, h) = (width as usize, height as usize);
        let hdr = BITMAPV5HEADER {
            bV5Size: std::mem::size_of::<BITMAPV5HEADER>() as u32,
            bV5Width: width as i32,
            bV5Height: height as i32, // positive ⇒ bottom-up rows
            bV5Planes: 1,
            bV5BitCount: 32,
            bV5Compression: BI_RGB,
            bV5SizeImage: (w * h * 4) as u32,
            bV5CSType: if profile.is_empty() {
                LCS_SRGB
            } else {
                PROFILE_EMBEDDED
            },
            bV5ProfileData: if profile.is_empty() {
                0
            } else {
                (header_len + rgba.len()) as u32
            },
            bV5ProfileSize: profile.len() as u32,
            bV5Intent: windows::Win32::Graphics::Gdi::LCS_GM_IMAGES as u32,
            ..Default::default()
        };
        let mut out = Vec::with_capacity(header_len + rgba.len() + profile.len());
        // SAFETY: BITMAPV5HEADER is repr(C), POD; read its bytes verbatim.
        let hdr_bytes = unsafe {
            std::slice::from_raw_parts(
                std::ptr::addr_of!(hdr) as *const u8,
                std::mem::size_of::<BITMAPV5HEADER>(),
            )
        };
        out.extend_from_slice(hdr_bytes);
        // Bottom-up: the DIB's first row is the image's last row. RGBA → BGRA, opaque.
        for sy in (0..h).rev() {
            let row = sy * w * 4;
            for x in 0..w {
                let i = row + x * 4;
                out.push(rgba[i + 2]);
                out.push(rgba[i + 1]);
                out.push(rgba[i]);
                out.push(255);
            }
        }
        out.extend_from_slice(profile);
        out
    }

    /// `DROPFILES` + one double-null-terminated wide (UTF-16) absolute path.
    fn hdrop_blob(path: &Path) -> Vec<u8> {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
        let df = DROPFILES {
            pFiles: std::mem::size_of::<DROPFILES>() as u32, // file list follows the header
            pt: POINT { x: 0, y: 0 },
            fNC: BOOL(0),
            fWide: BOOL(1), // wide (UTF-16) paths
        };
        let mut out = Vec::new();
        // SAFETY: DROPFILES is repr(C), POD; read its bytes verbatim.
        let df_bytes = unsafe {
            std::slice::from_raw_parts(
                std::ptr::addr_of!(df) as *const u8,
                std::mem::size_of::<DROPFILES>(),
            )
        };
        out.extend_from_slice(df_bytes);
        for u in wide {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes()); // terminate the path
        out.extend_from_slice(&0u16.to_le_bytes()); // terminate the list (double null)
        out
    }
}

/// The Wayland clipboard silently discards requests after focus leaves the
/// window. An asynchronous copy can finish after the user switches apps.
#[cfg(target_os = "linux")]
pub fn write_wayland_text(focused: bool, write: impl FnOnce()) -> bool {
    if focused {
        write();
    }
    focused
}

/// The text as other programs can take it, and what to say. Windows ends a text at its first null character, and many Linux programs take
/// nothing of one that has any. So they're left out.
pub fn text_for_others(mut text: String, toast: String) -> (String, String) {
    if !text.contains('\0') {
        return (text, toast);
    }
    text.retain(|c| c != '\0');
    (text, "Copied without null characters".to_string())
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_copy_requires_keyboard_focus() {
        let mut writes = 0;
        assert!(!super::write_wayland_text(false, || writes += 1));
        assert_eq!(writes, 0);
        assert!(super::write_wayland_text(true, || writes += 1));
        assert_eq!(writes, 1);
    }

    #[test]
    fn a_text_isnt_cut_at_a_null_character() {
        let others =
            |text: &str| super::text_for_others(text.to_string(), "Copied text".to_string());
        let (text, said) = others("one\ntwo");
        assert_eq!((text.as_str(), said.as_str()), ("one\ntwo", "Copied text"));
        let (text, said) = others("one\0\ntwo\0");
        assert_eq!(text, "one\ntwo");
        assert_ne!(said, "Copied text", "it says that something is missing");
    }

    use blaze_decode::{ColorTransform, DecodedImage, PixelFormat};
    use blaze_render::Rotation;
    // The pure pixel transforms now live in blaze-app-core::engine (NS0 5.5 / Phase B); their
    // unit tests stayed here with the clipboard shell that consumes them.
    use blaze_app_core::engine::{rotate_rgba8, srgb_oetf, to_clipboard_rgba8};

    fn img_rgba8(width: u32, height: u32, pixels: Vec<u8>) -> DecodedImage {
        DecodedImage {
            width,
            height,
            orig_width: width,
            orig_height: height,
            codec: "TEST",
            format: PixelFormat::Rgba8,
            pixels,
            is_preview: false,
            color: ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        }
    }

    #[test]
    fn rgba8_is_copied_verbatim() {
        let px = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let img = img_rgba8(2, 1, px.clone());
        assert_eq!(to_clipboard_rgba8(&img), px);
    }

    #[test]
    fn rgba16f_tonemaps_to_srgb8_opaque() {
        // One scene-linear pixel: R=1.0, G=0.0, B=0.5, A=1.0 packed as f16 LE.
        let mut bytes = Vec::new();
        for v in [1.0f32, 0.0, 0.5, 1.0] {
            bytes.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
        }
        let mut img = img_rgba8(1, 1, Vec::new());
        img.format = PixelFormat::Rgba16F;
        img.pixels = bytes;
        let out = to_clipboard_rgba8(&img);
        assert_eq!(out.len(), 4);
        // peak=1 ⇒ reinhard is identity; sRGB-encode 1.0/0.0/0.5.
        assert_eq!(out[0], 255); // 1.0 → white
        assert_eq!(out[1], 0); //   0.0 → black
        assert_eq!(out[3], 255); // forced opaque
        let mid = (srgb_oetf(0.5) * 255.0 + 0.5) as u8;
        assert_eq!(out[2], mid); // ~188
    }

    /// A 2×2 image with four distinct, identifiable pixels (R, G, B, W).
    fn quad() -> (Vec<u8>, u32, u32) {
        #[rustfmt::skip]
        let px = vec![
            255,0,0,255,   0,255,0,255,   // (0,0)=R (1,0)=G
            0,0,255,255,   255,255,255,255 // (0,1)=B (1,1)=W
        ];
        (px, 2, 2)
    }

    fn pixel_at(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    #[test]
    fn rotate_r0_is_identity() {
        let (px, w, h) = quad();
        let (out, nw, nh) = rotate_rgba8(&px, w, h, Rotation::R0);
        assert_eq!((nw, nh), (2, 2));
        assert_eq!(out, px);
    }

    #[test]
    fn rotate_r90_cw_moves_topleft_to_topright() {
        let (px, w, h) = quad();
        let (out, nw, nh) = rotate_rgba8(&px, w, h, Rotation::R90);
        assert_eq!((nw, nh), (2, 2));
        // 90° CW: top-left R → top-right; top-right G → bottom-right;
        // bottom-right W → bottom-left; bottom-left B → top-left.
        assert_eq!(pixel_at(&out, nw, 1, 0), [255, 0, 0, 255]); // R
        assert_eq!(pixel_at(&out, nw, 0, 0), [0, 0, 255, 255]); // B
        assert_eq!(pixel_at(&out, nw, 1, 1), [0, 255, 0, 255]); // G
        assert_eq!(pixel_at(&out, nw, 0, 1), [255, 255, 255, 255]); // W
    }

    #[test]
    fn rotate_dims_swap_on_quarter_turns() {
        // A 3×2 image becomes 2×3 after a quarter turn, unchanged after a half turn.
        let px = vec![0u8; 3 * 2 * 4];
        let (_, w90, h90) = rotate_rgba8(&px, 3, 2, Rotation::R90);
        assert_eq!((w90, h90), (2, 3));
        let (_, w270, h270) = rotate_rgba8(&px, 3, 2, Rotation::R270);
        assert_eq!((w270, h270), (2, 3));
        let (_, w180, h180) = rotate_rgba8(&px, 3, 2, Rotation::R180);
        assert_eq!((w180, h180), (3, 2));
    }

    #[test]
    fn four_cw_rotations_return_to_original() {
        let (px, w, h) = quad();
        let (mut cur, mut cw, mut ch) = (px.clone(), w, h);
        for _ in 0..4 {
            let (n, nw, nh) = rotate_rgba8(&cur, cw, ch, Rotation::R90);
            cur = n;
            cw = nw;
            ch = nh;
        }
        assert_eq!((cw, ch), (w, h));
        assert_eq!(cur, px);
    }
}
