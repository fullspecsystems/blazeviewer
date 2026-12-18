//! DXF bytes → [`Drawing`]: the group-code pairs (ASCII or binary), then the three sections a
//! picture needs — the LAYER table, the BLOCKS and the ENTITIES — into typed [`Entity`]s. Every
//! other section, table and entity is skipped, and a value that will not parse becomes a default
//! rather than an error, because CAD exporters write sloppy DXF and one bad number in an object we
//! never draw must not cost the whole drawing.

use std::collections::HashMap;

/// Binary DXF's sentinel. What follows is the same group-code stream, with typed values.
pub(super) const BINARY_SENTINEL: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\x00";

/// One group code's value, as the file stored it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Val<'a> {
    Text(&'a [u8]),
    Float(f64),
    Int(i64),
}

impl Val<'_> {
    /// The value as a number; NaN when it is text that doesn't parse (callers check finiteness
    /// where it matters). Accepts a decimal comma, which some localized exporters write.
    pub(super) fn f(&self) -> f64 {
        match *self {
            Val::Float(v) => v,
            Val::Int(v) => v as f64,
            Val::Text(t) => {
                let s = std::str::from_utf8(t).unwrap_or("").trim();
                s.parse::<f64>()
                    .or_else(|_| s.replace(',', ".").parse::<f64>())
                    .unwrap_or(f64::NAN)
            }
        }
    }

    /// The value as an integer (0 when it won't parse). Text that holds a real is truncated.
    pub(super) fn i(&self) -> i64 {
        match *self {
            Val::Int(v) => v,
            Val::Float(v) if v.is_finite() => v as i64,
            Val::Float(_) => 0,
            Val::Text(t) => {
                let s = std::str::from_utf8(t).unwrap_or("").trim();
                s.parse::<i64>()
                    .ok()
                    .or_else(|| {
                        s.parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .map(|v| v as i64)
                    })
                    .unwrap_or(0)
            }
        }
    }

    /// The value as text: UTF-8 when it is (DXF 2007 and later), else Windows-1252, the
    /// code page nearly every older drawing was written in.
    pub(super) fn text(&self) -> String {
        match *self {
            Val::Text(t) => match std::str::from_utf8(t) {
                Ok(s) => s.to_owned(),
                Err(_) => t.iter().map(|&b| cp1252(b)).collect(),
            },
            Val::Float(v) => v.to_string(),
            Val::Int(v) => v.to_string(),
        }
    }

    /// Whether this is the text `s` (ignoring case and surrounding spaces), the test for section,
    /// table and entity names.
    pub(super) fn is(&self, s: &str) -> bool {
        match *self {
            Val::Text(t) => trim_ascii(t).eq_ignore_ascii_case(s.as_bytes()),
            _ => false,
        }
    }
}

/// A Windows-1252 byte as a char (0x80-0x9F differ from Latin-1).
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

fn trim_ascii(t: &[u8]) -> &[u8] {
    let start = t
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(t.len());
    let end = t
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |e| e + 1);
    &t[start..end]
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Pair<'a> {
    pub code: i32,
    pub val: Val<'a>,
}

/// The group-code stream. Ends (rather than erroring) at the first code that won't parse, so a
/// truncated file draws what it has.
struct Pairs<'a> {
    data: &'a [u8],
    pos: usize,
    /// `None` for ASCII; for binary, whether group codes are one byte (R12) or two.
    binary: Option<bool>,
}

impl<'a> Pairs<'a> {
    fn new(data: &'a [u8]) -> Self {
        if let Some(rest) = data.strip_prefix(BINARY_SENTINEL) {
            // R12 writes one-byte group codes and later releases two; the first pair is always
            // `0 SECTION`, so the byte after the sentinel tells them apart.
            let one_byte = rest.get(1) == Some(&b'S');
            return Pairs {
                data,
                pos: BINARY_SENTINEL.len(),
                binary: Some(one_byte),
            };
        }
        let pos = if data.starts_with(b"\xEF\xBB\xBF") {
            3
        } else {
            0
        };
        Pairs {
            data,
            pos,
            binary: None,
        }
    }

    /// The next line, without its line ending.
    fn line(&mut self) -> Option<&'a [u8]> {
        if self.pos >= self.data.len() {
            return None;
        }
        let rest = &self.data[self.pos..];
        let (line, used) = match rest.iter().position(|&b| b == b'\n') {
            Some(n) => (&rest[..n], n + 1),
            None => (rest, rest.len()),
        };
        self.pos += used;
        Some(line.strip_suffix(b"\r").unwrap_or(line))
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn binary_pair(&mut self, one_byte: bool) -> Option<Pair<'a>> {
        let code = if one_byte {
            match self.take(1)?[0] {
                255 => i16::from_le_bytes(self.take(2)?.try_into().ok()?) as i32,
                c => c as i32,
            }
        } else {
            i16::from_le_bytes(self.take(2)?.try_into().ok()?) as i32
        };
        let val = match code {
            310..=319 | 1004 => {
                let n = self.take(1)?[0] as usize;
                Val::Text(self.take(n)?)
            }
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                Val::Float(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                Val::Int(i16::from_le_bytes(self.take(2)?.try_into().ok()?) as i64)
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                Val::Int(i32::from_le_bytes(self.take(4)?.try_into().ok()?) as i64)
            }
            160..=169 => Val::Int(i64::from_le_bytes(self.take(8)?.try_into().ok()?)),
            290..=299 => Val::Int(self.take(1)?[0] as i64),
            _ => {
                let rest = self.data.get(self.pos..)?;
                let n = rest.iter().position(|&b| b == 0)?;
                let s = &rest[..n];
                self.pos += n + 1;
                Val::Text(s)
            }
        };
        Some(Pair { code, val })
    }
}

impl<'a> Iterator for Pairs<'a> {
    type Item = Pair<'a>;

    fn next(&mut self) -> Option<Pair<'a>> {
        if let Some(one_byte) = self.binary {
            return self.binary_pair(one_byte);
        }
        // Blank lines between pairs are not DXF, but tolerating them costs nothing.
        let code = loop {
            let line = self.line()?;
            let t = trim_ascii(line);
            if !t.is_empty() {
                break std::str::from_utf8(t).ok()?.parse::<i32>().ok()?;
            }
        };
        let val = self.line()?;
        Some(Pair {
            code,
            val: Val::Text(val),
        })
    }
}

/// Whether `bytes` start like a DXF: the binary sentinel, or (after a BOM, blank lines and `999`
/// comments) the pair `0 SECTION`. Every DXF begins with a section.
pub(super) fn looks_like_dxf(bytes: &[u8]) -> bool {
    if bytes.starts_with(BINARY_SENTINEL) {
        return true;
    }
    let mut pairs = Pairs::new(bytes);
    for _ in 0..64 {
        match pairs.next() {
            Some(Pair { code: 999, .. }) => continue,
            Some(Pair { code: 0, val }) => return val.is("SECTION"),
            _ => return false,
        }
    }
    false
}

