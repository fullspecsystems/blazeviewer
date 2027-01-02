//! **StuffIt archives** (task #423): how files were packed on the classic Mac, from 1987 until zip took over.
//!
//! Nearly everything that was passed around for a Mac came in one: on bulletin boards, on the discs in magazines, on the
//! first web sites. An archive holds files and folders, and each file has what only an old Mac's file had: two forks,
//! a type of four letters, and a name in Mac Roman.
//!
//! ```text
//! file ──list──▶ Archive (its entries, nothing unpacked) ──read one fork──▶ bytes
//! ```
//!
//! What's read so far: the classic container (StuffIt 1.5 to 4.5) and StuffIt 5's, each by itself or inside MacBinary,
//! with forks that are stored or packed by method 1, 2, 3, 13 or 15. An archive inside BinHex is unwrapped first
//! ([`from_binhex`]), into memory, as BinHex has no way to its middle. An entry that's locked, or packed in a way this
//! doesn't read yet, is listed all the same, and says in one sentence why it can't be shown ([`Why`]).
//!
//! Pure: it opens no file itself and has no unsafe code. Every archive is a stranger's. Listing reads headers and steps
//! over the rest, so it costs the same for an archive of a megabyte as for one of a gigabyte. Nothing is allocated by a
//! number in a header, what comes out of a packed fork is counted while it comes out, and no name in an archive is ever a
//! path: names are what they were, with their slashes and colons, for whoever shows them.
//!
//! **Whoever calls this says what one file may cost.** [`Limits::default`] allows a gigabyte a fork, and a header of a few
//! bytes can ask for that much. The viewer's door is `blaze-source/src/stuffit.rs` (`SitSource`): it passes what an
//! entry of its kind may have, decides which entries are files to show, and makes names that are safe to show as paths.
//! [`begins_as_archive`] is for a caller who has to decide by a file's first bytes, as for a `.bin` or a file without an
//! ending.

#![forbid(unsafe_code)]

mod arsenic;
mod binhex;
mod bits;
mod classic;
mod crc;
mod five;
mod huffman;
mod lz_huffman;
mod tables13;
mod tables15;
mod unpack;
mod wrap;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests5;

use std::io::{Read, Seek, SeekFrom};

pub use binhex::{binhex_holds, from_binhex, is_binhex, Unwrapped};

/// What an archive may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most entries that are listed. An archive of more ends there.
    pub max_entries: usize,
    /// How many folders deep an entry may be.
    pub max_depth: usize,
    /// The most packed bytes of one fork that are read.
    pub max_packed: u64,
    /// The most bytes one fork may come to, unpacked.
    pub max_unpacked: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 100_000,
            max_depth: 64,
            max_packed: 1 << 30,
            max_unpacked: 1 << 30,
        }
    }
}

/// What's in an archive. Nothing of it is unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    /// Where the archive begins in the file: at its start, or after what it's wrapped in.
    pub start: u64,
    /// The container's own version: 1 for StuffIt 1.5 and before, 2 for 1.6 to 4.5.
    pub version: u8,
    /// It was inside a MacBinary file, which is how archives travelled to computers that weren't Macs.
    pub in_macbinary: bool,
    /// Files and folders in the order the archive has them: a folder, then what's in it.
    pub entries: Vec<Entry>,
    /// The listing ended before the archive did: it's cut off, a header doesn't hold together, or a limit was reached.
    pub cut_short: bool,
}

impl Archive {
    /// The folders an entry is in, the outermost first.
    pub fn folders_of(&self, entry: usize) -> Vec<&str> {
        let mut folders = Vec::new();
        let mut at = self.entries.get(entry).and_then(|e| e.parent);
        // A folder is always listed before what's in it, so this goes towards the start and ends.
        while let Some(folder) = at.and_then(|i| self.entries.get(i).map(|e| (i, e))) {
            folders.push(folder.1.name.as_str());
            at = folder.1.parent.filter(|&parent| parent < folder.0);
        }
        folders.reverse();
        folders
    }
}

/// A file or a folder in an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name as it was, from Mac Roman. A `/` or a `:` in it is a letter, and the name is never a path.
    pub name: String,
    /// The folder it's in, as a place in [`Archive::entries`]. `None` at the top.
    pub parent: Option<usize>,
    pub is_folder: bool,
    /// The Mac's type for the file, such as `PICT` or `TEXT`, and the program that made it.
    pub kind: [u8; 4],
    pub creator: [u8; 4],
    /// When it was made and last changed, in seconds since 1904 on its Mac's clock.
    pub created: u32,
    pub modified: u32,
    /// What a file is to every other system: its content.
    pub data: Fork,
    /// What only a Mac's file had beside that: its icons, its sounds, a program's code, and sometimes all there is.
    pub resource: Fork,
    /// The sum over the entry's own header is right.
    pub header_holds: bool,
}

