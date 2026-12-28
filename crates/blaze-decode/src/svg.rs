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
        None => {
            let (w, h) = (f64::from(sw), f64::from(sh));
            // A side that's less than a pixel is drawn as one.
            let thin = MAX_NATURAL_PIXELS / w.max(h);
            (MAX_NATURAL_PIXELS / (w * h)).sqrt().min(thin) as f32
        }
        .min(natural),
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

/// How deep elements may be inside one another, those of drawings inside the drawing included. Each is a call inside the
/// one around it, and a worker has 2 MB for them.
const MAX_LEVELS: usize = 1_000;

/// How many elements the markers on all lines may come to. A marker's contents are read again for each point of a line that
/// has it, and nothing stops that.
const MAX_MARKED: usize = 10_000_000;

/// What the scan of an SVG's text finds out about its markers.
#[derive(Default)]
struct Markers {
    elements: usize,
    /// Of the marker that's being read, and of the largest: how many elements, and how many that stand for others.
    now: Option<(usize, usize)>,
    largest: (usize, usize),
    /// Points on lines, or a few times as many: a number for each coordinate.
    points: usize,
}

impl Markers {
    fn see(&mut self, tag: &[u8]) {
        let end = tag
            .iter()
            .position(|b| b.is_ascii_whitespace() || b"/>".contains(b));
        let closes = tag.first() == Some(&b'/');
        let name = match closes {
            true => &tag[1..],
            false => &tag[..end.unwrap_or(tag.len())],
        };
        let name = name.rsplit(|&b| b == b':').next().unwrap_or(name);
        if closes {
            if name.starts_with(b"marker") {
                self.now = None;
            }
            return;
        }
        self.elements += 1;
        if name == b"marker" {
            self.now = Some((0, 0));
        } else if let Some((elements, uses)) = &mut self.now {
            *elements += 1;
            *uses += usize::from(name == b"use");
            self.largest = self.largest.max((*elements, *uses));
        }
        if [&b"path"[..], b"polyline", b"polygon", b"line"].contains(&name) {
            let digit = |b: &u8| b.is_ascii_digit();
            let numbers = tag.chunk_by(|a, b| digit(a) == digit(b));
            self.points += numbers.filter(|n| digit(&n[0])).count();
        }
    }

    fn multiply(&self) -> bool {
        let (elements, uses) = self.largest;
        // A line can have three, and one that stands for another may stand for all there are.
        let each = elements.saturating_add(uses.saturating_mul(self.elements));
        each.saturating_mul(3).saturating_mul(self.points) > MAX_MARKED
    }
}

/// How deep its elements go, or why nobody should read it.
fn levels(xml: &[u8]) -> Result<usize, DecodeError> {
    let (mut level, mut deepest) = (0usize, 0);
    let mut markers = Markers::default();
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
            let why = "svg element with too many attributes";
            return Err(DecodeError::Corrupt(why.into()));
        }
        if rest.starts_with(b"</") {
            level = level.saturating_sub(1);
        } else if !entity && rest[..end].last() != Some(&b'/') {
            level += 1;
        }
        deepest = deepest.max(level);
        if !entity {
            markers.see(&rest[1..end.max(1)]);
        }
        rest = &rest[end..];
    }
    if markers.multiply() {
        return Err(DecodeError::Corrupt("svg has too many markers".into()));
    }
    match deepest > MAX_LEVELS {
        true => Err(DecodeError::Corrupt("svg nests too deeply".into())),
        false => Ok(deepest),
    }
}

