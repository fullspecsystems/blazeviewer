//! Stills for an OS file-preview surface (task #172): the macOS Quick Look extension now, an
//! Explorer preview handler possibly later. Plan: `.taskmaster/docs/quicklook-plan.md` §4.2.
//!
//! Deliberately narrow, because it runs in a process the user didn't open, on files they may
//! only have selected:
//!
//! - **An allow-list of formats, dispatched explicitly.** The caller names the format by id, never
//!   by file name, and each goes straight to its reader. Nothing here reaches the sniff registry,
//!   the OpenSCAD runner, or any reader not on the list.
//! - **Preview-sized limits**, checked before parsing and threaded into the readers. Quick Look
//!   imposes no memory ceiling and no timeout of its own (measured, plan § Handoff), so these are
//!   the only ones.
//! - **One output shape**: premultiplied sRGB RGBA8, whatever the reader returned.
//! - **Fixed, content-free errors**: no reader text leaves this module.
//!
//! Bytes in, pixels out: no filesystem, no logging, no global state. The formats read from a
//! path instead (comics and videos: too big to read whole, and random access is the point) are
//! drawn by `blaze_app_core::file_preview`, which reaches the archive and video readers and hands
//! each page or poster back here, to [`render_page`] or [`from_decoded`].

use blaze_mesh::{Limits, ModelFormat};

use crate::{dxf, model, thumb, DecodeError, DecodeRequest, DecodedImage, FitBox};

/// The formats a preview surface may ask for. The numbers are the C ABI's (`blaze-mac-ffi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PreviewFormat {
    Dxf = 1,
    Dwg = 2,
    ThreeMf = 3,
    Step = 4,
    /// The Quite OK Image format.
    Qoi = 5,
    /// Netpbm: PBM, PGM, PPM (ASCII or binary) and PAM.
    Pnm = 6,
    Farbfeld = 7,
    /// A comic book ZIP (`.cbz`): its first page. Read from a path.
    ComicZip = 8,
    /// A comic book RAR (`.cbr`): its first page. Read from a path.
    ComicRar = 9,
    /// A video's poster frame (MKV, WebM, AVI, WMV…). Read from a path.
    Video = 10,
    /// A Brother P-touch label.
    Label = 11,
}

impl PreviewFormat {
    /// The format an ABI id names, or `None` for anything off the list.
    pub fn from_id(id: u32) -> Option<PreviewFormat> {
        Some(match id {
            1 => PreviewFormat::Dxf,
            2 => PreviewFormat::Dwg,
            3 => PreviewFormat::ThreeMf,
            4 => PreviewFormat::Step,
            5 => PreviewFormat::Qoi,
            6 => PreviewFormat::Pnm,
            7 => PreviewFormat::Farbfeld,
            8 => PreviewFormat::ComicZip,
            9 => PreviewFormat::ComicRar,
            10 => PreviewFormat::Video,
            11 => PreviewFormat::Label,
            _ => return None,
        })
    }

    /// Whether the format is drawn from a path (`blaze_app_core::file_preview`) rather than from
    /// the whole file's bytes ([`render`]).
    pub fn reads_from_path(self) -> bool {
        matches!(
            self,
            PreviewFormat::ComicZip | PreviewFormat::ComicRar | PreviewFormat::Video
        )
    }
}

/// How much a preview may cost.
#[derive(Debug, Clone)]
pub struct PreviewLimits {
    /// Largest input accepted at all; checked before anything is parsed.
    pub max_input_bytes: usize,
    /// The box the picture is drawn to fit, in pixels.
    pub max_width: u32,
    pub max_height: u32,
    /// Triangle, part-size and part-count caps for 3MF and STEP.
    pub mesh: Limits,
    /// The most a DWG may decompress to while it is read.
    pub dwg_max_inflate: usize,
    /// The largest raster decoded at all, in pixels, checked from the header before decoding
    /// (a 20000 x 20000 PBM is 2.5 KB of 1-bit data and 1.6 GB as RGBA).
    pub max_pixels: u64,
}

