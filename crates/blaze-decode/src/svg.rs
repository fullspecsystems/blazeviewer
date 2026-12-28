//! SVG backend: `resvg` / `usvg` / `tiny-skia` (pure Rust).
//!
//! Vector, so we rasterize straight to the on-screen size (crisp at any zoom,
//! unlike a raster downscale): scale the SVG to fit the display box, render, then
//! hand straight RGBA8 to the renderer — no separate decode-to-fit pass.
//! Routed by file extension (SVG is XML text, not magic-sniffable), so
//! [`ImageDecoder::can_decode`] returns false. Built with resvg's default
//! text features off, so SVG `<text>` without an embedded font may not render. Paths,
//! shapes and the pictures inside the file do.

use std::borrow::Cow;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

use flate2::read::GzDecoder;
use resvg::{tiny_skia, usvg};

use crate::{common, DecodeError, DecodeRequest, DecodedImage, ImageDecoder};

/// Upper bound on the rasterization scale, so a tiny SVG asked to fill a huge
/// display can't allocate an absurd pixmap.
const MAX_SCALE: f32 = 64.0;

/// The most pixels an SVG is drawn at when nothing asks for a size.
const MAX_NATURAL_PIXELS: f64 = 100_000_000.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct SvgDecoder;

impl ImageDecoder for SvgDecoder {
    fn can_decode(&self, _bytes: &[u8]) -> bool {
        false // routed by extension in `decode_image_file`, not by content sniff
    }

    fn decode(&self, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
        draw_whole(&parse(req.bytes)?, req.fit, 1.0, "SVG")
    }

    fn name(&self) -> &'static str {
        "resvg"
    }
}

/// The whole picture at the display size (vector upscales crisply), or at `natural` times its own size when no fit box
/// is given. A drawing may say it is a kilometre wide.
pub(crate) fn draw_whole(
    tree: &usvg::Tree,
    fit: Option<crate::FitBox>,
    natural: f32,
    codec: &'static str,
) -> Result<DecodedImage, DecodeError> {
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    if sw <= 0.0 || sh <= 0.0 {
        return Err(DecodeError::Corrupt("svg has zero size".into()));
    }
    let scale = match fit {
        Some(f) => (f.max_width as f32 / sw)
            .min(f.max_height as f32 / sh)
            .min(MAX_SCALE),
        None => ((MAX_NATURAL_PIXELS / (f64::from(sw) * f64::from(sh))).sqrt() as f32).min(natural),
    };
    let tw = (sw * scale).round().max(1.0) as u32;
    let th = (sh * scale).round().max(1.0) as u32;

    // Stretched to exactly the rounded pixel size (a fraction of a pixel per axis), so a
    // region redrawn sharp from `(tw, th)` alone lines up with it (task #169.5).
    let rgba = draw(tree, (tw, th), [0.0, 0.0, 1.0, 1.0], (tw, th))?;
    common::finalize(rgba, tw, th, None, codec, None, false)
}

/// The most attributes an element may have. The XML reader compares each with all the others of its element, so a million of
/// them would take hours. The most that a program for drawings writes is a few dozen.
const MAX_ATTRIBUTES: usize = 5_000;

fn has_too_many_attributes(xml: &[u8]) -> bool {
    let mut rest = xml;
    while let Some(at) = rest.iter().position(|&b| b == b'<') {
        rest = &rest[at..];
        let aside: [(&[u8], &[u8]); 3] =
            [(b"<!--", b"-->"), (b"<![CDATA[", b"]]>"), (b"<?", b"?>")];
        if let Some((from, to)) = aside.into_iter().find(|(from, _)| rest.starts_with(from)) {
            let end = rest[from.len()..].windows(to.len()).position(|w| w == to);
            rest = end.map_or(&[], |end| &rest[from.len() + end + to.len()..]);
            continue;
        }
        // An entity is text in quotes, and there can be elements in it.
        let entity = rest.starts_with(b"<!");
        let (mut quote, mut count, mut end) = (None, 0, rest.len());
        for (i, &b) in rest.iter().enumerate() {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => count += usize::from(entity && b == b'='),
                None if b == b'>' => {
                    end = i;
                    break;
                }
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None => count += usize::from(b == b'='),
            }
        }
        if count > MAX_ATTRIBUTES {
            return true;
        }
        rest = &rest[end..];
    }
    false
}

