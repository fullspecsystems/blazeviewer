//! **3D models** (task #151; plan: `.taskmaster/docs/3d-models-plan.md`).
//!
//! Bytes in, one canonical [`Model`] out, then a still picture of it ([`raster`]). Pure: no
//! `std::fs`, no GPU, no platform code, so every parser is unit-testable and fuzzable, and the
//! live 3D view (task #153) can reuse the same model and camera on the GPU.
//!
//! Every format is lowered to **Z-up**, the axis 3MF mandates and the 3D-printing convention
//! for STL. Y-up formats (OBJ) are rotated at parse time, so the camera never has to ask.
//!
//! Parsers treat their input as hostile: sizes are checked before anything is allocated
//! ([`Limits`]), indices are validated, non-finite vertices are dropped, and a 3MF's component
//! tree is depth-limited and cycle-checked. `blaze-decode` additionally runs every decode inside
//! `catch_unwind`.

mod camera;
pub mod live;
mod obj;
mod off;
pub mod raster;
mod step;
mod stl;
mod threemf;

pub use live::{LiveFrame, LiveView};
pub use raster::{CpuRasterizer, MeshRasterizer, RenderOptions, Rendered};
pub use step::looks_like_step;

/// The default material colour (owner decision D3, 2026-11-23): a neutral light grey, used
/// for every triangle a file doesn't colour itself. sRGB.
pub const DEFAULT_COLOR: [u8; 3] = [200, 204, 210];

/// The colour OpenSCAD gives the faces a `difference()` cuts (its default scheme's "back face"
/// green, `#9dcb51`). In a design ([`ModelFormat::Off`]) those faces take the viewer's cut-face
/// colour setting instead (task #171), the way uncoloured faces take its model colour.
pub const OPENSCAD_CUT_COLOR: [u8; 3] = [0x9d, 0xcb, 0x51];

/// How a triangle is painted: in a colour the viewer's settings choose, or its file's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The file leaves it uncoloured: the model colour setting.
    Model,
    /// A face an OpenSCAD `difference()` cut: the cut-face colour setting.
    Cut,
    /// The file's own colour (sRGB).
    Rgb([u8; 3]),
}

/// The colours the viewer's settings choose (sRGB): what [`Paint::Model`] and [`Paint::Cut`]
/// draw in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub model: [u8; 3],
    pub cut: [u8; 3],
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            model: DEFAULT_COLOR,
            cut: OPENSCAD_CUT_COLOR,
        }
    }
}

/// A model colour alone, with OpenSCAD's own cut-face colour.
impl From<[u8; 3]> for Palette {
    fn from(model: [u8; 3]) -> Palette {
        Palette {
            model,
            ..Palette::default()
        }
    }
}

impl Palette {
    /// The sRGB colour `paint` draws in.
    pub fn color(&self, paint: Paint) -> [u8; 3] {
        match paint {
            Paint::Model => self.model,
            Paint::Cut => self.cut,
            Paint::Rgb(c) => c,
        }
    }
}

/// A 3D file format we parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat {
    Stl,
    Obj,
    ThreeMf,
    /// ISO 10303-21 CAD exchange (`.step` / `.stp`), tessellated on the way in.
    Step,
    /// Object File Format: what OpenSCAD writes for a `.scad` design (task #171). Never a file
    /// the viewer lists, so [`ModelFormat::from_extension`] doesn't name it; read with
    /// [`parse_off`].
    Off,
}

impl ModelFormat {
    /// Classify a file extension (no dot, any case).
    pub fn from_extension(ext: &str) -> Option<ModelFormat> {
        if ext.eq_ignore_ascii_case("stl") {
            Some(ModelFormat::Stl)
        } else if ext.eq_ignore_ascii_case("obj") {
            Some(ModelFormat::Obj)
        } else if ext.eq_ignore_ascii_case("3mf") {
            Some(ModelFormat::ThreeMf)
        } else if ext.eq_ignore_ascii_case("step") || ext.eq_ignore_ascii_case("stp") {
            Some(ModelFormat::Step)
        } else {
            None
        }
    }

    /// The display name the Info panel shows as the codec.
    pub fn codec_name(self) -> &'static str {
        match self {
            ModelFormat::Stl => "STL",
            ModelFormat::Obj => "OBJ",
            ModelFormat::ThreeMf => "3MF",
            ModelFormat::Step => "STEP",
            ModelFormat::Off => "OFF",
        }
    }
}