/// One entity record: its type and its pairs, in file order.
struct Record<'a> {
    kind: Val<'a>,
    pairs: Vec<Pair<'a>>,
}

impl<'a> Record<'a> {
    fn is(&self, s: &str) -> bool {
        self.kind.is(s)
    }

    fn get(&self, code: i32) -> Option<Val<'a>> {
        self.pairs.iter().find(|p| p.code == code).map(|p| p.val)
    }

    fn f(&self, code: i32, default: f64) -> f64 {
        self.get(code).map_or(default, |v| v.f())
    }

    fn i(&self, code: i32, default: i64) -> i64 {
        self.get(code).map_or(default, |v| v.i())
    }

    /// The point whose x has group code `code` (y and z follow at +10 and +20; z defaults to 0).
    fn point(&self, code: i32) -> Option<P3> {
        let x = self.get(code)?.f();
        let y = self.f(code + 10, 0.0);
        let z = self.f(code + 20, 0.0);
        Some([x, y, z])
    }
}

/// Records, with one of put-back for the POLYLINE and INSERT readers, which must look one past
/// their followers.
struct Records<'a> {
    pairs: std::iter::Peekable<Pairs<'a>>,
    back: Option<Record<'a>>,
}

impl<'a> Records<'a> {
    fn next(&mut self) -> Option<Record<'a>> {
        if let Some(r) = self.back.take() {
            return Some(r);
        }
        // Skip to the next `0` (only the start of a file can hold strays).
        let kind = loop {
            let p = self.pairs.next()?;
            if p.code == 0 {
                break p.val;
            }
        };
        let mut pairs = Vec::new();
        while let Some(p) = self.pairs.peek() {
            if p.code == 0 {
                break;
            }
            pairs.push(*p);
            self.pairs.next();
        }
        Some(Record { kind, pairs })
    }

    fn put_back(&mut self, r: Record<'a>) {
        self.back = Some(r);
    }
}

pub(super) type P3 = [f64; 3];

/// An entity's colour as the file gave it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Color {
    ByLayer,
    ByBlock,
    /// An AutoCAD Color Index, 1-255.
    Index(u8),
    Rgb([u8; 3]),
}

#[derive(Debug, Clone)]
pub(super) struct Layer {
    pub color: Color,
    /// Off (a negative colour) or frozen.
    pub hidden: bool,
    /// Upper-cased; `None` is continuous.
    pub linetype: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Block {
    pub base: P3,
    pub entities: Vec<Entity>,
}

#[derive(Debug, Default)]
pub(super) struct Drawing {
    /// Keyed by upper-cased name: DXF names are case-insensitive.
    pub layers: HashMap<String, Layer>,
    pub blocks: HashMap<String, Block>,
    pub model: Vec<Entity>,
    /// Paper-space entities, drawn only when model space has nothing (a drawing exported as a
    /// sheet).
    pub paper: Vec<Entity>,
    /// Line types by upper-cased name: dash lengths, positive drawn, negative a gap, 0 a dot.
    pub linetypes: HashMap<String, Vec<f64>>,
    /// The drawing's line type scale (`$LTSCALE`); 0 when the header doesn't say.
    pub ltscale: f64,
    /// How POINTs draw (`$PDMODE`: 0 a dot, 1 nothing, 2 +, 3 x, 4 a tick, plus 32 for a
    /// circle and 64 for a square around it) and at what size (`$PDSIZE`: 0 is 5% of the
    /// drawing's height, negative a percentage of it, positive drawing units).
    pub pdmode: i64,
    pub pdsize: f64,
}

#[derive(Debug, Clone)]
pub(super) struct Entity {
    /// Upper-cased.
    pub layer: String,
    pub color: Color,
    /// Upper-cased line type name; `None` is ByLayer.
    pub linetype: Option<String>,
    /// The entity's own line type scale.
    pub ltscale: f64,
    /// The extrusion direction, which fixes the entity's object coordinate system (OCS).
    pub normal: P3,
    pub kind: Kind,
}

/// A hatch boundary edge, in the hatch's OCS.
#[derive(Debug, Clone)]
pub(super) enum Edge {
    Line([f64; 2], [f64; 2]),
    /// Centre, radius, start and end angle (degrees, counter-clockwise), and whether the edge
    /// runs counter-clockwise (else it is traversed from end to start).
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        a1: f64,
        ccw: bool,
    },
    /// Centre, major axis (relative), minor/major ratio, start and end parameters (radians).
    Ellipse {
        c: [f64; 2],
        major: [f64; 2],
        ratio: f64,
        t0: f64,
        t1: f64,
        ccw: bool,
    },
    Spline(Spline),
    /// A polyline boundary: vertices, bulges, closed.
    Poly(Vec<[f64; 2]>, Vec<f64>),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Spline {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub ctrl: Vec<P3>,
    pub weights: Vec<f64>,
    pub fit: Vec<P3>,
    pub closed: bool,
}

/// One family of a hatch pattern's parallel lines, in the hatch's OCS.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PatternLine {
    /// Degrees.
    pub angle: f64,
    pub base: [f64; 2],
    /// From one line of the family to the next.
    pub offset: [f64; 2],
    /// Dash lengths along each line, as a line type's; empty is a solid line.
    pub dashes: Vec<f64>,
}

/// TEXT's alignment, from group codes 72 and 73 (74 in an ATTRIB).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Align {
    pub h: i64,
    pub v: i64,
}

#[derive(Debug, Clone)]
pub(super) enum Kind {
    Line(P3, P3),
    /// Centre and radius, in the OCS.
    Circle(P3, f64),
    /// Centre, radius, start and end angle in degrees (counter-clockwise), in the OCS.
    Arc(P3, f64, f64, f64),
    /// Centre and major axis (WCS), minor/major ratio, start and end parameters (radians).
    Ellipse {
        c: P3,
        major: P3,
        ratio: f64,
        t0: f64,
        t1: f64,
    },
    /// Vertices with their bulges (the arc to the next vertex), closed, a constant width, and
    /// whether the vertices are in the OCS (2D) or the WCS (3D).
    Polyline {
        pts: Vec<P3>,
        bulges: Vec<f64>,
        closed: bool,
        width: f64,
        ocs: bool,
    },
    /// Line segments in the WCS: a polyface or polygon mesh's edges, or a 3DFACE's.
    Segments(Vec<(P3, P3)>),
    Spline(Spline),
    /// A filled quadrilateral (SOLID, TRACE), corners in drawing order, in the OCS.
    Solid([P3; 4]),
    Hatch {
        solid: bool,
        elevation: f64,
        /// Each boundary path with its flags (1 external, 16 outermost).
        paths: Vec<(i64, Vec<Edge>)>,
        /// 0 normal (islands alternate), 1 outer (only the outermost area), 2 ignore (islands
        /// filled over).
        style: i64,
        /// The pattern's lines, already scaled and turned by the hatch's pattern scale and
        /// angle; empty for a solid fill.
        pattern: Vec<PatternLine>,
    },
    /// A POINT, drawn in the drawing's point style.
    Point(P3),
    Text {
        at: P3,
        at2: Option<P3>,
        height: f64,
        rotation: f64,
        width: f64,
        oblique: f64,
        mirror: i64,
        align: Align,
        text: String,
    },
    /// MTEXT: insertion point (WCS), height, wrap width (0: none), attachment (1-9), the
    /// x direction (WCS) when given, else a rotation in degrees, line spacing factor, raw text.
    MText {
        at: P3,
        height: f64,
        wrap: f64,
        attach: i64,
        xdir: Option<P3>,
        rotation: f64,
        spacing: f64,
        text: String,
    },
    Insert {
        block: String,
        at: P3,
        scale: P3,
        rotation: f64,
        cols: u32,
        rows: u32,
        col_gap: f64,
        row_gap: f64,
        attribs: Vec<Entity>,
    },
    /// A DIMENSION's picture: its block, inserted at `at` (usually the origin) without scale.
    BlockRef {
        block: String,
        at: P3,
    },
}

