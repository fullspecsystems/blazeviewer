//! A [`Drawing`] → pixels. The walk places every block INSERT (nested, arrayed), resolves each
//! entity's colour (ByLayer, ByBlock, layer 0 inheriting), maps its object coordinate system to
//! the world, flattens arcs, ellipses, bulges, splines and text to straight segments, and projects
//! the result onto the XY plane (the top view, which is what a 2D drawing is). It runs twice
//! through the same code: once into [`Bounds`] to find the extents, then into [`Raster`] with the
//! curve tolerance set to a quarter pixel at the final scale.

use std::f64::consts::{PI, TAU};

use resvg::tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use super::read::{Align, Color, Drawing, Edge, Entity, Kind, PatternLine, Spline, P3};
use super::text;

/// The sheet: AutoCAD's dark model-space grey. Opaque, because colour 7 is white and the
/// viewer's own backdrop is a user setting that can be light.
pub(super) const SHEET: [u8; 3] = [33, 40, 48];

/// Space around the drawing, as a fraction of its longer side.
const MARGIN: f64 = 0.04;

/// Block nesting deeper than this is not drawn (and a block that inserts itself never recurses).
const MAX_DEPTH: usize = 24;
/// The most copies one arrayed INSERT draws.
const MAX_ARRAY: u64 = 10_000;
/// Entity visits per walk, blocks included: what bounds a hostile file's arrays of arrays.
const MAX_VISITS: usize = 2_000_000;
/// Points emitted per walk. Past it the walk stops and the picture is what was drawn.
const MAX_POINTS: usize = 16_000_000;
/// Segments for one arc, and samples for one spline.
const MAX_ARC_SEGMENTS: usize = 4096;
const MAX_SPLINE_SAMPLES: usize = 8192;
/// Characters drawn from one TEXT or MTEXT.
const MAX_CHARS: usize = 4000;
/// Text's stroke width as a fraction of its cap height: a regular weight, as a TrueType font
/// would draw it, rather than CAD's hairline, which reads faint at the sizes labels are drawn.
const TEXT_WEIGHT: f64 = 0.07;

/// The 256-colour AutoCAD Color Index palette.
#[rustfmt::skip]
const ACI: [[u8; 3]; 256] = [
    [0, 0, 0], [255, 0, 0], [255, 255, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255],
    [255, 0, 255], [255, 255, 255], [128, 128, 128], [192, 192, 192], [255, 0, 0], [255, 127, 127],
    [165, 0, 0], [165, 82, 82], [127, 0, 0], [127, 63, 63], [76, 0, 0], [76, 38, 38],
    [38, 0, 0], [38, 19, 19], [255, 63, 0], [255, 159, 127], [165, 41, 0], [165, 103, 82],
    [127, 31, 0], [127, 79, 63], [76, 19, 0], [76, 47, 38], [38, 9, 0], [38, 23, 19],
    [255, 127, 0], [255, 191, 127], [165, 82, 0], [165, 124, 82], [127, 63, 0], [127, 95, 63],
    [76, 38, 0], [76, 57, 38], [38, 19, 0], [38, 28, 19], [255, 191, 0], [255, 223, 127],
    [165, 124, 0], [165, 145, 82], [127, 95, 0], [127, 111, 63], [76, 57, 0], [76, 66, 38],
    [38, 28, 0], [38, 33, 19], [255, 255, 0], [255, 255, 127], [165, 165, 0], [165, 165, 82],
    [127, 127, 0], [127, 127, 63], [76, 76, 0], [76, 76, 38], [38, 38, 0], [38, 38, 19],
    [191, 255, 0], [223, 255, 127], [124, 165, 0], [145, 165, 82], [95, 127, 0], [111, 127, 63],
    [57, 76, 0], [66, 76, 38], [28, 38, 0], [33, 38, 19], [127, 255, 0], [191, 255, 127],
    [82, 165, 0], [124, 165, 82], [63, 127, 0], [95, 127, 63], [38, 76, 0], [57, 76, 38],
    [19, 38, 0], [28, 38, 19], [63, 255, 0], [159, 255, 127], [41, 165, 0], [103, 165, 82],
    [31, 127, 0], [79, 127, 63], [19, 76, 0], [47, 76, 38], [9, 38, 0], [23, 38, 19],
    [0, 255, 0], [127, 255, 127], [0, 165, 0], [82, 165, 82], [0, 127, 0], [63, 127, 63],
    [0, 76, 0], [38, 76, 38], [0, 38, 0], [19, 38, 19], [0, 255, 63], [127, 255, 159],
    [0, 165, 41], [82, 165, 103], [0, 127, 31], [63, 127, 79], [0, 76, 19], [38, 76, 47],
    [0, 38, 9], [19, 38, 23], [0, 255, 127], [127, 255, 191], [0, 165, 82], [82, 165, 124],
    [0, 127, 63], [63, 127, 95], [0, 76, 38], [38, 76, 57], [0, 38, 19], [19, 38, 28],
    [0, 255, 191], [127, 255, 223], [0, 165, 124], [82, 165, 145], [0, 127, 95], [63, 127, 111],
    [0, 76, 57], [38, 76, 66], [0, 38, 28], [19, 38, 33], [0, 255, 255], [127, 255, 255],
    [0, 165, 165], [82, 165, 165], [0, 127, 127], [63, 127, 127], [0, 76, 76], [38, 76, 76],
    [0, 38, 38], [19, 38, 38], [0, 191, 255], [127, 223, 255], [0, 124, 165], [82, 145, 165],
    [0, 95, 127], [63, 111, 127], [0, 57, 76], [38, 66, 76], [0, 28, 38], [19, 33, 38],
    [0, 127, 255], [127, 191, 255], [0, 82, 165], [82, 124, 165], [0, 63, 127], [63, 95, 127],
    [0, 38, 76], [38, 57, 76], [0, 19, 38], [19, 28, 38], [0, 63, 255], [127, 159, 255],
    [0, 41, 165], [82, 103, 165], [0, 31, 127], [63, 79, 127], [0, 19, 76], [38, 47, 76],
    [0, 9, 38], [19, 23, 38], [0, 0, 255], [127, 127, 255], [0, 0, 165], [82, 82, 165],
    [0, 0, 127], [63, 63, 127], [0, 0, 76], [38, 38, 76], [0, 0, 38], [19, 19, 38],
    [63, 0, 255], [159, 127, 255], [41, 0, 165], [103, 82, 165], [31, 0, 127], [79, 63, 127],
    [19, 0, 76], [47, 38, 76], [9, 0, 38], [23, 19, 38], [127, 0, 255], [191, 127, 255],
    [82, 0, 165], [124, 82, 165], [63, 0, 127], [95, 63, 127], [38, 0, 76], [57, 38, 76],
    [19, 0, 38], [28, 19, 38], [191, 0, 255], [223, 127, 255], [124, 0, 165], [145, 82, 165],
    [95, 0, 127], [111, 63, 127], [57, 0, 76], [66, 38, 76], [28, 0, 38], [33, 19, 38],
    [255, 0, 255], [255, 127, 255], [165, 0, 165], [165, 82, 165], [127, 0, 127], [127, 63, 127],
    [76, 0, 76], [76, 38, 76], [38, 0, 38], [38, 19, 38], [255, 0, 191], [255, 127, 223],
    [165, 0, 124], [165, 82, 145], [127, 0, 95], [127, 63, 111], [76, 0, 57], [76, 38, 66],
    [38, 0, 28], [38, 19, 33], [255, 0, 127], [255, 127, 191], [165, 0, 82], [165, 82, 124],
    [127, 0, 63], [127, 63, 95], [76, 0, 38], [76, 38, 57], [38, 0, 19], [38, 19, 28],
    [255, 0, 63], [255, 127, 159], [165, 0, 41], [165, 82, 103], [127, 0, 31], [127, 63, 79],
    [76, 0, 19], [76, 38, 47], [38, 0, 9], [38, 19, 23], [51, 51, 51], [80, 80, 80],
    [105, 105, 105], [130, 130, 130], [190, 190, 190], [255, 255, 255],
];

/// What the colour actually drawn is: near-black reads as white on the dark sheet, the rule CAD
/// already applies to colour 7 extended to the true-colour and index blacks some exporters write.
fn on_sheet(c: [u8; 3]) -> [u8; 3] {
    if c.iter().all(|&v| v < 32) {
        [255, 255, 255]
    } else {
        c
    }
}

/// An affine map, 3 x 4 row-major: `p' = M[..][..3] · p + M[..][3]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Mat([[f64; 4]; 3]);