/// The length unit a file declares. STL and OBJ declare none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Units {
    Micron,
    Millimetre,
    Centimetre,
    Inch,
    Foot,
    Metre,
    #[default]
    Unknown,
}

impl Units {
    /// Millimetres per unit, or `None` when the file didn't say.
    pub fn to_mm(self) -> Option<f64> {
        match self {
            Units::Micron => Some(0.001),
            Units::Millimetre => Some(1.0),
            Units::Centimetre => Some(10.0),
            Units::Inch => Some(25.4),
            Units::Foot => Some(304.8),
            Units::Metre => Some(1000.0),
            Units::Unknown => None,
        }
    }
}

/// What the Info panel can say about a model beyond its picture.
#[derive(Debug, Clone, Default)]
pub struct ModelFacts {
    pub units: Units,
    /// Top-level objects placed in the scene (a 3MF's build items; 1 for STL/OBJ).
    pub objects: u32,
    /// Triangles dropped as malformed (out-of-range index, non-finite vertex, degenerate data).
    pub skipped_triangles: u64,
    /// A 3MF's `<metadata>` (Title, Designer, Application, …), capped in count and length.
    pub metadata: Vec<(String, String)>,
    /// A 3MF's embedded thumbnail (PNG or JPEG bytes), from the package's OPC thumbnail
    /// relationship. The fallback picture when there's no mesh to draw (owner decision D2).
    pub thumbnail: Option<Vec<u8>>,
}

/// An axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Bounds {
    pub fn center(&self) -> [f32; 3] {
        [
            (self.min[0] + self.max[0]) * 0.5,
            (self.min[1] + self.max[1]) * 0.5,
            (self.min[2] + self.max[2]) * 0.5,
        ]
    }

    pub fn size(&self) -> [f32; 3] {
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }
}

/// The canonical mesh every format lowers to: an indexed triangle list in Z-up world space,
/// with every build transform already applied. Flat `f32` positions and `u32` indices, so the
/// live view (#153) can upload it as-is.
#[derive(Debug, Clone)]
pub struct Model {
    pub format: ModelFormat,
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Per-triangle sRGB colour, parallel to `triangles`, when the file colours anything.
    /// Triangles it leaves uncoloured carry [`DEFAULT_COLOR`]. Draw through [`Model::paint`],
    /// which reads those (and an OpenSCAD design's cut faces) as the viewer's settings.
    pub triangle_colors: Option<Vec<[u8; 3]>>,
    pub facts: ModelFacts,
}

impl Model {
    fn new(format: ModelFormat) -> Model {
        Model {
            format,
            positions: Vec::new(),
            triangles: Vec::new(),
            triangle_colors: None,
            facts: ModelFacts::default(),
        }
    }

    /// How to paint a triangle whose `triangle_colors` entry is `color` (`None` when the model
    /// has none). Uncoloured faces, [`DEFAULT_COLOR`] within a partly coloured model, take the
    /// model colour setting, so a design with a few coloured parts still follows it. In an
    /// OpenSCAD design, [`OPENSCAD_CUT_COLOR`] marks a cut face. A file that colours a face
    /// exactly one of those reads the same: OFF can't tell them apart.
    pub fn paint(&self, color: Option<[u8; 3]>) -> Paint {
        match color {
            None => Paint::Model,
            Some(DEFAULT_COLOR) => Paint::Model,
            Some(OPENSCAD_CUT_COLOR) if self.format == ModelFormat::Off => Paint::Cut,
            Some(c) => Paint::Rgb(c),
        }
    }

