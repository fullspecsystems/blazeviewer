//! Opening a file: the cross-reference (tables, streams, hybrids, update chains), object streams,
//! decryption, and rebuilding the whole index by scanning when the file lies about where things are.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::crypt::Decryptor;
use crate::error::{Error, Result};
use crate::filters;
use crate::guard::{self, Deeper};
use crate::lexer::{self, ELEMENT, Lexer, Token};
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
    /// A trailer read on the way to this one named an encryption dictionary (Blaze patch: a
    /// recovery that lost it must not read as unencrypted).
    claimed_encryption: bool,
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

/// How deep [`Document::get`] may call itself: an object whose `/Length` is another object, an
/// object stream inside another. A cycle of either overflowed the stack (Blaze patch).
const MAX_GET_DEPTH: u32 = 16;

/// Cross-reference sections followed back through `/Prev` (Blaze patch).
const MAX_SECTIONS: usize = 4096;

/// Page-tree nodes visited looking for a page (Blaze patch).
const MAX_PAGE_NODES: usize = 1 << 20;

/// The trailer entries a reader uses. Merging trailers keeps only these: merging every key
/// checked each against all kept so far, quadratic in a hostile trailer's size (Blaze patch).
const TRAILER_KEYS: [&[u8]; 7] = [b"Root", b"Info", b"ID", b"Encrypt", b"Size", b"Prev", b"XRefStm"];

