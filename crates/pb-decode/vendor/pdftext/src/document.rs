//! Opening a file: the cross-reference (tables, streams, hybrids, update chains), object streams,
//! decryption, and rebuilding the whole index by scanning when the file lies about where things are.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::crypt::Decryptor;
use crate::error::{Error, Result};
use crate::filters;
use crate::lexer::{self, Lexer, Token};
use crate::object::{Dictionary, Object, ObjectId};
use crate::page::Page;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Free,
    InFile(usize),
    InStream { stream: u32, index: usize },
}

/// The file's bytes: a slice the document owns, or a buffer shared with the caller and never
/// copied (Blaze patch: its PDFs are already in RAM as `Arc<Vec<u8>>`, and copying a 181 MB file
/// into an `Arc<[u8]>` doubled it).
#[derive(Clone)]
enum Bytes {
    Owned(Arc<[u8]>),
    Shared(Arc<Vec<u8>>),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Owned(b) => b,
            Bytes::Shared(b) => b,
        }
    }
}

/// An open PDF. Cheap to share across threads: pages can be read in parallel.
pub struct Document {
    data: Bytes,
    entries: HashMap<u32, Entry>,
    trailer: Dictionary,
    decryptor: Option<Decryptor>,
    encrypt_id: Option<ObjectId>,
    object_streams: RwLock<HashMap<u32, Arc<ObjectStream>>>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document").field("objects", &self.entries.len()).field("encrypted", &self.decryptor.is_some()).finish()
    }
}

/// The objects of one object stream: (number, object), in order.
type ObjectStream = Vec<(u32, Object)>;

/// The largest object number `save_decrypted` will write a table for.
const MAX_OBJECT_NUMBER: u32 = 8_000_000;

/// How deep references may chain before a file is treated as cyclic.
const MAX_RESOLVE: usize = 32;

impl Document {
    /// Opens a document that needs no password (or only the empty one).
    pub fn open(data: impl Into<Arc<[u8]>>) -> Result<Self> {
        Self::open_with_passwords(data, &[])
    }

    /// Opens a document, trying each password as a user and an owner password.
    pub fn open_with_passwords(data: impl Into<Arc<[u8]>>, passwords: &[&str]) -> Result<Self> {
        Self::open_bytes(Bytes::Owned(data.into()), passwords)
    }

    /// [`open_with_passwords`](Self::open_with_passwords) over a buffer the caller keeps, read in
    /// place rather than copied (Blaze patch).
    pub fn open_shared(data: Arc<Vec<u8>>, passwords: &[&str]) -> Result<Self> {
        Self::open_bytes(Bytes::Shared(data), passwords)
    }

    fn open_bytes(data: Bytes, passwords: &[&str]) -> Result<Self> {
        if lexer::find(&data[..data.len().min(1024)], 0, b"%PDF").is_none() && lexer::find(&data, 0, b"obj").is_none() {
            return Err(Error::NotPdf);
        }

        let (entries, trailer) = match read_xref_chain(&data) {
            Some((entries, trailer)) if trailer.contains(b"Root") && !entries.is_empty() => (entries, trailer),
            _ => rebuild(&data).ok_or(Error::Damaged("no objects could be found"))?,
        };

        let mut doc = Self { data, entries, trailer, decryptor: None, encrypt_id: None, object_streams: RwLock::new(HashMap::new()) };

        // An index that points at the wrong places is common after a bad edit; check the root loads.
        if doc.catalog().is_none()
            && let Some((entries, trailer)) = rebuild(&doc.data)
        {
            doc.entries = entries;
            if trailer.contains(b"Root") {
                doc.trailer = trailer;
            }
        }

        if let Some(encrypt) = doc.trailer.get(b"Encrypt").cloned() {
            doc.encrypt_id = encrypt.as_reference();
            let dict = doc.resolve(&encrypt);
            let dict = dict.as_dict().ok_or(Error::Damaged("the encryption dictionary is missing"))?;
            let id0 = doc
                .trailer
                .get(b"ID")
                .map(|o| doc.resolve(o))
                .and_then(|o| o.as_array().and_then(|a| a.first().cloned()))
                .and_then(|o| o.as_string().map(<[u8]>::to_vec))
                .unwrap_or_default();
            let bytes: Vec<&[u8]> = passwords.iter().map(|p| p.as_bytes()).collect();
            doc.decryptor = Some(Decryptor::open(dict, &id0, &bytes).ok_or(Error::Password)?);
        }

        if doc.catalog().is_none() {
            return Err(Error::Damaged("the document catalog is missing"));
        }
        Ok(doc)
    }

