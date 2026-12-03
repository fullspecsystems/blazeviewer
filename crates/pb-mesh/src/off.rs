//! **OFF** (Object File Format): the plain-text mesh OpenSCAD writes to a pipe (task #171).
//! The viewer never lists `.off` files; this reads what OpenSCAD hands back for a `.scad`
//! design, because its 3MF export can't be written to a pipe (it comes out truncated).
//!
//! OpenSCAD's dialect: an `OFF` header, then `vertices faces edges`, the vertices as `x y z`,
//! then one face per line as `n i0 … i(n-1)`, followed by an `r g b` colour (0–255) on every
//! face when the design colours anything. Faces are polygons, not triangles: an untouched cube
//! comes out as quads and a `polyhedron()` as written, concave faces included, so polygons are
//! ear-clipped rather than fanned. Comments (`#`) and the general format's colour variants
//! (0–1 floats, an alpha) are read too.

use crate::{Limits, MeshError, Model, ModelFormat, DEFAULT_COLOR};

/// What OpenSCAD colours the parts a coloured design leaves uncoloured: its default scheme's
/// yellow, `#f9d72c`. Read as uncoloured, so those parts draw as any format's uncoloured parts
/// do, and a design with no other colour takes the viewer's model colour. Its green for cut
/// faces ([`crate::OPENSCAD_CUT_COLOR`]) is kept as read; [`Model::paint`] turns it into the
/// viewer's cut-face colour at draw time.
const OPENSCAD_UNCOLORED: [u8; 3] = [0xf9, 0xd7, 0x2c];

/// Past this many corners a concave face is fanned instead of ear-clipped: clipping is
/// quadratic, and a face that big is a cap OpenSCAD has already made convex in practice.
const MAX_CLIPPED: usize = 4096;

pub(crate) fn parse(bytes: &[u8], limits: &Limits) -> Result<Model, MeshError> {
    if bytes.len() as u64 > limits.max_part_bytes {
        return Err(MeshError::TooLarge(format!("{} bytes", bytes.len())));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| malformed("not text"))?;
    let mut lines = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty());

    // The header: `OFF` (or a variant such as `COFF`), with the counts on it or the next line.
    let header = lines.next().ok_or_else(|| malformed("empty"))?;
    let mut words = header.split_ascii_whitespace();
    let kind = words.next().unwrap_or("");
    if !kind.ends_with("OFF") || kind.len() > 8 {
        return Err(malformed("no OFF header"));
    }
    let rest: Vec<&str> = words.collect();
    let counts: Vec<&str> = if rest.is_empty() {
        lines
            .next()
            .ok_or_else(|| malformed("no counts"))?
            .split_ascii_whitespace()
            .collect()
    } else {
        rest
    };
    let count = |i: usize| -> Result<usize, MeshError> {
        counts
            .get(i)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| malformed("bad counts"))
    };
    let (nv, nf) = (count(0)?, count(1)?);
    // A face has at least one triangle, and each line is at least a few bytes: refuse a header
    // that promises more than the limits or the file could hold, before reserving for it.
    if nf > limits.max_triangles {
        return Err(MeshError::TooLarge(format!("{nf} faces")));
    }
    if nv > bytes.len() / 4 || nf > bytes.len() / 4 {
        return Err(malformed("counts exceed the file"));
    }

    let mut model = Model::new(ModelFormat::Off);
    model.facts.objects = 1;
    model.positions.reserve(nv);
    for _ in 0..nv {
        let line = lines.next().ok_or_else(|| malformed("too few vertices"))?;
        let mut v = [0f32; 3];
        let mut words = line.split_ascii_whitespace();
        for c in &mut v {
            *c = words
                .next()
                .and_then(|w| w.parse().ok())
                .ok_or_else(|| malformed("bad vertex"))?;
        }
        model.positions.push(v);
    }

    let mut colors: Vec<Option<[u8; 3]>> = Vec::with_capacity(nf);
    let mut any_color = false;
    let mut corners: Vec<u32> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for _ in 0..nf {
        let line = lines.next().ok_or_else(|| malformed("too few faces"))?;
        let mut words = line.split_ascii_whitespace();
        let n: usize = words
            .next()
            .and_then(|w| w.parse().ok())
            .ok_or_else(|| malformed("bad face"))?;
        corners.clear();
        for _ in 0..n {
            let i: u32 = words
                .next()
                .and_then(|w| w.parse().ok())
                .ok_or_else(|| malformed("bad face"))?;
            corners.push(i);
        }
        let color = face_color(words);
        let color = color.filter(|&c| c != OPENSCAD_UNCOLORED);
        any_color |= color.is_some();
        tris.clear();
        triangulate(&model.positions, &corners, &mut tris);
        if model.triangles.len() + tris.len() > limits.max_triangles {
            return Err(MeshError::TooLarge(format!(
                "more than {} triangles",
                limits.max_triangles
            )));
        }
        for t in &tris {
            model.triangles.push(*t);
            colors.push(color);
        }
    }
    if any_color {
        model.triangle_colors = Some(
            colors
                .into_iter()
                .map(|c| c.unwrap_or(DEFAULT_COLOR))
                .collect(),
        );
    }
    Ok(model)
}