    /// Nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// The bounding box of every vertex a triangle uses (unreferenced vertices don't count),
    /// or `None` for an empty model.
    pub fn bounds(&self) -> Option<Bounds> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for tri in &self.triangles {
            for &i in tri {
                let p = self.positions[i as usize];
                for a in 0..3 {
                    min[a] = min[a].min(p[a]);
                    max[a] = max[a].max(p[a]);
                }
            }
        }
        (!self.triangles.is_empty()).then_some(Bounds { min, max })
    }

    /// The model's width × depth × height in millimetres, when its units are known.
    pub fn size_mm(&self) -> Option<[f64; 3]> {
        let mm = self.facts.units.to_mm()?;
        let s = self.bounds()?.size();
        Some([s[0] as f64 * mm, s[1] as f64 * mm, s[2] as f64 * mm])
    }

    /// Signed tetrahedra, in cubic file units. Only report a magnitude when every
    /// edge is paired in both directions. This rejects holes and
    /// flipped faces, but does not attempt to union overlapping solids.
    /// Run on the settled model worker only, never during prefetch.
    pub fn solid_volume(&self, cancelled: impl Fn() -> bool) -> Option<f64> {
        use std::collections::HashMap;
        let count = self.triangles.len();
        // Paired edges give at most 3F/2 distinct keys. Bound the extra workspace
        // for this optional measurement, even on malformed input.
        if !(4..=500_000).contains(&count) || self.facts.skipped_triangles != 0 || cancelled() {
            return None;
        }
        let limit = 3 * count / 2;
        let mut edges = HashMap::new();
        edges.try_reserve(limit).ok()?;
        let origin = self
            .positions
            .get(self.triangles[0][0] as usize)?
            .map(f64::from);
        let mut sum = 0.0;
        for (i, &[a, b, c]) in self.triangles.iter().enumerate() {
            if i % 4096 == 0 && cancelled() {
                return None;
            }
            let at = |v: u32| self.positions.get(v as usize).copied();
            let pts = [at(a)?, at(b)?, at(c)?];
            // Weld STL corners exactly, including -0 and +0. A fuzzy match could
            // silently close a real gap in the geometry.
            let [a, b, c] = pts.map(|p| p.map(|x| if x == 0.0 { 0 } else { x.to_bits() }));
            if a == b || b == c || c == a {
                continue; // collapsed facet, no surface and no volume
            }
            // Several closed parts may touch at an edge. Count every use in
            // each direction rather than rejecting the third use.
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let (key, dir) = if u < v { ((u, v), 1) } else { ((v, u), -1) };
                *edges.entry(key).or_insert(0i32) += dir;
                if edges.len() > limit {
                    return None;
                }
            }
            let [a, b, c] = pts.map(|p| {
                [
                    f64::from(p[0]) - origin[0],
                    f64::from(p[1]) - origin[1],
                    f64::from(p[2]) - origin[2],
                ]
            });
            sum += a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
        }
        (sum.is_finite() && sum != 0.0 && edges.values().all(|&balance| balance == 0))
            .then_some(sum.abs() / 6.0)
    }

    /// Drop every triangle that references a missing or non-finite vertex, keeping
    /// `triangle_colors` aligned, and count what was dropped. Every parser ends here, so
    /// the renderer and the bounds can trust what they get.
    fn sanitize(&mut self) {
        let finite: Vec<bool> = self
            .positions
            .iter()
            .map(|p| p.iter().all(|c| c.is_finite()))
            .collect();
        let ok = |t: &[u32; 3]| {
            t.iter()
                .all(|&i| finite.get(i as usize).copied().unwrap_or(false))
        };
        let before = self.triangles.len();
        match self.triangle_colors.as_mut() {
            Some(colors) => {
                let mut w = 0;
                for r in 0..self.triangles.len() {
                    if ok(&self.triangles[r]) {
                        self.triangles[w] = self.triangles[r];
                        colors[w] = colors[r];
                        w += 1;
                    }
                }
                self.triangles.truncate(w);
                colors.truncate(w);
            }
            None => self.triangles.retain(|t| ok(t)),
        }
        self.facts.skipped_triangles += (before - self.triangles.len()) as u64;
    }
}

/// Refuse-before-reserve caps, checked against cheap header facts before anything big is
/// allocated. Fixed for now; deriving them from the machine's RAM is #151 follow-up work.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most triangles a model may expand to (instancing and 3MF components included).
    /// Thingi10K's largest model is 5.67M; its median is 4.6k.
    pub max_triangles: usize,
    /// Largest single input (a whole STL/OBJ, or one inflated part of a 3MF package).
    pub max_part_bytes: u64,
    /// Most model parts a 3MF may pull in through Production-extension references.
    pub max_parts: usize,
}

/// How many parts an assembly may come to, placed as often as it says. A ship has a few hundred thousand.
pub(crate) const MAX_PLACED: usize = 1_000_000;

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_triangles: 10_000_000,
            max_part_bytes: 1 << 30,
            max_parts: 4096,
        }
    }
}