    /// The file rewritten without its encryption: every string and stream decrypted, no `/Encrypt`,
    /// a fresh classic cross-reference table. Works on a document opened with the user or the owner
    /// password, and on one that was never encrypted (a plain, tidied copy).
    ///
    /// Only the current version of each live object is written, at generation zero, so an
    /// incrementally updated file comes out as one flat revision. Object streams are unpacked into
    /// ordinary objects, and streams keep their filters (only the encryption comes off). The output
    /// depends only on the input bytes.
    pub fn save_decrypted(&self) -> Result<Vec<u8>> {
        let mut numbers: Vec<u32> = self.entries.iter().filter(|(_, e)| **e != Entry::Free).map(|(n, _)| *n).collect();
        numbers.sort_unstable();
        if numbers.last().is_some_and(|n| *n > MAX_OBJECT_NUMBER) {
            return Err(Error::Damaged("an object number is too large to rewrite"));
        }
        let mut objects = Vec::with_capacity(numbers.len());
        for number in numbers {
            let id = ObjectId::new(number, 0);
            if Some(id.number) == self.encrypt_id.map(|e| e.number) {
                continue;
            }
            let object = self.get(id);
            let skip = match &object {
                Object::Null => true,
                Object::Stream(s) => matches!(s.dict.name(b"Type"), Some(b"ObjStm" | b"XRef")),
                _ => false,
            };
            if !skip {
                objects.push((number, object));
            }
        }
        let root = self.trailer.get(b"Root").cloned().ok_or(Error::Damaged("the document catalog is missing"))?;
        let info = self.trailer.get(b"Info").cloned();
        let id = self.trailer.get(b"ID").map(|o| self.resolve(o)).filter(|o| matches!(o, Object::Array(_)));
        let version = header_version(&self.data);
        Ok(crate::unlock::write_file(&version, &objects, root, info, id))
    }

    /// The trailer dictionary.
    pub fn trailer(&self) -> &Dictionary {
        &self.trailer
    }