fn malformed(why: &str) -> MeshError {
    MeshError::Malformed(format!("OFF: {why}"))
}

/// A face's trailing colour: `r g b [a]` as 0–255 integers, or as 0–1 floats. Anything else
/// (a colour-map index, nothing) is no colour.
fn face_color<'a>(words: impl Iterator<Item = &'a str>) -> Option<[u8; 3]> {
    let vals: Vec<&str> = words.take(4).collect();
    if vals.len() < 3 {
        return None;
    }
    let floats = vals[..3].iter().any(|w| w.contains(['.', 'e', 'E']));
    let mut rgb = [0u8; 3];
    for (c, w) in rgb.iter_mut().zip(&vals[..3]) {
        let v: f32 = w.parse().ok()?;
        let v = if floats { v * 255.0 } else { v };
        if !v.is_finite() {
            return None;
        }
        *c = v.round().clamp(0.0, 255.0) as u8;
    }
    Some(rgb)
}

/// Split one polygon face into triangles with its winding kept: a fan when it is convex, ear
/// clipping when it isn't. Out-of-range corners are passed through for `sanitize` to drop.
fn triangulate(positions: &[[f32; 3]], face: &[u32], out: &mut Vec<[u32; 3]>) {
    match face.len() {
        0..=2 => {}
        3 => out.push([face[0], face[1], face[2]]),
        n => {
            let Some(flat) = project(positions, face) else {
                fan(face, out);
                return;
            };
            if n > MAX_CLIPPED || is_convex(&flat) {
                fan(face, out);
            } else {
                ear_clip(&flat, face, out);
            }
        }
    }
}

fn fan(face: &[u32], out: &mut Vec<[u32; 3]>) {
    for i in 1..face.len() - 1 {
        out.push([face[0], face[i], face[i + 1]]);
    }
}

/// The face's corners in 2D, on the coordinate plane its normal is closest to, oriented so the
/// polygon runs anticlockwise. `None` when a corner is out of range or the face has no area.
fn project(positions: &[[f32; 3]], face: &[u32]) -> Option<Vec<[f64; 2]>> {
    let pts: Vec<[f64; 3]> = face
        .iter()
        .map(|&i| positions.get(i as usize).map(|p| p.map(f64::from)))
        .collect::<Option<_>>()?;
    // Newell's normal: robust for any simple polygon, convex or not.
    let mut n = [0f64; 3];
    for (i, a) in pts.iter().enumerate() {
        let b = pts[(i + 1) % pts.len()];
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let axis = (0..3).max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))?;
    if n[axis] == 0.0 || !n[axis].is_finite() {
        return None;
    }
    // Drop the dominant axis; swap the other two when the normal points down it, so the
    // polygon reads anticlockwise.
    let (u, v) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    let (u, v) = if n[axis] > 0.0 { (u, v) } else { (v, u) };
    Some(pts.iter().map(|p| [p[u], p[v]]).collect())
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn is_convex(p: &[[f64; 2]]) -> bool {
    let n = p.len();
    (0..n).all(|i| cross(p[(i + n - 1) % n], p[i], p[(i + 1) % n]) >= 0.0)
}