/// Why a model couldn't be parsed or drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshError {
    /// Not a valid file of the claimed format.
    Malformed(String),
    /// Bigger than [`Limits`] allow; refused before allocating.
    TooLarge(String),
    /// Parsed, but there is nothing to draw.
    Empty,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MeshError::Malformed(why) => write!(f, "malformed model: {why}"),
            MeshError::TooLarge(why) => write!(f, "model too large: {why}"),
            MeshError::Empty => write!(f, "model has no triangles"),
        }
    }
}

impl std::error::Error for MeshError {}

/// Parse `bytes` as `format` into a [`Model`]. An empty result is `Ok` (a 3MF may carry only
/// a thumbnail — see [`ModelFacts::thumbnail`]); callers check [`Model::is_empty`].
pub fn parse(format: ModelFormat, bytes: &[u8], limits: &Limits) -> Result<Model, MeshError> {
    let mut model = match format {
        ModelFormat::Stl => stl::parse(bytes, limits)?,
        ModelFormat::Obj => obj::parse(bytes, limits)?,
        ModelFormat::ThreeMf => threemf::parse(bytes, limits)?,
        ModelFormat::Step => step::parse(bytes, limits)?,
        ModelFormat::Off => off::parse(bytes, limits)?,
    };
    model.sanitize();
    Ok(model)
}

/// Parse OFF text, as OpenSCAD writes it (task #171): the same as
/// `parse(ModelFormat::Off, …)`, named for callers that have OpenSCAD's output in hand.
pub fn parse_off(bytes: &[u8], limits: &Limits) -> Result<Model, MeshError> {
    parse(ModelFormat::Off, bytes, limits)
}

/// Several models as one, laid out on a grid with a gap between them, bottoms on one plane, in
/// the order given: how a library of separate parts is previewed (an OpenSCAD file's modules,
/// task #171). Colours carry over; when only some parts are coloured, the rest take
/// [`DEFAULT_COLOR`], as within any partly coloured model. Empty parts are skipped.
pub fn side_by_side(parts: Vec<Model>) -> Model {
    let mut parts: Vec<(Model, Bounds)> = parts
        .into_iter()
        .filter_map(|m| m.bounds().map(|b| (m, b)))
        .collect();
    if parts.len() == 1 {
        return parts.pop().expect("one").0;
    }
    let format = parts.first().map_or(ModelFormat::Off, |(m, _)| m.format);
    let mut out = Model::new(format);
    if parts.is_empty() {
        return out;
    }
    let cols = (parts.len() as f32).sqrt().ceil() as usize;
    let cell = parts.iter().fold([0f32; 2], |c, (_, b)| {
        let s = b.size();
        [c[0].max(s[0]), c[1].max(s[1])]
    });
    let gap = 0.15 * cell[0].max(cell[1]);
    let colored = parts.iter().any(|(m, _)| m.triangle_colors.is_some());
    let mut colors = Vec::new();
    for (k, (m, b)) in parts.into_iter().enumerate() {
        let (col, row) = (k % cols, k / cols);
        // Each part centred in its cell, rows running toward -Y so the first is at the back-left.
        let at = [
            col as f32 * (cell[0] + gap) + (cell[0] - b.size()[0]) / 2.0 - b.min[0],
            -(row as f32) * (cell[1] + gap) + (cell[1] - b.size()[1]) / 2.0 - b.min[1],
            -b.min[2],
        ];
        let base = out.positions.len() as u32;
        out.positions.extend(
            m.positions
                .iter()
                .map(|p| [p[0] + at[0], p[1] + at[1], p[2] + at[2]]),
        );
        out.triangles
            .extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
        if colored {
            match &m.triangle_colors {
                Some(c) => colors.extend_from_slice(c),
                None => colors.extend(std::iter::repeat_n(DEFAULT_COLOR, m.triangles.len())),
            }
        }
        out.facts.objects += m.facts.objects.max(1);
        out.facts.skipped_triangles += m.facts.skipped_triangles;
        out.facts.units = m.facts.units;
    }
    if colored {
        out.triangle_colors = Some(colors);
    }
    out
}

/// A 3MF's embedded thumbnail without parsing its meshes: the picture to show when the mesh
/// can't be drawn (too large, malformed, or a sliced `.gcode.3mf` with no mesh).
pub fn threemf_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    threemf::thumbnail(bytes)
}

