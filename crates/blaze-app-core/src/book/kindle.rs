//! Kindle's books: MOBI 6, KF8, files that hold both, and the PalmDOC texts that came before them. All are Palm databases: a list of records, of which the first says what the
//! others are. Written from what is known of the format, with the help of Rachula's trial reader. No number in a file is believed: each is looked up with `get`.
//!
//! MOBI 6 is one long HTML text. Its links are places in it (`filepos`), so names are put there before it's read, and it's cut where the book has page breaks. KF8 has a text, too, but in
//! pieces: a skeleton for each part, and fragments that belong into it. Once they're put together, its links are also places in one long text.

use std::collections::HashMap;
use std::io::{Read, SeekFrom};
use std::ops::Range;

use super::epub::style_sheets;
use super::html::{self, Chapter, Links};
use super::shelf::File;
use super::style::Styles;
use super::{Book, Line, Trouble, Volume, INSIDE, MOST_IN_A_TITLE, MOST_LINES, MOST_PARTS};
use crate::text_file::markdown;

/// The most text.
const MOST: usize = 64 << 20;
/// The most of a record that isn't a picture.
const MOST_IN_A_RECORD: usize = 1 << 20;
/// A piece without a page break that's longer is cut at a heading or a paragraph.
const LONG: usize = 250_000;
/// Entries of a table.
const MOST_ENTRIES: usize = 200_000;
/// So many bytes may move while fragments are put into their skeletons. A real book's hardly move.
const MOST_MOVED: usize = 1 << 30;

fn be16(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes(two.try_into().ok()?)))
}

fn be32(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(four.try_into().ok()?) as usize)
}

/// A number in one or more bytes, of which the last has its highest bit set. Returns where it ends, too.
fn varint(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let mut value = 0usize;
    for (n, byte) in bytes.get(at..)?.iter().take(5).enumerate() {
        value = value << 7 | usize::from(byte & 127);
        if byte & 128 != 0 {
            return Some((value, at + n + 1));
        }
    }
    None
}

/// From `from` on.
fn find(bytes: &[u8], what: &[u8], from: usize) -> Option<usize> {
    let (first, rest) = (what.first()?, bytes.get(from..)?);
    let mut at = 0;
    while let Some(next) = rest
        .get(at..)?
        .iter()
        .position(|b| b.eq_ignore_ascii_case(first))
    {
        at += next;
        if rest.get(at..at + what.len())?.eq_ignore_ascii_case(what) {
            return Some(from + at);
        }
        at += 1;
    }
    None
}

struct Palm {
    file: Box<dyn File>,
    /// Where each record is.
    records: Vec<Range<u64>>,
    kind: [u8; 8],
    /// Of the whole file.
    size: usize,
}

impl Palm {
    fn open(mut file: Box<dyn File>) -> Option<Palm> {
        let end = file.seek(SeekFrom::End(0)).ok()?;
        file.rewind().ok()?;
        let mut head = [0; 78];
        file.read_exact(&mut head).ok()?;
        let count = be16(&head, 76)?;
        let mut table = Vec::new();
        file.by_ref()
            .take(8 * count as u64)
            .read_to_end(&mut table)
            .ok()?;
        let starts = table.chunks_exact(8).filter_map(|e| be32(e, 0));
        let starts: Vec<u64> = starts.map(|n| (n as u64).min(end)).collect();
        let ends = starts.iter().skip(1).copied().chain([end]);
        let records = starts
            .iter()
            .zip(ends)
            .map(|(from, to)| *from..to.max(*from));
        Some(Palm {
            records: records.collect(),
            kind: head[60..68].try_into().ok()?,
            size: end as usize,
            file,
        })
    }

    fn record(&mut self, n: usize, most: usize) -> Option<Vec<u8>> {
        let range = self.records.get(n)?.clone();
        let size = range.end - range.start;
        if size > most as u64 {
            return None;
        }
        self.file.seek(SeekFrom::Start(range.start)).ok()?;
        let mut bytes = Vec::new();
        self.file.by_ref().take(size).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }
}