impl Mat {
    pub(super) const ID: Mat = Mat([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    fn cols(x: P3, y: P3, z: P3, t: P3) -> Mat {
        Mat([
            [x[0], y[0], z[0], t[0]],
            [x[1], y[1], z[1], t[1]],
            [x[2], y[2], z[2], t[2]],
        ])
    }

    fn translate(t: P3) -> Mat {
        Mat::cols([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], t)
    }

    fn scale(s: P3) -> Mat {
        Mat::cols(
            [s[0], 0.0, 0.0],
            [0.0, s[1], 0.0],
            [0.0, 0.0, s[2]],
            [0.0; 3],
        )
    }

    fn rot_z(rad: f64) -> Mat {
        let (s, c) = rad.sin_cos();
        Mat::cols([c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0], [0.0; 3])
    }

    /// The object coordinate system of extrusion `n` (DXF's "arbitrary axis algorithm"): the map
    /// from OCS to WCS. Identity for the usual +Z; mirrors X for -Z, which mirrored geometry uses.
    pub(super) fn ocs(n: P3) -> Mat {
        let n = match normalize(n) {
            Some(n) if n != [0.0, 0.0, 1.0] => n,
            _ => return Mat::ID,
        };
        let w = if n[0].abs() < 1.0 / 64.0 && n[1].abs() < 1.0 / 64.0 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let ax = normalize(cross(w, n)).unwrap_or([1.0, 0.0, 0.0]);
        let ay = normalize(cross(n, ax)).unwrap_or([0.0, 1.0, 0.0]);
        Mat::cols(ax, ay, n, [0.0; 3])
    }

    /// The top-view point: `p` mapped, then its z dropped.
    fn xy(&self, p: P3) -> [f64; 2] {
        let m = &self.0;
        [
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
        ]
    }

    fn dir(&self, v: P3) -> P3 {
        let m = &self.0;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    }

    /// `self ∘ o`: `o` first, then `self`.
    pub(super) fn then(&self, o: &Mat) -> Mat {
        let (a, b) = (&self.0, &o.0);
        let mut r = [[0.0; 4]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
            row[3] += a[i][3];
        }
        Mat(r)
    }

    /// How much the map stretches a length in its local XY plane, at most, once projected to the
    /// world's XY: what turns a local radius into an on-sheet one for the curve tolerance.
    fn stretch(&self) -> f64 {
        self.singular().0
    }

    /// The largest and smallest stretch of the local XY plane on the sheet (the singular values
    /// of the projected 2 x 2).
    fn singular(&self) -> (f64, f64) {
        let m = &self.0;
        let (a, b, c, d) = (m[0][0], m[0][1], m[1][0], m[1][1]);
        let t = a * a + b * b + c * c + d * d;
        let det = a * d - b * c;
        let root = (t * t - 4.0 * det * det).max(0.0).sqrt();
        (
            ((t + root) / 2.0).sqrt(),
            ((t - root) / 2.0).max(0.0).sqrt(),
        )
    }
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: P3) -> Option<P3> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-12 && l.is_finite()).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

/// Where the walk's strokes and fills go, in world XY.
pub(super) trait Sink {
    /// An open polyline (a closed one repeats its first point). `width` is in world units; 0 is
    /// the default hairline. `square` ends and joins it square, as AutoCAD draws a wide
    /// polyline; otherwise they are round.
    fn line(&mut self, pts: &[[f64; 2]], color: [u8; 3], width: f64, square: bool);
    /// Rings filled even-odd. `alpha` < 255 for a patterned hatch, shown as a tint.
    fn fill(&mut self, rings: &[Vec<[f64; 2]>], color: [u8; 3], alpha: u8);
}

/// The extents of everything drawn.
#[derive(Debug, Default)]
pub(super) struct Bounds {
    pub min: [f64; 2],
    pub max: [f64; 2],
    pub any: bool,
}

impl Bounds {
    fn add(&mut self, p: [f64; 2]) {
        if !(p[0].is_finite() && p[1].is_finite()) {
            return;
        }
        if !self.any {
            self.min = p;
            self.max = p;
            self.any = true;
            return;
        }
        self.min = [self.min[0].min(p[0]), self.min[1].min(p[1])];
        self.max = [self.max[0].max(p[0]), self.max[1].max(p[1])];
    }
}

impl Sink for Bounds {
    fn line(&mut self, pts: &[[f64; 2]], _: [u8; 3], _: f64, _: bool) {
        pts.iter().for_each(|&p| self.add(p));
    }

    fn fill(&mut self, rings: &[Vec<[f64; 2]>], _: [u8; 3], _: u8) {
        rings.iter().flatten().for_each(|&p| self.add(p));
    }
}

/// The inherited state of the walk at one level of block nesting.
#[derive(Clone)]
struct Ctx<'d> {
    m: Mat,
    /// What ByBlock resolves to here.
    block_color: [u8; 3],
    /// The layer entities on layer 0 take inside a block (the INSERT's).
    layer: &'d str,
    /// What a ByBlock line type resolves to here.
    linetype: Option<&'d str>,
    in_block: bool,
    depth: usize,
}

pub(super) struct Walker<'d, S> {
    d: &'d Drawing,
    pub sink: S,
    /// Curve tolerance in world units; 0 means relative (a 1/500 of each curve's radius), for
    /// the bounds pass that runs before the scale is known.
    tol: f64,
    visits: usize,
    points: usize,
    stack: Vec<&'d str>,
    buf: Vec<[f64; 2]>,
    /// The current entity's dash pattern and its scale, when it has one.
    dash: Option<(&'d [f64], f64)>,
    /// A point symbol's size in world units (`$PDSIZE` resolved against the drawing's height),
    /// known once the bounds pass has run; 0 draws points as dots.
    pub point_size: f64,
}

impl<'d, S: Sink> Walker<'d, S> {
    pub(super) fn new(d: &'d Drawing, sink: S, tol: f64) -> Self {
        Walker {
            d,
            sink,
            tol,
            visits: 0,
            points: 0,
            stack: Vec::new(),
            buf: Vec::new(),
            dash: None,
            point_size: 0.0,
        }
    }

    pub(super) fn walk(&mut self, entities: &'d [Entity]) {
        let ctx = Ctx {
            m: Mat::ID,
            block_color: ACI[7],
            layer: "0",
            linetype: None,
            in_block: false,
            depth: 0,
        };
        for e in entities {
            self.entity(e, &ctx);
        }
    }

    fn spent(&self) -> bool {
        self.visits > MAX_VISITS || self.points > MAX_POINTS
    }