impl PreviewLimits {
    /// Starting limits for a reply drawn to fit `max_width` x `max_height` pixels. Provisional:
    /// Phase 4 sets them from the corpora (plan §5).
    pub fn for_size(max_width: u32, max_height: u32) -> PreviewLimits {
        PreviewLimits {
            max_input_bytes: 64 << 20,
            max_width: max_width.max(1),
            max_height: max_height.max(1),
            mesh: Limits {
                max_triangles: 3_000_000,
                max_part_bytes: 256 << 20,
                max_parts: 512,
            },
            dwg_max_inflate: 256 << 20,
            max_pixels: 100_000_000,
        }
    }
}

/// How many times its size on tape a label is shown at most. Most tape is 12 mm high, and a preview has room for 280.
const LABEL_ZOOM: f64 = 4.0;

/// A preview: tightly packed, **premultiplied**, sRGB-encoded RGBA8 (CoreGraphics'
/// `kCGImageAlphaPremultipliedLast`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    /// How many of its pixels at least go into a point (1/72 inch) on screen: 2 for one that's as large as it should get,
    /// so it's sharp on a Retina display.
    pub per_point: u32,
    pub rgba: Box<[u8]>,
}

/// Why there is no preview. Fixed and content-free on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewError {
    /// Over a limit: the input, the decompressed size, or the mesh.
    TooLarge,
    /// Not a readable file of the format.
    Unreadable,
    /// Read, but nothing in it to draw.
    Empty,
}

/// Draw `bytes`, a file of `format`, to fit inside the limits' box. The path-read formats
/// ([`PreviewFormat::reads_from_path`]) are `Unreadable` here.
pub fn render(
    format: PreviewFormat,
    bytes: &[u8],
    limits: &PreviewLimits,
) -> Result<PreviewImage, PreviewError> {
    if bytes.len() > limits.max_input_bytes {
        return Err(PreviewError::TooLarge);
    }
    if bytes.is_empty() {
        return Err(PreviewError::Unreadable);
    }
    let fit = fit_of(limits);
    let raster = match format {
        PreviewFormat::Qoi => Some(image::ImageFormat::Qoi),
        PreviewFormat::Pnm => Some(image::ImageFormat::Pnm),
        PreviewFormat::Farbfeld => Some(image::ImageFormat::Farbfeld),
        _ => None,
    };
    if let Some(fmt) = raster {
        check_pixels(header_dims(bytes, Some(fmt)), limits)?;
        let img =
            crate::catch_panics(|| crate::image_backend::decode_format(bytes, fmt, Some(fit)))
                .map_err(classify)?;
        return normalize(img, fit).ok_or(PreviewError::Unreadable);
    }
    if format.reads_from_path() {
        return Err(PreviewError::Unreadable);
    }
    let req = DecodeRequest {
        bytes,
        fit: Some(fit),
        // One reply, no refinement ladder: a DWG's saved picture (a few hundred pixels wide)
        // would be the final preview, so always draw the drawing.
        allow_preview: false,
    };
    let img = crate::catch_panics(|| match format {
        PreviewFormat::Dxf => dxf::decode_capped(&req, dxf::Format::Dxf, limits.dwg_max_inflate),
        PreviewFormat::Dwg => dxf::decode_capped(&req, dxf::Format::Dwg, limits.dwg_max_inflate),
        PreviewFormat::ThreeMf => {
            model::decode_model_with(ModelFormat::ThreeMf, &req, &limits.mesh)
        }
        PreviewFormat::Step => model::decode_model_with(ModelFormat::Step, &req, &limits.mesh),
        PreviewFormat::Label => crate::label::decode_at_most(&req, LABEL_ZOOM * 2.0),
        // Handled above.
        PreviewFormat::Qoi
        | PreviewFormat::Pnm
        | PreviewFormat::Farbfeld
        | PreviewFormat::ComicZip
        | PreviewFormat::ComicRar
        | PreviewFormat::Video => Err(DecodeError::Unsupported),
    })
    .map_err(classify)?;
    let mut img = normalize(img, fit).ok_or(PreviewError::Unreadable)?;
    if format == PreviewFormat::Label {
        img.per_point = 2;
    }
    Ok(img)
}