/// PalmDOC's way of packing text. What makes no sense in it is left out.
fn unpack(packed: &[u8], to: &mut Vec<u8>) {
    let (begun, mut at) = (to.len(), 0);
    while let Some(&byte) = packed.get(at) {
        at += 1;
        match byte {
            1..=8 => {
                let end = (at + usize::from(byte)).min(packed.len());
                to.extend_from_slice(&packed[at..end]);
                at = end;
            }
            0 | 9..=127 => to.push(byte),
            192.. => to.extend([b' ', byte ^ 128]),
            128..=191 => {
                let Some(&next) = packed.get(at) else { return };
                at += 1;
                let pair = usize::from(byte) << 8 | usize::from(next);
                let (back, count) = (pair >> 3 & 2047, (pair & 7) + 3);
                // Only from this record.
                if back == 0 || back > to.len() - begun {
                    continue;
                }
                for _ in 0..count {
                    to.push(to[to.len() - back]);
                }
            }
        }
    }
}

/// Without what's behind the text of a record: a piece with its size for each higher bit of `flags`, and the rest of a letter that was cut.
fn without_trail(mut record: &[u8], flags: usize) -> &[u8] {
    for _ in 0..(flags >> 1).count_ones() {
        let mut size = 0;
        for (n, byte) in record.iter().rev().take(4).enumerate() {
            size |= usize::from(byte & 127) << (7 * n);
            if byte & 128 != 0 {
                break;
            }
        }
        record = &record[..record.len().saturating_sub(size)];
    }
    match record.last().filter(|_| flags & 1 != 0) {
        Some(last) => &record[..record.len().saturating_sub(usize::from(last & 3) + 1)],
        None => record,
    }
}

/// An entry of a table: its name, and what it says, by the numbers that the format has for that.
struct Entry {
    name: Vec<u8>,
    says: HashMap<u8, Vec<usize>>,
}

impl Entry {
    fn first(&self, tag: u8) -> Option<usize> {
        self.says.get(&tag)?.first().copied()
    }
}

/// A table that begins with this record, and the records with its words.
fn table(palm: &mut Palm, first: usize) -> Option<(Vec<Entry>, Vec<Vec<u8>>)> {
    let top = palm.record(first, MOST_IN_A_RECORD)?;
    let tagx = be32(&top, 4)?;
    if !top.starts_with(b"INDX") || !top.get(tagx..)?.starts_with(b"TAGX") {
        return None;
    }
    let (length, controls) = (be32(&top, tagx + 4)?, be32(&top, tagx + 8)?);
    let tags = top.get(tagx + 12..tagx.checked_add(length)?)?;
    let tags: Vec<&[u8]> = tags.chunks_exact(4).take(256).collect();
    let (records, words) = (be32(&top, 24)?, be32(&top, 52).unwrap_or(0));
    let mut entries = Vec::new();
    for n in 1..=records.min(palm.records.len()) {
        let record = palm.record(first + n, MOST_IN_A_RECORD)?;
        let (places, count) = (be32(&record, 20)?, be32(&record, 24)?);
        let place = |i: usize| match i < count {
            true => be16(&record, places.checked_add(4 + 2 * i)?),
            false => Some(places),
        };
        for i in 0..count.min(MOST_ENTRIES) {
            if entries.len() >= MOST_ENTRIES {
                return None;
            }
            let bytes = record.get(place(i)?..place(i + 1)?)?;
            entries.push(entry(bytes, &tags, controls)?);
        }
    }
    let words =
        (0..words.min(64)).map_while(|n| palm.record(first + 1 + records + n, MOST_IN_A_RECORD));
    Some((entries, words.collect()))
}

