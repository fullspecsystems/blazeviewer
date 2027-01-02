//! macOS Image I/O backend for HEIC + AVIF (+ HEIF), via `CGImageSource`.
//!
//! The Mac mirror of `wic.rs`: HEVC/AV1 have no mature pure-Rust decoder, but macOS
//! ships hardware-assisted ones in Image I/O. Two advantages over bundling libheif
//! on this platform: it's the OS decoder (fast, hardware-assisted on Apple Silicon),
//! and it's **patent-clean** (Apple holds the HEVC license), so the Mac path sidesteps
//! the HEVC-patent exposure bundled libheif carries. Selected by the dispatcher on
//! macOS the way WIC is on Windows; if a needed codec is somehow unavailable,
//! `CGImageSourceCreateImageAtIndex` returns null and we report a decode error.
//!
//! Hand-rolled FFI (no new crate deps), the same style as `libheif.rs`. The handful
//! of CoreFoundation / Image I/O / CoreGraphics functions used here are stable C ABI.
//!
//! Color handling differs from WIC in one way: WIC hands back source-native pixels,
//! but CoreGraphics color-manages on draw. So we draw into a **Display-P3** context
//! (8-bit SDR) — preserving the P3 gamut for any source — and carry a fixed
//! **P3 → BT.709** transform for the in-shader CMS. PQ draws into an
//! **extended-linear-sRGB** float context. HLG uses the same BT.2100
//! conversion as the video and PNG paths.

use std::ffi::{c_char, c_void, CStr};

use crate::isobmff::{colr_transfer, is_hdr_transfer, isobmff_brand};
use crate::{common, ColorTransform, DecodeError, DecodeRequest, DecodedImage, ImageDecoder};

#[derive(Debug, Clone, Copy, Default)]
pub struct ImageIoDecoder;

impl ImageDecoder for ImageIoDecoder {
    fn can_decode(&self, bytes: &[u8]) -> bool {
        isobmff_brand(bytes).is_some()
    }

    fn decode(&self, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
        let codec = isobmff_brand(req.bytes).unwrap_or("HEIF");

        // HDR (PQ/HLG): decode to scene-linear extended-sRGB float and carry it as
        // fp16, so the renderer can present real HDR to a wide-gamut/EDR surface (or
        // tone-map for SDR displays). Orientation (see below) is applied to the float
        // buffer here, since `finalize_hdr_scrgb` assumes upright. Brightness
        // calibration vs the panel's EDR is validated on-device (task #4).
        if colr_transfer(req.bytes).is_some_and(is_hdr_transfer) {
            let (floats, w, h, orient) = unsafe { imageio_decode_hdr(req.bytes) }
                .ok_or_else(|| DecodeError::Corrupt("Image I/O: HDR decode failed".into()))?;
            let (floats, w, h) = orient_f32(floats, w, h, orient);
            return common::finalize_hdr_scrgb(floats, w, h, codec, req.fit);
        }

        // SDR: draw into a Display-P3 8-bit context (preserves wide gamut for any
        // source), then carry the fixed P3 → BT.709 transform.
        decode_sdr_p3(req, codec)
    }

    fn name(&self) -> &'static str {
        "imageio"
    }
}

/// The SDR Image I/O decode path, shared by `ImageIoDecoder` (HEIC/AVIF) and the PSD
/// fallback (`psd.rs`): decode via `CGImageSource` into a Display-P3 8-bit buffer, apply
/// Image I/O's own orientation (`kCGImagePropertyOrientation` = EXIF + container `irot`,
/// which `CGImageSourceCreateImageAtIndex` does not bake in), decode-to-fit, and carry the
/// fixed P3 → BT.709 transform (pixels are P3-encoded regardless of the source profile
/// because we forced a P3 draw). `codec` is only the label `finalize_oriented` records.
///
/// Format-agnostic — `CGImageSource` decodes any type Image I/O supports — so PSD routes
/// here when our in-crate reader can't produce a composite (Image I/O flattens the layer
/// stack and reads CMYK/Lab/ZIP that the ~1-page reader doesn't).
pub(crate) fn decode_sdr_p3(
    req: &DecodeRequest,
    codec: &'static str,
) -> Result<DecodedImage, DecodeError> {
    decode_sdr_p3_as(req, codec, None)
}

/// A RAW photo, developed by the system (#250). `kind` is its type's identifier: most are TIFFs on the outside, and without a hint the system takes one for that and hands
/// over its thumbnail.
pub(crate) fn develop_raw(
    req: &DecodeRequest,
    codec: &'static str,
    kind: &CStr,
) -> Result<DecodedImage, DecodeError> {
    decode_sdr_p3_as(req, codec, Some(kind))
}

fn decode_sdr_p3_as(
    req: &DecodeRequest,
    codec: &'static str,
    kind: Option<&CStr>,
) -> Result<DecodedImage, DecodeError> {
    let (rgba, w, h, orient) = unsafe { imageio_decode_rgba8_p3(req.bytes, kind) }
        .ok_or_else(|| DecodeError::Corrupt("Image I/O: decode failed".into()))?;
    let mut img = common::finalize_oriented(rgba, w, h, orient, codec, req.fit, false)?;
    img.color = ColorTransform::from_cicp(12, 13, 0, true);
    Ok(img)
}

// --- Minimal CoreFoundation / Image I/O / CoreGraphics FFI -------------------------

