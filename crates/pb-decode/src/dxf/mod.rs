//! **DXF** (`.dxf`, AutoCAD's Drawing Exchange Format): 2D CAD drawings — the files laser, CNC
//! and sheet-metal shops cut from — drawn to a still at the display fit, like an SVG (task #169).
//!
//! The reader is our own rather than the `dxf` crate: that crate added ~0.8 MB of dependencies
//! and refused whole files over one bad value in an object a picture never draws (4 of
//! LibreDWG's 113 test DXFs), and a picture needs only a slice of the format. [`read`] turns
//! ASCII or binary DXF into layers, blocks and entities; [`draw`] walks them (blocks inserted,
//! curves flattened to a quarter pixel) into tiny-skia, already linked for SVG; [`text`] draws
//! TEXT and MTEXT in the Hershey stroke font CAD's own fonts imitate.
//!
//! Drawn on a dark sheet like CAD's model space rather than a transparent background: colour 7
//! is white, and the viewer's backdrop is a user setting that can be light.
//!
//! DWG, AutoCAD's binary format, comes through [`dwg`]: acadrust turns it into DXF in RAM, and
//! from there it is read and drawn exactly like a DXF.
//!
//! Not drawn: line weights, 3D solids and regions (ACIS), images, external references,
//! MLINE / MULTILEADER, and fonts other than the stroke font.

mod draw;
/// What an open drawing with nothing drawable says (an OS preview reads it as "empty").
pub(crate) use draw::EMPTY;
mod dwg;
mod read;
mod simplex;
mod text;

use crate::{common, DecodeError, DecodeRequest, DecodedImage};

/// The largest DXF we will read. Text CAD exports run to tens of MB; past this a file is more
/// likely hostile than a drawing.
const MAX_DXF_BYTES: usize = 256 * 1024 * 1024;

/// The picture's long edge when no fit box is given (Copy, Export): a drawing has no native
/// resolution, as with a model.
const NOMINAL_EDGE: u32 = 2048;

pub(crate) use draw::Picture;

/// The codec a DWG shows when nothing in it could be drawn and its saved picture stands in.
const DWG_SAVED_PREVIEW: &str = "DWG (saved preview)";

/// The two drawing files: DXF, read directly, and DWG, read through acadrust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Dxf,
    Dwg,
}

impl Format {
    /// The drawing format a file extension (no dot, any case) names.
    pub(crate) fn of(ext: &str) -> Option<Format> {
        match ext.to_ascii_lowercase().as_str() {
            "dxf" => Some(Format::Dxf),
            "dwg" => Some(Format::Dwg),
            _ => None,
        }
    }

    /// The codec name the Details panel shows.
    pub(crate) fn codec(self) -> &'static str {
        match self {
            Format::Dxf => "DXF",
            Format::Dwg => "DWG",
        }
    }
}

/// Read `bytes` and lay the drawing out for display, ready to draw at any size or region.
pub(crate) fn open(bytes: &[u8], format: Format) -> Result<Picture, DecodeError> {
    open_capped(bytes, format, dwg::MAX_DECOMPRESSED_BYTES)
}

/// [`open`], a DWG decompressing at most `max_inflate` bytes.
fn open_capped(bytes: &[u8], format: Format, max_inflate: usize) -> Result<Picture, DecodeError> {
    match format {
        Format::Dxf => open_dxf(bytes),
        Format::Dwg => open_dxf(&dwg::to_dxf(bytes, max_inflate)?),
    }
}

fn open_dxf(bytes: &[u8]) -> Result<Picture, DecodeError> {
    if bytes.len() > MAX_DXF_BYTES {
        return Err(DecodeError::Corrupt("DXF too large".into()));
    }
    if !read::looks_like_dxf(bytes) {
        return Err(DecodeError::Corrupt("not a DXF drawing".into()));
    }
    Picture::new(read::read(bytes)).map_err(|e| DecodeError::Corrupt(e.into()))
}