fn entry(bytes: &[u8], tags: &[&[u8]], controls: usize) -> Option<Entry> {
    let name = bytes.get(1..1 + usize::from(*bytes.first()?))?;
    let control = bytes.get(1 + name.len()..)?.get(..controls)?;
    let mut at = 1 + name.len() + controls;
    // First come the sizes of those that have one, and then what all of them say.
    let (mut wants, mut byte) = (Vec::new(), 0);
    for tag in tags {
        let (number, each, mask, last) = (tag[0], usize::from(tag[1]), tag[2], tag[3]);
        if last != 0 {
            byte += 1;
            continue;
        }
        let value = control.get(byte)? & mask;
        if value == 0 {
            continue;
        }
        if value == mask && mask.count_ones() > 1 {
            let (size, next) = varint(bytes, at)?;
            at = next;
            wants.push((number, None, size));
        } else {
            let count = usize::from(value >> mask.trailing_zeros()) * each;
            wants.push((number, Some(count), 0));
        }
    }
    let mut says = HashMap::new();
    for (number, count, size) in wants {
        let end = at.checked_add(size)?;
        let (mut values, mut seen) = (Vec::new(), 0);
        while count.map_or(at < end, |count| seen < count) {
            let (value, next) = varint(bytes, at)?;
            // Everything else is gone past. Two hundred thousand entries with 256 tags each would fill the memory.
            if matches!(number, 1 | 3 | 4 | 6) {
                values.push(value);
            }
            (at, seen) = (next, seen + 1);
        }
        if !values.is_empty() {
            says.insert(number, values);
        }
    }
    let name = name.to_vec();
    Some(Entry { name, says })
}

/// What the first record of a book says, or of one of two.
struct Header {
    /// The number of that record.
    at: usize,
    bytes: Vec<u8>,
    version: usize,
    utf8: bool,
    exth: HashMap<usize, Vec<u8>>,
}

impl Header {
    fn read(palm: &mut Palm, at: usize) -> Option<Header> {
        let bytes = palm.record(at, MOST_IN_A_RECORD)?;
        let is_mobi = bytes.get(16..20) == Some(b"MOBI");
        let length = be32(&bytes, 20).filter(|_| is_mobi).unwrap_or(0);
        let mut header = Header {
            at,
            version: if is_mobi { be32(&bytes, 36)? } else { 0 },
            utf8: is_mobi && be32(&bytes, 28) == Some(65001),
            exth: HashMap::new(),
            bytes,
        };
        header.exth = header.extras(16 + length).unwrap_or_default();
        Some(header)
    }

    fn extras(&self, at: usize) -> Option<HashMap<usize, Vec<u8>>> {
        let all = self.bytes.get(at..)?;
        if self.version == 0 || !all.starts_with(b"EXTH") {
            return None;
        }
        let (mut extras, mut at) = (HashMap::new(), 12);
        for _ in 0..be32(all, 8)?.min(10_000) {
            let Some((kind, size)) = be32(all, at).zip(be32(all, at + 4)) else {
                break;
            };
            let Some(says) = at.checked_add(size).and_then(|end| all.get(at + 8..end)) else {
                break;
            };
            extras.entry(kind).or_insert_with(|| says.to_vec());
            at += size;
        }
        Some(extras)
    }

    /// Another record, counted from this one. The format has a number of its own for none.
    fn record_at(&self, place: usize) -> Option<usize> {
        let n = be32(&self.bytes, place).filter(|n| *n != 0xFFFF_FFFF)?;
        self.at.checked_add(n)
    }

