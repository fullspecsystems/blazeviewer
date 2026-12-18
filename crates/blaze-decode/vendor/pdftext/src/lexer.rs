//! Tokens and objects out of PDF bytes (ISO 32000-1 §7.2–7.3). Lenient: real files break the rules,
//! and a reader that refuses them reads nothing.

use crate::object::{Dictionary, Name, Object, ObjectId, Stream};

/// Nesting deeper than this is a hostile or broken file, not a statement.
const MAX_DEPTH: usize = 64;

/// What one parsed object costs the meter beyond its payload: about the size of an `Object` and a
/// slot for it (Blaze patch).
pub(crate) const ELEMENT: u64 = 64;

/// Keys a dictionary keeps: every lookup scans them all (Blaze patch).
const MAX_DICT_ENTRIES: usize = 65_536;

/// Makes room for at least one more byte in a token being built, charging the meter for the
/// growth before it is allocated (Blaze patch: strings and names were charged only once built).
fn room(out: &mut Vec<u8>) -> bool {
    if out.len() < out.capacity() {
        return true;
    }
    let grow = out.capacity().max(64);
    if !crate::guard::charge(grow as u64, 0) {
        return false;
    }
    out.reserve(grow);
    true
}

pub(crate) fn is_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}

pub(crate) fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

pub(crate) fn is_regular(b: u8) -> bool {
    !is_whitespace(b) && !is_delimiter(b)
}

/// A cursor over PDF bytes.
pub(crate) struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

