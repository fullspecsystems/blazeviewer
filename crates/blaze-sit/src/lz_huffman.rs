//! Method 13, what StuffIt 3 and 4 packed with by default: strings that have occurred before are named by how long they
//! are and how far back, and everything is written in codes that are short for what's common.
//!
//! A fork begins with a byte that says which codes it uses: one of five sets that StuffIt has built in, or its own, which
//! then follow, written down in a code for codes. There are three: two for "this byte" or "a string of this length" (one
//! is used after a byte and the other after a string), and one for how far back the string is.

use crate::bits::{Bits, Code};
use crate::tables13::{FIRST, META, OFFSET, SECOND};
use crate::Why;

/// A byte, or a string of so many bytes: 256 bytes, 62 lengths, two more for long strings, and one that's never used.
const SYMBOLS: usize = 321;
/// How far back a string can be.
const WINDOW: usize = 1 << 16;

const BREAKS_OFF: Why = Why::Damaged("it breaks off");

/// Reads a code's lengths, written in the code for codes: a symbol is a length, or "one more", "one less", "not used", or
/// "the same again" once or many times.
fn written_code(count: usize, meta: &Code, bits: &mut Bits) -> Result<Code, Why> {
    let mut lengths = vec![0i32; count];
    let (mut length, mut at) = (0i32, 0usize);
    while at < count {
        match meta.next(bits).ok_or(BREAKS_OFF)? {
            31 => length = -1,
            32 => length += 1,
            33 => length -= 1,
            34 => {
                if bits.bit().ok_or(BREAKS_OFF)? == 1 {
                    lengths[at] = length;
                    at += 1;
                }
            }
            again @ (35 | 36) => {
                let times = match again {
                    35 => bits.number(3).ok_or(BREAKS_OFF)? + 2,
                    _ => bits.number(6).ok_or(BREAKS_OFF)? + 10,
                };
                for _ in 0..times {
                    if at < count {
                        lengths[at] = length;
                        at += 1;
                    }
                }
            }
            other => length = other as i32 + 1,
        }
        if at < count {
            lengths[at] = length;
        }
        at += 1;
    }
    Code::from_lengths(&lengths)
}