/// Ear clipping of an anticlockwise simple polygon. A polygon that isn't simple (no ear can
/// be found) has its remainder fanned, so every face still draws.
fn ear_clip(p: &[[f64; 2]], face: &[u32], out: &mut Vec<[u32; 3]>) {
    let mut ring: Vec<usize> = (0..p.len()).collect();
    let inside = |a: [f64; 2], b: [f64; 2], c: [f64; 2], q: [f64; 2]| {
        cross(a, b, q) >= 0.0 && cross(b, c, q) >= 0.0 && cross(c, a, q) >= 0.0
    };
    while ring.len() > 3 {
        let m = ring.len();
        let ear = (0..m).find(|&k| {
            let (a, b, c) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
            if cross(p[a], p[b], p[c]) <= 0.0 {
                return false; // reflex or flat: not an ear
            }
            // No other remaining corner may lie in the ear. Only reflex corners can, but
            // testing all keeps this short; faces here are small.
            ring.iter().all(|&j| {
                j == a || j == b || j == c || p[j] == p[a] || p[j] == p[b] || p[j] == p[c] || {
                    !inside(p[a], p[b], p[c], p[j])
                }
            })
        });
        let Some(k) = ear else {
            let rest: Vec<u32> = ring.iter().map(|&i| face[i]).collect();
            fan(&rest, out);
            return;
        };
        let (a, b, c) = (ring[(k + m - 1) % m], ring[k], ring[(k + 1) % m]);
        out.push([face[a], face[b], face[c]]);
        ring.remove(k);
    }
    out.push([face[ring[0]], face[ring[1]], face[ring[2]]]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_default(src: &str) -> Result<Model, MeshError> {
        crate::parse_off(src.as_bytes(), &Limits::default())
    }

    /// Twice a triangle's signed area along +Z, for winding checks.
    fn z_area(m: &Model, t: &[u32; 3]) -> f32 {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    }

    #[test]
    fn an_uncoloured_cube_of_quads_becomes_triangles() {
        // OpenSCAD's `cube(10)`, as it writes it.
        let src = "OFF\n8 6 0\n0 0 0 \n10 0 0 \n0 10 0 \n10 10 0 \n0 0 10 \n10 0 10 \n\
                   0 10 10 \n10 10 10 \n4 0 2 3 1\n4 4 5 7 6\n4 0 1 5 4\n4 1 3 7 5\n\
                   4 3 2 6 7\n4 2 0 4 6\n";
        let m = parse_default(src).unwrap();
        assert_eq!(m.format, ModelFormat::Off);
        assert_eq!(m.triangles.len(), 12);
        assert_eq!(
            m.triangle_colors, None,
            "uncoloured: the model colour applies"
        );
        assert_eq!(m.bounds().unwrap().size(), [10.0, 10.0, 10.0]);
    }

    #[test]
    fn colours_are_kept_and_openscads_default_reads_as_uncoloured() {
        let src = "OFF\n4 2 0\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n\
                   3 0 1 2 255 0 0\n3 1 3 2 249 215 44\n";
        let m = parse_default(src).unwrap();
        assert_eq!(m.triangle_colors, Some(vec![[255, 0, 0], DEFAULT_COLOR]));
        // A design whose only colour is OpenSCAD's own default colours nothing.
        let src = "OFF\n3 1 0\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2 249 215 44\n";
        assert_eq!(parse_default(src).unwrap().triangle_colors, None);
    }

    #[test]
    fn float_colours_alpha_comments_and_counts_on_the_header() {
        let src = "OFF 3 1 0 # counts here\n# a comment\n0 0 0\n1 0 0\n0 1 0\n\
                   3 0 1 2 0.0 0.5 1.0 0.25\n";
        let m = parse_default(src).unwrap();
        assert_eq!(m.triangle_colors, Some(vec![[0, 128, 255]]));
    }

    #[test]
    fn a_concave_face_is_ear_clipped_not_fanned() {
        // The arrowhead OpenSCAD writes as one face: (0,0) (10,0) (10,10) (5,3) (0,10). A fan
        // from corner 0 would cover the notch above (5,3).
        let src = "OFF\n5 1 0\n0 0 0\n10 0 0\n10 10 0\n5 3 0\n0 10 0\n5 0 1 2 3 4\n";
        let m = parse_default(src).unwrap();
        assert_eq!(m.triangles.len(), 3);
        let area: f32 = m.triangles.iter().map(|t| z_area(&m, t)).sum();
        // The polygon's area is 100 - 35 = 65 (twice that is 130), and every triangle keeps
        // the face's anticlockwise winding.
        assert!(
            (area - 130.0).abs() < 1e-3,
            "covers the polygon exactly: {area}"
        );
        assert!(m.triangles.iter().all(|t| z_area(&m, t) > 0.0));
        // The notch's centre is in no triangle.
        let q = [5.0, 7.0];
        let inside = m.triangles.iter().any(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let s = |p: [f32; 3], r: [f32; 3]| {
                (r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])
            };
            s(a, b) >= 0.0 && s(b, c) >= 0.0 && s(c, a) >= 0.0
        });
        assert!(!inside);
    }

    #[test]
    fn a_face_turned_away_keeps_its_winding() {
        // The same arrowhead, wound clockwise as seen from +Z (its normal points down).
        let src = "OFF\n5 1 0\n0 0 0\n0 10 0\n5 3 0\n10 10 0\n10 0 0\n5 0 1 2 3 4\n";
        let m = parse_default(src).unwrap();
        assert_eq!(m.triangles.len(), 3);
        assert!(m.triangles.iter().all(|t| z_area(&m, t) < 0.0));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        for src in [
            "",
            "PLY\n",
            "OFF\n",
            "OFF\n2 1 0\n0 0 0\n",
            "OFF\n3 1 0\n0 0 0\n1 0 0\n0 1 0\n3 0 1\n",
            "OFF\n3 1 0\n0 0 0\n1 0 x\n0 1 0\n3 0 1 2\n",
            "OFF\n99999999 1 0\n",
        ] {
            assert!(parse_default(src).is_err(), "{src:?}");
        }
        // An index past the vertices is dropped by sanitize, not followed.
        let m = parse_default("OFF\n3 2 0\n0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n3 0 1 7\n").unwrap();
        assert_eq!(m.triangles.len(), 1);
        assert_eq!(m.facts.skipped_triangles, 1);
    }

    #[test]
    fn the_triangle_limit_is_checked_before_the_faces_are_kept() {
        let limits = Limits {
            max_triangles: 1,
            ..Limits::default()
        };
        let src = "OFF\n4 1 0\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3\n";
        assert!(matches!(
            crate::parse_off(src.as_bytes(), &limits),
            Err(MeshError::TooLarge(_))
        ));
    }

    #[test]
    fn junk_never_panics() {
        use proptest::prelude::*;
        let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(500));
        runner
            .run(&"OFF\n[0-9 .\\n#-]{0,200}", |src| {
                let _ = parse_default(&src);
                Ok(())
            })
            .unwrap();
    }
}