/// The smallest DWG that shows the picture AutoCAD saved in it while browsing (`allow_preview`),
/// to be drawn properly once the viewer stops on it. Smaller ones are read and drawn in a few
/// milliseconds (p95 5 ms over LibreDWG's test drawings; 75 ms for a 2 MB one), where the saved
/// picture, a few hundred pixels wide, would only show blurred first.
const DWG_PREVIEW_FIRST_BYTES: usize = 1024 * 1024;

pub(crate) fn decode(req: &DecodeRequest, format: Format) -> Result<DecodedImage, DecodeError> {
    decode_with(
        req,
        format,
        DWG_PREVIEW_FIRST_BYTES,
        dwg::MAX_DECOMPRESSED_BYTES,
    )
}

/// [`decode`] for an OS preview surface (task #172): a DWG decompresses at most `max_inflate`.
pub(crate) fn decode_capped(
    req: &DecodeRequest,
    format: Format,
    max_inflate: usize,
) -> Result<DecodedImage, DecodeError> {
    decode_with(req, format, DWG_PREVIEW_FIRST_BYTES, max_inflate)
}

/// [`decode`], with the DWG size from which a preview request takes the saved picture and the
/// most a DWG may decompress to.
fn decode_with(
    req: &DecodeRequest,
    format: Format,
    preview_first_bytes: usize,
    max_inflate: usize,
) -> Result<DecodedImage, DecodeError> {
    if format == Format::Dwg && req.allow_preview && req.bytes.len() >= preview_first_bytes {
        if let Some((rgba, w, h)) = dwg::preview(req.bytes) {
            return common::finalize(rgba, w, h, None, format.codec(), req.fit, true);
        }
    }
    let picture = match open_capped(req.bytes, format, max_inflate) {
        Ok(picture) => picture,
        // Nothing in it that we draw (only 3D solids, say), but the DWG carries the picture
        // AutoCAD saved of it, which beats an empty sheet. It is final, not a stand-in: nothing
        // sharper is coming.
        Err(DecodeError::Corrupt(why)) if format == Format::Dwg && why == draw::EMPTY => {
            return match dwg::preview(req.bytes) {
                Some((rgba, w, h)) => {
                    common::finalize(rgba, w, h, None, DWG_SAVED_PREVIEW, req.fit, false)
                }
                None => Err(DecodeError::Corrupt(why)),
            };
        }
        Err(e) => return Err(e),
    };
    let (w, h) = req.fit.map_or((NOMINAL_EDGE, NOMINAL_EDGE), |f| {
        (f.max_width, f.max_height)
    });
    let (pw, ph) = picture.fit(w, h);
    let rgba = picture
        .render((pw, ph))
        .map_err(|e| DecodeError::Corrupt(e.into()))?;
    // Drawn at the fit already: no decode-to-fit pass, no EXIF.
    common::finalize(rgba, pw, ph, None, format.codec(), None, false)
}