    fn words(&self, bytes: &[u8]) -> String {
        let words = match self.utf8 {
            true => String::from_utf8_lossy(bytes),
            false => {
                encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(bytes)
                    .0
            }
        };
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn extra(&self, kind: usize) -> Option<String> {
        let words = self.words(self.exth.get(&kind)?);
        (!words.is_empty()).then_some(words)
    }

    fn number(&self, kind: usize) -> Option<usize> {
        be32(self.exth.get(&kind)?, 0).filter(|n| *n != 0xFFFF_FFFF)
    }

    /// All of its text, unpacked.
    fn text(&self, palm: &mut Palm) -> Result<Vec<u8>, Trouble> {
        let number = |at| be16(&self.bytes, at).ok_or(Trouble::Damaged);
        if number(12)? != 0 {
            return Err(Trouble::Locked);
        }
        let packed = match number(0)? {
            1 => false,
            2 => true,
            _ => return Err(Trouble::Unknown),
        };
        let long = be32(&self.bytes, 20).is_some_and(|n| n >= 228);
        let flags = match self.version > 0 && long {
            true => number(242)?,
            false => 0,
        };
        let (mut text, mut taken) = (Vec::new(), 0);
        for n in 1..=number(8)? {
            let Some(record) = palm.record(self.at + n, MOST_IN_A_RECORD) else {
                break;
            };
            // Records that lie over each other are more than the file has.
            taken += record.len();
            if taken > palm.size {
                return Err(Trouble::Damaged);
            }
            let record = without_trail(&record, flags);
            match packed {
                true => unpack(record, &mut text),
                false => text.extend_from_slice(record),
            }
            if text.len() > MOST {
                return Err(Trouble::TooLarge);
            }
        }
        match text.iter().all(|b| *b == 0) {
            true => Err(Trouble::Damaged),
            false => Ok(text),
        }
    }
}

pub struct Kindle {
    palm: Palm,
    book: Book,
    utf8: bool,
    /// KF8 is written as XHTML, and MOBI 6 isn't.
    strict: bool,
    /// All of it, and where each part is in there.
    text: Vec<u8>,
    parts: Vec<Range<usize>>,
    /// Places that links or the contents lead to, in their order.
    places: Vec<usize>,
    /// Where each fragment of a KF8 is, as its links are counted from there.
    fragments: Vec<usize>,
    /// The style sheets of a KF8, by the number that its parts have for them.
    sheets: Vec<Range<usize>>,
    flows: Vec<u8>,
    /// The record of the first picture, and the number of the cover, which is a part of its own in front.
    pictures: usize,
    cover: Option<usize>,
}

impl Kindle {
    pub(super) fn open(file: Box<dyn File>) -> Result<Self, Trouble> {
        let mut palm = Palm::open(file).ok_or(Trouble::NoBook)?;
        if !matches!(&palm.kind, b"BOOKMOBI" | b"TEXtREAd") {
            return Err(Trouble::NoBook);
        }
        let first = Header::read(&mut palm, 0).ok_or(Trouble::Damaged)?;
        let pictures = first.record_at(108).unwrap_or(usize::MAX);
        // Many files have the old version first, and then the new one. The pictures are only there once, with the old one.
        let second = first.number(121).filter(|_| first.version < 8);
        let second = second.filter(|n| {
            let before = n.checked_sub(1).and_then(|n| palm.record(n, 64));
            before.is_some_and(|b| b.starts_with(b"BOUNDARY"))
        });
        let second = second.and_then(|n| Header::read(&mut palm, n));
        let second = second.filter(|h| h.version >= 8);
        let new = second.as_ref().or(Some(&first).filter(|h| h.version >= 8));
        let mut kindle = Kindle {
            palm,
            book: Book::default(),
            utf8: first.utf8,
            strict: false,
            text: Vec::new(),
            parts: Vec::new(),
            places: Vec::new(),
            fragments: Vec::new(),
            sheets: Vec::new(),
            flows: Vec::new(),
            pictures,
            cover: None,
        };
        let header = match new {
            Some(new) => match kindle.take_new(new) {
                // The old one is the same book.
                Err(why) if why == Trouble::Locked || second.is_none() => return Err(why),
                Err(_) => &first,
                Ok(()) => new,
            },
            None => &first,
        };
        if kindle.text.is_empty() {
            kindle.take_old(header)?;
        }
        kindle.about(header);
        kindle.contents(header);
        kindle.cover(header);
        Ok(kindle)
    }