#[cfg(test)]
pub(crate) mod test_util {
    /// A unit cube as binary STL (12 triangles, outward winding).
    pub fn cube_stl_binary() -> Vec<u8> {
        let tris = cube_triangles();
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in &tris {
            out.extend_from_slice(&[0u8; 12]); // normal (ignored; recomputed)
            for v in t {
                for c in v {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
        out
    }

    pub fn cube_triangles() -> Vec<[[f32; 3]; 3]> {
        let v = |x: f32, y: f32, z: f32| [x, y, z];
        let quads = [
            // bottom (z=0), top (z=1), front (y=0), back (y=1), left (x=0), right (x=1)
            [v(0., 0., 0.), v(0., 1., 0.), v(1., 1., 0.), v(1., 0., 0.)],
            [v(0., 0., 1.), v(1., 0., 1.), v(1., 1., 1.), v(0., 1., 1.)],
            [v(0., 0., 0.), v(1., 0., 0.), v(1., 0., 1.), v(0., 0., 1.)],
            [v(0., 1., 0.), v(0., 1., 1.), v(1., 1., 1.), v(1., 1., 0.)],
            [v(0., 0., 0.), v(0., 0., 1.), v(0., 1., 1.), v(0., 1., 0.)],
            [v(1., 0., 0.), v(1., 1., 0.), v(1., 1., 1.), v(1., 0., 1.)],
        ];
        quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_volume_handles_collapsed_faces_and_touching_closed_parts() {
        let mut m = parse(
            ModelFormat::Stl,
            &test_util::cube_stl_binary(),
            &Limits::default(),
        )
        .unwrap();
        let n = m.positions.len() as u32;
        m.positions.extend(
            m.positions
                .clone()
                .into_iter()
                .map(|[x, y, z]| [x + 1., y + 1., z]),
        );
        m.triangles
            .extend(m.triangles.clone().into_iter().map(|t| t.map(|i| i + n)));
        m.triangles.push([0, 0, 1]);
        assert_eq!(m.solid_volume(|| false), Some(2.0));
    }

    #[test]
    fn solid_volume_requires_a_closed_consistently_wound_mesh() {
        let mut m = parse(
            ModelFormat::Stl,
            &test_util::cube_stl_binary(),
            &Limits::default(),
        )
        .unwrap();
        // STL repeats vertices. A translation shouldn't affect the result.
        for p in &mut m.positions {
            *p = p.map(|x| 30_000.0 + 10.0 * x);
        }
        assert_eq!(m.solid_volume(|| false), Some(1000.0));
        assert_eq!(m.solid_volume(|| true), None);
        for t in &mut m.triangles {
            t.swap(0, 1);
        }
        assert_eq!(m.solid_volume(|| false), Some(1000.0));
        m.triangles[0].swap(0, 1);
        assert_eq!(m.solid_volume(|| false), None);
        m.triangles.remove(0);
        assert_eq!(m.solid_volume(|| false), None);
    }

    #[test]
    fn paint_reads_uncoloured_and_cut_faces_as_the_viewers_settings() {
        let mut m = Model::new(ModelFormat::Off);
        assert_eq!(m.paint(None), Paint::Model);
        assert_eq!(m.paint(Some(DEFAULT_COLOR)), Paint::Model);
        assert_eq!(m.paint(Some(OPENSCAD_CUT_COLOR)), Paint::Cut);
        assert_eq!(m.paint(Some([1, 2, 3])), Paint::Rgb([1, 2, 3]));
        // Only an OpenSCAD design has cut faces.
        m.format = ModelFormat::ThreeMf;
        assert_eq!(
            m.paint(Some(OPENSCAD_CUT_COLOR)),
            Paint::Rgb(OPENSCAD_CUT_COLOR)
        );
        let p = Palette {
            model: [1, 1, 1],
            cut: [2, 2, 2],
        };
        assert_eq!(p.color(Paint::Cut), [2, 2, 2]);
        assert_eq!(Palette::from([9, 9, 9]).cut, OPENSCAD_CUT_COLOR);
    }

    #[test]
    fn extensions_classify_case_insensitively() {
        assert_eq!(ModelFormat::from_extension("STL"), Some(ModelFormat::Stl));
        assert_eq!(ModelFormat::from_extension("obj"), Some(ModelFormat::Obj));
        assert_eq!(
            ModelFormat::from_extension("3Mf"),
            Some(ModelFormat::ThreeMf)
        );
        assert_eq!(ModelFormat::from_extension("STEP"), Some(ModelFormat::Step));
        assert_eq!(ModelFormat::from_extension("stp"), Some(ModelFormat::Step));
        assert_eq!(ModelFormat::from_extension("zip"), None);
        assert_eq!(ModelFormat::from_extension(""), None);
    }

    #[test]
    fn side_by_side_lays_parts_out_without_overlap() {
        let cube = || {
            parse(
                ModelFormat::Stl,
                &test_util::cube_stl_binary(),
                &Limits::default(),
            )
            .unwrap()
        };
        let mut red = cube();
        red.triangle_colors = Some(vec![[255, 0, 0]; red.triangles.len()]);
        let parts = vec![cube(), red, cube()];
        let n = parts[0].triangles.len();
        let m = side_by_side(parts);
        assert_eq!(m.triangles.len(), 3 * n);
        assert_eq!(m.facts.objects, 3);
        // Two columns (ceil sqrt 3): the second part beside the first, the third behind.
        let part_bounds = |k: usize| {
            let mut sub = Model::new(ModelFormat::Stl);
            sub.positions = m.positions.clone();
            sub.triangles = m.triangles[k * n..(k + 1) * n].to_vec();
            sub.bounds().unwrap()
        };
        let (a, b, c) = (part_bounds(0), part_bounds(1), part_bounds(2));
        assert!(b.min[0] > a.max[0], "side by side");
        assert!(c.max[1] < a.min[1], "the next row");
        assert!([a, b, c].iter().all(|x| x.min[2] == 0.0), "on one plane");
        // Only the red part was coloured: the others take the default colour.
        let colors = m.triangle_colors.unwrap();
        assert_eq!(colors[0], DEFAULT_COLOR);
        assert_eq!(colors[n], [255, 0, 0]);
        // One part comes back as it was.
        assert_eq!(side_by_side(vec![cube()]).positions, cube().positions);
    }

    #[test]
    fn sanitize_drops_bad_triangles_and_keeps_colours_aligned() {
        let mut m = Model::new(ModelFormat::Stl);
        m.positions = vec![
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [f32::NAN, 0.0, 0.0],
        ];
        m.triangles = vec![[0, 1, 2], [0, 1, 3], [0, 1, 9], [2, 1, 0]];
        m.triangle_colors = Some(vec![[1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4]]);
        m.sanitize();
        assert_eq!(m.triangles, vec![[0, 1, 2], [2, 1, 0]]);
        assert_eq!(m.triangle_colors, Some(vec![[1, 1, 1], [4, 4, 4]]));
        assert_eq!(m.facts.skipped_triangles, 2);
    }

    #[test]
    fn bounds_ignore_unreferenced_vertices() {
        let mut m = Model::new(ModelFormat::Stl);
        m.positions = vec![
            [0.0; 3],
            [2.0, 0.0, 0.0],
            [0.0, 3.0, 1.0],
            [100.0, 100.0, 100.0],
        ];
        m.triangles = vec![[0, 1, 2]];
        let b = m.bounds().unwrap();
        assert_eq!(b.min, [0.0, 0.0, 0.0]);
        assert_eq!(b.max, [2.0, 3.0, 1.0]);
        assert!(Model::new(ModelFormat::Obj).bounds().is_none());
    }

    #[test]
    fn size_mm_needs_known_units() {
        let mut m = parse(
            ModelFormat::Stl,
            &test_util::cube_stl_binary(),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(m.size_mm(), None, "STL is unitless");
        m.facts.units = Units::Centimetre;
        assert_eq!(m.size_mm(), Some([10.0, 10.0, 10.0]));
    }

    proptest::proptest! {
        /// No parser may panic on arbitrary bytes (the fuzz targets go further).
        #[test]
        fn parsers_never_panic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..2048)) {
            for f in [ModelFormat::Stl, ModelFormat::Obj, ModelFormat::ThreeMf, ModelFormat::Step] {
                let _ = parse(f, &bytes, &Limits::default());
            }
            let _ = threemf_thumbnail(&bytes);
        }

        /// Past the first line, STEP goes to the kernel: junk there must be an error too.
        #[test]
        fn step_never_panics_past_its_magic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..2048)) {
            let mut file = b"ISO-10303-21;\nHEADER;\n".to_vec();
            file.extend(bytes);
            let _ = parse(ModelFormat::Step, &file, &Limits::default());
        }
    }
}