/// The fuzz target's body (`crate::fuzz_drawing`): both readers, the layout, a small draw, and
/// the DWG's saved picture, with no panic guard.
#[cfg(feature = "fuzz-internals")]
pub(crate) fn fuzz(bytes: &[u8]) {
    for format in [Format::Dxf, Format::Dwg] {
        if let Ok(picture) = open(bytes, format) {
            let (w, h) = picture.fit(64, 64);
            if let Ok(rgba) = picture.render((w, h)) {
                assert_eq!(rgba.len(), (w * h * 4) as usize);
            }
        }
    }
    if let Some((rgba, w, h)) = dwg::preview(bytes) {
        assert_eq!(rgba.len(), (w * h * 4) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, FitBox};

    /// A DXF square, 40 x 20, on a red layer, with a hole and a label.
    fn plate() -> Vec<u8> {
        let mut s = String::new();
        let mut put = |c: i32, v: &str| s.push_str(&format!("{c:>3}\n{v}\n"));
        for (c, v) in [
            (0, "SECTION"),
            (2, "TABLES"),
            (0, "TABLE"),
            (2, "LAYER"),
            (0, "LAYER"),
            (2, "CUT"),
            (62, "1"),
            (70, "0"),
            (0, "ENDTAB"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "ENTITIES"),
            (0, "LWPOLYLINE"),
            (8, "CUT"),
            (90, "4"),
            (70, "1"),
            (10, "0"),
            (20, "0"),
            (10, "40"),
            (20, "0"),
            (10, "40"),
            (20, "20"),
            (10, "0"),
            (20, "20"),
            (0, "CIRCLE"),
            (8, "CUT"),
            (10, "20"),
            (20, "10"),
            (40, "5"),
            (0, "TEXT"),
            (8, "0"),
            (10, "2"),
            (20, "2"),
            (40, "2"),
            (1, "%%c10"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ] {
            put(c, v);
        }
        s.into_bytes()
    }

    #[test]
    fn a_dxf_routes_by_name_and_draws_within_the_fit() {
        let fit = FitBox {
            max_width: 400,
            max_height: 400,
        };
        let img = decode_named_bytes("plate.DXF", &plate(), Some(fit), false).expect("decodes");
        assert_eq!(img.codec, "DXF");
        // 40 x 20 plus a 4% margin on each side: 43.2 x 23.2, fitted to 400 wide.
        assert_eq!((img.width, img.height), (400, 215));
        // Reddish, counting anti-aliased edge pixels: the outline and hole run ~1,200 px.
        let red = img
            .pixels
            .chunks_exact(4)
            .filter(|p| p[0] as i32 > p[1] as i32 + 60 && p[0] as i32 > p[2] as i32 + 60)
            .count();
        assert!(red > 1000, "the red outline and hole are drawn ({red} px)");
        let sheet = &img.pixels[..4];
        assert_eq!(sheet, &[33, 40, 48, 255], "the corner is the dark sheet");
    }

    /// The drawing corpus (`PB_DXF_CORPUS`, a folder searched recursively for DXFs and DWGs) drawn
    /// at 1600 x 1200, with timings; `PB_DXF_OUT` names a folder for the PNGs, to compare against
    /// a reference renderer (ezdxf, or AutoCAD's JPGs beside LibreDWG's test DWGs).
    #[test]
    #[ignore = "needs PB_DXF_CORPUS"]
    fn the_corpus_draws() {
        let Ok(dir) = std::env::var("PB_DXF_CORPUS") else {
            return;
        };
        let out = std::env::var("PB_DXF_OUT").ok();
        let mut files = Vec::new();
        let root = std::path::PathBuf::from(&dir);
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|x| x.to_str())
                    .and_then(Format::of)
                    .is_some()
                {
                    files.push(p);
                }
            }
        }
        files.sort();
        let fit = FitBox {
            max_width: 1600,
            max_height: 1200,
        };
        let (mut ok, mut times) = (0, Vec::new());
        for p in &files {
            let bytes = std::fs::read(p).unwrap();
            let t = std::time::Instant::now();
            let r = decode_named_bytes(&p.to_string_lossy(), &bytes, Some(fit), false);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            // The path under the corpus, flattened: test sets repeat names across folders.
            let rel = p.strip_prefix(&root).unwrap_or(p).to_string_lossy();
            let name = rel.replace(['/', '\\'], "__");
            match r {
                Ok(img) => {
                    ok += 1;
                    times.push(ms);
                    println!("ok   {ms:8.1} ms  {}x{}  {name}", img.width, img.height);
                    if let Some(out) = &out {
                        let f = std::fs::File::create(format!("{out}/{name}.png")).unwrap();
                        let mut enc = png::Encoder::new(f, img.width, img.height);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        enc.write_header()
                            .unwrap()
                            .write_image_data(&img.pixels)
                            .unwrap();
                    }
                }
                Err(e) => println!("FAIL {ms:8.1} ms  {name}: {e}"),
            }
        }
        times.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| {
            times
                .get(((times.len() as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0.0)
        };
        println!(
            "\n{ok} of {} drew; p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms",
            files.len(),
            at(0.5),
            at(0.95),
            at(1.0)
        );
    }

    /// A region redrawn from the fitted picture's size lines up with it exactly: the whole
    /// of it at the same size is the same picture, and a zoomed half puts the plate's right
    /// edge where magnifying the picture would (task #169.5).
    #[test]
    fn a_region_redrawn_lines_up_with_the_picture() {
        let picture = open(&plate(), Format::Dxf).unwrap();
        let base = picture.fit(400, 400);
        let whole = picture.render(base).unwrap();
        assert_eq!(
            picture
                .render_region(base, [0.0, 0.0, 1.0, 1.0], base)
                .unwrap(),
            whole,
            "the whole picture, redrawn at its own size, is itself"
        );
        // The plate's right edge: the rightmost red pixel on the middle row.
        let reddest = |rgba: &[u8], w: u32, h: u32| {
            let row = (h / 2) as usize;
            (0..w as usize)
                .rev()
                .find(|&x| {
                    let i = (row * w as usize + x) * 4;
                    rgba[i] as i32 - rgba[i + 1] as i32 > 60
                })
                .unwrap() as f64
        };
        let edge = reddest(&whole, base.0, base.1);
        assert!(edge > base.0 as f64 * 0.8, "the right edge: {edge}");
        // The right half, at the picture's size: twice as big.
        let half = picture
            .render_region(base, [0.5, 0.25, 1.0, 0.75], base)
            .unwrap();
        let zoomed = reddest(&half, base.0, base.1);
        let want = (edge - base.0 as f64 * 0.5) * 2.0;
        assert!(
            (zoomed - want).abs() <= 2.0,
            "edge at {zoomed}, magnified {want}"
        );
    }

    /// A DWG, written by acadrust: a red 100 x 50 line (or nothing), with a 4 x 2 green PNG as
    /// the picture saved in it.
    fn dwg(with_line: bool) -> Vec<u8> {
        let mut doc = acadrust::CadDocument::new();
        if with_line {
            let mut line = acadrust::Line::from_coords(0.0, 0.0, 0.0, 100.0, 50.0, 0.0);
            line.common.color = acadrust::Color::RED;
            doc.add_entity(acadrust::EntityType::Line(line)).unwrap();
        }
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 2, image::Rgba([0, 255, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        doc.preview = Some(acadrust::document::Preview {
            format: acadrust::document::PreviewFormat::Png,
            data: png,
        });
        acadrust::DwgWriter::write_to_vec(&doc).unwrap()
    }

    fn red_pixels(img: &DecodedImage) -> usize {
        img.pixels
            .chunks_exact(4)
            .filter(|p| p[0] as i32 > p[1] as i32 + 60 && p[0] as i32 > p[2] as i32 + 60)
            .count()
    }

    #[test]
    fn a_dwg_routes_by_name_and_draws_like_a_dxf() {
        let bytes = dwg(true);
        let fit = FitBox {
            max_width: 400,
            max_height: 400,
        };
        for allow_preview in [false, true] {
            let img = decode_named_bytes("part.DWG", &bytes, Some(fit), allow_preview).unwrap();
            assert_eq!(img.codec, "DWG");
            assert!(
                !img.is_preview,
                "a small DWG is drawn even for a preview request"
            );
            assert_eq!(img.width, 400, "100 x 50 plus margins, fitted");
            assert!(
                red_pixels(&img) > 300,
                "the red line ({} px)",
                red_pixels(&img)
            );
        }
        // Kept parsed for sharp zoom, like a DXF.
        let picture = crate::VectorPicture::open("part.dwg", &bytes).unwrap();
        let region = picture
            .render_region((400, 215), [0.0, 0.0, 1.0, 1.0], (400, 215))
            .unwrap();
        assert_eq!(region.codec, "DWG");
    }

    #[test]
    fn a_dwg_keeps_its_saved_picture() {
        let (rgba, w, h) = dwg::preview(&dwg(true)).expect("the PNG saved in it");
        assert_eq!((w, h), (4, 2));
        assert_eq!(&rgba[..4], &[0, 255, 0, 255]);
    }

    /// A large DWG asked for a preview shows its saved picture, as a stand-in to be drawn later.
    #[test]
    fn a_large_dwg_shows_its_saved_picture_first() {
        let bytes = dwg(true);
        let req = |allow_preview| DecodeRequest {
            bytes: &bytes,
            fit: None,
            allow_preview,
        };
        let img = decode_with(&req(true), Format::Dwg, 0, dwg::MAX_DECOMPRESSED_BYTES).unwrap();
        assert_eq!((img.width, img.height, img.is_preview), (4, 2, true));
        let img = decode_with(&req(false), Format::Dwg, 0, dwg::MAX_DECOMPRESSED_BYTES).unwrap();
        assert!(
            !img.is_preview && red_pixels(&img) > 0,
            "drawn when it counts"
        );
    }

    /// A DWG with nothing we draw shows its saved picture, for good; with none, it is empty.
    #[test]
    fn an_undrawable_dwg_shows_its_saved_picture() {
        let img = decode_named_bytes("solids.dwg", &dwg(false), None, false).unwrap();
        assert_eq!(img.codec, DWG_SAVED_PREVIEW);
        assert_eq!((img.width, img.height, img.is_preview), (4, 2, false));
        let mut doc = acadrust::CadDocument::new();
        doc.preview = None;
        let bare = acadrust::DwgWriter::write_to_vec(&doc).unwrap();
        assert_eq!(
            decode_named_bytes("bare.dwg", &bare, None, false).unwrap_err(),
            DecodeError::Corrupt(draw::EMPTY.into())
        );
    }

    #[test]
    fn without_a_fit_the_picture_has_its_nominal_size() {
        let img = decode_named_bytes("plate.dxf", &plate(), None, false).expect("decodes");
        assert_eq!(img.width.max(img.height), NOMINAL_EDGE);
    }

    #[test]
    fn a_dxf_that_isnt_is_a_clean_error() {
        for bytes in [
            &b"hello"[..],
            b"",
            b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n",
        ] {
            assert!(decode_named_bytes("x.dxf", bytes, None, false).is_err());
        }
    }

    /// Drawing must never panic past a valid first section, whatever follows.
    #[test]
    fn junk_after_the_first_section_never_panics() {
        use proptest::prelude::*;
        let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(300));
        runner
            .run(
                &proptest::collection::vec(
                    prop_oneof![
                        Just("0\nLINE\n".to_string()),
                        Just("0\nINSERT\n2\nB\n".to_string()),
                        Just("0\nBLOCK\n2\nB\n".to_string()),
                        Just("0\nENDBLK\n".to_string()),
                        Just("0\nSECTION\n2\nBLOCKS\n".to_string()),
                        Just("0\nPOLYLINE\n70\n64\n".to_string()),
                        Just("0\nVERTEX\n70\n128\n71\n-3\n72\n9\n".to_string()),
                        Just("0\nHATCH\n91\n9999999\n92\n2\n93\n5\n".to_string()),
                        Just("0\nSPLINE\n71\n3\n73\n4\n".to_string()),
                        Just("0\nMTEXT\n40\n1\n1\n\\S^;\\P{\\H\n".to_string()),
                        (-2i32..1100, "[-0-9.eE+ a-zA-Z%\\\\]{0,12}")
                            .prop_map(|(c, v)| format!("{c}\n{v}\n")),
                    ],
                    0..60,
                ),
                |parts| {
                    let bytes = format!("0\nSECTION\n2\nENTITIES\n{}", parts.concat());
                    let fit = FitBox {
                        max_width: 64,
                        max_height: 64,
                    };
                    let _ = decode(
                        &DecodeRequest {
                            bytes: bytes.as_bytes(),
                            fit: Some(fit),
                            allow_preview: false,
                        },
                        Format::Dxf,
                    );
                    Ok(())
                },
            )
            .unwrap();
    }
}
