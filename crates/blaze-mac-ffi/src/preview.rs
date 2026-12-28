//! The C ABI the Quick Look extension calls (task #172; plan `.taskmaster/docs/quicklook-plan.md`
//! §4.3). It sits beside the swift-bridge surface, not inside it: the extension links only this,
//! through `include/blaze_preview.h`, and none of the app's bridge glue.
//!
//! Ownership: a successful render hands back an opaque `BlazePreview` that the caller frees exactly
//! once with [`blaze_preview_free`]; every other outcome sets `*out` to null before returning. Every
//! body runs under `catch_unwind`, because unwinding out of an `extern "C"` function aborts.
//! Errors are fixed codes: no reader text crosses this boundary.

use std::ffi::{c_char, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use blaze_app_core::file_preview::{self, FactRow};
use blaze_decode::preview::{render, PreviewError, PreviewFormat, PreviewImage, PreviewLimits};

pub const BLAZE_PREVIEW_OK: i32 = 0;
pub const BLAZE_PREVIEW_UNSUPPORTED: i32 = 1;
pub const BLAZE_PREVIEW_TOO_LARGE: i32 = 2;
pub const BLAZE_PREVIEW_UNREADABLE: i32 = 3;
pub const BLAZE_PREVIEW_EMPTY: i32 = 4;
pub const BLAZE_PREVIEW_BAD_ARGUMENT: i32 = 5;

/// A rendered preview, opaque to C: premultiplied sRGB RGBA8.
pub struct BlazePreview(pub(crate) PreviewImage);

/// Process set-up for the extension only: a silent panic hook, so a reader that panics on a
/// hostile file prints nothing (the default hook writes the panic message, which can quote the
/// file, before `catch_unwind` returns). Process-global, so the app never calls it.
#[unsafe(no_mangle)]
pub extern "C" fn blaze_preview_init() {
    let _ = catch_unwind(|| std::panic::set_hook(Box::new(|_| {})));
}

/// Draw `len` bytes of a file of `format` (1 DXF, 2 DWG, 3 3MF, 4 STEP, 5 QOI, 6 PNM, 7 farbfeld)
/// to fit `max_w` x `max_h` pixels. On `BLAZE_PREVIEW_OK`, `*out` owns the result. A path-read
/// format (8 CBZ, 9 CBR, 10 video) is a bad argument here: see [`blaze_preview_render_file`].
///
/// # Safety
/// `bytes` must point to `len` readable bytes, and `out` to writable storage for one pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_render(
    format: u32,
    bytes: *const u8,
    len: usize,
    max_w: u32,
    max_h: u32,
    out: *mut *mut BlazePreview,
) -> i32 {
    if out.is_null() {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and, by contract, writable.
    unsafe { *out = std::ptr::null_mut() };
    if bytes.is_null() || len == 0 || max_w == 0 || max_h == 0 {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    let Some(format) = PreviewFormat::from_id(format) else {
        return BLAZE_PREVIEW_UNSUPPORTED;
    };
    if format.reads_from_path() {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    // SAFETY: non-null, and by contract `len` readable bytes that outlive this call.
    let input = unsafe { std::slice::from_raw_parts(bytes, len) };
    let limits = PreviewLimits::for_size(max_w, max_h);
    // SAFETY: `out` as above.
    unsafe {
        finish(
            catch_unwind(AssertUnwindSafe(|| render(format, input, &limits))),
            out,
        )
    }
}

/// Draw the file at `path` (NUL-terminated, as the file system spells it) of a path-read
/// `format` (8 CBZ, 9 CBR, 10 video poster) to fit `max_w` x `max_h` pixels. Archives are read
/// entry by entry in RAM and a video only as far as its poster; nothing is written. On
/// `BLAZE_PREVIEW_OK`, `*out` owns the result.
///
/// # Safety
/// `path` must be null or a NUL-terminated string, and `out` writable storage for one pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_render_file(
    format: u32,
    path: *const c_char,
    max_w: u32,
    max_h: u32,
    out: *mut *mut BlazePreview,
) -> i32 {
    if out.is_null() {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and, by contract, writable.
    unsafe { *out = std::ptr::null_mut() };
    // SAFETY: by contract, null or NUL-terminated.
    let Some(path) = (unsafe { path_arg(path) }) else {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    };
    if max_w == 0 || max_h == 0 {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    let Some(format) = PreviewFormat::from_id(format) else {
        return BLAZE_PREVIEW_UNSUPPORTED;
    };
    if !format.reads_from_path() {
        return BLAZE_PREVIEW_BAD_ARGUMENT;
    }
    let limits = PreviewLimits::for_size(max_w, max_h);
    let result = catch_unwind(AssertUnwindSafe(|| {
        file_preview::render_file(format, path, &limits)
    }));
    // SAFETY: `out` as above.
    unsafe { finish(result, out) }
}

/// A render's outcome as a code, handing a success to `*out`.
///
/// # Safety
/// `out` must be non-null and writable.
unsafe fn finish(
    result: std::thread::Result<Result<PreviewImage, PreviewError>>,
    out: *mut *mut BlazePreview,
) -> i32 {
    match result {
        Ok(Ok(img)) => {
            // SAFETY: by this function's contract.
            unsafe { *out = Box::into_raw(Box::new(BlazePreview(img))) };
            BLAZE_PREVIEW_OK
        }
        Ok(Err(PreviewError::TooLarge)) => BLAZE_PREVIEW_TOO_LARGE,
        Ok(Err(PreviewError::Empty)) => BLAZE_PREVIEW_EMPTY,
        Ok(Err(PreviewError::Unreadable)) | Err(_) => BLAZE_PREVIEW_UNREADABLE,
    }
}

/// A C path argument as a `Path`: null and empty are `None`.
///
/// # Safety
/// `path` must be null or a NUL-terminated string that outlives the returned borrow.
pub(crate) unsafe fn path_arg<'a>(path: *const c_char) -> Option<&'a Path> {
    if path.is_null() {
        return None;
    }
    // SAFETY: by contract, NUL-terminated and live.
    let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
    (!bytes.is_empty()).then(|| Path::new(std::ffi::OsStr::from_bytes(bytes)))
}

/// The facts a video preview shows beside its poster, as text: one line per row, `H\t<heading>`
/// or `P\t<label>\t<value>`, UTF-8. Control characters inside a row (a track title with a tab
/// or a line break) become spaces. Free the result with [`blaze_preview_text_free`]. Null for a
/// null or empty path; an empty string when nothing could be read.
///
/// # Safety
/// `path` must be null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_video_facts(path: *const c_char) -> *mut c_char {
    // SAFETY: by contract, null or NUL-terminated.
    let Some(path) = (unsafe { path_arg(path) }) else {
        return std::ptr::null_mut();
    };
    let rows =
        catch_unwind(AssertUnwindSafe(|| file_preview::video_facts(path))).unwrap_or_default();
    let text = facts_text(&rows);
    // `facts_text` leaves no NUL, so this can't fail; an empty string if it somehow did.
    CString::new(text).unwrap_or_default().into_raw()
}

/// Free a string from [`blaze_preview_video_facts`]. Null is a no-op.
///
/// # Safety
/// `s` must be null or a string from `blaze_preview_video_facts` not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_text_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: by contract, from `CString::into_raw` above and freed once.
        drop(unsafe { CString::from_raw(s) });
    }
}

fn facts_text(rows: &[FactRow]) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    };
    let mut out = String::new();
    for row in rows {
        match row {
            FactRow::Heading(h) => out.push_str(&format!("H\t{}\n", clean(h))),
            FactRow::Pair(l, v) => out.push_str(&format!("P\t{}\t{}\n", clean(l), clean(v))),
        }
    }
    out
}

