//! Disc images (task #421): the files on a CD or DVD that somebody has kept as an `.iso`, or as a `.bin` with the disc's raw sectors.
//!
//! The files lie in there whole and uncompressed (ISO 9660, ECMA-119), so nothing is unpacked: an item is a few places in the image. Names come from the disc's Joliet listing if
//! it has one, since that has them as they were on Windows, else from Rock Ridge, else they're the short ones in capitals that every disc has.
//!
//! An image is as untrusted as any other download. Every place and length in it is checked against the file, folders that contain themselves are gone into once, and how much is
//! read for the listing is limited.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::tar_source::sane_name;
use crate::{
    archive_item, out_of_range, zip_dir_of, DocumentPasswords, ItemSource, OpenError, OpenProgress,
    MAX_ENTRY_BYTES,
};

const SECTOR: u64 = 2048;
/// What every raw data sector begins with.
const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
/// Where a disc says what's on it. Before that is room for starting a computer from it.
const DESCRIPTORS: u64 = 16;

/// Far more than any disc has. A made-up one could claim anything.
const MAX_FILES: usize = 500_000;
const MAX_FOLDER: u64 = 64 << 20;
const MAX_LISTING: u64 = 256 << 20;
const MAX_DEPTH: usize = 64;

/// How a file holds the disc's sectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sectors {
    /// Only their data, 2,048 bytes each.
    Plain,
    /// As they are on the disc, `size` bytes each, with the data beginning at byte `data`.
    Raw { size: u64, data: u64 },
}

/// A file with a disc in it, read as if it were only the data.
struct Image<R> {
    file: R,
    len: u64,
    sectors: Sectors,
}

impl<R: Read + Seek> Image<R> {
    /// `None` when there's no disc with data in it.
    fn new(mut file: R) -> io::Result<Option<Self>> {
        let len = file.seek(SeekFrom::End(0))?;
        let mut at = |place: u64| -> io::Result<[u8; 16]> {
            let mut bytes = [0; 16];
            if place + 16 <= len {
                file.seek(SeekFrom::Start(place))?;
                file.read_exact(&mut bytes)?;
            }
            Ok(bytes)
        };
        let first = at(0)?;
        let sectors = if first.starts_with(&SYNC) {
            let data = match first[15] {
                1 => 16,
                2 => 24,
                _ => return Ok(None),
            };
            // Some programs keep 96 bytes more of each sector.
            let longer = !at(2352)?.starts_with(&SYNC) && at(2448)?.starts_with(&SYNC);
            let size = if longer { 2448 } else { 2352 };
            Sectors::Raw { size, data }
        } else {
            Sectors::Plain
        };
        let image = Image { file, len, sectors };
        Ok((image.data_len() > DESCRIPTORS * SECTOR).then_some(image))
    }

    fn data_len(&self) -> u64 {
        match self.sectors {
            Sectors::Plain => self.len,
            Sectors::Raw { size, .. } => self.len / size * SECTOR,
        }
    }

    /// Fill `out` from `at` on, both counted in data.
    fn read(&mut self, at: u64, out: &mut [u8]) -> io::Result<()> {
        let end = at.checked_add(out.len() as u64);
        if end.is_none_or(|end| end > self.data_len()) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let Sectors::Raw { size, data } = self.sectors else {
            self.file.seek(SeekFrom::Start(at))?;
            return self.file.read_exact(out);
        };
        /// How many are read at once.
        const MANY: u64 = 64;
        let mut raw = vec![0; (MANY * size) as usize];
        let (mut at, mut out) = (at, out);
        while !out.is_empty() {
            let (sector, skip) = (at / SECTOR, at % SECTOR);
            let count = (skip + out.len() as u64).div_ceil(SECTOR).min(MANY);
            let raw = &mut raw[..(count * size) as usize];
            self.file.seek(SeekFrom::Start(sector * size))?;
            self.file.read_exact(raw)?;
            let mut skip = skip as usize;
            for one in raw.chunks_exact(size as usize) {
                let data = &one[data as usize..][..SECTOR as usize][skip..];
                let n = data.len().min(out.len());
                let (now, rest) = out.split_at_mut(n);
                now.copy_from_slice(&data[..n]);
                (out, skip, at) = (rest, 0, at + n as u64);
            }
        }
        Ok(())
    }

