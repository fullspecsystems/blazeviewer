//! **STEP** (ISO 10303-21, `.step` / `.stp`): the CAD exchange format (task #154's STEP verdict,
//! built 2026-12-01).
//!
//! Unlike every other format here, STEP holds exact geometry rather than triangles: planes,
//! cylinders, cones, tori and NURBS surfaces trimmed by edge loops, grouped into solids and
//! placed by an assembly tree. So it is tessellated on the way in, by monstertruck (a pure-Rust
//! B-rep kernel): each part is meshed once, to within 0.01% of its size (see [`PART_CHORD`]),
//! which reads as smooth on a 5K display, and then placed once per instance.
//!
//! Not yet: colours (AP214 styled items), AP242's ready-tessellated shapes, and placing parts in
//! assemblies whose structure monstertruck's assembly reader doesn't follow (their parts are
//! drawn where their own coordinates put them). Z-up is assumed, as for every format here, so a
//! part from a Y-up CAD tool lies on its back until it is turned.
//!
//! Hostile input: the kernel isn't fuzzed, and it panicked on 2 of the 35 real files it was
//! chosen on, so a panic here is reported as a malformed file. `blaze-decode` and the live view
//! catch panics too; this keeps the guarantee inside the crate, where the property test sees it.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};

use monstertruck_assembly::assy::*;
use monstertruck_io::step::load::step_geometry::{Curve3D, Surface};
use monstertruck_io::step::load::{convert::*, *};
use monstertruck_meshing::prelude::*;
use monstertruck_topology::compress::*;

use crate::{Limits, MeshError, Model, ModelFormat, Units};

/// The first token of every STEP file (ISO 10303-21 §5).
const MAGIC: &[u8] = b"ISO-10303-21;";

/// Largest STEP file we try. The kernel holds the whole entity table in memory, several times
/// the text's size, so this is far below the general part limit. Real parts run to a few MB;
/// a 100 MB assembly is already exceptional.
const MAX_STEP_BYTES: u64 = 256 << 20;

/// A metadata value's longest length, as for 3MF.
const MAX_METADATA_LEN: usize = 256;

/// A shell after meshing: one optional triangle mesh per face (`None` = the face failed).
type MeshedShell = CompressedShell<Point3, PolylineCurve<Point3>, Option<PolygonMesh>>;

/// Whether `bytes` open like a STEP file: [`MAGIC`] after an optional byte-order mark,
/// whitespace and `/* */` comments. `.stp` is also SystemTap's script extension, so the
/// extension alone never decides.
pub fn looks_like_step(bytes: &[u8]) -> bool {
    let mut b = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    loop {
        let skip = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
        b = &b[skip..];
        match b.strip_prefix(b"/*") {
            Some(rest) => match rest.windows(2).position(|w| w == b"*/") {
                Some(end) => b = &rest[end + 2..],
                None => return false,
            },
            None => return b.starts_with(MAGIC),
        }
    }
}

pub(crate) fn parse(bytes: &[u8], limits: &Limits) -> Result<Model, MeshError> {
    if !looks_like_step(bytes) {
        return Err(MeshError::Malformed("not an ISO 10303-21 file".into()));
    }
    let cap = MAX_STEP_BYTES.min(limits.max_part_bytes);
    if bytes.len() as u64 > cap {
        return Err(MeshError::TooLarge(format!(
            "{} MB of STEP (limit {} MB)",
            bytes.len() >> 20,
            cap >> 20
        )));
    }
    let mut model = catch_unwind(AssertUnwindSafe(|| tessellate(bytes, limits)))
        .map_err(|_| MeshError::Malformed("STEP geometry the kernel couldn't handle".into()))??;
    model.facts.units = length_unit(bytes);
    if let Some(app) = originating_system(bytes) {
        model.facts.metadata.push(("Application".into(), app));
    }
    Ok(model)
}