impl Entry {
    /// The ending a file of this type has today, when its name has none that says so: `pict` for `PICT`.
    pub fn ending_by_type(&self) -> Option<&'static str> {
        blaze_oldmac::ending_of_type(self.kind)
    }
}

/// One of a file's two forks, as the archive has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fork {
    /// Where its packed bytes begin, from the archive's start.
    pub offset: u64,
    /// How many bytes it has packed, and how many it says it has unpacked.
    pub packed: u64,
    pub unpacked: u64,
    /// The way it's packed, by StuffIt's number: 0 as it is, 1 run-length, 13 and 15 the common later ones.
    pub method: u8,
    /// It's locked with a password.
    pub locked: bool,
    /// The sum of its bytes before packing.
    pub sum: u16,
}

impl Fork {
    pub fn is_empty(&self) -> bool {
        self.unpacked == 0
    }

    /// Whether [`read`] can give its bytes, and if not, why not.
    pub fn can_be_read(&self, limits: &Limits) -> Result<(), Why> {
        if self.locked {
            return Err(Why::Locked);
        }
        if !unpack::reads(self.method) {
            return Err(Why::Method(self.method));
        }
        if self.packed > limits.max_packed || self.unpacked > limits.max_unpacked {
            return Err(Why::TooLarge);
        }
        Ok(())
    }
}

/// Why a fork can't be read. Each is a sentence for whoever stands in front of the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It's locked with a password.
    Locked,
    /// It's packed by a method this doesn't read.
    Method(u8),
    /// It's larger than [`Limits`] allow.
    TooLarge,
    /// What's there isn't what the archive says: and what about it.
    Damaged(&'static str),
    /// The file couldn't be read.
    Unreadable(std::io::ErrorKind),
    /// Whoever asked for it said to stop ([`read_while`]).
    CalledOff,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Locked => write!(f, "This file is locked with a password, and Blaze doesn't open locked StuffIt archives."),
            Why::Method(method) => write!(f, "This file is packed in a way that Blaze doesn't read (StuffIt's method {method})."),
            Why::TooLarge => write!(f, "This file is too large to unpack."),
            Why::Damaged(what) => write!(f, "This file is damaged in its archive: {what}."),
            Why::Unreadable(_) => write!(f, "The archive can't be read."),
            Why::CalledOff => write!(f, "Reading this file was called off."),
        }
    }
}

/// Why there's no listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It doesn't begin as a StuffIt archive does, by itself or inside MacBinary.
    NotStuffIt,
    /// StuffIt X, another format under the same name, which this doesn't read.
    StuffItX,
    /// An archive of Compact Pro, the other packer of the early 1990s. Most old files called `.sea` are its.
    CompactPro,
    /// An archive of DiskDoubler.
    DiskDoubler,
    /// The file couldn't be read.
    Unreadable(std::io::ErrorKind),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotStuffIt => write!(f, "This isn't a StuffIt archive."),
            Error::StuffItX => write!(f, "This is a StuffIt X archive. Blaze reads the older StuffIt archives, not this kind."),
            Error::CompactPro => write!(f, "This is a Compact Pro archive, which Blaze doesn't read."),
            Error::DiskDoubler => write!(f, "This is a DiskDoubler archive, which Blaze doesn't read."),
            Error::Unreadable(_) => write!(f, "The archive can't be read."),
        }
    }
}

impl std::error::Error for Error {}

/// What a fork's bytes were, and whether their sum is the one the archive kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    pub bytes: Vec<u8>,
    /// The bytes are what was packed. If not, they're what came out, and something in the archive has changed since.
    pub whole: bool,
}

