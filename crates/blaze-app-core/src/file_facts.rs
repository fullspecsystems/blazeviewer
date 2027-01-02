//! What's known of a file that Blaze doesn't show (task #452): what it's called, a few facts that a person would
//! want to know about an old file, and the small picture that the program which made it has put inside. Somebody
//! without Numbers still gets an idea of what's in a spreadsheet.
//!
//! [`kind_by_name`] answers at once, from the name alone, for the card that comes with the selection. [`read`]
//! looks into the file on a worker and the facts follow.
//!
//! The rules, which the tests hold it to:
//! - **Limits from the start.** Every byte read from the file is counted ([`Limits::most_read`]), so is what comes
//!   out of a packed part, and no read begins once the time is up or the caller has called it off. A file says
//!   whatever it likes about itself, and none of that is believed before it's counted.
//! - **The picture is handed on as it lies there**: the bytes of a PNG, a JPEG, a GIF, a BMP or a WebP, known by how
//!   they begin, for the plain decoders. It's looked for under names that stand here and never under a name that the file gives, and no
//!   name decides what reads it.
//! - **Nothing starts and nothing is written.** No program, no helper, no file beside it.
//! - **Nothing is logged.** An author's name is for the card. [`FileFacts`] doesn't print its values when it's
//!   printed for a log.
//!
//! ZIP packages are in [`zipped`] (Office since 2007, OpenDocument, Pages, Numbers, Keynote, Sketch and the others
//! that keep a preview), and the formats known by their first bytes in [`first_bytes`].

mod first_bytes;
mod kinds;
mod old_office;
mod zipped;

#[cfg(test)]
mod attack_tests;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub use kinds::kind_by_name;

/// What's known of a file that Blaze doesn't show.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FileFacts {
    /// "Numbers Spreadsheet". By its name, corrected by what's in it. `None`: nobody knows.
    pub kind: Option<&'static str>,
    /// A few lines, in the order to show them.
    pub rows: Vec<Fact>,
    /// The picture that the program put into the file, as it lies there: the bytes of a PNG, a JPEG, a GIF, a BMP or
    /// a WebP, checked by how they begin, [`MOST_IN_A_PICTURE`] at most. For the decoders that go by content.
    pub picture: Option<Vec<u8>>,
    /// A limit of bytes or time ended the reading early, so there may be more to the file than this says.
    pub cut_short: bool,
}

/// The labels and how much there is, and never the values: an author's name doesn't belong in a log.
impl std::fmt::Debug for FileFacts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let labels: Vec<&str> = self.rows.iter().map(|row| row.label).collect();
        f.debug_struct("FileFacts")
            .field("kind", &self.kind)
            .field("rows", &labels)
            .field("picture", &self.picture.as_ref().map(Vec::len))
            .field("cut_short", &self.cut_short)
            .finish()
    }
}

/// One line of the card: "Author", and who.
#[derive(Clone, PartialEq, Eq)]
pub struct Fact {
    /// One of a fixed set of words, in Title Case: see the constants in [`label`].
    pub label: &'static str,
    /// The file's own words, as one line without control characters, [`MOST_IN_A_VALUE`] characters at most. A day is
    /// written as in "March 14, 2004".
    pub value: String,
    /// For a day: its year, month and day, for a host that writes dates its own way.
    pub day: Option<(i32, u8, u8)>,
}

impl std::fmt::Debug for Fact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fact({})", self.label)
    }
}

/// The labels, in the order their rows are shown.
pub mod label {
    pub const TITLE: &str = "Title";
    pub const AUTHOR: &str = "Author";
    pub const PAGES: &str = "Pages";
    pub const WORDS: &str = "Words";
    pub const SLIDES: &str = "Slides";
    pub const SHEETS: &str = "Sheets";
    pub const DIMENSIONS: &str = "Dimensions";
    pub const FRAMES: &str = "Frames";
    pub const FRAME_RATE: &str = "Frame Rate";
    pub const TRACKS: &str = "Tracks";
    pub const RECORDS: &str = "Records";
    pub const COLUMNS: &str = "Columns";
    pub const CREATED: &str = "Created";
    pub const LAST_CHANGED: &str = "Last Changed";
    pub const APPLICATION: &str = "Application";
    pub const VERSION: &str = "Version";

    /// All of them, in the order of the card.
    pub const ORDER: [&str; 16] = [
        TITLE,
        AUTHOR,
        PAGES,
        WORDS,
        SLIDES,
        SHEETS,
        DIMENSIONS,
        FRAMES,
        FRAME_RATE,
        TRACKS,
        RECORDS,
        COLUMNS,
        CREATED,
        LAST_CHANGED,
        APPLICATION,
        VERSION,
    ];
}