/// How closely a part's mesh follows its true surfaces: 0.01% of the part's size. On a 5K
/// display a part fills about 2,500 pixels at its starting view, so this is a quarter-pixel at
/// most, and fillets and holes stay round. Measured on the selection corpus (2026-12-01):
/// 0.1% (monstertruck's example setting) left visible flats on 5 mm fillets, and was also
/// slower overall (5.3 s against 2.6 s for the corpus, its worst file 3.2 s against 0.3 s): the
/// coarse setting sends the kernel into slow refinement on hard faces. The largest file meshed
/// to 396k triangles.
const PART_CHORD: f64 = 1e-4;
/// The floor, as a fraction of the largest part's size, so the 500 screws of a big assembly
/// aren't each meshed as finely as the frame they hold. A single part is unaffected.
const LARGEST_CHORD: f64 = 5e-5;

/// The reader calls itself for each list in a list, and nothing catches it when its stack is full. Real files have three or
/// four of them.
fn nests_too_deeply(bytes: &[u8]) -> bool {
    const DEEPEST: usize = 100;
    let (mut depth, mut at) = (0usize, 0);
    let after = |from: usize, end: &[u8]| {
        let rest = bytes.get(from..).unwrap_or_default();
        let found = rest.windows(end.len()).position(|w| w == end);
        found.map_or(bytes.len(), |i| from + i + end.len())
    };
    while let Some(&b) = bytes.get(at) {
        at = match b {
            b'\'' => after(at + 1, b"'"),
            b'/' if bytes.get(at + 1) == Some(&b'*') => after(at + 2, b"*/"),
            _ => at + 1,
        };
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > DEEPEST {
            return true;
        }
    }
    false
}

/// Read the B-rep, mesh each part once and place it once per instance. The assembly tree
/// gives the placements; when it yields nothing (monstertruck doesn't follow every exporter's
/// product structure), every shell is meshed where it stands. Two passes either way: read and
/// measure every part, then mesh each to a tolerance that knows the largest.
fn tessellate(bytes: &[u8], limits: &Limits) -> Result<Model, MeshError> {
    if nests_too_deeply(bytes) {
        return Err(MeshError::Malformed("STEP: lists nested too deeply".into()));
    }
    let table =
        Table::from_step_bytes(bytes).map_err(|e| MeshError::Malformed(format!("STEP: {e}")))?;
    let mut model = Model::new(ModelFormat::Step);
    let mut objects = 0u32;
    if let Ok(assy) = table.step_assy() {
        let largest = AtomicU64::new(0);
        let read = assy.par_map(
            |ProductEntity { shape: indices, .. }: &ProductEntity| NodeEntity {
                shape: measured(
                    indices
                        .iter()
                        .filter_map(|idx| part_shells(&table, *idx))
                        .flatten(),
                    &largest,
                ),
                attrs: (),
            },
            |EdgeEntity { matrix, .. }: &AssembleEntity| EdgeEntity {
                matrix: Matrix4::try_from(matrix).unwrap_or_else(|_| Matrix4::identity()),
                attrs: (),
            },
        );
        let largest = f64::from_bits(largest.into_inner());
        let budget = TriangleBudget::new(limits.max_triangles);
        let meshed = read.par_map(
            |NodeEntity { shape, .. }: &NodeEntity<Vec<Measured>, ()>| NodeEntity {
                shape: mesh_within(
                    &budget,
                    shape,
                    |(shell, size)| mesh_shell(shell, *size, largest),
                    shell_triangles,
                ),
                attrs: (),
            },
            |EdgeEntity { matrix, .. }: &EdgeEntity<Matrix4, ()>| EdgeEntity {
                matrix: *matrix,
                attrs: (),
            },
        );
        if budget.spent() {
            return Err(MeshError::TooLarge(format!(
                "over {} triangles once meshed",
                limits.max_triangles
            )));
        }
        let mut placed = 0;
        for top in meshed.top_nodes() {
            for path in meshed.paths_iter(top.index()) {
                placed += 1;
                if placed > crate::MAX_PLACED {
                    return Err(MeshError::TooLarge("too many parts once placed".into()));
                }
                let shells = path.terminal_node().shape();
                if shells.is_empty() {
                    continue;
                }
                objects += 1;
                let m = path.matrix();
                for shell in shells {
                    append(&mut model, shell, &m, limits)?;
                }
            }
        }
    }
    if model.is_empty() {
        let largest = AtomicU64::new(0);
        let shells = measured(
            table
                .shell
                .values()
                .filter_map(|s| table.to_compressed_shell(s).ok()),
            &largest,
        );
        let largest = f64::from_bits(largest.into_inner());
        objects = shells.len() as u32;
        for (shell, size) in &shells {
            let meshed = mesh_shell(shell, *size, largest);
            append(&mut model, &meshed, &Matrix4::identity(), limits)?;
        }
    }
    model.facts.objects = objects;
    Ok(model)
}

