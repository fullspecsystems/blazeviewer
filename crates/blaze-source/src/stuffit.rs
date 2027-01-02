//! StuffIt archives as a playlist (task #423): how files were passed around for the classic Mac. The reading is
//! `blaze-sit`'s. This is the door: which entries are items, what they're called, and what one may cost.
//!
//! - **Opening reads headers and no fork.** Every fork is packed by itself, so a picture in the middle of an archive
//!   costs its own fork and nothing else: the file is opened, one fork is read and unpacked.
//! - **The data fork is the file.** A resource fork isn't shown, and an entry that has nothing else is no item.
//! - **A Mac's type says what a file is** where its name doesn't: `PICT`, `JPEG`, `GIFf`, `TEXT`. Old Mac files rarely
//!   have an ending, and everything here goes by a name's ending, so such a file gets the one its type stands for:
//!   `Sunset` of the type `PICT` is `Sunset.pict`.
//! - **No name becomes a path.** A `/` in a Mac's file name turns into `:`, as the Mac itself showed it from the other
//!   side, so that only the archive's own folders are folders here.
//! - **BinHex** (`.hqx`) has no way to its middle, so it's unwrapped into memory. The budget is the limit for the text
//!   and what it holds together, as both are in memory meanwhile. What's inside is an archive, or one plain file, which
//!   is then an archive of one.
//! - An entry that's locked, or packed in a way that isn't read, is an item all the same, and says why in one sentence
//!   in place of its picture.
//! - **An entry has a ceiling**, the same as in every other archive ([`crate::entry_ceiling`]): one that says it's
//!   larger is passed over, and what comes out of a fork is counted while it comes out. A header of a few bytes can ask
//!   for a gigabyte, and whether it gets one is decided here.

use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blaze_sit::{Archive, Fork, Limits, Why};

use crate::{out_of_range, ItemSource, OpenError, OpenProgress};

/// What an archive says that has nothing but resource forks: fonts, icons, programs, sounds of the old system. In words
/// for somebody who has never heard of a resource fork (the owner, 2027-01-02, of a pack of icons: "What does this mean?").
pub const ONLY_RESOURCES: &str =
    "Blaze can't show these files. They're in a format that only old Macs used, such as icons or fonts.";

/// The same of one file that was inside BinHex.
pub const ONLY_A_RESOURCE: &str =
    "Blaze can't show this file. It's in a format that only old Macs used, such as an icon or a font.";

/// The most that one entry of a StuffIt archive may unpack to. Below what the other archives allow (1 GB): no Mac
/// of StuffIt's years had this much memory, and the slowest of its packings takes 2.4 s for it where zip takes a
/// tenth of that (the second review, 2027-01-02).
pub(crate) const MOST_UNPACKED: u64 = 256 << 20;

/// The most that a BinHex file may take when somebody only wants to know what's in it, its text and what it holds
/// together. It has to be unwrapped to be listed at all, and is unwrapped again when it's opened. One that holds more
/// has a card without a list.
pub(crate) const TO_LIST: u64 = 64 << 20;

/// Where a file's bytes are.
enum From {
    /// A data fork of the archive.
    Fork(Fork),
    /// Everything that was inside BinHex: it was one plain file.
    Held,
}

struct SitFile {
    /// Its folders and its name, joined by `/`.
    name: String,
    size: u64,
    from: From,
}

/// A StuffIt archive as an [`ItemSource`]. See the module docs.
pub struct SitSource {
    path: PathBuf,
    /// What was inside BinHex, in memory. `None`: the archive is the file itself.
    held: Option<Arc<Vec<u8>>>,
    /// `None` for the one plain file that was inside BinHex.
    archive: Option<Archive>,
    /// Every file with a data fork, the last of two with one name, sorted by name.
    files: Vec<SitFile>,
    /// Item index → `files` index.
    items: Vec<usize>,
    limits: Limits,
    passwords: std::sync::OnceLock<Arc<dyn crate::DocumentPasswords>>,
    shared: crate::shared::Shared,
}

/// One name of a Mac's file or folder, as a part of a path here. A `/` can't stay, or the name would be two folders
/// deep. A name that is `.` or `..` means something to every program that gets hold of it, so it gets a sign too.
fn part(name: &str) -> String {
    let name = name.replace('/', ":");
    match name.as_str() {
        "" => "_".into(),
        "." | ".." => format!("{name}_"),
        _ => name,
    }
}

/// Whether a file that begins with `head` is an archive that [`SitSource`] opens: by itself or inside MacBinary. For
/// a look into a file whose name says nothing. It wants the first 160 bytes, and says no to fewer.
pub fn begins_as_stuffit(head: &[u8]) -> bool {
    blaze_sit::begins_as_archive(head)
}

/// A file's name with the ending its Mac type stands for, where its own ending is none that Blaze knows.
fn by_type(
    name: String,
    ending: Option<&'static str>,
    is_supported: &impl Fn(&str) -> bool,
) -> String {
    match ending {
        Some(ending) if is_supported(ending) && !crate::archive_item(&name, is_supported) => {
            format!("{name}.{ending}")
        }
        _ => name,
    }
}

/// The name of the one file that was inside BinHex, which is as much a stranger's as any other.
fn lone_name(name: &str) -> String {
    let name = part(name);
    match crate::tar_source::sane_name(&name) {
        true => name,
        false => "file".into(),
    }
}

fn io_of(why: Why) -> io::Error {
    let kind = match why {
        Why::Locked => io::ErrorKind::PermissionDenied,
        Why::Method(_) => io::ErrorKind::Unsupported,
        Why::TooLarge => io::ErrorKind::OutOfMemory,
        Why::Damaged(_) => io::ErrorKind::InvalidData,
        Why::Unreadable(kind) => kind,
        Why::CalledOff => io::ErrorKind::Interrupted,
    };
    io::Error::new(kind, why.to_string())
}

impl SitSource {
    /// All files in there, also those that aren't items.
    pub(crate) fn listed(self) -> impl Iterator<Item = (String, u64)> {
        self.files.into_iter().map(|f| (f.name, f.size))
    }