    fn take(&mut self, at: u64, len: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len as usize)
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        bytes.resize(len as usize, 0);
        self.read(at, &mut bytes)?;
        Ok(bytes)
    }
}

/// A place in the image, in bytes of data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    at: u64,
    len: u64,
}

/// One listing of the files on a disc. It can have two, with the same files under other names.
#[derive(Clone, Copy)]
struct Listing {
    block: u64,
    root: Part,
    joliet: bool,
}

/// What the disc says about itself.
#[derive(Default)]
struct Disc {
    basic: Option<Listing>,
    joliet: Option<Listing>,
    /// It has another file system as well, or only that one.
    udf: bool,
    /// How long it says it is. An image that's shorter was broken off while it was copied.
    len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscFile {
    name: String,
    size: u64,
    /// More than one for a file of 4 GB and up.
    parts: Vec<Part>,
    /// Some of it lies behind the end of an image that was broken off. It's listed, as in a RAR that was, so that somebody who reads an old disc sees which ones are
    /// missing: three photos of eight without a word looked like all there were (Fabio, 2026-12-31).
    cut: bool,
}

fn u16_le(b: &[u8], at: usize) -> u64 {
    u64::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_le(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]))
}

impl Disc {
    fn read<R: Read + Seek>(image: &mut Image<R>) -> io::Result<Self> {
        let mut disc = Disc::default();
        for sector in DESCRIPTORS..DESCRIPTORS + 64 {
            if (sector + 1) * SECTOR > image.data_len() {
                break;
            }
            let b = image.take(sector * SECTOR, SECTOR)?;
            match &b[1..6] {
                b"CD001" => {
                    let block = u16_le(&b, 128);
                    let sound = matches!(block, 512 | 1024 | 2048);
                    if sound {
                        disc.len = disc.len.max(u32_le(&b, 80) * block);
                    }
                    let listing = |joliet| {
                        let (place, len) = (u32_le(&b, 156 + 2), u32_le(&b, 156 + 10));
                        let root = Part {
                            at: place * block,
                            len,
                        };
                        sound.then_some(Listing {
                            block,
                            root,
                            joliet,
                        })
                    };
                    let joliet = [b"%/@", b"%/C", b"%/E"].contains(&&[b[88], b[89], b[90]]);
                    match b[0] {
                        1 if disc.basic.is_none() => disc.basic = listing(false),
                        2 if joliet && disc.joliet.is_none() => disc.joliet = listing(true),
                        _ => {}
                    }
                }
                b"NSR02" | b"NSR03" => disc.udf = true,
                b"BEA01" | b"TEA01" | b"BOOT2" | b"CDW02" => {}
                _ => break,
            }
        }
        Ok(disc)
    }
}

/// A name as the short listing has it: `IMG_0001.JPG;1`, or `README.;1` for one without an ending.
fn basic_name(raw: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw);
    let name = name.split(';').next().unwrap_or_default();
    name.strip_suffix('.').unwrap_or(name).to_string()
}

fn joliet_name(raw: &[u8]) -> String {
    let units = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_be_bytes(*b));
    let name: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    // The number of the version, which nobody has ever seen another one of.
    match name.rsplit_once(';') {
        Some((name, v)) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => name.into(),
        _ => name,
    }
}

/// The long name that Rock Ridge has put behind a record, `None` without one. `more` reads a place that it goes on at.
fn rock_ridge_name(
    area: &[u8],
    mut more: impl FnMut(Part) -> Option<Vec<u8>>,
    block: u64,
) -> Option<String> {
    let mut name = Vec::new();
    let mut found = false;
    let mut area = area.to_vec();
    // A name fits into one of these, and one that leads back to itself ends here.
    for _ in 0..8 {
        let mut next = None;
        let mut rest = &area[..];
        while let [a, b, len, _, ..] = *rest {
            let len = len as usize;
            let Some(entry) = rest.get(..len).filter(|_| len >= 4) else {
                break;
            };
            match &[a, b] {
                b"NM" if len >= 5 => {
                    // For the folder itself and the one above it, there's no name.
                    if entry[4] & 0b110 == 0 {
                        name.extend_from_slice(&entry[5..]);
                        found = true;
                    }
                }
                b"CE" if len >= 28 => {
                    let at = u32_le(entry, 4) * block + u32_le(entry, 12);
                    next = Some(Part {
                        at,
                        len: u32_le(entry, 20).min(SECTOR),
                    });
                }
                b"ST" => break,
                _ => {}
            }
            rest = &rest[len..];
        }
        match next.and_then(&mut more) {
            Some(bytes) => area = bytes,
            None => break,
        }
    }
    (found && name.len() <= 1024).then(|| String::from_utf8_lossy(&name).into_owned())
}