    /// The layer `e` takes its properties from: its own, except that layer 0 inside a block means
    /// the INSERT's.
    fn layer_of(&self, e: &'d Entity, ctx: &Ctx<'d>) -> &'d str {
        if e.layer == "0" && ctx.in_block {
            ctx.layer
        } else {
            e.layer.as_str()
        }
    }

    /// The name of `e`'s line type, resolved through ByLayer and ByBlock.
    fn linetype_of(&self, e: &'d Entity, ctx: &Ctx<'d>) -> Option<&'d str> {
        match e.linetype.as_deref() {
            Some("BYBLOCK") => ctx.linetype,
            Some(name) => Some(name),
            None => self
                .d
                .layers
                .get(self.layer_of(e, ctx))
                .and_then(|l| l.linetype.as_deref()),
        }
    }

    /// `e`'s dash pattern and the scale it is drawn at, or `None` for a solid line.
    fn pattern(&self, e: &'d Entity, ctx: &Ctx<'d>) -> Option<(&'d [f64], f64)> {
        let dashes = self.d.linetypes.get(self.linetype_of(e, ctx)?)?;
        if !dashes.iter().any(|&d| d < 0.0) || !dashes.iter().all(|d| d.is_finite()) {
            return None; // continuous, or nonsense
        }
        let positive = |v: f64| if v > 0.0 && v.is_finite() { v } else { 1.0 };
        Some((dashes, positive(self.d.ltscale) * positive(e.ltscale)))
    }

    /// The colour `e` draws in, or `None` when its layer is off or frozen.
    fn color(&self, e: &'d Entity, ctx: &Ctx<'d>) -> Option<[u8; 3]> {
        let layer = self.d.layers.get(self.layer_of(e, ctx));
        if layer.is_some_and(|l| l.hidden) {
            return None;
        }
        let by_layer = || match layer.map(|l| l.color) {
            Some(Color::Rgb(c)) => c,
            Some(Color::Index(i)) => ACI[i as usize],
            _ => ACI[7],
        };
        Some(match e.color {
            Color::Rgb(c) => c,
            Color::Index(i) => ACI[i as usize],
            Color::ByBlock => ctx.block_color,
            Color::ByLayer => by_layer(),
        })
    }

    /// The number of segments for an arc of on-sheet radius `r` sweeping `sweep` radians.
    fn segments(&self, r: f64, sweep: f64) -> usize {
        let tol = if self.tol > 0.0 { self.tol } else { r / 500.0 };
        let quarter = || ((sweep.abs() / (PI / 2.0)).ceil() as usize).max(1);
        if r.is_nan() || r <= tol || r.is_infinite() {
            return quarter();
        }
        let step = 2.0 * (1.0 - tol / r).acos();
        if step.is_nan() || step <= 0.0 {
            return quarter();
        }
        ((sweep.abs() / step).ceil() as usize).clamp(1, MAX_ARC_SEGMENTS)
    }

    fn emit_line(&mut self, color: [u8; 3], width: f64) {
        if self.buf.len() >= 2 {
            self.points += self.buf.len();
            let pts = std::mem::take(&mut self.buf);
            let square = width > 0.0;
            // Dashes matter only on the sheet: the bounds pass draws them solid.
            match self.dash.filter(|_| self.tol > 0.0) {
                Some((pattern, scale)) => {
                    self.dashed(&pts, pattern, scale, on_sheet(color), width, square)
                }
                None => self.sink.line(&pts, on_sheet(color), width, square),
            }
            self.buf = pts;
        }
        self.buf.clear();
    }

    /// `pts` drawn in `pattern` (dash lengths times `scale`), continuing across vertices. Drawn
    /// solid when the pattern is too fine to see or would make too many dashes, as CAD does.
    fn dashed(
        &mut self,
        pts: &[[f64; 2]],
        pattern: &[f64],
        scale: f64,
        color: [u8; 3],
        width: f64,
        square: bool,
    ) {
        let px = 0.25 / self.tol;
        let dist = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
        let length: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
        // A dot is half a pixel, drawn with a round cap.
        let dot = 0.5 / px;
        let len = |k: usize| (pattern[k].abs() * scale).max(dot);
        let period: f64 = (0..pattern.len()).map(len).sum();
        let visible = (period * px).is_finite() && period * px >= 3.0;
        if !visible || length / period * pattern.len() as f64 > 100_000.0 {
            self.sink.line(pts, color, width, square);
            return;
        }
        let on = |k: usize| pattern[k] >= 0.0;
        let (mut k, mut left) = (0, len(0));
        let mut dash: Vec<[f64; 2]> = Vec::new();
        if on(0) {
            dash.push(pts[0]);
        }
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let seg = dist(a, b);
            let mut t = 0.0;
            while seg - t > left {
                t += left;
                let f = t / seg;
                let p = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
                if on(k) {
                    dash.push(p);
                    self.sink.line(&dash, color, width, square);
                    dash.clear();
                }
                k = (k + 1) % pattern.len();
                left = len(k);
                if on(k) {
                    dash.push(p);
                }
            }
            left -= seg - t;
            if on(k) {
                dash.push(b);
            }
        }
        if dash.len() >= 2 {
            self.sink.line(&dash, color, width, square);
        }
    }

    fn entity(&mut self, e: &'d Entity, ctx: &Ctx<'d>) {
        self.visits += 1;
        if self.spent() {
            return;
        }
        let Some(color) = self.color(e, ctx) else {
            return;
        };
        let outer_dash = self.dash;
        self.dash = self.pattern(e, ctx);
        self.draw(e, ctx, color);
        self.dash = outer_dash;
    }

    fn draw(&mut self, e: &'d Entity, ctx: &Ctx<'d>, color: [u8; 3]) {
        let ocs = || ctx.m.then(&Mat::ocs(e.normal));
        match &e.kind {
            Kind::Line(a, b) => {
                self.buf.clear();
                self.buf.extend([ctx.m.xy(*a), ctx.m.xy(*b)]);
                self.emit_line(color, 0.0);
            }
            Kind::Circle(c, r) => self.arc(&ocs(), *c, *r, 0.0, TAU, color),
            Kind::Arc(c, r, a0, a1) => {
                let mut sweep = (a1 - a0).rem_euclid(360.0);
                if sweep < 1e-9 {
                    sweep = 360.0;
                }
                self.arc(&ocs(), *c, *r, a0.to_radians(), sweep.to_radians(), color);
            }
            Kind::Ellipse {
                c,
                major,
                ratio,
                t0,
                t1,
            } => {
                let n = normalize(e.normal).unwrap_or([0.0, 0.0, 1.0]);
                let minor = cross(n, *major).map(|v| v * ratio);
                let mut sweep = (t1 - t0).rem_euclid(TAU);
                if sweep < 1e-9 {
                    sweep = TAU;
                }
                let r = (major[0].hypot(major[1])).max(minor[0].hypot(minor[1])) * ctx.m.stretch();
                let segs = self.segments(r, sweep);
                self.buf.clear();
                for k in 0..=segs {
                    let t = t0 + sweep * k as f64 / segs as f64;
                    let (s, co) = t.sin_cos();
                    let p = [
                        c[0] + co * major[0] + s * minor[0],
                        c[1] + co * major[1] + s * minor[1],
                        c[2] + co * major[2] + s * minor[2],
                    ];
                    self.buf.push(ctx.m.xy(p));
                }
                self.emit_line(color, 0.0);
            }
            Kind::Polyline {
                pts,
                bulges,
                closed,
                width,
                ocs: is_ocs,
            } => {
                let m = if *is_ocs { ocs() } else { ctx.m };
                let local = self.bulged(pts, bulges, *closed, m.stretch());
                self.buf.clear();
                self.buf.extend(local.iter().map(|&p| m.xy(p)));
                self.emit_line(color, width * m.stretch());
            }
            Kind::Segments(segs) => {
                for (a, b) in segs {
                    self.buf.clear();
                    self.buf.extend([ctx.m.xy(*a), ctx.m.xy(*b)]);
                    self.emit_line(color, 0.0);
                }
            }
            Kind::Spline(s) => {
                let pts = self.spline(s, &ctx.m);
                self.buf.clear();
                self.buf.extend(pts.iter().map(|&p| ctx.m.xy(p)));
                self.emit_line(color, 0.0);
            }
            Kind::Solid(q) => {
                let m = ocs();
                let mut ring: Vec<[f64; 2]> = Vec::with_capacity(4);
                for p in q {
                    let p = m.xy(*p);
                    if ring.last() != Some(&p) {
                        ring.push(p);
                    }
                }
                self.points += ring.len();
                self.sink.fill(&[ring], on_sheet(color), 255);
            }
            Kind::Hatch {
                solid,
                elevation,
                paths,
                style,
                pattern,
            } => {
                let m = ocs();
                let k = m.stretch();
                // "Ignore" hatches over its islands (the external boundary alone); "outer" stops
                // at the first ring of islands. Files that don't flag their paths get all of them.
                let keep = |flags: i64| match style {
                    2 => flags & 1 != 0,
                    1 => flags & (1 | 16) != 0,
                    _ => true,
                };
                let flagged = paths.iter().any(|(f, _)| keep(*f));
                let local: Vec<Vec<[f64; 2]>> = paths
                    .iter()
                    .filter(|(f, _)| !flagged || keep(*f))
                    .map(|(_, edges)| self.boundary(edges, k))
                    .filter(|r| r.len() >= 3)
                    .collect();
                if local.is_empty() {
                    return;
                }
                self.points += local.iter().map(Vec::len).sum::<usize>();
                let drawn = !*solid
                    && self.tol > 0.0
                    && !pattern.is_empty()
                    && self.pattern_lines(&local, pattern, &m, *elevation, on_sheet(color));
                if !drawn {
                    // A solid fill, or a pattern too dense to draw line by line: a tint.
                    let world: Vec<Vec<[f64; 2]>> = local
                        .iter()
                        .map(|r| r.iter().map(|&[x, y]| m.xy([x, y, *elevation])).collect())
                        .collect();
                    self.sink
                        .fill(&world, on_sheet(color), if *solid { 255 } else { 64 });
                }
            }
            Kind::Point(p) => self.point(e, ctx, *p, color),
            Kind::Text {
                at,
                at2,
                height,
                rotation,
                width,
                oblique,
                mirror,
                align,
                text: raw,
            } => {
                let s = text::plain_text(raw);
                let frame = TextFrame {
                    at: *at,
                    at2: *at2,
                    height: *height,
                    rotation: *rotation,
                    width: *width,
                    oblique: *oblique,
                    mirror: *mirror,
                    align: *align,
                };
                if let Some(m) = frame.place(&s, &ocs()) {
                    self.glyphs(&s, &m, frame.slant(), 0.0, color);
                }
            }
            Kind::MText {
                at,
                height,
                wrap,
                attach,
                xdir,
                rotation,
                spacing,
                text: raw,
            } => self.mtext(
                e, ctx, *at, *height, *wrap, *attach, *xdir, *rotation, *spacing, raw, color,
            ),
            Kind::Insert {
                block,
                at,
                scale,
                rotation,
                cols,
                rows,
                col_gap,
                row_gap,
                attribs,
            } => {
                let place = Mat::translate(*at).then(&Mat::rot_z(rotation.to_radians()));
                let copies = (*cols as u64 * *rows as u64).min(MAX_ARRAY);
                let mut done = 0;
                'rows: for row in 0..*rows {
                    for col in 0..*cols {
                        if done >= copies {
                            break 'rows;
                        }
                        done += 1;
                        let at = place
                            .then(&Mat::translate([
                                col as f64 * col_gap,
                                row as f64 * row_gap,
                                0.0,
                            ]))
                            .then(&Mat::scale(*scale));
                        self.block(e, ctx, block, ocs().then(&at), color);
                    }
                }
                let attrib_ctx = Ctx {
                    block_color: color,
                    ..ctx.clone()
                };
                for a in attribs {
                    self.entity(a, &attrib_ctx);
                }
            }
            Kind::BlockRef { block, at } => {
                let m = ocs().then(&Mat::translate(*at));
                self.block(e, ctx, block, m, color);
            }
        }
    }

    /// A POINT in the drawing's point style: a dot, or a `+`, `x` or tick, in a circle and/or a
    /// square, sized by `$PDSIZE`. Points on DEFPOINTS (a dimension's definition points) don't
    /// draw.
    fn point(&mut self, e: &'d Entity, ctx: &Ctx<'d>, p: P3, color: [u8; 3]) {
        let mode = self.d.pdmode;
        if mode == 1 || self.layer_of(e, ctx).eq_ignore_ascii_case("DEFPOINTS") {
            return;
        }
        let c = ctx.m.xy(p);
        let color = on_sheet(color);
        let h = self.point_size / 2.0;
        self.points += 2;
        if self.tol <= 0.0 || h.is_nan() || h <= 0.0 || (mode & 7 == 0 && mode & 96 == 0) {
            // A dot: half a pixel long and two wide (tol is a quarter pixel).
            let dot = 2.0 * self.tol;
            self.sink
                .line(&[c, [c[0] + dot, c[1]]], color, 8.0 * self.tol, false);
            return;
        }
        let seg = |s: &mut S, a: [f64; 2], b: [f64; 2]| {
            s.line(
                &[[c[0] + a[0], c[1] + a[1]], [c[0] + b[0], c[1] + b[1]]],
                color,
                0.0,
                false,
            )
        };
        match mode & 7 {
            2 => {
                seg(&mut self.sink, [-h, 0.0], [h, 0.0]);
                seg(&mut self.sink, [0.0, -h], [0.0, h]);
            }
            3 => {
                seg(&mut self.sink, [-h, -h], [h, h]);
                seg(&mut self.sink, [-h, h], [h, -h]);
            }
            4 => seg(&mut self.sink, [0.0, 0.0], [0.0, h]),
            0 => {
                let dot = 2.0 * self.tol;
                self.sink
                    .line(&[c, [c[0] + dot, c[1]]], color, 8.0 * self.tol, false);
            }
            _ => {}
        }
        if mode & 32 != 0 {
            self.arc(&Mat::ID, [c[0], c[1], 0.0], h, 0.0, TAU, color);
        }
        if mode & 64 != 0 {
            let sq = [[-h, -h], [h, -h], [h, h], [-h, h], [-h, -h]];
            let pts: Vec<[f64; 2]> = sq.iter().map(|q| [c[0] + q[0], c[1] + q[1]]).collect();
            self.sink.line(&pts, color, 0.0, false);
        }
    }

    /// A hatch's pattern drawn as its lines, clipped to `rings` (OCS) even-odd: each family is
    /// a set of parallel lines `offset` apart, dashed like a line type. `false` (nothing drawn)
    /// when a family is too dense to see as lines or would take too many, which the caller
    /// shows as a tint instead, as CAD does for a dense hatch.
    fn pattern_lines(
        &mut self,
        rings: &[Vec<[f64; 2]>],
        pattern: &[PatternLine],
        m: &Mat,
        z: f64,
        color: [u8; 3],
    ) -> bool {
        // Pixels per OCS unit.
        let px = 0.25 / self.tol * m.stretch();
        let dot = |v: [f64; 2], w: [f64; 2]| v[0] * w[0] + v[1] * w[1];
        // Each family's direction, normal, spacing and the range of lines crossing the rings.
        let mut families = Vec::with_capacity(pattern.len());
        let mut lines = 0.0;
        for pl in pattern {
            let a = pl.angle.to_radians();
            let dir = [a.cos(), a.sin()];
            let nrm = [-dir[1], dir[0]];
            let spacing = dot(pl.offset, nrm);
            let apart = (spacing * px).abs();
            if apart.is_nan() || apart < 1.5 || !pl.base.iter().all(|v| v.is_finite()) {
                return false;
            }
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for p in rings.iter().flatten() {
                let t = dot([p[0] - pl.base[0], p[1] - pl.base[1]], nrm) / spacing;
                lo = lo.min(t);
                hi = hi.max(t);
            }
            let (i0, i1) = (lo.ceil(), hi.floor());
            lines += (i1 - i0 + 1.0).max(0.0);
            if lines.is_nan() || lines > 20_000.0 {
                return false;
            }
            families.push((pl, dir, nrm, i0 as i64, i1 as i64));
        }
        let mut budget = 400_000usize;
        let mut xs: Vec<f64> = Vec::new();
        for (pl, dir, nrm, i0, i1) in families {
            let lens: Vec<f64> = pl
                .dashes
                .iter()
                .map(|d| d.abs().max(if *d == 0.0 { 0.5 / px } else { 0.0 }))
                .collect();
            let period: f64 = lens.iter().sum();
            // A dash pattern finer than three pixels reads as a solid line.
            let dashed =
                !pl.dashes.is_empty() && period * px >= 3.0 && pl.dashes.iter().any(|d| *d < 0.0);
            for i in i0..=i1 {
                let o = [
                    pl.base[0] + pl.offset[0] * i as f64,
                    pl.base[1] + pl.offset[1] * i as f64,
                ];
                xs.clear();
                for ring in rings {
                    for j in 0..ring.len() {
                        let (p, q) = (ring[j], ring[(j + 1) % ring.len()]);
                        let dp = dot([p[0] - o[0], p[1] - o[1]], nrm);
                        let dq = dot([q[0] - o[0], q[1] - o[1]], nrm);
                        if (dp > 0.0) != (dq > 0.0) {
                            let t = dp / (dp - dq);
                            let x = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
                            xs.push(dot([x[0] - o[0], x[1] - o[1]], dir));
                        }
                    }
                }
                xs.sort_by(f64::total_cmp);
                for pair in xs.chunks_exact(2) {
                    let (s0, s1) = (pair[0], pair[1]);
                    let at = |s: f64| m.xy([o[0] + dir[0] * s, o[1] + dir[1] * s, z]);
                    if !dashed {
                        self.sink.line(&[at(s0), at(s1)], color, 0.0, false);
                        budget = budget.saturating_sub(1);
                        continue;
                    }
                    // Dashes are measured from the line's origin, so neighbours stay in step.
                    let mut s = s0 - s0.rem_euclid(period);
                    'dashes: while s < s1 {
                        for (k, d) in pl.dashes.iter().enumerate() {
                            let e = s + lens[k];
                            if *d >= 0.0 {
                                let (a, b) = (s.max(s0), e.min(s1));
                                if b > a {
                                    self.sink.line(&[at(a), at(b)], color, 0.0, false);
                                    budget = budget.saturating_sub(1);
                                }
                            }
                            s = e;
                            if s >= s1 || budget == 0 {
                                break 'dashes;
                            }
                        }
                    }
                }
                if budget == 0 {
                    return true;
                }
            }
        }
        self.points += 400_000 - budget;
        true
    }

    /// Draws block `name` under `m` (which places the block's base point), for INSERT `e`.
    fn block(&mut self, e: &'d Entity, ctx: &Ctx<'d>, name: &'d str, m: Mat, color: [u8; 3]) {
        let Some(block) = self.d.blocks.get(name) else {
            return;
        };
        if ctx.depth >= MAX_DEPTH || self.stack.contains(&name) {
            return;
        }
        let child = Ctx {
            m: m.then(&Mat::translate(block.base.map(|v| -v))),
            block_color: color,
            layer: self.layer_of(e, ctx),
            linetype: self.linetype_of(e, ctx),
            in_block: true,
            depth: ctx.depth + 1,
        };
        self.stack.push(name);
        for be in &block.entities {
            self.entity(be, &child);
            if self.spent() {
                break;
            }
        }
        self.stack.pop();
    }

    /// A circular arc in local coordinates (`m` maps them to the world).
    fn arc(&mut self, m: &Mat, c: P3, r: f64, a0: f64, sweep: f64, color: [u8; 3]) {
        if r.is_nan() || r <= 0.0 {
            return;
        }
        let segs = self.segments(r * m.stretch(), sweep);
        self.buf.clear();
        for k in 0..=segs {
            let (s, co) = (a0 + sweep * k as f64 / segs as f64).sin_cos();
            self.buf.push(m.xy([c[0] + r * co, c[1] + r * s, c[2]]));
        }
        self.emit_line(color, 0.0);
    }

    /// A polyline's vertices with each bulge (the arc to the next vertex) flattened, in local
    /// coordinates. `k` is the local-to-sheet stretch, for the tolerance.
    fn bulged(&self, pts: &[P3], bulges: &[f64], closed: bool, k: f64) -> Vec<P3> {
        let mut out = Vec::with_capacity(pts.len() + 1);
        let n = pts.len();
        let last = if closed { n } else { n.saturating_sub(1) };
        if let Some(first) = pts.first() {
            out.push(*first);
        }
        for i in 0..last {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let bulge = bulges.get(i).copied().unwrap_or(0.0);
            if bulge != 0.0 && bulge.is_finite() && a != b {
                let theta = 4.0 * bulge.atan();
                let d = (b[0] - a[0]).hypot(b[1] - a[1]);
                let r = d * (1.0 + bulge * bulge) / (4.0 * bulge);
                let ang = (b[1] - a[1]).atan2(b[0] - a[0]) + (PI / 2.0 - 2.0 * bulge.atan());
                let c = [a[0] + r * ang.cos(), a[1] + r * ang.sin()];
                let start = (a[1] - c[1]).atan2(a[0] - c[0]);
                let segs = self.segments(r.abs() * k, theta);
                for s in 1..segs {
                    let t = start + theta * s as f64 / segs as f64;
                    let z = a[2] + (b[2] - a[2]) * s as f64 / segs as f64;
                    out.push([c[0] + r.abs() * t.cos(), c[1] + r.abs() * t.sin(), z]);
                }
            }
            out.push(b);
        }
        out
    }

    /// A spline's points (WCS): the NURBS sampled by de Boor, or a smooth curve through its fit
    /// points when it has no control points.
    fn spline(&self, s: &Spline, m: &Mat) -> Vec<P3> {
        let k = m.stretch();
        let length = |pts: &[P3]| -> f64 {
            pts.windows(2)
                .map(|w| {
                    let d = [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]];
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
                })
                .sum::<f64>()
                * k
        };
        let samples = |l: f64, floor: usize| -> usize {
            let tol = if self.tol > 0.0 { self.tol } else { l / 1000.0 };
            let n = if tol > 0.0 && l.is_finite() {
                2.0 * (l / tol).sqrt()
            } else {
                0.0
            };
            (n.ceil() as usize).clamp(floor.max(2), MAX_SPLINE_SAMPLES)
        };
        if s.ctrl.len() >= 2 {
            let n = s.ctrl.len();
            let p = s.degree.min(n - 1).max(1);
            let knots = if s.knots.len() == n + p + 1
                && s.knots.windows(2).all(|w| w[0] <= w[1])
                && s.knots.iter().all(|k| k.is_finite())
            {
                s.knots.clone()
            } else {
                clamped_knots(n, p)
            };
            let weights: Vec<f64> =
                if s.weights.len() == n && s.weights.iter().all(|w| *w > 0.0 && w.is_finite()) {
                    s.weights.clone()
                } else {
                    vec![1.0; n]
                };
            let h: Vec<[f64; 4]> = s
                .ctrl
                .iter()
                .zip(&weights)
                .map(|(c, &w)| [c[0] * w, c[1] * w, c[2] * w, w])
                .collect();
            let (lo, hi) = (knots[p], knots[n]);
            if hi.is_nan() || lo.is_nan() || hi <= lo {
                return s.ctrl.clone();
            }
            let count = samples(length(&s.ctrl), (n - p) * 8);
            let mut out = Vec::with_capacity(count + 1);
            for i in 0..=count {
                let t = lo + (hi - lo) * i as f64 / count as f64;
                let [x, y, z, w] = de_boor(p, &knots, &h, t.min(hi));
                if w != 0.0 {
                    out.push([x / w, y / w, z / w]);
                }
            }
            if s.closed {
                if let Some(&f) = out.first() {
                    out.push(f);
                }
            }
            out
        } else if s.fit.len() >= 2 {
            let mut fit = s.fit.clone();
            if s.closed {
                fit.push(fit[0]);
            }
            let per = (samples(length(&fit), fit.len() * 4) / (fit.len() - 1)).max(1);
            catmull_rom(&fit, per)
        } else {
            Vec::new()
        }
    }

    /// A hatch boundary path's ring, in its OCS.
    fn boundary(&self, edges: &[Edge], k: f64) -> Vec<[f64; 2]> {
        let mut ring: Vec<[f64; 2]> = Vec::new();
        let push = |ring: &mut Vec<[f64; 2]>, p: [f64; 2]| {
            if ring.last() != Some(&p) {
                ring.push(p);
            }
        };
        for edge in edges {
            match edge {
                Edge::Line(a, b) => {
                    push(&mut ring, *a);
                    push(&mut ring, *b);
                }
                Edge::Arc { c, r, a0, a1, ccw } => {
                    // A clockwise edge stores its angles mirrored (360 - a); it is the
                    // counter-clockwise arc between them, traversed backwards.
                    let (s, e) = if *ccw {
                        (*a0, *a1)
                    } else {
                        (360.0 - a1, 360.0 - a0)
                    };
                    let mut sweep = (e - s).rem_euclid(360.0);
                    if sweep < 1e-9 {
                        sweep = 360.0;
                    }
                    let segs = self.segments(r * k, sweep.to_radians());
                    let mut pts: Vec<[f64; 2]> = (0..=segs)
                        .map(|i| {
                            let t = (s + sweep * i as f64 / segs as f64).to_radians();
                            [c[0] + r * t.cos(), c[1] + r * t.sin()]
                        })
                        .collect();
                    if !ccw {
                        pts.reverse();
                    }
                    pts.into_iter().for_each(|p| push(&mut ring, p));
                }
                Edge::Ellipse {
                    c,
                    major,
                    ratio,
                    t0,
                    t1,
                    ccw,
                } => {
                    let minor = [-major[1] * ratio, major[0] * ratio];
                    let mut sweep = (t1 - t0).rem_euclid(TAU);
                    if sweep < 1e-9 {
                        sweep = TAU;
                    }
                    let segs = self.segments(major[0].hypot(major[1]) * k, sweep);
                    let mut pts: Vec<[f64; 2]> = (0..=segs)
                        .map(|i| {
                            let (s, co) = (t0 + sweep * i as f64 / segs as f64).sin_cos();
                            [
                                c[0] + co * major[0] + s * minor[0],
                                c[1] + co * major[1] + s * minor[1],
                            ]
                        })
                        .collect();
                    if !ccw {
                        pts.reverse();
                    }
                    pts.into_iter().for_each(|p| push(&mut ring, p));
                }
                Edge::Spline(s) => {
                    for p in self.spline(s, &Mat::scale([k, k, k])) {
                        push(&mut ring, [p[0], p[1]]);
                    }
                }
                Edge::Poly(pts, bulges) => {
                    let pts3: Vec<P3> = pts.iter().map(|p| [p[0], p[1], 0.0]).collect();
                    for p in self.bulged(&pts3, bulges, true, k) {
                        push(&mut ring, [p[0], p[1]]);
                    }
                }
            }
        }
        ring
    }

    /// Strokes `s` in the stroke font under `m`, which maps font units (cap height
    /// [`text::CAP`]) to the world; `slant` shears x by y.
    fn glyphs(&mut self, s: &str, m: &Mat, slant: f64, dx: f64, color: [u8; 3]) {
        let weight = TEXT_WEIGHT * text::CAP * m.singular().1;
        let mut buf = std::mem::take(&mut self.buf);
        let s: String = s.chars().take(MAX_CHARS).collect();
        text::strokes(&s, &mut buf, |stroke| {
            let pts: Vec<[f64; 2]> = stroke
                .iter()
                .map(|&[x, y]| m.xy([x + dx + y * slant, y, 0.0]))
                .collect();
            self.points += pts.len();
            self.sink.line(&pts, on_sheet(color), weight, false);
        });
        self.buf = buf;
    }

    #[allow(clippy::too_many_arguments)]
    fn mtext(
        &mut self,
        e: &Entity,
        ctx: &Ctx<'d>,
        at: P3,
        height: f64,
        wrap: f64,
        attach: i64,
        xdir: Option<P3>,
        rotation: f64,
        spacing: f64,
        raw: &str,
        color: [u8; 3],
    ) {
        if !(height > 0.0 && height.is_finite()) {
            return;
        }
        let n = normalize(e.normal).unwrap_or([0.0, 0.0, 1.0]);
        let x = match xdir.and_then(normalize) {
            Some(x) => x,
            None => Mat::ocs(n).dir([
                rotation.to_radians().cos(),
                rotation.to_radians().sin(),
                0.0,
            ]),
        };
        let y = normalize(cross(n, x)).unwrap_or([0.0, 1.0, 0.0]);
        let unit = height / text::CAP;
        let lines = text::wrap(
            text::mtext_lines(raw),
            if wrap > 0.0 { wrap / unit } else { 0.0 },
        );
        let gap = text::CAP * 5.0 / 3.0 * if spacing > 0.0 { spacing } else { 1.0 };
        let count = lines.len() as f64;
        let attach = (attach - 1).clamp(0, 8);
        let (col, row) = (attach % 3, attach / 3);
        let y0 = match row {
            0 => -text::CAP,
            1 => -text::CAP + (text::CAP + (count - 1.0) * gap) / 2.0,
            _ => (count - 1.0) * gap,
        };
        let frame = ctx.m.then(&Mat::cols(
            x.map(|v| v * unit),
            y.map(|v| v * unit),
            n.map(|v| v * unit),
            at,
        ));
        for (i, line) in lines.iter().enumerate().take(MAX_CHARS) {
            let w = text::width(line);
            let dx = match col {
                0 => 0.0,
                1 => -w / 2.0,
                _ => -w,
            };
            let m = frame.then(&Mat::translate([0.0, y0 - i as f64 * gap, 0.0]));
            self.glyphs(line, &m, 0.0, dx, color);
        }
    }
}