    /// One long text, cut at its page breaks.
    fn take_old(&mut self, header: &Header) -> Result<(), Trouble> {
        self.text = header.text(&mut self.palm)?;
        self.utf8 = header.utf8;
        if header.version == 0 {
            self.as_plain_words();
        }
        self.cut();
        let (mut at, mut places) = (0, Vec::new());
        while let Some(found) = find(&self.text, b"filepos=", at) {
            at = found + 8;
            places.push(filepos(&self.text, at).0);
        }
        self.places = places;
        Ok(())
    }

    /// A PalmDOC text is no HTML: each of its lines is a paragraph. `&` is five times as long in there, and a whole book of them isn't one: it ends at [`MOST`].
    fn as_plain_words(&mut self) {
        let text = std::mem::take(&mut self.text);
        for line in text.split(|b| *b == b'\n') {
            if line.trim_ascii().is_empty() {
                continue;
            }
            self.text.extend(b"<p>");
            for byte in line {
                match byte {
                    b'<' => self.text.extend(b"&lt;"),
                    b'&' => self.text.extend(b"&amp;"),
                    0 => {}
                    byte => self.text.push(*byte),
                }
                if self.text.len() > MOST {
                    self.book.more = true;
                    return;
                }
            }
            self.text.extend(b"</p>\n");
        }
    }

    fn cut(&mut self) {
        let text = &self.text;
        let (mut from, mut next) = (0, find(text, b"<mbp:pagebreak", 0));
        while from < text.len() {
            let mut to = next.unwrap_or(text.len());
            // Without a page break for long, at a heading, or else at a paragraph.
            if to - from > LONG {
                let near = &text[..(from + 2 * LONG).min(to)];
                let begins = [&b"<h"[..], b"<p"].into_iter();
                let mut begins = begins.filter_map(|tag| find(near, tag, from + LONG));
                to = begins.next().unwrap_or(near.len());
            } else {
                next = next.and_then(|n| find(text, b"<mbp:pagebreak", n + 1));
            }
            if self.parts.len() + 1 >= MOST_PARTS {
                to = text.len();
                self.book.more = true;
            }
            self.parts.push(from..to);
            from = to;
        }
    }

    fn take_new(&mut self, header: &Header) -> Result<(), Trouble> {
        let raw = header.text(&mut self.palm)?;
        let (text, parts) = self.put_together(header, &raw).ok_or(Trouble::Damaged)?;
        (self.text, self.parts) = (text, parts);
        (self.utf8, self.strict) = (header.utf8, true);
        // Behind the text there are style sheets and drawings.
        let flow = header
            .record_at(192)
            .and_then(|n| self.palm.record(n, MOST_IN_A_RECORD));
        if let Some(flow) = flow.filter(|f| f.starts_with(b"FDST")) {
            let count = be32(&flow, 8).unwrap_or(0).min(MOST_PARTS);
            let one = |n: usize| Some(be32(&flow, 12 + 8 * n)?..be32(&flow, 16 + 8 * n)?);
            let good = |r: &Range<usize>| r.start <= r.end && r.end <= raw.len();
            self.sheets = (0..count).map_while(one).take_while(good).collect();
            self.flows = raw;
        }
        let (mut at, mut places) = (0, Vec::new());
        while let Some(found) = find(&self.text, b"kindle:pos:fid:", at) {
            at = found + 15;
            let end = (at + 40).min(self.text.len());
            let link = String::from_utf8_lossy(&self.text[at..end]);
            places.extend(self.place_in_a_fragment(&link));
        }
        self.places = places;
        Ok(())
    }