/// A triangle budget shared by the parallel meshing workers (task #172: a preview's limits). Once
/// it is spent, the rest of an assembly isn't meshed at all, so an oversized STEP is refused
/// after meshing about one part per worker past the cap, rather than after meshing every part.
/// It counts each part's mesh once; instances are counted again as they are placed (`append`).
struct TriangleBudget {
    max: u64,
    used: AtomicU64,
}

impl TriangleBudget {
    fn new(max: usize) -> TriangleBudget {
        TriangleBudget {
            max: max as u64,
            used: AtomicU64::new(0),
        }
    }

    fn spent(&self) -> bool {
        self.used.load(Ordering::Relaxed) > self.max
    }
}

/// Mesh `items` in order while `budget` lasts, charging each result's triangle count.
fn mesh_within<T, M>(
    budget: &TriangleBudget,
    items: &[T],
    mesh: impl Fn(&T) -> M,
    triangles: impl Fn(&M) -> u64,
) -> Vec<M> {
    let mut out = Vec::new();
    for item in items {
        if budget.spent() {
            break;
        }
        let m = mesh(item);
        budget.used.fetch_add(triangles(&m), Ordering::Relaxed);
        out.push(m);
    }
    out
}

fn shell_triangles(shell: &MeshedShell) -> u64 {
    shell
        .faces
        .iter()
        .filter_map(|f| f.surface.as_ref())
        .map(|m| m.faces().triangle_iter().count() as u64)
        .sum()
}

/// The shells of one shape item: a solid's boundaries, or a surface model's shells.
fn part_shells(table: &Table, idx: u64) -> Option<Vec<CompressedShell<Point3, Curve3D, Surface>>> {
    if let Some(solid) = table.manifold_solid_brep.get(&idx) {
        Some(table.to_compressed_solid(solid).ok()?.boundaries)
    } else {
        table
            .to_compressed_shells(table.shell_based_surface_model.get(&idx)?)
            .ok()
    }
}

/// A shell read from the file, with its size (the diagonal of its extent).
type Measured = (CompressedShell<Point3, Curve3D, Surface>, f64);

/// Measure `shells`, raising `largest` (an `f64`'s bits: for non-negative values the bit
/// order is the numeric order) to the biggest. A shell with no finite extent is broken
/// geometry and is dropped: meshing it to the kernel's own tolerance could run away.
fn measured(
    shells: impl Iterator<Item = CompressedShell<Point3, Curve3D, Surface>>,
    largest: &AtomicU64,
) -> Vec<Measured> {
    shells
        .filter_map(|shell| {
            let size = shell_bounds(&shell).diameter();
            (size.is_finite() && size >= 0.0).then(|| {
                largest.fetch_max(size.to_bits(), Ordering::Relaxed);
                (shell, size)
            })
        })
        .collect()
}

/// Mesh a shell of `size` (see [`PART_CHORD`]), never finer than the kernel's own tolerance.
fn mesh_shell(
    shell: &CompressedShell<Point3, Curve3D, Surface>,
    size: f64,
    largest: f64,
) -> MeshedShell {
    shell.robust_triangulation(chord(size, largest))
}