/// The pixels of `p` (`width * height * 4` bytes, stored in `*len`), valid until it is freed.
/// Null (and `*len` = 0) for a null `p`.
///
/// # Safety
/// `p` must be null or a live `BlazePreview`; `len` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_pixels(
    p: *const BlazePreview,
    len: *mut usize,
) -> *const u8 {
    // SAFETY: by contract, `p` is null or live.
    let Some(p) = (unsafe { p.as_ref() }) else {
        if !len.is_null() {
            // SAFETY: non-null and, by contract, writable.
            unsafe { *len = 0 };
        }
        return std::ptr::null();
    };
    if !len.is_null() {
        // SAFETY: as above.
        unsafe { *len = p.0.rgba.len() };
    }
    p.0.rgba.as_ptr()
}

/// The width of `p` in pixels; 0 for null.
///
/// # Safety
/// `p` must be null or a live `BlazePreview`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_width(p: *const BlazePreview) -> u32 {
    // SAFETY: by contract, `p` is null or live.
    unsafe { p.as_ref() }.map_or(0, |p| p.0.width)
}

/// The height of `p` in pixels; 0 for null.
///
/// # Safety
/// `p` must be null or a live `BlazePreview`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_height(p: *const BlazePreview) -> u32 {
    // SAFETY: by contract, `p` is null or live.
    unsafe { p.as_ref() }.map_or(0, |p| p.0.height)
}