type CFTypeRef = *const c_void;
type CFDataRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFStringRef = *const c_void;
type CGImageSourceRef = *const c_void;
type CGImageRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGContextRef = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

// CGBitmapInfo / CGImageAlphaInfo bits we use.
const ALPHA_PREMULTIPLIED_LAST: u32 = 1; // kCGImageAlphaPremultipliedLast
const FLOAT_COMPONENTS: u32 = 1 << 8; // kCGBitmapFloatComponents
const BYTE_ORDER_32_LITTLE: u32 = 2 << 12; // kCGBitmapByteOrder32Little (host on aarch64)

/// `kCFNumberIntType` — read a CFNumber into a C `int` (i32).
const CF_NUMBER_INT_TYPE: isize = 9;
/// `kCFNumberFloat64Type` — read a CFNumber into a C `double` (f64). Used for the
/// per-frame delay times, which Image I/O reports in seconds.
const CF_NUMBER_FLOAT64_TYPE: isize = 6;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, length: isize) -> CFDataRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFStringCreateWithCString(
        allocator: CFTypeRef,
        text: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: isize,
        key_calls: *const c_void,
        value_calls: *const c_void,
    ) -> CFDictionaryRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, the_type: isize, value: *mut c_void) -> bool;
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    static kCGImageSourceTypeIdentifierHint: CFStringRef;
    static kCGImagePropertyOrientation: CFStringRef;
    static kCGImagePropertyPixelWidth: CFStringRef;
    static kCGImagePropertyPixelHeight: CFStringRef;
    // Per-container format dictionaries + their per-frame delay / loop-count keys.
    // Image I/O reports delays in seconds (the Unclamped variant is the true value;
    // the plain one is floored to 0.1 s) and loop counts as ints (0 = infinite).
    static kCGImagePropertyGIFDictionary: CFStringRef;
    static kCGImagePropertyGIFUnclampedDelayTime: CFStringRef;
    static kCGImagePropertyGIFDelayTime: CFStringRef;
    static kCGImagePropertyGIFLoopCount: CFStringRef;
    static kCGImagePropertyPNGDictionary: CFStringRef;
    static kCGImagePropertyAPNGUnclampedDelayTime: CFStringRef;
    static kCGImagePropertyAPNGDelayTime: CFStringRef;
    static kCGImagePropertyAPNGLoopCount: CFStringRef;
    static kCGImagePropertyWebPDictionary: CFStringRef;
    static kCGImagePropertyWebPUnclampedDelayTime: CFStringRef;
    static kCGImagePropertyWebPDelayTime: CFStringRef;
    static kCGImagePropertyWebPLoopCount: CFStringRef;
    static kCGImagePropertyHEICSDictionary: CFStringRef;
    static kCGImagePropertyHEICSUnclampedDelayTime: CFStringRef;
    static kCGImagePropertyHEICSDelayTime: CFStringRef;
    static kCGImagePropertyHEICSLoopCount: CFStringRef;
    fn CGImageSourceCreateWithData(data: CFDataRef, options: CFDictionaryRef) -> CGImageSourceRef;
    fn CGImageSourceGetCount(isrc: CGImageSourceRef) -> usize;
    fn CGImageSourceCreateImageAtIndex(
        isrc: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CGImageRef;
    fn CGImageSourceCopyProperties(
        isrc: CGImageSourceRef,
        options: CFDictionaryRef,
    ) -> CFDictionaryRef;
    fn CGImageSourceCopyPropertiesAtIndex(
        isrc: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CFDictionaryRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    static kCGColorSpaceDisplayP3: CFStringRef;
    static kCGColorSpaceExtendedLinearSRGB: CFStringRef;
    static kCGColorSpaceITUR_2100_HLG: CFStringRef;
    fn CGColorSpaceIsHLGBased(space: CGColorSpaceRef) -> bool;
    fn CGImageGetWidth(image: CGImageRef) -> usize;
    fn CGImageGetHeight(image: CGImageRef) -> usize;
    fn CGColorSpaceCreateWithName(name: CFStringRef) -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGContextDrawImage(c: CGContextRef, rect: CGRect, image: CGImageRef);
    fn CGContextRelease(c: CGContextRef);
    fn CGImageRelease(image: CGImageRef);
}

/// Decode the first frame to a `CGImage`, plus ImageIO's display orientation
/// (`kCGImagePropertyOrientation`, 1..=8 — combines the ISOBMFF `irot`/`imir`
/// transform and EXIF, which `CGImageSourceCreateImageAtIndex` does NOT bake in).
/// Caller owns the image and must `CGImageRelease` it. `None` if Image I/O can't
/// open or decode the bytes.
/// `kind`: what it is, where the bytes alone mislead ([`develop_raw`]).
unsafe fn create_cgimage(bytes: &[u8], kind: Option<&CStr>) -> Option<(CGImageRef, u32)> {
    if bytes.is_empty() {
        return None;
    }
    // CFDataCreate copies the bytes, so the source is self-contained and we can
    // release `data` immediately after.
    let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
    if data.is_null() {
        return None;
    }
    let hint = kind.map_or(std::ptr::null(), |kind| hint(kind));
    let src = CGImageSourceCreateWithData(data, hint);
    if !hint.is_null() {
        CFRelease(hint);
    }
    if src.is_null() {
        CFRelease(data);
        return None;
    }
    let orientation = source_orientation(src);
    let img = CGImageSourceCreateImageAtIndex(src, 0, std::ptr::null());
    CFRelease(src);
    CFRelease(data);
    if img.is_null() {
        return None;
    }
    Some((img, orientation))
}

/// Options that say what kind of file it is. Null if they can't be made.
unsafe fn hint(kind: &CStr) -> CFDictionaryRef {
    const UTF8: u32 = 0x0800_0100;
    let kind = CFStringCreateWithCString(std::ptr::null(), kind.as_ptr(), UTF8);
    if kind.is_null() {
        return std::ptr::null();
    }
    let (keys, values) = ([kCGImageSourceTypeIdentifierHint], [kind]);
    let made = CFDictionaryCreate(
        std::ptr::null(),
        keys.as_ptr(),
        values.as_ptr(),
        1,
        &raw const kCFTypeDictionaryKeyCallBacks,
        &raw const kCFTypeDictionaryValueCallBacks,
    );
    CFRelease(kind);
    made
}

/// Read `kCGImagePropertyOrientation` (1..=8) from the source's metadata; 1 (upright)
/// if absent or unreadable.
unsafe fn source_orientation(src: CGImageSourceRef) -> u32 {
    let props = CGImageSourceCopyPropertiesAtIndex(src, 0, std::ptr::null());
    if props.is_null() {
        return 1;
    }
    let mut orient: i32 = 1;
    let val = CFDictionaryGetValue(props, kCGImagePropertyOrientation);
    if !val.is_null() {
        CFNumberGetValue(
            val,
            CF_NUMBER_INT_TYPE,
            &mut orient as *mut i32 as *mut c_void,
        );
    }
    CFRelease(props);
    if (1..=8).contains(&orient) {
        orient as u32
    } else {
        1
    }
}

/// Apply `orientation` (1..=8) to the HDR `Rgba32Float` scratch buffer (16 bytes/px)
/// before it's handed to `finalize_hdr_scrgb` (which assumes upright). Reuses the
/// tested RGBA8 remap via a byte-stride; identity for orientation 1.
fn orient_f32(floats: Vec<f32>, w: u32, h: u32, orientation: u32) -> (Vec<f32>, u32, u32) {
    if orientation <= 1 {
        return (floats, w, h);
    }
    // f32 → u8 is always alignment-safe; the reverse is not (a fresh Vec<u8> may not
    // be 4-byte aligned), so rebuild the floats by copy rather than `cast_slice` back.
    let bytes = bytemuck::cast_slice::<f32, u8>(&floats);
    let (out, ow, oh) = crate::orientation::apply_orientation_bytes(bytes, w, h, orientation, 16);
    let floats = out
        .chunks_exact(4)
        .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    (floats, ow, oh)
}

/// Draw a `CGImage` into a fresh **Display-P3 8-bit RGBA** bitmap (top-down, row 0 =
/// top). Returns the buffer + dimensions, or `None` on any failure. The bytes are
/// **premultiplied** (Quartz contexts require it); callers that need straight alpha
/// (the animation path) un-premultiply afterward — the still path's HEIC sources are
/// opaque, so it leaves them as-is. `unsafe` because it drives CoreGraphics.
pub(crate) unsafe fn draw_cgimage_p3(img: CGImageRef) -> Option<(Vec<u8>, u32, u32)> {
    let w = CGImageGetWidth(img);
    let h = CGImageGetHeight(img);
    if w == 0 || h == 0 || common::check_size(w as u64, h as u64, 4).is_err() {
        return None;
    }
    // No CTM flip: `CGContextDrawImage` into a freshly-created `CGBitmapContext`
    // already lands the image top-down (row 0 = top) in the buffer. (A flip here
    // vertically mirrors the result — verified against Quick Look.) Rotation is
    // applied separately via `kCGImagePropertyOrientation`.
    let rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: w as f64,
            height: h as f64,
        },
    };
    let buf = draw_p3(w, h, 0, |ctx| CGContextDrawImage(ctx, rect, img))?;
    Some((buf, w as u32, h as u32))
}

