//! CMaps (ISO 32000-1 §9.7.5, §9.10.3): how codes split into bytes, codes to CIDs, codes to Unicode.

use std::collections::HashMap;

use crate::guard;
use crate::lexer::{Lexer, Token};
use crate::object::Object;

/// The longest mapped text kept, in bytes of UTF-16: the most ISO 32000-1 §9.10.3 allows. A longer
/// one is hostile (Blaze patch).
const MAX_DESTINATION: usize = 512;

/// Codespace ranges kept (Blaze patch).
const MAX_CODESPACE: usize = 256;

#[derive(Debug, Clone)]
enum Destination {
    /// The first code's text; later codes in the range increment its last unit.
    Start(Vec<u16>),
    /// One text per code.
    List(Vec<String>),
    Cid(u32),
}

#[derive(Debug, Clone)]
struct Range {
    low: u32,
    high: u32,
    length: u8,
    destination: Destination,
}

/// A parsed CMap. Holds both CID and Unicode mappings; a given CMap uses one or the other.
#[derive(Debug, Clone, Default)]
pub(crate) struct CMap {
    /// (byte length, low bytes, high bytes) per codespace range.
    codespace: Vec<(u8, [u8; 4], [u8; 4])>,
    unicode: HashMap<(u8, u32), String>,
    /// The first text mapped to each code at any length, for writers that key a map with codes of
    /// the wrong length (Blaze patch: found by scanning `unicode` per glyph before).
    by_code: HashMap<u32, String>,
    cids: HashMap<(u8, u32), u32>,
    ranges: Vec<Range>,
    /// `ranges`' indices ordered by (length, low), and the highest `high` up to each, for finding a
    /// code's range without scanning them all (Blaze patch).
    order: Vec<usize>,
    reach: Vec<u32>,
    /// Identity-H and Identity-V: two-byte codes that are their own CID.
    pub identity: bool,
}

impl CMap {
    /// Identity-H or Identity-V. Vertical writing is placed as horizontal: advances stay correct for
    /// grouping, and the statements this is for are never written vertically.
    pub fn identity() -> Self {
        Self { codespace: vec![(2, [0, 0, 0, 0], [0xFF, 0xFF, 0, 0])], identity: true, ..Self::default() }
    }

    pub fn parse(data: &[u8]) -> Self {
        let mut cmap = Self::parse_unindexed(data);
        cmap.index();
        cmap
    }

    /// Orders the ranges for [`Self::find_range`] (Blaze patch).
    fn index(&mut self) {
        if !guard::charge_items(self.ranges.len(), 24) {
            self.ranges.clear();
        }
        let mut order: Vec<usize> = (0..self.ranges.len()).collect();
        order.sort_by_key(|&i| (self.ranges[i].length, self.ranges[i].low, i));
        let mut reach = Vec::with_capacity(order.len());
        let mut high = 0u32;
        let mut length = None;
        for &i in &order {
            let r = &self.ranges[i];
            if length != Some(r.length) {
                (length, high) = (Some(r.length), 0);
            }
            high = high.max(r.high);
            reach.push(high);
        }
        self.order = order;
        self.reach = reach;
    }

    /// The first range, in the order the CMap gave them, of `length` that holds `code` and
    /// `wanted` accepts: the scan [`Self::to_unicode`] and [`Self::to_cid`] did, found by search
    /// (Blaze patch).
    fn find_range(&self, code: u32, length: u8, wanted: impl Fn(&Range) -> bool) -> Option<&Range> {
        // The last range starting at or below `code`, then back while one could still reach it.
        let end = self.order.partition_point(|&i| (self.ranges[i].length, self.ranges[i].low) <= (length, code));
        let mut best: Option<usize> = None;
        let mut k = end;
        while k > 0 {
            k -= 1;
            let i = self.order[k];
            let r = &self.ranges[i];
            if r.length != length || self.reach[k] < code {
                break;
            }
            if !guard::charge(0, 1) {
                return None;
            }
            if code <= r.high && wanted(r) && best.is_none_or(|b| i < b) {
                best = Some(i);
            }
        }
        best.map(|i| &self.ranges[i])
    }