/// Parse SVG or SVGZ `bytes`.
pub(crate) fn parse(bytes: &[u8]) -> Result<usvg::Tree, DecodeError> {
    let bytes = svg_bytes(bytes)?;
    if has_too_many_attributes(&bytes) {
        return Err(DecodeError::Corrupt(
            "svg element with too many attributes".into(),
        ));
    }
    let options = usvg::Options {
        image_href_resolver: pictures_inside(),
        ..Default::default()
    };
    usvg::Tree::from_data(bytes.as_ref(), &options).map_err(|e| DecodeError::Corrupt(e.to_string()))
}

/// The most pixels all the pictures inside one SVG may have together, repeats included: each is decoded for itself, and
/// again whenever the drawing is.
const MAX_PICTURE_PIXELS: u64 = 100_000_000;

/// How many SVGs may be inside one another. Each is read by a call inside the one around it.
const MAX_NESTED: usize = 4;

/// Opens what an SVG has inside it. A picture past a limit is left out, and the rest shows.
///
/// One named by path never is: a picture must not make us open other files, or a share on someone else's server.
fn pictures_inside() -> usvg::ImageHrefResolver<'static> {
    let open = usvg::ImageHrefResolver::default_data_resolver();
    let pixels = AtomicU64::new(MAX_PICTURE_PIXELS);
    let unpacked = AtomicU64::new(MAX_SVG_BYTES);
    let depth = AtomicUsize::new(0);
    let spend = |from: &AtomicU64, n: u64| {
        from.fetch_update(Relaxed, Relaxed, |left| left.checked_sub(n))
            .ok()
    };
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, options| {
            // usvg would unpack an SVGZ to whatever it claims.
            let data = match inflate(&data, unpacked.load(Relaxed)).ok()? {
                Cow::Owned(svg) => {
                    spend(&unpacked, svg.len() as u64)?;
                    Arc::new(svg)
                }
                Cow::Borrowed(_) => data,
            };
            if depth.load(Relaxed) == MAX_NESTED {
                return None;
            }
            depth.fetch_add(1, Relaxed);
            let kind = open(mime, data, options);
            depth.fetch_sub(1, Relaxed);
            let kind = kind?;
            use usvg::ImageKind as K;
            if let K::PNG(file) | K::JPEG(file) | K::GIF(file) | K::WEBP(file) = &kind {
                let reader = image::ImageReader::new(Cursor::new(file.as_slice()))
                    .with_guessed_format()
                    .ok()?;
                let (w, h) = reader.into_dimensions().ok()?;
                spend(&pixels, u64::from(w) * u64::from(h))?;
            }
            Some(kind)
        }),
        resolve_string: Box::new(|_, _| None),
    }
}

