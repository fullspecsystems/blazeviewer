//! BinHex 4.0 (`.hqx`): a Mac's file as lines of plain letters, for the mail and the news of a time when those carried
//! nothing else. Nearly every archive on the old public collections is a `.sit.hqx`.
//!
//! Inside the letters, six bits each, is a stream with runs packed the way StuffIt's oldest method packs them. Unpacked,
//! it's the file's name, type and creator, the lengths of its two forks, and then the forks, each with a sum after it.
//! There's no way to a byte in the middle but through everything before it, so the data fork is unpacked whole, into
//! memory, and whoever asks says how much that may be.

use crate::{crc, Why};

/// The line every BinHex file has before its letters. Mail and news put their own lines before it.
const BANNER: &[u8] = b"(This file must be converted with BinHex";

/// The 64 letters, in the order of the six bits they stand for.
const LETTERS: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";

/// A file that was inside BinHex: what a Mac knew of it, and its data fork.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwrapped {
    /// Its name from Mac Roman, as it was.
    pub name: String,
    pub kind: [u8; 4],
    pub creator: [u8; 4],
    /// The data fork, which is the archive when the file is one.
    pub data: Vec<u8>,
    /// How long its resource fork is. It isn't unpacked.
    pub resource_length: u64,
    /// The sums over the header and over the data fork are right.
    pub whole: bool,
}

/// Whether a file's first bytes say it's BinHex. A few kilobytes are enough, also for one that came by mail.
pub fn is_binhex(head: &[u8]) -> bool {
    head.windows(BANNER.len()).any(|window| window == BANNER)
}

/// Unwraps a BinHex file: its header and its data fork, of at most `most` bytes.
pub fn from_binhex(text: &[u8], most: u64) -> Result<Unwrapped, Why> {
    through(text, Taker::for_all_of(text, most))?.done()
}

/// For the tests: how much room was set aside for what a text holds, whether all of it then came or not.
#[cfg(test)]
pub(crate) fn room_set_aside(text: &[u8], most: u64) -> usize {
    let taker = through(text, Taker::for_all_of(text, most)).ok();
    let about = taker.and_then(|taker| taker.about);
    about.map_or(0, |about| about.data.capacity())
}

/// How many bytes a BinHex file says its data fork has, by its header alone: nothing of the fork is unwrapped. `None`
/// where there's no header to read. For whoever has to say how much room unwrapping would take.
pub fn binhex_holds(text: &[u8]) -> Option<u64> {
    let mut taker = Taker::new(u64::MAX);
    taker.only_header = true;
    let taker = through(text, taker).ok()?;
    taker.about.is_some().then_some(taker.data_length)
}

/// The text's letters as bytes, through their runs, each to the taker until it has what it wants.
fn through(text: &[u8], mut taker: Taker) -> Result<Taker, Why> {
    let banner = text
        .windows(BANNER.len())
        .position(|window| window == BANNER)
        .ok_or(Why::Damaged("it isn't BinHex"))?;
    // The letters begin at the first colon after the banner's line.
    let after = &text[banner..];
    let line_end = after
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .ok_or(Why::Damaged("it breaks off"))?;
    let colon = after[line_end..]
        .iter()
        .position(|&b| b == b':')
        .ok_or(Why::Damaged("it breaks off"))?;
    let letters = &after[line_end + colon + 1..];

    let mut six = [255u8; 256];
    for (value, &letter) in LETTERS.iter().enumerate() {
        six[usize::from(letter)] = value as u8;
    }
    // Letters to bytes, bytes through their runs, and each byte that comes out to whoever is next in line.
    let (mut bits, mut have) = (0u32, 0u32);
    let (mut last, mut marked) = (0u8, false);
    'letters: for &letter in letters {
        let value = match letter {
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            b':' => break,
            other => six[usize::from(other)],
        };
        if value == 255 {
            return Err(Why::Damaged("a letter that BinHex doesn't have"));
        }
        bits = bits << 6 | u32::from(value);
        have += 6;
        if have < 8 {
            continue;
        }
        have -= 8;
        let byte = (bits >> have) as u8;
        // A run: the mark, then how many there are in all. Nought after the mark is the mark itself.
        let (byte, times) = match (marked, byte) {
            (false, 0x90) => {
                marked = true;
                continue;
            }
            (false, byte) => (byte, 1),
            (true, 0) => (0x90, 1),
            (true, count) => (last, usize::from(count) - 1),
        };
        (marked, last) = (false, byte);
        for _ in 0..times {
            if taker.take(byte)? {
                break 'letters;
            }
        }
    }
    Ok(taker)
}

