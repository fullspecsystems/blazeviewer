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
//! Bytes in, pixels out: no filesystem, no logging, no global state.

use pb_mesh::{Limits, ModelFormat};

use crate::{dxf, model, thumb, DecodeError, DecodeRequest, DecodedImage, FitBox};

/// The formats a preview surface may ask for. The numbers are the C ABI's (`pb-mac-ffi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PreviewFormat {
    Dxf = 1,
    Dwg = 2,
    ThreeMf = 3,
    Step = 4,
}

impl PreviewFormat {
    /// The format an ABI id names, or `None` for anything off the list.
    pub fn from_id(id: u32) -> Option<PreviewFormat> {
        match id {
            1 => Some(PreviewFormat::Dxf),
            2 => Some(PreviewFormat::Dwg),
            3 => Some(PreviewFormat::ThreeMf),
            4 => Some(PreviewFormat::Step),
            _ => None,
        }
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
        }
    }
}

/// A preview: tightly packed, **premultiplied**, sRGB-encoded RGBA8 (CoreGraphics'
/// `kCGImageAlphaPremultipliedLast`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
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

/// Draw `bytes`, a file of `format`, to fit inside the limits' box.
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
    let fit = FitBox {
        max_width: limits.max_width.max(1),
        max_height: limits.max_height.max(1),
    };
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
    })
    .map_err(classify)?;
    normalize(img, fit).ok_or(PreviewError::Unreadable)
}

/// The fixed error a reader's error becomes. The readers' own text never leaves this module.
fn classify(e: DecodeError) -> PreviewError {
    match e {
        DecodeError::NothingToShow(_) => PreviewError::Empty,
        DecodeError::Corrupt(why)
            if why == dxf::EMPTY || why == pb_mesh::MeshError::Empty.to_string() =>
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
    // drawing sheet is opaque, pb-mesh's rasterizer and the image crate are straight.
    premultiply(&mut rgba);
    Some(PreviewImage {
        width: img.width,
        height: img.height,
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
            "/../pb-mesh/tests/fixtures/box.step"
        );
        std::fs::read(p).expect("pb-mesh's box.step fixture")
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
        ] {
            assert_eq!(PreviewFormat::from_id(id), Some(f));
            assert_eq!(f as u32, id);
        }
        for id in [0, 5, 6, u32::MAX] {
            assert_eq!(PreviewFormat::from_id(id), None);
        }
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