/// The part `uv` (`[u0, v0, u1, v1]`) of the picture as drawn at `base` pixels, drawn at
/// `out` pixels: straight RGBA8. `uv` = the whole picture and `out` = `base` is the picture
/// itself.
pub(crate) fn draw(
    tree: &usvg::Tree,
    base: (u32, u32),
    uv: [f32; 4],
    out: (u32, u32),
) -> Result<Vec<u8>, DecodeError> {
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    let (bw, bh) = (base.0 as f32, base.1 as f32);
    let (uw, vh) = ((uv[2] - uv[0]) * bw, (uv[3] - uv[1]) * bh);
    if sw <= 0.0 || sh <= 0.0 || uw.is_nan() || uw <= 0.0 || vh.is_nan() || vh <= 0.0 {
        return Err(DecodeError::Corrupt("svg region is empty".into()));
    }
    let (kx, ky) = (out.0 as f32 / uw, out.1 as f32 / vh);
    let mut pixmap = tiny_skia::Pixmap::new(out.0, out.1)
        .ok_or_else(|| DecodeError::Corrupt("svg pixmap alloc failed".into()))?;
    let transform = tiny_skia::Transform::from_row(
        bw / sw * kx,
        0.0,
        0.0,
        bh / sh * ky,
        -uv[0] * bw * kx,
        -uv[1] * bh * ky,
    );
    if !Tiles::fit(tree, transform) {
        return Err(DecodeError::Corrupt("svg pattern is too large".into()));
    }
    resvg::render(tree, transform, &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; the renderer's alpha blend expects straight RGBA,
    // so demultiply on handoff instead of baking in black.
    Ok(pixmap.take_demultiplied())
}

/// What the tiles of all patterns come to when a drawing is drawn. resvg makes a picture of a tile for each shape that's
/// filled with it, as large as the file says, and asks for the memory without a limit.
struct Tiles {
    pixels: f64,
    nodes: u32,
}

impl Tiles {
    /// One tile. It's as much as the largest picture we'd draw.
    const LARGEST: f64 = MAX_NATURAL_PIXELS;
    /// All of them, which takes seconds. They aren't there at the same time.
    const ALL: f64 = 40.0 * Self::LARGEST;

    fn fit(tree: &usvg::Tree, transform: tiny_skia::Transform) -> bool {
        let mut tiles = Tiles {
            pixels: 0.0,
            nodes: 10_000_000, // patterns can be in patterns, over and over
        };
        tiles.group(tree.root(), transform)
    }

    fn group(&mut self, group: &usvg::Group, transform: tiny_skia::Transform) -> bool {
        group.children().iter().all(|node| {
            self.nodes = self.nodes.saturating_sub(1);
            if self.nodes == 0 {
                return false;
            }
            let transform = match node {
                usvg::Node::Group(g) => transform.pre_concat(g.transform()),
                _ => transform,
            };
            if let usvg::Node::Path(path) = node {
                let fill = path.fill().map(|f| f.paint());
                let paints = [fill, path.stroke().map(|s| s.paint())];
                return paints.into_iter().flatten().all(|paint| match paint {
                    usvg::Paint::Pattern(pattern) => self.tile(pattern, transform),
                    _ => true,
                });
            }
            let inside = match node {
                usvg::Node::Group(g) => self.group(g, transform),
                _ => true,
            };
            // Masks, pictures that are drawings themselves, and text.
            let mut others = true;
            node.subroots(|root| others = others && self.group(root, transform));
            inside && others
        })
    }

    fn tile(&mut self, pattern: &usvg::Pattern, transform: tiny_skia::Transform) -> bool {
        let (sx, sy) = transform.pre_concat(pattern.transform()).get_scale();
        let (w, h) = (pattern.rect().width() * sx, pattern.rect().height() * sy);
        let pixels = f64::from(w) * f64::from(h);
        self.pixels += pixels;
        // Written so that something that's no number doesn't fit.
        pixels <= Self::LARGEST
            && self.pixels <= Self::ALL
            && self.group(pattern.root(), tiny_skia::Transform::from_scale(sx, sy))
    }
}

/// Cap on an SVGZ's inflated size. SVGZ is gzip, so a tiny file can claim to expand to
/// gigabytes (a decompression bomb); a real SVG is vector text, far smaller than this.
const MAX_SVG_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB

fn svg_bytes(bytes: &[u8]) -> Result<Cow<'_, [u8]>, DecodeError> {
    inflate(bytes, MAX_SVG_BYTES)
}