    /// Whether the file was encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.trailer.contains(b"Encrypt")
    }

    /// An indirect object, decrypted. `Null` when it does not exist.
    pub fn get(&self, id: ObjectId) -> Object {
        let Some(entry) = self.entries.get(&id.number).copied() else { return Object::Null };
        match entry {
            Entry::Free => Object::Null,
            Entry::InFile(offset) => {
                let length = |o: &Object| match o {
                    Object::Integer(i) => Some(*i),
                    Object::Reference(r) if *r != id => self.get(*r).as_i64(),
                    _ => None,
                };
                let Some((found, mut object)) = lexer::parse_indirect(&self.data, offset, &length) else { return Object::Null };
                if found.number != id.number {
                    return Object::Null;
                }
                if let Some(d) = &self.decryptor
                    && Some(found) != self.encrypt_id
                {
                    d.decrypt_object(found, &mut object);
                }
                object
            }
            Entry::InStream { stream, index } => self.in_object_stream(stream, id.number, index),
        }
    }

    fn in_object_stream(&self, stream: u32, number: u32, index: usize) -> Object {
        let cached = self.object_streams.read().ok().and_then(|m| m.get(&stream).cloned());
        let objects = match cached {
            Some(o) => o,
            None => {
                let parsed = Arc::new(self.parse_object_stream(stream));
                if let Ok(mut map) = self.object_streams.write() {
                    map.insert(stream, parsed.clone());
                }
                parsed
            }
        };
        match objects.get(index) {
            Some((n, o)) if *n == number => o.clone(),
            _ => objects.iter().find(|(n, _)| *n == number).map(|(_, o)| o.clone()).unwrap_or_default(),
        }
    }

    fn parse_object_stream(&self, number: u32) -> Vec<(u32, Object)> {
        let Object::Stream(stream) = self.get(ObjectId::new(number, 0)) else { return Vec::new() };
        let data = self.decode_stream(&stream);
        let n = stream.dict.get(b"N").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
        let first = stream.dict.get(b"First").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
        let mut header = Lexer::new(&data[..first.min(data.len())]);
        let mut pairs = Vec::with_capacity(n);
        for _ in 0..n {
            let (Some(Token::Object(Object::Integer(num))), Some(Token::Object(Object::Integer(off)))) =
                (header.next_token(), header.next_token())
            else {
                break;
            };
            pairs.push((num as u32, off as usize));
        }
        pairs
            .into_iter()
            .map(|(num, off)| {
                let mut l = Lexer::at(&data, (first + off).min(data.len()));
                (num, l.parse_object().unwrap_or_default())
            })
            .collect()
    }

    /// Follows references to the object they name.
    pub fn resolve(&self, object: &Object) -> Object {
        let mut current = object.clone();
        for _ in 0..MAX_RESOLVE {
            match current {
                Object::Reference(id) => current = self.get(id),
                other => return other,
            }
        }
        Object::Null
    }

    /// A dictionary value, resolved.
    pub fn dict_get(&self, dict: &Dictionary, key: &[u8]) -> Object {
        dict.get(key).map(|o| self.resolve(o)).unwrap_or_default()
    }

    /// A stream's bytes with every filter applied.
    pub fn decode_stream(&self, stream: &crate::object::Stream) -> Vec<u8> {
        filters::decode(&stream.raw, &stream.dict, &|o| self.resolve(o))
    }

    pub(crate) fn catalog(&self) -> Option<Dictionary> {
        self.trailer.get(b"Root").map(|o| self.resolve(o)).and_then(|o| o.as_dict().cloned())
    }

    /// The document information dictionary's text entries: Title, Author, Keywords…
    pub fn info(&self, key: &str) -> Option<String> {
        let info = self.trailer.get(b"Info").map(|o| self.resolve(o))?;
        let value = info.as_dict()?.get(key.as_bytes()).map(|o| self.resolve(o))?;
        value.as_string().map(crate::text::decode_text_string)
    }

    /// Every page, in order, with inherited attributes applied.
    pub fn pages(&self) -> Vec<Page<'_>> {
        let mut out = Vec::new();
        let Some(catalog) = self.catalog() else { return out };
        let Some(root) = catalog.get(b"Pages") else { return out };
        let mut seen = HashSet::new();
        self.collect_pages(root, Inherited::default(), &mut seen, &mut out);
        out
    }

    fn collect_pages<'d>(&'d self, node: &Object, inherited: Inherited, seen: &mut HashSet<ObjectId>, out: &mut Vec<Page<'d>>) {
        if let Some(id) = node.as_reference()
            && !seen.insert(id)
        {
            return;
        }
        let resolved = self.resolve(node);
        let Some(dict) = resolved.as_dict() else { return };
        let mut here = inherited;
        if let Some(r) = dict.get(b"Resources") {
            here.resources = Some(self.resolve(r));
        }
        if let Some(b) = dict.get(b"MediaBox") {
            here.media_box = Some(self.resolve(b));
        }
        if let Some(b) = dict.get(b"CropBox") {
            here.crop_box = Some(self.resolve(b));
        }
        if let Some(r) = dict.get(b"Rotate").map(|o| self.resolve(o)).and_then(|o| o.as_i64()) {
            here.rotate = r;
        }

        let kids = dict.get(b"Kids").map(|k| self.resolve(k));
        let is_page = dict.name(b"Type") == Some(b"Page") || (kids.is_none() && dict.contains(b"Contents"));
        if is_page {
            out.push(Page::new(self, out.len() + 1, dict.clone(), here));
        } else if let Some(Object::Array(kids)) = kids {
            for kid in &kids {
                self.collect_pages(kid, here.clone(), seen, out);
            }
        }
    }
}

/// Page attributes inherited down the page tree.
#[derive(Debug, Clone, Default)]
pub(crate) struct Inherited {
    pub resources: Option<Object>,
    pub media_box: Option<Object>,
    pub crop_box: Option<Object>,
    pub rotate: i64,
}