/// All the files of a listing.
fn files_of<R: Read + Seek>(
    image: &mut Image<R>,
    listing: Listing,
    broken_off: bool,
    progress: Option<&OpenProgress>,
) -> Result<(Vec<DiscFile>, bool), OpenError> {
    let mut files: Vec<DiscFile> = Vec::new();
    let mut cut_off = false;
    let mut folders = vec![(listing.root, String::new(), 0)];
    let mut seen = HashSet::from([listing.root.at]);
    let mut read = 0;
    // On a disc with Rock Ridge the first record says how many bytes come before each long name.
    let mut skip = 0;
    while let Some((folder, path, depth)) = folders.pop() {
        if progress.is_some_and(OpenProgress::is_cancelled) {
            return Err(OpenError::Cancelled);
        }
        read += folder.len;
        if folder.len > MAX_FOLDER || read > MAX_LISTING {
            return Err(OpenError::Corrupt("a folder in it can't be true".into()));
        }
        // A folder that can't be read takes nothing away from the others.
        let Ok(bytes) = image.take(folder.at, folder.len) else {
            cut_off = true;
            continue;
        };
        // The parts of a file that goes on in the next record.
        let mut parts: Vec<Part> = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let sector_ends = (at / SECTOR as usize + 1) * SECTOR as usize;
            let len = bytes[at] as usize;
            let record = bytes.get(at..at + len).filter(|_| len >= 34);
            // A record never goes over the end of a sector. The rest of that is empty.
            let Some(r) = record.filter(|_| at + len <= sector_ends) else {
                at = sector_ends;
                continue;
            };
            at += len;
            let raw = match r.get(33..33 + r[32] as usize) {
                Some([]) | None => continue,
                Some(raw) => raw,
            };
            // Behind the name, at an even place.
            let area = r.get(33 + raw.len() + (raw.len() + 1) % 2..).unwrap_or(&[]);
            if let [0 | 1] = raw {
                if depth == 0 && raw == [0] {
                    if let [b'S', b'P', 7..=255, _, 0xBE, 0xEF, n, ..] = *area {
                        skip = n as usize;
                    }
                }
                continue;
            }
            let place = (u32_le(r, 2) + u64::from(r[1])) * listing.block;
            let part = Part {
                at: place,
                len: u32_le(r, 10),
            };
            const HIDDEN: u8 = 1;
            const FOLDER: u8 = 2;
            const OTHER_HALF: u8 = 4; // of a Mac's file
            const GOES_ON: u8 = 0x80;
            let flags = r[25];
            let interleaved = r[26] != 0 || r[27] != 0;
            if flags & (HIDDEN | OTHER_HALF) != 0 || interleaved {
                parts.clear();
                continue;
            }
            let is_folder = flags & FOLDER != 0;
            if !is_folder {
                parts.push(part);
                if flags & GOES_ON != 0 {
                    continue;
                }
            }
            let name = if listing.joliet {
                joliet_name(raw)
            } else {
                let more = |p: Part| image.take(p.at, p.len).ok();
                let long = area.get(skip..).unwrap_or(&[]);
                rock_ridge_name(long, more, listing.block).unwrap_or_else(|| basic_name(raw))
            };
            // A name can't lead anywhere else.
            let name = name.replace(['/', '\0'], "_");
            let name = match path.is_empty() {
                true => name,
                false => format!("{path}/{name}"),
            };
            if is_folder {
                if sane_name(&name) && depth < MAX_DEPTH && seen.insert(part.at) {
                    folders.push((part, name, depth + 1));
                }
                continue;
            }
            let parts = std::mem::take(&mut parts);
            let there = |p: &Part| {
                p.at.checked_add(p.len)
                    .is_some_and(|e| e <= image.data_len())
            };
            if !sane_name(&name) {
                continue;
            }
            // Not all of it was copied, or never was in there.
            let cut = !parts.iter().all(there);
            cut_off |= cut;
            if cut && !broken_off {
                continue;
            }
            if files.len() >= MAX_FILES {
                return Err(OpenError::Corrupt("it has too many files".into()));
            }
            let size = parts.iter().map(|p| p.len).sum();
            files.push(DiscFile {
                name,
                size,
                parts,
                cut,
            });
        }
    }
    files.sort_by(|a, b| crate::order::entry_cmp(&a.name, &b.name));
    Ok((files, cut_off))
}