/// Adds `from`'s trailer entries that `into` lacks.
fn merge_trailer(into: &mut Dictionary, from: Dictionary) {
    for (k, v) in from.0 {
        if TRAILER_KEYS.contains(&k.as_bytes()) && !into.contains(k.as_bytes()) {
            into.0.push((k, v));
        }
    }
}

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

        let mut chain_claims = false;
        // A trailer that named an encryption counts, even one whose index is set aside, or whose
        // section couldn't be read past its dictionary (Blaze patch).
        let chain = read_xref_chain(&data, &mut chain_claims);
        let (entries, trailer) = match chain {
            Some((entries, trailer)) if trailer.contains(b"Root") && !entries.is_empty() => (entries, trailer),
            _ => rebuild(&data).ok_or(Error::Damaged("no objects could be found"))?,
        };

        let claimed_encryption = chain_claims || trailer.contains(b"Encrypt");
        let mut doc = Self {
            data,
            entries,
            trailer,
            claimed_encryption,
            decryptor: None,
            encrypt_id: None,
            object_streams: RwLock::new(HashMap::new()),
        };

        // Decryption first: a catalog inside an encrypted object stream can't be read without it,
        // and reading it before cached the stream undecrypted (Blaze patch).
        doc.install_decryptor(passwords)?;

        // An index that points at the wrong places is common after a bad edit; check the root loads.
        if doc.catalog().is_none()
            && let Some((entries, trailer)) = rebuild(&doc.data)
        {
            doc.entries = entries;
            if trailer.contains(b"Root") {
                doc.claimed_encryption |= trailer.contains(b"Encrypt");
                doc.trailer = trailer;
                // The decryptor must be the recovered trailer's, not the one it replaced.
                doc.decryptor = None;
                doc.encrypt_id = None;
                doc.install_decryptor(passwords)?;
            }
            doc.forget_object_streams();
        }

        if guard::stopped() {
            return Err(Error::Damaged("too costly to open"));
        }
        if doc.catalog().is_none() {
            return Err(Error::Damaged("the document catalog is missing"));
        }
        Ok(doc)
    }

    /// The decryptor the trailer's `/Encrypt` calls for, if it has one. Clears the object streams
    /// read so far, which were read without it.
    fn install_decryptor(&mut self, passwords: &[&str]) -> Result<()> {
        let Some(encrypt) = self.trailer.get(b"Encrypt").cloned() else { return Ok(()) };
        self.encrypt_id = encrypt.as_reference();
        let dict = self.resolve(&encrypt);
        let dict = dict.as_dict().ok_or(Error::Damaged("the encryption dictionary is missing"))?;
        let id0 = self
            .trailer
            .get(b"ID")
            .map(|o| self.resolve(o))
            .and_then(|o| o.as_array().and_then(|a| a.first().cloned()))
            .and_then(|o| o.as_string().map(<[u8]>::to_vec))
            .unwrap_or_default();
        let bytes: Vec<&[u8]> = passwords.iter().map(|p| p.as_bytes()).collect();
        self.decryptor = Some(Decryptor::open(dict, &id0, &bytes).ok_or(Error::Password)?);
        self.forget_object_streams();
        Ok(())
    }

    fn forget_object_streams(&mut self) {
        if let Ok(map) = self.object_streams.get_mut() {
            map.clear();
        }
    }

    /// Whether the document lets its text be copied: when it isn't encrypted, what its permissions,
    /// vouched for by its encryption, say when it is. One whose trailer named an encryption that
    /// recovery lost isn't (Blaze patch).
    pub fn copy_allowed(&self) -> bool {
        match &self.decryptor {
            Some(d) => d.copy_allowed(),
            None => !self.claimed_encryption,
        }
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
        // A cycle through `/Length` or object streams ends here, not in a stack overflow.
        let Some(_deeper) = Deeper::enter(MAX_GET_DEPTH) else { return Object::Null };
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
            Some((n, o)) if *n == number => o.charged_clone(),
            _ => {
                // A wrong index means a scan; charge it, or a stream of a million objects all
                // indexed wrong makes every lookup a million steps (Blaze patch).
                if !guard::charge(0, objects.len() as u64) {
                    return Object::Null;
                }
                objects.iter().find(|(n, _)| *n == number).map(|(_, o)| o.charged_clone()).unwrap_or_default()
            }
        }
    }

    fn parse_object_stream(&self, number: u32) -> Vec<(u32, Object)> {
        let Object::Stream(stream) = self.get(ObjectId::new(number, 0)) else { return Vec::new() };
        let data = self.decode_stream(&stream);
        let n = stream.dict.get(b"N").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
        let first = stream.dict.get(b"First").and_then(Object::as_i64).unwrap_or(0).max(0) as usize;
        let mut header = Lexer::new(&data[..first.min(data.len())]);
        // `/N` is the file's claim. Each pair takes at least four bytes of the header, so that
        // bounds it, where reserving `/N` slots up front aborted on an absurd one (Blaze patch).
        let n = n.min(first.min(data.len()) / 4 + 1);
        let mut pairs = Vec::new();
        for _ in 0..n {
            let (Some(Token::Object(Object::Integer(num))), Some(Token::Object(Object::Integer(off)))) =
                (header.next_token(), header.next_token())
            else {
                break;
            };
            let (Ok(num), Ok(off)) = (u32::try_from(num), usize::try_from(off)) else { continue };
            if !guard::charge(16, 0) {
                break;
            }
            pairs.push((num, off));
        }
        if guard::stopped() || !guard::charge_items(pairs.len(), ELEMENT) {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(pairs.len());
        for (num, off) in pairs {
            if !guard::charge(ELEMENT, 1) {
                break;
            }
            let mut l = Lexer::at(&data, first.saturating_add(off).min(data.len()));
            out.push((num, l.parse_object().unwrap_or_default()));
        }
        out
    }

    /// Follows references to the object they name.
    #[track_caller]
    pub fn resolve(&self, object: &Object) -> Object {
        // The copy is charged by its size (Blaze patch): a large object resolved again and again
        // spends the budget rather than memory.
        let mut current = object.charged_clone();
        for _ in 0..MAX_RESOLVE {
            match current {
                Object::Reference(id) => current = self.get(id),
                other => return other,
            }
        }
        Object::Null
    }

    /// A dictionary value, resolved.
    #[track_caller]
    pub fn dict_get(&self, dict: &Dictionary, key: &[u8]) -> Object {
        dict.get(key).map(|o| self.resolve(o)).unwrap_or_default()
    }

    /// A stream's bytes with every filter applied. Under a meter, never more than it has left
    /// (Blaze patch).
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
        self.walk_pages(|index, dict, inherited| {
            out.push(Page::new(self, index + 1, dict.clone(), inherited.clone()));
            true
        });
        out
    }

    /// Page `index` (from zero), or `None` past the last. Walks the page tree only as far as that
    /// page and builds no other (Blaze patch: building every page copied the inherited resources
    /// into each, and recursing down a deep tree overflowed the stack).
    pub fn page(&self, index: usize) -> Option<Page<'_>> {
        let mut found = None;
        self.walk_pages(|i, dict, inherited| {
            if i == index {
                found = Some(Page::new(self, i + 1, dict.clone(), inherited.clone()));
                return false;
            }
            true
        });
        found
    }

    /// Visits the page tree in order, iteratively, calling `visit` with each page's index, its
    /// dictionary and what it inherits until it returns `false`. A node reached twice is skipped.
    fn walk_pages(&self, mut visit: impl FnMut(usize, &Dictionary, &Inherited) -> bool) {
        let Some(catalog) = self.catalog() else { return };
        let Some(root) = catalog.get(b"Pages").cloned() else { return };
        let mut seen = HashSet::new();
        // Kids left to visit, last first; inherited attributes are shared down a branch, never
        // copied into each kid.
        let mut todo: Vec<(Object, Arc<Inherited>)> = vec![(root, Arc::new(Inherited::default()))];
        let mut index = 0;
        let mut visited = 0;
        while let Some((node, inherited)) = todo.pop() {
            visited += 1;
            if visited > MAX_PAGE_NODES {
                // Past any real tree: refuse the read rather than report no page.
                guard::charge(u64::MAX, 0);
                return;
            }
            if !guard::charge(ELEMENT, 1) {
                return;
            }
            if let Some(id) = node.as_reference()
                && !seen.insert(id)
            {
                continue;
            }
            let resolved = self.resolve(&node);
            let Some(dict) = resolved.as_dict() else { continue };
            let kids = dict.get(b"Kids").map(|k| self.resolve(k));
            let is_page = dict.name(b"Type") == Some(b"Page") || (kids.is_none() && dict.contains(b"Contents"));
            let keys: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
            let changes = keys.iter().any(|k| dict.contains(k));
            let here = if changes {
                if !guard::charge(inherited.weight(), 1) {
                    return;
                }
                let mut here = (*inherited).clone();
                if let Some(r) = dict.get(b"Resources") {
                    here.resources = Some(r.clone());
                }
                if let Some(b) = dict.get(b"MediaBox") {
                    here.media_box = Some(b.clone());
                }
                if let Some(b) = dict.get(b"CropBox") {
                    here.crop_box = Some(b.clone());
                }
                if let Some(r) = dict.get(b"Rotate").map(|o| self.resolve(o)).and_then(|o| o.as_i64()) {
                    here.rotate = r;
                }
                Arc::new(here)
            } else {
                inherited
            };
            if is_page {
                if !visit(index, dict, &here) {
                    return;
                }
                index += 1;
            } else if let Some(Object::Array(kids)) = kids {
                // Queued kids are kept: charged by what they hold, not just a slot each.
                if !guard::charge(kids.iter().map(Object::weight).sum::<u64>(), kids.len() as u64) {
                    return;
                }
                todo.extend(kids.into_iter().rev().map(|kid| (kid, here.clone())));
            }
        }
    }
}