    /// The parts of a KF8: each is a skeleton with its fragments put into it.
    fn put_together(
        &mut self,
        header: &Header,
        raw: &[u8],
    ) -> Option<(Vec<u8>, Vec<Range<usize>>)> {
        let (fragments, _) = table(&mut self.palm, header.record_at(248)?)?;
        let (skeletons, _) = table(&mut self.palm, header.record_at(252)?)?;
        let place = |e: &Entry| std::str::from_utf8(&e.name).ok()?.parse::<usize>().ok();
        self.fragments = fragments.iter().map(|f| place(f).unwrap_or(0)).collect();
        let (mut text, mut parts) = (Vec::with_capacity(raw.len()), Vec::new());
        let (mut fragments, mut moved) = (fragments.iter().zip(&self.fragments), 0);
        // All of them together are the text, each piece once. Ten thousand that are the same piece aren't a book.
        let most = (2 * raw.len() + (1 << 20)).min(MOST);
        for skeleton in skeletons.iter().take(MOST_PARTS) {
            let [from, size, ..] = skeleton.says.get(&6)?[..] else {
                return None;
            };
            let mut at = from.checked_add(size)?;
            let skeleton_alone = raw.get(from..at)?;
            if text.len() + skeleton_alone.len() > most {
                return None;
            }
            let mut part = skeleton_alone.to_vec();
            for (fragment, place) in fragments.by_ref().take(skeleton.first(1)?) {
                let size = *fragment.says.get(&6)?.get(1)?;
                let words = raw.get(at..at.checked_add(size)?)?;
                let place = place.checked_sub(from).filter(|p| *p <= part.len())?;
                moved += part.len() - place;
                if moved > MOST_MOVED || text.len() + part.len() + words.len() > most {
                    return None;
                }
                part.splice(place..place, words.iter().copied());
                at += size;
            }
            let begins = text.len();
            text.append(&mut part);
            parts.push(begins..text.len());
        }
        (!parts.is_empty()).then_some((text, parts))
    }

    /// `0001:off:000000001A`, both numbers in base 32.
    fn place_in_a_fragment(&self, link: &str) -> Option<usize> {
        let (fragment, rest) = link.split_once(":off:")?;
        let digits = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        let fragment = usize::from_str_radix(fragment, 32).ok()?;
        let off = usize::from_str_radix(&rest[..digits], 32).ok()?;
        self.fragments.get(fragment)?.checked_add(off)
    }

    fn about(&mut self, header: &Header) {
        let name = || {
            let (at, size) = (be32(&header.bytes, 84)?, be32(&header.bytes, 88)?);
            let name = header.words(header.bytes.get(at..at.checked_add(size)?)?);
            (header.version > 0 && !name.is_empty()).then_some(name)
        };
        let book = &mut self.book;
        book.title = header.extra(503).or_else(name).unwrap_or_default();
        book.author = header.extra(100).unwrap_or_default();
        book.language = header.extra(524).unwrap_or_default();
        book.fixed = header.extra(122).is_some_and(|says| says == "true");
        book.format = match header.version {
            0 => "PalmDOC".into(),
            8.. => "Kindle (KF8)".into(),
            version => format!("Mobipocket {version}"),
        };
    }

    fn contents(&mut self, header: &Header) {
        let first = header.record_at(244).filter(|_| header.version > 0);
        let Some((entries, words)) = first.and_then(|n| table(&mut self.palm, n)) else {
            return self.sort_places();
        };
        for entry in entries.iter().take(MOST_LINES) {
            let title = entry.first(3).and_then(|at| {
                let words = words.get(at >> 16)?;
                let (size, from) = varint(words, at & 0xFFFF)?;
                let all = words.get(from..from.checked_add(size)?)?;
                // Each of 20,000 lines can have the same megabyte as its title.
                let words = header.words(&all[..size.min(4 * MOST_IN_A_TITLE)]);
                Some(words.chars().take(MOST_IN_A_TITLE).collect::<String>())
            });
            let fragment = entry.says.get(&6).and_then(|f| {
                let at = *self.fragments.get(*f.first()?)?;
                at.checked_add(f.get(1).copied().unwrap_or(0))
            });
            let place = fragment.or_else(|| entry.first(1).filter(|_| !self.strict));
            let Some(title) = title.filter(|t| !t.is_empty()) else {
                continue;
            };
            self.places.extend(place);
            self.book.contents.push(Line {
                level: entry.first(4).unwrap_or(0).min(255) as u8,
                title,
                part: place.and_then(|p| self.part_at(p)),
                name: place.map_or(String::new(), |p| format!("at{p}")),
            });
        }
        self.sort_places();
    }