/// What's in an image.
struct Found {
    files: Vec<DiscFile>,
    udf: bool,
    /// Some of what's listed lies behind the end of the image, such as after a copy that was broken off.
    cut_off: bool,
}

/// All the files in an image, with the names that say most.
fn list<R: Read + Seek>(file: R, progress: Option<&OpenProgress>) -> Result<Found, OpenError> {
    let nothing = || OpenError::Corrupt("there's no disc with files in it".into());
    let mut image = Image::new(file)?.ok_or_else(nothing)?;
    let disc = Disc::read(&mut image)?;
    let udf = disc.udf;
    let mut cut_off = false;
    for listing in [disc.joliet, disc.basic].into_iter().flatten() {
        let broken_off = image.data_len() < disc.len;
        let (files, some_cut_off) = files_of(&mut image, listing, broken_off, progress)?;
        cut_off |= some_cut_off;
        if files.iter().any(|f| !f.cut) {
            return Ok(Found {
                files,
                udf,
                cut_off: some_cut_off,
            });
        }
    }
    if cut_off {
        return Err(only_the_beginning());
    }
    if udf {
        return Err(only_udf());
    }
    // A Mac's own discs have none of this. Their file system is named 1,024 bytes in, or there's a list of partitions.
    let start = image.take(0, SECTOR)?;
    if start.starts_with(b"ER") || matches!(&start[1024..1026], b"BD" | b"H+" | b"HX") {
        return Err(OpenError::Unsupported(
            "This disc image is in a Mac format (HFS) that Blaze can't open.".into(),
        ));
    }
    match disc.basic.or(disc.joliet) {
        Some(_) => Ok(Found {
            files: Vec::new(),
            udf,
            cut_off,
        }),
        None => Err(nothing()),
    }
}

/// The names and sizes of all files in an image.
pub(crate) fn listed<R: Read + Seek>(
    file: R,
    progress: Option<&OpenProgress>,
) -> Result<Vec<(String, u64)>, OpenError> {
    let found = list(file, progress)?;
    Ok(found.files.into_iter().map(|f| (f.name, f.size)).collect())
}

fn only_the_beginning() -> OpenError {
    OpenError::Corrupt("its files lie behind its end".into())
}

fn only_udf() -> OpenError {
    OpenError::Unsupported(
        "This disc image is in the UDF format, which Blaze can't open yet.".into(),
    )
}

/// Whether a file has the raw sectors of a disc with data. That's what tells such a `.bin` from all the others. Reads 16 bytes.
pub fn is_raw_disc(path: &Path) -> bool {
    let mut first = [0; 16];
    let read = File::open(path).and_then(|mut f| f.read_exact(&mut first));
    read.is_ok() && first.starts_with(&SYNC) && matches!(first[15], 1 | 2)
}

/// The files of a disc image.
pub struct DiscImage {
    path: PathBuf,
    files: Vec<DiscFile>,
    /// Which of them can be viewed.
    items: Vec<usize>,
    shared: crate::shared::Shared,
    passwords: OnceLock<Arc<dyn DocumentPasswords>>,
}