/// A picture Apple's Photos hands over (task #88), as our own pixels: Display-P3, 8 bits, turned
/// the way it was given. `full` is the photo's own size, which a smaller picture stands in for.
///
/// # Safety
/// `img` must be a valid `CGImageRef` for the length of the call.
pub unsafe fn picture_from_cgimage(
    img: *const c_void,
    full: (u32, u32),
    codec: &'static str,
) -> Option<DecodedImage> {
    let (pixels, width, height) = draw_cgimage_p3(img)?;
    Some(DecodedImage {
        width,
        height,
        orig_width: full.0,
        orig_height: full.1,
        codec,
        format: crate::PixelFormat::Rgba8,
        pixels,
        is_preview: false,
        color: ColorTransform::from_cicp(12, 13, 0, true),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    })
}

/// Top-down premultiplied RGBA8. Fill with zero for transparent images, 255 for paper.
/// The draw callback must not retain the context or its backing pixels.
pub(crate) unsafe fn draw_p3(
    w: usize,
    h: usize,
    fill: u8,
    draw: impl FnOnce(CGContextRef),
) -> Option<Vec<u8>> {
    let stride = w.checked_mul(4)?;
    let len = stride.checked_mul(h)?;
    let space = CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3);
    if space.is_null() {
        return None;
    }
    let mut buf = vec![fill; len];
    let ctx = CGBitmapContextCreate(
        buf.as_mut_ptr() as *mut c_void,
        w,
        h,
        8,
        stride,
        space,
        ALPHA_PREMULTIPLIED_LAST,
    );
    CGColorSpaceRelease(space);
    if ctx.is_null() {
        return None;
    }
    draw(ctx);
    CGContextRelease(ctx);
    Some(buf)
}

