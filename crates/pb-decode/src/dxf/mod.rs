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
//! Not drawn (v1): line types (dashes draw solid), line weights, hatch patterns (a patterned
//! hatch is a tint of its colour), 3D solids and regions (ACIS), images, external references,
//! MLINE / MULTILEADER / tables, and fonts other than the stroke font.

mod draw;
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

/// Read `bytes` and lay the drawing out for display, ready to draw at any size or region.
pub(crate) fn open(bytes: &[u8]) -> Result<Picture, DecodeError> {
    if bytes.len() > MAX_DXF_BYTES {
        return Err(DecodeError::Corrupt("DXF too large".into()));
    }
    if !read::looks_like_dxf(bytes) {
        return Err(DecodeError::Corrupt("not a DXF drawing".into()));
    }
    Picture::new(read::read(bytes)).map_err(|e| DecodeError::Corrupt(e.into()))
}

pub(crate) fn decode(req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    let picture = open(req.bytes)?;
    let (w, h) = req.fit.map_or((NOMINAL_EDGE, NOMINAL_EDGE), |f| {
        (f.max_width, f.max_height)
    });
    let (pw, ph) = picture.fit(w, h);
    let rgba = picture
        .render((pw, ph))
        .map_err(|e| DecodeError::Corrupt(e.into()))?;
    // Drawn at the fit already: no decode-to-fit pass, no EXIF.
    common::finalize(rgba, pw, ph, None, "DXF", None, false)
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

    /// The DXF corpus (`PB_DXF_CORPUS`, a folder searched recursively) drawn at 1600 x 1200, with
    /// timings; `PB_DXF_OUT` names a folder for the PNGs, to compare against a reference renderer.
    #[test]
    #[ignore = "needs PB_DXF_CORPUS"]
    fn the_corpus_draws() {
        let Ok(dir) = std::env::var("PB_DXF_CORPUS") else {
            return;
        };
        let out = std::env::var("PB_DXF_OUT").ok();
        let mut files = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dxf")) {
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
            let name = p.file_name().unwrap().to_string_lossy();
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
        let picture = open(&plate()).unwrap();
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
                    let _ = decode(&DecodeRequest {
                        bytes: bytes.as_bytes(),
                        fit: Some(fit),
                        allow_preview: false,
                    });
                    Ok(())
                },
            )
            .unwrap();
    }
}