/// How many pixels of `p` at least go into a point on screen: 2 for a picture that's as large as it should get at
/// 2x (a label), else 1; 0 for null.
///
/// # Safety
/// `p` must be null or a live `BlazePreview`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_per_point(p: *const BlazePreview) -> u32 {
    // SAFETY: by contract, `p` is null or live.
    unsafe { p.as_ref() }.map_or(0, |p| p.0.per_point)
}

/// Free a preview. Null is a no-op.
///
/// # Safety
/// `p` must be null or a `BlazePreview` from [`blaze_preview_render`] not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blaze_preview_free(p: *mut BlazePreview) {
    if !p.is_null() {
        // SAFETY: by contract, `p` came from `Box::into_raw` in `blaze_preview_render` and is freed
        // once.
        drop(unsafe { Box::from_raw(p) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_box() -> Vec<u8> {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../blaze-mesh/tests/fixtures/box.step"
        );
        std::fs::read(p).expect("blaze-mesh's box.step fixture")
    }

    /// Call `blaze_preview_render`, returning its code and whatever it left in `*out`.
    fn call(format: u32, bytes: &[u8], w: u32, h: u32) -> (i32, *mut BlazePreview) {
        let mut out = 0xdead as *mut BlazePreview; // must be overwritten either way
        let ptr = if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr()
        };
        let code = unsafe { blaze_preview_render(format, ptr, bytes.len(), w, h, &mut out) };
        (code, out)
    }

    #[test]
    fn a_render_hands_back_an_owned_preview_with_its_pixels() {
        let (code, p) = call(4, &step_box(), 300, 200);
        assert_eq!(code, BLAZE_PREVIEW_OK);
        assert!(!p.is_null());
        let (w, h) = unsafe { (blaze_preview_width(p), blaze_preview_height(p)) };
        assert!(w > 0 && w <= 300 && h > 0 && h <= 200, "{w}x{h}");
        let mut len = 0usize;
        let px = unsafe { blaze_preview_pixels(p, &mut len) };
        assert!(!px.is_null());
        assert_eq!(len, w as usize * h as usize * 4);
        unsafe { blaze_preview_free(p) };
    }

    #[test]
    fn every_failure_leaves_out_null() {
        let step = step_box();
        for (format, bytes, w, h, want) in [
            (4, &step[..], 0, 100, BLAZE_PREVIEW_BAD_ARGUMENT),
            (4, &step[..], 100, 0, BLAZE_PREVIEW_BAD_ARGUMENT),
            (4, &b""[..], 100, 100, BLAZE_PREVIEW_BAD_ARGUMENT),
            (0, &step[..], 100, 100, BLAZE_PREVIEW_UNSUPPORTED),
            (99, &step[..], 100, 100, BLAZE_PREVIEW_UNSUPPORTED),
            (1, &b"garbage"[..], 100, 100, BLAZE_PREVIEW_UNREADABLE),
            (2, &b"garbage"[..], 100, 100, BLAZE_PREVIEW_UNREADABLE),
        ] {
            let (code, out) = call(format, bytes, w, h);
            assert_eq!(code, want, "format {format}");
            assert!(out.is_null(), "format {format}: *out is null");
        }
    }

    #[test]
    fn a_null_out_is_refused_and_null_handles_are_harmless() {
        let step = step_box();
        let code = unsafe {
            blaze_preview_render(4, step.as_ptr(), step.len(), 10, 10, std::ptr::null_mut())
        };
        assert_eq!(code, BLAZE_PREVIEW_BAD_ARGUMENT);
        let mut len = 7usize;
        unsafe {
            assert!(blaze_preview_pixels(std::ptr::null(), &mut len).is_null());
            assert_eq!(len, 0);
            assert_eq!(blaze_preview_width(std::ptr::null()), 0);
            assert_eq!(blaze_preview_height(std::ptr::null()), 0);
            assert_eq!(blaze_preview_per_point(std::ptr::null()), 0);
            blaze_preview_free(std::ptr::null_mut());
        }
    }

    fn rar_fixture(name: &str) -> CString {
        CString::new(format!(
            "{}/../blaze-source/tests/fixtures/rar/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn a_comic_renders_from_its_path() {
        let path = rar_fixture("rar4_lz_nonsolid.rar");
        let mut out = std::ptr::null_mut();
        let code = unsafe { blaze_preview_render_file(9, path.as_ptr(), 120, 90, &mut out) };
        assert_eq!(code, BLAZE_PREVIEW_OK);
        assert!(!out.is_null());
        unsafe {
            assert!(blaze_preview_width(out) <= 120 && blaze_preview_height(out) <= 90);
            blaze_preview_free(out);
        }
    }

    #[test]
    fn path_and_byte_entries_refuse_each_others_formats() {
        let path = rar_fixture("rar4_lz_nonsolid.rar");
        let step = step_box();
        let mut out = 0xdead as *mut BlazePreview;
        for (code, what) in [
            (
                unsafe { blaze_preview_render_file(4, path.as_ptr(), 10, 10, &mut out) },
                "a bytes format by path",
            ),
            (
                unsafe { blaze_preview_render_file(9, std::ptr::null(), 10, 10, &mut out) },
                "a null path",
            ),
            (
                unsafe { blaze_preview_render_file(9, c"".as_ptr(), 10, 10, &mut out) },
                "an empty path",
            ),
            (
                unsafe { blaze_preview_render_file(9, path.as_ptr(), 0, 10, &mut out) },
                "a zero size",
            ),
            (
                unsafe { blaze_preview_render(10, step.as_ptr(), step.len(), 10, 10, &mut out) },
                "a path format by bytes",
            ),
        ] {
            assert_eq!(code, BLAZE_PREVIEW_BAD_ARGUMENT, "{what}");
            assert!(out.is_null(), "{what}: *out is null");
        }
        let code = unsafe { blaze_preview_render_file(77, path.as_ptr(), 10, 10, &mut out) };
        assert_eq!(code, BLAZE_PREVIEW_UNSUPPORTED);
        let missing = c"/nonexistent/book.cbz";
        let code = unsafe { blaze_preview_render_file(8, missing.as_ptr(), 10, 10, &mut out) };
        assert_eq!(code, BLAZE_PREVIEW_UNREADABLE);
        assert!(out.is_null());
    }

    #[test]
    fn facts_text_is_one_clean_line_per_row() {
        let rows = vec![
            FactRow::Pair("Duration".into(), "1:02".into()),
            FactRow::Heading("Audio".into()),
            FactRow::Pair("Track 1".into(), "AAC\tstereo\nEnglish\0".into()),
        ];
        assert_eq!(
            facts_text(&rows),
            "P\tDuration\t1:02\nH\tAudio\nP\tTrack 1\tAAC stereo English \n"
        );
        unsafe {
            assert!(blaze_preview_video_facts(std::ptr::null()).is_null());
            let none = blaze_preview_video_facts(c"/nonexistent/x.mkv".as_ptr());
            assert!(!none.is_null());
            assert_eq!(CStr::from_ptr(none).to_bytes(), b"");
            blaze_preview_text_free(none);
            blaze_preview_text_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn init_installs_a_hook_and_can_run_twice() {
        blaze_preview_init();
        blaze_preview_init();
        // Put the default hook back, so other tests in this binary still report panics.
        drop(std::panic::take_hook());
    }
}
