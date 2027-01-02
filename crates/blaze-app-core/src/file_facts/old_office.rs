//! Facts from a document of Office before 2007: Word, Excel and PowerPoint of 97 to 2003, and the other programs
//! that kept their files in the same container (Works, Publisher, Visio, Project).
//!
//! The container is a small file system inside the file: sectors, a table that says which sector follows which, and
//! a directory of streams. Two of the streams hold what a program wrote down about the document, and those are read:
//! title, author, pages, words, slides, when it was created, and the small picture where it's a bitmap. Nothing
//! else of the document is.
//!
//! Every number a file has here points somewhere. Each is checked against what was read, a chain of sectors ends
//! after a fixed count whether it goes in a circle or not, and no more is read than the two streams and the tables
//! on the way to them.

use std::io::{Read, Seek};

use super::first_bytes::{read_at, Window};
use super::{count_row, day_row, is_a_day, label, row, FileFacts, Within, MOST_IN_A_PICTURE};

/// How a file in this container begins.
pub(super) const BEGINS: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
/// Numbers from here on aren't sectors: the end of a chain, a free sector, a sector of the table itself.
const NOT_A_SECTOR: u32 = 0xFFFF_FFFA;
/// The most sectors that the table of sectors may lie in: enough for a file of 128 MB.
const MOST_IN_THE_TABLE: usize = 2048;
/// The most sectors that are followed in one chain. A chain that goes round in a circle ends here too.
const MOST_IN_A_CHAIN: usize = 4096;
/// The most of one stream that's read: what a program writes down about a document, with a small picture.
const MOST_IN_A_STREAM: usize = 1 << 20;
/// The most entries of the directory that are looked at.
const MOST_ENTRIES: usize = 2048;
/// The most properties of a set, letters of one of them, and records of a metafile that are gone through.
const MOST_PROPERTIES: usize = 256;
const MOST_LETTERS: usize = 4096;
const MOST_RECORDS: usize = 4096;

