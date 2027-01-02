//! The container of StuffIt 5 (1997 and after): a header of a hundred bytes that begins with a line of text, then entries
//! that are linked by where the next one is. A file's header is in two parts, and its resource fork and data fork follow
//! them, each packed by itself. A folder says where the first thing in it is, and a header without a name ends it.
//!
//! Written from descriptions of the format and checked against real archives made by StuffIt 5 to 7 on the Mac and on
//! Windows. Numbers are big-endian, and places are counted from the archive's own beginning.

use std::io::{Read, Seek, SeekFrom};

use crate::{crc, fill, Archive, Entry, Fork, Limits};

/// What every such archive begins with. The year and the company's name follow.
const BEGINS: &[u8] = b"StuffIt (c)1997-";
const ARCHIVE_HEADER: u64 = 100;
/// The part of an entry's header that every entry has.
const FIXED: usize = 48;
/// An entry's header holds its name and a comment, and says how long it is. Longer than this it isn't one.
const MOST_HEADER: usize = 1 << 16;
/// After an entry's header: the second part, and what it says of a resource fork with its key.
const AFTER_HEADER: usize = 36 + 14 + 255;
const ENTRY_BEGINS: [u8; 4] = [0xA5; 4];
/// The longest name an entry may have, in bytes. A Mac's are 31, and those from Windows 255.
const MOST_NAME: usize = 1024;

const IS_FOLDER: u8 = 0x40;
const IS_LOCKED: u8 = 0x20;
/// In a folder's place for "where the first thing in it is": this header ends a folder.
const ENDS_A_FOLDER: u32 = 0xFFFF_FFFF;

pub(crate) fn begins(bytes: &[u8]) -> bool {
    bytes.starts_with(BEGINS)
}