    fn sort_places(&mut self) {
        self.places.sort_unstable();
        self.places.dedup();
        self.places.truncate(MOST_ENTRIES);
    }

    /// Which part has this place of the text.
    fn part_at(&self, place: usize) -> Option<usize> {
        let n = self.parts.partition_point(|p| p.end <= place);
        (n < self.parts.len()).then_some(n + usize::from(self.cover.is_some()))
    }

    /// A book's cover isn't in its text most of the time, so it comes first.
    fn cover(&mut self, header: &Header) {
        let cover = header.number(201).and_then(|n| n.checked_add(1));
        if let Some(n) = cover.filter(|n| self.read_picture(*n, MOST).is_some()) {
            self.cover = Some(n);
            self.book.cover = Some(n.to_string());
            let parts = self
                .book
                .contents
                .iter_mut()
                .filter_map(|l| l.part.as_mut());
            parts.for_each(|part| *part += 1);
        }
        let parts = self.parts.len() + usize::from(self.cover.is_some());
        self.book.parts = (1..=parts).map(|n| n.to_string()).collect();
    }

    /// Counted from 1.
    fn read_picture(&mut self, number: usize, most: usize) -> Option<Vec<u8>> {
        let record = self.pictures.checked_add(number.checked_sub(1)?)?;
        let bytes = self.palm.record(record, most)?;
        let kinds = [&b"\xff\xd8"[..], b"\x89PNG", b"GIF8", b"BM"];
        kinds.iter().any(|k| bytes.starts_with(k)).then_some(bytes)
    }

    /// A part with names where something leads to, and with the words for links and pictures that other books have.
    fn html(&self, part: usize, most: usize) -> Option<(Vec<u8>, bool)> {
        let whole = self.parts.get(part)?.clone();
        let range = whole.start..whole.end.min(whole.start.saturating_add(most));
        let bytes = &self.text[range.clone()];
        let first = self.places.partition_point(|p| *p < range.start);
        let after = self.places.partition_point(|p| *p < range.end);
        let (mut html, mut done) = (Vec::with_capacity(bytes.len() + 1024), 0);
        for place in &self.places[first..after] {
            let at = before_a_tag(bytes, place - range.start).max(done);
            self.copy(&bytes[done..at], &mut html);
            html.extend(format!("<a id=\"at{place}\"></a>").into_bytes());
            done = at;
        }
        self.copy(&bytes[done..], &mut html);
        Some((html, range.end < whole.end))
    }

    fn copy(&self, bytes: &[u8], html: &mut Vec<u8>) {
        if self.strict {
            return html.extend_from_slice(bytes);
        }
        let mut done = 0;
        while let Some(at) = find(bytes, b"filepos=", done) {
            let (place, end) = filepos(bytes, at + 8);
            pictures_by_number(&bytes[done..at], html);
            html.extend(format!("href=\"#at{place}\"").into_bytes());
            done = end;
        }
        pictures_by_number(&bytes[done..], html);
    }
}

/// The number after `filepos=`, and where it ends, with quotes or without.
fn filepos(bytes: &[u8], from: usize) -> (usize, usize) {
    let quote = |at: usize| usize::from(matches!(bytes.get(at), Some(b'"' | b'\'')));
    let mut at = from + quote(from);
    let mut place = 0usize;
    while let Some(digit) = bytes.get(at).filter(|b| b.is_ascii_digit()) {
        place = place
            .saturating_mul(10)
            .saturating_add(usize::from(digit - b'0'));
        at += 1;
    }
    (place, at + quote(at).min(quote(from)))
}

/// `recindex="00012"` is the picture with that number.
fn pictures_by_number(bytes: &[u8], html: &mut Vec<u8>) {
    let mut done = 0;
    while let Some(at) = find(bytes, b"recindex=", done) {
        html.extend_from_slice(&bytes[done..at]);
        html.extend(b"src=");
        done = at + 9;
    }
    html.extend_from_slice(&bytes[done..]);
}

/// A place within a tag is before it, and one within a letter as well.
fn before_a_tag(bytes: &[u8], at: usize) -> usize {
    let near = &bytes[at.saturating_sub(4000)..at];
    let in_a_tag = near.iter().rposition(|b| matches!(b, b'<' | b'>'));
    match in_a_tag.filter(|n| near[*n] == b'<') {
        Some(n) => at - (near.len() - n),
        None => {
            let goes_on = |at: usize| bytes.get(at).is_some_and(|b| b & 0xC0 == 0x80);
            (0..4)
                .map(|n| at.saturating_sub(n))
                .find(|at| !goes_on(*at))
                .unwrap_or(at)
        }
    }
}

impl Volume for Kindle {
    fn book(&self) -> &Book {
        &self.book
    }