/// The cap on any one count a file states (vertices, edges, knots): a hostile count can't make us
/// loop or allocate past what the file could hold.
const MAX_COUNT: usize = 1 << 22;

pub(super) fn read(bytes: &[u8]) -> Drawing {
    let mut recs = Records {
        pairs: Pairs::new(bytes).peekable(),
        back: None,
    };
    let mut d = Drawing::default();
    while let Some(r) = recs.next() {
        if r.is("EOF") {
            break;
        }
        if !r.is("SECTION") {
            continue;
        }
        let name = r
            .get(2)
            .map(|v| v.text().to_ascii_uppercase())
            .unwrap_or_default();
        match name.as_str() {
            "HEADER" => {
                // The header is one run of `9 $NAME` pairs, each followed by its value.
                let var = |name: &str, code: i32| {
                    let at = r.pairs.iter().position(|p| p.code == 9 && p.val.is(name));
                    at.and_then(|i| r.pairs.get(i + 1))
                        .filter(|p| p.code == code)
                        .map(|p| p.val)
                };
                d.ltscale = var("$LTSCALE", 40).map_or(0.0, |v| v.f());
                d.pdmode = var("$PDMODE", 70).map_or(0, |v| v.i());
                d.pdsize = var("$PDSIZE", 40).map_or(0.0, |v| v.f());
                skip_section(&mut recs);
            }
            "TABLES" => read_tables(&mut recs, &mut d),
            "BLOCKS" => read_blocks(&mut recs, &mut d),
            "ENTITIES" => {
                let (mut model, mut paper) = (Vec::new(), Vec::new());
                read_entities(&mut recs, &mut model, Some(&mut paper));
                d.model.append(&mut model);
                d.paper.append(&mut paper);
            }
            _ => skip_section(&mut recs),
        }
    }
    d
}

fn skip_section(recs: &mut Records) {
    while let Some(r) = recs.next() {
        if r.is("ENDSEC") || r.is("EOF") {
            break;
        }
    }
}

fn read_tables(recs: &mut Records, d: &mut Drawing) {
    while let Some(r) = recs.next() {
        if r.is("ENDSEC") || r.is("EOF") {
            break;
        }
        if r.is("LTYPE") {
            if let Some(name) = r.get(2).map(|v| v.text().trim().to_ascii_uppercase()) {
                let dashes = r
                    .pairs
                    .iter()
                    .filter(|p| p.code == 49)
                    .take(64)
                    .map(|p| p.val.f());
                d.linetypes.insert(name, dashes.collect());
            }
            continue;
        }
        if !r.is("LAYER") {
            continue;
        }
        let Some(name) = r.get(2).map(|v| v.text().trim().to_ascii_uppercase()) else {
            continue;
        };
        let aci = r.i(62, 7);
        let color = match r.get(420) {
            Some(v) => Color::Rgb(rgb(v.i())),
            None => Color::Index(aci.unsigned_abs().clamp(1, 255) as u8),
        };
        let hidden = aci < 0 || r.i(70, 0) & 1 != 0;
        let linetype = r.get(6).map(|v| v.text().trim().to_ascii_uppercase());
        d.layers.insert(
            name,
            Layer {
                color,
                hidden,
                linetype,
            },
        );
    }
}

fn read_blocks(recs: &mut Records, d: &mut Drawing) {
    while let Some(r) = recs.next() {
        if r.is("ENDSEC") || r.is("EOF") {
            break;
        }
        if !r.is("BLOCK") {
            continue;
        }
        let name = r
            .get(2)
            .map(|v| v.text().trim().to_ascii_uppercase())
            .unwrap_or_default();
        let base = r.point(10).unwrap_or_default();
        let mut entities = Vec::new();
        read_entities(recs, &mut entities, None);
        // An external reference's geometry lives in another file: draw nothing for it.
        if r.i(70, 0) & 4 != 0 {
            entities.clear();
        }
        d.blocks.insert(name, Block { base, entities });
    }
}

/// Entities until ENDSEC or ENDBLK. Paper-space ones go to `paper` when given (the ENTITIES
/// section), and are dropped otherwise.
fn read_entities(recs: &mut Records, out: &mut Vec<Entity>, mut paper: Option<&mut Vec<Entity>>) {
    while let Some(r) = recs.next() {
        if r.is("ENDSEC") || r.is("ENDBLK") || r.is("EOF") {
            return;
        }
        let in_paper = r.i(67, 0) == 1;
        let Some(e) = entity(r, recs, paper.is_some()) else {
            continue;
        };
        match (in_paper, paper.as_deref_mut()) {
            (false, _) => out.push(e),
            (true, Some(p)) => p.push(e),
            (true, None) => out.push(e),
        }
    }
}

fn rgb(v: i64) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

fn common(r: &Record, kind: Kind) -> Entity {
    let color = match (r.get(420), r.get(62).map(|v| v.i())) {
        // ByBlock and ByLayer win over a true colour written alongside them.
        (_, Some(0)) => Color::ByBlock,
        (_, Some(256)) => Color::ByLayer,
        (Some(v), _) => Color::Rgb(rgb(v.i())),
        (None, Some(i)) if (1..=255).contains(&i) => Color::Index(i as u8),
        (None, Some(i)) if (-255..=-1).contains(&i) => Color::Index(i.unsigned_abs() as u8),
        _ => Color::ByLayer,
    };
    Entity {
        layer: r
            .get(8)
            .map(|v| v.text().trim().to_ascii_uppercase())
            .unwrap_or_else(|| "0".into()),
        color,
        linetype: r
            .get(6)
            .map(|v| v.text().trim().to_ascii_uppercase())
            .filter(|n| n != "BYLAYER"),
        ltscale: r.f(48, 1.0),
        normal: r.point(210).unwrap_or([0.0, 0.0, 1.0]),
        kind,
    }
}

