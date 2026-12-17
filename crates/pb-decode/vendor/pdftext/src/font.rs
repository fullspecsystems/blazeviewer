//! Fonts (ISO 32000-1 §9.6–9.8): what each code in a string means as text, and how wide it is.
//! Widths, encodings, CMaps and the Core 14 metrics place every glyph; an embedded TrueType program
//! is read only for its glyph boxes, so each letter is as tall as it is drawn.

use std::collections::HashMap;

use crate::cmap::CMap;
use crate::document::Document;
use crate::encoding::{self, BaseEncoding, StandardFont};
use crate::guard;
use crate::object::{Dictionary, Object};
use crate::truetype::TrueType;

/// The longest font name kept (Blaze patch).
const MAX_FONT_NAME: usize = 256;

/// One code out of a shown string.
#[derive(Debug, Clone)]
pub(crate) struct Glyph {
    pub code: u32,
    /// How many bytes the code took: word spacing applies only to the single byte 32.
    pub length: u8,
    pub text: String,
    /// Horizontal advance in text space units per unit of font size.
    pub advance: f64,
    /// The glyph's box in the same units: left, bottom, right, top.
    pub bbox: [f64; 4],
}

#[derive(Debug)]
enum Kind {
    Simple {
        /// Text per code, from the encoding.
        text: Box<[Option<String>; 256]>,
        /// Width per code in glyph units (thousandths of an em, or Type 3 glyph space).
        widths: Box<[f64; 256]>,
        /// Glyph box per code where the Core 14 metrics give one.
        boxes: Box<[Option<[f64; 4]>; 256]>,
    },
    Composite {
        /// Boxed: with its indexes a `CMap` is larger than the simple font's tables (Blaze patch).
        cmap: Box<CMap>,
        widths: HashMap<u32, f64>,
        default_width: f64,
        /// An embedded TrueType program and its CID-to-glyph map (`None` is the identity).
        glyphs: Option<Box<(TrueType, Option<Vec<u16>>)>>,
    },
}

/// A loaded font.
#[derive(Debug)]
pub(crate) struct Font {
    /// Shared with every letter drawn in it (Blaze patch: a copy per letter made a long name a
    /// memory bomb).
    pub name: std::sync::Arc<str>,
    /// The standard font whose glyph heights stand in for this font's.
    shapes: &'static StandardFont,
    kind: Kind,
    to_unicode: Option<CMap>,
    /// Glyph space to text space: 0.001 except for Type 3 fonts.
    scale_x: f64,
    scale_y: f64,
    ascent: f64,
    descent: f64,
}