/// `bytes` unpacked if they are gzip, and no more than `limit` of them.
fn inflate(bytes: &[u8], limit: u64) -> Result<Cow<'_, [u8]>, DecodeError> {
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        // Bound the inflate: read at most one byte past the cap, then reject if we hit it,
        // so a bomb can't exhaust memory before resvg ever parses it.
        GzDecoder::new(bytes)
            .take(limit + 1)
            .read_to_end(&mut out)
            .map_err(|e| DecodeError::Corrupt(format!("svgz inflate failed: {e}")))?;
        if out.len() as u64 > limit {
            return Err(DecodeError::Corrupt(
                "svgz inflates beyond the size limit".into(),
            ));
        }
        Ok(Cow::Owned(out))
    } else {
        Ok(Cow::Borrowed(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(bytes: &[u8]) -> DecodeRequest<'_> {
        DecodeRequest {
            bytes,
            fit: None,
            allow_preview: false,
        }
    }

    #[test]
    fn svgz_bytes_are_inflated_before_parse() {
        use std::io::Write;

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="7"><rect width="9" height="7" fill="red"/></svg>"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(svg).unwrap();
        let bytes = gz.finish().unwrap();

        let img = SvgDecoder.decode(&req(&bytes)).expect("svgz decode");
        assert_eq!((img.orig_width, img.orig_height), (9, 7));
        assert!(img.is_well_formed());
    }

    #[test]
    fn svgz_inflation_is_bounded_against_a_bomb() {
        use std::io::Write;

        // ~70 MiB of zeros compresses to a few KB but exceeds the 64 MiB inflate cap.
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let chunk = vec![0u8; 1 << 20];
        for _ in 0..70 {
            gz.write_all(&chunk).unwrap();
        }
        let bomb = gz.finish().unwrap();
        assert!(bomb.len() < 1 << 20, "the bomb is tiny compressed");
        match svg_bytes(&bomb) {
            Err(DecodeError::Corrupt(_)) => {}
            other => panic!("expected a Corrupt rejection, got {other:?}"),
        }

        // A normal small SVGZ still inflates fine (regression guard).
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"<svg/>").unwrap();
        let ok = gz.finish().unwrap();
        assert!(matches!(svg_bytes(&ok), Ok(Cow::Owned(_))));
    }

    fn said(svg: &str) -> String {
        match SvgDecoder.decode(&req(svg.as_bytes())) {
            Ok(img) => format!("{} x {}", img.width, img.height),
            Err(e) => e.to_string(),
        }
    }

    /// A pattern's tile is a picture of its own, and it's as large as the file says.
    #[test]
    fn a_pattern_cant_ask_for_all_the_memory() {
        let svg = |size: &str, tile: &str, inner: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}"><defs>
                <pattern id="p" patternUnits="userSpaceOnUse" width="{tile}" height="{tile}">{inner}</pattern></defs>
                <rect width="{size}" height="{size}" fill="url(#p)"/></svg>"#
            )
        };
        let dot = r#"<rect width="2" height="2"/>"#;
        assert_eq!(said(&svg("100", "10", dot)), "100 x 100");
        assert!(said(&svg("100", "11000", dot)).contains("pattern"));
        // Tiny paper is drawn at a pixel at least, and the tile grows with it.
        assert!(said(&svg("0.0005", "8", dot)).contains("pattern"));
        // One that has the large one inside.
        let nested = r#"<defs><pattern id="q" patternUnits="userSpaceOnUse" width="11000" height="11000">
            <rect width="2" height="2"/></pattern></defs><rect width="9" height="9" stroke="url(#q)"/>"#;
        assert!(said(&svg("100", "10", nested)).contains("pattern"));
    }

    /// Each attribute is compared with all the others of its element, so 50,000 of them take seconds and a million hours.
    #[test]
    fn an_element_cant_have_attributes_without_end() {
        let many = |n: usize| (0..n).map(|i| format!(" a{i}=''")).collect::<String>();
        let svg = |head: &str, inside: &str| {
            format!(
                "{head}<svg xmlns='http://www.w3.org/2000/svg' width='9' height='7'>{inside}</svg>"
            )
        };
        let start = std::time::Instant::now();
        assert!(said(&svg("", &format!("<g{}/>", many(50_000)))).contains("attributes"));
        let hidden = format!("<!DOCTYPE svg [<!ENTITY e \"<g{}/>\">]>", many(50_000));
        assert!(said(&svg(&hidden, "&e;")).contains("attributes"));
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
        // What's in a comment, a value or between elements doesn't count.
        let long = "a='b' ".repeat(10_000);
        let fine = format!("<!-- {long} --><g id=\"{long}\"/>{long}<g{}/>", many(300));
        assert_eq!(said(&svg("", &fine)), "9 x 7");
    }

    #[test]
    fn svg_alpha_is_returned_straight_not_premultiplied() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1" fill="red" fill-opacity="0.5"/></svg>"#;
        let img = SvgDecoder.decode(&req(svg)).expect("svg decode");
        let px = &img.pixels[0..4];
        assert!(px[3] > 0 && px[3] < 255, "alpha = {}", px[3]);
        assert!(px[0] > 240, "red should be straight, got {:?}", px);
    }
}