/// A number of four bytes, the smallest part first. The slice has to have four.
fn number(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The container, as far as it's needed to get at a stream.
struct Container<'a, 'w, R> {
    file: &'a mut Within<'w, R>,
    /// One sector's bytes: 512, or 4,096 in the newer kind.
    sector: u64,
    /// Where the sectors of the table lie, in the table's order.
    table: Vec<u32>,
    /// The table is asked for one number at a time, and its sectors lie near each other.
    window: Window,
}

impl<R: Read + Seek> Container<'_, '_, R> {
    /// Where a sector begins in the file. The header takes the place of one.
    fn at(&self, sector: u32) -> u64 {
        (u64::from(sector) + 1) * self.sector
    }

    /// Which sector follows one.
    fn next(&mut self, sector: u32) -> Option<u32> {
        let each = self.sector / 4;
        let table = *self
            .table
            .get(usize::try_from(u64::from(sector) / each).ok()?)?;
        let at = self.at(table) + u64::from(sector) % each * 4;
        self.window.get(self.file, at, 4).map(number)
    }

    /// The sectors of a chain from its first one, `most` of them at most.
    fn chain(&mut self, first: u32, most: usize) -> Option<Vec<u32>> {
        let (mut sectors, mut sector) = (Vec::new(), first);
        while sector < NOT_A_SECTOR && sectors.len() < most.min(MOST_IN_A_CHAIN) {
            sectors.push(sector);
            sector = self.next(sector)?;
        }
        Some(sectors)
    }

    /// What's in these sectors, `most` bytes at most. Sectors that lie one after the other are read in one go.
    fn bytes(&mut self, sectors: &[u32], most: usize) -> Option<Vec<u8>> {
        let (mut out, mut i) = (Vec::new(), 0);
        while i < sectors.len() && out.len() < most {
            let follows =
                |run: usize| sectors.get(i + run).copied() == sectors[i].checked_add(run as u32);
            let run = (1..sectors.len() - i)
                .take_while(|&run| follows(run))
                .count()
                + 1;
            let want = (run as u64 * self.sector).min((most - out.len()) as u64) as usize;
            let from = out.len();
            out.resize(from + want, 0);
            if !read_at(self.file, self.at(sectors[i]), &mut out[from..]) {
                return None;
            }
            i += run;
        }
        Some(out)
    }
}

/// Where the small streams are: they lie in pieces of 64 bytes inside one stream of the container's, and have a
/// table of their own for which piece follows which.
struct Small {
    table: Vec<u8>,
    holder: Vec<u32>,
}

pub(super) fn read<R: Read + Seek>(head: &[u8], file: &mut Within<R>, facts: &mut FileFacts) {
    _ = look(head, file, facts);
}

fn look<R: Read + Seek>(head: &[u8], file: &mut Within<R>, facts: &mut FileFacts) -> Option<()> {
    let header = head
        .get(..512)
        .filter(|header| header.starts_with(BEGINS))?;
    let at = |place: usize| number(&header[place..place + 4]);
    let sector = match u16::from_le_bytes([header[30], header[31]]) {
        9 => 512,
        12 => 4096,
        _ => return None,
    };
    let mut inside = Container {
        file,
        sector,
        table: header[0x4C..].chunks_exact(4).map(number).collect(),
        window: Window::new(8 << 10, 512),
    };
    // The first 109 sectors of the table are named in the header. More are named in sectors of their own, each of
    // which ends with where the next one is.
    let mut more = at(0x44);
    while more < NOT_A_SECTOR && inside.table.len() < MOST_IN_THE_TABLE {
        let place = inside.at(more);
        let names = inside
            .window
            .get(inside.file, place, sector as usize)?
            .to_vec();
        let (names, next) = names.split_at(names.len() - 4);
        inside.table.extend(names.chunks_exact(4).map(number));
        more = number(next);
    }
    // The directory: entries of 128 bytes. The first is the root, whose stream holds the small streams.
    let sectors = inside.chain(at(0x30), MOST_ENTRIES * 128 / 512)?;
    let directory = inside.bytes(&sectors, MOST_ENTRIES * 128)?;
    let entries: Vec<&[u8]> = directory.chunks_exact(128).collect();
    let root = *entries.first()?;
    let pieces = inside.chain(at(0x3C), 128)?;
    let small = Small {
        table: inside.bytes(&pieces, 64 << 10)?,
        holder: inside.chain(number(&root[0x74..]), MOST_IN_A_CHAIN)?,
    };
    // What's in the root is a tree: each entry names one to its left and one to its right.
    let (mut waiting, mut seen) = (vec![number(&root[0x4C..])], 0);
    let (mut summary, mut document) = (None, None);
    while let Some(id) = waiting.pop() {
        // A tree that leads back into itself ends when as many entries were seen as there are.
        seen += 1;
        if seen > entries.len() * 2 {
            break;
        }
        let Some(entry) = entries.get(id as usize) else {
            continue;
        };
        waiting.extend([number(&entry[0x44..]), number(&entry[0x48..])]);
        // Only streams, and a folder among them isn't gone into: what lies in the root itself is the document's.
        if entry[0x42] != 2 {
            continue;
        }
        // The first of each name counts, and a file with a thousand of them has one read.
        if summary.is_none() && is_called(entry, "\u{5}SummaryInformation") {
            // More than is read of it: its picture may lie further on.
            facts.cut_short |= number(&entry[0x78..]) as usize > MOST_IN_A_STREAM;
            summary = Some(stream(&mut inside, &small, entry));
        } else if document.is_none() && is_called(entry, "\u{5}DocumentSummaryInformation") {
            document = Some(stream(&mut inside, &small, entry));
        } else if facts.kind.is_none() {
            // For a file whose name doesn't say: each program calls its main stream by its own name.
            let called = |name: &str| is_called(entry, name);
            facts.kind = match () {
                () if called("WordDocument") => Some("Word Document"),
                () if called("Workbook") || called("Book") => Some("Excel Spreadsheet"),
                () if called("PowerPoint Document") => Some("PowerPoint Presentation"),
                () => None,
            };
        }
    }
    let (summary, document) = (summary.flatten(), document.flatten());
    if let Some(set) = summary.as_deref().and_then(Properties::of) {
        row(facts, label::TITLE, &set.words(2));
        row(facts, label::AUTHOR, &set.words(4));
        count_row(facts, label::PAGES, set.count(14));
        count_row(facts, label::WORDS, set.count(15));
        if let Some(day) = set.day(12) {
            day_row(facts, label::CREATED, day);
        }
        if let Some(day) = set.day(13) {
            day_row(facts, label::LAST_CHANGED, day);
        }
        row(facts, label::APPLICATION, &set.words(18));
        facts.picture = set.picture(17);
    }
    if let Some(set) = document.as_deref().and_then(Properties::of) {
        count_row(facts, label::SLIDES, set.count(7));
    }
    Some(())
}

/// Whether a directory entry has this name. Names are in UTF-16, with their length in bytes after them.
fn is_called(entry: &[u8], name: &str) -> bool {
    let length = usize::from(u16::from_le_bytes([entry[0x40], entry[0x41]]));
    let letters = entry.get(..length.saturating_sub(2)).unwrap_or_default();
    let letters = letters
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    letters.eq(name.encode_utf16())
}

/// A stream's beginning, by its directory entry. One of under 4,096 bytes is a small one.
fn stream<R: Read + Seek>(
    inside: &mut Container<R>,
    small: &Small,
    entry: &[u8],
) -> Option<Vec<u8>> {
    let (first, length) = (number(&entry[0x74..]), number(&entry[0x78..]) as usize);
    if length >= 4096 {
        let length = length.min(MOST_IN_A_STREAM);
        let sectors = inside.chain(first, length / inside.sector as usize + 1)?;
        return inside.bytes(&sectors, length);
    }
    let (mut out, mut piece) = (Vec::new(), first);
    while piece < NOT_A_SECTOR && out.len() < length {
        let at = u64::from(piece) * 64;
        let sector = *small
            .holder
            .get(usize::try_from(at / inside.sector).ok()?)?;
        let place = inside.at(sector) + at % inside.sector;
        out.extend_from_slice(inside.window.get(inside.file, place, 64)?);
        piece = number(
            small
                .table
                .get(piece as usize * 4..piece as usize * 4 + 4)?,
        );
    }
    out.truncate(length);
    Some(out)
}

/// What a program wrote down about a document: the first set of properties in a stream. Each has a number, and a
/// place in the set where its kind and its value stand.
struct Properties<'a> {
    set: &'a [u8],
    places: Vec<(u32, usize)>,
    /// Which encoding the set's words are in, by Windows' number for it.
    code_page: i32,
}