fn read_xref_chain(data: &[u8]) -> Option<(HashMap<u32, Entry>, Dictionary)> {
    let tail_start = data.len().saturating_sub(4096);
    let start = lexer::rfind(&data[tail_start..], b"startxref")? + tail_start;
    let mut l = Lexer::at(data, start + b"startxref".len());
    let Some(Token::Object(Object::Integer(mut offset))) = l.next_token() else { return None };

    let mut entries: HashMap<u32, Entry> = HashMap::new();
    let mut trailer: Option<Dictionary> = None;
    let mut visited = HashSet::new();
    while offset >= 0 && (offset as usize) < data.len() && visited.insert(offset) {
        let section = read_xref_section(data, offset as usize).or_else(|| {
            // Offsets off by a few bytes are common: look for the keyword nearby.
            let from = (offset as usize).saturating_sub(64);
            let near = lexer::find(&data[from..(offset as usize + 64).min(data.len())], 0, b"xref")?;
            read_xref_section(data, from + near)
        })?;
        let (section_entries, dict) = section;
        for (n, e) in section_entries {
            entries.entry(n).or_insert(e);
        }
        // A hybrid file keeps its compressed objects in a stream named by /XRefStm.
        if let Some(stm) = dict.get(b"XRefStm").and_then(Object::as_i64)
            && let Some((more, _)) = read_xref_section(data, stm as usize)
        {
            for (n, e) in more {
                entries.entry(n).or_insert(e);
            }
        }
        let prev = dict.get(b"Prev").and_then(Object::as_i64);
        if trailer.is_none() {
            trailer = Some(dict);
        } else if let Some(t) = trailer.as_mut() {
            for (k, v) in dict.0 {
                if !t.contains(k.as_bytes()) {
                    t.0.push((k, v));
                }
            }
        }
        match prev {
            Some(p) => offset = p,
            None => break,
        }
    }
    trailer.map(|t| (entries, t))
}

type Section = (Vec<(u32, Entry)>, Dictionary);

fn read_xref_section(data: &[u8], offset: usize) -> Option<Section> {
    let mut l = Lexer::at(data, offset);
    l.skip_whitespace();
    if l.rest().starts_with(b"xref") {
        l.pos += 4;
        return read_xref_table(&mut l);
    }
    read_xref_stream(data, l.pos)
}

fn read_xref_table(l: &mut Lexer) -> Option<Section> {
    let mut entries = Vec::new();
    loop {
        l.skip_whitespace();
        if l.rest().starts_with(b"trailer") {
            l.pos += b"trailer".len();
            let dict = l.parse_object()?.as_dict()?.clone();
            return Some((entries, dict));
        }
        let (Some(Token::Object(Object::Integer(first))), Some(Token::Object(Object::Integer(count)))) = (l.next_token(), l.next_token())
        else {
            return None;
        };
        for i in 0..count.max(0) {
            let (Some(Token::Object(off)), Some(Token::Object(_gen)), Some(Token::Keyword(kind))) =
                (l.next_token(), l.next_token(), l.next_token())
            else {
                return None;
            };
            let entry = match kind {
                b"n" => Entry::InFile(off.as_i64().unwrap_or(0).max(0) as usize),
                _ => Entry::Free,
            };
            // An in-use entry pointing at offset zero is a broken writer's free entry.
            let entry = if entry == Entry::InFile(0) { Entry::Free } else { entry };
            entries.push(((first + i) as u32, entry));
        }
    }
}

fn read_xref_stream(data: &[u8], offset: usize) -> Option<Section> {
    let (_, object) = lexer::parse_indirect(data, offset, &|o| o.as_i64())?;
    let stream = object.as_stream()?;
    if stream.dict.name(b"Type") != Some(b"XRef") {
        return None;
    }
    let decoded = filters::decode(&stream.raw, &stream.dict, &|o| o.clone());
    let w: Vec<usize> = stream.dict.get(b"W")?.as_array()?.iter().map(|o| o.as_i64().unwrap_or(0).max(0) as usize).collect();
    if w.len() < 3 {
        return None;
    }
    let size = stream.dict.get(b"Size").and_then(Object::as_i64).unwrap_or(0);
    let index: Vec<i64> = match stream.dict.get(b"Index").and_then(Object::as_array) {
        Some(a) => a.iter().filter_map(Object::as_i64).collect(),
        None => vec![0, size],
    };
    let row = w[0] + w[1] + w[2];
    if row == 0 {
        return None;
    }
    let field = |bytes: &[u8]| bytes.iter().fold(0u64, |acc, b| acc << 8 | u64::from(*b));
    let mut entries = Vec::new();
    let mut rows = decoded.chunks_exact(row);
    for pair in index.chunks(2) {
        let [first, count] = pair else { break };
        for i in 0..*count {
            let Some(r) = rows.next() else { break };
            let kind = if w[0] == 0 { 1 } else { field(&r[..w[0]]) };
            let a = field(&r[w[0]..w[0] + w[1]]);
            let b = field(&r[w[0] + w[1]..]);
            let entry = match kind {
                1 if a > 0 => Entry::InFile(a as usize),
                2 => Entry::InStream { stream: a as u32, index: b as usize },
                _ => Entry::Free,
            };
            entries.push(((first + i) as u32, entry));
        }
    }
    Some((entries, stream.dict.clone()))
}