/// The entity `r` is, reading its followers (VERTEX, ATTRIB … SEQEND) from `recs`. `None` for
/// what we don't draw. `top` is outside any block: an attribute definition shows its tag only
/// there.
fn entity<'a>(r: Record<'a>, recs: &mut Records<'a>, top: bool) -> Option<Entity> {
    // Invisible (60 = 1).
    if r.i(60, 0) == 1 && !r.is("POLYLINE") && !r.is("INSERT") {
        return None;
    }
    let kind = if r.is("LINE") {
        Kind::Line(r.point(10)?, r.point(11)?)
    } else if r.is("CIRCLE") {
        Kind::Circle(r.point(10)?, r.f(40, 0.0))
    } else if r.is("ARC") {
        Kind::Arc(r.point(10)?, r.f(40, 0.0), r.f(50, 0.0), r.f(51, 360.0))
    } else if r.is("ELLIPSE") {
        Kind::Ellipse {
            c: r.point(10)?,
            major: r.point(11)?,
            ratio: r.f(40, 1.0),
            t0: r.f(41, 0.0),
            t1: r.f(42, std::f64::consts::TAU),
        }
    } else if r.is("LWPOLYLINE") {
        lwpolyline(&r)
    } else if r.is("POLYLINE") {
        return polyline(r, recs);
    } else if r.is("SPLINE") {
        Kind::Spline(spline(&r))
    } else if r.is("HELIX") {
        // A spline, then the helix's own subclass: its axis point (10), start point (11),
        // radius (40) and turns (41) would read as one more control point, fit point, knot and
        // weight, which bent the curve and drew a line to the axis. Read the spline part alone.
        let end = r
            .pairs
            .iter()
            .position(|p| p.code == 100 && p.val.is("AcDbHelix"))
            .unwrap_or(r.pairs.len());
        Kind::Spline(spline(&Record {
            kind: r.kind,
            pairs: r.pairs[..end].to_vec(),
        }))
    } else if r.is("SOLID") || r.is("TRACE") {
        let a = r.point(10)?;
        let b = r.point(11).unwrap_or(a);
        let c = r.point(12).unwrap_or(b);
        let d = r.point(13).unwrap_or(c);
        // SOLID's third and fourth corners are stored crosswise.
        Kind::Solid([a, b, d, c])
    } else if r.is("3DFACE") {
        let a = r.point(10)?;
        let b = r.point(11).unwrap_or(a);
        let c = r.point(12).unwrap_or(b);
        let d = r.point(13).unwrap_or(c);
        let hidden = r.i(70, 0);
        let corners = [a, b, c, d];
        let edges = (0..4)
            .filter(|k| hidden & (1 << k) == 0)
            .map(|k| (corners[k], corners[(k + 1) % 4]))
            .filter(|(p, q)| p != q)
            .collect();
        Kind::Segments(edges)
    } else if r.is("HATCH") {
        hatch(&r)
    } else if r.is("POINT") {
        Kind::Point(r.point(10)?)
    } else if r.is("TEXT") || r.is("ATTRIB") || (top && r.is("ATTDEF")) {
        // An ATTRIB keeps its vertical alignment in 74 (its 73 is a field length), and one
        // flagged invisible is a hidden value. An ATTDEF outside a block shows its tag.
        let attdef = r.is("ATTDEF");
        let attrib = attdef || r.is("ATTRIB");
        if attrib && r.i(70, 0) & 1 != 0 {
            return None;
        }
        Kind::Text {
            at: r.point(10)?,
            at2: r.point(11),
            height: r.f(40, 0.0),
            rotation: r.f(50, 0.0),
            width: r.f(41, 1.0),
            oblique: r.f(51, 0.0),
            mirror: r.i(71, 0),
            align: Align {
                h: r.i(72, 0),
                v: r.i(if attrib { 74 } else { 73 }, 0),
            },
            text: r
                .get(if attdef { 2 } else { 1 })
                .map(|v| v.text())
                .unwrap_or_default(),
        }
    } else if r.is("MTEXT") {
        // The text comes in 250-character chunks: any number of 3s, then the last in 1.
        let mut text = String::new();
        for p in r.pairs.iter().filter(|p| p.code == 3) {
            text.push_str(&p.val.text());
        }
        if let Some(v) = r.get(1) {
            text.push_str(&v.text());
        }
        Kind::MText {
            at: r.point(10)?,
            height: r.f(40, 0.0),
            wrap: r.f(41, 0.0),
            attach: r.i(71, 1),
            xdir: r.point(11),
            rotation: r.f(50, 0.0),
            spacing: r.f(44, 1.0),
            text,
        }
    } else if r.is("INSERT") {
        return insert(r, recs);
    } else if r.is("DIMENSION") {
        Kind::BlockRef {
            block: r.get(2)?.text().trim().to_ascii_uppercase(),
            at: r.point(12).unwrap_or_default(),
        }
    } else if r.is("ACAD_TABLE") {
        // A table's picture is its block, placed at the table's insertion point.
        Kind::BlockRef {
            block: r.get(2)?.text().trim().to_ascii_uppercase(),
            at: r.point(10).unwrap_or_default(),
        }
    } else if r.is("LEADER") {
        let pts: Vec<P3> = points(&r, 10);
        if r.i(72, 0) == 1 {
            // A spline leader: a smooth curve through its vertices.
            Kind::Spline(Spline {
                degree: 3,
                fit: pts,
                ..Spline::default()
            })
        } else {
            Kind::Polyline {
                bulges: vec![0.0; pts.len()],
                pts,
                closed: false,
                width: 0.0,
                ocs: false,
            }
        }
    } else {
        return None;
    };
    Some(common(&r, kind))
}

/// Every point whose x has group code `code`, in order (y and z read from the pairs that follow).
fn points(r: &Record, code: i32) -> Vec<P3> {
    let mut out = Vec::new();
    let mut cur: Option<P3> = None;
    for p in &r.pairs {
        if p.code == code {
            if let Some(q) = cur.take() {
                out.push(q);
            }
            cur = Some([p.val.f(), 0.0, 0.0]);
        } else if let Some(q) = cur.as_mut() {
            if p.code == code + 10 {
                q[1] = p.val.f();
            } else if p.code == code + 20 {
                q[2] = p.val.f();
                out.push(cur.take().unwrap());
            }
        }
        if out.len() >= MAX_COUNT {
            break;
        }
    }
    out.extend(cur);
    out
}

fn lwpolyline(r: &Record) -> Kind {
    let elevation = r.f(38, 0.0);
    let mut pts: Vec<P3> = Vec::new();
    let mut bulges: Vec<f64> = Vec::new();
    for p in &r.pairs {
        match p.code {
            10 if pts.len() < MAX_COUNT => {
                pts.push([p.val.f(), 0.0, elevation]);
                bulges.push(0.0);
            }
            20 => {
                if let Some(q) = pts.last_mut() {
                    q[1] = p.val.f();
                }
            }
            42 => {
                if let Some(b) = bulges.last_mut() {
                    *b = p.val.f();
                }
            }
            _ => {}
        }
    }
    Kind::Polyline {
        pts,
        bulges,
        closed: r.i(70, 0) & 1 != 0,
        width: r.f(43, 0.0).max(r.f(40, 0.0)),
        ocs: true,
    }
}