/// The meshing tolerance for a part of `size` in a file whose largest part is `largest`.
fn chord(size: f64, largest: f64) -> f64 {
    (size * PART_CHORD)
        .max(largest * LARGEST_CHORD)
        .max(TOLERANCE)
}

/// A shell's extent from its vertices, points along its edges and its faces' corners and
/// middles: vertices alone can miss a whole cylinder side. Adapted from monstertruck-io's
/// `step-to-mesh` example (Apache-2.0).
fn shell_bounds<C, S>(shell: &CompressedShell<Point3, C, S>) -> BoundingBox<Point3>
where
    C: ParametricCurve3D + BoundedCurve,
    S: ParametricSurface3D,
{
    let mut b: BoundingBox<Point3> = shell.vertices.iter().collect();
    for edge in &shell.edges {
        let (t0, t1) = edge.curve.range_tuple();
        for i in 0..=4 {
            b.push(edge.curve.subs(t0 + (t1 - t0) * i as f64 / 4.0));
        }
    }
    for face in &shell.faces {
        if let (Some((u0, u1)), Some((v0, v1))) = face.surface.try_range_tuple() {
            for (u, v) in [
                (u0, v0),
                (u1, v0),
                (u0, v1),
                (u1, v1),
                ((u0 + u1) / 2.0, (v0 + v1) / 2.0),
            ] {
                b.push(face.surface.subs(u, v));
            }
        }
    }
    b
}

/// Add a meshed shell to `model`, placed by `m`. Faces the kernel couldn't mesh are left out.
fn append(
    model: &mut Model,
    shell: &MeshedShell,
    m: &Matrix4,
    limits: &Limits,
) -> Result<(), MeshError> {
    for face in &shell.faces {
        let Some(mesh) = &face.surface else {
            continue;
        };
        let n = mesh.faces().triangle_iter().count();
        if model.triangles.len() + n > limits.max_triangles {
            return Err(MeshError::TooLarge(format!(
                "over {} triangles once meshed",
                limits.max_triangles
            )));
        }
        let base = u32::try_from(model.positions.len())
            .map_err(|_| MeshError::TooLarge("too many vertices".into()))?;
        model.positions.extend(mesh.positions().iter().map(|p| {
            let q = m.transform_point(*p);
            [q.x as f32, q.y as f32, q.z as f32]
        }));
        // An index past the face's vertices lands on another face's, or nowhere; `sanitize`
        // drops the latter, and the kernel never writes the former.
        let idx = |i: usize| base.saturating_add(u32::try_from(i).unwrap_or(u32::MAX));
        model.triangles.extend(
            mesh.faces()
                .triangle_iter()
                .map(|t| [idx(t[0].pos), idx(t[1].pos), idx(t[2].pos)]),
        );
    }
    Ok(())
}

/// The DATA section's entities, `#id = body`, split on `;` outside strings. Header entries
/// (no `#id`) are skipped.
fn entities(text: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut rest = text;
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let mut quoted = false;
            let end = rest
                .iter()
                .position(|&c| {
                    if c == b'\'' {
                        quoted = !quoted;
                    }
                    c == b';' && !quoted
                })
                .unwrap_or(rest.len());
            let entity = &rest[..end];
            rest = rest.get(end + 1..).unwrap_or(&[]);
            let entity = entity.trim_ascii();
            let Some(after) = entity.strip_prefix(b"#") else {
                continue;
            };
            let digits = after.iter().take_while(|c| c.is_ascii_digit()).count();
            let Ok(id) = std::str::from_utf8(&after[..digits])
                .unwrap_or("")
                .parse::<u64>()
            else {
                continue;
            };
            if let Some(body) = after[digits..].trim_ascii_start().strip_prefix(b"=") {
                return Some((id, body));
            }
        }
        None
    })
}