/// Reads as many bytes as there are, up to `buffer`'s length.
fn fill(file: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Whether a file that begins with `head` is an archive that [`list`] reads: by itself, or inside MacBinary. For whoever
/// has to decide by a look at the file, as for a `.bin` or a file without an ending. It takes the first 160 bytes, and
/// says no to fewer.
pub fn begins_as_archive(head: &[u8]) -> bool {
    let here = |bytes: &[u8]| classic::begins(bytes) || five::begins(bytes);
    here(head) || head.get(wrap::HEADER as usize..).is_some_and(here)
}

/// Lists what's in an archive: by itself, or inside MacBinary. Reads its headers and steps over everything else.
pub fn list<R: Read + Seek>(file: &mut R, limits: &Limits) -> Result<Archive, Error> {
    let io = |e: std::io::Error| Error::Unreadable(e.kind());
    let length = file.seek(SeekFrom::End(0)).map_err(io)?;
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    let mut head = [0u8; 256];
    let read = fill(file, &mut head).map_err(io)?;
    let head = &head[..read];
    // By itself, or as the data fork of a MacBinary file, which is how most archives travelled, whatever they're called.
    let (start, window, in_macbinary) = match wrap::in_macbinary(head, length) {
        Some(window) => (wrap::HEADER, window, true),
        None => (0, length, false),
    };
    let begins = &head[start as usize..];
    if five::begins(begins) {
        let mut archive = five::list(file, start, window, limits).map_err(io)?;
        archive.in_macbinary = in_macbinary;
        return Ok(archive);
    }
    if !classic::begins(begins) {
        // What else it is, for a sentence that says so. A MacBinary header, if that's what the first bytes are, names the
        // file's type and the program that made it.
        let wrapped =
            head.len() > 128 && head[0] == 0 && (1..=63).contains(&head[1]) && head[74] == 0;
        let (kind, inside) = match wrapped {
            true => (head[65..73].try_into().unwrap_or([0u8; 8]), &head[128..]),
            false => ([0u8; 8], head),
        };
        let inside_length = if wrapped { length - 128 } else { length };
        return Err(something_else(kind, inside, inside_length)
            .or_else(|| something_else([0; 8], head, length))
            .unwrap_or(Error::NotStuffIt));
    }
    let mut archive = classic::list(file, start, window, limits).map_err(io)?;
    archive.in_macbinary = in_macbinary;
    Ok(archive)
}

/// What a file is that isn't a classic StuffIt archive, if it's something this knows by name: `kind` is its Mac type and
/// creator where a wrapper gave them, `begins` its first bytes and `length` how long it is.
fn something_else(kind: [u8; 8], begins: &[u8], length: u64) -> Option<Error> {
    match begins {
        [b'S', b't', b'u', b'f', b'f', b'I', b't', b'!' | b'?', ..] => {
            return Some(Error::StuffItX)
        }
        [b'D', b'D', b'A', b'R', ..] => return Some(Error::DiskDoubler),
        _ => {}
    }
    // Compact Pro begins 1, 1, a sum, and the place of its list, which is inside the file. That's little to go by, so a
    // wrapper's word counts too: its own archives, and the programs its self-extracting ones are.
    let list_at = begins
        .get(4..8)
        .map(|at| u64::from(u32::from_be_bytes([at[0], at[1], at[2], at[3]])));
    let by_bytes =
        begins.starts_with(&[1, 1]) && list_at.is_some_and(|at| (8..length).contains(&at));
    let by_kind = matches!(&kind, b"PACTCPCT" | b"APPLEXTR");
    if by_bytes && (by_kind || kind == [0; 8]) {
        return Some(Error::CompactPro);
    }
    (&kind == b"APPLDSEA").then_some(Error::DiskDoubler)
}

/// Lists the archive that was inside BinHex. If it's none, the wrapper's word on what kind of file it was helps to say
/// what it is instead.
pub fn list_unwrapped(file: &Unwrapped, limits: &Limits) -> Result<Archive, Error> {
    match list(&mut std::io::Cursor::new(&file.data), limits) {
        Err(Error::NotStuffIt) => {
            let mut kind = [0u8; 8];
            kind[..4].copy_from_slice(&file.kind);
            kind[4..].copy_from_slice(&file.creator);
            Err(something_else(kind, &file.data, file.data.len() as u64)
                .unwrap_or(Error::NotStuffIt))
        }
        listed => listed,
    }
}

/// Reads one fork of one entry: its packed bytes from the file, unpacked, and checked against the sum the archive kept.
pub fn read<R: Read + Seek>(
    file: &mut R,
    archive: &Archive,
    fork: &Fork,
    limits: &Limits,
) -> Result<Unpacked, Why> {
    read_while(file, archive, fork, limits, &|| true)
}

/// [`read`] for a caller who may lose interest: `go_on` is asked as the unpacking goes, and when it says no the
/// answer is [`Why::CalledOff`]. How often it's asked depends on the packing: method 15 asks before every block.
pub fn read_while<R: Read + Seek>(
    file: &mut R,
    archive: &Archive,
    fork: &Fork,
    limits: &Limits,
    go_on: &dyn Fn() -> bool,
) -> Result<Unpacked, Why> {
    fork.can_be_read(limits)?;
    if !go_on() {
        return Err(Why::CalledOff);
    }
    let io = |e: std::io::Error| Why::Unreadable(e.kind());
    file.seek(SeekFrom::Start(archive.start.saturating_add(fork.offset)))
        .map_err(io)?;
    // As many as are there: a fork that says it has a gigabyte and has ten bytes gets memory for ten.
    let mut packed = Vec::new();
    file.take(fork.packed)
        .read_to_end(&mut packed)
        .map_err(io)?;
    if (packed.len() as u64) < fork.packed {
        return Err(Why::Damaged("it breaks off"));
    }
    let (bytes, own_sum_holds) =
        unpack::unpack_with_sum(fork.method, &packed, fork.unpacked as usize, go_on)?;
    if (bytes.len() as u64) != fork.unpacked {
        return Err(Why::Damaged("fewer bytes than its header says"));
    }
    // A way of packing that keeps a sum of its own has no other in the header.
    let whole = own_sum_holds.unwrap_or_else(|| crc::sum(&bytes) == fork.sum);
    Ok(Unpacked { bytes, whole })
}