    fn parse_unindexed(data: &[u8]) -> Self {
        let mut cmap = Self::default();
        let mut l = Lexer::new(data);
        let mut operands: Vec<Object> = Vec::new();
        while let Some(token) = l.next_token() {
            match token {
                Token::Keyword(b"begincodespacerange") => {
                    operands.clear();
                    while let Some(t) = l.next_token() {
                        match t {
                            Token::Keyword(b"endcodespacerange") => break,
                            // Kept only as many as can be used (Blaze patch).
                            Token::Object(o) if operands.len() < 2 * MAX_CODESPACE => operands.push(o),
                            _ => {}
                        }
                    }
                    for pair in operands.chunks(2) {
                        // Real CMaps have a handful of these, and each code is matched against all
                        // of them (Blaze patch).
                        if cmap.codespace.len() >= MAX_CODESPACE {
                            break;
                        }
                        if let [Object::String(lo), Object::String(hi)] = pair
                            && !lo.is_empty()
                            && lo.len() <= 4
                            && lo.len() == hi.len()
                        {
                            let (mut a, mut b) = ([0u8; 4], [0u8; 4]);
                            a[..lo.len()].copy_from_slice(lo);
                            b[..hi.len()].copy_from_slice(hi);
                            cmap.codespace.push((lo.len() as u8, a, b));
                        }
                    }
                    operands.clear();
                }
                Token::Keyword(kind @ (b"beginbfchar" | b"begincidchar")) => {
                    let end: &[u8] = if kind == b"beginbfchar" { b"endbfchar" } else { b"endcidchar" };
                    let items = collect_until(&mut l, end);
                    for pair in items.chunks(2) {
                        let [Object::String(src), dst] = pair else { continue };
                        let key = (src.len() as u8, code_of(src));
                        if !guard::charge(64, 1) {
                            break;
                        }
                        match dst {
                            Object::String(s) if s.len() <= MAX_DESTINATION => {
                                cmap.map(key, utf16(s));
                            }
                            Object::Name(n) => {
                                if let Some(text) = crate::encoding::glyph_to_unicode(&n.as_str()) {
                                    cmap.map(key, text);
                                }
                            }
                            Object::Integer(cid) => {
                                cmap.cids.insert(key, *cid as u32);
                            }
                            _ => {}
                        }
                    }
                }
                Token::Keyword(kind @ (b"beginbfrange" | b"begincidrange")) => {
                    let end: &[u8] = if kind == b"beginbfrange" { b"endbfrange" } else { b"endcidrange" };
                    let items = collect_until(&mut l, end);
                    for triple in items.chunks(3) {
                        let [Object::String(lo), Object::String(hi), dst] = triple else { continue };
                        if !guard::charge(64, 1) {
                            break;
                        }
                        let destination = match dst {
                            Object::String(s) if s.len() <= MAX_DESTINATION => {
                                Destination::Start(s.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect())
                            }
                            Object::Array(a) => Destination::List(
                                a.iter()
                                    .map(|o| o.as_string().filter(|s| s.len() <= MAX_DESTINATION).map(utf16).unwrap_or_default())
                                    .collect(),
                            ),
                            Object::Integer(cid) => Destination::Cid(*cid as u32),
                            _ => continue,
                        };
                        cmap.ranges.push(Range { low: code_of(lo), high: code_of(hi), length: lo.len() as u8, destination });
                    }
                }
                Token::Keyword(b"usecmap") => {
                    if let Some(Object::Name(n)) = operands.last()
                        && n.as_bytes().starts_with(b"Identity")
                    {
                        cmap.identity = true;
                    }
                    operands.clear();
                }
                Token::Object(o) => {
                    operands.push(o);
                    if operands.len() > 16 {
                        operands.remove(0);
                    }
                }
                Token::Keyword(b"WMode") => {}
                _ => {}
            }
        }
        if cmap.identity && cmap.codespace.is_empty() {
            cmap.codespace.push((2, [0, 0, 0, 0], [0xFF, 0xFF, 0, 0]));
        }
        cmap
    }