/// TEXT's placement, in its OCS.
struct TextFrame {
    at: P3,
    at2: Option<P3>,
    height: f64,
    rotation: f64,
    width: f64,
    oblique: f64,
    mirror: i64,
    align: Align,
}

impl TextFrame {
    fn slant(&self) -> f64 {
        let t = self.oblique.to_radians().tan();
        if t.is_finite() {
            t.clamp(-5.0, 5.0)
        } else {
            0.0
        }
    }

    /// The map from font units to the world for `s`, after `ocs` (the entity's OCS in the
    /// world). `None` when there's nothing to draw.
    fn place(&self, s: &str, ocs: &Mat) -> Option<Mat> {
        if s.is_empty() || !(self.height > 0.0 && self.height.is_finite()) {
            return None;
        }
        let w_font = text::width(s);
        let mut unit = self.height / text::CAP;
        let mut wf = if self.width > 0.0 && self.width.is_finite() {
            self.width
        } else {
            1.0
        };
        let mut rotation = self.rotation.to_radians();
        let mut anchor = self.at;
        let (mut dx, mut dy) = (0.0, 0.0);
        let second = self.at2.filter(|p| p != &self.at);
        match (self.align.h, self.align.v, second) {
            // Aligned (3) and fit (5) stretch the text between the two points: aligned scales
            // it whole, fit only its width.
            (3 | 5, _, Some(b)) => {
                let (vx, vy) = (b[0] - self.at[0], b[1] - self.at[1]);
                let len = vx.hypot(vy);
                rotation = vy.atan2(vx);
                if w_font > 0.0 && len > 0.0 {
                    let stretch = len / (w_font * unit * wf);
                    if self.align.h == 3 {
                        unit *= stretch;
                    } else {
                        wf *= stretch;
                    }
                }
            }
            (0, 0, _) | (3 | 5, _, None) => {}
            (h, v, b) => {
                anchor = b.unwrap_or(self.at);
                let w = w_font * wf;
                dx = match h {
                    1 | 4 => -w / 2.0,
                    2 => -w,
                    _ => 0.0,
                };
                dy = match (h, v) {
                    (4, _) | (_, 2) => -text::CAP / 2.0,
                    (_, 1) => 7.0,
                    (_, 3) => -text::CAP,
                    _ => 0.0,
                };
            }
        }
        let mx = if self.mirror & 2 != 0 { -1.0 } else { 1.0 };
        let my = if self.mirror & 4 != 0 { -1.0 } else { 1.0 };
        Some(
            ocs.then(&Mat::translate(anchor))
                .then(&Mat::rot_z(rotation))
                .then(&Mat::scale([unit * mx, unit * my, unit]))
                .then(&Mat::translate([dx, dy, 0.0]))
                .then(&Mat::scale([wf, 1.0, 1.0])),
        )
    }
}