    fn begins(&mut self, part: usize, most: usize) -> Option<(Chapter, bool)> {
        let part = match self.cover {
            Some(cover) if part == 0 => {
                let html = format!("<p><img src=\"{cover}\"/></p>");
                let chapter = html::chapter(&html, true, Styles::default(), self);
                return Some((chapter, false));
            }
            Some(_) => part - 1,
            None => part,
        };
        // Cut before it's made into letters: a byte that's none becomes three.
        let (html, cut) = self.html(part, most)?;
        let html = match self.utf8 {
            true => String::from_utf8_lossy(&html),
            false => {
                encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(&html)
                    .0
            }
        };
        let mut styles = Styles::default();
        for sheet in style_sheets(&html).iter().filter(|_| self.strict) {
            let number = sheet.strip_prefix("kindle:flow:").and_then(base_32);
            let sheet = number.and_then(|n| self.sheets.get(n)).cloned();
            if let Some(css) = sheet.and_then(|range| self.flows.get(range)) {
                let css = &css[..css.len().min(super::style::MOST)];
                styles.read(&String::from_utf8_lossy(css));
            }
        }
        let chapter = html::chapter(&html, self.strict, styles, self);
        let more = cut || chapter.more;
        Some((chapter, more))
    }

    fn picture(&mut self, word: &str, most: usize) -> Option<Vec<u8>> {
        let number = word.strip_prefix(INSIDE)?.parse().ok()?;
        self.read_picture(number, most)
    }
}

/// The number that a word begins with, up to `?` or `:`.
fn base_32(word: &str) -> Option<usize> {
    let end = word.find(['?', ':', '#']).unwrap_or(word.len());
    usize::from_str_radix(&word[..end], 32).ok()
}

impl Links for Kindle {
    fn link(&self, to: &str) -> String {
        if let markdown::Leads::Out(to) = markdown::leads(to) {
            return to;
        }
        let place = match to.strip_prefix("kindle:pos:fid:") {
            Some(link) => self.place_in_a_fragment(link),
            None => to.strip_prefix("#at").and_then(|n| n.parse().ok()),
        };
        let part = place.and_then(|place| Some((self.part_at(place)?, place)));
        part.map_or(String::new(), |(part, place)| {
            format!("{INSIDE}{part}#at{place}")
        })
    }

    fn picture(&self, from: &str) -> String {
        if let markdown::Leads::Out(to) = markdown::leads(from) {
            return to;
        }
        let number = match from.strip_prefix("kindle:embed:") {
            Some(number) => base_32(number),
            None => from.trim().parse().ok(),
        };
        number.map_or(String::new(), |n| format!("{INSIDE}{n}"))
    }
}

/// How many entries the first table has, and how many numbers they keep.
#[cfg(test)]
pub(super) fn entries_that_say_something(file: Box<dyn File>) -> Option<(usize, usize)> {
    let (all, _) = table(&mut Palm::open(file)?, 0)?;
    Some((all.len(), all.iter().map(|e| e.says.len()).sum()))
}

#[cfg(test)]
#[path = "kindle_tests.rs"]
mod tests;