fn short(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn long(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// A name as StuffIt 5 wrote it: in UTF-8 where that's what the bytes are, and in Mac Roman otherwise. A control
/// character becomes a space, and a `/` or a `:` stays, as in the older archives.
fn name(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
        Err(_) => blaze_oldmac::name_from_mac_roman(bytes),
    }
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
        version: 5,
        in_macbinary: false,
        entries: Vec::new(),
        cut_short: read < header.len(),
    };
    if archive.cut_short {
        return Ok(archive);
    }
    // The archive says how long it is. No more than what's there, and the whole window if it says nothing that can be.
    let said = u64::from(long(&header, 84));
    let end = match said >= ARCHIVE_HEADER && said <= window {
        true => said,
        false => window,
    };
    archive.cut_short = said > window;
    // The folders that are open: each one's place in the list, and where the entry after it is.
    let mut open: Vec<(usize, u64)> = Vec::new();
    let mut at = u64::from(long(&header, 88));
    // The links may lead anywhere: an archive that got a file added later has it at its end and first in the list. But no
    // header may lie over another. That keeps an archive from sending the reader round for ever, and from having every
    // byte read as part of a thousand headers: what a listing reads is no more than what's there.
    let mut headers: std::collections::BTreeMap<u64, u64> = std::collections::BTreeMap::new();
    let mut entry = vec![0u8; FIXED];
    loop {
        if at == 0 {
            // Nothing more at this level. Back to what comes after the folder, or done.
            match open.pop() {
                Some((_, after)) => at = after,
                None => break,
            }
            continue;
        }
        // Inside the header before it, if there's one that reaches this far.
        let inside_another = headers
            .range(..=at)
            .next_back()
            .is_some_and(|(_, &ends)| ends > at);
        if at < ARCHIVE_HEADER
            || at + FIXED as u64 > end
            || archive.entries.len() >= limits.max_entries
            || inside_another
        {
            archive.cut_short = true;
            break;
        }
        file.seek(SeekFrom::Start(start + at))?;
        entry.resize(FIXED, 0);
        if fill(file, &mut entry)? < FIXED || entry[..4] != ENTRY_BEGINS {
            archive.cut_short = true;
            break;
        }
        let (length, flags) = (usize::from(short(&entry, 6)), entry[9]);
        if !(FIXED..=MOST_HEADER).contains(&length) {
            archive.cut_short = true;
            break;
        }
        // The rest of the header, and what comes after it, as far as the file goes.
        entry.resize(length + AFTER_HEADER, 0);
        let got = FIXED + fill(file, &mut entry[FIXED..])?;
        entry.truncate(got);
        if got < length {
            archive.cut_short = true;
            break;
        }
        let next = u64::from(long(&entry, 22));
        let is_folder = flags & IS_FOLDER != 0;
        let ends_a_folder = is_folder && long(&entry, 34) == ENDS_A_FOLDER;
        // All of this header, its second part included: a folder's end has none, and a file's is longest with a
        // resource fork and its key.
        let second = match (ends_a_folder, entry[4] == 1) {
            (true, _) => 0,
            (false, true) => 36,
            (false, false) => 32,
        };
        let about_resource = entry
            .get(length + 1)
            .is_some_and(|more| !is_folder && more & 1 != 0);
        let locked_key = if flags & IS_LOCKED != 0 {
            entry.get(length + second + 13).copied().unwrap_or(0)
        } else {
            0
        };
        let mine = at
            + (length + second) as u64
            + if about_resource {
                14 + u64::from(locked_key)
            } else {
                0
            };
        if headers.range(at..mine).next().is_some() {
            archive.cut_short = true;
            break;
        }
        headers.insert(at, mine);
        if ends_a_folder {
            // The folder that's open ends here. What comes after it is known from its own header.
            at = 0;
            continue;
        }
        if is_folder && open.len() >= limits.max_depth {
            archive.cut_short = true;
            break;
        }
        // The header keeps a sum of itself, counted with noughts where the sum stands.
        let sum = short(&entry, 32);
        let header_holds = {
            let mut counted = entry[..length].to_vec();
            counted[32..34].fill(0);
            crc::sum(&counted) == sum
        };
        let locked = flags & IS_LOCKED != 0;
        // A locked file's header has its key before the name.
        let key = if locked && !is_folder {
            usize::from(entry[47])
        } else {
            0
        };
        let name_length = usize::from(short(&entry, 30));
        if name_length > MOST_NAME {
            archive.cut_short = true;
            break;
        }
        let Some(name_bytes) = entry
            .get(FIXED + key..FIXED + key + name_length)
            .filter(|_| FIXED + key + name_length <= length)
        else {
            archive.cut_short = true;
            break;
        };
        let mut listed = Entry {
            name: name(name_bytes),
            parent: open.last().map(|(place, _)| *place),
            is_folder,
            kind: [0; 4],
            creator: [0; 4],
            created: long(&entry, 10),
            modified: long(&entry, 14),
            data: Fork::default(),
            resource: Fork::default(),
            header_holds,
        };
        if is_folder {
            archive.entries.push(listed);
            open.push((archive.entries.len() - 1, next));
            at = u64::from(long(&entry, 34));
            continue;
        }
        // The second part: the file's type and creator, and whether there's a resource fork. Its length depends on the
        // version that wrote the entry.
        let second = &entry[length..];
        let fork_at = 14 + if entry[4] == 1 { 22 } else { 18 };
        if second.len() < fork_at {
            archive.cut_short = true;
            break;
        }
        listed.kind = second[4..8].try_into().unwrap_or_default();
        listed.creator = second[8..12].try_into().unwrap_or_default();
        let mut payload = at + (length + fork_at) as u64;
        if second[1] & 1 != 0 {
            let Some(about) = second.get(fork_at..fork_at + 14) else {
                archive.cut_short = true;
                break;
            };
            payload += 14 + if locked { u64::from(about[13]) } else { 0 };
            listed.resource = Fork {
                offset: payload,
                packed: long(about, 4).into(),
                unpacked: long(about, 0).into(),
                method: about[12],
                locked,
                sum: short(about, 8),
            };
        }
        listed.data = Fork {
            offset: payload + listed.resource.packed,
            packed: long(&entry, 38).into(),
            unpacked: long(&entry, 34).into(),
            method: entry[46],
            locked,
            sum: short(&entry, 42),
        };
        if listed.data.offset + listed.data.packed > end {
            // Its bytes would lie past the archive's end.
            archive.cut_short = true;
            break;
        }
        archive.entries.push(listed);
        at = next;
    }
    Ok(archive)
}
