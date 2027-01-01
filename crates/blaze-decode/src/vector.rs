//! **Vector pictures kept parsed**, so a zoomed view can be redrawn sharp (task #169.5). SVG,
//! DXF and DWG are drawn once at the display fit like any image; zooming past that magnifies
//! those pixels. When the zoom settles, the viewer asks for just the part on screen, drawn at
//! screen resolution, and lays it over the picture. Parsing is the slow part, so the viewer
//! keeps the [`VectorPicture`] between redraws.
//!
//! A region is named in the picture's own UV space as drawn at `base` pixels (its decoded
//! size), so both backends place it exactly where magnifying the picture would.

use std::path::Path;

use crate::{common, DecodeError, DecodedImage};

/// The most pixels one redraw makes: past it, the caller lowers the resolution.
pub const MAX_REGION_PIXELS: u64 = 32 * 1024 * 1024;

/// Whether `ext` (no dot, any case) names a vector picture: drawn per viewport, never held at
/// full resolution, and redrawn sharp when zoomed.
pub fn is_vector_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "svg" | "svgz" | "dxf" | "dwg" | "pdf" | "lbx"
    )
}

/// A parsed SVG, label or CAD drawing (DXF or DWG), ready to draw any region at any size.
pub struct VectorPicture(Kind);

enum Kind {
    Pdf(crate::pdf::Document, u32),
    /// An SVG, or a label laid out as one, and its codec name.
    Svg(resvg::usvg::Tree, &'static str),
    Dxf(crate::dxf::Picture, crate::dxf::Format),
    /// Scene art: no vectors, but drawn from its cells at any size, so it comes through here.
    Scene(crate::scene::ScenePicture),
}

impl VectorPicture {
    pub fn pdf(document: crate::pdf::Document, index: u32) -> Self {
        Self(Kind::Pdf(document, index))
    }

    /// Parse `bytes`, routed by `name`'s extension. Panic-safe like the decoders.
    pub fn open(name: &str, bytes: &[u8]) -> Result<VectorPicture, DecodeError> {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let opened =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match ext.as_str() {
                "pdf" => crate::pdf::Document::open(std::sync::Arc::new(bytes.to_vec()), None)
                    .map(|d| Kind::Pdf(d, 0))
                    .map_err(DecodeError::from),
                "svg" | "svgz" => crate::svg::parse(bytes).map(|t| Kind::Svg(t, "SVG")),
                "lbx" => crate::label::open(bytes).map(|(t, _)| Kind::Svg(t, crate::label::CODEC)),
                _ if crate::scene::is_scene_file(name, bytes) => {
                    crate::scene::ScenePicture::open(name, bytes).map(Kind::Scene)
                }
                ext => match crate::dxf::Format::of(ext) {
                    Some(format) => crate::dxf::open(bytes, format).map(|p| Kind::Dxf(p, format)),
                    None => Err(DecodeError::Unsupported),
                },
            }));
        match opened {
            Ok(kind) => kind.map(VectorPicture),
            Err(_) => Err(DecodeError::Corrupt("vector parse panicked".into())),
        }
    }

    /// The part `uv` (`[u0, v0, u1, v1]`, 0..1) of the picture as decoded at `base` pixels,
    /// drawn at `out` pixels. Panic-safe.
    pub fn render_region(
        &self,
        base: (u32, u32),
        uv: [f32; 4],
        out: (u32, u32),
    ) -> Result<DecodedImage, DecodeError> {
        let valid = uv.iter().all(|v| (0.0..=1.0).contains(v))
            && uv[0] < uv[2]
            && uv[1] < uv[3]
            && base.0 > 0
            && base.1 > 0
            && out.0 > 0
            && out.1 > 0
            && out.0 as u64 * out.1 as u64 <= MAX_REGION_PIXELS;
        if !valid {
            return Err(DecodeError::Corrupt("not a drawable region".into()));
        }
        crate::catch_panics(|| {
            let (rgba, codec) = match &self.0 {
                Kind::Pdf(doc, index) => return doc.region(*index, uv, out),
                Kind::Scene(picture) => return picture.render_region(uv, out),
                Kind::Svg(tree, codec) => (crate::svg::draw(tree, base, uv, out)?, *codec),
                Kind::Dxf(p, format) => (
                    p.render_region(base, uv, out)
                        .map_err(|e| DecodeError::Corrupt(e.into()))?,
                    format.codec(),
                ),
            };
            common::finalize(rgba, out.0, out.1, None, codec, None, false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, FitBox};

    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect x="30" y="0" width="10" height="20" fill="red"/></svg>"#;

    #[test]
    fn vector_extensions_include_pdf_pages() {
        for ext in ["svg", "SVGZ", "dxf", "DXF", "dwg", "DWG", "pdf", "PDF"] {
            assert!(is_vector_extension(ext), "{ext}");
        }
        for ext in ["png", "stl", ""] {
            assert!(!is_vector_extension(ext), "{ext}");
        }
        assert!(matches!(
            VectorPicture::open("a.png", b"x"),
            Err(DecodeError::Unsupported)
        ));
    }

    /// The SVG redrawn whole at its decoded size is the decoded picture, and a zoomed region
    /// puts the red bar's left edge where magnifying would.
    #[test]
    fn an_svg_region_lines_up_with_the_picture() {
        let fit = FitBox {
            max_width: 401,
            max_height: 401,
        };
        let img = decode_named_bytes("bar.svg", SVG, Some(fit), false).unwrap();
        let base = (img.width, img.height);
        let p = VectorPicture::open("bar.svg", SVG).unwrap();
        let whole = p.render_region(base, [0.0, 0.0, 1.0, 1.0], base).unwrap();
        assert_eq!(whole.pixels, img.pixels);
        let first_red = |rgba: &[u8], w: u32| {
            (0..w as usize)
                .find(|&x| rgba[x * 4] > 128 && rgba[x * 4 + 3] > 128)
                .unwrap() as f32
        };
        let edge = first_red(&img.pixels, base.0);
        let zoom = p.render_region(base, [0.5, 0.0, 1.0, 0.5], base).unwrap();
        let got = first_red(&zoom.pixels, base.0);
        let want = (edge - base.0 as f32 * 0.5) * 2.0;
        assert!((got - want).abs() <= 1.0, "edge at {got}, magnified {want}");
    }

    #[test]
    fn bad_regions_are_refused() {
        let p = VectorPicture::open("bar.svg", SVG).unwrap();
        for (uv, out) in [
            ([0.5, 0.0, 0.5, 1.0], (10, 10)),
            ([0.0, 0.0, 1.5, 1.0], (10, 10)),
            ([0.0, 0.0, 1.0, 1.0], (0, 10)),
            ([0.0, 0.0, 1.0, 1.0], (100_000, 100_000)),
        ] {
            assert!(
                p.render_region((40, 20), uv, out).is_err(),
                "{uv:?} {out:?}"
            );
        }
    }
}