impl<'a> Properties<'a> {
    fn of(stream: &'a [u8]) -> Option<Self> {
        let set = stream.get(number(stream.get(44..48)?) as usize..)?;
        let count = (number(set.get(4..8)?) as usize).min(MOST_PROPERTIES);
        let places = set.get(8..)?.chunks_exact(8).take(count);
        let places = places.map(|place| (number(place), number(&place[4..]) as usize));
        let mut this = Properties {
            set,
            places: places.collect(),
            code_page: 1252,
        };
        // The encoding is a property itself, the first, as a number of 16 bits.
        if let Some((2, value)) = this.value(1) {
            this.code_page = i32::from(u16::from_le_bytes([*value.first()?, *value.get(1)?]));
        }
        stream.starts_with(&[0xFE, 0xFF]).then_some(this)
    }

    /// A property's kind and what follows it.
    fn value(&self, id: u32) -> Option<(u32, &'a [u8])> {
        let &(_, place) = self.places.iter().find(|(i, _)| *i == id)?;
        let value = self.set.get(place..)?;
        Some((number(value.get(..4)?), &value[4..]))
    }

    /// Words: in the set's encoding, or in UTF-16. Empty if the property isn't words.
    fn words(&self, id: u32) -> String {
        let (kind, value) = match self.value(id) {
            Some((kind @ (0x1E | 0x1F), value)) if value.len() >= 4 => (kind, value),
            _ => return String::new(),
        };
        let length = (number(value) as usize).min(MOST_LETTERS);
        let wide = kind == 0x1F || self.code_page == 1200;
        let length = if kind == 0x1F { length * 2 } else { length };
        let letters = &value[4..][..length.min(value.len() - 4)];
        let words = match wide {
            true => encoding_rs::UTF_16LE.decode(letters).0,
            false => {
                let encoding = crate::text_file::rtf::code_page(self.code_page);
                encoding
                    .unwrap_or(encoding_rs::WINDOWS_1252)
                    .decode(letters)
                    .0
            }
        };
        words.split('\0').next().unwrap_or_default().to_string()
    }