/// The most characters of a value.
pub const MOST_IN_A_VALUE: usize = 200;
/// The most bytes of the picture. The previews that programs keep have some hundred kilobytes.
pub const MOST_IN_A_PICTURE: usize = 4 << 20;

/// How much a file may cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes read from the file, all reads together.
    pub most_read: u64,
    /// The most that one packed part may come to when it's unpacked.
    pub most_in_a_part: usize,
    /// The most that all unpacked parts together may come to.
    pub most_unpacked: usize,
    /// The most files that a ZIP package may list.
    pub most_entries: u64,
    /// The longest it may take.
    pub longest: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            most_read: 8 << 20,
            most_in_a_part: 4 << 20,
            most_unpacked: 16 << 20,
            most_entries: 10_000,
            longest: Duration::from_secs(1),
        }
    }
}

/// Looks into a file for what's known of it. On a worker: it reads from the file, within `limits`, and ends early
/// when `stop` is set. `name` is the file's name with its ending, and `size` how many bytes the file has.
///
/// It never fails. A file that can't be read, or has nothing to say, has the name of its kind and no more.
pub fn read<R: Read + Seek>(
    name: &str,
    size: u64,
    file: &mut R,
    limits: &Limits,
    stop: &AtomicBool,
) -> FileFacts {
    let mut facts = FileFacts {
        kind: kind_by_name(name),
        ..FileFacts::default()
    };
    let (left, cut) = (Cell::new(limits.most_read), Cell::new(false));
    let mut file = Within {
        file,
        left: &left,
        cut: &cut,
        until: Instant::now() + limits.longest,
        stop,
    };
    let ending = kinds::ending_of(name).unwrap_or_default();
    let mut head = [0u8; HEAD];
    let got = match file.seek(SeekFrom::Start(0)) {
        Ok(_) => fill(&mut file, &mut head),
        Err(_) => 0,
    };
    let head = &head[..got];
    if let Some(kind) = kinds::by_content(&ending, head) {
        facts.kind = Some(kind);
    }
    if head.starts_with(b"PK\x03\x04") {
        zipped::read(&mut file, limits, &mut facts);
    } else if head.starts_with(old_office::BEGINS) {
        old_office::read(head, &mut file, &mut facts);
    } else {
        first_bytes::read(&ending, size, head, &mut file, &mut facts);
    }
    facts.cut_short |= cut.get();
    facts
        .rows
        .sort_by_key(|row| label::ORDER.iter().position(|&l| l == row.label));
    // The card has room for about six. What it says anyway, or what's missed least, goes first.
    for label in LEAST_WANTED {
        if facts.rows.len() > MOST_ROWS {
            facts.rows.retain(|row| row.label != label);
        }
    }
    facts.rows.truncate(MOST_ROWS);
    facts
}

/// The most rows of facts.
pub const MOST_ROWS: usize = 6;
/// What's left out when there are more, in this order. The day a file was last changed is on the card already, as
/// the file's own date.
const LEAST_WANTED: [&str; 5] = [
    label::LAST_CHANGED,
    label::VERSION,
    label::APPLICATION,
    label::FRAME_RATE,
    label::WORDS,
];

/// How much of a file's beginning is looked at for what it is.
const HEAD: usize = 4096;

/// Reads until `into` is full or the file ends. Returns how much came.
fn fill(file: &mut impl Read, into: &mut [u8]) -> usize {
    let mut got = 0;
    while got < into.len() {
        match file.read(&mut into[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    got
}

/// The file, within the limits. Every byte that's read is counted, and no read or seek begins after the bytes are
/// used up, the time is up or the caller has called it off. Then `cut` is set, for [`FileFacts::cut_short`].
///
/// What's left is in a cell, so that it can be made less while a reader holds the file: a ZIP's list is read by a
/// library, which is given no more than the list has ([`zipped`]).
struct Within<'a, R> {
    file: &'a mut R,
    left: &'a Cell<u64>,
    cut: &'a Cell<bool>,
    until: Instant,
    stop: &'a AtomicBool,
}

impl<R> Within<'_, R> {
    fn may_go_on(&self) -> io::Result<()> {
        let over = self.stop.load(Ordering::Relaxed) || Instant::now() >= self.until;
        if over || self.left.get() == 0 {
            self.cut.set(true);
            return Err(io::Error::other("a limit of the file's facts"));
        }
        Ok(())
    }
}

impl<R: Read> Read for Within<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        self.may_go_on()?;
        let most = into
            .len()
            .min(usize::try_from(self.left.get()).unwrap_or(usize::MAX));
        let n = self.file.read(&mut into[..most])?;
        self.left.set(self.left.get() - n as u64);
        Ok(n)
    }
}