pub(crate) fn unpack(packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    let mut out = Vec::with_capacity(most.min(packed.len().saturating_mul(4)).min(1 << 20));
    if most == 0 {
        return Ok(out);
    }
    let mut bits = Bits::new(packed);
    let says = bits.number(8).ok_or(BREAKS_OFF)?;
    let (first, second, offset) = match says >> 4 {
        0 => {
            let meta = Code::from_codes(&META)?;
            let first = written_code(SYMBOLS, &meta, &mut bits)?;
            // The second may be the first once more: it's only read if the byte doesn't say so.
            let second = match says & 8 {
                0 => Some(written_code(SYMBOLS, &meta, &mut bits)?),
                _ => None,
            };
            let offset = written_code((says & 7) as usize + 10, &meta, &mut bits)?;
            (first, second, offset)
        }
        set @ 1..=5 => {
            let set = set as usize - 1;
            let lengths = |of: &[u8]| of.iter().map(|&l| i32::from(l)).collect::<Vec<_>>();
            let first = Code::from_lengths(&lengths(&FIRST[set]))?;
            let second = Code::from_lengths(&lengths(&SECOND[set]))?;
            (
                first,
                Some(second),
                Code::from_lengths(&lengths(OFFSET[set]))?,
            )
        }
        _ => return Err(Why::Damaged("a set of codes that StuffIt doesn't have")),
    };
    let mut after_a_string = false;
    while out.len() < most {
        let code = match (after_a_string, &second) {
            (true, Some(second)) => second,
            _ => &first,
        };
        let symbol = code.next(&mut bits).ok_or(BREAKS_OFF)?;
        after_a_string = symbol >= 256;
        let length = match symbol {
            0..=255 => {
                out.push(symbol as u8);
                continue;
            }
            256..=317 => symbol as usize - 256 + 3,
            318 => bits.number(10).ok_or(BREAKS_OFF)? as usize + 65,
            319 => bits.number(15).ok_or(BREAKS_OFF)? as usize + 65,
            _ => return Err(Why::Damaged("its packing doesn't hold together")),
        };
        let back = match offset.next(&mut bits).ok_or(BREAKS_OFF)? {
            0 => 1,
            1 => 2,
            wide @ 2..=16 => {
                (1usize << (wide - 1)) + bits.number(wide - 1).ok_or(BREAKS_OFF)? as usize + 1
            }
            _ => return Err(Why::Damaged("its packing doesn't hold together")),
        };
        if back > WINDOW {
            return Err(Why::Damaged("its packing doesn't hold together"));
        }
        // A string can reach back before the fork's first byte, where there are noughts, and can run into itself.
        for _ in 0..length.min(most - out.len()) {
            let byte = match out.len().checked_sub(back) {
                Some(from) => out[from],
                None => 0,
            };
            out.push(byte);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes what the reader reads: bits from each byte's lowest up.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        at: usize,
    }

    impl Writer {
        fn bit(&mut self, bit: u32) {
            if self.at.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= (bit as u8 & 1) << (self.at % 8);
            self.at += 1;
        }

        /// A number, its lowest bit first.
        fn number(&mut self, value: u32, count: u32) {
            (0..count).for_each(|place| self.bit(value >> place));
        }

        /// A code, its highest bit first.
        fn code(&mut self, (bits, length): (u32, u32)) {
            (0..length).rev().for_each(|place| self.bit(bits >> place));
        }
    }

    /// The codes that lengths give, by the rule alone: shortest first, symbols in their order.
    fn codes_of(lengths: &[u8]) -> Vec<(u32, u32)> {
        let mut codes = vec![(0, 0); lengths.len()];
        let mut next = 0u32;
        for length in 1..=32u32 {
            for (symbol, _) in lengths
                .iter()
                .enumerate()
                .filter(|(_, &l)| u32::from(l) == length)
            {
                codes[symbol] = (next, length);
                next += 1;
            }
            next = next.wrapping_mul(2);
        }
        codes
    }

    /// Packs bytes as method 13 does, with built-in set `set` (1 to 5), or with the same codes written out in the fork
    /// when `written`: strings that occurred before are named, everything else goes byte by byte.
    fn pack(bytes: &[u8], set: usize, written: bool) -> Vec<u8> {
        let (first, second, offset) = (
            codes_of(&FIRST[set - 1]),
            codes_of(&SECOND[set - 1]),
            codes_of(OFFSET[set - 1]),
        );
        let mut out = Writer::default();
        if written {
            out.number(OFFSET[set - 1].len() as u32 - 10, 8);
            for lengths in [&FIRST[set - 1][..], &SECOND[set - 1][..], OFFSET[set - 1]] {
                for &length in lengths {
                    // One symbol of the code for codes says "this length", and that's a code length written down.
                    let (bits, count) = META[length as usize - 1];
                    out.number(bits.into(), count.into());
                }
            }
        } else {
            out.number((set as u32) << 4, 8);
        }
        let farthest = 1usize << (OFFSET[set - 1].len() - 1);
        let (mut at, mut after_a_string) = (0usize, false);
        while at < bytes.len() {
            let code = if after_a_string { &second } else { &first };
            // The longest string that began earlier, looked for the slow way.
            let mut best = (0usize, 0usize);
            for back in 1..=at.min(farthest) {
                let same = (0..1000.min(bytes.len() - at))
                    .take_while(|&i| bytes[at + i] == bytes[at - back + i])
                    .count();
                if same > best.0 {
                    best = (same, back);
                }
            }
            let (length, back) = best;
            after_a_string = length >= 3;
            if length < 3 {
                out.code(code[bytes[at] as usize]);
                at += 1;
                continue;
            }
            match length {
                3..=64 => out.code(code[256 + length - 3]),
                _ => {
                    out.code(code[318]);
                    out.number(length as u32 - 65, 10);
                }
            }
            match back {
                1 => out.code(offset[0]),
                2 => out.code(offset[1]),
                _ => {
                    let wide = usize::BITS - (back - 1).leading_zeros();
                    out.code(offset[wide as usize]);
                    out.number((back - 1) as u32 - (1 << (wide - 1)), wide - 1);
                }
            }
            at += length;
        }
        out.bytes
    }

    fn sample() -> Vec<u8> {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let words = [
            "the ",
            "archive ",
            "of ",
            "1994 ",
            "holds ",
            "pictures ",
            "and ",
            "a ",
            "Read Me ",
            "\r",
        ];
        let mut bytes: Vec<u8> = (0..900)
            .flat_map(|_| words[(random() % 10) as usize].bytes())
            .collect();
        bytes.extend((0..600).map(|_| random() as u8));
        bytes.extend([7u8; 3000]);
        bytes.extend((0..400).flat_map(|_| words[(random() % 4) as usize].bytes()));
        bytes
    }

    /// Each of the five built-in sets of codes, and the same codes written out in the fork itself: bytes, strings from
    /// near and far, and a run that is a string reaching into itself.
    #[test]
    fn what_is_packed_comes_back() {
        let bytes = sample();
        for set in 1..=5 {
            for written in [false, true] {
                let packed = pack(&bytes, set, written);
                assert!(packed.len() < bytes.len(), "set {set}: it packs");
                let back = unpack(&packed, bytes.len())
                    .unwrap_or_else(|why| panic!("set {set}, written {written}: {why}"));
                assert!(back == bytes, "set {set}, written {written}");
            }
        }
        assert_eq!(unpack(&[], 0).unwrap(), b"");
    }

    /// A string can begin before the fork's first byte: there are noughts.
    #[test]
    fn a_string_from_before_the_beginning_is_noughts() {
        let (second, offset) = (codes_of(&SECOND[0]), codes_of(OFFSET[0]));
        let first = codes_of(&FIRST[0]);
        let mut out = Writer::default();
        out.number(1 << 4, 8);
        out.code(first[b'A' as usize]);
        // Five bytes from nine back, of which only one has been written.
        out.code(first[256 + 5 - 3]);
        out.code(offset[4]);
        out.number(0, 3);
        out.code(second[b'Z' as usize]);
        assert_eq!(unpack(&out.bytes, 7).unwrap(), [b'A', 0, 0, 0, 0, 0, b'Z']);
    }

    /// A fork that breaks off, a set that StuffIt doesn't have, and codes written down that can't be codes: each says
    /// that the fork is damaged. And it never gives more than it was told to.
    #[test]
    fn damage_is_said_and_nothing_runs_on() {
        let bytes = sample();
        let packed = pack(&bytes, 2, false);
        assert!(matches!(
            unpack(&packed[..packed.len() / 2], bytes.len()),
            Err(Why::Damaged("it breaks off"))
        ));
        assert!(matches!(unpack(&[], 5), Err(Why::Damaged(_))));
        for set in 6..16u8 {
            assert!(
                matches!(unpack(&[set << 4, 1, 2, 3], 50), Err(Why::Damaged(_))),
                "set {set}"
            );
        }
        assert_eq!(unpack(&packed, 100).unwrap(), &bytes[..100]);
        // Every symbol with a code of one bit: more codes than a bit can tell apart.
        let mut too_many = Writer::default();
        too_many.number(0, 8);
        (0..321).for_each(|_| too_many.number(META[0].0.into(), META[0].1.into()));
        assert!(matches!(
            unpack(&too_many.bytes, 50),
            Err(Why::Damaged("its codes don't hold together"))
        ));
    }

    /// Any bytes at all are unpacked to an end, with any first byte.
    #[test]
    fn any_bytes_end() {
        let mut seed = 0x0123_4567_89AB_CDEFu64;
        for round in 0..3000usize {
            let bytes: Vec<u8> = (0..1 + round % 700)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    // Half of the rounds use a built-in set, so that the bytes after it are taken as packed data.
                    if i == 0 && round % 2 == 0 {
                        ((1 + round % 5) as u8) << 4
                    } else {
                        seed as u8
                    }
                })
                .collect();
            if let Ok(out) = unpack(&bytes, 20_000) {
                assert!(out.len() <= 20_000);
            }
        }
    }
}