/// The length unit the file's geometry is in: the one its `GLOBAL_UNIT_ASSIGNED_CONTEXT`
/// names, else the first `LENGTH_UNIT` written. Files define units they don't use (NIST's
/// exports define millimetres and then assign inches), so the first one isn't enough.
fn length_unit(text: &[u8]) -> Units {
    let mut units: HashMap<u64, &[u8]> = HashMap::new();
    let mut first = None;
    let mut assigned = Vec::new();
    for (id, body) in entities(text) {
        if contains(body, b"LENGTH_UNIT") {
            units.insert(id, body);
            first.get_or_insert(id);
        }
        if assigned.is_empty() {
            if let Some(at) = find(body, b"GLOBAL_UNIT_ASSIGNED_CONTEXT") {
                let refs = &body[at..];
                let refs = &refs[..refs.iter().position(|&c| c == b')').unwrap_or(refs.len())];
                assigned = refs
                    .split(|&c| c == b'#')
                    .skip(1)
                    .filter_map(|r| {
                        let d = r.iter().take_while(|c| c.is_ascii_digit()).count();
                        std::str::from_utf8(&r[..d]).ok()?.parse::<u64>().ok()
                    })
                    .collect();
            }
        }
    }
    assigned
        .iter()
        .find_map(|id| units.get(id))
        .or_else(|| units.get(&first?))
        .map_or(Units::Unknown, |body| classify_unit(body))
}

fn classify_unit(body: &[u8]) -> Units {
    let b: Vec<u8> = body
        .iter()
        .filter(|c| !c.is_ascii_whitespace())
        .map(u8::to_ascii_uppercase)
        .collect();
    if let Some(at) = find(&b, b"SI_UNIT(") {
        let args = &b[at + 8..];
        return if args.starts_with(b".MILLI.,.METRE.") {
            Units::Millimetre
        } else if args.starts_with(b".CENTI.,.METRE.") {
            Units::Centimetre
        } else if args.starts_with(b".MICRO.,.METRE.") {
            Units::Micron
        } else if args.starts_with(b"$,.METRE.") {
            Units::Metre
        } else {
            Units::Unknown
        };
    }
    if let Some(at) = find(&b, b"CONVERSION_BASED_UNIT('") {
        let name = &b[at + 23..];
        let name = &name[..name.iter().position(|&c| c == b'\'').unwrap_or(0)];
        return match name {
            b"INCH" => Units::Inch,
            b"FOOT" => Units::Foot,
            b"MILLIMETRE" | b"MILLIMETER" => Units::Millimetre,
            b"CENTIMETRE" | b"CENTIMETER" => Units::Centimetre,
            b"METRE" | b"METER" => Units::Metre,
            _ => Units::Unknown,
        };
    }
    Units::Unknown
}

