//! Facts that stand at the beginning of a file, for formats that are known by their first bytes: Flash, dBASE, MIDI,
//! GIMP and large Photoshop documents.
//!
//! Each reads a few fixed places. Numbers that can't be right (a picture of no width, a table longer than its file)
//! mean that the file isn't what its ending says, and then nothing is said about it.

use std::io::{Read, Seek, SeekFrom};

use super::{
    count_row, day_row, fill, in_a_row, is_a_day, is_a_picture, label, row, with_commas, FileFacts,
    Within, MOST_IN_A_PICTURE,
};

pub(super) fn read<R: Read + Seek>(
    ending: &str,
    size: u64,
    head: &[u8],
    file: &mut Within<R>,
    facts: &mut FileFacts,
) {
    match ending {
        "swf" => flash(head, facts),
        "dbf" => dbase(size, head, facts),
        "mid" | "midi" => midi(head, facts),
        "xcf" => gimp(head, facts),
        "psb" => photoshop(head, file, facts),
        _ => {}
    }
}

/// The width and height of a picture, if they're ones a picture can have.
fn dimensions(facts: &mut FileFacts, width: u64, height: u64) {
    let fine = |side: u64| (1..=1_000_000).contains(&side);
    if fine(width) && fine(height) {
        row(facts, label::DIMENSIONS, &format!("{width} × {height}"));
    }
}

/// A Flash movie: which Flash it's for, how large its stage is, how fast it plays and how many frames its main
/// line has. The stage is packed by the bit, and in all but the oldest movies by zlib as well.
fn flash(head: &[u8], facts: &mut FileFacts) {
    let &[packing @ (b'F' | b'C' | b'Z'), b'W', b'S', version, ..] = head else {
        return;
    };
    row(facts, label::VERSION, &format!("Flash {version}"));
    let mut body = Vec::new();
    match packing {
        b'F' => body.extend(head.iter().skip(8).take(32)),
        // A few bytes of the beginning are enough, and no more are unpacked.
        b'C' => {
            let packed = head.get(8..).unwrap_or_default();
            _ = flate2::read::ZlibDecoder::new(packed)
                .take(32)
                .read_to_end(&mut body);
        }
        // Packed by LZMA since Flash 11, which nothing here unpacks.
        _ => return,
    }
    let bit = |at: usize| {
        body.get(at / 8)
            .map(|byte| i64::from(byte >> (7 - at % 8) & 1))
    };
    let number = |from: usize, bits: usize| -> Option<i64> {
        let mut n = 0;
        for at in from..from + bits {
            n = n << 1 | bit(at)?;
        }
        // The first bit is the sign.
        let negative = bits > 0 && n >> (bits - 1) & 1 == 1;
        Some(if negative { n - (1 << bits) } else { n })
    };
    // Five bits say how many bits each of the four edges has. They're in twentieths of a pixel.
    let stage = || -> Option<(usize, i64, i64)> {
        let bits = (0..5).try_fold(0usize, |n, at| Some(n << 1 | bit(at)? as usize))?;
        let edge = |i: usize| number(5 + i * bits, bits);
        let (left, right, top, bottom) = (edge(0)?, edge(1)?, edge(2)?, edge(3)?);
        Some((
            (5 + 4 * bits).div_ceil(8),
            (right - left) / 20,
            (bottom - top) / 20,
        ))
    };
    let Some((after, width, height)) = stage() else {
        return;
    };
    if let (Ok(width), Ok(height)) = (u64::try_from(width), u64::try_from(height)) {
        dimensions(facts, width, height);
    }
    // Then the frames in a second, as a fraction's byte and a whole one, and how many frames there are.
    if let Some(&[fraction, whole, low, high]) = body.get(after..after + 4) {
        let rate = f64::from(whole) + f64::from(fraction) / 256.0;
        if rate > 0.0 {
            let rate = format!("{rate:.2}");
            let rate = rate.trim_end_matches('0').trim_end_matches('.');
            row(facts, label::FRAME_RATE, &format!("{rate} fps"));
        }
        count_row(
            facts,
            label::FRAMES,
            u64::from(u16::from_le_bytes([low, high])),
        );
    }
}