impl<R: Seek> Seek for Within<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.may_go_on()?;
        self.file.seek(to)
    }
}

/// A row, if there's something to say: the value as one line, without control characters and not too long.
fn row(facts: &mut FileFacts, label: &'static str, value: &str) {
    if let Some(value) = one_line(value) {
        facts.rows.push(Fact {
            label,
            value,
            day: None,
        });
    }
}

/// A row for a day.
fn day_row(facts: &mut FileFacts, label: &'static str, day: (i32, u8, u8)) {
    facts.rows.push(Fact {
        label,
        value: day_in_words(day),
        day: Some(day),
    });
}

/// A row for how many there are of something, if there are any.
fn count_row(facts: &mut FileFacts, label: &'static str, count: u64) {
    if count > 0 {
        row(facts, label, &with_commas(count));
    }
}

/// A file's own words as one line: runs of white space and control characters become one space, and what's over
/// [`MOST_IN_A_VALUE`] characters ends in "…". None if nothing is left.
fn one_line(text: &str) -> Option<String> {
    let mut line = String::new();
    let mut count = 0;
    // The marks that turn the direction of writing around would reach into the label beside the value.
    let unseen = |c: char| {
        let turns = matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}');
        c.is_control() || turns
    };
    for word in text
        .split(|c: char| c.is_whitespace() || unseen(c))
        .filter(|w| !w.is_empty())
    {
        for c in (!line.is_empty())
            .then_some(' ')
            .into_iter()
            .chain(word.chars())
        {
            if count == MOST_IN_A_VALUE {
                line.push('…');
                return Some(line);
            }
            line.push(c);
            count += 1;
        }
    }
    (!line.is_empty()).then_some(line)
}

/// 1234567 as "1,234,567".
fn with_commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Names in a row: "Budget, Q1, Q2", and "and 12 more" where the line would get too long.
fn in_a_row(names: &[String]) -> Option<String> {
    let mut line = String::new();
    for (i, name) in names.iter().enumerate() {
        let Some(name) = one_line(name) else {
            continue;
        };
        let more = names.len() - i;
        if !line.is_empty() && line.chars().count() + name.chars().count() > MOST_IN_A_VALUE - 20 {
            line.push_str(&format!(" and {} more", with_commas(more as u64)));
            break;
        }
        if !line.is_empty() {
            line.push_str(", ");
        }
        line.push_str(&name);
    }
    (!line.is_empty()).then_some(line)
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "March 14, 2004".
fn day_in_words((year, month, day): (i32, u8, u8)) -> String {
    let month = MONTHS[usize::from(month.clamp(1, 12)) - 1];
    format!("{month} {day}, {year}")
}

/// Whether there's such a day, in the years that a file on somebody's drive can be from. Programs write nonsense
/// where they have no date: 1601, 1904, the year 0.
fn is_a_day(year: i32, month: u8, day: u8) -> bool {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    (1970..=2100).contains(&year) && (1..=days).contains(&day)
}

/// The day at the beginning of "2004-03-14T09:12:00Z", as Office and OpenDocument write a time.
fn day_of(text: &str) -> Option<(i32, u8, u8)> {
    let text = text.trim().as_bytes();
    let digits = |from: usize, to: usize| -> Option<u32> {
        let part = text.get(from..to)?;
        let all = part.iter().all(u8::is_ascii_digit);
        all.then(|| part.iter().fold(0, |n, d| n * 10 + u32::from(d - b'0')))
    };
    let dashes = text.get(4) == Some(&b'-') && text.get(7) == Some(&b'-');
    let (year, month, day) = (
        digits(0, 4)? as i32,
        digits(5, 7)? as u8,
        digits(8, 10)? as u8,
    );
    (dashes && is_a_day(year, month, day)).then_some((year, month, day))
}

/// Whether bytes begin as one of the pictures that a program's own preview is, and that the card's decoder takes:
/// PNG, JPEG, GIF, BMP or WebP. Nothing else is handed on, whatever its name.
fn is_a_picture(bytes: &[u8]) -> bool {
    // A BMP has two letters, then its length, and after 14 bytes a header of one of a few lengths.
    let bmp = || {
        let header = bytes.get(14..18);
        let header = header.map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        bytes.starts_with(b"BM") && matches!(header, Some(12 | 40 | 52 | 56 | 64 | 108 | 124))
    };
    let webp = || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WEBP"[..]);
    let gif = || bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || jpeg || gif() || bmp() || webp()
}
