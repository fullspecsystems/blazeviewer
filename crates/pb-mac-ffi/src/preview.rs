//! The C ABI the Quick Look extension calls (task #172; plan `.taskmaster/docs/quicklook-plan.md`
//! §4.3). It sits beside the swift-bridge surface, not inside it: the extension links only this,
//! through `include/pb_preview.h`, and none of the app's bridge glue.
//!
//! Ownership: a successful render hands back an opaque `PbPreview` that the caller frees exactly
//! once with [`pb_preview_free`]; every other outcome sets `*out` to null before returning. Every
//! body runs under `catch_unwind`, because unwinding out of an `extern "C"` function aborts.
//! Errors are fixed codes: no reader text crosses this boundary.

use std::panic::{catch_unwind, AssertUnwindSafe};

use pb_decode::preview::{render, PreviewError, PreviewFormat, PreviewImage, PreviewLimits};

pub const PB_PREVIEW_OK: i32 = 0;
pub const PB_PREVIEW_UNSUPPORTED: i32 = 1;
pub const PB_PREVIEW_TOO_LARGE: i32 = 2;
pub const PB_PREVIEW_UNREADABLE: i32 = 3;
pub const PB_PREVIEW_EMPTY: i32 = 4;
pub const PB_PREVIEW_BAD_ARGUMENT: i32 = 5;

/// A rendered preview, opaque to C: premultiplied sRGB RGBA8.
pub struct PbPreview(PreviewImage);

/// Process set-up for the extension only: a silent panic hook, so a reader that panics on a
/// hostile file prints nothing (the default hook writes the panic message, which can quote the
/// file, before `catch_unwind` returns). Process-global, so the app never calls it.
#[unsafe(no_mangle)]
pub extern "C" fn pb_preview_init() {
    let _ = catch_unwind(|| std::panic::set_hook(Box::new(|_| {})));
}

/// Draw `len` bytes of a file of `format` (1 DXF, 2 DWG, 3 3MF, 4 STEP) to fit `max_w` x `max_h`
/// pixels. On `PB_PREVIEW_OK`, `*out` owns the result.
///
/// # Safety
/// `bytes` must point to `len` readable bytes, and `out` to writable storage for one pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_preview_render(
    format: u32,
    bytes: *const u8,
    len: usize,
    max_w: u32,
    max_h: u32,
    out: *mut *mut PbPreview,
) -> i32 {
    if out.is_null() {
        return PB_PREVIEW_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and, by contract, writable.
    unsafe { *out = std::ptr::null_mut() };
    if bytes.is_null() || len == 0 || max_w == 0 || max_h == 0 {
        return PB_PREVIEW_BAD_ARGUMENT;
    }
    let Some(format) = PreviewFormat::from_id(format) else {
        return PB_PREVIEW_UNSUPPORTED;
    };
    // SAFETY: non-null, and by contract `len` readable bytes that outlive this call.
    let input = unsafe { std::slice::from_raw_parts(bytes, len) };
    let limits = PreviewLimits::for_size(max_w, max_h);
    match catch_unwind(AssertUnwindSafe(|| render(format, input, &limits))) {
        Ok(Ok(img)) => {
            // SAFETY: as above.
            unsafe { *out = Box::into_raw(Box::new(PbPreview(img))) };
            PB_PREVIEW_OK
        }
        Ok(Err(PreviewError::TooLarge)) => PB_PREVIEW_TOO_LARGE,
        Ok(Err(PreviewError::Empty)) => PB_PREVIEW_EMPTY,
        Ok(Err(PreviewError::Unreadable)) | Err(_) => PB_PREVIEW_UNREADABLE,
    }
}

/// The pixels of `p` (`width * height * 4` bytes, stored in `*len`), valid until it is freed.
/// Null (and `*len` = 0) for a null `p`.
///
/// # Safety
/// `p` must be null or a live `PbPreview`; `len` null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_preview_pixels(p: *const PbPreview, len: *mut usize) -> *const u8 {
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
/// `p` must be null or a live `PbPreview`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_preview_width(p: *const PbPreview) -> u32 {
    // SAFETY: by contract, `p` is null or live.
    unsafe { p.as_ref() }.map_or(0, |p| p.0.width)
}

/// The height of `p` in pixels; 0 for null.
///
/// # Safety
/// `p` must be null or a live `PbPreview`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_preview_height(p: *const PbPreview) -> u32 {
    // SAFETY: by contract, `p` is null or live.
    unsafe { p.as_ref() }.map_or(0, |p| p.0.height)
}

/// Free a preview. Null is a no-op.
///
/// # Safety
/// `p` must be null or a `PbPreview` from [`pb_preview_render`] not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pb_preview_free(p: *mut PbPreview) {
    if !p.is_null() {
        // SAFETY: by contract, `p` came from `Box::into_raw` in `pb_preview_render` and is freed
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
            "/../pb-mesh/tests/fixtures/box.step"
        );
        std::fs::read(p).expect("pb-mesh's box.step fixture")
    }

    /// Call `pb_preview_render`, returning its code and whatever it left in `*out`.
    fn call(format: u32, bytes: &[u8], w: u32, h: u32) -> (i32, *mut PbPreview) {
        let mut out = 0xdead as *mut PbPreview; // must be overwritten either way
        let ptr = if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr()
        };
        let code = unsafe { pb_preview_render(format, ptr, bytes.len(), w, h, &mut out) };
        (code, out)
    }

    #[test]
    fn a_render_hands_back_an_owned_preview_with_its_pixels() {
        let (code, p) = call(4, &step_box(), 300, 200);
        assert_eq!(code, PB_PREVIEW_OK);
        assert!(!p.is_null());
        let (w, h) = unsafe { (pb_preview_width(p), pb_preview_height(p)) };
        assert!(w > 0 && w <= 300 && h > 0 && h <= 200, "{w}x{h}");
        let mut len = 0usize;
        let px = unsafe { pb_preview_pixels(p, &mut len) };
        assert!(!px.is_null());
        assert_eq!(len, w as usize * h as usize * 4);
        unsafe { pb_preview_free(p) };
    }

    #[test]
    fn every_failure_leaves_out_null() {
        let step = step_box();
        for (format, bytes, w, h, want) in [
            (4, &step[..], 0, 100, PB_PREVIEW_BAD_ARGUMENT),
            (4, &step[..], 100, 0, PB_PREVIEW_BAD_ARGUMENT),
            (4, &b""[..], 100, 100, PB_PREVIEW_BAD_ARGUMENT),
            (0, &step[..], 100, 100, PB_PREVIEW_UNSUPPORTED),
            (99, &step[..], 100, 100, PB_PREVIEW_UNSUPPORTED),
            (1, &b"garbage"[..], 100, 100, PB_PREVIEW_UNREADABLE),
            (2, &b"garbage"[..], 100, 100, PB_PREVIEW_UNREADABLE),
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
            pb_preview_render(4, step.as_ptr(), step.len(), 10, 10, std::ptr::null_mut())
        };
        assert_eq!(code, PB_PREVIEW_BAD_ARGUMENT);
        let mut len = 7usize;
        unsafe {
            assert!(pb_preview_pixels(std::ptr::null(), &mut len).is_null());
            assert_eq!(len, 0);
            assert_eq!(pb_preview_width(std::ptr::null()), 0);
            assert_eq!(pb_preview_height(std::ptr::null()), 0);
            pb_preview_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn init_installs_a_hook_and_can_run_twice() {
        pb_preview_init();
        pb_preview_init();
        // Put the default hook back, so other tests in this binary still report panics.
        drop(std::panic::take_hook());
    }
}