/// The extensions a comic page may have. Anything else in the archive (text, `.scad`, a model,
/// a nested archive) is never a page, so it never reaches a reader this module doesn't allow.
const PAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "bmp", "tif", "tiff", "jxl", "avif",
    "heic", "heif",
];

/// Whether an archive entry's extension (no dot, any case) can be a comic page.
pub fn is_page_extension(ext: &str) -> bool {
    PAGE_EXTENSIONS.iter().any(|p| p.eq_ignore_ascii_case(ext))
}

/// Draw one comic page: `bytes` of an archive entry called `name`, which must have a page
/// extension ([`is_page_extension`]).
pub fn render_page(
    name: &str,
    bytes: &[u8],
    limits: &PreviewLimits,
) -> Result<PreviewImage, PreviewError> {
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if !is_page_extension(ext) {
        return Err(PreviewError::Unreadable);
    }
    if bytes.len() > limits.max_input_bytes {
        return Err(PreviewError::TooLarge);
    }
    if bytes.is_empty() {
        return Err(PreviewError::Unreadable);
    }
    check_pixels(page_dims(ext, bytes), limits)?;
    let fit = fit_of(limits);
    // Past the extension routes (RAW, SVG, DXF, OpenSCAD, models), none of which a page
    // extension reaches, to the image decoders' content sniff.
    let img = crate::decode_named_bytes(name, bytes, Some(fit), false).map_err(classify)?;
    normalize(img, fit).ok_or(PreviewError::Unreadable)
}

/// A decoded still from another reader (a video's poster frame), normalized like the rest.
pub fn from_decoded(
    img: DecodedImage,
    limits: &PreviewLimits,
) -> Result<PreviewImage, PreviewError> {
    normalize(img, fit_of(limits)).ok_or(PreviewError::Unreadable)
}

/// The fixed error for a reader's error, for callers outside this module.
pub fn error_for(e: DecodeError) -> PreviewError {
    classify(e)
}

fn fit_of(limits: &PreviewLimits) -> FitBox {
    FitBox {
        max_width: limits.max_width.max(1),
        max_height: limits.max_height.max(1),
    }
}

/// A raster's size from its header, when the `image` crate knows the format (`None` guesses).
fn header_dims(bytes: &[u8], fmt: Option<image::ImageFormat>) -> Option<(u32, u32)> {
    let cursor = std::io::Cursor::new(bytes);
    let reader = match fmt {
        Some(f) => image::ImageReader::with_format(cursor, f),
        None => image::ImageReader::new(cursor).with_guessed_format().ok()?,
    };
    reader.into_dimensions().ok()
}

/// A page's size from its header, by the reader that would decode it: `image` for the formats
/// it reads, jxl-oxide for JPEG XL, Image I/O for AVIF and HEIC on macOS (the only platform
/// that previews them; elsewhere such a page is refused).
fn page_dims(ext: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    if let Some(dims) = header_dims(bytes, None) {
        return Some(dims);
    }
    match ext.to_ascii_lowercase().as_str() {
        "jxl" => crate::jxl::dims(bytes),
        #[cfg(target_os = "macos")]
        "avif" | "heic" | "heif" => crate::imageio::dims(bytes),
        _ => None,
    }
}

/// How wide and how high a picture is, as it's shown, from the beginning of its file. `None` also for RAW, whose header can mean the preview in it.
pub fn shown_size(ext: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    if crate::raw::is_raw_extension(ext) {
        return None;
    }
    let (w, h) = match bytes.starts_with(b"\xff\xd8") {
        true => crate::jpeg_sof_dims(bytes)?,
        false => page_dims(ext, bytes)?,
    };
    match crate::exif_orientation(bytes) {
        5..=8 => Some((h, w)),
        _ => Some((w, h)),
    }
}

