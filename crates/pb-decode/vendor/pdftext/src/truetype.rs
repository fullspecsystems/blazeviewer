//! Just enough of an embedded TrueType program (`FontFile2`) to know how tall each glyph really is:
//! the glyph boxes in `glyf`, found through `loca`, and the `cmap` and `post` tables that lead a
//! character code to its glyph. Outlines are never interpreted; every glyph header carries its box.
//!
//! Heights matter because words are grouped into lines with a tolerance taken from the page's own
//! text height, and a box taken from the font's ascent instead of the glyph makes every word as tall
//! as an `Á`.

/// A parsed TrueType font: only the tables that lead to glyph boxes.
#[derive(Debug)]
pub(crate) struct TrueType {
    data: Vec<u8>,
    units_per_em: f64,
    long_offsets: bool,
    glyph_count: u16,
    loca: Option<(usize, usize)>,
    glyf: Option<(usize, usize)>,
    /// (platform, encoding, offset of the subtable in `data`).
    cmaps: Vec<(u16, u16, usize)>,
    post: Option<(usize, usize)>,
    /// `hmtx` offset and how many full metrics it holds (from `hhea`).
    hmtx: Option<(usize, u16)>,
    /// The `post` table's glyph names, read once (Blaze patch: they were read again, to the end of
    /// the font, for each of a font's 256 codes).
    names: std::sync::OnceLock<std::collections::HashMap<Box<[u8]>, u16>>,
}

/// Subtables of `cmap` kept: real fonts have a handful (Blaze patch).
const MAX_SUBTABLES: usize = 32;

impl TrueType {
    /// Reads the table directory. `None` for anything that is not a TrueType program with glyphs.
    pub fn parse(data: Vec<u8>) -> Option<Self> {
        let tag = data.get(0..4)?;
        if tag != [0, 1, 0, 0] && tag != b"true" {
            return None;
        }
        let tables = usize::from(u16_at(&data, 4)?);
        let table = |name: &[u8; 4]| -> Option<(usize, usize)> {
            (0..tables).find_map(|i| {
                let at = 12 + i * 16;
                (data.get(at..at + 4)? == name).then(|| Some((u32_at(&data, at + 8)? as usize, u32_at(&data, at + 12)? as usize)))?
            })
        };
        let head = table(b"head")?;
        let maxp = table(b"maxp");
        let loca = table(b"loca");
        let glyf = table(b"glyf");
        let cmap = table(b"cmap");
        let post = table(b"post");
        let hmtx = table(b"hmtx").zip(table(b"hhea")).and_then(|(m, h)| Some((m.0, u16_at(&data, h.0 + 34)?)));

        let units = u16_at(&data, head.0 + 18).filter(|u| *u > 0).unwrap_or(1000);
        let long_offsets = i16_at(&data, head.0 + 50).unwrap_or(0) != 0;
        let glyph_count = maxp.and_then(|m| u16_at(&data, m.0 + 4)).unwrap_or(0);

        let mut cmaps = Vec::new();
        if let Some((at, _)) = cmap {
            let count = usize::from(u16_at(&data, at + 2).unwrap_or(0)).min(MAX_SUBTABLES);
            for i in 0..count {
                let record = at + 4 + i * 8;
                if let (Some(platform), Some(encoding), Some(offset)) =
                    (u16_at(&data, record), u16_at(&data, record + 2), u32_at(&data, record + 4))
                {
                    cmaps.push((platform, encoding, at + offset as usize));
                }
            }
        }
        Some(Self {
            units_per_em: f64::from(units),
            long_offsets,
            glyph_count,
            loca,
            glyf,
            cmaps,
            post,
            hmtx,
            data,
            names: std::sync::OnceLock::new(),
        })
    }

    /// The glyph's box in text space per unit of font size (font units over units per em). An empty
    /// glyph (a space) is as wide as its advance and has no height, as PdfPig measures it. `None` when
    /// the glyph does not exist.
    pub fn glyph_box(&self, glyph: u16) -> Option<[f64; 4]> {
        if glyph >= self.glyph_count && self.glyph_count > 0 {
            return None;
        }
        let (loca, _) = self.loca?;
        let (glyf, glyf_length) = self.glyf?;
        let index = usize::from(glyph);
        let (start, end) = if self.long_offsets {
            (u32_at(&self.data, loca + index * 4)? as usize, u32_at(&self.data, loca + index * 4 + 4)? as usize)
        } else {
            (usize::from(u16_at(&self.data, loca + index * 2)?) * 2, usize::from(u16_at(&self.data, loca + index * 2 + 2)?) * 2)
        };
        if end <= start || start >= glyf_length {
            return Some([0.0, 0.0, self.advance(glyph).unwrap_or(0.0), 0.0]);
        }
        let at = glyf + start;
        let scale = 1.0 / self.units_per_em;
        Some([
            f64::from(i16_at(&self.data, at + 2)?) * scale,
            f64::from(i16_at(&self.data, at + 4)?) * scale,
            f64::from(i16_at(&self.data, at + 6)?) * scale,
            f64::from(i16_at(&self.data, at + 8)?) * scale,
        ])
    }