/// Parse SVG or SVGZ `bytes`.
pub(crate) fn parse(bytes: &[u8]) -> Result<usvg::Tree, DecodeError> {
    let bytes = svg_bytes(bytes)?;
    let left = MAX_LEVELS - levels(&bytes)?;
    let options = usvg::Options {
        image_href_resolver: pictures_inside(left),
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
fn pictures_inside(levels_left: usize) -> usvg::ImageHrefResolver<'static> {
    let open = usvg::ImageHrefResolver::default_data_resolver();
    let pixels = AtomicU64::new(MAX_PICTURE_PIXELS);
    let unpacked = AtomicU64::new(MAX_SVG_BYTES);
    let depth = AtomicUsize::new(0);
    let left = AtomicUsize::new(levels_left);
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
            // A picture's bytes may look like anything. A drawing's are text.
            let levels = match std::str::from_utf8(&data) {
                Ok(_) => levels(&data).ok()?,
                Err(_) => 0,
            };
            let before = left.load(Relaxed);
            left.store(before.checked_sub(levels)?, Relaxed);
            depth.fetch_add(1, Relaxed);
            let kind = open(mime, data, options);
            depth.fetch_sub(1, Relaxed);
            left.store(before, Relaxed);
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
    Cost::check(tree, transform, out)
        .map_err(|what| DecodeError::Corrupt(format!("svg {what}")))?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; the renderer's alpha blend expects straight RGBA,
    // so demultiply on handoff instead of baking in black.
    Ok(pixmap.take_demultiplied())
}

/// What a drawing takes to be drawn, as resvg goes about it. It makes a picture of a pattern's tile for each shape that's
/// filled with it, as large as the file says, and one of each group that's see-through, up to 25 times what's drawn. It asks
/// for the memory without a limit, and can't be stopped.
struct Cost {
    /// Of all tiles so far.
    tiles: f64,
    nodes: u32,
    /// What a group's picture can have at most.
    layer: f64,
    /// Of the pictures of the groups around the one that's looked at. They're all there at the same time.
    layers: f64,
    why: &'static str,
}

impl Cost {
    /// One tile. It's as much as the largest picture we'd draw.
    const TILE: f64 = MAX_NATURAL_PIXELS;
    /// All of them, which takes seconds. They aren't there at the same time.
    const TILES: f64 = 40.0 * Self::TILE;
    /// 4 GB.
    const LAYERS: f64 = 10.0 * Self::TILE;
    /// Each is half as visible as the one before it, so after 24 there's nothing left to see.
    const OCTAVES: u32 = 64;

    fn check(
        tree: &usvg::Tree,
        transform: tiny_skia::Transform,
        out: (u32, u32),
    ) -> Result<(), &'static str> {
        let mut cost = Cost {
            tiles: 0.0,
            nodes: 10_000_000, // patterns can be in patterns, over and over
            layer: 25.0 * f64::from(out.0) * f64::from(out.1),
            layers: 0.0,
            why: "has too much in it",
        };
        match cost.group(tree.root(), transform) {
            true => Ok(()),
            false => Err(cost.why),
        }
    }

    /// A group that's drawn by itself first.
    fn layer(&mut self, group: &usvg::Group, transform: tiny_skia::Transform) -> bool {
        let noise = |f: &std::sync::Arc<usvg::filter::Filter>| {
            f.primitives().iter().any(|p| match p.kind() {
                usvg::filter::Kind::Turbulence(t) => t.num_octaves() > Self::OCTAVES,
                _ => false,
            })
        };
        if group.filters().iter().any(noise) {
            self.why = "filter is too much work";
            return false;
        }
        if !group.should_isolate() {
            return self.group(group, transform);
        }
        let room = group.layer_bounding_box().transform(transform);
        let room = room.map_or(0.0, |r| f64::from(r.width()) * f64::from(r.height()));
        let pixels = room.min(self.layer);
        self.layers += pixels;
        if self.layers > Self::LAYERS {
            self.why = "has too many layers";
            return false;
        }
        let fits = self.group(group, transform);
        self.layers -= pixels;
        fits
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
                usvg::Node::Group(g) => self.layer(g, transform),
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
        self.tiles += pixels;
        // Written so that something that's no number doesn't fit.
        let fits = pixels <= Self::TILE && self.tiles <= Self::TILES;
        if !fits {
            self.why = "pattern is too large";
        }
        fits && self.group(pattern.root(), tiny_skia::Transform::from_scale(sx, sy))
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

    /// Workers have 2 MB for their calls. Reading an XML element inside another used to be a call inside another.
    #[test]
    fn elements_inside_elements_dont_overflow() {
        let svg = |inside: String| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='7'>{inside}</svg>")
        };
        let deep =
            |n: usize, inside: &str| format!("{}{inside}{}", "<g>".repeat(n), "</g>".repeat(n));
        let base64 = |bytes: &[u8]| -> String {
            const LETTERS: &[u8] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let three = |c: &[u8]| {
                let n = (0..3).fold(0, |n, i| n << 8 | usize::from(*c.get(i).unwrap_or(&b' ')));
                [18, 12, 6, 0].map(|by| char::from(LETTERS[n >> by & 63]))
            };
            bytes.chunks(3).flat_map(three).collect()
        };
        // As deep as they may be together, in drawings inside drawings, and then each of them.
        let chain = |each: usize| {
            let mut all = svg(deep(each, "<path d='M0 0h9v7h-9z'/>"));
            for _ in 0..MAX_NESTED {
                let data = base64(all.as_bytes());
                let image = format!(
                    "<image width='9' height='7' href='data:image/svg+xml;base64,{data}'/>"
                );
                all = svg(deep(each, &image));
            }
            all
        };
        let (fine, nested) = (
            chain(MAX_LEVELS / (MAX_NESTED + 1) - 2),
            chain(MAX_LEVELS - 2),
        );
        let small = std::thread::Builder::new().stack_size(2 << 20);
        let worker = small.spawn(move || {
            let black = |svg: &str| {
                let img = SvgDecoder.decode(&req(svg.as_bytes())).unwrap();
                img.pixels[..4] == [0, 0, 0, 255]
            };
            assert!(black(&fine), "all of it is there");
            assert!(!black(&nested), "what's too deep is left out");
            assert!(black(&svg(deep(
                MAX_LEVELS - 2,
                "<path d='M0 0h9v7h-9z'/>"
            ))));
            assert!(said(&svg(deep(200_000, ""))).contains("too deeply"));
        });
        worker.unwrap().join().unwrap();
    }

    #[test]
    fn what_takes_forever_or_all_memory_isnt_drawn() {
        let svg = |w: &str, h: &str, inside: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>{inside}</svg>"
            )
        };
        let start = std::time::Instant::now();
        let noise = |octaves: u64| {
            let filter = format!(
                "<filter id='f'><feTurbulence baseFrequency='1' numOctaves='{octaves}'/></filter>\
                 <rect width='10' height='10' filter='url(#f)'/>"
            );
            said(&svg("10", "10", &filter))
        };
        assert_eq!(noise(8), "10 x 10");
        assert!(noise(4_000_000_000).contains("filter"));
        // Each is as large as a layer gets.
        let layers = |n: usize| {
            let one = "<g opacity='.9'><rect x='-9000' y='-9000' width='20000' height='20000'/>";
            said(&svg(
                "2000",
                "1500",
                &format!("{}{}", one.repeat(n), "</g>".repeat(n)),
            ))
        };
        assert_eq!(layers(2), "2000 x 1500");
        assert!(layers(100).contains("layers"));
        // Side by side they're made one after another.
        let beside = "<g opacity='.9'><rect width='2000' height='1500'/><rect width='9'/></g>";
        assert_eq!(said(&svg("200", "150", &beside.repeat(500))), "200 x 150");
        let thin = said(&svg("5e8", "0.01", "<rect width='9' height='9'/>"));
        assert_eq!(thin, "100000000 x 1");
        assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
    }

    /// 70 KB that would become 25 million shapes.
    #[test]
    fn markers_cant_multiply_without_end() {
        let svg = |before: &str, inside: &str, points: usize| {
            let line = "h1v1".repeat(points / 2);
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='99' height='99'><g id='x'>{before}</g>\
                 <marker id='m' markerWidth='3' markerHeight='3'>{inside}</marker>\
                 <path d='M0 0{line}' stroke='red' marker-mid='url(#m)' marker-end='url(#m)'/></svg>"
            )
        };
        let dot = "<path d='M0 0h1v1z'/>";
        assert_eq!(said(&svg(dot, dot, 5_000)), "99 x 99");
        assert_eq!(said(&svg(dot, &dot.repeat(200), 20)), "99 x 99");
        let since = std::time::Instant::now();
        assert!(said(&svg(dot, &dot.repeat(1000), 25_000)).contains("markers"));
        let another = svg(&dot.repeat(1000), "<use href='#x'/>", 25_000);
        assert!(said(&another).contains("markers"));
        assert!(since.elapsed().as_secs() < 5, "{:?}", since.elapsed());
    }
}