/// What the stream is made of, a byte at a time: the header, the data fork and its sum. It stops there.
struct Taker {
    most: u64,
    /// The most that the text can hold by its own length: see [`from_binhex`].
    room: usize,
    /// Whoever asks only wants to know what the header says.
    only_header: bool,
    header: Vec<u8>,
    /// Known once the header is whole.
    about: Option<Unwrapped>,
    data_length: u64,
    sum: Vec<u8>,
}

impl Taker {
    /// For unwrapping all that a text holds. Four letters are three bytes, and two bytes can make a run 254
    /// longer: no text holds more than 96 times its own length, whatever its header says.
    fn for_all_of(text: &[u8], most: u64) -> Taker {
        let mut taker = Taker::new(most);
        taker.room = text.len().saturating_mul(96);
        taker
    }

    fn new(most: u64) -> Taker {
        Taker {
            most,
            room: 0,
            only_header: false,
            header: Vec::with_capacity(96),
            about: None,
            data_length: 0,
            sum: Vec::with_capacity(2),
        }
    }

    /// Takes one byte. `true`: that was the last one wanted.
    fn take(&mut self, byte: u8) -> Result<bool, Why> {
        let Some(about) = &mut self.about else {
            self.header.push(byte);
            // The name's length comes first, and the header is 22 bytes longer than the name.
            let name_length = usize::from(self.header[0]);
            if !(1..=63).contains(&name_length) {
                return Err(Why::Damaged("its name can't be"));
            }
            if self.header.len() < name_length + 22 {
                return Ok(false);
            }
            let header = &self.header;
            let rest = &header[1 + name_length + 1..];
            let long = |at: usize| {
                u64::from(u32::from_be_bytes([
                    rest[at],
                    rest[at + 1],
                    rest[at + 2],
                    rest[at + 3],
                ]))
            };
            let (data_length, resource_length) = (long(10), long(14));
            let summed = u16::from_be_bytes([rest[18], rest[19]]);
            let whole = crc::xmodem(&header[..header.len() - 2]) == summed;
            if data_length > self.most {
                return Err(Why::TooLarge);
            }
            self.data_length = data_length;
            // Room for all of it at once: as much as the header says, and no more than the text can hold. Grown as
            // it comes, the old and the new room are both there at each step, and 250 MB took 386.
            let mut data = Vec::new();
            let room = usize::try_from(data_length).unwrap_or(usize::MAX);
            _ = data.try_reserve_exact(room.min(self.room));
            self.about = Some(Unwrapped {
                name: blaze_oldmac::name_from_mac_roman(&header[1..1 + name_length]),
                kind: rest[0..4].try_into().unwrap_or_default(),
                creator: rest[4..8].try_into().unwrap_or_default(),
                data,
                resource_length,
                whole,
            });
            return Ok(self.only_header);
        };
        if (about.data.len() as u64) < self.data_length {
            about.data.push(byte);
            return Ok(false);
        }
        self.sum.push(byte);
        Ok(self.sum.len() == 2)
    }

    fn done(self) -> Result<Unwrapped, Why> {
        let (Some(mut about), &[high, low]) = (self.about, &self.sum[..]) else {
            return Err(Why::Damaged("it breaks off"));
        };
        about.whole &= crc::xmodem(&about.data) == u16::from_be_bytes([high, low]);
        Ok(about)
    }
}