    /// The glyph's advance from `hmtx`, per unit of font size.
    fn advance(&self, glyph: u16) -> Option<f64> {
        let (at, full) = self.hmtx?;
        let index = usize::from(glyph.min(full.checked_sub(1)?));
        Some(f64::from(u16_at(&self.data, at + index * 4)?) / self.units_per_em)
    }

    /// The glyph a (platform, encoding) subtable gives this code; 0 (`.notdef`) is no glyph.
    pub fn lookup(&self, platform: u16, encoding: u16, code: u32) -> Option<u16> {
        self.cmaps
            .iter()
            .filter(|(p, e, _)| *p == platform && *e == encoding)
            .find_map(|(_, _, at)| subtable_lookup(&self.data, *at, code))
            .filter(|g| *g != 0)
    }

    /// The glyph any subtable gives this code, in the font's own order.
    pub fn lookup_any(&self, code: u32) -> Option<u16> {
        self.cmaps.iter().find_map(|(_, _, at)| subtable_lookup(&self.data, *at, code)).filter(|g| *g != 0)
    }

    /// The glyph the `post` table names this way.
    pub fn glyph_named(&self, name: &str) -> Option<u16> {
        let (at, _) = self.post?;
        if u32_at(&self.data, at)? != 0x0002_0000 {
            // Format 1 is the standard Macintosh order.
            return (u32_at(&self.data, at)? == 0x0001_0000)
                .then(|| MAC_GLYPHS.iter().position(|g| *g == name).map(|i| i as u16))
                .flatten();
        }
        self.names.get_or_init(|| self.post_names(at)).get(name.as_bytes()).copied()
    }

    /// Each glyph's `post` format 2 name, the first glyph winning a name used twice.
    fn post_names(&self, at: usize) -> std::collections::HashMap<Box<[u8]>, u16> {
        let mut names = std::collections::HashMap::new();
        let Some(count) = u16_at(&self.data, at + 32).map(usize::from) else { return names };
        let indices = at + 34;
        // The Pascal strings after the index array, for indices of 258 and up: no more than the
        // glyphs could name.
        let mut extra: Vec<&[u8]> = Vec::new();
        let mut p = indices + count * 2;
        while extra.len() < count
            && let Some(&length) = self.data.get(p)
        {
            let Some(s) = self.data.get(p + 1..p + 1 + usize::from(length)) else { break };
            extra.push(s);
            p += 1 + usize::from(length);
        }
        if !crate::guard::charge_items(count, 48) {
            return names;
        }
        for glyph in 0..count {
            let Some(index) = u16_at(&self.data, indices + glyph * 2).map(usize::from) else { break };
            let name: &[u8] = if index < 258 { MAC_GLYPHS[index].as_bytes() } else { extra.get(index - 258).copied().unwrap_or_default() };
            if !name.is_empty() {
                names.entry(name.into()).or_insert(glyph as u16);
            }
        }
        names
    }
}