/// The first byte of a dBASE table says which program's it is. These are the ones that were used.
const DBASE: [u8; 18] = [
    0x02, 0x03, 0x04, 0x05, 0x30, 0x31, 0x32, 0x43, 0x63, 0x7B, 0x83, 0x8B, 0x8C, 0x8E, 0xCB, 0xE5,
    0xF5, 0xFB,
];

/// A dBASE table: how many records, when it was last changed, and what its columns are called. It has no letters
/// to know it by, so the numbers have to fit the file.
fn dbase(size: u64, head: &[u8], facts: &mut FileFacts) {
    let &[kind, year, month, day, r0, r1, r2, r3, h0, h1, l0, l1, ..] = head else {
        return;
    };
    let records = u64::from(u32::from_le_bytes([r0, r1, r2, r3]));
    let (header, record) = (
        u64::from(u16::from_le_bytes([h0, h1])),
        u64::from(u16::from_le_bytes([l0, l1])),
    );
    // A table is its header and its records, and perhaps one byte that ends it.
    let fits = header >= 33 && record >= 1 && header + records * record <= size.saturating_add(1);
    if !DBASE.contains(&kind) || !fits {
        return;
    }
    row(facts, label::RECORDS, &with_commas(records));
    // The year is counted from 1900, and by some programs only its last two digits are there.
    let year = 1900 + i32::from(year);
    let year = if year < 1980 { year + 100 } else { year };
    if is_a_day(year, month, day) {
        day_row(facts, label::LAST_CHANGED, (year, month, day));
    }
    // Each column has 32 bytes, which begin with its name. A byte of 13 ends them.
    let columns = head.get(
        32..usize::try_from(header)
            .unwrap_or(usize::MAX)
            .min(head.len()),
    );
    let columns = columns.unwrap_or_default().chunks_exact(32);
    let columns = columns.take_while(|column| column[0] != 0x0D);
    let name = |column: &[u8]| {
        let name: Vec<u8> = column
            .iter()
            .take(11)
            .copied()
            .take_while(|&b| b != 0)
            .collect();
        let plain = !name.is_empty() && name.iter().all(|b| b.is_ascii_graphic() || *b == b' ');
        plain.then(|| String::from_utf8_lossy(&name).into_owned())
    };
    let names: Vec<String> = columns.map_while(name).collect();
    if let Some(line) = in_a_row(&names) {
        row(facts, label::COLUMNS, &line);
    }
}

/// A MIDI song: how many tracks it has.
fn midi(head: &[u8], facts: &mut FileFacts) {
    let &[b'M', b'T', b'h', b'd', 0, 0, 0, 6, _, _, high, low, ..] = head else {
        return;
    };
    count_row(
        facts,
        label::TRACKS,
        u64::from(u16::from_be_bytes([high, low])),
    );
}

/// A GIMP image: its width and height stand after the name and the version of the format.
fn gimp(head: &[u8], facts: &mut FileFacts) {
    let (Some(sizes), true) = (head.get(14..22), head.starts_with(b"gimp xcf ")) else {
        return;
    };
    let side = |at: usize| {
        u64::from(u32::from_be_bytes([
            sizes[at],
            sizes[at + 1],
            sizes[at + 2],
            sizes[at + 3],
        ]))
    };
    dimensions(facts, side(0), side(4));
}

/// The most notes that are gone through in a Photoshop document for the one with the small picture.
const MOST_NOTES: usize = 2000;
/// Photoshop's number for the note with the small picture, as a JPEG after 28 bytes about it.
const SMALL_PICTURE: u16 = 1036;

/// A large Photoshop document: its width and height, and the small picture that Photoshop keeps among its notes.
fn photoshop<R: Read + Seek>(head: &[u8], file: &mut Within<R>, facts: &mut FileFacts) {
    let (Some(about), true) = (head.get(14..30), head.starts_with(b"8BPS")) else {
        return;
    };
    let number = |at: usize| {
        u64::from(u32::from_be_bytes([
            about[at],
            about[at + 1],
            about[at + 2],
            about[at + 3],
        ]))
    };
    // Height first, then width.
    dimensions(facts, number(4), number(0));
    // After the colours' table come the notes: each with "8BIM", a number, a name and a length.
    let mut window = Window::new(WINDOW, MOST_WINDOWS);
    let at = 30 + number(12);
    small_picture(file, &mut window, at, facts);
    facts.cut_short |= window.moved == window.most;
}