/// Rebuilds the index by scanning for `n g obj`, as every forgiving viewer does. The last definition
/// of an object wins, which is what an incremental update means.
fn rebuild(data: &[u8]) -> Option<(HashMap<u32, Entry>, Dictionary)> {
    let mut entries = HashMap::new();
    let mut trailer = Dictionary::default();
    let mut pos = 0;
    while let Some(found) = lexer::find(data, pos, b"obj") {
        pos = found + 3;
        if data.get(found + 3).is_some_and(|b| lexer::is_regular(*b)) {
            continue;
        }
        // Walk back over "n g ".
        let mut start = found;
        while start > 0 && lexer::is_whitespace(data[start - 1]) {
            start -= 1;
        }
        let gen_end = start;
        while start > 0 && data[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == gen_end {
            continue;
        }
        while start > 0 && lexer::is_whitespace(data[start - 1]) {
            start -= 1;
        }
        let num_end = start;
        while start > 0 && data[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == num_end || (start > 0 && lexer::is_regular(data[start - 1])) {
            continue;
        }
        let Ok(number) = std::str::from_utf8(&data[start..num_end]).unwrap_or("").parse::<u32>() else { continue };
        entries.insert(number, Entry::InFile(start));
    }

    // Object streams' contents, so compressed objects are found too.
    let doc_entries = entries.clone();
    for (&number, entry) in &doc_entries {
        let Entry::InFile(offset) = *entry else { continue };
        let Some((_, Object::Stream(stream))) = lexer::parse_indirect(data, offset, &|o| o.as_i64()) else { continue };
        match stream.dict.name(b"Type") {
            Some(b"ObjStm") => {
                let decoded = filters::decode(&stream.raw, &stream.dict, &|o| o.clone());
                let n = stream.dict.get(b"N").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
                let first = stream.dict.get(b"First").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
                let mut header = Lexer::new(&decoded[..first.min(decoded.len())]);
                for index in 0..n {
                    let (Some(Token::Object(Object::Integer(num))), Some(Token::Object(_))) = (header.next_token(), header.next_token())
                    else {
                        break;
                    };
                    entries.entry(num as u32).or_insert(Entry::InStream { stream: number, index });
                }
            }
            Some(b"XRef") => {
                for (k, v) in stream.dict.0 {
                    if matches!(k.as_bytes(), b"Root" | b"Info" | b"ID" | b"Encrypt") && !trailer.contains(k.as_bytes()) {
                        trailer.0.push((k, v));
                    }
                }
            }
            _ => {}
        }
    }

    // Trailers, last one first.
    let mut search = data.len();
    while let Some(found) = lexer::rfind(&data[..search], b"trailer") {
        let mut l = Lexer::at(data, found + b"trailer".len());
        if let Some(Object::Dictionary(d)) = l.parse_object() {
            for (k, v) in d.0 {
                if !trailer.contains(k.as_bytes()) {
                    trailer.0.push((k, v));
                }
            }
        }
        search = found;
    }

    if !trailer.contains(b"Root") {
        // Find a catalog by its type.
        for (&number, entry) in &entries {
            let Entry::InFile(offset) = *entry else { continue };
            if let Some((id, Object::Dictionary(d))) = lexer::parse_indirect(data, offset, &|o| o.as_i64())
                && d.name(b"Type") == Some(b"Catalog")
            {
                let _ = number;
                trailer.set(b"Root", Object::Reference(id));
                break;
            }
        }
    }
    (!entries.is_empty()).then_some((entries, trailer))
}

/// The `1.x` of the `%PDF-1.x` header, `1.7` when there is none.
fn header_version(data: &[u8]) -> String {
    let head = &data[..data.len().min(1024)];
    lexer::find(head, 0, b"%PDF-")
        .map(|at| &head[at + 5..])
        .and_then(|rest| {
            let n = rest.iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
            let v = std::str::from_utf8(&rest[..n]).ok()?;
            (v.len() == 3 && v.as_bytes()[1] == b'.').then(|| v.to_string())
        })
        .unwrap_or_else(|| "1.7".to_string())
}