fn subtable_lookup(data: &[u8], at: usize, code: u32) -> Option<u16> {
    match u16_at(data, at)? {
        0 => (code < 256).then(|| data.get(at + 6 + code as usize).map(|g| u16::from(*g)))?,
        4 => {
            let code = u16::try_from(code).ok()?;
            let segments = usize::from(u16_at(data, at + 6)? / 2);
            let ends = at + 14;
            let starts = ends + segments * 2 + 2;
            let deltas = starts + segments * 2;
            let ranges = deltas + segments * 2;
            // The first segment ending at or after the code. The ends are sorted, so search
            // (Blaze patch: a scan of up to 32,767 per lookup).
            let end_of = |i: usize| u16_at(data, ends + i * 2);
            end_of(segments.checked_sub(1)?)?;
            let (mut segment, mut hi) = (0, segments);
            while segment < hi {
                let mid = (segment + hi) / 2;
                if end_of(mid).is_some_and(|end| end < code) {
                    segment = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if segment >= segments {
                return None;
            }
            let start = u16_at(data, starts + segment * 2)?;
            if start > code {
                return None;
            }
            let delta = u16_at(data, deltas + segment * 2)?;
            let range_at = ranges + segment * 2;
            let range = u16_at(data, range_at)?;
            if range == 0 {
                return Some(code.wrapping_add(delta));
            }
            let glyph = u16_at(data, range_at + usize::from(range) + usize::from(code - start) * 2)?;
            (glyph != 0).then(|| glyph.wrapping_add(delta))
        }
        6 => {
            let first = u32::from(u16_at(data, at + 6)?);
            let count = u32::from(u16_at(data, at + 8)?);
            (code >= first && code < first + count).then(|| u16_at(data, at + 10 + (code - first) as usize * 2))?
        }
        12 => {
            // No more groups than the table holds: the declared count was trusted, and a lookup that
            // missed walked up to four billion of them (Blaze patch).
            let groups = (u32_at(data, at + 12)? as usize).min(data.len().saturating_sub(at + 16) / 12);
            if !crate::guard::charge(0, groups as u64 / 64 + 1) {
                return None;
            }
            (0..groups).find_map(|i| {
                let g = at + 16 + i * 12;
                let (start, end, glyph) = (u32_at(data, g)?, u32_at(data, g + 4)?, u32_at(data, g + 8)?);
                (start..=end).contains(&code).then(|| u16::try_from(glyph.checked_add(code - start)?).ok())?
            })
        }
        _ => None,
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    data.get(at..at + 2).map(|b| i16::from_be_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// The 258 standard Macintosh glyph names, in order (`post` formats 1 and 2).
const MAC_GLYPHS: [&str; 258] = [
    ".notdef",
    ".null",
    "nonmarkingreturn",
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "quotesingle",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "hyphen",
    "period",
    "slash",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "grave",
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
    "Adieresis",
    "Aring",
    "Ccedilla",
    "Eacute",
    "Ntilde",
    "Odieresis",
    "Udieresis",
    "aacute",
    "agrave",
    "acircumflex",
    "adieresis",
    "atilde",
    "aring",
    "ccedilla",
    "eacute",
    "egrave",
    "ecircumflex",
    "edieresis",
    "iacute",
    "igrave",
    "icircumflex",
    "idieresis",
    "ntilde",
    "oacute",
    "ograve",
    "ocircumflex",
    "odieresis",
    "otilde",
    "uacute",
    "ugrave",
    "ucircumflex",
    "udieresis",
    "dagger",
    "degree",
    "cent",
    "sterling",
    "section",
    "bullet",
    "paragraph",
    "germandbls",
    "registered",
    "copyright",
    "trademark",
    "acute",
    "dieresis",
    "notequal",
    "AE",
    "Oslash",
    "infinity",
    "plusminus",
    "lessequal",
    "greaterequal",
    "yen",
    "mu",
    "partialdiff",
    "summation",
    "product",
    "pi",
    "integral",
    "ordfeminine",
    "ordmasculine",
    "Omega",
    "ae",
    "oslash",
    "questiondown",
    "exclamdown",
    "logicalnot",
    "radical",
    "florin",
    "approxequal",
    "Delta",
    "guillemotleft",
    "guillemotright",
    "ellipsis",
    "nonbreakingspace",
    "Agrave",
    "Atilde",
    "Otilde",
    "OE",
    "oe",
    "endash",
    "emdash",
    "quotedblleft",
    "quotedblright",
    "quoteleft",
    "quoteright",
    "divide",
    "lozenge",
    "ydieresis",
    "Ydieresis",
    "fraction",
    "currency",
    "guilsinglleft",
    "guilsinglright",
    "fi",
    "fl",
    "daggerdbl",
    "periodcentered",
    "quotesinglbase",
    "quotedblbase",
    "perthousand",
    "Acircumflex",
    "Ecircumflex",
    "Aacute",
    "Edieresis",
    "Egrave",
    "Iacute",
    "Icircumflex",
    "Idieresis",
    "Igrave",
    "Oacute",
    "Ocircumflex",
    "apple",
    "Ograve",
    "Uacute",
    "Ucircumflex",
    "Ugrave",
    "dotlessi",
    "circumflex",
    "tilde",
    "macron",
    "breve",
    "dotaccent",
    "ring",
    "cedilla",
    "hungarumlaut",
    "ogonek",
    "caron",
    "Lslash",
    "lslash",
    "Scaron",
    "scaron",
    "Zcaron",
    "zcaron",
    "brokenbar",
    "Eth",
    "eth",
    "Yacute",
    "yacute",
    "Thorn",
    "thorn",
    "minus",
    "multiply",
    "onesuperior",
    "twosuperior",
    "threesuperior",
    "onehalf",
    "onequarter",
    "threequarters",
    "franc",
    "Gbreve",
    "gbreve",
    "Idotaccent",
    "Scedilla",
    "scedilla",
    "Cacute",
    "cacute",
    "Ccaron",
    "ccaron",
    "dcroat",
];