/// Decode to **Display-P3 8-bit RGBA** (top-down), plus the source orientation.
/// Returns `None` on any failure. `unsafe` because it drives CoreGraphics.
unsafe fn imageio_decode_rgba8_p3(
    bytes: &[u8],
    kind: Option<&CStr>,
) -> Option<(Vec<u8>, u32, u32, u32)> {
    let (img, orientation) = create_cgimage(bytes, kind)?;
    let result = draw_cgimage_p3(img).map(|(buf, w, h)| (buf, w, h, orientation));
    CGImageRelease(img);
    result
}

/// Decode an HDR (PQ/HLG) frame to **extended-linear-sRGB f32** (scene-linear,
/// BT.709 primaries, extended range), top-down. CoreGraphics' HLG → linear
/// conversion puts saturated blue 46% above the reference on our test card.
/// Keep HLG encoded through the draw and apply the shared luminance gain.
/// `unsafe` because it drives CoreGraphics.
unsafe fn imageio_decode_hdr(bytes: &[u8]) -> Option<(Vec<f32>, u32, u32, u32)> {
    let (img, orientation) = create_cgimage(bytes, None)?;
    let result = (|| {
        let w = CGImageGetWidth(img);
        let h = CGImageGetHeight(img);
        if w == 0 || h == 0 || common::check_size(w as u64, h as u64, 16).is_err() {
            return None;
        }
        let count = w.checked_mul(h)?.checked_mul(4)?;
        let stride = w.checked_mul(16)?; // 4 channels * f32
        let source = CGImageGetColorSpace(img);
        let hlg = !source.is_null() && CGColorSpaceIsHLGBased(source);
        let space = CGColorSpaceCreateWithName(if hlg {
            kCGColorSpaceITUR_2100_HLG
        } else {
            kCGColorSpaceExtendedLinearSRGB
        });
        if space.is_null() {
            return None;
        }
        let mut floats = vec![0f32; count];
        let info = ALPHA_PREMULTIPLIED_LAST | FLOAT_COMPONENTS | BYTE_ORDER_32_LITTLE;
        let ctx = CGBitmapContextCreate(
            floats.as_mut_ptr() as *mut c_void,
            w,
            h,
            32,
            stride,
            space,
            info,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return None;
        }
        // No CTM flip (see the SDR path) — the buffer lands top-down already.
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: w as f64,
                height: h as f64,
            },
        };
        CGContextDrawImage(ctx, rect, img);
        CGContextRelease(ctx);
        if hlg {
            let scene = crate::color::hlg_scene_lut();
            let matrix = ColorTransform::from_cicp(9, 8, 0, true).matrix;
            for p in floats.chunks_exact_mut(4) {
                let alpha = p[3];
                if alpha > 0.0 {
                    // The bitmap context premultiplies. Undo that before the
                    // transfer curve, then restore it in the linear output.
                    let scale = 65535.0 / alpha;
                    let [r, g, b] =
                        [p[0], p[1], p[2]].map(|v| scene[(v * scale + 0.5) as u16 as usize]);
                    let rgb = matrix.map(|m| m[0] * r + m[1] * g + m[2] * b);
                    p[..3].copy_from_slice(&blaze_color::hlg::ootf(rgb).map(|v| v * alpha));
                }
            }
        }
        Some((floats, w as u32, h as u32, orientation))
    })();
    CGImageRelease(img);
    result
}

// --- Export decode (export-plan.md rung 0b, § 3.8 Rule 1 / review F5) ------------------
//
// The display path above draws every source into an 8-bit Display-P3 context — right for
// the in-shader CMS, wrong for a file: it would turn an sRGB HEIC into P3, narrow a 10-bit
// one to 8 bits, and premultiply alpha at 8 bits. The export draw instead uses the image's
// **own** colour space (RGB, or gray without alpha), **16 bpc** when the source has more
// than 8 bits, and reports the space's real ICC bytes. P3 is only the fallback for a space
// that can't back a bitmap context. Quartz contexts are always premultiplied, so a source
// with alpha is reported `Premultiplied` and `prepare` un-premultiplies (at 16 bits when
// the source is deep).

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataGetLength(data: CFDataRef) -> isize;
    fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetColorSpace(image: CGImageRef) -> CGColorSpaceRef;
    fn CGImageGetBitsPerComponent(image: CGImageRef) -> usize;
    fn CGImageGetAlphaInfo(image: CGImageRef) -> u32;
    fn CGColorSpaceGetModel(space: CGColorSpaceRef) -> i32;
    fn CGColorSpaceCopyICCData(space: CGColorSpaceRef) -> CFDataRef;
}

const ALPHA_NONE: u32 = 0; // kCGImageAlphaNone
const ALPHA_NONE_SKIP_LAST: u32 = 5; // kCGImageAlphaNoneSkipLast
const BYTE_ORDER_16_LITTLE: u32 = 1 << 12; // kCGBitmapByteOrder16Little
const MODEL_MONOCHROME: i32 = 0; // kCGColorSpaceModelMonochrome
const MODEL_RGB: i32 = 1; // kCGColorSpaceModelRGB