    /// Splits the next code off the front of a string: (code, byte length).
    pub fn next_code(&self, bytes: &[u8], default_length: u8) -> (u32, u8) {
        for length in 1..=4u8 {
            let n = usize::from(length);
            if bytes.len() < n {
                break;
            }
            let matches =
                self.codespace.iter().any(|(len, lo, hi)| *len == length && (0..n).all(|i| bytes[i] >= lo[i] && bytes[i] <= hi[i]));
            if matches {
                return (code_of(&bytes[..n]), length);
            }
        }
        // No codespace says: use the length the mappings use, else the font's natural length.
        let length = self.ranges.first().map(|r| r.length).or_else(|| self.unicode.keys().next().map(|k| k.0)).unwrap_or(default_length);
        let n = usize::from(length.max(1)).min(bytes.len()).max(1);
        (code_of(&bytes[..n]), n as u8)
    }

    /// Maps `key` to `text`, remembering the first text for its code at any length (Blaze patch).
    /// Both copies are charged.
    fn map(&mut self, key: (u8, u32), text: String) {
        let text = crate::encoding::bounded(text);
        if !guard::charge(2 * (64 + text.len() as u64), 1) {
            return;
        }
        self.by_code.entry(key.1).or_insert_with(|| text.clone());
        self.unicode.insert(key, text);
    }

    pub fn to_unicode(&self, code: u32, length: u8) -> Option<String> {
        if let Some(s) = self.unicode.get(&(length, code)) {
            return Some(s.clone());
        }
        if let Some(range) = self.find_range(code, length, |_| true) {
            let offset = code - range.low;
            return match &range.destination {
                Destination::Start(units) => {
                    let mut units = units.clone();
                    if let Some(last) = units.last_mut() {
                        *last = last.wrapping_add(offset as u16);
                    }
                    Some(String::from_utf16_lossy(&units))
                }
                Destination::List(list) => list.get(offset as usize).cloned(),
                Destination::Cid(_) => None,
            };
        }
        // Some writers key a two-byte font's map with one-byte codes, or the other way round.
        self.by_code.get(&code).cloned()
    }

    pub fn to_cid(&self, code: u32, length: u8) -> u32 {
        if self.identity {
            return code;
        }
        if let Some(cid) = self.cids.get(&(length, code)) {
            return *cid;
        }
        match self.find_range(code, length, |r| matches!(r.destination, Destination::Cid(_))) {
            Some(Range { destination: Destination::Cid(start), low, .. }) => start.wrapping_add(code - low),
            _ => code,
        }
    }
}

fn collect_until(l: &mut Lexer, end: &[u8]) -> Vec<Object> {
    let mut items = Vec::new();
    loop {
        l.skip_whitespace();
        match l.peek_byte() {
            None => break,
            Some(b'e') if l.rest().starts_with(end) => {
                l.pos += end.len();
                break;
            }
            _ => {}
        }
        let before = l.pos;
        match l.parse_object() {
            Some(o) => items.push(o),
            None => {
                if guard::stopped() {
                    break;
                }
                if l.pos == before {
                    l.pos += 1;
                }
            }
        }
    }
    items
}

fn code_of(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0u32, |acc, b| acc << 8 | u32::from(*b))
}

fn utf16(bytes: &[u8]) -> String {
    if bytes.len() == 1 {
        return char::from(bytes[0]).to_string();
    }
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_unicode_map() {
        let cmap = CMap::parse(
            b"begincodespacerange <0000> <FFFF> endcodespacerange
              2 beginbfchar <0003> <0020> <0011> <00410042> endbfchar
              1 beginbfrange <0024> <0026> <0061> endbfrange
              1 beginbfrange <0030> <0031> [<0058> <0059>] endbfrange",
        );
        assert_eq!(cmap.next_code(&[0, 0x24, 1], 1), (0x24, 2));
        assert_eq!(cmap.to_unicode(0x0003, 2).as_deref(), Some(" "));
        assert_eq!(cmap.to_unicode(0x0011, 2).as_deref(), Some("AB"));
        assert_eq!(cmap.to_unicode(0x0026, 2).as_deref(), Some("c"));
        assert_eq!(cmap.to_unicode(0x0031, 2).as_deref(), Some("Y"));
    }
}