fn polyline<'a>(r: Record<'a>, recs: &mut Records<'a>) -> Option<Entity> {
    let flags = r.i(70, 0);
    let mut verts: Vec<Record<'a>> = Vec::new();
    while let Some(v) = recs.next() {
        if v.is("VERTEX") {
            if verts.len() < MAX_COUNT {
                verts.push(v);
            }
        } else {
            if !v.is("SEQEND") {
                recs.put_back(v);
            }
            break;
        }
    }
    if r.i(60, 0) == 1 {
        return None;
    }
    let closed = flags & 1 != 0;
    let kind = if flags & 64 != 0 {
        // Polyface mesh: vertices (flag 64|128), then faces (flag 128 alone) whose 71-74 are
        // 1-based vertex indices, negative where the edge from that vertex is hidden.
        let mut at = Vec::new();
        let mut segs = Vec::new();
        for v in &verts {
            let vf = v.i(70, 0);
            if vf & 64 != 0 {
                at.push(v.point(10).unwrap_or_default());
            } else if vf & 128 != 0 {
                let idx: Vec<i64> = [71, 72, 73, 74]
                    .iter()
                    .map(|&c| v.i(c, 0))
                    .filter(|&i| i != 0)
                    .collect();
                for k in 0..idx.len() {
                    let (a, b) = (idx[k], idx[(k + 1) % idx.len()]);
                    if a <= 0 {
                        continue;
                    }
                    let get = |i: i64| at.get(i.unsigned_abs() as usize - 1).copied();
                    if let (Some(p), Some(q)) = (get(a), get(b)) {
                        segs.push((p, q));
                    }
                }
            }
        }
        Kind::Segments(segs)
    } else if flags & 16 != 0 {
        // Polygon mesh: an M x N grid of vertices, drawn as its rows and columns.
        let (m, n) = (r.i(71, 0).max(0) as usize, r.i(72, 0).max(0) as usize);
        let pts: Vec<P3> = verts
            .iter()
            .map(|v| v.point(10).unwrap_or_default())
            .collect();
        let mut segs = Vec::new();
        if m * n <= pts.len() && m > 0 && n > 0 {
            for i in 0..m {
                for j in 0..n {
                    let p = pts[i * n + j];
                    if j + 1 < n || flags & 32 != 0 {
                        segs.push((p, pts[i * n + (j + 1) % n]));
                    }
                    if i + 1 < m || flags & 1 != 0 {
                        segs.push((p, pts[((i + 1) % m) * n + j]));
                    }
                }
            }
        }
        Kind::Segments(segs)
    } else {
        // A 2D (OCS, with bulges) or 3D (WCS) polyline. A spline- or curve-fit one carries its
        // frame's control points (flag 16) alongside the fitted vertices: draw the fit.
        let three_d = flags & 8 != 0;
        let elevation = r.point(10).map_or(0.0, |p| p[2]);
        let mut pts = Vec::new();
        let mut bulges = Vec::new();
        for v in verts.iter().filter(|v| v.i(70, 0) & 16 == 0) {
            let mut p = v.point(10).unwrap_or_default();
            if !three_d {
                p[2] = elevation;
            }
            pts.push(p);
            bulges.push(if three_d { 0.0 } else { v.f(42, 0.0) });
        }
        Kind::Polyline {
            pts,
            bulges,
            closed,
            width: r.f(40, 0.0).max(r.f(41, 0.0)),
            ocs: !three_d,
        }
    };
    Some(common(&r, kind))
}

fn spline(r: &Record) -> Spline {
    let flags = r.i(70, 0);
    let knots: Vec<f64> = r
        .pairs
        .iter()
        .filter(|p| p.code == 40)
        .take(MAX_COUNT)
        .map(|p| p.val.f())
        .collect();
    let weights: Vec<f64> = r
        .pairs
        .iter()
        .filter(|p| p.code == 41)
        .take(MAX_COUNT)
        .map(|p| p.val.f())
        .collect();
    Spline {
        degree: r.i(71, 3).clamp(1, 10) as usize,
        knots,
        ctrl: points(r, 10),
        weights,
        fit: points(r, 11),
        closed: flags & 1 != 0,
    }
}

/// A cursor over a record's pairs for the formats whose meaning is positional (HATCH): `want`
/// moves to the next pair with that code, skipping any others in between.
struct Cursor<'r, 'a> {
    pairs: &'r [Pair<'a>],
    at: usize,
}

impl<'a> Cursor<'_, 'a> {
    fn want(&mut self, code: i32) -> Option<Val<'a>> {
        while self.at < self.pairs.len() {
            let p = self.pairs[self.at];
            self.at += 1;
            if p.code == code {
                return Some(p.val);
            }
        }
        None
    }

    fn f(&mut self, code: i32) -> Option<f64> {
        self.want(code).map(|v| v.f())
    }

    fn count(&mut self, code: i32) -> Option<usize> {
        self.want(code)
            .map(|v| (v.i().max(0) as usize).min(MAX_COUNT))
    }

    fn xy(&mut self, code: i32) -> Option<[f64; 2]> {
        // A pattern line's base point is 43, 44; everything else pairs x with y at +10.
        let y = if code == 43 { 44 } else { code + 10 };
        Some([self.f(code)?, self.f(y)?])
    }

    /// The code of the next pair, without moving.
    fn peek(&self) -> Option<i32> {
        self.pairs.get(self.at).map(|p| p.code)
    }
}