/// A clamped uniform knot vector for `n` control points of degree `p`.
fn clamped_knots(n: usize, p: usize) -> Vec<f64> {
    let inner = n - p;
    (0..n + p + 1)
        .map(|i| (i.saturating_sub(p)).min(inner) as f64)
        .collect()
}

/// The point of a NURBS (homogeneous control points `h`) at `t`, by de Boor's algorithm.
fn de_boor(p: usize, knots: &[f64], h: &[[f64; 4]], t: f64) -> [f64; 4] {
    let n = h.len();
    let k = (knots[..=n].partition_point(|&x| x <= t))
        .saturating_sub(1)
        .clamp(p, n - 1);
    let mut d = [[0.0; 4]; 11];
    for j in 0..=p {
        d[j] = h[j + k - p];
    }
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let denom = knots[i + p + 1 - r] - knots[i];
            let a = if denom.abs() > 0.0 {
                (t - knots[i]) / denom
            } else {
                0.0
            };
            let prev = d[j - 1];
            for (c, v) in d[j].iter_mut().enumerate() {
                *v = (1.0 - a) * prev[c] + a * *v;
            }
        }
    }
    d[p]
}

/// A smooth curve through `pts` (uniform Catmull-Rom), `per` samples per span.
fn catmull_rom(pts: &[P3], per: usize) -> Vec<P3> {
    let n = pts.len();
    let at = |i: isize| pts[i.clamp(0, n as isize - 1) as usize];
    let mut out = Vec::with_capacity((n - 1) * per + 1);
    out.push(pts[0]);
    for i in 0..n - 1 {
        let (p0, p1, p2, p3) = (
            at(i as isize - 1),
            at(i as isize),
            at(i as isize + 1),
            at(i as isize + 2),
        );
        for s in 1..=per {
            let t = s as f64 / per as f64;
            let (t2, t3) = (t * t, t * t * t);
            let mut q = [0.0; 3];
            for c in 0..3 {
                q[c] = 0.5
                    * (2.0 * p1[c]
                        + (p2[c] - p0[c]) * t
                        + (2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c]) * t2
                        + (3.0 * p1[c] - p0[c] - 3.0 * p2[c] + p3[c]) * t3);
            }
            out.push(q);
        }
    }
    out
}