    /// Opens `path`: a StuffIt archive by itself, inside MacBinary, or inside BinHex. `is_supported` is asked about an
    /// entry's ending (the app's pictures, films, sound and text). `budget` is the most that one entry may unpack to,
    /// and the most that a BinHex file may hold.
    pub fn open(
        path: impl Into<PathBuf>,
        is_supported: impl Fn(&str) -> bool,
        progress: Option<&OpenProgress>,
        budget: u64,
    ) -> Result<Self, OpenError> {
        let path = path.into();
        let mut file = File::open(&path)?;
        let length = file.metadata()?.len();
        // What one entry may have: never more than the budget, and never more than an entry of a StuffIt archive may
        // have. Each item has its own ceiling below that, by its name (`crate::entry_ceiling`).
        let most = budget.min(MOST_UNPACKED);
        let limits = Limits {
            max_packed: most,
            max_unpacked: most,
            ..Limits::default()
        };
        let cancelled = || progress.is_some_and(|p| p.is_cancelled());
        let mut head = [0u8; 8192];
        let got = read_up_to(&mut file, &mut head)?;
        let mut held = None;
        let mut lone = None;
        let archive = if blaze_sit::is_binhex(&head[..got]) {
            // The text and what it holds are both in memory while it's unwrapped, so both count against the budget.
            // BinHex packs runs, and a little text can hold a great deal: what comes out is counted as it comes, and
            // may take what the text leaves of the budget.
            if length > budget {
                return Err(OpenError::TooLarge {
                    needed: length,
                    budget,
                });
            }
            let mut text = Vec::new();
            text.try_reserve_exact(length as usize)
                .map_err(|_| OpenError::OutOfMemory)?;
            file.seek(SeekFrom::Start(0))?;
            if !crate::read_cancellable(&mut file, length, &mut text, &cancelled)? {
                return Err(OpenError::Cancelled);
            }
            let inside =
                blaze_sit::from_binhex(&text, budget - length).map_err(|why| match why {
                    // What its header says it holds, with the text: at least that much is needed.
                    Why::TooLarge => OpenError::TooLarge {
                        needed: length.saturating_add(
                            blaze_sit::binhex_holds(&text).unwrap_or(budget - length + 1),
                        ),
                        budget,
                    },
                    why => OpenError::Corrupt(why.to_string()),
                })?;
            drop(text);
            let listed = blaze_sit::list_unwrapped(&inside, &limits);
            let archive = match listed {
                Ok(archive) => Some(archive),
                // Not an archive: the one file that somebody sent. A font or a sound of the old system is nothing but
                // a resource fork, as in an archive.
                Err(blaze_sit::Error::NotStuffIt)
                    if inside.data.is_empty() && inside.resource_length > 0 =>
                {
                    return Err(OpenError::Unsupported(ONLY_A_RESOURCE.into()))
                }
                Err(blaze_sit::Error::NotStuffIt) => {
                    lone = Some((lone_name(&inside.name), inside.kind));
                    None
                }
                Err(blaze_sit::Error::Unreadable(kind)) => return Err(OpenError::Io(kind.into())),
                Err(other) => return Err(OpenError::Unsupported(other.to_string())),
            };
            held = Some(Arc::new(inside.data));
            archive
        } else {
            // A listing is many small reads, each an answer to wait for on a slow share. They end when somebody calls
            // the opening off, and what was listed until then is dropped below.
            let mut file = BufReader::new(Stops {
                inner: file,
                progress,
            });
            let listed = blaze_sit::list(&mut file, &limits);
            if cancelled() {
                return Err(OpenError::Cancelled);
            }
            match listed {
                Ok(archive) => Some(archive),
                Err(blaze_sit::Error::NotStuffIt) => {
                    return Err(OpenError::Corrupt("This isn't a StuffIt archive.".into()))
                }
                Err(blaze_sit::Error::Unreadable(kind)) => return Err(OpenError::Io(kind.into())),
                Err(other) => return Err(OpenError::Unsupported(other.to_string())),
            }
        };
        if cancelled() {
            return Err(OpenError::Cancelled);
        }
        Self::of(path, held, archive, lone, &is_supported, limits, &cancelled)
    }

    /// The playlist of what was listed: which entries are files to show, and what they're called.
    fn of(
        path: PathBuf,
        held: Option<Arc<Vec<u8>>>,
        archive: Option<Archive>,
        lone: Option<(String, [u8; 4])>,
        is_supported: &impl Fn(&str) -> bool,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, OpenError> {
        let mut files: Vec<SitFile> = Vec::new();
        let mut only_resources = 0usize;
        if let Some((name, kind)) = lone {
            let size = held.as_ref().map_or(0, |bytes| bytes.len() as u64);
            files.push(SitFile {
                name: by_type(name, blaze_oldmac::ending_of_type(kind), is_supported),
                size,
                from: From::Held,
            });
        }
        if let Some(archive) = &archive {
            // Each file is named with all its folders, so a file that takes a hundred bytes in the archive can take
            // thousands here. All names together have the limit that a tar's have.
            let most_names = crate::tar_source::OpenLimits::default().max_name_bytes;
            let mut names = 0u64;
            for (i, entry) in archive.entries.iter().enumerate() {
                // A long list is long work, and somebody may have gone on.
                if i % 1024 == 0 && cancelled() {
                    return Err(OpenError::Cancelled);
                }
                if entry.is_folder {
                    continue;
                }
                if entry.data.is_empty() {
                    only_resources += usize::from(!entry.resource.is_empty());
                    continue;
                }
                let mut parts: Vec<String> = archive.folders_of(i).into_iter().map(part).collect();
                parts.push(part(&entry.name));
                let name = parts.join("/");
                if !crate::tar_source::sane_name(&name) {
                    continue;
                }
                names += name.len() as u64;
                if names > most_names {
                    return Err(OpenError::Corrupt(
                        "the archive has too many entries".into(),
                    ));
                }
                files.push(SitFile {
                    name: by_type(name, entry.ending_by_type(), is_supported),
                    size: entry.data.unpacked,
                    from: From::Fork(entry.data),
                });
            }
        }
        if files.is_empty() && only_resources > 0 {
            return Err(OpenError::Unsupported(ONLY_RESOURCES.into()));
        }
        if cancelled() {
            return Err(OpenError::Cancelled);
        }
        files.sort_by(|a, b| crate::order::entry_cmp(&a.name, &b.name));
        // The last of two with one name, as for the other archives. On a Mac two files in a folder can't have one.
        // The order keeps equal names as they were listed, so the later one is moved into the place that stays.
        files.dedup_by(|later, kept| {
            let same = later.name == kept.name;
            if same {
                std::mem::swap(later, kept);
            }
            same
        });
        // An entry that's larger than its kind can be is passed over, as in every archive: it could never be shown, and
        // a few bytes mustn't get a gigabyte unpacked to find that out.
        let fits =
            |file: &SitFile| file.size <= crate::entry_ceiling(&file.name).min(limits.max_unpacked);
        let items = (0..files.len())
            .filter(|&j| crate::archive_item(&files[j].name, is_supported) && fits(&files[j]))
            .collect();
        Ok(Self {
            path,
            held,
            archive,
            files,
            items,
            limits,
            passwords: Default::default(),
            shared: Default::default(),
        })
    }

    fn read(&self, file: &SitFile) -> io::Result<Vec<u8>> {
        let fork = match &file.from {
            From::Held => return Ok(self.held.as_deref().cloned().unwrap_or_default()),
            From::Fork(fork) => fork,
        };
        let archive = self.archive.as_ref().ok_or_else(out_of_range)?;
        fork.can_be_read(&self.limits).map_err(io_of)?;
        let unpacked = match &self.held {
            Some(bytes) => {
                blaze_sit::read(&mut Cursor::new(&bytes[..]), archive, fork, &self.limits)
            }
            None => blaze_sit::read(
                &mut BufReader::new(File::open(&self.path)?),
                archive,
                fork,
                &self.limits,
            ),
        }
        .map_err(io_of)?;
        match unpacked.whole {
            true => Ok(unpacked.bytes),
            // What came out isn't what went in, and a picture of it would be of something else.
            false => Err(io_of(Why::Damaged("its sum doesn't match"))),
        }
    }

    /// The beginning of a file. One that's stored as it is needs no more than that read from the disk.
    fn beginning(&self, file: &SitFile, most: usize) -> io::Result<Vec<u8>> {
        if let (From::Fork(fork), None, Some(archive)) = (&file.from, &self.held, &self.archive) {
            if fork.method == 0 && !fork.locked {
                let mut from = File::open(&self.path)?;
                from.seek(SeekFrom::Start(archive.start.saturating_add(fork.offset)))?;
                let mut bytes = Vec::new();
                from.take(fork.packed.min(most as u64))
                    .read_to_end(&mut bytes)?;
                return Ok(bytes);
            }
        }
        let mut bytes = self.read(file)?;
        bytes.truncate(most);
        Ok(bytes)
    }
}

/// Reads that end once somebody has called the opening off.
struct Stops<'a, R> {
    inner: R,
    progress: Option<&'a OpenProgress>,
}