/// Refuse a raster over the pixel cap, or one whose size can't be read: the cap is checked
/// before every decode, never skipped (a reader that can't say how big a picture is would
/// decode it whole).
fn check_pixels(dims: Option<(u32, u32)>, limits: &PreviewLimits) -> Result<(), PreviewError> {
    match dims {
        None => Err(PreviewError::Unreadable),
        Some((w, h)) if u64::from(w) * u64::from(h) > limits.max_pixels => {
            Err(PreviewError::TooLarge)
        }
        Some(_) => Ok(()),
    }
}

/// The fixed error a reader's error becomes. The readers' own text never leaves this module.
fn classify(e: DecodeError) -> PreviewError {
    match e {
        DecodeError::NothingToShow(_) => PreviewError::Empty,
        DecodeError::Corrupt(why)
            if why == dxf::EMPTY || why == blaze_mesh::MeshError::Empty.to_string() =>
        {
            PreviewError::Empty
        }
        DecodeError::Corrupt(why) if why.contains("too large") => PreviewError::TooLarge,
        DecodeError::Corrupt(_) | DecodeError::Unsupported => PreviewError::Unreadable,
    }
}

/// Whatever the reader returned (straight or premultiplied is settled per format below; sRGB,
/// tagged or HDR), as premultiplied sRGB RGBA8 within `fit`. Colour goes through the thumbnail
/// path's CPU bake (the shader's TRC + matrix, or the HDR tone-map), never relabelled.
fn normalize(img: DecodedImage, fit: FitBox) -> Option<PreviewImage> {
    let img = thumb::derive_thumbnail(img, fit.max_width.max(fit.max_height))?;
    let mut rgba = img.pixels;
    // Every reader on the list returns straight alpha (`PixelFormat::Rgba8`'s contract): the
    // drawing sheet is opaque, blaze-mesh's rasterizer and the image crate are straight.
    premultiply(&mut rgba);
    Some(PreviewImage {
        width: img.width,
        height: img.height,
        per_point: 1,
        rgba: rgba.into_boxed_slice(),
    })
}