/// Strokes and fills into a tiny-skia pixmap: world XY to pixels by `scale` about `min`, with
/// Y flipped (a drawing's Y is up).
pub(super) struct Raster {
    pub pixmap: Pixmap,
    min: [f64; 2],
    map: Map,
    /// The hairline's width in pixels.
    line: f32,
    pen: Option<([u8; 3], f32, bool)>,
    path: PathBuilder,
    queued: usize,
}

impl Raster {
    pub(super) fn new(w: u32, h: u32, min: [f64; 2], map: Map) -> Option<Self> {
        let mut pixmap = Pixmap::new(w, h)?;
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(
            SHEET[0], SHEET[1], SHEET[2], 255,
        ));
        Some(Raster {
            pixmap,
            min,
            map,
            line: (w.max(h) as f32 / 2560.0).clamp(1.0, 2.0),
            pen: None,
            path: PathBuilder::new(),
            queued: 0,
        })
    }

    fn px(&self, p: [f64; 2]) -> Option<(f32, f32)> {
        let x = (p[0] - self.min[0]) * self.map.scale + self.map.off[0];
        let y = self.map.off[1] - (p[1] - self.min[1]) * self.map.scale;
        (x.is_finite() && y.is_finite() && x.abs() < 1e7 && y.abs() < 1e7)
            .then_some((x as f32, y as f32))
    }

    pub(super) fn flush(&mut self) {
        let path = std::mem::replace(&mut self.path, PathBuilder::new());
        self.queued = 0;
        let (Some((c, width, square)), Some(path)) = (self.pen, path.finish()) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color_rgba8(c[0], c[1], c[2], 255);
        paint.anti_alias = true;
        let (line_cap, line_join) = if square {
            (LineCap::Butt, LineJoin::Miter)
        } else {
            (LineCap::Round, LineJoin::Round)
        };
        let stroke = Stroke {
            width,
            line_cap,
            line_join,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

impl Sink for Raster {
    fn line(&mut self, pts: &[[f64; 2]], color: [u8; 3], width: f64, square: bool) {
        let w = ((width * self.map.scale) as f32).max(self.line);
        let w = if w.is_finite() {
            w.min(4096.0)
        } else {
            self.line
        };
        // A hairline has no ends worth squaring.
        let square = square && w > self.line;
        if self.pen != Some((color, w, square)) || self.queued > 20_000 {
            self.flush();
            self.pen = Some((color, w, square));
        }
        let mut drawing = false;
        for &p in pts {
            match self.px(p) {
                Some((x, y)) if drawing => self.path.line_to(x, y),
                Some((x, y)) => {
                    self.path.move_to(x, y);
                    drawing = true;
                }
                None => drawing = false,
            }
        }
        self.queued += pts.len();
    }

    fn fill(&mut self, rings: &[Vec<[f64; 2]>], color: [u8; 3], alpha: u8) {
        self.flush();
        let mut pb = PathBuilder::new();
        for ring in rings {
            let mut first = true;
            for &p in ring {
                let Some((x, y)) = self.px(p) else { continue };
                if first {
                    pb.move_to(x, y);
                    first = false;
                } else {
                    pb.line_to(x, y);
                }
            }
            pb.close();
        }
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], alpha);
        paint.anti_alias = true;
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }
}

/// The picture of `d` fitted inside `box_w` x `box_h` pixels (keeping the drawing's shape):
/// straight RGBA8 and its size. Model space, or paper space when model space draws nothing.
/// World to pixels: `x = (wx - min.x) * scale + off.x`, `y = off.y - (wy - min.y) * scale` (a
/// drawing's Y is up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Map {
    pub scale: f64,
    pub off: [f64; 2],
}

/// A drawing laid out for display: which space draws (model space, else paper space when model
/// space draws nothing) and the extents of what it draws. Worked out once, so every render of it
/// (the fitted picture, a region of it redrawn sharp when zoomed) puts the same point in the
/// same place.
pub(crate) struct Picture {
    d: Drawing,
    paper: bool,
    min: [f64; 2],
    size: [f64; 2],
}

/// Why a drawing with nothing to draw is refused.
pub(crate) const EMPTY: &str = "the drawing is empty";

impl Picture {
    pub(super) fn new(d: Drawing) -> Result<Picture, &'static str> {
        let mut paper = false;
        let mut bounds = Walker::new(&d, Bounds::default(), 0.0);
        bounds.walk(&d.model);
        if !bounds.sink.any {
            paper = true;
            bounds = Walker::new(&d, Bounds::default(), 0.0);
            bounds.walk(&d.paper);
        }
        let b = bounds.sink;
        if !b.any {
            return Err(EMPTY);
        }
        let size = [b.max[0] - b.min[0], b.max[1] - b.min[1]];
        let long = size[0].max(size[1]);
        if long.is_nan() || long <= 0.0 || long.is_infinite() {
            return Err(EMPTY);
        }
        Ok(Picture {
            d,
            paper,
            min: b.min,
            size,
        })
    }

    fn entities(&self) -> &[Entity] {
        if self.paper {
            &self.d.paper
        } else {
            &self.d.model
        }
    }

    /// The sheet: the extents with [`MARGIN`] all round.
    fn sheet(&self) -> [f64; 2] {
        let pad = self.size[0].max(self.size[1]) * MARGIN;
        [self.size[0] + 2.0 * pad, self.size[1] + 2.0 * pad]
    }

    /// The picture's size fitted inside `box_w` x `box_h`, keeping the sheet's shape.
    pub(crate) fn fit(&self, box_w: u32, box_h: u32) -> (u32, u32) {
        let [sw, sh] = self.sheet();
        let scale = (box_w.max(1) as f64 / sw).min(box_h.max(1) as f64 / sh);
        (
            (sw * scale).round().clamp(1.0, 16384.0) as u32,
            (sh * scale).round().clamp(1.0, 16384.0) as u32,
        )
    }

    /// The map that draws the picture at exactly `base` pixels, centred. Derived from the
    /// pixel size alone, so a region redrawn later from the same `base` lines up exactly.
    fn base_map(&self, base: (u32, u32)) -> Map {
        let [sw, sh] = self.sheet();
        let (bw, bh) = (base.0 as f64, base.1 as f64);
        let scale = (bw / sw).min(bh / sh);
        Map {
            scale,
            off: [
                (bw - self.size[0] * scale) / 2.0,
                (bh + self.size[1] * scale) / 2.0,
            ],
        }
    }

    /// The whole picture at `base` pixels: straight RGBA8.
    pub(crate) fn render(&self, base: (u32, u32)) -> Result<Vec<u8>, &'static str> {
        self.draw(self.base_map(base), base)
    }

    /// The part `uv` (`[u0, v0, u1, v1]` of the picture as drawn at `base` pixels) drawn at
    /// `out` pixels: the same lines, curves and text, flattened for the new scale (task #169.5).
    pub(crate) fn render_region(
        &self,
        base: (u32, u32),
        uv: [f32; 4],
        out: (u32, u32),
    ) -> Result<Vec<u8>, &'static str> {
        let m = self.base_map(base);
        let span = (uv[2] - uv[0]) as f64 * base.0 as f64;
        if span.is_nan() || span <= 0.0 || out.0 == 0 || out.1 == 0 {
            return Err("an empty region");
        }
        let k = out.0 as f64 / span;
        let map = Map {
            scale: m.scale * k,
            off: [
                (m.off[0] - uv[0] as f64 * base.0 as f64) * k,
                (m.off[1] - uv[1] as f64 * base.1 as f64) * k,
            ],
        };
        self.draw(map, out)
    }

    fn draw(&self, map: Map, size: (u32, u32)) -> Result<Vec<u8>, &'static str> {
        let raster =
            Raster::new(size.0, size.1, self.min, map).ok_or("could not allocate the picture")?;
        let mut walker = Walker::new(&self.d, raster, 0.25 / map.scale);
        // $PDSIZE: positive is drawing units, negative a percentage of the view's height, 0 is 5%.
        let sheet_h = self.sheet()[1];
        walker.point_size = match self.d.pdsize {
            s if s > 0.0 && s.is_finite() => s,
            s if s < 0.0 && s.is_finite() => sheet_h * -s / 100.0,
            _ => sheet_h * 0.05,
        };
        walker.walk(self.entities());
        walker.sink.flush();
        Ok(walker.sink.pixmap.take_demultiplied())
    }
}