impl<R: Read> Read for Stops<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.progress.is_some_and(|p| p.is_cancelled()) {
            return Err(io::Error::other("the opening was called off"));
        }
        self.inner.read(buffer)
    }
}

impl<R: Seek> Seek for Stops<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

fn read_up_to(file: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

impl ItemSource for SitSource {
    fn document_passwords(
        &self,
    ) -> Option<&std::sync::OnceLock<Arc<dyn crate::DocumentPasswords>>> {
        Some(&self.passwords)
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn name(&self, i: usize) -> &str {
        self.items
            .get(i)
            .map_or("", |&j| self.files[j].name.as_str())
    }

    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        let &j = self.items.get(i).ok_or_else(out_of_range)?;
        self.read(&self.files[j])
    }

    /// Only what was inside BinHex.
    fn in_ram(&self, _i: usize) -> bool {
        self.held.is_some()
    }

    fn bytes_prefix(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        let &j = self.items.get(i).ok_or_else(out_of_range)?;
        self.beginning(&self.files[j], max)
    }

    fn shared_bytes(&self, i: usize) -> io::Result<Arc<Vec<u8>>> {
        let &j = self.items.get(i).ok_or_else(out_of_range)?;
        self.shared.get(i, || self.read(&self.files[j]))
    }

    fn size_hint(&self, i: usize) -> Option<u64> {
        self.items.get(i).map(|&j| self.files[j].size)
    }

    /// Every file in the archive, as for ZIP and plain tar: the listing is the archive's own.
    fn sibling_names(&self, i: usize) -> Vec<String> {
        if i >= self.items.len() {
            return Vec::new();
        }
        self.files.iter().map(|f| f.name.clone()).collect()
    }
}

/// For the fuzzer (`fuzz_targets/sit_open.rs`): any bytes as an archive, opened as the app opens one and every item
/// read. The budget is what counts here, as it's this door that sets it.
pub mod fuzz {
    use super::*;

    const BUDGET: u64 = 1 << 20;

    pub fn sit_open(data: &[u8]) {
        let limits = Limits {
            max_entries: 4096,
            max_depth: 32,
            max_packed: BUDGET,
            max_unpacked: BUDGET,
        };
        let all = |_: &str| true;
        let (mut held, mut lone) = (Some(Arc::new(data.to_vec())), None);
        let archive = if blaze_sit::is_binhex(&data[..data.len().min(8192)]) {
            let Ok(inside) = blaze_sit::from_binhex(data, BUDGET) else {
                return;
            };
            assert!(inside.data.len() as u64 <= BUDGET);
            let archive = match blaze_sit::list_unwrapped(&inside, &limits) {
                Ok(archive) => Some(archive),
                Err(blaze_sit::Error::NotStuffIt) => {
                    lone = Some((lone_name(&inside.name), inside.kind));
                    None
                }
                Err(_) => return,
            };
            held = Some(Arc::new(inside.data));
            archive
        } else {
            match blaze_sit::list(&mut Cursor::new(data), &limits) {
                Ok(archive) => Some(archive),
                Err(_) => return,
            }
        };
        let never = || false;
        let Ok(source) = SitSource::of(PathBuf::new(), held, archive, lone, &all, limits, &never)
        else {
            return;
        };
        for i in 0..source.len() {
            let name = source.name(i);
            assert!(crate::tar_source::sane_name(name), "{name:?}");
            if let Ok(bytes) = source.bytes(i) {
                assert!(bytes.len() as u64 <= BUDGET);
                assert_eq!(Some(bytes.len() as u64), source.size_hint(i));
            }
            if let Ok(beginning) = source.bytes_prefix(i, 64) {
                assert!(beginning.len() <= 64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // From Rach's `make-sit.py`: small archives made for tests, each file in them a notebook's page of 209 bytes.
    const FOLDERS: &[u8] = include_bytes!("../tests/fixtures/stuffit/folders.sit");
    const MAC_NAMES: &[u8] = include_bytes!("../tests/fixtures/stuffit/mac-names.sit");
    const CLIMBING: &[u8] = include_bytes!("../tests/fixtures/stuffit/names-that-climb.sit");
    const IN_MACBINARY: &[u8] = include_bytes!("../tests/fixtures/stuffit/wrapped.sit.bin");
    const LOCKED: &[u8] = include_bytes!("../tests/fixtures/stuffit/says-locked.sit");
    const ONLY_A_RESOURCE_FORK: &[u8] =
        include_bytes!("../tests/fixtures/stuffit/resource-only.sit");
    /// 300,000 noughts as a text, `Blank` of the type `TEXT`, as the Mac's own `binhex` wrote it: BinHex packs runs, so
    /// 4,867 bytes of text hold sixty times as much.
    const BLANK_IN_BINHEX: &[u8] = include_bytes!("../tests/fixtures/stuffit/blank.hqx");
    /// A sound of the old system, which is nothing but a resource fork, as the Mac's own `binhex` wrote it.
    const ONLY_A_RESOURCE_FORK_IN_BINHEX: &str = "(This file must be converted with BinHex 4.0)\n\
        :\"N0SD@ePF`\"cCQPXE@pfF`#3#55VfJ#3\"!%!N!-\"&!#3!a3!N!-b!*!8[-!!:\n";
    /// One picture of one dot, with the type `GIFf` and no ending: what `sit` below makes, as a file for the tests of
    /// other crates.
    const A_DOT: &[u8] = include_bytes!("../tests/fixtures/stuffit/a-dot.sit");
    /// `folders.sit` as the Mac's own `binhex` wrote it.
    const FOLDERS_IN_BINHEX: &[u8] = include_bytes!("../tests/fixtures/stuffit/folders.sit.hqx");
    /// A picture of one dot, with the type `GIFf` and no ending, as the Mac's own `binhex` wrote it.
    const A_DOT_IN_BINHEX: &str = "(This file must be converted with BinHex 4.0)\n\
        :!d4[G!\"(58CQEfGXC3#3\"5-!N!5QaNG*4MJjB3%!!3#!!!$r!!$rN!-X!*!%!3!\n\
        \"!!!#!N3\"!$ZD5!!!:\n";
    const DOT: [u8; 35] = [
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0x80, 0, 0, 0xFF, 0, 0, 0xFF, 0xFF, 0xFF,
        0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];

    fn sum(bytes: &[u8]) -> u16 {
        bytes.iter().fold(0u16, |mut sum, &byte| {
            sum ^= u16::from(byte);
            for _ in 0..8 {
                sum = if sum & 1 != 0 {
                    sum >> 1 ^ 0xA001
                } else {
                    sum >> 1
                };
            }
            sum
        })
    }

    enum Made<'a> {
        File {
            name: &'a [u8],
            kind: &'a [u8; 4],
            data: &'a [u8],
            resource: &'a [u8],
            method: u8,
        },
        Open(&'a [u8]),
        Close,
    }

    fn file<'a>(name: &'a [u8], kind: &'a [u8; 4], data: &'a [u8]) -> Made<'a> {
        Made::File {
            name,
            kind,
            data,
            resource: b"",
            method: 0,
        }
    }

    /// An archive of the older kind, with everything stored as it is.
    fn sit(entries: &[Made]) -> Vec<u8> {
        let mut body = Vec::new();
        for entry in entries {
            // What the header begins with, and what's in it.
            type Parts<'a> = ([u8; 2], &'a [u8], &'a [u8; 4], [&'a [u8]; 2]);
            let (first, name, kind, [data, resource]): Parts = match entry {
                Made::File {
                    name,
                    kind,
                    data,
                    resource,
                    method,
                } => ([0, *method], name, kind, [data, resource]),
                Made::Open(name) => ([32, 32], name, b"\0\0\0\0", [b"", b""]),
                Made::Close => ([33, 33], b"", b"\0\0\0\0", [b"", b""]),
            };
            let mut header = vec![0u8; 112];
            header[..2].copy_from_slice(&first);
            header[2] = name.len() as u8;
            header[3..3 + name.len()].copy_from_slice(name);
            header[66..70].copy_from_slice(kind);
            header[70..74].copy_from_slice(b"ttxt");
            header[84..88].copy_from_slice(&(resource.len() as u32).to_be_bytes());
            header[88..92].copy_from_slice(&(data.len() as u32).to_be_bytes());
            header[92..96].copy_from_slice(&(resource.len() as u32).to_be_bytes());
            header[96..100].copy_from_slice(&(data.len() as u32).to_be_bytes());
            header[100..102].copy_from_slice(&sum(resource).to_be_bytes());
            header[102..104].copy_from_slice(&sum(data).to_be_bytes());
            let own = sum(&header[..110]);
            header[110..].copy_from_slice(&own.to_be_bytes());
            body.extend(header);
            body.extend_from_slice(resource);
            body.extend_from_slice(data);
        }
        let mut archive = b"SIT!".to_vec();
        archive.extend((entries.len() as u16).to_be_bytes());
        archive.extend((22 + body.len() as u32).to_be_bytes());
        archive.extend(b"rLau\x01\0\0\0\0\0\0\0");
        archive.extend(body);
        archive
    }

    fn known(ending: &str) -> bool {
        matches!(ending, "jpg" | "gif" | "txt" | "pict")
    }

    /// The archive as a file, opened with a budget of a megabyte.
    fn opened(name: &str, bytes: &[u8]) -> (tempfile::TempDir, Result<SitSource, OpenError>) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let source = SitSource::open(path, known, None, 1 << 20);
        (folder, source)
    }

    fn names(source: &SitSource) -> Vec<&str> {
        (0..source.len()).map(|i| source.name(i)).collect()
    }

    #[test]
    fn a_stuffit_archive_is_a_playlist_of_its_files() {
        let (_folder, source) = opened("Notebook.sit", FOLDERS);
        let source = source.unwrap();
        // Pages of text with the type `TEXT` and no ending, in folders: each is what its type says.
        assert_eq!(
            names(&source),
            [
                "Cover.txt",
                "Notebook/Page 1.txt",
                "Notebook/Loose pages/Page 2.txt"
            ]
        );
        assert_eq!(source.decode_name(0), None);
        assert_eq!(source.size_hint(0), Some(209));
        assert!(!source.in_ram(0));
        assert!(source
            .container()
            .is_some_and(|path| path.ends_with("Notebook.sit")));
        // Stored, and packed in two ways: the same page comes out of each.
        let cover = source.bytes(0).unwrap();
        assert_eq!(cover.len(), 209);
        assert_eq!(source.bytes(1).unwrap(), cover);
        assert_eq!(source.bytes(2).unwrap(), cover);
        assert_eq!(source.bytes_prefix(0, 20).unwrap(), &cover[..20]);
        assert_eq!(source.bytes_prefix(2, 20).unwrap(), &cover[..20]);
        assert_eq!(*source.shared_bytes(1).unwrap(), cover);
        assert!(source.bytes(3).is_err());
        assert_eq!(source.sibling_names(0).len(), 3);
        // The same archive inside MacBinary, which is how most of them are, whatever they're called.
        let (_folder, wrapped) = opened("Notebook.sit", IN_MACBINARY);
        let wrapped = wrapped.unwrap();
        assert_eq!(names(&wrapped), names(&source));
        assert_eq!(wrapped.bytes(2).unwrap(), cover);
    }

    /// The name says what a file is, and where it says nothing that Blaze knows, the Mac's type does. What neither says
    /// is no item, and neither is a file that has only a resource fork.
    #[test]
    fn the_name_or_the_type_says_what_a_file_is() {
        let archive = sit(&[
            Made::Open(b"Trip"),
            file(b"one.jpg", b"????", b"a picture by its name"),
            file(b"Sunset", b"PICT", b"a picture by its type"),
            file(b"two.JPG", b"TEXT", b"the name is believed first"),
            file(b"Settings", b"pref", b"nobody knows what this is"),
            file(
                b"notes.xyz",
                b"TEXT",
                b"an ending that Blaze doesn't know, and a type it does",
            ),
            Made::File {
                name: b"Icon\r",
                kind: b"icon",
                data: b"",
                resource: b"only this",
                method: 0,
            },
            Made::Close,
            file(b"._one.jpg", b"JPEG", b"what a Mac leaves beside a file"),
        ]);
        let (_folder, source) = opened("Trip.sea", &archive);
        let source = source.unwrap();
        assert_eq!(
            names(&source),
            [
                "Trip/notes.xyz.txt",
                "Trip/one.jpg",
                "Trip/Sunset.pict",
                "Trip/two.JPG"
            ]
        );
        // The name is the whole answer: nothing else is asked what to decode it as.
        assert!((0..4).all(|i| source.decode_name(i).is_none()));
        assert_eq!(source.bytes(2).unwrap(), b"a picture by its type");
        // All files with a data fork are listed for whoever asks what's in the archive, items or not.
        assert_eq!(source.listed().count(), 6);
    }

    /// A `/` in a Mac's file name is part of the name. It becomes `:`, and only the archive's own folders are folders.
    /// Names that mean something to other programs get a sign, and nothing is left out or doubled.
    #[test]
    fn no_name_opens_a_folder_or_climbs_out_of_one() {
        let (_folder, source) = opened("names.sit", CLIMBING);
        let source = source.unwrap();
        let all = names(&source);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(
            all.iter()
                .all(|name| !name.contains('/') && !name.contains('\0')),
            "{all:?}"
        );
        assert!(
            all.contains(&"..:..:climbed.txt")
                && all.contains(&":tmp:climbed.txt")
                && all.contains(&".._.txt"),
            "{all:?}"
        );
        let (_folder, source) = opened("mac.sit", MAC_NAMES);
        let source = source.unwrap();
        assert!(
            names(&source).contains(&"a:b in the name.txt"),
            "{:?}",
            names(&source)
        );
        assert!(names(&source).contains(&"Café ƒ.txt"));
        // Two that have the same name once the `/` is gone: the last one, as for two of one name in any archive.
        let archive = sit(&[
            file(b"a/b.txt", b"TEXT", b"first"),
            file(b"a:b.txt", b"TEXT", b"second"),
            Made::Open(b"a"),
            file(b"b.txt", b"TEXT", b"in a real folder"),
            Made::Close,
        ]);
        let (_folder, source) = opened("same.sit", &archive);
        let source = source.unwrap();
        assert_eq!(names(&source), ["a:b.txt", "a/b.txt"]);
        assert_eq!(source.bytes(0).unwrap(), b"second");
        assert_eq!(source.bytes(1).unwrap(), b"in a real folder");
    }

    /// What can't be read is an item all the same, and says why in one sentence. Nothing of it is read for that.
    #[test]
    fn what_cant_be_read_says_why() {
        let (_folder, source) = opened("locked.sit", LOCKED);
        let source = source.unwrap();
        assert_eq!(source.len(), 1);
        let why = source.bytes(0).unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            why.to_string(),
            "This file is locked with a password, and Blaze doesn't open locked StuffIt archives."
        );
        let archive = sit(&[
            Made::File {
                name: b"installer.jpg",
                kind: b"JPEG",
                data: b"whatever",
                resource: b"",
                method: 14,
            },
            file(b"large.jpg", b"JPEG", &[7u8; 5000]),
            file(b"fine.jpg", b"JPEG", b"fine"),
        ]);
        let mut changed = archive.clone();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("three.sit");
        std::fs::write(&path, &changed).unwrap();
        // With room for 4,000 bytes in one entry.
        let source = SitSource::open(&path, known, None, 4000).unwrap();
        // The one that's larger than an entry may be is passed over, as in every archive.
        assert_eq!(names(&source), ["fine.jpg", "installer.jpg"]);
        let damaged = source.bytes(0).unwrap_err();
        assert_eq!(damaged.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            damaged.to_string(),
            "This file is damaged in its archive: its sum doesn't match."
        );
        let method = source.bytes(1).unwrap_err();
        assert_eq!(method.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            method.to_string(),
            "This file is packed in a way that Blaze doesn't read (StuffIt's method 14)."
        );
        assert!(source.bytes(2).is_err());
        assert_eq!(
            source.listed().count(),
            3,
            "it's still there for whoever asks what's in the archive"
        );
        // A beginning costs no more than itself where the file is stored as it is.
        let source = SitSource::open(&path, known, None, 1 << 20).unwrap();
        assert_eq!(names(&source), ["fine.jpg", "installer.jpg", "large.jpg"]);
        assert_eq!(source.bytes_prefix(2, 16).unwrap(), [7u8; 16]);
        assert_eq!(source.bytes(2).unwrap().len(), 5000);
    }

    /// A header of a few bytes can say that its file is as large as it likes. What a kind of file can't be, it isn't:
    /// a piece for a text screen has 16 megabytes at most, any entry of a StuffIt archive 256.
    #[test]
    fn an_entry_is_no_larger_than_its_kind_can_be() {
        let claims = |name: &[u8], size: u32| {
            let mut archive = sit(&[file(name, b"????", b"a few bytes")]);
            archive[22 + 88..22 + 92].copy_from_slice(&size.to_be_bytes());
            archive
        };
        let folder = tempfile::tempdir().unwrap();
        let open = |name: &str, bytes: &[u8], budget: u64| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            SitSource::open(
                path,
                |ending: &str| matches!(ending, "jpg" | "ans"),
                None,
                budget,
            )
            .unwrap()
        };
        let all = u64::MAX;
        assert_eq!(open("a.sit", &claims(b"art.ans", 16 << 20), all).len(), 1);
        assert_eq!(
            open("b.sit", &claims(b"art.ans", (16 << 20) + 1), all).len(),
            0
        );
        assert_eq!(
            open("c.sit", &claims(b"photo.jpg", 256 << 20), all).len(),
            1
        );
        assert_eq!(
            open("d.sit", &claims(b"photo.jpg", (256 << 20) + 1), all).len(),
            0
        );
        // And never more than the budget, whatever the kind.
        assert_eq!(open("e.sit", &claims(b"photo.jpg", 5000), 4999).len(), 0);
        // One that's within its ceiling and isn't what it says comes out as damaged, with nothing of that size made.
        let source = open("f.sit", &claims(b"photo.jpg", 256 << 20), all);
        assert_eq!(
            source.bytes(0).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn what_isnt_an_archive_to_show_says_so() {
        let (_folder, only) = opened("fonts.sit", ONLY_A_RESOURCE_FORK);
        assert!(matches!(only, Err(OpenError::Unsupported(why)) if why == ONLY_RESOURCES));
        let (_folder, nothing) = opened(
            "nothing.sit",
            b"This is a letter, and somebody called it .sit.",
        );
        assert!(matches!(nothing, Err(OpenError::Corrupt(_))));
        // Another packer of the time, as a `.sea` usually is.
        let mut compact = vec![1, 1, 0x3E, 0xD4, 0, 0, 0, 30];
        compact.resize(60, 7);
        let (_folder, other) = opened("old.sea", &compact);
        assert!(
            matches!(other, Err(OpenError::Unsupported(why)) if why == "This is a Compact Pro archive, which Blaze doesn't read.")
        );
        let (_folder, empty) = opened("empty.sit", &sit(&[]));
        assert_eq!(empty.unwrap().len(), 0);
    }

    /// BinHex is unwrapped into memory. An archive inside is the archive, and one plain file is an archive of one.
    #[test]
    fn what_is_inside_binhex_is_opened() {
        let (_folder, source) = opened("Notebook.sit.hqx", FOLDERS_IN_BINHEX);
        let source = source.unwrap();
        assert_eq!(
            names(&source),
            [
                "Cover.txt",
                "Notebook/Page 1.txt",
                "Notebook/Loose pages/Page 2.txt"
            ]
        );
        assert!(source.in_ram(0));
        assert_eq!(source.bytes(2).unwrap().len(), 209);
        assert_eq!(source.bytes(2).unwrap(), source.bytes(0).unwrap());
        // One picture that somebody mailed: its name and its type are in BinHex's own header.
        let (_folder, dot) = opened("Dot.hqx", A_DOT_IN_BINHEX.as_bytes());
        let dot = dot.unwrap();
        assert_eq!(names(&dot), ["Dot.gif"]);
        assert_eq!(dot.bytes(0).unwrap(), DOT);
        assert_eq!(dot.bytes_prefix(0, 6).unwrap(), b"GIF89a");
        assert_eq!(dot.size_hint(0), Some(35));
        // More than the budget allows is refused before anything is unwrapped, and a file that breaks off says so.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Notebook.sit.hqx");
        std::fs::write(&path, FOLDERS_IN_BINHEX).unwrap();
        assert!(matches!(
            SitSource::open(&path, known, None, 100),
            Err(OpenError::TooLarge { .. })
        ));
        let (_folder, cut) = opened("cut.hqx", &FOLDERS_IN_BINHEX[..600]);
        assert!(matches!(cut, Err(OpenError::Corrupt(_))));
    }

    /// Whoever lists an archive without opening it gets the names that the viewer has once it's open: Browse matches
    /// its rows to the viewer's items by them. So a file that's known by its type is listed with the type's ending too.
    #[test]
    fn what_is_listed_has_the_items_names() {
        let trip = sit(&[
            Made::Open(b"Trip"),
            file(b"one.jpg", b"????", b"by its name"),
            file(b"Sunset", b"PICT", b"by its type"),
            file(b"two.JPG", b"TEXT", b"the name first"),
            file(b"Settings", b"pref", b"nobody knows"),
            Made::Close,
        ]);
        let folder = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("trip.sit", &trip[..]),
            ("pages.sit", FOLDERS),
            ("names.sit", CLIMBING),
            ("pages.sit.hqx", FOLDERS_IN_BINHEX),
            ("Dot.hqx", A_DOT_IN_BINHEX.as_bytes()),
        ] {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let source = SitSource::open(&path, known, None, 1 << 20).unwrap();
            let listed = crate::contents::contents(
                &path,
                crate::ArchiveKind::StuffIt,
                &known,
                &OpenProgress::new(),
            );
            let listed: Vec<String> = listed.unwrap().into_iter().map(|f| f.name).collect();
            for item in names(&source) {
                assert!(
                    listed.iter().any(|l| l == item),
                    "{name}: {item:?} isn't in {listed:?}"
                );
            }
            assert!(listed.len() >= source.len());
        }
        let path = folder.path().join("trip.sit");
        let listed = crate::contents::contents(
            &path,
            crate::ArchiveKind::StuffIt,
            &known,
            &OpenProgress::new(),
        );
        let listed: Vec<String> = listed.unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(
            listed,
            [
                "Trip/one.jpg",
                "Trip/Settings",
                "Trip/Sunset.pict",
                "Trip/two.JPG"
            ]
        );
    }

    /// What was inside BinHex stays in memory, and the text it came from is there too while it's unwrapped. Both count
    /// against the budget, which is what may be in memory. BinHex packs runs, so what comes out is counted as it comes.
    #[test]
    fn what_binhex_takes_counts_against_the_budget() {
        let folder = tempfile::tempdir().unwrap();
        let open = |name: &str, bytes: &[u8], budget: u64| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            SitSource::open(path, known, None, budget)
        };
        // 1,281 bytes of text hold an archive of 1,566.
        let (text, inside) = (FOLDERS_IN_BINHEX.len() as u64, FOLDERS.len() as u64);
        assert_eq!(
            open("a.hqx", FOLDERS_IN_BINHEX, text + inside)
                .unwrap()
                .len(),
            3
        );
        let short = open("a.hqx", FOLDERS_IN_BINHEX, text + inside - 1);
        assert!(
            matches!(short, Err(OpenError::TooLarge { needed, budget }) if needed == text + inside && budget == text + inside - 1)
        );
        // Less than the text itself: nothing is read.
        assert!(
            matches!(open("a.hqx", FOLDERS_IN_BINHEX, text - 1), Err(OpenError::TooLarge { needed, .. }) if needed == text)
        );
        // A little text that holds a lot.
        let text = BLANK_IN_BINHEX.len() as u64;
        let blank = open("b.hqx", BLANK_IN_BINHEX, text + 300_000).unwrap();
        assert_eq!(
            (blank.name(0), blank.size_hint(0)),
            ("Blank.txt", Some(300_000))
        );
        assert_eq!(blank.bytes(0).unwrap(), vec![0u8; 300_000]);
        let short = open("b.hqx", BLANK_IN_BINHEX, 300_000);
        assert!(
            matches!(short, Err(OpenError::TooLarge { needed, .. }) if needed == text + 300_000)
        );
    }

    /// One file inside BinHex that has nothing but a resource fork says what an archive of such files says, of one file.
    #[test]
    fn a_resource_fork_alone_inside_binhex_says_so() {
        let (_folder, sound) = opened("Chimes.hqx", ONLY_A_RESOURCE_FORK_IN_BINHEX.as_bytes());
        assert!(matches!(sound, Err(OpenError::Unsupported(why)) if why == ONLY_A_RESOURCE));
        // The words themselves, so that nobody changes them by the way: they're the owner's.
        assert_eq!(
            ONLY_RESOURCES,
            "Blaze can't show these files. They're in a format that only old Macs used, such as icons or fonts."
        );
        assert_eq!(
            ONLY_A_RESOURCE,
            "Blaze can't show this file. It's in a format that only old Macs used, such as an icon or a font."
        );
    }

    /// An opening that somebody has called off reads nothing more: on a slow share a listing is many small reads.
    #[test]
    fn an_opening_that_is_called_off_stops_reading() {
        let progress = OpenProgress::new();
        let mut reads = Stops {
            inner: Cursor::new(FOLDERS),
            progress: Some(&progress),
        };
        let mut some = [0u8; 16];
        assert_eq!(reads.read(&mut some).unwrap(), 16);
        progress.request_cancel();
        assert!(reads.read(&mut some).is_err());
        for (name, bytes) in [("a.sit", FOLDERS), ("a.hqx", FOLDERS_IN_BINHEX)] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let opened = SitSource::open(path, known, Some(&progress), 1 << 20);
            assert!(matches!(opened, Err(OpenError::Cancelled)), "{name}");
        }
    }

    #[test]
    fn the_fixture_with_a_picture_is_what_the_tests_make() {
        assert_eq!(A_DOT, sit(&[file(b"Dot", b"GIFf", &DOT)]));
        let (_folder, source) = opened("Dot.sit", A_DOT);
        let source = source.unwrap();
        assert_eq!(names(&source), ["Dot.gif"]);
        assert_eq!(source.bytes(0).unwrap(), DOT);
    }

    #[test]
    fn the_endings_of_stuffit_are_archives() {
        for name in [
            "Trip.sit",
            "Trip.SIT",
            "Installer.sea",
            "mail.hqx",
            "Trip.sit.hqx",
        ] {
            assert_eq!(
                crate::archive_kind(Path::new(name)),
                Some(crate::ArchiveKind::StuffIt),
                "{name}"
            );
        }
        assert_eq!(crate::ArchiveKind::StuffIt.title(), "StuffIt Archive");
        // A `.hqx` is a BinHex file, whatever is in it. Nothing else is one by its name.
        let stuffit = crate::ArchiveKind::StuffIt;
        assert_eq!(stuffit.title_at(Path::new("Postcard.hqx")), "BinHex File");
        assert_eq!(stuffit.title_at(Path::new("Trip.SIT.HQX")), "BinHex File");
        assert_eq!(stuffit.title_at(Path::new("Trip.sit")), "StuffIt Archive");
        assert_eq!(stuffit.title_at(Path::new("Trip")), "StuffIt Archive");
        assert_eq!(
            crate::ArchiveKind::Zip.title_at(Path::new("odd.hqx")),
            "ZIP Archive"
        );
        assert!(crate::ArchiveKind::StuffIt.has_contents());
    }

    /// Asking what's in an archive reads no fork: it works with everything after the headers cut away.
    #[test]
    fn listing_reads_no_fork() {
        let archive = sit(&[
            file(b"one.jpg", b"JPEG", &[1u8; 3000]),
            file(b"two.jpg", b"JPEG", &[2u8; 3000]),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("two.sit");
        // The second file's bytes aren't there at all.
        std::fs::write(&path, &archive[..archive.len() - 2990]).unwrap();
        let listed = crate::contents::contents(
            &path,
            crate::ArchiveKind::StuffIt,
            &known,
            &OpenProgress::new(),
        );
        // It ends early, and says what it has.
        let listed = listed.unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|f| (f.name.as_str(), f.size))
                .collect::<Vec<_>>(),
            [("one.jpg", 3000)]
        );
        std::fs::write(&path, &archive).unwrap();
        let listed = crate::contents::contents(
            &path,
            crate::ArchiveKind::StuffIt,
            &known,
            &OpenProgress::new(),
        )
        .unwrap();
        assert_eq!(listed.len(), 2);
    }

    /// The fork of the second review's archive: 223 bytes in StuffIt's slowest packing that unpack to 128 MB, in
    /// blocks of 16 MB that are each two long runs. Made by `two_runs` in `blaze-sit`'s tests.
    const A_FORK_OF_TWO_RUNS: &[u8] = include_bytes!("../tests/fixtures/stuffit/two-runs.method15");

    /// A classic archive of pictures that are each `packed`, in method `method`, and say they unpack to `says`.
    fn archive_of(count: u8, method: u8, packed: &[u8], says: u32) -> Vec<u8> {
        let mut file = b"SIT!".to_vec();
        file.extend([0, count]);
        file.extend((22 + u32::from(count) * (112 + packed.len() as u32)).to_be_bytes());
        file.extend(b"rLau\x01\0\0\0\0\0\0\0");
        for n in 0..count {
            let mut header = vec![0u8; 112];
            header[1] = method;
            let name = format!("{n}.jpg");
            header[2] = name.len() as u8;
            header[3..3 + name.len()].copy_from_slice(name.as_bytes());
            header[88..92].copy_from_slice(&says.to_be_bytes());
            header[96..100].copy_from_slice(&(packed.len() as u32).to_be_bytes());
            file.extend(header);
            file.extend(packed);
        }
        file
    }

    /// The second review's archive: 3 KB with ten pictures of 223 packed bytes that each say 128 MB, and gave it
    /// after 13 s. Their blocks have 16 MB, where StuffIt wrote 512 KB, and a byte in such a block takes nine times as
    /// long: it counts for 32, and one such block is more than a whole file may ask for.
    #[test]
    fn a_few_packed_bytes_cant_keep_a_worker_for_long() {
        let packed = A_FORK_OF_TWO_RUNS;
        assert_eq!(packed.len(), 223);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.sit");
        // What it says it has, and what comes of reading it: too large for 128 and 16 MB, and for 2 MB damaged, as
        // its first block alone has more than that.
        for (says, kind) in [
            (128u32 << 20, io::ErrorKind::OutOfMemory),
            (16 << 20, io::ErrorKind::OutOfMemory),
            (2 << 20, io::ErrorKind::InvalidData),
        ] {
            let file = archive_of(10, 15, packed, says);
            assert!(file.len() < 4000);
            std::fs::write(&path, &file).unwrap();
            let source = SitSource::open(&path, known, None, 4 << 30).unwrap();
            // The pictures are there, each with its size as it says it.
            assert_eq!(
                (source.len(), source.size_hint(0)),
                (10, Some(u64::from(says)))
            );
            let began = std::time::Instant::now();
            let why = source.bytes(0).unwrap_err();
            assert_eq!(why.kind(), kind, "{says}: {why}");
            // It ends before the part that takes the time. (16 MB of it took two seconds.)
            assert!(
                began.elapsed().as_millis() < 500,
                "{says}: {:?}",
                began.elapsed()
            );
        }
    }

    /// An entry of a StuffIt archive may unpack to 256 MB, a quarter of what the other archives allow.
    #[test]
    fn an_entry_of_a_stuffit_archive_has_a_ceiling_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.sit");
        let packed = vec![7u8; 200_000];
        for (says, listed) in [(256u32 << 20, 1), ((256 << 20) + 1, 0), (1 << 30, 0)] {
            std::fs::write(&path, archive_of(1, 13, &packed, says)).unwrap();
            let source = SitSource::open(&path, known, None, 4 << 30).unwrap();
            assert_eq!(source.len(), listed, "{says}");
        }
    }

    /// The second review's archive: 21 folders in each other, each with a name of 63 letters that take three bytes
    /// each, and in the innermost as many files of one byte as `bytes` has room for. A file costs 113 bytes in the
    /// archive and 4,000 as a name with its folders.
    fn deep(bytes: usize) -> Vec<u8> {
        let header = |first: [u8; 2], name: &[u8], size: u32| {
            let mut header = vec![0u8; 112];
            header[..2].copy_from_slice(&first);
            header[2] = name.len() as u8;
            header[3..3 + name.len()].copy_from_slice(name);
            header[88..92].copy_from_slice(&size.to_be_bytes());
            header[96..100].copy_from_slice(&size.to_be_bytes());
            header
        };
        let mut body = Vec::new();
        for _ in 0..21 {
            body.extend(header([32, 32], &[0xF0; 63], 0));
        }
        let mut n = 0u32;
        while body.len() < bytes {
            body.extend(header([0, 0], format!("{n:x}.jpg").as_bytes(), 1));
            body.push(1);
            n += 1;
        }
        for _ in 0..21 {
            body.extend(header([33, 33], b"", 0));
        }
        let mut all = b"SIT!\0\x01".to_vec();
        all.extend((22 + body.len() as u32).to_be_bytes());
        all.extend(b"rLau\x01\0\0\0\0\0\0\0");
        all.extend(body);
        all
    }

    /// All names of an archive together have a limit, as in a tar: 64 MB. The second review's archive of 2 MB has
    /// 18,539 files whose names come to 74 MB, and took 35 s and 148 MB for its card.
    #[test]
    fn all_names_together_have_a_limit() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.sit");
        std::fs::write(&path, deep(2 << 20)).unwrap();
        match SitSource::open(&path, known, None, 4 << 30) {
            Err(OpenError::Corrupt(why)) => assert_eq!(why, "the archive has too many entries"),
            Err(other) => panic!("{other}"),
            Ok(source) => panic!("{} items were listed", source.len()),
        }
        // A smaller one of the same kind has all its files, in their order.
        std::fs::write(&path, deep(300 << 10)).unwrap();
        let source = SitSource::open(&path, known, None, 4 << 30).unwrap();
        assert_eq!(source.len(), 2698);
        assert!(source.name(0).ends_with("/0.jpg") && source.name(0).len() > 3900);
        // Numbers count by their value, and these names are numbers written with letters among their digits.
        let tails: Vec<&str> = (0..4)
            .map(|i| source.name(i).rsplit('/').next().unwrap())
            .collect();
        assert_eq!(tails, ["0.jpg", "1.jpg", "1a.jpg", "1a0.jpg"]);
        let in_order = |i: usize| {
            crate::order::entry_cmp(source.name(i), source.name(i + 1)) == std::cmp::Ordering::Less
        };
        assert!((0..source.len() - 1).all(in_order));
    }

    /// Putting a long list together is long work, and it ends when somebody has gone on: asked before the first
    /// entry, at every 1,024th, and before the names are put in order.
    #[test]
    fn listing_ends_when_its_called_off() {
        let bytes = deep(300 << 10);
        let limits = Limits::default();
        let list = || blaze_sit::list(&mut Cursor::new(&bytes[..]), &limits).unwrap();
        let asked = std::cell::Cell::new(0);
        let of = |stop_at: u32| {
            asked.set(0);
            let cancelled = || {
                asked.set(asked.get() + 1);
                asked.get() >= stop_at
            };
            let limits = Limits::default();
            SitSource::of(
                "a.sit".into(),
                None,
                Some(list()),
                None,
                &known,
                limits,
                &cancelled,
            )
        };
        // 2,740 entries: asked three times on the way and once before the sorting.
        assert_eq!(of(u32::MAX).map(|source| source.len()).ok(), Some(2698));
        assert_eq!(asked.get(), 4);
        for stop_at in 1..=4 {
            assert!(
                matches!(of(stop_at), Err(OpenError::Cancelled)),
                "{stop_at}"
            );
            assert_eq!(asked.get(), stop_at);
        }
    }

    /// Of two files with one name in one folder, the later one counts, as in the other archives.
    #[test]
    fn the_later_of_two_with_one_name_counts() {
        let archive = sit(&[
            file(b"twice.jpg", b"????", b"the first"),
            file(b"once.jpg", b"????", b"another"),
            file(b"twice.jpg", b"????", b"the second, and longer"),
        ]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.sit");
        std::fs::write(&path, archive).unwrap();
        let source = SitSource::open(&path, known, None, 4 << 30).unwrap();
        assert_eq!(source.len(), 2);
        assert_eq!((source.name(0), source.name(1)), ("once.jpg", "twice.jpg"));
        assert_eq!(source.bytes(1).unwrap(), b"the second, and longer");
    }

    /// A BinHex file that holds `long` bytes, all the same: BinHex packs runs, and three megabytes of letters hold
    /// 250. A text of the old Mac's, by its type. (After the second review's proof.)
    fn binhex_of_one_byte(long: u32) -> Vec<u8> {
        const LETTERS: &[u8; 64] =
            b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
        let mut bytes = vec![1, b'a', 0];
        bytes.extend(b"TEXTttxt");
        bytes.extend([0, 0]);
        bytes.extend(long.to_be_bytes());
        bytes.extend([0; 6]);
        bytes.push(7);
        bytes.extend([0x90, 0xFF].repeat(long as usize / 254 + 2));
        let mut text = b"(This file must be converted with BinHex 4.0)\n:".to_vec();
        for three in bytes.chunks(3) {
            let n =
                three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
            text.extend((0..4).map(|i| LETTERS[(n >> (18 - 6 * i) & 63) as usize]));
        }
        text.push(b':');
        text
    }

    /// For the card of a BinHex file, what it holds has to be unwrapped, and that may take 64 MB. The second review's
    /// file of 2.5 MB holds 250 MB, and its card took 386 MB. Now such a file has a card without a list, as an
    /// archive without a table of contents has.
    #[test]
    fn a_card_doesnt_unwrap_more_than_64_megabytes() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.hqx");
        let text = binhex_of_one_byte(250_000_000);
        assert!(text.len() < 3 << 20, "{} bytes", text.len());
        std::fs::write(&path, &text).unwrap();
        let shows = |_: &str| true;
        let progress = OpenProgress::new();
        let card = || crate::contents(&path, crate::ArchiveKind::StuffIt, &shows, &progress);
        let began = std::time::Instant::now();
        assert!(matches!(card(), Err(OpenError::TooLarge { needed, .. }) if needed > 250_000_000));
        // By its header alone: nothing of it was unwrapped.
        assert!(began.elapsed().as_millis() < 500, "{:?}", began.elapsed());
        // One that holds 8 MB is listed.
        std::fs::write(&path, binhex_of_one_byte(8 << 20)).unwrap();
        let listed = card().unwrap();
        assert_eq!((listed.len(), listed[0].size), (1, 8 << 20));
    }

    /// Real archives, from a folder that `BLAZE_SIT_CORPUS` names: none are in the repository. A line for each: how
    /// many files it shows, and a sum over their names and sizes in their order, to compare before and after a change.
    #[test]
    #[ignore = "needs a folder of real StuffIt archives in BLAZE_SIT_CORPUS"]
    fn real_archives() {
        let root = std::env::var_os("BLAZE_SIT_CORPUS").expect("BLAZE_SIT_CORPUS");
        let mut files = Vec::new();
        let mut folders = vec![PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                    Ok(kind) if kind.is_file() => files.push(entry.path()),
                    _ => {}
                }
            }
        }
        files.sort();
        let (mut opened, mut shown) = (0, 0);
        for path in &files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            match SitSource::open(path, |_: &str| true, None, 1 << 30) {
                Ok(source) => {
                    let mut sum = 0xcbf2_9ce4_8422_2325u64;
                    let mut add = |bytes: &[u8]| {
                        for &byte in bytes {
                            sum = (sum ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
                        }
                    };
                    for i in 0..source.len() {
                        add(source.name(i).as_bytes());
                        add(&source.size_hint(i).unwrap_or(u64::MAX).to_le_bytes());
                    }
                    opened += 1;
                    shown += source.len();
                    println!("{name}\t{}\t{sum:016x}", source.len());
                }
                Err(why) => println!("{name}\tno\t{why}"),
            }
        }
        println!(
            "{} files: {opened} opened, {shown} items in them",
            files.len()
        );
    }
}