fn hatch(r: &Record) -> Kind {
    let elevation = r.point(10).map_or(0.0, |p| p[2]);
    let solid = r.i(70, 0) & 1 != 0 || r.i(450, 0) != 0;
    let mut c = Cursor {
        pairs: &r.pairs,
        at: 0,
    };
    let mut paths = Vec::new();
    let n_paths = c.count(91).unwrap_or(0);
    for _ in 0..n_paths {
        let Some(kind) = c.want(92).map(|v| v.i()) else {
            break;
        };
        let mut edges = Vec::new();
        if kind & 2 != 0 {
            let has_bulge = c.want(72).is_some_and(|v| v.i() != 0);
            let _closed = c.want(73);
            let n = c.count(93).unwrap_or(0);
            let mut pts = Vec::with_capacity(n.min(4096));
            let mut bulges = Vec::with_capacity(n.min(4096));
            for _ in 0..n {
                let Some(p) = c.xy(10) else { break };
                pts.push(p);
                bulges.push(if has_bulge && c.peek() == Some(42) {
                    c.f(42).unwrap_or(0.0)
                } else {
                    0.0
                });
            }
            edges.push(Edge::Poly(pts, bulges));
        } else {
            let n = c.count(93).unwrap_or(0);
            for _ in 0..n {
                let Some(t) = c.want(72).map(|v| v.i()) else {
                    break;
                };
                let edge = match t {
                    1 => (|| Some(Edge::Line(c.xy(10)?, c.xy(11)?)))(),
                    2 => (|| {
                        Some(Edge::Arc {
                            c: c.xy(10)?,
                            r: c.f(40)?,
                            a0: c.f(50)?,
                            a1: c.f(51)?,
                            ccw: c.want(73)?.i() != 0,
                        })
                    })(),
                    3 => (|| {
                        let centre = c.xy(10)?;
                        let major = c.xy(11)?;
                        let ratio = c.f(40)?;
                        // Stored as true angles in degrees: turn them into ellipse parameters.
                        let param = |deg: f64| {
                            let a = deg.to_radians();
                            (a.sin() / ratio.max(1e-12)).atan2(a.cos())
                        };
                        let a0 = c.f(50)?;
                        let a1 = c.f(51)?;
                        let ccw = c.want(73)?.i() != 0;
                        let (a0, a1) = if ccw {
                            (a0, a1)
                        } else {
                            (360.0 - a1, 360.0 - a0)
                        };
                        let (t0, mut t1) = (param(a0), param(a1));
                        if (a1 - a0).abs() >= 360.0 - 1e-9 {
                            t1 = t0 + std::f64::consts::TAU;
                        }
                        Some(Edge::Ellipse {
                            c: centre,
                            major,
                            ratio,
                            t0,
                            t1,
                            ccw,
                        })
                    })(),
                    4 => (|| {
                        let degree = c.want(94)?.i().clamp(1, 10) as usize;
                        let rational = c.want(73)?.i() != 0;
                        let _periodic = c.want(74)?;
                        let nk = c.count(95)?;
                        let nc = c.count(96)?;
                        let mut knots = Vec::with_capacity(nk.min(4096));
                        for _ in 0..nk {
                            knots.push(c.f(40)?);
                        }
                        let mut ctrl = Vec::with_capacity(nc.min(4096));
                        let mut weights = Vec::new();
                        for _ in 0..nc {
                            let [x, y] = c.xy(10)?;
                            ctrl.push([x, y, 0.0]);
                            if rational && c.peek() == Some(42) {
                                weights.push(c.f(42)?);
                            }
                        }
                        let mut fit = Vec::new();
                        if c.peek() == Some(97) {
                            let nf = c.count(97)?;
                            for _ in 0..nf {
                                let [x, y] = c.xy(11)?;
                                fit.push([x, y, 0.0]);
                            }
                        }
                        Some(Edge::Spline(Spline {
                            degree,
                            knots,
                            ctrl,
                            weights,
                            fit,
                            closed: false,
                        }))
                    })(),
                    _ => None,
                };
                match edge {
                    Some(e) => edges.push(e),
                    None => break,
                }
            }
        }
        // The source boundary objects (97, then that many 330 handles) close each path.
        if c.peek() == Some(97) {
            let n = c.count(97).unwrap_or(0);
            for _ in 0..n {
                if c.want(330).is_none() {
                    break;
                }
            }
        }
        if !edges.is_empty() {
            paths.push((kind, edges));
        }
    }
    // Then the style, the pattern type, and (for a pattern) its lines.
    let style = c.want(75).map_or(0, |v| v.i());
    let mut pattern = Vec::new();
    if !solid {
        let n = c.count(78).unwrap_or(0).min(64);
        for _ in 0..n {
            let line = (|| {
                let angle = c.f(53)?;
                let base = c.xy(43)?;
                let offset = [c.f(45)?, c.f(46)?];
                let dashes = c.count(79)?.min(64);
                let mut d = Vec::with_capacity(dashes);
                for _ in 0..dashes {
                    d.push(c.f(49)?);
                }
                Some(PatternLine {
                    angle,
                    base,
                    offset,
                    dashes: d,
                })
            })();
            match line {
                Some(l) => pattern.push(l),
                None => break,
            }
        }
    }
    Kind::Hatch {
        solid,
        elevation,
        paths,
        style,
        pattern,
    }
}