/// The picture of `d` fitted inside `box_w` x `box_h` pixels: straight RGBA8 and its size.
#[cfg(test)]
pub(super) fn render(
    d: Drawing,
    box_w: u32,
    box_h: u32,
) -> Result<(Vec<u8>, u32, u32), &'static str> {
    let p = Picture::new(d)?;
    let (w, h) = p.fit(box_w, box_h);
    Ok((p.render((w, h))?, w, h))
}

#[cfg(test)]
mod tests {
    use super::super::read::{self, Layer};
    use super::*;

    fn ent(kind: Kind) -> Entity {
        Entity {
            layer: "0".into(),
            color: Color::ByLayer,
            linetype: None,
            ltscale: 1.0,
            normal: [0.0, 0.0, 1.0],
            kind,
        }
    }

    /// Every segment the walk emits, with its colour.
    #[derive(Default)]
    struct Lines(Vec<(Vec<[f64; 2]>, [u8; 3])>, usize);

    impl Sink for Lines {
        fn line(&mut self, pts: &[[f64; 2]], color: [u8; 3], _: f64, _: bool) {
            self.0.push((pts.to_vec(), color));
        }
        fn fill(&mut self, _: &[Vec<[f64; 2]>], _: [u8; 3], _: u8) {
            self.1 += 1;
        }
    }

    fn walk(d: &Drawing) -> Lines {
        let mut w = Walker::new(d, Lines::default(), 0.01);
        w.walk(&d.model);
        w.sink
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn a_negative_extrusion_mirrors_x() {
        let m = Mat::ocs([0.0, 0.0, -1.0]);
        let p = m.xy([3.0, 4.0, 0.0]);
        assert!(close(p, [-3.0, 4.0]), "{p:?}");
        assert_eq!(Mat::ocs([0.0, 0.0, 1.0]), Mat::ID);
    }

    #[test]
    fn a_bulge_of_one_is_a_half_circle() {
        let d = Drawing::default();
        let w = Walker::new(&d, Lines::default(), 0.001);
        let pts = w.bulged(&[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]], &[1.0, 0.0], false, 1.0);
        assert!(pts.len() > 10);
        // Counter-clockwise from (0,0) to (2,0) about (1,0): it passes below, through (1,-1).
        let lowest = pts.iter().fold(f64::MAX, |m, p| m.min(p[1]));
        assert!((lowest + 1.0).abs() < 1e-3, "{lowest}");
        for p in &pts {
            assert!(
                ((p[0] - 1.0).hypot(p[1]) - 1.0).abs() < 1e-9,
                "on the circle: {p:?}"
            );
        }
        assert_eq!(pts.last(), Some(&[2.0, 0.0, 0.0]));
    }

    #[test]
    fn an_insert_places_scales_and_rotates_its_block() {
        let mut d = Drawing::default();
        d.blocks.insert(
            "B".into(),
            read::Block {
                base: [1.0, 0.0, 0.0],
                entities: vec![ent(Kind::Line([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]))],
            },
        );
        d.model.push(ent(Kind::Insert {
            block: "B".into(),
            at: [10.0, 10.0, 0.0],
            scale: [2.0, 2.0, 1.0],
            rotation: 90.0,
            cols: 2,
            rows: 1,
            col_gap: 5.0,
            row_gap: 0.0,
            attribs: Vec::new(),
        }));
        let l = walk(&d);
        assert_eq!(l.0.len(), 2, "two columns");
        // Base point (1,0) lands on the insertion point; the unit line, doubled and turned 90°,
        // points up; the second column sits 5 along the rotated x axis (up the y axis).
        assert!(
            close(l.0[0].0[0], [10.0, 10.0]) && close(l.0[0].0[1], [10.0, 12.0]),
            "{:?}",
            l.0[0]
        );
        assert!(close(l.0[1].0[0], [10.0, 15.0]), "{:?}", l.0[1]);
    }

    #[test]
    fn a_block_that_inserts_itself_stops() {
        let mut d = Drawing::default();
        let insert = |name: &str| {
            ent(Kind::Insert {
                block: name.into(),
                at: [0.0; 3],
                scale: [1.0; 3],
                rotation: 0.0,
                cols: 1,
                rows: 1,
                col_gap: 0.0,
                row_gap: 0.0,
                attribs: Vec::new(),
            })
        };
        d.blocks.insert(
            "A".into(),
            read::Block {
                base: [0.0; 3],
                entities: vec![insert("A"), ent(Kind::Line([0.0; 3], [1.0, 0.0, 0.0]))],
            },
        );
        d.model.push(insert("A"));
        assert_eq!(walk(&d).0.len(), 1);
    }

    fn ent_on(layer: &str, color: Color, kind: Kind) -> Entity {
        Entity {
            layer: layer.into(),
            color,
            ..ent(kind)
        }
    }

    fn layer(color: Color, hidden: bool) -> Layer {
        Layer {
            color,
            hidden,
            linetype: None,
        }
    }

    fn insert_of(block: &str) -> Kind {
        Kind::Insert {
            block: block.into(),
            at: [0.0; 3],
            scale: [1.0; 3],
            rotation: 0.0,
            cols: 1,
            rows: 1,
            col_gap: 0.0,
            row_gap: 0.0,
            attribs: Vec::new(),
        }
    }

    #[test]
    fn colours_resolve_by_layer_and_by_block() {
        let mut d = Drawing::default();
        d.layers.insert("CUT".into(), layer(Color::Index(1), false));
        d.layers.insert("OFF".into(), layer(Color::Index(2), true));
        let line = |layer: &str, color| ent_on(layer, color, Kind::Line([0.0; 3], [1.0, 0.0, 0.0]));
        d.blocks.insert(
            "B".into(),
            read::Block {
                base: [0.0; 3],
                entities: vec![line("0", Color::ByLayer), line("0", Color::ByBlock)],
            },
        );
        d.model = vec![
            line("CUT", Color::ByLayer),
            line("OFF", Color::Index(3)),
            line("CUT", Color::Rgb([0, 0, 0])),
            ent_on("CUT", Color::Index(5), insert_of("B")),
        ];
        let colours: Vec<[u8; 3]> = walk(&d).0.iter().map(|l| l.1).collect();
        assert_eq!(
            colours,
            vec![
                [255, 0, 0],     // ByLayer: the layer's red
                [255, 255, 255], // black reads as white on the dark sheet (the off layer drew nothing)
                [255, 0, 0],     // layer 0 in a block takes the INSERT's layer
                [0, 0, 255],     // ByBlock takes the INSERT's colour
            ]
        );
    }