/// Premultiply straight-alpha RGBA8 in place, rounding to nearest.
fn premultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = u16::from(p[3]);
        if a == 255 {
            continue;
        }
        for c in &mut p[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(w: u32, h: u32) -> PreviewLimits {
        PreviewLimits::for_size(w, h)
    }

    /// One red line, 40 x 20 units.
    fn dxf_line() -> Vec<u8> {
        dxf_with(&[
            (0, "LINE"),
            (8, "0"),
            (62, "1"),
            (10, "0"),
            (20, "0"),
            (30, "0"),
            (11, "40"),
            (21, "20"),
            (31, "0"),
        ])
    }

    fn dxf_with(entities: &[(i32, &str)]) -> Vec<u8> {
        let mut s = String::new();
        let mut put = |c: i32, v: &str| s.push_str(&format!("{c:>3}\n{v}\n"));
        put(0, "SECTION");
        put(2, "ENTITIES");
        for &(c, v) in entities {
            put(c, v);
        }
        put(0, "ENDSEC");
        put(0, "EOF");
        s.into_bytes()
    }

    fn step_box() -> Vec<u8> {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../blaze-mesh/tests/fixtures/box.step"
        );
        std::fs::read(p).expect("blaze-mesh's box.step fixture")
    }

    /// A tetrahedron as a minimal 3MF package.
    fn tetra_3mf() -> Vec<u8> {
        use std::io::Write;
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
        let model = r#"<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="1" type="model"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles></mesh></object></resources><build><item objectid="1"/></build></model>"#;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (n, d) in [("_rels/.rels", rels), ("3D/3dmodel.model", model)] {
                z.start_file(n, o).unwrap();
                z.write_all(d.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn assert_well_formed(img: &PreviewImage, max_w: u32, max_h: u32) {
        assert!(
            img.width >= 1 && img.width <= max_w,
            "width {} within {max_w}",
            img.width
        );
        assert!(
            img.height >= 1 && img.height <= max_h,
            "height {} within {max_h}",
            img.height
        );
        assert_eq!(img.rgba.len(), img.width as usize * img.height as usize * 4);
        for p in img.rgba.chunks_exact(4) {
            assert!(
                p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                "premultiplied: {p:?}"
            );
        }
    }

    #[test]
    fn ids_name_the_allow_list_and_nothing_else() {
        for (id, f) in [
            (1, PreviewFormat::Dxf),
            (2, PreviewFormat::Dwg),
            (3, PreviewFormat::ThreeMf),
            (4, PreviewFormat::Step),
            (5, PreviewFormat::Qoi),
            (6, PreviewFormat::Pnm),
            (7, PreviewFormat::Farbfeld),
            (8, PreviewFormat::ComicZip),
            (9, PreviewFormat::ComicRar),
            (10, PreviewFormat::Video),
            (11, PreviewFormat::Label),
        ] {
            assert_eq!(PreviewFormat::from_id(id), Some(f));
            assert_eq!(f as u32, id);
        }
        for id in [0, 12, 13, u32::MAX] {
            assert_eq!(PreviewFormat::from_id(id), None);
        }
    }

    /// A label comes out opaque, on its paper, within the box.
    #[test]
    fn a_label_draws_on_its_paper() {
        let img = render(
            PreviewFormat::Label,
            &crate::label::tests::label(""),
            &limits(400, 300),
        );
        let img = img.expect("draws");
        assert_eq!((img.width, img.height), (400, 200));
        assert!(img.rgba.chunks(4).all(|p| p[3] == 255));
        assert_eq!(
            render(PreviewFormat::Label, b"hello", &limits(400, 300)),
            Err(PreviewError::Unreadable)
        );
    }

    /// The owner, 2026-12-28: "quickview makes the tiny labels hilariously tall". This one is 100 x 50 points on tape.
    #[test]
    fn a_label_is_at_most_four_times_as_large_as_on_tape() {
        let size = |max_w, max_h| {
            let label = crate::label::tests::label("");
            let img = render(PreviewFormat::Label, &label, &limits(max_w, max_h)).unwrap();
            assert_eq!(img.per_point, 2);
            (img.width, img.height)
        };
        assert_eq!(size(2560, 1600), (800, 400), "400 x 200 points");
        // A long one is held back by the box, as before.
        assert_eq!(size(600, 1600), (600, 300));
        // Nothing else has a size of its own.
        let png = render(
            PreviewFormat::Qoi,
            &raster(image::ImageFormat::Qoi),
            &limits(99, 99),
        );
        assert_eq!(png.unwrap().per_point, 1);
    }

    /// A 4 x 3 picture, opaque red except one half-transparent green pixel, in `fmt`.
    fn raster(fmt: image::ImageFormat) -> Vec<u8> {
        if fmt == image::ImageFormat::Farbfeld {
            // farbfeld is 16-bit big-endian RGBA after a 16-byte header; the encoder takes no
            // RGBA8, so write it by hand.
            let mut out = b"farbfeld".to_vec();
            out.extend_from_slice(&4u32.to_be_bytes());
            out.extend_from_slice(&3u32.to_be_bytes());
            for i in 0..12 {
                let px: [u16; 4] = if i == 5 {
                    [0, 0xFFFF, 0, 0x8080]
                } else {
                    [0xFFFF, 0, 0, 0xFFFF]
                };
                px.iter()
                    .for_each(|c| out.extend_from_slice(&c.to_be_bytes()));
            }
            return out;
        }
        let mut img = image::RgbaImage::from_pixel(4, 3, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 1, image::Rgba([0, 255, 0, 128]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, fmt)
            .expect("encodes");
        out.into_inner()
    }

    #[test]
    fn qoi_pnm_and_farbfeld_render_premultiplied() {
        for (f, fmt) in [
            (PreviewFormat::Qoi, image::ImageFormat::Qoi),
            (PreviewFormat::Farbfeld, image::ImageFormat::Farbfeld),
        ] {
            let img = render(f, &raster(fmt), &limits(64, 64)).expect("renders");
            assert_well_formed(&img, 64, 64);
            assert_eq!(&img.rgba[..4], &[255, 0, 0, 255], "{f:?}: red corner");
            assert!(
                img.rgba.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255),
                "{f:?}: the half-transparent pixel survives"
            );
        }
        // PNM: binary PPM from the encoder, plus hand-written ASCII PBM and an RGBA PAM.
        let ppm = {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                3,
                2,
                image::Rgb([0, 0, 255]),
            ))
            .write_to(&mut out, image::ImageFormat::Pnm)
            .unwrap();
            out.into_inner()
        };
        let pbm = b"P1\n2 2\n1 0\n0 1\n".to_vec();
        let mut pam =
            b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
        pam.extend_from_slice(&[10, 20, 30, 255, 200, 100, 0, 0]);
        for bytes in [ppm, pbm, pam] {
            let img = render(PreviewFormat::Pnm, &bytes, &limits(64, 64)).expect("renders");
            assert_well_formed(&img, 64, 64);
        }
    }

    #[test]
    fn a_huge_raster_is_refused_from_its_header() {
        // 20000 x 20000 at one bit per pixel: tiny on disk, 1.6 GB decoded. No data needed.
        let pbm = b"P4\n20000 20000\n".to_vec();
        assert_eq!(
            render(PreviewFormat::Pnm, &pbm, &limits(64, 64)),
            Err(PreviewError::TooLarge)
        );
        let mut l = limits(64, 64);
        l.max_pixels = 11;
        assert_eq!(
            render(PreviewFormat::Qoi, &raster(image::ImageFormat::Qoi), &l),
            Err(PreviewError::TooLarge),
            "4 x 3 is over an 11-pixel cap"
        );
    }

    #[test]
    fn path_formats_are_not_read_from_bytes() {
        for f in [
            PreviewFormat::ComicZip,
            PreviewFormat::ComicRar,
            PreviewFormat::Video,
        ] {
            assert!(f.reads_from_path());
            assert_eq!(
                render(f, &raster(image::ImageFormat::Png), &limits(64, 64)),
                Err(PreviewError::Unreadable)
            );
        }
        assert!(!PreviewFormat::Qoi.reads_from_path());
    }

    #[test]
    fn a_comic_page_renders_by_its_extension_and_nothing_else_does() {
        let png = raster(image::ImageFormat::Png);
        let img = render_page("issue/01.PNG", &png, &limits(64, 64)).expect("a page");
        assert_well_formed(&img, 64, 64);
        // Never a page, whatever the bytes: the OpenSCAD runner, models and text stay out.
        for name in ["design.scad", "part.stl", "notes.txt", "noext", "inner.cbz"] {
            assert_eq!(
                render_page(name, &png, &limits(64, 64)),
                Err(PreviewError::Unreadable),
                "{name}"
            );
        }
        assert!(is_page_extension("JPG") && is_page_extension("webp"));
        assert!(!is_page_extension("scad") && !is_page_extension(""));
    }

    #[test]
    fn a_comic_page_obeys_the_caps() {
        let png = raster(image::ImageFormat::Png);
        let mut l = limits(64, 64);
        l.max_pixels = 11;
        assert_eq!(render_page("p.png", &png, &l), Err(PreviewError::TooLarge));
        let mut l = limits(64, 64);
        l.max_input_bytes = 8;
        assert_eq!(render_page("p.png", &png, &l), Err(PreviewError::TooLarge));
        assert_eq!(
            render_page("p.jpg", b"not a jpeg", &limits(64, 64)),
            Err(PreviewError::Unreadable)
        );
    }

    #[test]
    fn every_page_format_is_held_to_the_pixel_cap() {
        // The cap is checked against the size the page's own reader would decode, before it
        // decodes: `image` can't read a JXL, AVIF or HEIC header, and an unknown size must not
        // slip past (task #172 review). The fixtures are a few hundred pixels across.
        let fixture = |p: &str| {
            std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures")
                    .join(p),
            )
            .expect("fixture")
        };
        let mut pages = vec![("p.jxl", fixture("jxl/srgb-lossy.jxl"))];
        if cfg!(target_os = "macos") {
            pages.push(("p.avif", fixture("hdr/pq-card.avif")));
            pages.push(("p.heic", fixture("hdr/hlg-card.heic")));
        }
        for (name, bytes) in &pages {
            let mut tight = limits(64, 64);
            tight.max_pixels = 100;
            assert_eq!(
                render_page(name, bytes, &tight).err(),
                Some(PreviewError::TooLarge),
                "{name}"
            );
            assert!(render_page(name, bytes, &limits(64, 64)).is_ok(), "{name}");
        }
        // A page whose size can't be read is never drawn.
        assert_eq!(
            render_page("p.jxl", &[0xFF, 0x0A, 1, 2, 3], &limits(64, 64)),
            Err(PreviewError::Unreadable)
        );
    }

    #[test]
    fn a_dxf_draws_within_the_box_on_the_opaque_sheet() {
        let img = render(PreviewFormat::Dxf, &dxf_line(), &limits(400, 300)).expect("draws");
        assert_well_formed(&img, 400, 300);
        assert_eq!(
            &img.rgba[..4],
            &[33, 40, 48, 255],
            "the corner is the dark sheet"
        );
        let red = img
            .rgba
            .chunks_exact(4)
            .filter(|p| p[0] > p[1].saturating_add(60))
            .count();
        assert!(red > 50, "the red line is drawn ({red} px)");
    }

    #[test]
    fn a_step_part_renders_on_a_transparent_background() {
        let img = render(PreviewFormat::Step, &step_box(), &limits(320, 240)).expect("renders");
        assert_well_formed(&img, 320, 240);
        assert_eq!(&img.rgba[..4], &[0, 0, 0, 0], "transparent around the part");
        assert!(
            img.rgba.chunks_exact(4).any(|p| p[3] == 255),
            "the part is drawn"
        );
    }

    #[test]
    fn a_3mf_renders() {
        let img = render(PreviewFormat::ThreeMf, &tetra_3mf(), &limits(256, 256)).expect("renders");
        assert_well_formed(&img, 256, 256);
        assert!(
            img.rgba.chunks_exact(4).any(|p| p[3] == 255),
            "the tetrahedron is drawn"
        );
    }

    #[test]
    fn input_over_the_cap_is_refused_before_parsing() {
        let mut l = limits(100, 100);
        l.max_input_bytes = 16;
        assert_eq!(
            render(PreviewFormat::Dxf, &dxf_line(), &l),
            Err(PreviewError::TooLarge)
        );
        assert_eq!(
            render(PreviewFormat::Step, &step_box(), &l),
            Err(PreviewError::TooLarge)
        );
    }

    #[test]
    fn the_mesh_limits_reach_the_reader() {
        let mut l = limits(100, 100);
        l.mesh.max_triangles = 1;
        assert_eq!(
            render(PreviewFormat::Step, &step_box(), &l),
            Err(PreviewError::TooLarge)
        );
        assert_eq!(
            render(PreviewFormat::ThreeMf, &tetra_3mf(), &l),
            Err(PreviewError::TooLarge)
        );
    }

    #[test]
    fn a_drawing_with_nothing_to_draw_is_empty() {
        let none = dxf_with(&[]);
        assert_eq!(
            render(PreviewFormat::Dxf, &none, &limits(100, 100)),
            Err(PreviewError::Empty)
        );
    }

    #[test]
    fn garbage_is_a_fixed_error_for_every_format_never_a_panic() {
        for f in [
            PreviewFormat::Dxf,
            PreviewFormat::Dwg,
            PreviewFormat::ThreeMf,
            PreviewFormat::Step,
        ] {
            for bytes in [
                &b""[..],
                b"garbage",
                b"AC1032\0\0\0\0\0\0\0\0",
                b"PK\x03\x04junk",
            ] {
                let r = render(f, bytes, &limits(64, 64));
                assert!(
                    matches!(r, Err(PreviewError::Unreadable | PreviewError::Empty)),
                    "{f:?} on {bytes:?}: {r:?}"
                );
            }
        }
    }

    #[test]
    fn premultiply_rounds_to_nearest_and_leaves_opaque_alone() {
        let mut px = [255, 128, 0, 128, 10, 20, 30, 255, 200, 200, 200, 0];
        premultiply(&mut px);
        assert_eq!(px, [128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
    }
}