/// Goes through a Photoshop document's notes, which begin at `at` with their length, for the small picture.
fn small_picture<R: Read + Seek>(
    file: &mut Within<R>,
    window: &mut Window,
    mut at: u64,
    facts: &mut FileFacts,
) {
    let Some(notes) = window.number(file, at) else {
        return;
    };
    let end = at.saturating_add(4).saturating_add(notes);
    at += 4;
    for _ in 0..MOST_NOTES {
        if at.saturating_add(12) > end {
            return;
        }
        let Some(&[b'8', b'B', b'I', b'M', high, low, name]) = window.get(file, at, 7) else {
            return;
        };
        // The name has its length in a byte before it, and both together are an even number of bytes.
        let name = (1 + u64::from(name)).next_multiple_of(2);
        let Some(length) = window.number(file, at + 6 + name) else {
            return;
        };
        let data = at + 6 + name + 4;
        if u16::from_be_bytes([high, low]) == SMALL_PICTURE {
            let picture = usize::try_from(length.saturating_sub(28)).unwrap_or(usize::MAX);
            if (1..=MOST_IN_A_PICTURE).contains(&picture) && data + length <= end {
                let mut bytes = vec![0u8; picture];
                if read_at(file, data + 28, &mut bytes) && is_a_picture(&bytes) {
                    facts.picture = Some(bytes);
                }
            }
            return;
        }
        at = data.saturating_add(length.next_multiple_of(2));
    }
    // More notes than are gone through: the small picture may be further on.
    facts.cut_short = true;
}

/// How much of the file a [`Window`] holds.
const WINDOW: usize = 64 << 10;
/// How often a window may be moved: the notes of a document lie close together, and a file that spreads them out
/// gets this many looks.
const MOST_WINDOWS: usize = 64;

/// A stretch of the file in memory, for small things that lie close together: one read for many of them.
pub(super) struct Window {
    from: u64,
    bytes: Vec<u8>,
    /// How many bytes it holds, and how often it may be moved.
    size: usize,
    most: usize,
    moved: usize,
}

impl Window {
    pub(super) fn new(size: usize, most: usize) -> Self {
        Window {
            from: 0,
            bytes: Vec::new(),
            size,
            most,
            moved: 0,
        }
    }

    /// `count` bytes at a place in the file. The window is moved there if they aren't in it. None: the file ends
    /// before, a limit does, or the window has been moved too often.
    pub(super) fn get<R: Read + Seek>(
        &mut self,
        file: &mut Within<R>,
        at: u64,
        count: usize,
    ) -> Option<&[u8]> {
        let inside = |window: &Window| {
            let end = window.from + window.bytes.len() as u64;
            at >= window.from && at.checked_add(count as u64).is_some_and(|to| to <= end)
        };
        if !inside(self) {
            if self.moved == self.most || file.seek(SeekFrom::Start(at)).is_err() {
                return None;
            }
            self.moved += 1;
            self.bytes.resize(self.size.max(count), 0);
            let got = fill(file, &mut self.bytes);
            self.bytes.truncate(got);
            self.from = at;
            if !inside(self) {
                return None;
            }
        }
        let from = usize::try_from(at - self.from).ok()?;
        self.bytes.get(from..from + count)
    }

    /// Four bytes at a place in the file as a number, the largest part first.
    fn number<R: Read + Seek>(&mut self, file: &mut Within<R>, at: u64) -> Option<u64> {
        let bytes = self.get(file, at, 4)?;
        Some(u64::from(u32::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3],
        ])))
    }
}

/// Reads `into` full from a place in the file. False if the file ends before, or a limit does.
pub(super) fn read_at<R: Read + Seek>(file: &mut Within<R>, at: u64, into: &mut [u8]) -> bool {
    file.seek(SeekFrom::Start(at)).is_ok() && fill(file, into) == into.len()
}
