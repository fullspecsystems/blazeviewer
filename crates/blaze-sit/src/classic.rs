//! The classic container, StuffIt 1.5 to 4.5: a header of 22 bytes, then for each file a header of 112 bytes, its
//! resource fork and its data fork, each packed by itself. A folder is a header that opens it, what's in it, and a header
//! that closes it.

use std::io::{Read, Seek, SeekFrom};

use crate::{crc, fill, Archive, Entry, Fork, Limits};

const ARCHIVE_HEADER: u64 = 22;
const ENTRY_HEADER: u64 = 112;

/// Whether these bytes begin a classic archive: one of the signatures its versions and installers wrote, and the
/// initials of the man who made the format after it.
pub(crate) fn begins(bytes: &[u8]) -> bool {
    const SIGNATURES: [&[u8; 4]; 12] = [
        b"SIT!", b"SITD", b"SIT2", b"SIT5", b"ST46", b"ST50", b"ST60", b"ST65", b"STin", b"STi2",
        b"STi3", b"STi4",
    ];
    bytes.len() >= ARCHIVE_HEADER as usize
        && SIGNATURES
            .iter()
            .any(|signature| bytes.starts_with(*signature))
        && &bytes[10..14] == b"rLau"
}

fn short(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn long(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Lists an archive that begins at `start` in a file and has at most `window` bytes there.
pub(crate) fn list<R: Read + Seek>(
    file: &mut R,
    start: u64,
    window: u64,
    limits: &Limits,
) -> std::io::Result<Archive> {
    let mut header = [0u8; ARCHIVE_HEADER as usize];
    file.seek(SeekFrom::Start(start))?;
    let read = fill(file, &mut header)?;
    let mut archive = Archive {
        start,
        version: header[14],
        in_macbinary: false,
        entries: Vec::new(),
        cut_short: read < header.len(),
    };
    if archive.cut_short {
        return Ok(archive);
    }
    // The archive says how long it is. No more than what's there, and the whole window if it says nothing that can be.
    let said = u64::from(long(&header, 6));
    let end = match said >= ARCHIVE_HEADER && said <= window {
        true => said,
        false => window,
    };
    // Later versions say where the first entry is. It's after the header in every archive anybody has seen.
    let first = u64::from(long(&header, 16));
    let mut at = match archive.version == 2 && first >= ARCHIVE_HEADER && first < end {
        true => first,
        false => ARCHIVE_HEADER,
    };
    // The folders that are open, as places in the list.
    let mut open: Vec<usize> = Vec::new();
    let mut entry = [0u8; ENTRY_HEADER as usize];
    while at + ENTRY_HEADER <= end {
        if archive.entries.len() >= limits.max_entries {
            archive.cut_short = true;
            break;
        }
        file.seek(SeekFrom::Start(start + at))?;
        if fill(file, &mut entry)? < entry.len() {
            archive.cut_short = true;
            break;
        }
        at += ENTRY_HEADER;
        // The first byte says what the header is: the end of a folder, its beginning, or a file.
        if entry[0] & 33 == 33 {
            if open.pop().is_none() {
                // A folder ends that never began: from here on nothing can be trusted.
                archive.cut_short = true;
                break;
            }
            continue;
        }
        let is_folder = entry[0] & 32 != 0;
        let name_length = usize::from(entry[2]);
        if name_length > 63 || (is_folder && open.len() >= limits.max_depth) {
            archive.cut_short = true;
            break;
        }
        let fork = |method: u8, packed: u32, unpacked: u32, sum: u16, offset: u64| Fork {
            offset,
            packed: packed.into(),
            unpacked: unpacked.into(),
            method: method & 15,
            // Versions differ in which bit says so.
            locked: method & (16 | 128) != 0,
            sum,
        };
        let (resource_packed, data_packed) = (long(&entry, 92), long(&entry, 96));
        let (resource, data) = match is_folder {
            true => (Fork::default(), Fork::default()),
            false => (
                fork(
                    entry[0],
                    resource_packed,
                    long(&entry, 84),
                    short(&entry, 100),
                    at,
                ),
                fork(
                    entry[1],
                    data_packed,
                    long(&entry, 88),
                    short(&entry, 102),
                    at + u64::from(resource_packed),
                ),
            ),
        };
        let after = at + resource.packed + data.packed;
        if after > end {
            // Its bytes would lie past the archive's end.
            archive.cut_short = true;
            break;
        }
        archive.entries.push(Entry {
            name: blaze_oldmac::name_from_mac_roman(&entry[3..3 + name_length]),
            parent: open.last().copied(),
            is_folder,
            kind: entry[66..70].try_into().unwrap_or_default(),
            creator: entry[70..74].try_into().unwrap_or_default(),
            created: long(&entry, 76),
            modified: long(&entry, 80),
            data,
            resource,
            header_holds: crc::sum(&entry[..110]) == short(&entry, 110),
        });
        match is_folder {
            true => open.push(archive.entries.len() - 1),
            false => at = after,
        }
    }
    // A folder that never ended, a header that stops in its middle, or an archive that says it's longer than the file is.
    archive.cut_short |= !open.is_empty() || at < end || said > window;
    Ok(archive)
}
