//! Windows and Linux use **lopdf** for the facts the
//! Details panel lists, the printed page labels, and AES-256 (revision 6) documents, which
//! Windows refuses and we decrypt in memory for it. It never draws.
//!
//! The bytes are hostile. lopdf is safe code that limits nesting and how far a stream may
//! unpack. What is added here: no panic gets out, walks are bounded, and one document is
//! decrypted at a time.
use super::{
    info::{self, RawInfo},
    Labels, PageIndex, PdfError,
};
use lopdf::{
    encryption::DecryptionError, Dictionary, Document, Error, LoadOptions, Object, ObjectId,
    Permissions,
};
use std::collections::HashSet;

/// The largest document decrypted. The peak is about three times the file: 730 MB for a 240 MB
/// one, which takes 0.2 s.
#[cfg(any(windows, feature = "fuzz-internals"))]
const MAX_DECRYPT: usize = 512 << 20;
/// Object streams hold the document's structure, never its pictures.
const MAX_UNPACKED: usize = 64 << 20;
/// Nodes visited in one name or number tree.
const MAX_NODES: usize = 4096;

/// The document as Windows can open it: decrypted, and otherwise the same. `Locked` when a
/// (different) password is needed, `Encryption` when none would help.
#[cfg(any(windows, feature = "fuzz-internals"))]
pub(super) fn decrypt(bytes: &[u8], password: Option<&str>) -> Result<Vec<u8>, PdfError> {
    use std::sync::{Mutex, PoisonError};
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    if bytes.len() > MAX_DECRYPT {
        return Err(PdfError::Encryption);
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    guard(|| {
        let mut doc = load(bytes, password, None)?;
        let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
        doc.save_to(&mut out).map_err(|_| PdfError::Corrupt)?;
        Ok(out)
    })
}

/// The document's facts. A `password` means it needs one to open.
pub(super) fn info(bytes: &[u8], password: Option<&str>) -> RawInfo {
    guard(|| {
        let doc = load(bytes, password, Some(skip_streams))?;
        Ok(read_info(&doc, password.is_some()))
    })
    .unwrap_or_default()
}

/// The label pass has already parsed the original. Keep its bounded facts
/// so changing pages with Details open never repeats that work.
pub(super) fn page_index(bytes: &[u8], password: Option<&str>) -> PageIndex {
    guard(|| {
        let doc = load(bytes, password, Some(skip_streams))?;
        Ok(PageIndex {
            labels: read_labels(&doc),
            fields: Some(read_info(&doc, password.is_some()).rows()),
        })
    })
    .unwrap_or_default()
}

/// lopdf reports what it can't read as errors. A panic would be its bug, not the caller's.
fn guard<T>(read: impl FnOnce() -> Result<T, PdfError>) -> Result<T, PdfError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or(Err(PdfError::Corrupt))
}

/// Facts and labels are never in a stream of their own, so a scanned book's pictures aren't
/// kept. (lopdf takes the objects out of an object stream after asking about the stream.)
fn skip_streams(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    match object {
        Object::Stream(s) if !s.dict.has_type(b"ObjStm") => None,
        Object::Stream(_) => Some((id, Object::Null)),
        other => Some((id, other.clone())),
    }
}

fn load(
    bytes: &[u8],
    password: Option<&str>,
    filter: Option<lopdf::FilterFunc>,
) -> Result<Document, PdfError> {
    let options = LoadOptions {
        password: password.map(str::to_owned),
        filter,
        max_decompressed_size: Some(MAX_UNPACKED),
        ..Default::default()
    };
    match Document::load_mem_with_options(bytes, options) {
        Ok(doc) if !doc.trailer.has(b"Encrypt") => Ok(doc),
        // Still encrypted: an empty password doesn't open it. Ask for one only if one could.
        Ok(doc) => {
            let standard = doc
                .get_encrypted()
                .and_then(|e| e.get(b"Filter"))
                .and_then(Object::as_name)
                .is_ok_and(|f| f == b"Standard");
            match doc.authenticate_password("") {
                Err(Error::Decryption(DecryptionError::IncorrectPassword)) if standard => {
                    Err(PdfError::Locked)
                }
                _ => Err(PdfError::Encryption),
            }
        }
        Err(Error::InvalidPassword) => Err(PdfError::Locked),
        Err(Error::Decryption(_) | Error::UnsupportedSecurityHandler(_)) => {
            Err(PdfError::Encryption)
        }
        Err(_) => Err(PdfError::Corrupt),
    }
}

fn dict<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    d.get_deref(key, doc).ok()?.as_dict().ok()
}