/// Page attributes inherited down the page tree, as the tree states them: a reference is resolved
/// when the page is read (Blaze patch: resolving at each node copied a shared resource dictionary
/// once per node).
#[derive(Debug, Clone, Default)]
pub(crate) struct Inherited {
    pub resources: Option<Object>,
    pub media_box: Option<Object>,
    pub crop_box: Option<Object>,
    pub rotate: i64,
}

impl Inherited {
    fn weight(&self) -> u64 {
        [&self.resources, &self.media_box, &self.crop_box].iter().filter_map(|o| o.as_ref()).map(Object::weight).sum::<u64>() + 64
    }
}

/// Whether the cross-reference section at `offset` names an encryption: its trailer, or its
/// stream's dictionary, read without the rest of the section. For a section that failed to read,
/// so a damaged one can't drop the claim (Blaze patch).
fn section_claims(data: &[u8], offset: usize) -> bool {
    if offset >= data.len() {
        return false;
    }
    let mut l = Lexer::at(data, offset);
    l.skip_whitespace();
    if l.rest().starts_with(b"xref") {
        // The trailer follows the table; a table too long to look past within 1 MiB is damage of
        // another kind.
        let end = (l.pos + (1 << 20)).min(data.len());
        let Some(at) = lexer::find(&data[l.pos..end], 0, b"trailer") else { return false };
        let mut t = Lexer::at(data, l.pos + at + b"trailer".len());
        return t.parse_object().and_then(|o| o.as_dict().map(|d| d.contains(b"Encrypt"))).unwrap_or(false);
    }
    lexer::parse_indirect(data, l.pos, &|o| o.as_i64())
        .and_then(|(_, o)| o.as_stream().map(|s| s.dict.contains(b"Encrypt")))
        .unwrap_or(false)
}