/// The export decode for anything Image I/O reads (HEIC/AVIF, and the recovery rung).
pub(crate) fn export_imageio(
    bytes: &[u8],
) -> Result<blaze_encode::ExportSource, crate::export::ExportDecodeError> {
    use blaze_encode::{
        AlphaMode, Channels, ColorDesc, ExportSource, Provenance, SampleEncoding, Samples,
    };
    let codec = isobmff_brand(bytes).unwrap_or("image");
    if colr_transfer(bytes).is_some_and(is_hdr_transfer) {
        let (floats, w, h, orient) = unsafe { imageio_decode_hdr(bytes) }
            .ok_or_else(|| DecodeError::Corrupt("Image I/O: HDR decode failed".into()))?;
        let (samples, w, h) =
            crate::export::orient(Samples::F32(floats), w, h, Channels::Rgba, orient);
        return Ok(ExportSource {
            width: w,
            height: h,
            channels: Channels::Rgba,
            samples,
            encoding: SampleEncoding::Linear,
            alpha: AlphaMode::Premultiplied,
            color: ColorDesc::LinearScRgb,
            provenance: Provenance {
                codec,
                path: "imageio-hdr",
                recovered: false,
                raw_preview: false,
            },
        });
    }
    let drawn = unsafe { export_draw(bytes) }
        .ok_or_else(|| DecodeError::Corrupt("Image I/O: export decode failed".into()))?;
    let (samples, w, h) = crate::export::orient(
        drawn.samples,
        drawn.w,
        drawn.h,
        drawn.channels,
        drawn.orientation,
    );
    Ok(ExportSource {
        width: w,
        height: h,
        channels: drawn.channels,
        samples,
        encoding: SampleEncoding::Encoded,
        alpha: if drawn.channels.has_alpha() {
            AlphaMode::Premultiplied
        } else {
            AlphaMode::Straight
        },
        color: ColorDesc::Icc(std::sync::Arc::from(drawn.icc)),
        provenance: Provenance {
            codec,
            path: "imageio-export",
            recovered: false,
            raw_preview: false,
        },
    })
}

struct ExportDraw {
    samples: blaze_encode::Samples,
    w: u32,
    h: u32,
    channels: blaze_encode::Channels,
    icc: Vec<u8>,
    orientation: u32,
}

/// Copy a colour space's ICC profile (`None` when it has none).
unsafe fn space_icc(space: CGColorSpaceRef) -> Option<Vec<u8>> {
    let data = CGColorSpaceCopyICCData(space);
    if data.is_null() {
        return None;
    }
    let len = CFDataGetLength(data);
    let ptr = CFDataGetBytePtr(data);
    let out =
        (len > 0 && !ptr.is_null()).then(|| std::slice::from_raw_parts(ptr, len as usize).to_vec());
    CFRelease(data);
    out
}

/// Draw `img` into a context with `space`, `comps` components (1 = gray, 4 = RGB(A/X)) at
/// 8 or 16 bpc. Returns the samples as native values, or `None` if Quartz refuses the
/// combination.
unsafe fn draw_into(
    img: CGImageRef,
    space: CGColorSpaceRef,
    w: usize,
    h: usize,
    comps: usize,
    deep: bool,
    alpha_info: u32,
) -> Option<blaze_encode::Samples> {
    let count = w.checked_mul(h)?.checked_mul(comps)?;
    let rect = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: w as f64,
            height: h as f64,
        },
    };
    if deep {
        let mut buf = vec![0u16; count];
        let ctx = CGBitmapContextCreate(
            buf.as_mut_ptr() as *mut c_void,
            w,
            h,
            16,
            w.checked_mul(comps * 2)?,
            space,
            alpha_info | BYTE_ORDER_16_LITTLE,
        );
        if ctx.is_null() {
            return None;
        }
        CGContextDrawImage(ctx, rect, img);
        CGContextRelease(ctx);
        // kCGBitmapByteOrder16Little: each sample is little-endian; on every shipping Mac
        // (arm64 / x86_64) that is already native, but stay explicit.
        for s in &mut buf {
            *s = u16::from_le(*s);
        }
        Some(blaze_encode::Samples::U16(buf))
    } else {
        let mut buf = vec![0u8; count];
        let ctx = CGBitmapContextCreate(
            buf.as_mut_ptr() as *mut c_void,
            w,
            h,
            8,
            w.checked_mul(comps)?,
            space,
            alpha_info,
        );
        if ctx.is_null() {
            return None;
        }
        CGContextDrawImage(ctx, rect, img);
        CGContextRelease(ctx);
        Some(blaze_encode::Samples::U8(buf))
    }
}

/// Drop the skipped 4th component of an RGBX buffer.
fn drop_x(samples: blaze_encode::Samples) -> blaze_encode::Samples {
    fn go<T: Copy>(v: Vec<T>) -> Vec<T> {
        v.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
    }
    match samples {
        blaze_encode::Samples::U8(v) => blaze_encode::Samples::U8(go(v)),
        blaze_encode::Samples::U16(v) => blaze_encode::Samples::U16(go(v)),
        blaze_encode::Samples::F32(v) => blaze_encode::Samples::F32(go(v)),
    }
}