/// The application that wrote the file: `FILE_NAME`'s originating system, else its
/// preprocessor (the translator, such as "Open CASCADE 7.8").
fn originating_system(text: &[u8]) -> Option<String> {
    let header = &text[..find(text, b"DATA;").unwrap_or(text.len())];
    let at = find(header, b"FILE_NAME")?;
    let open = at + header[at..].iter().position(|&c| c == b'(')? + 1;
    // Split FILE_NAME's arguments on top-level commas, minding nesting and quotes.
    let (mut args, mut depth, mut quoted, mut from) = (Vec::new(), 0usize, false, open);
    for (i, &c) in header.iter().enumerate().skip(open) {
        match c {
            b'\'' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted && depth == 0 => {
                args.push(&header[from..i]);
                break;
            }
            b')' if !quoted => depth -= 1,
            b',' if !quoted && depth == 0 => {
                args.push(&header[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    let string = |arg: &[u8]| -> Option<String> {
        let s = arg.trim_ascii().strip_prefix(b"'")?.strip_suffix(b"'")?;
        let s = String::from_utf8_lossy(s).replace("''", "'");
        let s: String = s
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_METADATA_LEN)
            .collect();
        (!s.is_empty()).then_some(s)
    };
    args.get(5)
        .and_then(string)
        .or_else(|| args.get(4).and_then(string))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ModelFormat, Units};

    const BOX: &[u8] = include_bytes!("../tests/fixtures/box.step");
    const CYLINDER: &[u8] = include_bytes!("../tests/fixtures/cylinder.step");

    fn near(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn lists_inside_lists_dont_overflow() {
        let small = std::thread::Builder::new().stack_size(2 << 20);
        let worker = small.spawn(|| {
            let file = format!("ISO-10303-21;HEADER;A({}", "(".repeat(200_000));
            parse(file.as_bytes(), &Limits::default()).err().unwrap()
        });
        let said = worker.unwrap().join().unwrap();
        assert!(matches!(said, MeshError::Malformed(_)), "{said:?}");
        assert!(!nests_too_deeply(BOX) && !nests_too_deeply(CYLINDER));
        assert!(!nests_too_deeply(
            "A('((((((');/*(((*/".repeat(99).as_bytes()
        ));
        assert!(nests_too_deeply(
            format!("/*'*/{}", "(".repeat(101)).as_bytes()
        ));
    }

    #[test]
    fn a_step_file_is_recognized_by_its_first_line() {
        assert!(looks_like_step(b"ISO-10303-21;\nHEADER;"));
        assert!(looks_like_step(b"\xEF\xBB\xBF  \r\nISO-10303-21;"));
        assert!(looks_like_step(b"/* exported */ ISO-10303-21;"));
        assert!(looks_like_step(BOX));
        // `.stp` is also SystemTap's script extension.
        assert!(!looks_like_step(
            b"#!/usr/bin/env stap\nprobe begin { exit() }"
        ));
        assert!(!looks_like_step(b""));
        assert!(!looks_like_step(b"ISO-10303"));
    }

    #[test]
    fn a_systemtap_script_is_not_a_model() {
        let err = parse(b"probe begin { printf(\"hi\") exit() }", &Limits::default());
        assert!(matches!(err, Err(MeshError::Malformed(_))), "{err:?}");
    }

    #[test]
    fn a_box_tessellates_to_its_size() {
        let m = parse(BOX, &Limits::default()).unwrap();
        assert_eq!(m.format, ModelFormat::Step);
        assert!(!m.is_empty());
        let s = m.bounds().unwrap().size();
        assert!(
            near(s[0], 10.0, 1e-3) && near(s[1], 20.0, 1e-3) && near(s[2], 5.0, 1e-3),
            "{s:?}"
        );
        assert_eq!(m.facts.units, Units::Millimetre);
        assert_eq!(m.facts.objects, 1);
        assert!(
            m.facts.metadata.contains(&(
                "Application".to_string(),
                "blaze-mesh test fixture".to_string()
            )),
            "{:?}",
            m.facts.metadata
        );
        assert!(m.triangle_colors.is_none(), "STEP colours aren't read yet");
    }

    /// A curved face is meshed, not dropped, and finely enough to look round: every vertex
    /// lies on the cylinder, and there are many of them around it.
    #[test]
    fn a_cylinder_is_meshed_round() {
        let m = parse(CYLINDER, &Limits::default()).unwrap();
        let s = m.bounds().unwrap().size();
        assert!(
            near(s[0], 10.0, 0.05) && near(s[1], 10.0, 0.05) && near(s[2], 20.0, 1e-3),
            "{s:?}"
        );
        let used: std::collections::BTreeSet<u32> = m.triangles.iter().flatten().copied().collect();
        for &i in &used {
            let p = m.positions[i as usize];
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!(r <= 5.0 + 1e-3, "outside the cylinder: {p:?}");
        }
        let on_rim = used
            .iter()
            .filter(|&&i| {
                let p = m.positions[i as usize];
                near((p[0] * p[0] + p[1] * p[1]).sqrt(), 5.0, 1e-3)
            })
            .count();
        assert!(on_rim >= 64, "only {on_rim} rim vertices");
    }

    /// Round enough to look round: the top rim's widest gap between vertices bulges from the
    /// true circle by no more than the meshing tolerance (the sagitta of that gap).
    #[test]
    fn a_cylinder_rim_stays_within_the_tolerance() {
        let m = parse(CYLINDER, &Limits::default()).unwrap();
        let mut angles: Vec<f32> = m
            .triangles
            .iter()
            .flatten()
            .map(|&i| m.positions[i as usize])
            .filter(|p| {
                near(p[2], 20.0, 1e-4) && near((p[0] * p[0] + p[1] * p[1]).sqrt(), 5.0, 1e-3)
            })
            .map(|p| p[1].atan2(p[0]))
            .collect();
        angles.sort_by(f32::total_cmp);
        angles.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        let wrap = angles[0] + std::f32::consts::TAU - angles[angles.len() - 1];
        let gap = angles.windows(2).map(|w| w[1] - w[0]).fold(wrap, f32::max);
        let sagitta = 5.0 * (1.0 - (gap / 2.0).cos());
        let size = (10.0f32 * 10.0 + 10.0 * 10.0 + 20.0 * 20.0).sqrt();
        assert!(
            sagitta <= size * PART_CHORD as f32 * 1.5,
            "{} rim vertices, widest gap {gap} rad, sagitta {sagitta}",
            angles.len()
        );
    }

    /// Each part is meshed relative to its own size, but a small part in a big assembly stops
    /// at a floor set by the largest, and nothing goes below the kernel's tolerance.
    #[test]
    fn the_chord_follows_the_part_with_a_floor() {
        assert_eq!(chord(100.0, 100.0), 100.0 * PART_CHORD);
        assert_eq!(chord(1.0, 1000.0), 1000.0 * LARGEST_CHORD);
        assert_eq!(chord(0.0, 0.0), TOLERANCE);
    }

    #[test]
    fn inches_are_read_and_sized() {
        let text = String::from_utf8(BOX.to_vec()).unwrap().replace(
            "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )",
            "( CONVERSION_BASED_UNIT('INCH',#15) LENGTH_UNIT() NAMED_UNIT(*) )",
        );
        let m = parse(text.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(m.facts.units, Units::Inch);
        let mm = m.size_mm().unwrap();
        assert!(
            (mm[0] - 254.0).abs() < 0.1 && (mm[2] - 127.0).abs() < 0.1,
            "{mm:?}"
        );
    }

    /// The units the file's geometry context names, not just the first length unit written:
    /// NIST's exports define millimetres and then assign a conversion-based unit.
    #[test]
    fn the_unit_comes_from_the_global_context() {
        let nist = b"DATA;\n#4360=(\nLENGTH_UNIT()\nNAMED_UNIT(*)\nSI_UNIT(.MILLI.,.METRE.)\n);\n\
            #10068=(\nCONVERSION_BASED_UNIT('INCH',#10070)\nLENGTH_UNIT()\nNAMED_UNIT(#10069)\n);\n\
            #20=(GEOMETRIC_REPRESENTATION_CONTEXT(3)\nGLOBAL_UNIT_ASSIGNED_CONTEXT((#10068,#4359,#4358))\n\
            REPRESENTATION_CONTEXT('',''));\nENDSEC;";
        assert_eq!(length_unit(nist), Units::Inch);
        assert_eq!(
            length_unit(b"#7 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) );"),
            Units::Metre
        );
        assert_eq!(
            length_unit(b"#7=(CONVERSION_BASED_UNIT('MILLIMETRE',#8)LENGTH_UNIT()NAMED_UNIT(#9));"),
            Units::Millimetre
        );
        assert_eq!(
            length_unit(b"#7=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));"),
            Units::Centimetre
        );
        // A semicolon inside a string doesn't end an entity.
        assert_eq!(
            length_unit(b"#1=PRODUCT('a;b','',''); #7=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));"),
            Units::Millimetre
        );
        assert_eq!(length_unit(b"no units here"), Units::Unknown);
    }

    #[test]
    fn the_application_comes_from_the_header() {
        let header = b"ISO-10303-21;\nHEADER;\nFILE_NAME('C:\\\\parts\\\\x.stp','2015-01-01T00:00:00',('Bob'),('ACME, Inc.'),\n\
            'ST-DEVELOPER v16','SOLIDWORKS 2015','');\nENDSEC;";
        assert_eq!(
            originating_system(header).as_deref(),
            Some("SOLIDWORKS 2015")
        );
        // An empty originating system falls back to the translator.
        let header = b"FILE_NAME('','',(''),(''),'Open CASCADE 7.8','','');";
        assert_eq!(
            originating_system(header).as_deref(),
            Some("Open CASCADE 7.8")
        );
        // Quotes are doubled inside a string.
        let header = b"FILE_NAME('','',(''),(''),'','Bob''s CAD','');";
        assert_eq!(originating_system(header).as_deref(), Some("Bob's CAD"));
        assert_eq!(originating_system(b"HEADER;ENDSEC;"), None);
    }

    #[test]
    fn junk_after_a_valid_first_line_is_an_error() {
        let err = parse(
            b"ISO-10303-21;\nHEADER;\nthis is not STEP (((",
            &Limits::default(),
        );
        assert!(matches!(err, Err(MeshError::Malformed(_))), "{err:?}");
    }

    #[test]
    fn meshing_stops_once_the_budget_is_spent() {
        // Four parts of 3 triangles each under a 5-triangle cap: the first two are meshed (the
        // second spends the budget), the last two never are.
        let budget = TriangleBudget::new(5);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let meshed = mesh_within(
            &budget,
            &[1u8, 2, 3, 4],
            |_| {
                calls.fetch_add(1, Ordering::Relaxed);
                3u64
            },
            |&n| n,
        );
        assert_eq!(meshed, vec![3, 3]);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert!(budget.spent());
        // Under the cap nothing is skipped.
        let roomy = TriangleBudget::new(100);
        assert_eq!(mesh_within(&roomy, &[1u8, 2], |_| 3u64, |&n| n).len(), 2);
        assert!(!roomy.spent());
    }

    #[test]
    fn the_triangle_cap_holds() {
        let tight = Limits {
            max_triangles: 4,
            ..Limits::default()
        };
        assert!(matches!(parse(BOX, &tight), Err(MeshError::TooLarge(_))));
    }

    /// The 35-file corpus the kernel was chosen on (NIST's PMI test cases plus two
    /// OpenCASCADE exports). Not in the repo: point `PB_STEP_CORPUS` at a folder of STEP files.
    #[test]
    #[ignore = "needs PB_STEP_CORPUS"]
    fn the_corpus_meshes() {
        let Ok(dir) = std::env::var("PB_STEP_CORPUS") else {
            return;
        };
        let mut files = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| {
                    x.eq_ignore_ascii_case("stp") || x.eq_ignore_ascii_case("step")
                }) {
                    files.push(p);
                }
            }
        }
        files.sort();
        let mut meshed = 0;
        for p in &files {
            let bytes = std::fs::read(p).unwrap();
            let t = std::time::Instant::now();
            let r = parse(&bytes, &Limits::default());
            let ms = t.elapsed().as_millis();
            match &r {
                Ok(m) if !m.is_empty() => {
                    meshed += 1;
                    eprintln!(
                        "ok   {ms:>6} ms {:>8} tris {:?} {:?} {}",
                        m.triangles.len(),
                        m.facts.units,
                        m.size_mm().map(|s| s.map(|c| c.round())),
                        p.display()
                    );
                }
                _ => eprintln!("FAIL {ms:>6} ms {r:?} {}", p.display()),
            }
        }
        eprintln!("{meshed} of {} meshed", files.len());
        assert!(
            meshed * 10 >= files.len() * 9,
            "{meshed} of {}",
            files.len()
        );
    }
}