fn read_xref_chain(data: &[u8], claims: &mut bool) -> Option<(HashMap<u32, Entry>, Dictionary)> {
    let tail_start = data.len().saturating_sub(4096);
    let start = lexer::rfind(&data[tail_start..], b"startxref")? + tail_start;
    let mut l = Lexer::at(data, start + b"startxref".len());
    let Some(Token::Object(Object::Integer(mut offset))) = l.next_token() else { return None };

    let mut entries: HashMap<u32, Entry> = HashMap::new();
    let mut trailer: Option<Dictionary> = None;
    let mut visited = HashSet::new();
    while offset >= 0 && (offset as usize) < data.len() && visited.insert(offset) {
        // Past any real file's updates: refuse it, rather than read a partial index.
        if visited.len() > MAX_SECTIONS {
            guard::charge(u64::MAX, 0);
            return None;
        }
        let section = read_xref_section(data, offset as usize).or_else(|| {
            // Offsets off by a few bytes are common: look for the keyword nearby.
            let from = (offset as usize).saturating_sub(64);
            let near = lexer::find(&data[from..(offset as usize + 64).min(data.len())], 0, b"xref")?;
            read_xref_section(data, from + near)
        });
        let Some((section_entries, dict)) = section else {
            *claims |= section_claims(data, offset as usize);
            return None;
        };
        *claims |= dict.contains(b"Encrypt");
        for (n, e) in section_entries {
            entries.entry(n).or_insert(e);
        }
        // A hybrid file keeps its compressed objects in a stream named by /XRefStm.
        let mut dict = dict;
        if let Some(stm) = dict.get(b"XRefStm").and_then(Object::as_i64).and_then(|o| usize::try_from(o).ok()) {
            match read_xref_section(data, stm) {
                Some((more, stm_dict)) => {
                    for (n, e) in more {
                        entries.entry(n).or_insert(e);
                    }
                    // Its dictionary's encryption counts too (Blaze patch).
                    *claims |= stm_dict.contains(b"Encrypt");
                    if let Some(encrypt) = stm_dict.get(b"Encrypt").cloned()
                        && !dict.contains(b"Encrypt")
                    {
                        dict.0.push((crate::object::Name(b"Encrypt".to_vec().into_boxed_slice()), encrypt));
                    }
                }
                None => *claims |= section_claims(data, stm),
            }
        }
        let prev = dict.get(b"Prev").and_then(Object::as_i64);
        if trailer.is_none() {
            let mut first = Dictionary::default();
            merge_trailer(&mut first, dict);
            trailer = Some(first);
        } else if let Some(t) = trailer.as_mut() {
            merge_trailer(t, dict);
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
        let Ok(first) = u32::try_from(first) else { return None };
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
            // The staging entry and its slot in the index (Blaze patch).
            if !guard::charge(48, 0) {
                return None;
            }
            entries.push((first.wrapping_add(i as u32), entry));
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
    // A field wider than eight bytes can't be read into a u64 anyway; a wider one made the row
    // size overflow (Blaze patch).
    let w: Vec<usize> = stream.dict.get(b"W")?.as_array()?.iter().map(|o| o.as_i64().unwrap_or(0).clamp(0, 8) as usize).collect();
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
            if !guard::charge(48, 1) {
                return None;
            }
            let kind = if w[0] == 0 { 1 } else { field(&r[..w[0]]) };
            let a = field(&r[w[0]..w[0] + w[1]]);
            let b = field(&r[w[0] + w[1]..]);
            let entry = match kind {
                1 if a > 0 => Entry::InFile(a as usize),
                2 => Entry::InStream { stream: a as u32, index: b as usize },
                _ => Entry::Free,
            };
            entries.push((first.wrapping_add(i) as u32, entry));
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
        if !guard::charge(24, 1) {
            return None;
        }
        entries.insert(number, Entry::InFile(start));
    }

    // Object streams' contents, so compressed objects are found too.
    if !guard::charge_items(entries.len(), 24) {
        return None;
    }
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
                    let Ok(num) = u32::try_from(num) else { continue };
                    if !guard::charge(24, 0) {
                        return None;
                    }
                    entries.entry(num).or_insert(Entry::InStream { stream: number, index });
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

    // Trailers, last one first: the last MAX_SECTIONS of them, as many as an index chain may have
    // (Blaze patch: each unclosed one parsed to the end of the file, quadratic over thousands).
    let mut search = data.len();
    let mut trailers = 0;
    while let Some(found) = lexer::rfind(&data[..search], b"trailer") {
        trailers += 1;
        if trailers > MAX_SECTIONS {
            break;
        }
        if guard::stopped() {
            return None;
        }
        let mut l = Lexer::at(data, found + b"trailer".len());
        if let Some(Object::Dictionary(d)) = l.parse_object() {
            merge_trailer(&mut trailer, d);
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