fn insert<'a>(r: Record<'a>, recs: &mut Records<'a>) -> Option<Entity> {
    let mut attribs = Vec::new();
    if r.i(66, 0) == 1 {
        while let Some(a) = recs.next() {
            if a.is("ATTRIB") {
                if let Some(e) = entity(a, recs, false) {
                    attribs.push(e);
                }
            } else {
                if !a.is("SEQEND") {
                    recs.put_back(a);
                }
                break;
            }
        }
    }
    if r.i(60, 0) == 1 {
        return None;
    }
    let kind = Kind::Insert {
        block: r.get(2)?.text().trim().to_ascii_uppercase(),
        at: r.point(10).unwrap_or_default(),
        scale: [r.f(41, 1.0), r.f(42, 1.0), r.f(43, 1.0)],
        rotation: r.f(50, 0.0),
        cols: r.i(70, 1).clamp(1, u16::MAX as i64) as u32,
        rows: r.i(71, 1).clamp(1, u16::MAX as i64) as u32,
        col_gap: r.f(44, 0.0),
        row_gap: r.f(45, 0.0),
        attribs,
    };
    Some(common(&r, kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ASCII DXF from `(code, value)` pairs, the way AutoCAD writes them.
    pub(super) fn dxf(pairs: &[(i32, &str)]) -> Vec<u8> {
        let mut s = String::new();
        for (c, v) in pairs {
            s.push_str(&format!("{c:>3}\r\n{v}\r\n"));
        }
        s.into_bytes()
    }

    fn entities(body: &[(i32, &str)]) -> Vec<u8> {
        let mut p = vec![(0, "SECTION"), (2, "ENTITIES")];
        p.extend_from_slice(body);
        p.extend_from_slice(&[(0, "ENDSEC"), (0, "EOF")]);
        dxf(&p)
    }

    #[test]
    fn a_dxf_is_recognized_by_its_first_section() {
        assert!(looks_like_dxf(&entities(&[])));
        assert!(looks_like_dxf(b"999\ncomment\n  0\nSECTION\n"));
        assert!(looks_like_dxf(b"\xEF\xBB\xBF0\nSECTION\n"));
        assert!(looks_like_dxf(BINARY_SENTINEL));
        assert!(!looks_like_dxf(b"<svg/>"));
        assert!(!looks_like_dxf(b"0\nLINE\n"));
        assert!(!looks_like_dxf(b""));
    }

    #[test]
    fn a_line_reads_with_its_layer_and_colour() {
        let d = read(&entities(&[
            (0, "LINE"),
            (8, "cut"),
            (62, "1"),
            (10, "0"),
            (20, "0"),
            (30, "0"),
            (11, "10.5"),
            (21, "2,5"),
            (31, "0"),
        ]));
        assert_eq!(d.model.len(), 1);
        let e = &d.model[0];
        assert_eq!(e.layer, "CUT");
        assert_eq!(e.color, Color::Index(1));
        match e.kind {
            Kind::Line(a, b) => {
                assert_eq!(a, [0.0, 0.0, 0.0]);
                assert_eq!(b, [10.5, 2.5, 0.0], "a decimal comma still reads");
            }
            ref k => panic!("{k:?}"),
        }
    }

    /// A HELIX is drawn from its spline part only, not the axis, radius and turns after it.
    #[test]
    fn a_helix_reads_as_its_spline_alone() {
        let d = read(&entities(&[
            (0, "HELIX"),
            (100, "AcDbEntity"),
            (100, "AcDbSpline"),
            (71, "3"),
            (40, "0"),
            (40, "0"),
            (40, "0"),
            (40, "0"),
            (40, "1"),
            (40, "1"),
            (40, "1"),
            (40, "1"),
            (10, "5"),
            (20, "0"),
            (30, "0"),
            (10, "0"),
            (20, "5"),
            (30, "0"),
            (10, "-5"),
            (20, "0"),
            (30, "0"),
            (10, "0"),
            (20, "-5"),
            (30, "0"),
            (100, "AcDbHelix"),
            (90, "29"),
            (91, "63"),
            (10, "0"),
            (20, "0"),
            (30, "0"),
            (11, "5"),
            (21, "0"),
            (31, "0"),
            (40, "5"),
            (41, "3"),
            (42, "0"),
        ]));
        match &d.model[0].kind {
            Kind::Spline(s) => {
                assert_eq!(s.ctrl.len(), 4, "no axis point among the control points");
                assert_eq!(s.knots.len(), 8, "no radius among the knots");
                assert!(s.weights.is_empty() && s.fit.is_empty(), "{s:?}");
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn layers_carry_colour_and_visibility() {
        let d = read(&dxf(&[
            (0, "SECTION"),
            (2, "TABLES"),
            (0, "TABLE"),
            (2, "LAYER"),
            (0, "LAYER"),
            (2, "Bends"),
            (62, "-3"),
            (6, "Hidden"),
            (70, "0"),
            (0, "LAYER"),
            (2, "Frozen"),
            (62, "5"),
            (70, "1"),
            (0, "LAYER"),
            (2, "Cut"),
            (62, "1"),
            (420, "16744448"),
            (0, "ENDTAB"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ]));
        assert!(
            d.layers["BENDS"].hidden,
            "a negative colour is a layer turned off"
        );
        assert_eq!(d.layers["BENDS"].linetype.as_deref(), Some("HIDDEN"));
        assert_eq!(d.layers["BENDS"].color, Color::Index(3));
        assert!(d.layers["FROZEN"].hidden);
        assert_eq!(d.layers["CUT"].color, Color::Rgb([255, 128, 0]));
        assert!(!d.layers["CUT"].hidden);
    }

    #[test]
    fn a_polyline_collects_its_vertices_up_to_seqend() {
        let d = read(&entities(&[
            (0, "POLYLINE"),
            (66, "1"),
            (70, "1"),
            (10, "0"),
            (20, "0"),
            (30, "2"),
            (0, "VERTEX"),
            (10, "0"),
            (20, "0"),
            (42, "1"),
            (0, "VERTEX"),
            (10, "10"),
            (20, "0"),
            (0, "SEQEND"),
            (0, "LINE"),
            (10, "0"),
            (20, "0"),
            (11, "1"),
            (21, "1"),
        ]));
        assert_eq!(d.model.len(), 2, "the polyline and the line after it");
        match &d.model[0].kind {
            Kind::Polyline {
                pts,
                bulges,
                closed,
                ocs,
                ..
            } => {
                assert_eq!(
                    pts,
                    &vec![[0.0, 0.0, 2.0], [10.0, 0.0, 2.0]],
                    "at the elevation"
                );
                assert_eq!(bulges, &vec![1.0, 0.0]);
                assert!(*closed && *ocs);
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn an_insert_keeps_its_attributes_and_paper_space_is_kept_apart() {
        let d = read(&entities(&[
            (0, "INSERT"),
            (66, "1"),
            (2, "bolt"),
            (10, "5"),
            (20, "6"),
            (0, "ATTRIB"),
            (10, "5"),
            (20, "6"),
            (40, "2"),
            (1, "M3"),
            (0, "ATTRIB"),
            (70, "1"),
            (10, "5"),
            (20, "6"),
            (40, "2"),
            (1, "hidden"),
            (0, "SEQEND"),
            (0, "CIRCLE"),
            (67, "1"),
            (10, "0"),
            (20, "0"),
            (40, "3"),
        ]));
        assert_eq!(d.model.len(), 1);
        assert_eq!(d.paper.len(), 1);
        match &d.model[0].kind {
            Kind::Insert { block, attribs, .. } => {
                assert_eq!(block, "BOLT");
                assert_eq!(attribs.len(), 1, "the invisible attribute is dropped");
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn a_hatch_reads_polyline_and_edge_boundaries() {
        let d = read(&entities(&[
            (0, "HATCH"),
            (10, "0"),
            (20, "0"),
            (30, "0"),
            (2, "SOLID"),
            (70, "1"),
            (71, "0"),
            (91, "2"),
            // A polyline path with bulges.
            (92, "7"),
            (72, "1"),
            (73, "1"),
            (93, "2"),
            (10, "0"),
            (20, "0"),
            (42, "1"),
            (10, "10"),
            (20, "0"),
            (42, "1"),
            (97, "0"),
            // An edge path: a line and a clockwise arc.
            (92, "1"),
            (93, "2"),
            (72, "1"),
            (10, "0"),
            (20, "0"),
            (11, "4"),
            (21, "0"),
            (72, "2"),
            (10, "2"),
            (20, "0"),
            (40, "2"),
            (50, "0"),
            (51, "180"),
            (73, "0"),
            (97, "1"),
            (330, "1F"),
            (75, "1"),
            (76, "1"),
            (98, "1"),
            (10, "1"),
            (20, "1"),
        ]));
        match &d.model[0].kind {
            Kind::Hatch {
                solid,
                paths,
                style,
                ..
            } => {
                assert!(*solid);
                assert_eq!(*style, 1);
                assert_eq!(paths.len(), 2);
                assert_eq!(paths[0].0, 7);
                let paths: Vec<&Vec<Edge>> = paths.iter().map(|p| &p.1).collect();
                match &paths[0][0] {
                    Edge::Poly(pts, bulges) => {
                        assert_eq!(pts.len(), 2);
                        assert_eq!(bulges, &vec![1.0, 1.0]);
                    }
                    e => panic!("{e:?}"),
                }
                assert_eq!(paths[1].len(), 2);
                assert!(matches!(paths[1][1], Edge::Arc { ccw: false, .. }));
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn blocks_are_keyed_without_case_and_xrefs_are_empty() {
        let d = read(&dxf(&[
            (0, "SECTION"),
            (2, "BLOCKS"),
            (0, "BLOCK"),
            (2, "Bolt"),
            (70, "0"),
            (10, "1"),
            (20, "2"),
            (0, "CIRCLE"),
            (10, "0"),
            (20, "0"),
            (40, "1"),
            (0, "ENDBLK"),
            (0, "BLOCK"),
            (2, "Site"),
            (70, "4"),
            (0, "LINE"),
            (10, "0"),
            (20, "0"),
            (11, "1"),
            (21, "1"),
            (0, "ENDBLK"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ]));
        assert_eq!(d.blocks["BOLT"].base, [1.0, 2.0, 0.0]);
        assert_eq!(d.blocks["BOLT"].entities.len(), 1);
        assert!(
            d.blocks["SITE"].entities.is_empty(),
            "an external reference draws nothing"
        );
    }

    /// The same LINE as binary DXF, with two-byte group codes (R13 and later).
    #[test]
    fn binary_dxf_reads_like_ascii() {
        let mut b = BINARY_SENTINEL.to_vec();
        let code = |b: &mut Vec<u8>, c: i16| b.extend_from_slice(&c.to_le_bytes());
        let text = |b: &mut Vec<u8>, c: i16, s: &str| {
            code(b, c);
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        };
        let real = |b: &mut Vec<u8>, c: i16, v: f64| {
            code(b, c);
            b.extend_from_slice(&v.to_le_bytes());
        };
        text(&mut b, 0, "SECTION");
        text(&mut b, 2, "ENTITIES");
        text(&mut b, 0, "LINE");
        text(&mut b, 8, "0");
        code(&mut b, 62);
        b.extend_from_slice(&3i16.to_le_bytes());
        for (c, v) in [
            (10, 1.0),
            (20, 2.0),
            (30, 0.0),
            (11, 3.0),
            (21, 4.0),
            (31, 0.0),
        ] {
            real(&mut b, c, v);
        }
        text(&mut b, 0, "ENDSEC");
        text(&mut b, 0, "EOF");
        assert!(looks_like_dxf(&b));
        let d = read(&b);
        assert_eq!(d.model.len(), 1);
        assert_eq!(d.model[0].color, Color::Index(3));
        assert!(matches!(
            d.model[0].kind,
            Kind::Line([1.0, 2.0, 0.0], [3.0, 4.0, 0.0])
        ));
    }

    #[test]
    fn text_falls_back_to_windows_1252() {
        assert_eq!(Val::Text(b"25\xB0").text(), "25°");
        assert_eq!(Val::Text("25°".as_bytes()).text(), "25°");
        assert_eq!(Val::Text(b"\x80").text(), "€");
    }

    #[test]
    fn a_truncated_file_keeps_what_it_read() {
        let mut b = entities(&[(0, "LINE"), (10, "0"), (20, "0"), (11, "1"), (21, "1")]);
        b.truncate(b.len() - 20);
        b.extend_from_slice(b"not a code\n");
        assert_eq!(read(&b).model.len(), 1);
    }
}

#[cfg(test)]
mod linetype_tests {
    use super::tests::dxf;
    use super::*;

    #[test]
    fn line_types_and_the_scale_are_read() {
        let d = read(&dxf(&[
            (0, "SECTION"),
            (2, "HEADER"),
            (9, "$ACADVER"),
            (1, "AC1015"),
            (9, "$LTSCALE"),
            (40, "2.5"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "TABLES"),
            (0, "TABLE"),
            (2, "LTYPE"),
            (0, "LTYPE"),
            (2, "Center"),
            (73, "4"),
            (40, "2.0"),
            (49, "1.25"),
            (74, "0"),
            (49, "-0.25"),
            (74, "0"),
            (49, "0.25"),
            (74, "0"),
            (49, "-0.25"),
            (74, "0"),
            (0, "ENDTAB"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "ENTITIES"),
            (0, "LINE"),
            (6, "CENTER"),
            (48, "0.5"),
            (10, "0"),
            (20, "0"),
            (11, "1"),
            (21, "0"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ]));
        assert_eq!(d.ltscale, 2.5);
        assert_eq!(d.linetypes["CENTER"], vec![1.25, -0.25, 0.25, -0.25]);
        assert_eq!(d.model[0].linetype.as_deref(), Some("CENTER"));
        assert_eq!(d.model[0].ltscale, 0.5);
    }
}

#[cfg(test)]
mod more_tests {
    use super::tests::dxf;
    use super::*;

    fn entities(body: &[(i32, &str)]) -> Vec<u8> {
        let mut p = vec![(0, "SECTION"), (2, "ENTITIES")];
        p.extend_from_slice(body);
        p.extend_from_slice(&[(0, "ENDSEC"), (0, "EOF")]);
        dxf(&p)
    }

    #[test]
    fn a_pattern_hatch_reads_its_lines() {
        let d = read(&entities(&[
            (0, "HATCH"),
            (2, "ANSI31"),
            (70, "0"),
            (91, "1"),
            (92, "3"),
            (72, "0"),
            (73, "1"),
            (93, "3"),
            (10, "0"),
            (20, "0"),
            (10, "1"),
            (20, "0"),
            (10, "0"),
            (20, "1"),
            (97, "0"),
            (75, "0"),
            (76, "1"),
            (52, "0"),
            (41, "1"),
            (77, "0"),
            (78, "1"),
            (53, "45"),
            (43, "0"),
            (44, "0"),
            (45, "-2.2"),
            (46, "2.2"),
            (79, "2"),
            (49, "3"),
            (49, "-1"),
            (98, "1"),
            (10, "0.2"),
            (20, "0.2"),
        ]));
        match &d.model[0].kind {
            Kind::Hatch { solid, pattern, .. } => {
                assert!(!solid);
                assert_eq!(
                    pattern,
                    &vec![PatternLine {
                        angle: 45.0,
                        base: [0.0, 0.0],
                        offset: [-2.2, 2.2],
                        dashes: vec![3.0, -1.0],
                    }]
                );
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn points_tables_spline_leaders_and_loose_attribute_tags_read() {
        let d = read(&dxf(&[
            (0, "SECTION"),
            (2, "HEADER"),
            (9, "$PDMODE"),
            (70, "35"),
            (9, "$PDSIZE"),
            (40, "-5"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "BLOCKS"),
            (0, "BLOCK"),
            (2, "B"),
            (0, "ATTDEF"),
            (10, "0"),
            (20, "0"),
            (40, "1"),
            (2, "IN_BLOCK"),
            (0, "ENDBLK"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "ENTITIES"),
            (0, "POINT"),
            (10, "1"),
            (20, "2"),
            (0, "ACAD_TABLE"),
            (2, "*T1"),
            (10, "5"),
            (20, "6"),
            (0, "LEADER"),
            (72, "1"),
            (10, "0"),
            (20, "0"),
            (10, "1"),
            (20, "1"),
            (10, "2"),
            (20, "0"),
            (0, "ATTDEF"),
            (10, "0"),
            (20, "0"),
            (40, "1"),
            (1, "default"),
            (2, "PART_NO"),
            (0, "ENDSEC"),
            (0, "EOF"),
        ]));
        assert_eq!((d.pdmode, d.pdsize), (35, -5.0));
        assert!(
            d.blocks["B"].entities.is_empty(),
            "an ATTDEF in a block draws nothing"
        );
        assert!(matches!(d.model[0].kind, Kind::Point([1.0, 2.0, 0.0])));
        assert!(
            matches!(&d.model[1].kind, Kind::BlockRef { block, at } if block == "*T1" && at == &[5.0, 6.0, 0.0])
        );
        assert!(
            matches!(&d.model[2].kind, Kind::Spline(s) if s.fit.len() == 3 && s.ctrl.is_empty())
        );
        assert!(matches!(&d.model[3].kind, Kind::Text { text, .. } if text == "PART_NO"));
    }
}