impl DiscImage {
    pub fn open(
        path: impl Into<PathBuf>,
        is_supported: impl Fn(&str) -> bool,
        progress: Option<&OpenProgress>,
    ) -> Result<Self, OpenError> {
        let path = path.into();
        let Found {
            files,
            udf,
            cut_off,
        } = list(io::BufReader::new(File::open(&path)?), progress)?;
        let shows = |f: &DiscFile| {
            f.size <= crate::entry_ceiling(&f.name) && archive_item(&f.name, &is_supported)
        };
        let items: Vec<usize> = (0..files.len()).filter(|&i| shows(&files[i])).collect();
        // A small text at the beginning of a disc is often still there when the photos aren't.
        if cut_off && items.iter().all(|&i| files[i].cut) {
            return Err(only_the_beginning());
        }
        // Many DVDs have a note for old computers in one format, and everything else in the other.
        if items.is_empty() && udf {
            return Err(only_udf());
        }
        Ok(DiscImage {
            path,
            files,
            items,
            shared: Default::default(),
            passwords: Default::default(),
        })
    }

    fn file(&self, i: usize) -> io::Result<&DiscFile> {
        let &j = self.items.get(i).ok_or_else(out_of_range)?;
        Ok(&self.files[j])
    }

    fn read(&self, file: &DiscFile, most: u64) -> io::Result<Vec<u8>> {
        let gone = || io::Error::from(io::ErrorKind::InvalidData);
        if file.cut {
            let why = crate::rar::UNAVAIL_TRUNCATED;
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, why));
        }
        let mut image = Image::new(File::open(&self.path)?)?.ok_or_else(gone)?;
        let mut left = file.size.min(most);
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(left as usize)
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        for part in &file.parts {
            let n = part.len.min(left);
            let from = bytes.len();
            bytes.resize(from + n as usize, 0);
            image.read(part.at, &mut bytes[from..])?;
            left -= n;
        }
        Ok(bytes)
    }

    fn sibling(&self, i: usize, name: &str, most: u64) -> io::Result<&DiscFile> {
        let dir = zip_dir_of(&self.file(i)?.name);
        let found = self
            .files
            .iter()
            .find(|f| f.name == name && zip_dir_of(name) == dir);
        let found = found.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        match found.size > most.min(MAX_ENTRY_BYTES) {
            true => Err(crate::sidecar_too_large()),
            false => Ok(found),
        }
    }
}

impl ItemSource for DiscImage {
    fn document_passwords(&self) -> Option<&OnceLock<Arc<dyn DocumentPasswords>>> {
        Some(&self.passwords)
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn name(&self, i: usize) -> &str {
        self.file(i).map_or("", |f| f.name.as_str())
    }

    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn size_hint(&self, i: usize) -> Option<u64> {
        self.file(i).ok().map(|f| f.size)
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.read(self.file(i)?, u64::MAX)
    }

    fn bytes_prefix(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        self.read(self.file(i)?, max as u64)
    }

    fn shared_bytes(&self, i: usize) -> io::Result<Arc<Vec<u8>>> {
        let file = self.file(i)?;
        self.shared.get(i, || self.read(file, u64::MAX))
    }

    fn sibling_names(&self, i: usize) -> Vec<String> {
        let Ok(file) = self.file(i) else {
            return Vec::new();
        };
        let dir = zip_dir_of(&file.name);
        let beside = self.files.iter().filter(|f| zip_dir_of(&f.name) == dir);
        beside.map(|f| f.name.clone()).collect()
    }

    fn sibling_bytes(&self, i: usize, name: &str, most: u64) -> io::Result<Vec<u8>> {
        self.read(self.sibling(i, name, most)?, u64::MAX)
    }

    fn sibling_start(&self, i: usize, name: &str, first: usize, most: u64) -> io::Result<Vec<u8>> {
        self.read(self.sibling(i, name, most)?, first as u64)
    }
}

/// Arbitrary bytes must only ever give an answer or an error, never a panic, an endless loop or all of the memory.
#[cfg(feature = "fuzz-internals")]
pub mod fuzz {
    pub fn disc_listing(data: &[u8]) {
        let _ = super::list(std::io::Cursor::new(data), None);
    }
}

#[cfg(test)]
#[path = "disc_image_tests.rs"]
mod tests;