impl Font {
    pub fn load(doc: &Document, dict: &Dictionary) -> Self {
        let subtype = dict.name(b"Subtype").unwrap_or(b"Type1").to_vec();
        // A font name is a few dozen characters; a longer one is hostile, and each font keeps its
        // own (Blaze patch).
        let base = doc
            .dict_get(dict, b"BaseFont")
            .as_name()
            .map(|n| String::from_utf8_lossy(&n[..n.len().min(MAX_FONT_NAME)]).into_owned())
            .unwrap_or_default();
        let to_unicode = match doc.dict_get(dict, b"ToUnicode") {
            Object::Stream(s) => Some(CMap::parse(&doc.decode_stream(&s))),
            _ => None,
        };

        if subtype == b"Type0" {
            return Self::composite(doc, dict, base, to_unicode);
        }

        let descriptor = doc.dict_get(dict, b"FontDescriptor");
        let descriptor = descriptor.as_dict();
        let metric = |key: &[u8]| descriptor.and_then(|d| doc.dict_get(d, key).as_f64());
        let flags = metric(b"Flags").unwrap_or(0.0) as i64;
        let symbolic = flags & 4 != 0 && flags & 32 == 0;
        let embedded = descriptor.is_some_and(|d| d.contains(b"FontFile") || d.contains(b"FontFile2") || d.contains(b"FontFile3"));

        let (scale_x, scale_y) = if subtype == b"Type3" {
            let m: Vec<f64> =
                doc.dict_get(dict, b"FontMatrix").as_array().map(|a| a.iter().filter_map(Object::as_f64).collect()).unwrap_or_default();
            if m.len() == 6 { (m[0], m[3]) } else { (0.001, 0.001) }
        } else {
            (0.001, 0.001)
        };

        let standard: Option<&'static StandardFont> = encoding::standard_font(strip_subset(&base)).or_else(|| {
            // Not embedded and no widths: a viewer substitutes a standard font, so does this.
            (!embedded && !dict.contains(b"Widths")).then(|| encoding::substitute(&base))
        });

        // The encoding: a base, then the differences on top.
        let encoding_object = doc.dict_get(dict, b"Encoding");
        let (base_encoding, differences) = match &encoding_object {
            Object::Name(n) => (BaseEncoding::from_name(n.as_bytes()), None),
            Object::Dictionary(d) => {
                (d.name(b"BaseEncoding").and_then(BaseEncoding::from_name), d.get(b"Differences").map(|o| doc.resolve(o)))
            }
            _ => (None, None),
        };
        let builtin = standard.map(StandardFont::builtin);
        let default_base = if subtype == b"TrueType" { BaseEncoding::WinAnsi } else { BaseEncoding::Standard };

        let mut names: [Option<String>; 256] = std::array::from_fn(|_| None);
        let mut text: [Option<String>; 256] = std::array::from_fn(|_| None);
        for code in 0..256usize {
            let from_builtin = builtin.as_ref().and_then(|b| b[code]);
            if base_encoding.is_none() && (symbolic || standard.is_some_and(|s| matches!(s.name, "Symbol" | "ZapfDingbats"))) {
                if let Some(name) = from_builtin {
                    names[code] = Some(name.to_owned());
                    text[code] = encoding::glyph_to_unicode(name);
                } else {
                    text[code] = char::from_u32(code as u32).map(String::from);
                }
                continue;
            }
            let base = base_encoding.unwrap_or(default_base);
            text[code] = base.char(code as u8).map(String::from);
            names[code] = text[code].as_ref().and_then(|t| standard.and_then(|s| name_for(s, t)));
            if base_encoding.is_none()
                && let Some(name) = from_builtin
                && subtype != b"TrueType"
            {
                names[code] = Some(name.to_owned());
                text[code] = encoding::glyph_to_unicode(name).or(text[code].take());
            }
        }
        if let Some(Object::Array(items)) = differences {
            let mut code = 0usize;
            for item in items {
                match item {
                    Object::Integer(c) => code = c.clamp(0, 255) as usize,
                    Object::Name(n) => {
                        if code < 256 {
                            let name = n.as_str().into_owned();
                            text[code] = encoding::glyph_to_unicode(&name);
                            names[code] = Some(name);
                        }
                        code += 1;
                    }
                    _ => {}
                }
            }
        }

        // The names and text the encoding gave each code are kept with the font (Blaze patch).
        let kept: usize = names.iter().chain(text.iter()).flatten().map(String::len).sum();
        if !guard::charge(kept as u64, 1) {
            return Self::empty(base, to_unicode);
        }

        let program = descriptor.and_then(|d| embedded_truetype(doc, d));

        // Widths: the dictionary, else the Core 14 metrics by glyph name, else MissingWidth.
        let missing = metric(b"MissingWidth").unwrap_or(0.0);
        let mut widths = [missing; 256];
        let mut boxes: [Option<[f64; 4]>; 256] = [None; 256];
        if let Some(std) = standard {
            for code in 0..256 {
                let glyph = names[code].as_deref().and_then(|n| std.glyph(n)).or_else(|| {
                    // A substituted font keyed by text when the encoding names nothing it knows.
                    text[code].as_deref().and_then(|t| name_for(std, t)).and_then(|n| std.glyph(&n))
                });
                if let Some(g) = glyph {
                    widths[code] = f64::from(g.width);
                    let mut b = g.bbox.map(f64::from);
                    // A Core 14 glyph with no ink (a space) stands one em tall, as PdfPig measures it,
                    // so a run of spaces still has the height of the line it sits on.
                    if b[3] <= b[1] && !embedded && subtype != b"TrueType" {
                        b = [b[0], 0.0, b[2], 1000.0];
                    }
                    boxes[code] = Some(b);
                }
            }
        }
        if let Some(font) = &program {
            for code in 0..256usize {
                if let Some(b) = simple_glyph(font, code as u32, flags & 4 != 0, text[code].as_deref(), names[code].as_deref())
                    .and_then(|g| font.glyph_box(g))
                {
                    boxes[code] = Some(b.map(|v| v * 1000.0));
                }
            }
        }
        if subtype == b"Type3"
            && let Object::Dictionary(procs) = doc.dict_get(dict, b"CharProcs")
        {
            for code in 0..256usize {
                let Some(name) = names[code].as_deref() else { continue };
                if let Some(Object::Stream(s)) = procs.get(name.as_bytes()).map(|o| doc.resolve(o)) {
                    boxes[code] = type3_glyph_box(&doc.decode_stream(&s));
                }
            }
        }
        if let Object::Array(list) = doc.dict_get(dict, b"Widths") {
            let first = doc.dict_get(dict, b"FirstChar").as_i64().unwrap_or(0).max(0) as usize;
            for (i, w) in list.iter().enumerate() {
                if let (Some(slot), Some(w)) = (widths.get_mut(first + i), doc.resolve(w).as_f64()) {
                    *slot = w;
                }
            }
        }

        let (ascent, descent) = if subtype == b"Type3" {
            // A Type 3 font's metrics are in its own glyph space, scaled by its FontMatrix like its widths.
            match bbox_of(doc, dict) {
                Some(b) if b[3] > b[1] => (b[3], b[1]),
                _ => (0.75 / scale_y.abs().max(1e-9), -0.25 / scale_y.abs().max(1e-9)),
            }
        } else {
            vertical_metrics(metric(b"Ascent"), metric(b"Descent"), standard, descriptor.and_then(|d| bbox_of(doc, d)))
        };

        Self {
            shapes: encoding::substitute(&base),
            name: base.into(),
            kind: Kind::Simple { text: Box::new(text), widths: Box::new(widths), boxes: Box::new(boxes) },
            to_unicode,
            scale_x,
            scale_y,
            ascent,
            descent,
        }
    }

    /// A font that maps nothing: what a load the meter refused leaves.
    fn empty(base: String, to_unicode: Option<CMap>) -> Self {
        Self {
            shapes: encoding::substitute(&base),
            name: base.into(),
            kind: Kind::Simple {
                text: Box::new(std::array::from_fn(|_| None)),
                widths: Box::new([0.0; 256]),
                boxes: Box::new([None; 256]),
            },
            to_unicode,
            scale_x: 0.001,
            scale_y: 0.001,
            ascent: 750.0,
            descent: -250.0,
        }
    }

    fn composite(doc: &Document, dict: &Dictionary, base: String, to_unicode: Option<CMap>) -> Self {
        let cmap = match doc.dict_get(dict, b"Encoding") {
            Object::Name(_) => CMap::identity(),
            Object::Stream(s) => CMap::parse(&doc.decode_stream(&s)),
            _ => CMap::identity(),
        };
        let descendant = doc.dict_get(dict, b"DescendantFonts");
        let cid_font =
            descendant.as_array().and_then(|a| a.first()).map(|o| doc.resolve(o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        let default_width = doc.dict_get(&cid_font, b"DW").as_f64().unwrap_or(1000.0);
        let mut widths = HashMap::new();
        if let Object::Array(items) = doc.dict_get(&cid_font, b"W") {
            // Resolved one at a time as read, not all kept at once (Blaze patch: a /W of references
            // to one large array held a copy per reference).
            let item = |i: usize| items.get(i).map(|o| doc.resolve(o));
            let mut i = 0;
            while i < items.len() {
                if guard::stopped() {
                    break;
                }
                let Some(first) = item(i).and_then(|o| o.as_i64()) else {
                    i += 1;
                    continue;
                };
                match item(i + 1).as_ref() {
                    Some(Object::Array(list)) => {
                        // Each width is a map entry (Blaze patch: charged, as ranges add up).
                        if !guard::charge_items(list.len(), 32) {
                            break;
                        }
                        for (k, w) in list.iter().enumerate() {
                            if let Some(w) = doc.resolve(w).as_f64() {
                                widths.insert((first as u32).wrapping_add(k as u32), w);
                            }
                        }
                        i += 2;
                    }
                    Some(last) if last.as_i64().is_some() => {
                        let last = last.as_i64().unwrap_or(first);
                        let w = item(i + 2).and_then(|o| o.as_f64()).unwrap_or(default_width);
                        if (0..=65_536).contains(&last.saturating_sub(first)) {
                            if !guard::charge_items((last - first + 1) as usize, 32) {
                                break;
                            }
                            for cid in first..=last {
                                widths.insert(cid as u32, w);
                            }
                        }
                        i += 3;
                    }
                    _ => i += 1,
                }
            }
        }
        let descriptor = doc.dict_get(&cid_font, b"FontDescriptor");
        let descriptor = descriptor.as_dict();
        let metric = |key: &[u8]| descriptor.and_then(|d| doc.dict_get(d, key).as_f64());
        let (ascent, descent) = vertical_metrics(metric(b"Ascent"), metric(b"Descent"), None, descriptor.and_then(|d| bbox_of(doc, d)));
        let glyphs = descriptor.and_then(|d| embedded_truetype(doc, d)).map(|font| {
            let map = match doc.dict_get(&cid_font, b"CIDToGIDMap") {
                Object::Stream(s) => {
                    let data = doc.decode_stream(&s);
                    // Its glyph ids are a second copy (Blaze patch).
                    guard::charge(data.len() as u64, 1).then(|| data.as_chunks::<2>().0.iter().map(|b| u16::from_be_bytes(*b)).collect())
                }
                _ => None,
            };
            Box::new((font, map))
        });
        Self {
            shapes: encoding::substitute(&base),
            name: base.into(),
            kind: Kind::Composite { cmap: Box::new(cmap), widths, default_width, glyphs },
            to_unicode,
            scale_x: 0.001,
            scale_y: 0.001,
            ascent,
            descent,
        }
    }

    /// Splits a shown string into glyphs.
    pub fn decode(&self, bytes: &[u8], out: &mut Vec<Glyph>) {
        let mut i = 0;
        while i < bytes.len() {
            let (code, length) = match &self.kind {
                // A simple font is one byte per code whatever its ToUnicode says.
                Kind::Simple { .. } => (u32::from(bytes[i]), 1u8),
                Kind::Composite { cmap, .. } => cmap.next_code(&bytes[i..], 2),
            };
            i += usize::from(length);

            let (width, text, bbox) = match &self.kind {
                Kind::Simple { text, widths, boxes } => {
                    let c = code as usize & 0xFF;
                    (widths[c], text[c].clone(), boxes[c])
                }
                Kind::Composite { cmap, widths, default_width, glyphs } => {
                    let cid = cmap.to_cid(code, length);
                    let bbox = glyphs.as_deref().and_then(|(font, map)| {
                        let glyph = match map {
                            Some(map) => *map.get(cid as usize)?,
                            None => u16::try_from(cid).ok()?,
                        };
                        font.glyph_box(glyph).map(|b| b.map(|v| v * 1000.0))
                    });
                    (widths.get(&cid).copied().unwrap_or(*default_width), None, bbox)
                }
            };
            let mut text = self
                .to_unicode
                .as_ref()
                .and_then(|m| m.to_unicode(code, length))
                .or(text)
                .unwrap_or_else(|| char::from_u32(code).filter(|c| !c.is_control()).map(String::from).unwrap_or_default());
            // Every source of a glyph's text is bounded already; this keeps the rule in one place.
            text = encoding::bounded(text);
            // Each glyph is charged as it is made (Blaze patch).
            if !guard::charge(64 + text.len() as u64, 1) {
                return;
            }

            let advance = width * self.scale_x;
            let is_type3 = (self.scale_y - 0.001).abs() > 1e-12;
            let bbox = match bbox {
                Some(b) => [b[0] * self.scale_x, b[1] * self.scale_y, b[2] * self.scale_x, b[3] * self.scale_y],
                None => match text.chars().next().filter(|_| !is_type3).and_then(|c| encoding::vertical_extent(self.shapes, c)) {
                    // Heights from the standard font's matching glyph, widths from this font.
                    Some((low, high)) => [0.0, f64::from(low) * 0.001, advance, f64::from(high) * 0.001],
                    None => [0.0, self.descent * self.scale_y, advance, self.ascent * self.scale_y],
                },
            };
            out.push(Glyph { code, length, text, advance, bbox });
        }
    }
}

fn strip_subset(name: &str) -> &str {
    match name.split_once('+') {
        Some((prefix, rest)) if prefix.len() == 6 && prefix.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

/// The standard font's glyph name whose text is this, for keying widths by encoding.
fn name_for(font: &StandardFont, text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    // ASCII letters and digits are their own names, which covers nearly every statement.
    if c.is_ascii_alphabetic() {
        return Some(c.to_string());
    }
    font.glyphs.iter().find(|g| encoding::glyph_to_unicode(g.name).as_deref() == Some(text)).map(|g| g.name.to_owned())
}

/// A Type 3 glyph's box from the `d1` that opens its procedure (`wx wy llx lly urx ury d1`), in
/// glyph space. A `d0` glyph declares no box.
fn type3_glyph_box(procedure: &[u8]) -> Option<[f64; 4]> {
    let head = &procedure[..procedure.len().min(256)];
    let tokens: Vec<&[u8]> = head.split(|b| b.is_ascii_whitespace()).filter(|t| !t.is_empty()).collect();
    let at = tokens.iter().position(|t| *t == b"d1" || *t == b"d0")?;
    if tokens[at] != b"d1" || at < 6 {
        return None;
    }
    let n: Vec<f64> = tokens[at - 4..at].iter().filter_map(|t| std::str::from_utf8(t).ok()?.parse().ok()).collect();
    (n.len() == 4).then(|| [n[0].min(n[2]), n[1].min(n[3]), n[0].max(n[2]), n[1].max(n[3])])
}

/// The descriptor's embedded TrueType program, when it has one that parses.
fn embedded_truetype(doc: &Document, descriptor: &Dictionary) -> Option<TrueType> {
    match doc.dict_get(descriptor, b"FontFile2") {
        Object::Stream(s) => TrueType::parse(doc.decode_stream(&s)),
        _ => None,
    }
}

/// The glyph a simple TrueType font draws for a code (ISO 32000-1 §9.6.6.4): a symbolic font through
/// its (3,0) table, where codes may sit at 0xF000 and up, or its (1,0) table; a non-symbolic one by
/// the code's Unicode value through (3,1), else by code through (1,0); then by glyph name in `post`.
fn simple_glyph(font: &TrueType, code: u32, symbolic: bool, text: Option<&str>, name: Option<&str>) -> Option<u16> {
    let by_code = || {
        [code, 0xF000 + code, 0xF100 + code, 0xF200 + code]
            .into_iter()
            .find_map(|c| font.lookup(3, 0, c))
            .or_else(|| font.lookup(1, 0, code))
    };
    let unicode = text.and_then(|t| {
        let mut chars = t.chars();
        let c = chars.next()?;
        chars.next().is_none().then_some(u32::from(c))
    });
    let found = if symbolic {
        by_code().or_else(|| unicode.and_then(|u| font.lookup(3, 1, u)))
    } else {
        unicode.and_then(|u| font.lookup(3, 1, u)).or_else(|| font.lookup(1, 0, code)).or_else(by_code)
    };
    found.or_else(|| name.and_then(|n| font.glyph_named(n))).or_else(|| font.lookup_any(code))
}

fn bbox_of(doc: &Document, descriptor: &Dictionary) -> Option<[f64; 4]> {
    let b: Vec<f64> = doc.dict_get(descriptor, b"FontBBox").as_array()?.iter().filter_map(|o| doc.resolve(o).as_f64()).collect();
    (b.len() == 4).then(|| [b[0], b[1], b[2], b[3]])
}

fn vertical_metrics(ascent: Option<f64>, descent: Option<f64>, standard: Option<&StandardFont>, bbox: Option<[f64; 4]>) -> (f64, f64) {
    let ascent =
        ascent.filter(|a| *a > 0.0).or(standard.map(|s| f64::from(s.ascent)).filter(|a| *a > 0.0)).or(bbox.map(|b| b[3])).unwrap_or(750.0);
    let descent = descent.filter(|d| *d < 0.0).or(standard.map(|s| f64::from(s.descent))).or(bbox.map(|b| b[1])).unwrap_or(-250.0);
    (ascent, descent)
}

#[cfg(test)]
mod tests {
    use super::type3_glyph_box;

    #[test]
    fn type3_box_comes_from_d1() {
        assert_eq!(type3_glyph_box(b"16 0 3 0 13 19 d1 q 10 0 0 19 3 0 cm BI"), Some([3.0, 0.0, 13.0, 19.0]));
        assert_eq!(type3_glyph_box(b"16 0 d0 0 0 m 5 5 l S"), None);
        assert_eq!(type3_glyph_box(b"q Q"), None);
    }
}