/// A token from a content stream or object body.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token<'a> {
    Object(Object),
    /// A bare keyword: an operator, `obj`, `R`, `stream`, `true`…
    Keyword(&'a [u8]),
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    /// The input from the cursor on, empty past the end. Some tokens move the cursor two or three
    /// bytes at once, so it can step past the last byte (a fuzzed file reached `len + 1`); every
    /// read of the remainder goes through here. (Blaze patch.)
    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or(&[])
    }

    pub fn peek_byte(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    pub fn skip_whitespace(&mut self) {
        while let Some(b) = self.peek_byte() {
            if is_whitespace(b) {
                self.pos += 1;
            } else if b == b'%' {
                while let Some(c) = self.peek_byte() {
                    if c == b'\r' || c == b'\n' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// The next token, or `None` at the end. Also `None` once this thread's meter refuses (Blaze
    /// patch): every loop over tokens ends there.
    pub fn next_token(&mut self) -> Option<Token<'a>> {
        self.pos = self.pos.min(self.data.len()); // see `rest` (Blaze patch)
        // Stray delimiters are skipped here, in a loop: skipping them by recursion overflowed the
        // stack on a long run of `)` (Blaze patch).
        let b = loop {
            self.skip_whitespace();
            let b = self.peek_byte()?;
            if !matches!(b, b')' | b'>' | b'{' | b'}') || (b == b'>' && self.data.get(self.pos + 1) == Some(&b'>')) {
                break b;
            }
            self.pos += 1;
        };
        let start = self.pos;
        if crate::guard::stopped() {
            return None;
        }
        let token = self.token(b);
        // A token costs a step; strings and names charged their bytes as they grew (Blaze patch).
        if !crate::guard::charge(0, 1) {
            self.pos = start;
            return None;
        }
        Some(token)
    }

    fn token(&mut self, b: u8) -> Token<'a> {
        match b {
            b'[' => {
                self.pos += 1;
                Token::ArrayStart
            }
            b']' => {
                self.pos += 1;
                Token::ArrayEnd
            }
            b'<' if self.data.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Token::DictStart
            }
            b'>' if self.data.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Token::DictEnd
            }
            b'<' => Token::Object(Object::String(self.hex_string())),
            b'(' => Token::Object(Object::String(self.literal_string())),
            b'/' => Token::Object(Object::Name(self.name())),
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number(),
            _ => {
                let start = self.pos;
                while self.peek_byte().is_some_and(is_regular) {
                    self.pos += 1;
                }
                let word = &self.data[start..self.pos];
                match word {
                    b"true" => Token::Object(Object::Boolean(true)),
                    b"false" => Token::Object(Object::Boolean(false)),
                    b"null" => Token::Object(Object::Null),
                    _ => Token::Keyword(word),
                }
            }
        }
    }

    fn number(&mut self) -> Token<'a> {
        let start = self.pos;
        let mut seen_dot = false;
        if matches!(self.peek_byte(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        // Some writers emit "--5" or "-.5"; take what parses.
        while matches!(self.peek_byte(), Some(b'-')) {
            self.pos += 1;
        }
        while let Some(b) = self.peek_byte() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = std::str::from_utf8(&self.data[start..self.pos]).unwrap_or("0");
        let negative = text.starts_with('-');
        let digits = text.trim_start_matches(['+', '-']);
        if digits.is_empty() || digits == "." {
            return Token::Object(Object::Integer(0));
        }
        if seen_dot {
            let value: f64 = digits.parse().unwrap_or(0.0);
            Token::Object(Object::Real(if negative { -value } else { value }))
        } else {
            match digits.parse::<i64>() {
                Ok(v) => Token::Object(Object::Integer(if negative { -v } else { v })),
                Err(_) => {
                    let value: f64 = digits.parse().unwrap_or(0.0);
                    Token::Object(Object::Real(if negative { -value } else { value }))
                }
            }
        }
    }

    fn name(&mut self) -> Name {
        self.pos += 1;
        let mut out = Vec::new();
        while let Some(b) = self.peek_byte() {
            if !is_regular(b) || !room(&mut out) {
                break;
            }
            if b == b'#'
                && let (Some(h), Some(l)) = (self.data.get(self.pos + 1), self.data.get(self.pos + 2))
                && let (Some(h), Some(l)) = (hex_value(*h), hex_value(*l))
            {
                out.push(h << 4 | l);
                self.pos += 3;
                continue;
            }
            out.push(b);
            self.pos += 1;
        }
        Name(out.into_boxed_slice())
    }

    fn hex_string(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        while let Some(b) = self.peek_byte() {
            if !room(&mut out) {
                break;
            }
            self.pos += 1;
            if b == b'>' {
                break;
            }
            let Some(v) = hex_value(b) else { continue };
            match high.take() {
                Some(h) => out.push(h << 4 | v),
                None => high = Some(v),
            }
        }
        if let Some(h) = high {
            out.push(h << 4);
        }
        out
    }

    fn literal_string(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(b) = self.peek_byte() {
            if !room(&mut out) {
                break;
            }
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => {
                    let Some(e) = self.peek_byte() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'\r' => {
                            if self.peek_byte() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut value = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek_byte() {
                                    Some(d @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(value as u8);
                        }
                        other => out.push(other),
                    }
                }
                b'\r' => {
                    // An end of line inside a string is a single newline.
                    if self.peek_byte() == Some(b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(b),
            }
        }
        out
    }

    /// One complete object: arrays and dictionaries recursively, `n g R` folded into a reference.
    /// Streams are not handled here; the caller that knows the file does that.
    pub fn parse_object(&mut self) -> Option<Object> {
        let object = self.parse_object_depth(0)?;
        // Callers keep what they parse, in lists of their own (Blaze patch).
        crate::guard::charge(ELEMENT, 0).then_some(object)
    }

    fn parse_object_depth(&mut self, depth: usize) -> Option<Object> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.next_token()? {
            Token::Object(Object::Integer(n)) => {
                // Possibly the start of "n g R".
                let save = self.pos;
                if let Some(Token::Object(Object::Integer(g))) = self.next_token() {
                    let save2 = self.pos;
                    if let Some(Token::Keyword(b"R")) = self.next_token()
                        && n >= 0
                        && (0..=65535).contains(&g)
                    {
                        return Some(Object::Reference(ObjectId::new(n as u32, g as u16)));
                    }
                    let _ = save2;
                }
                self.pos = save;
                Some(Object::Integer(n))
            }
            Token::Object(o) => Some(o),
            Token::ArrayStart => {
                let mut items = Vec::new();
                loop {
                    self.skip_whitespace();
                    match self.peek_byte() {
                        None => break,
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => {}
                    }
                    if crate::guard::stopped() {
                        break;
                    }
                    let before = self.pos;
                    match self.parse_object_depth(depth + 1) {
                        Some(o) => {
                            if !crate::guard::charge(ELEMENT, 0) {
                                break;
                            }
                            items.push(o);
                        }
                        None => {
                            if self.pos == before {
                                // Skipping byte by byte (at the nesting limit) still polls the
                                // meter (Blaze patch).
                                if !crate::guard::charge(0, 1) {
                                    break;
                                }
                                self.pos += 1;
                            }
                        }
                    }
                }
                Some(Object::Array(items))
            }
            Token::DictStart => Some(Object::Dictionary(self.dictionary_body(depth))),
            Token::Keyword(_) | Token::ArrayEnd | Token::DictEnd => None,
        }
    }

    fn dictionary_body(&mut self, depth: usize) -> Dictionary {
        let mut dict = Dictionary::default();
        loop {
            self.skip_whitespace();
            match self.peek_byte() {
                None => break,
                Some(b'>') => {
                    self.pos += if self.data.get(self.pos + 1) == Some(&b'>') { 2 } else { 1 };
                    break;
                }
                Some(b'/') => {}
                Some(_) => {
                    // A value with no key, or junk: skip a token and carry on.
                    let before = self.pos;
                    if self.next_token().is_none() {
                        if crate::guard::stopped() {
                            break;
                        }
                        self.pos += 1;
                    } else if self.pos == before {
                        self.pos += 1;
                    }
                    continue;
                }
            }
            let Some(Token::Object(Object::Name(key))) = self.next_token() else {
                if crate::guard::stopped() {
                    break;
                }
                continue;
            };
            self.skip_whitespace();
            if self.peek_byte() == Some(b'>') {
                dict.0.push((key, Object::Null));
                continue;
            }
            let value = self.parse_object_depth(depth + 1).unwrap_or(Object::Null);
            if dict.0.len() >= MAX_DICT_ENTRIES {
                // Past any real dictionary: refused, rather than a key silently dropped.
                crate::guard::charge(u64::MAX, 0);
                break;
            }
            if !crate::guard::charge(ELEMENT, 0) {
                break;
            }
            dict.0.push((key, value));
        }
        dict
    }
}

pub(crate) fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Reads `n g obj <object> [stream…endstream] endobj` at `pos`. `length` resolves an indirect
/// `/Length`; when it is missing or wrong the stream ends at the first `endstream`.
pub(crate) fn parse_indirect(data: &[u8], pos: usize, length: &dyn Fn(&Object) -> Option<i64>) -> Option<(ObjectId, Object)> {
    let mut lexer = Lexer::at(data, pos);
    let Some(Token::Object(Object::Integer(n))) = lexer.next_token() else { return None };
    let Some(Token::Object(Object::Integer(g))) = lexer.next_token() else { return None };
    let Some(Token::Keyword(b"obj")) = lexer.next_token() else { return None };
    let id = ObjectId::new(u32::try_from(n).ok()?, u16::try_from(g).ok()?);
    let object = lexer.parse_object().unwrap_or(Object::Null);

    lexer.skip_whitespace();
    let is_stream = lexer.rest().starts_with(b"stream");
    let Object::Dictionary(dict) = object else {
        return Some((id, object));
    };
    if !is_stream {
        return Some((id, Object::Dictionary(dict)));
    }

    let mut start = lexer.pos + b"stream".len();
    if data.get(start) == Some(&b'\r') {
        start += 1;
    }
    if data.get(start) == Some(&b'\n') {
        start += 1;
    }

    let start = start.min(data.len());
    let declared = dict.get(b"Length").and_then(length).filter(|l| *l >= 0).map(|l| l as usize);
    let (from, to) = match declared {
        Some(len) if len <= data.len() - start && ends_cleanly(data, start + len) => (start, start + len),
        _ => {
            let end = find(data, start, b"endstream").unwrap_or(data.len());
            // The search is a step per 16 bytes scanned: a damaged file of many streams with no
            // end each scanned to its end, quadratic and uncharged (Blaze patch).
            if !crate::guard::charge(0, ((end - start) / 16) as u64 + 1) {
                return None;
            }
            let mut end_trim = end;
            if end_trim > start && data[end_trim - 1] == b'\n' {
                end_trim -= 1;
            }
            if end_trim > start && data[end_trim - 1] == b'\r' {
                end_trim -= 1;
            }
            (start, end_trim)
        }
    };
    // The stream's data is copied: charge it first (Blaze patch).
    if !crate::guard::charge((to - from) as u64, 1) {
        return None;
    }
    let raw = data[from..to].to_vec();
    Some((id, Object::Stream(Stream { dict, raw })))
}

/// After a declared length the next thing should be `endstream`, maybe after an end of line.
fn ends_cleanly(data: &[u8], at: usize) -> bool {
    let mut p = at;
    while p < data.len() && is_whitespace(data[p]) && p < at + 4 {
        p += 1;
    }
    data[p..].starts_with(b"endstream") || data[p..].starts_with(b"endobj")
}

pub(crate) fn find(data: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from >= data.len() {
        return None;
    }
    data[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

pub(crate) fn rfind(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects() {
        let mut l = Lexer::new(b"<< /Type /Page /Kids [1 0 R 2 0 R] /N -3.5 /S (a\\(b\\)\\101) /H <41 42 4> >>");
        let Object::Dictionary(d) = l.parse_object().unwrap() else { panic!() };
        assert_eq!(d.name(b"Type"), Some(&b"Page"[..]));
        assert_eq!(d.get(b"Kids").unwrap().as_array().unwrap()[1], Object::Reference(ObjectId::new(2, 0)));
        assert_eq!(d.get(b"N").unwrap().as_f64(), Some(-3.5));
        assert_eq!(d.get(b"S").unwrap().as_string(), Some(&b"a(b)A"[..]));
        assert_eq!(d.get(b"H").unwrap().as_string(), Some(&b"AB@"[..]));
    }

    #[test]
    fn names_escape() {
        let mut l = Lexer::new(b"/A#20B");
        assert_eq!(l.parse_object().unwrap().as_name(), Some(&b"A B"[..]));
    }

    #[test]
    fn indirect_stream() {
        let data = b"7 0 obj\n<< /Length 5 >>\nstream\nhello\nendstream\nendobj";
        let (id, obj) = parse_indirect(data, 0, &|o| o.as_i64()).unwrap();
        assert_eq!(id, ObjectId::new(7, 0));
        assert_eq!(obj.as_stream().unwrap().raw, b"hello");
    }
}