    /// A count, as a number of 16 or 32 bits. None counts as 0.
    fn count(&self, id: u32) -> u64 {
        match self.value(id) {
            Some((2, value)) if value.len() >= 2 => {
                u64::from(u16::from_le_bytes([value[0], value[1]]))
            }
            Some((3, value)) if value.len() >= 4 => {
                u64::try_from(number(value) as i32).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// A day: the property is a time in ten-millionths of a second since 1601.
    fn day(&self, id: u32) -> Option<(i32, u8, u8)> {
        let (0x40, value) = self.value(id)? else {
            return None;
        };
        let days = u64::from_le_bytes(value.get(..8)?.try_into().ok()?) / 864_000_000_000;
        // From 1601 to the day that the usual count of days begins with a March, and from there by the calendar.
        let days = i64::try_from(days).ok()? - 134_774 + 719_468;
        let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        let day = (day - (153 * month + 2) / 5 + 1) as u8;
        let month = (if month < 10 { month + 3 } else { month - 9 }) as u8;
        let year = i32::try_from(year + era * 400 + i64::from(month <= 2)).ok()?;
        is_a_day(year, month, day).then_some((year, month, day))
    }

    /// The small picture, if it's a bitmap: as Windows keeps one on the clipboard, or a metafile that is nothing
    /// but one bitmap, which PowerPoint is said to have saved its first slide as. (Built from the formats'
    /// descriptions: no real presentation with one was at hand.) A drawing in a metafile isn't a bitmap.
    fn picture(&self, id: u32) -> Option<Vec<u8>> {
        let (0x47, value) = self.value(id)? else {
            return None;
        };
        let length = (number(value.get(..4)?) as usize).min(value.len() - 4);
        let value = &value[4..][..length];
        // -1 says that a number of Windows' clipboard follows: 8 is a bitmap, 3 a metafile after eight bytes.
        if number(value.get(..4)?) != u32::MAX {
            return None;
        }
        let bitmap = match number(value.get(4..8)?) {
            8 => value.get(8..)?,
            3 => bitmap_of_a_metafile(value.get(16..)?)?,
            _ => return None,
        };
        as_a_file(bitmap)
    }
}

/// The bitmap in a metafile that's nothing but that: one record that draws a bitmap and makes up nearly all of it.
fn bitmap_of_a_metafile(metafile: &[u8]) -> Option<&[u8]> {
    // The header says its own length in words. Each record has its length in words, then what it does.
    let mut at = usize::from(u16::from_le_bytes([*metafile.get(2)?, *metafile.get(3)?])) * 2;
    for _ in 0..MOST_RECORDS {
        let record = metafile.get(at..)?;
        let length = (number(record.get(..4)?) as usize).checked_mul(2)?;
        // How many bytes stand between what it does and the bitmap, for the three records that draw one.
        let before = match u16::from_le_bytes([*record.get(4)?, *record.get(5)?]) {
            0x0F43 => 22,
            0x0B41 => 20,
            0x0940 => 16,
            0 => return None,
            _ => 0,
        };
        if before > 0 && length >= metafile.len() / 10 * 9 {
            return record.get(6 + before..length);
        }
        at = at.checked_add(length.max(6))?;
    }
    None
}

/// A bitmap as Windows keeps it in memory, made into a BMP file: the same bytes after a header of 14 that says how
/// long it is and where its pixels begin. Only the plain kind: a header of 40 bytes, and no packing.
fn as_a_file(bitmap: &[u8]) -> Option<Vec<u8>> {
    let header = bitmap.get(..40)?;
    let (width, height) = (number(&header[4..]) as i32, number(&header[8..]) as i32);
    let bits = u64::from(u16::from_le_bytes([header[14], header[15]]));
    let plain =
        number(header) == 40 && number(&header[16..]) == 0 && matches!(bits, 1 | 4 | 8 | 24 | 32);
    if !plain || width <= 0 || height == 0 {
        return None;
    }
    // Up to 8 bits a pixel there's a table of colours: as many as it says, or all that the bits can name. The
    // header goes into the file as it is, and whoever decodes that goes by it: one that says more colours than its
    // bits can name isn't handed on.
    let colours = match (bits <= 8, u64::from(number(&header[32..]))) {
        (false, _) => 0,
        (true, 0) => 1 << bits,
        (true, said) if said <= 1 << bits => said,
        (true, _) => return None,
    };
    let row = (u64::from(width.unsigned_abs()) * bits).div_ceil(32) * 4;
    let pixels = 40 + colours * 4;
    let all = row.checked_mul(u64::from(height.unsigned_abs()))?;
    let all = usize::try_from(all.checked_add(pixels)?).ok()?;
    if all > bitmap.len() || all + 14 > MOST_IN_A_PICTURE {
        return None;
    }
    let mut file = b"BM".to_vec();
    file.extend((all as u32 + 14).to_le_bytes());
    file.extend([0; 4]);
    file.extend((pixels as u32 + 14).to_le_bytes());
    file.extend(&bitmap[..all]);
    Some(file)
}
