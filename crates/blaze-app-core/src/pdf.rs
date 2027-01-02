//! PDF page decks. One immutable buffer for all jobs, no shared native handles.
//! Only an explicit open can initiate password UI. Background jobs may try the
//! bounded session cache and otherwise return a note.
use crate::{archive::ArchiveOpenError as Error, scan::Resolved, SecretString};
use blaze_decode::{
    pdf::{Document, PdfError},
    DecodeError,
};
use blaze_source::{DocumentPasswords, ItemSource, OpenProgress};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub(crate) fn is_path(path: &Path) -> bool {
    blaze_decode::pdf::AVAILABLE
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// What a page is called, as all of them have their document's name. `None`: it's no page of one.
pub(crate) fn page_name(source: &dyn ItemSource, item: usize) -> Option<String> {
    let number = source.page(item)? + 1;
    Some(match source.page_label(item) {
        Some(label) => format!("Page {label} ({number})"),
        None => format!("Page {number}"),
    })
}

/// Whether `item` is a PDF document to open: a file in a folder or an entry in an archive, not
/// a page of a document that is already open.
pub(crate) fn is_document(source: &dyn ItemSource, item: usize) -> bool {
    match source.path(item) {
        Some(path) => is_path(path),
        None => {
            source.page(item).is_none()
                && source.container().is_some()
                && blaze_decode::pdf::is_pdf(source.name(item))
        }
    }
}

fn read(path: &Path, progress: Option<&OpenProgress>) -> io::Result<Arc<Vec<u8>>> {
    read_until(path, progress, None)
}

/// [`read`], stopping between chunks once `cancel` is set too.
fn read_until(
    path: &Path,
    progress: Option<&OpenProgress>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<Arc<Vec<u8>>> {
    use io::Read;
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len > blaze_source::MAX_ENTRY_BYTES {
        return Err(io::Error::other("PDF exceeds the in-memory size limit"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len as usize)
        .map_err(io::Error::other)?;
    if let Some(p) = progress {
        p.set_total(len);
    }
    let mut chunk = [0; 65536];
    while bytes.len() < len as usize {
        if progress.is_some_and(OpenProgress::is_cancelled)
            || cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = chunk.len().min(len as usize - bytes.len());
        file.read_exact(&mut chunk[..n])?;
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(p) = progress {
            p.add_done(n as u64);
        }
    }
    Ok(Arc::new(bytes))
}

/// Read a bounded folder PDF or share the page deck's original buffer. Worker only.
pub fn pdf_bytes(source: &dyn ItemSource, item: usize) -> io::Result<Arc<Vec<u8>>> {
    match source.path(item) {
        Some(path) => read(path, None),
        None => source.shared_bytes(item),
    }
}

/// [`pdf_bytes`] for the text worker: a file read stops once `cancel` is set, so a page turned
/// away from mid-read (a large file on a slow share) doesn't hold up the next page's read.
/// Windows and Linux share this reader. The Mac reads a page's text with PDFKit.
#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
pub fn pdf_bytes_until(
    source: &dyn ItemSource,
    item: usize,
    cancel: &std::sync::atomic::AtomicBool,
) -> io::Result<Arc<Vec<u8>>> {
    match source.path(item) {
        Some(path) => read_until(path, None, Some(cancel)),
        None => source.shared_bytes(item),
    }
}

/// The document `item` is, or is a page of, to draw from.
pub(crate) fn document(source: &dyn ItemSource, item: usize) -> Result<Document, DecodeError> {
    match source.decrypted_bytes(item) {
        Some(bytes) => {
            crate::decode_pool::read_is_over();
            Document::open(bytes, None).map_err(Into::into)
        }
        None => unlock(source, item, Document::open),
    }
}

/// The Details rows of `item`: one page of an open document, or a whole one in a folder.
pub(crate) fn details(
    source: &dyn ItemSource,
    item: usize,
) -> Result<Vec<(String, String)>, DecodeError> {
    let page = source.page(item);
    if let (Some(index), Some(fields)) = (page, source.document_fields()) {
        return Ok(document(source, item)?.page_details(index, fields)?);
    }
    unlock(source, item, |bytes, password| {
        Document::open(bytes, password)?.details(page.unwrap_or(0), page.is_none(), password)
    })
}

/// `open` the item's original bytes: with no password, then with those proven this session.
fn unlock<T>(
    source: &dyn ItemSource,
    item: usize,
    open: impl Fn(Arc<Vec<u8>>, Option<&str>) -> Result<T, PdfError>,
) -> Result<T, DecodeError> {
    let bytes = pdf_bytes(source, item)
        .map_err(|e| DecodeError::Corrupt(format!("Couldn’t read PDF ({e})")))?;
    crate::decode_pool::read_is_over();
    let mut opened = open(bytes.clone(), None);
    if matches!(opened, Err(PdfError::Locked)) {
        if let Some(cache) = source.document_passwords().and_then(OnceLock::get) {
            cache.try_each(&mut |pw| {
                opened = open(bytes.clone(), Some(pw));
                !matches!(opened, Err(PdfError::Locked))
            });
        }
    }
    opened.map_err(Into::into)
}

struct Pages {
    path: PathBuf,
    name: String,
    bytes: Arc<Vec<u8>>,
    decrypted: Option<Arc<Vec<u8>>>,
    count: usize,
    index: blaze_decode::pdf::PageIndex,
    passwords: OnceLock<Arc<dyn DocumentPasswords>>,
}
impl ItemSource for Pages {
    fn len(&self) -> usize {
        self.count
    }
    fn name(&self, i: usize) -> &str {
        if i < self.count {
            &self.name
        } else {
            ""
        }
    }
    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }
    fn page_label(&self, i: usize) -> Option<String> {
        self.index.labels.get(self.page(i)?)
    }
    fn document_fields(&self) -> Option<&[(String, String)]> {
        self.index.fields.as_deref()
    }
    fn page(&self, i: usize) -> Option<u32> {
        (i < self.count).then_some(i as u32)
    }
    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.shared_bytes(i).map(|b| b.as_ref().clone())
    }
    fn shared_bytes(&self, i: usize) -> io::Result<Arc<Vec<u8>>> {
        if i < self.count {
            Ok(self.bytes.clone())
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    fn in_ram(&self, _i: usize) -> bool {
        true
    }
    fn decrypted_bytes(&self, i: usize) -> Option<Arc<Vec<u8>>> {
        self.decrypted.clone().filter(|_| i < self.count)
    }
    fn size_hint(&self, i: usize) -> Option<u64> {
        (i < self.count).then_some(self.bytes.len() as u64)
    }
    fn document_passwords(&self) -> Option<&OnceLock<Arc<dyn DocumentPasswords>>> {
        Some(&self.passwords)
    }
}

/// Open the PDF file at `path` as a page deck.
pub(crate) fn open(
    path: &Path,
    attempt: Option<&SecretString>,
    cached: &[SecretString],
    progress: &OpenProgress,
) -> crate::archive_open::ArchiveResult {
    match read(path, Some(progress)) {
        Ok(bytes) => open_bytes(bytes, path, attempt, cached, progress),
        Err(_) if progress.is_cancelled() => (Err(Error::Cancelled), None),
        Err(e) => (Err(unreadable(e)), None),
    }
}

/// Open archive entry `item` of `source` as a page deck. The archive deck reads the entry into
/// RAM, as it does to draw the first page, so nothing is extracted to disk. `path` is the
/// entry's place in the archive ([`crate::ArchivePdf::path`]), and nothing is read there.
pub(crate) fn open_entry(
    source: &dyn ItemSource,
    item: usize,
    path: &Path,
    attempt: Option<&SecretString>,
    cached: &[SecretString],
    progress: &OpenProgress,
) -> crate::archive_open::ArchiveResult {
    if progress.is_cancelled() {
        return (Err(Error::Cancelled), None);
    }
    match source.shared_bytes(item) {
        _ if progress.is_cancelled() => (Err(Error::Cancelled), None),
        Ok(bytes) => open_bytes(bytes, path, attempt, cached, progress),
        Err(e) => (Err(unreadable(e)), None),
    }
}

fn unreadable(e: io::Error) -> Error {
    Error::Unsupported(format!("Couldn’t read this PDF ({e})"))
}

/// Unlock and index a document already in RAM. `path` names it: its title and the deck's
/// container.
fn open_bytes(
    bytes: Arc<Vec<u8>>,
    path: &Path,
    attempt: Option<&SecretString>,
    cached: &[SecretString],
    progress: &OpenProgress,
) -> crate::archive_open::ArchiveResult {
    let mut winner = None;
    let result = (|| {
        let mut doc = Document::open(bytes.clone(), None);
        if matches!(doc, Err(PdfError::Locked)) {
            for pw in attempt.into_iter().chain(cached) {
                if progress.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                doc = Document::open(bytes.clone(), Some(pw.expose()));
                if doc.is_ok() {
                    winner = Some(pw.clone());
                    break;
                }
            }
        }
        let doc = doc.map_err(|e| match e {
            PdfError::Locked => Error::PasswordRequired,
            e => Error::Unsupported(e.to_string()),
        })?;
        if progress.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let count = doc.page_count() as usize;
        if count > 1_000_000 {
            return Err(Error::Unsupported("This PDF has too many pages.".into()));
        }
        let pages = Pages {
            path: path.into(),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            bytes,
            decrypted: doc.decrypted(),
            count,
            index: doc.page_index(winner.as_ref().map(SecretString::expose)),
            passwords: Default::default(),
        };
        Ok(Resolved {
            source: Arc::new(pages),
            root: path.to_owned(),
            scan_root: None,
            recursive: false,
            start: 0,
        })
    })();
    if result.is_err() {
        winner = None;
    }
    (result, winner)
}