unsafe fn export_draw(bytes: &[u8]) -> Option<ExportDraw> {
    use blaze_encode::Channels;
    let (img, orientation) = create_cgimage(bytes, None)?;
    let result = (|| {
        let w = CGImageGetWidth(img);
        let h = CGImageGetHeight(img);
        if w == 0 || h == 0 || common::check_size(w as u64, h as u64, 8).is_err() {
            return None;
        }
        let deep = CGImageGetBitsPerComponent(img) > 8;
        let has_alpha = !matches!(CGImageGetAlphaInfo(img), 0 | 5 | 6);
        let own = CGImageGetColorSpace(img); // get rule — not ours to release
        let model = if own.is_null() {
            -1
        } else {
            CGColorSpaceGetModel(own)
        };

        // 1. Gray without alpha → its own gray space.
        if model == MODEL_MONOCHROME && !has_alpha {
            if let (Some(icc), Some(s)) = (
                space_icc(own),
                draw_into(img, own, w, h, 1, deep, ALPHA_NONE),
            ) {
                return Some(ExportDraw {
                    samples: s,
                    w: w as u32,
                    h: h as u32,
                    channels: Channels::Gray,
                    icc,
                    orientation,
                });
            }
        }
        let alpha_info = if has_alpha {
            ALPHA_PREMULTIPLIED_LAST
        } else {
            ALPHA_NONE_SKIP_LAST
        };
        let channels = if has_alpha {
            Channels::Rgba
        } else {
            Channels::Rgb
        };
        let finish = |s: blaze_encode::Samples, icc: Vec<u8>| ExportDraw {
            samples: if has_alpha { s } else { drop_x(s) },
            w: w as u32,
            h: h as u32,
            channels,
            icc,
            orientation,
        };
        // 2. RGB → its own space.
        if model == MODEL_RGB {
            if let Some(icc) = space_icc(own) {
                if let Some(s) = draw_into(img, own, w, h, 4, deep, alpha_info) {
                    return Some(finish(s, icc));
                }
            }
        }
        // 3. Fallback: Display P3 (still deep when the source is), honestly tagged P3.
        let p3 = CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3);
        if p3.is_null() {
            return None;
        }
        let out = space_icc(p3)
            .and_then(|icc| draw_into(img, p3, w, h, 4, deep, alpha_info).map(|s| finish(s, icc)));
        CGColorSpaceRelease(p3);
        out
    })();
    CGImageRelease(img);
    result
}

// --- Multi-frame (animation) decode ------------------------------------------------
//
// `CGImageSource` decodes an animated GIF/APNG/WebP — *and* an AVIF/HEIC image
// sequence — as N fully-composited frames (it does the dispose/blend), with per-frame
// delays and a loop count in the format property dictionaries. This is the macOS
// backend `blaze_decode::animation` prefers (the only one that can do AV1/HEVC
// sequences). Frames come back **Display-P3, straight-alpha** RGBA8; the caller
// downscales-to-fit and carries the P3→BT.709 transform, like the still HEIC path.

/// One composited animation frame from Image I/O: P3, straight-alpha RGBA8, plus the
/// frame's display duration in seconds (the caller normalizes/clamps it).
pub(crate) struct ImageIoFrame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub delay_secs: f64,
}

/// A decoded image sequence from Image I/O: its frames and the loop count
/// (`0` = infinite, matching every container's convention).
pub(crate) struct ImageIoAnimation {
    pub frames: Vec<ImageIoFrame>,
    pub loop_count: u32,
}

/// Decode up to `max_frames` composited frames of an animated image via Image I/O.
/// `None` if Image I/O can't open it or it has no frames. Panics never escape (no
/// Rust panics here; the FFI either succeeds or returns null, which we handle).
pub(crate) fn decode_animation_frames(bytes: &[u8], max_frames: usize) -> Option<ImageIoAnimation> {
    unsafe { decode_animation_frames_inner(bytes, max_frames) }
}

unsafe fn decode_animation_frames_inner(
    bytes: &[u8],
    max_frames: usize,
) -> Option<ImageIoAnimation> {
    if bytes.is_empty() || max_frames == 0 {
        return None;
    }
    let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
    if data.is_null() {
        return None;
    }
    let src = CGImageSourceCreateWithData(data, std::ptr::null());
    if src.is_null() {
        CFRelease(data);
        return None;
    }
    let result = (|| {
        let count = CGImageSourceGetCount(src);
        if count == 0 {
            return None;
        }
        // Orientation is read once from the container and applied to every frame
        // (sequences are uniformly oriented); usually 1 (a no-op) for GIF/APNG/WebP.
        let orientation = source_orientation(src);
        let loop_count = {
            let cprops = CGImageSourceCopyProperties(src, std::ptr::null());
            let lc = if cprops.is_null() {
                0
            } else {
                container_loop_count(cprops)
            };
            if !cprops.is_null() {
                CFRelease(cprops);
            }
            lc
        };

        let mut frames = Vec::new();
        for i in 0..count.min(max_frames) {
            let img = CGImageSourceCreateImageAtIndex(src, i, std::ptr::null());
            if img.is_null() {
                continue;
            }
            let drawn = draw_cgimage_p3(img);
            CGImageRelease(img);
            let Some((mut buf, w, h)) = drawn else {
                continue;
            };
            // Quartz drew premultiplied; the renderer wants straight alpha (and these
            // formats routinely carry transparency, unlike the opaque still HEICs).
            unpremultiply(&mut buf);
            let (rgba, fw, fh) = if orientation > 1 {
                crate::orientation::apply_orientation_bytes(&buf, w, h, orientation, 4)
            } else {
                (buf, w, h)
            };
            // Per-frame delay (seconds) from whichever format dictionary applies.
            let pprops = CGImageSourceCopyPropertiesAtIndex(src, i, std::ptr::null());
            let delay_secs = if pprops.is_null() {
                0.0
            } else {
                frame_delay_seconds(pprops).unwrap_or(0.0)
            };
            if !pprops.is_null() {
                CFRelease(pprops);
            }
            frames.push(ImageIoFrame {
                rgba,
                width: fw,
                height: fh,
                delay_secs,
            });
        }
        if frames.is_empty() {
            return None;
        }
        Some(ImageIoAnimation { frames, loop_count })
    })();
    CFRelease(src);
    CFRelease(data);
    result
}