    /// A centre line, 10 long with a 2-unit pattern (1.25 dash, 0.25 gap, 0.25 dash, 0.25 gap)
    /// at line type scale 2: five periods, ten dashes, the first 2.5 long.
    #[test]
    fn a_line_type_draws_dashes() {
        let mut d = Drawing::default();
        d.linetypes
            .insert("CENTER".into(), vec![1.25, -0.25, 0.25, -0.25]);
        d.ltscale = 2.0;
        d.layers.insert(
            "AXIS".into(),
            Layer {
                linetype: Some("CENTER".into()),
                ..layer(Color::Index(1), false)
            },
        );
        d.model.push(ent_on(
            "AXIS",
            Color::ByLayer,
            Kind::Line([0.0; 3], [20.0, 0.0, 0.0]),
        ));
        let mut w = Walker::new(&d, Lines::default(), 0.01);
        w.walk(&d.model);
        let dashes = w.sink.0;
        assert_eq!(dashes.len(), 10, "{dashes:?}");
        assert!(close(dashes[0].0[0], [0.0, 0.0]) && close(dashes[0].0[1], [2.5, 0.0]));
        assert!(close(dashes[1].0[0], [3.0, 0.0]) && close(dashes[1].0[1], [3.5, 0.0]));
        // Too fine to see at this scale: solid.
        let mut w = Walker::new(&d, Lines::default(), 1.0);
        w.walk(&d.model);
        assert_eq!(w.sink.0.len(), 1);
        // The bounds pass never dashes.
        let mut w = Walker::new(&d, Lines::default(), 0.0);
        w.walk(&d.model);
        assert_eq!(w.sink.0.len(), 1);
    }

    #[test]
    fn a_nurbs_circle_is_round() {
        // The standard rational quadratic circle: nine control points, weights 1 and √2/2.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let ctrl = [
            [1.0, 0.0],
            [1.0, 1.0],
            [0.0, 1.0],
            [-1.0, 1.0],
            [-1.0, 0.0],
            [-1.0, -1.0],
            [0.0, -1.0],
            [1.0, -1.0],
            [1.0, 0.0],
        ];
        let spline = Spline {
            degree: 2,
            knots: vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
            ctrl: ctrl.iter().map(|p| [p[0], p[1], 0.0]).collect(),
            weights: (0..9).map(|i| if i % 2 == 0 { 1.0 } else { s }).collect(),
            fit: Vec::new(),
            closed: false,
        };
        let d = Drawing::default();
        let w = Walker::new(&d, Lines::default(), 0.001);
        let pts = w.spline(&spline, &Mat::ID);
        assert!(pts.len() > 50);
        for p in &pts {
            assert!((p[0].hypot(p[1]) - 1.0).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn text_is_cap_height_tall_and_centred_when_asked() {
        let mut d = Drawing::default();
        d.model.push(ent(Kind::Text {
            at: [0.0; 3],
            at2: Some([100.0, 50.0, 0.0]),
            height: 10.0,
            rotation: 0.0,
            width: 1.0,
            oblique: 0.0,
            mirror: 0,
            align: Align { h: 1, v: 2 },
            text: "H".into(),
        }));
        let mut w = Walker::new(&d, Bounds::default(), 0.01);
        w.walk(&d.model);
        let b = w.sink;
        assert!(
            (b.max[1] - b.min[1] - 10.0).abs() < 1e-9,
            "cap height: {b:?}"
        );
        assert!(
            ((b.min[0] + b.max[0]) / 2.0 - 100.0).abs() < 1.0,
            "centred on x: {b:?}"
        );
        assert!(
            ((b.min[1] + b.max[1]) / 2.0 - 50.0).abs() < 1e-9,
            "middle on y: {b:?}"
        );
    }

    #[test]
    fn a_square_renders_inside_its_margin() {
        let mut d = Drawing::default();
        d.layers.insert("0".into(), layer(Color::Index(1), false));
        d.model.push(ent(Kind::Polyline {
            pts: vec![
                [0.0; 3],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
            bulges: vec![0.0; 4],
            closed: true,
            width: 0.0,
            ocs: true,
        }));
        let (rgba, w, h) = render(d, 200, 100).unwrap();
        assert_eq!((w, h), (100, 100), "square, fitted to the short side");
        let px = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        assert_eq!(
            px(1, 1),
            [SHEET[0], SHEET[1], SHEET[2], 255],
            "the margin is sheet"
        );
        assert_eq!(
            px(50, 50),
            [SHEET[0], SHEET[1], SHEET[2], 255],
            "inside is sheet"
        );
        // The left edge sits at the 4% margin: about 100 * 0.04 / 1.08 = 3.7 px in.
        let edge = (0..20).find(|&x| px(x, 50)[0] > 128).expect("an edge");
        assert!((3..=5).contains(&edge), "edge at {edge}");
        assert!(render(Drawing::default(), 100, 100).is_err());
    }
}

#[cfg(test)]
mod hatch_tests {
    use super::super::read::{Edge, PatternLine};
    use super::*;

    /// Every segment the walk emits.
    #[derive(Default)]
    struct Segs(Vec<Vec<[f64; 2]>>, usize);

    impl Sink for Segs {
        fn line(&mut self, pts: &[[f64; 2]], _: [u8; 3], _: f64, _: bool) {
            self.0.push(pts.to_vec());
        }
        fn fill(&mut self, _: &[Vec<[f64; 2]>], _: [u8; 3], _: u8) {
            self.1 += 1;
        }
    }

    fn square(x0: f64, y0: f64, size: f64) -> Edge {
        Edge::Poly(
            vec![
                [x0, y0],
                [x0 + size, y0],
                [x0 + size, y0 + size],
                [x0, y0 + size],
            ],
            vec![0.0; 4],
        )
    }

    fn hatch(paths: Vec<(i64, Edge)>, style: i64, pattern: Vec<PatternLine>) -> Drawing {
        let mut d = Drawing::default();
        d.model.push(Entity {
            layer: "0".into(),
            color: Color::Index(7),
            linetype: None,
            ltscale: 1.0,
            normal: [0.0, 0.0, 1.0],
            kind: Kind::Hatch {
                solid: pattern.is_empty(),
                elevation: 0.0,
                paths: paths.into_iter().map(|(f, e)| (f, vec![e])).collect(),
                style,
                pattern,
            },
        });
        d
    }

    fn horizontal(spacing: f64, dashes: Vec<f64>) -> Vec<PatternLine> {
        vec![PatternLine {
            angle: 0.0,
            base: [0.0, 0.5],
            offset: [0.0, spacing],
            dashes,
        }]
    }

    #[test]
    fn pattern_lines_are_clipped_to_the_boundary_with_holes() {
        // A 10 x 10 square with a 4 x 4 hole in its middle, hatched with horizontal lines 1 apart.
        let d = hatch(
            vec![(1, square(0.0, 0.0, 10.0)), (0, square(3.0, 3.0, 4.0))],
            0,
            horizontal(1.0, Vec::new()),
        );
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.walk(&d.model);
        let segs = w.sink.0;
        // Lines at y = 0.5 .. 9.5: ten of them; the four crossing the hole split in two.
        assert_eq!(segs.len(), 14, "{segs:?}");
        assert_eq!(w.sink.1, 0, "a pattern isn't a fill");
        let through_hole: Vec<_> = segs
            .iter()
            .filter(|s| (s[0][1] - 4.5).abs() < 1e-9)
            .collect();
        assert_eq!(through_hole.len(), 2);
        assert!(
            (through_hole[0][1][0] - 3.0).abs() < 1e-9,
            "stops at the hole: {through_hole:?}"
        );
    }

    #[test]
    fn ignore_style_hatches_over_islands() {
        let d = hatch(
            vec![(1, square(0.0, 0.0, 10.0)), (0, square(3.0, 3.0, 4.0))],
            2,
            horizontal(1.0, Vec::new()),
        );
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.walk(&d.model);
        assert_eq!(w.sink.0.len(), 10);
    }

    #[test]
    fn pattern_lines_are_dashed_from_their_origin() {
        // Dash 2, gap 1 along a 10-long line: 0-2, 3-5, 6-8, 9-10.
        let d = hatch(
            vec![(1, square(0.0, 0.0, 10.0))],
            0,
            horizontal(20.0, vec![2.0, -1.0]),
        );
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.walk(&d.model);
        let xs: Vec<(f64, f64)> = w.sink.0.iter().map(|s| (s[0][0], s[1][0])).collect();
        let want = [(0.0, 2.0), (3.0, 5.0), (6.0, 8.0), (9.0, 10.0)];
        assert_eq!(xs.len(), want.len(), "{xs:?}");
        for (got, want) in xs.iter().zip(want) {
            assert!(
                (got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9,
                "{xs:?}"
            );
        }
    }

    #[test]
    fn a_pattern_too_dense_to_see_is_a_tint() {
        // Lines 0.001 apart at 25 px per unit: 0.025 px.
        let d = hatch(
            vec![(1, square(0.0, 0.0, 10.0))],
            0,
            horizontal(0.001, Vec::new()),
        );
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.walk(&d.model);
        assert!(w.sink.0.is_empty());
        assert_eq!(w.sink.1, 1);
    }

    #[test]
    fn points_draw_in_the_drawing_style() {
        let mut d = Drawing {
            pdmode: 34, // + in a circle
            ..Drawing::default()
        };
        d.model.push(Entity {
            layer: "0".into(),
            color: Color::Index(7),
            linetype: None,
            ltscale: 1.0,
            normal: [0.0, 0.0, 1.0],
            kind: Kind::Point([5.0, 5.0, 0.0]),
        });
        let mut defpoint = d.model[0].clone();
        defpoint.layer = "DEFPOINTS".into();
        d.model.push(defpoint);
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.point_size = 2.0;
        w.walk(&d.model);
        assert_eq!(
            w.sink.0.len(),
            3,
            "two strokes and a circle; the DEFPOINTS point draws nothing"
        );
        assert!(w.sink.0[2].len() > 8, "the circle");
        d.pdmode = 1;
        let mut w = Walker::new(&d, Segs::default(), 0.01);
        w.walk(&d.model);
        assert!(w.sink.0.is_empty(), "mode 1 draws nothing");
    }
}