fn array<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> &'a [Object] {
    d.get_deref(key, doc)
        .and_then(Object::as_array)
        .map_or(&[], Vec::as_slice)
}

fn name<'a>(doc: &'a Document, d: &'a Dictionary, key: &[u8]) -> &'a [u8] {
    d.get_deref(key, doc)
        .and_then(Object::as_name)
        .unwrap_or_default()
}

fn text(doc: &Document, d: &Dictionary, key: &[u8]) -> Option<String> {
    let value = d.get_deref(key, doc).ok()?;
    if value.as_str().ok()?.len() > 65536 {
        return None;
    }
    lopdf::decode_text_string(value).ok()
}

/// Name and number trees can be nested, cyclic or extremely wide.
fn leaves<'a>(doc: &'a Document, root: Option<&'a Dictionary>, mut visit: impl FnMut(&Dictionary)) {
    let mut todo = Vec::from_iter(root);
    let mut seen = HashSet::new();
    for _ in 0..MAX_NODES {
        let Some(node) = todo.pop() else { return };
        visit(node);
        for kid in array(doc, node, b"Kids").iter().take(MAX_NODES) {
            let Ok((id, Object::Dictionary(d))) = doc.dereference(kid) else {
                continue;
            };
            if todo.len() < MAX_NODES && id.is_none_or(|id| seen.insert(id)) {
                todo.push(d);
            }
        }
    }
}

fn read_info(doc: &Document, password: bool) -> RawInfo {
    let mut out = RawInfo::default();
    if let Some(d) = dict(doc, &doc.trailer, b"Info") {
        for (key, label) in info::ENTRIES {
            if let Some(value) = text(doc, d, key.to_bytes()) {
                out.fields.push((label, value));
            }
        }
    }
    let Ok(catalog) = doc.catalog() else {
        return out;
    };
    // A later revision of the file states its version in the catalogue, not the header.
    let revised = String::from_utf8_lossy(name(doc, catalog, b"Version"));
    let version = revised.into_owned().max(doc.version.clone());
    out.fields.push(("PDF version", version));
    let allows = |p| {
        let state = doc.encryption_state.as_ref();
        state.is_none_or(|s| s.permissions().contains(p))
    };
    let security = info::security(
        password,
        allows(Permissions::PRINTABLE),
        allows(Permissions::COPYABLE),
    );
    out.fields.push(("Security", security));

    out.bookmarks =
        dict(doc, catalog, b"Outlines").is_some_and(|d| dict(doc, d, b"First").is_some());
    out.forms =
        dict(doc, catalog, b"AcroForm").is_some_and(|d| !array(doc, d, b"Fields").is_empty());
    let names = dict(doc, catalog, b"Names");
    let files = names.and_then(|d| dict(doc, d, b"EmbeddedFiles"));
    leaves(doc, files, |d| {
        out.attachments += array(doc, d, b"Names").len() / 2
    });
    out.script = names.is_some_and(|d| dict(doc, d, b"JavaScript").is_some())
        || dict(doc, catalog, b"OpenAction").is_some_and(|d| name(doc, d, b"S") == b"JavaScript");
    out.comments = doc.page_iter().take(1000).any(|page| {
        let Ok(page) = doc.get_dictionary(page) else {
            return false;
        };
        let notes = array(doc, page, b"Annots").iter().take(MAX_NODES);
        notes
            .filter_map(|a| doc.dereference(a).ok()?.1.as_dict().ok())
            .any(|a| !matches!(name(doc, a, b"Subtype"), b"Link" | b"Widget" | b""))
    });
    out
}

fn read_labels(doc: &Document) -> Labels {
    let mut labels = Vec::new();
    let root = doc.catalog().ok().and_then(|c| dict(doc, c, b"PageLabels"));
    leaves(doc, root, |leaf| {
        let room = MAX_NODES.saturating_sub(labels.len());
        for pair in array(doc, leaf, b"Nums").chunks_exact(2).take(room) {
            let number = |o: &Object| u32::try_from(doc.dereference(o).ok()?.1.as_i64().ok()?).ok();
            let Some(start) = number(&pair[0]) else {
                continue;
            };
            let Ok((_, Object::Dictionary(d))) = doc.dereference(&pair[1]) else {
                continue;
            };
            labels.push(info::Label {
                start,
                style: name(doc, d, b"S").first().copied().unwrap_or(0),
                first: d.get(b"St").ok().and_then(number).unwrap_or(1).max(1),
                prefix: info::clean(&text(doc, d, b"P").unwrap_or_default())
                    .chars()
                    .take(80)
                    .collect(),
            });
        }
    });
    labels.sort_by_key(|r| r.start);
    Labels(labels)
}