/// Convert premultiplied RGBA bytes (what Quartz produces) back to straight alpha.
/// Opaque pixels (`a == 255`) are untouched; fully transparent ones are zeroed.
/// `pub(crate)` so `livephoto.rs` reuses it on its P3-drawn motion frames.
pub(crate) fn unpremultiply(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            let a = a as u16;
            for c in &mut px[0..3] {
                *c = ((*c as u16 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// The known animated-container property dictionaries, each paired with its
/// per-frame Unclamped/clamped delay keys and its loop-count key. We try them in
/// turn since a given file populates exactly one.
unsafe fn format_dicts() -> [(CFStringRef, CFStringRef, CFStringRef, CFStringRef); 4] {
    [
        (
            kCGImagePropertyGIFDictionary,
            kCGImagePropertyGIFUnclampedDelayTime,
            kCGImagePropertyGIFDelayTime,
            kCGImagePropertyGIFLoopCount,
        ),
        (
            kCGImagePropertyPNGDictionary,
            kCGImagePropertyAPNGUnclampedDelayTime,
            kCGImagePropertyAPNGDelayTime,
            kCGImagePropertyAPNGLoopCount,
        ),
        (
            kCGImagePropertyWebPDictionary,
            kCGImagePropertyWebPUnclampedDelayTime,
            kCGImagePropertyWebPDelayTime,
            kCGImagePropertyWebPLoopCount,
        ),
        (
            kCGImagePropertyHEICSDictionary,
            kCGImagePropertyHEICSUnclampedDelayTime,
            kCGImagePropertyHEICSDelayTime,
            kCGImagePropertyHEICSLoopCount,
        ),
    ]
}

/// A frame's delay (seconds) from its per-index properties — the Unclamped value
/// (the encoder's true intent) when present, else the floored one. `None` if no
/// known animated dictionary carries a delay (e.g. an AVIF sequence with none).
unsafe fn frame_delay_seconds(props: CFDictionaryRef) -> Option<f64> {
    for (dict_key, unclamped, clamped, _loop) in format_dicts() {
        let sub = CFDictionaryGetValue(props, dict_key);
        if sub.is_null() {
            continue;
        }
        if let Some(d) =
            cf_dict_get_double(sub, unclamped).or_else(|| cf_dict_get_double(sub, clamped))
        {
            return Some(d);
        }
    }
    None
}

/// The container loop count (`0` = infinite) from whichever animated dictionary the
/// container-level properties carry; `0` if none (treat as loop forever).
unsafe fn container_loop_count(props: CFDictionaryRef) -> u32 {
    for (dict_key, _u, _c, loop_key) in format_dicts() {
        let sub = CFDictionaryGetValue(props, dict_key);
        if sub.is_null() {
            continue;
        }
        if let Some(n) = cf_dict_get_int(sub, loop_key) {
            return n.max(0) as u32;
        }
    }
    0
}

/// Read a CFNumber value out of a CFDictionary as `f64`. `None` if the key is absent
/// or the value isn't a number.
unsafe fn cf_dict_get_double(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
    if dict.is_null() || key.is_null() {
        return None;
    }
    let v = CFDictionaryGetValue(dict, key);
    if v.is_null() {
        return None;
    }
    let mut out: f64 = 0.0;
    CFNumberGetValue(
        v,
        CF_NUMBER_FLOAT64_TYPE,
        &mut out as *mut f64 as *mut c_void,
    )
    .then_some(out)
}

/// The first image's size from its container's properties, decoding no pixels: what a
/// preview checks against its pixel cap before handing the bytes to Image I/O, which decodes
/// whole (task #172). `None` if Image I/O can't open the bytes or doesn't say.
pub(crate) fn dims(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.is_empty() {
        return None;
    }
    // SAFETY: every CF object created here is released before returning; `bytes` outlives the
    // copy CFDataCreate makes of it.
    unsafe {
        let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        if data.is_null() {
            return None;
        }
        let src = CGImageSourceCreateWithData(data, std::ptr::null());
        if src.is_null() {
            CFRelease(data);
            return None;
        }
        let props = CGImageSourceCopyPropertiesAtIndex(src, 0, std::ptr::null());
        let size = (!props.is_null())
            .then(|| {
                let w = cf_dict_get_int(props, kCGImagePropertyPixelWidth)?;
                let h = cf_dict_get_int(props, kCGImagePropertyPixelHeight)?;
                Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
            })
            .flatten();
        if !props.is_null() {
            CFRelease(props);
        }
        CFRelease(src);
        CFRelease(data);
        size
    }
}

/// Read a CFNumber value out of a CFDictionary as `i32`. `None` if the key is absent
/// or the value isn't a number.
unsafe fn cf_dict_get_int(dict: CFDictionaryRef, key: CFStringRef) -> Option<i32> {
    if dict.is_null() || key.is_null() {
        return None;
    }
    let v = CFDictionaryGetValue(dict, key);
    if v.is_null() {
        return None;
    }
    let mut out: i32 = 0;
    CFNumberGetValue(v, CF_NUMBER_INT_TYPE, &mut out as *mut i32 as *mut c_void).then_some(out)
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use blaze_encode::{AlphaMode, Channels, ColorDesc, Samples};

    /// Blaze's own AVIF and HEIC exports read back with their colour: a Display P3 red stays
    /// P3 red in the P3 buffer this decoder fills, where an sRGB red lands at about
    /// (234, 51, 35). AVIF's profile is added by editing ravif's container (`blaze_encode::avif`),
    /// so this is the check that Image I/O honours the edit. Alpha survives too.
    #[test]
    fn blazes_avif_and_heic_exports_keep_their_profile_and_alpha() {
        let p3 = blaze_encode::icc::display_p3_profile();
        let red = |color, alpha: u8| blaze_encode::ExportImage {
            width: 64,
            height: 64,
            channels: Channels::Rgba,
            samples: Samples::U8([255, 0, 0, alpha].repeat(64 * 64)),
            color,
            notes: Vec::new(),
            metadata: Default::default(),
        };
        type Encode = fn(&blaze_encode::ExportImage) -> Vec<u8>;
        let encoders: [(&str, Encode); 2] = [
            ("avif", |i| blaze_encode::avif::encode_avif(i, 90).unwrap()),
            ("heic", |i| blaze_encode::heic::encode_heic(i, 90).unwrap()),
        ];
        for (name, encode) in encoders {
            let centre = |bytes: &[u8]| {
                let d = crate::decode_bytes(bytes, None, false).unwrap();
                let i = ((32 * d.width + 32) * 4) as usize;
                [
                    d.pixels[i],
                    d.pixels[i + 1],
                    d.pixels[i + 2],
                    d.pixels[i + 3],
                ]
            };
            let tagged = centre(&encode(&red(
                blaze_encode::OutputColor::Icc(p3.clone()),
                255,
            )));
            assert!(
                tagged[0] > 245 && tagged[1] < 12 && tagged[2] < 12,
                "{name} P3: {tagged:?}"
            );
            let plain = centre(&encode(&red(blaze_encode::OutputColor::Srgb, 255)));
            assert!(plain[1] > 35 && plain[2] > 20, "{name} sRGB: {plain:?}");
            let see_through = centre(&encode(&red(blaze_encode::OutputColor::Srgb, 64)));
            assert!(
                see_through[3].abs_diff(64) <= 4,
                "{name} alpha: {see_through:?}"
            );
        }
    }

    /// Encode a test image to HEIC (or any `sips` format) with the OS's own encoder — the
    /// fixture is produced independently of the code under test.
    fn sips_convert(png: &[u8], format: &str) -> Option<Vec<u8>> {
        let dir =
            std::env::temp_dir().join(format!("blaze-export-test-{}-{format}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let src = dir.join("in.png");
        let dst = dir.join(format!("out.{format}"));
        std::fs::write(&src, png).ok()?;
        let ok = std::process::Command::new("sips")
            .args(["-s", "format", format])
            .arg(&src)
            .arg("--out")
            .arg(&dst)
            .output()
            .ok()?
            .status
            .success();
        let out = ok.then(|| std::fs::read(&dst).ok()).flatten();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    fn srgb_png(w: u32, h: u32) -> Vec<u8> {
        let mut info = png::Info::with_size(w, h);
        info.color_type = png::ColorType::Rgb;
        info.bit_depth = png::BitDepth::Eight;
        info.srgb = Some(png::SrgbRenderingIntent::Perceptual);
        let mut out = Vec::new();
        {
            let mut wr = png::Encoder::with_info(&mut out, info)
                .unwrap()
                .write_header()
                .unwrap();
            let px: Vec<u8> = (0..w * h)
                .flat_map(|i| [(i * 37) as u8, (i * 11) as u8, 200])
                .collect();
            wr.write_image_data(&px).unwrap();
        }
        out
    }

    #[test]
    fn an_srgb_heic_exports_in_its_own_space_not_p3() {
        let Some(heic) = sips_convert(&srgb_png(16, 8), "heic") else {
            eprintln!("sips unavailable — skipping");
            return;
        };
        let s = export_imageio(&heic).expect("export decode");
        assert_eq!((s.width, s.height), (16, 8));
        assert_eq!(s.channels, Channels::Rgb, "opaque → no alpha channel");
        assert_eq!(s.alpha, AlphaMode::Straight);
        let ColorDesc::Icc(icc) = &s.color else {
            panic!("expected the source ICC")
        };
        // The display path would have tagged everything Display P3; the export keeps sRGB.
        let p = moxcms::ColorProfile::new_from_slice(icc).unwrap();
        let srgb = moxcms::ColorProfile::new_srgb();
        assert!(
            (p.red_colorant.x - srgb.red_colorant.x).abs() < 0.01,
            "sRGB primaries, not P3"
        );
        assert!(matches!(s.samples, Samples::U8(_) | Samples::U16(_)));
    }

    #[test]
    fn a_png_recovered_through_imageio_has_a_real_profile() {
        let s = export_imageio(&srgb_png(4, 4)).expect("Image I/O reads PNG");
        assert!(matches!(s.color, ColorDesc::Icc(_)));
        assert!(s.is_well_formed());
    }
}
