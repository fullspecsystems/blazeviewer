//! Compiles the Adobe Core 14 font metrics and the Adobe Glyph List into sorted static tables, so
//! nothing is parsed at run time. The source files in `data/` are shipped unmodified.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

const FONTS: [&str; 14] = [
    "Courier",
    "Courier-Bold",
    "Courier-BoldOblique",
    "Courier-Oblique",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-BoldOblique",
    "Helvetica-Oblique",
    "Symbol",
    "Times-Bold",
    "Times-BoldItalic",
    "Times-Italic",
    "Times-Roman",
    "ZapfDingbats",
];

fn main() {
    println!("cargo:rerun-if-changed=data");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("tables.rs");
    let mut code = String::new();

    code.push_str("pub(crate) static STANDARD_FONTS: [StandardFont; 14] = [\n");
    for name in FONTS {
        let text = fs::read_to_string(format!("data/afm/{name}.afm")).expect("afm");
        let (mut ascent, mut descent) = (0i32, 0i32);
        let mut glyphs: Vec<(String, i32, i32, [i32; 4])> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Ascender ") {
                ascent = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("Descender ") {
                descent = v.trim().parse().unwrap_or(0);
            } else if line.starts_with("C ") {
                let (mut c, mut w, mut n, mut b) = (-1, 0, String::new(), [0; 4]);
                for part in line.split(';') {
                    let mut it = part.split_whitespace();
                    match it.next() {
                        Some("C") => c = it.next().and_then(|v| v.parse().ok()).unwrap_or(-1),
                        Some("WX") => w = it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as i32,
                        Some("N") => n = it.next().unwrap_or("").to_owned(),
                        Some("B") => {
                            let v: Vec<i32> = it.filter_map(|x| x.parse::<f64>().ok().map(|f| f as i32)).collect();
                            if v.len() == 4 {
                                b = [v[0], v[1], v[2], v[3]];
                            }
                        }
                        _ => {}
                    }
                }
                glyphs.push((n, c, w, b));
            }
        }
        glyphs.sort_by(|a, b| a.0.cmp(&b.0));
        writeln!(code, "    StandardFont {{ name: {name:?}, ascent: {ascent}, descent: {descent}, glyphs: &[").unwrap();
        for (n, c, w, b) in glyphs {
            writeln!(code, "        AfmGlyph {{ name: {n:?}, code: {c}, width: {w}, bbox: {b:?} }},").unwrap();
        }
        code.push_str("    ] },\n");
    }
    code.push_str("];\n\n");

    let mut names: Vec<(String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for file in ["glyphlist.txt", "additional.txt", "zapfdingbats.txt"] {
        let text = fs::read_to_string(format!("data/glyphlist/{file}")).expect("glyph list");
        for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let Some((name, hex)) = line.split_once(';') else {
                continue;
            };
            let value: String = hex.split_whitespace().filter_map(|h| u32::from_str_radix(h, 16).ok()).filter_map(char::from_u32).collect();
            if !value.is_empty() && seen.insert(name.to_owned()) {
                names.push((name.to_owned(), value));
            }
        }
    }
    names.sort();
    code.push_str("pub(crate) static GLYPH_NAMES: &[(&str, &str)] = &[\n");
    for (n, v) in names {
        writeln!(code, "    ({n:?}, {v:?}),").unwrap();
    }
    code.push_str("];\n");

    fs::write(out, code).expect("write tables");
}
