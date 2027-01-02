//! The ways a fork is packed, by the number in its entry's header. Each takes the packed bytes and gives what they were,
//! and stops at the length it was told: what comes out is counted while it comes out, whatever a header promises.

use crate::Why;

/// Whether this crate unpacks a method. Those it doesn't are named, so that an entry can say why it can't be shown.
pub(crate) fn reads(method: u8) -> bool {
    matches!(method, 0..=3 | 13 | 15)
}

/// Unpacks as `unpack` does, and says whether the packing's own sum holds, for the one way of packing that keeps a sum
/// of its own in the fork (method 15).
pub(crate) fn unpack_with_sum(
    method: u8,
    packed: &[u8],
    most: usize,
    go_on: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Option<bool>), Why> {
    match method {
        15 => {
            crate::arsenic::unpack(packed, most, go_on).map(|(bytes, holds)| (bytes, Some(holds)))
        }
        other => unpack(other, packed, most).map(|bytes| (bytes, None)),
    }
}

/// Unpacks `packed` into at most `most` bytes. More than that is a fault of the archive, not a reason to go on.
pub(crate) fn unpack(method: u8, packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    match method {
        0 => match packed.len() <= most {
            true => Ok(packed.to_vec()),
            false => Err(Why::Damaged("more bytes than its header says")),
        },
        1 => run_length(packed, most),
        2 => lzw(packed, most),
        3 => crate::huffman::unpack(packed, most),
        13 => crate::lz_huffman::unpack(packed, most),
        other => Err(Why::Method(other)),
    }
}

/// The oldest packing: the byte 0x90 says "the byte before me, so many times in all", and 0x90 with a nought after it is
/// that byte itself.
fn run_length(packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    const MARK: u8 = 0x90;
    // Memory grows with what comes out, never by the number in the header.
    let mut out = Vec::with_capacity(most.min(packed.len().saturating_mul(2)).min(1 << 20));
    let mut last = 0u8;
    let mut bytes = packed.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte != MARK {
            if out.len() >= most {
                return Err(Why::Damaged("more bytes than its header says"));
            }
            out.push(byte);
            last = byte;
            continue;
        }
        match bytes.next() {
            // The archive ends in the middle of a run.
            None => return Err(Why::Damaged("it breaks off")),
            Some(0) => {
                if out.len() >= most {
                    return Err(Why::Damaged("more bytes than its header says"));
                }
                out.push(MARK);
                last = MARK;
            }
            // One of the run is there already.
            Some(count) => {
                let more = usize::from(count) - 1;
                if out.len() + more > most {
                    return Err(Why::Damaged("more bytes than its header says"));
                }
                out.resize(out.len() + more, last);
            }
        }
    }
    Ok(out)
}

/// Method 2: the packing of Unix's `compress`, with codes of 9 to 14 bits and a code that empties the table, and without
/// the three bytes that a `.Z` file begins with.
///
/// Codes stand for strings: the first 256 for single bytes, and each new one for an earlier string and one byte more.
/// `compress` writes them in groups of eight, and whenever codes get a bit longer or the table is emptied, what's left of
/// the group is thrown away. That's followed to the letter here, or everything after the first such place comes out wrong.
fn lzw(packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    const MOST_BITS: u32 = 14;
    const CLEAR: usize = 256;
    const TABLE: usize = 1 << MOST_BITS;
    let mut out = Vec::with_capacity(most.min(packed.len().saturating_mul(3)).min(1 << 20));
    // For each code, the code of the string it begins with and the byte it ends with.
    let mut begins = vec![0u16; TABLE];
    let mut ends: Vec<u8> = (0..TABLE).map(|code| code as u8).collect();
    let (mut bits, mut next_free, mut emptied) = (9u32, CLEAR + 1, false);
    let mut top = (1usize << bits) - 1;
    // The group of eight codes that's being read: its bytes, how many bits of them are codes, and how far in we are.
    let (mut group, mut group_bits, mut offset, mut at) = ([0u8; 16], 0u32, 0u32, 0usize);
    let mut code = |next_free: usize, emptied: &mut bool| -> Option<usize> {
        if *emptied || offset >= group_bits || next_free > top {
            if next_free > top {
                bits += 1;
                top = if bits == MOST_BITS {
                    TABLE
                } else {
                    (1 << bits) - 1
                };
            }
            if *emptied {
                bits = 9;
                top = (1 << bits) - 1;
                *emptied = false;
            }
            let size = (packed.len() - at).min(bits as usize);
            if size == 0 {
                return None;
            }
            group = [0; 16];
            group[..size].copy_from_slice(&packed[at..at + size]);
            at += size;
            offset = 0;
            // Only whole codes: the last few bits of a short group are none.
            group_bits = ((size as u32) << 3).saturating_sub(bits - 1);
            if group_bits == 0 {
                return None;
            }
        }
        let byte = (offset / 8) as usize;
        let three = u32::from(group[byte])
            | u32::from(group[byte + 1]) << 8
            | u32::from(group[byte + 2]) << 16;
        offset += bits;
        Some((three >> ((offset - bits) % 8)) as usize & ((1 << bits) - 1))
    };
    let Some(first) = code(next_free, &mut emptied) else {
        return Ok(out);
    };
    let (mut last, mut final_byte) = (first, first as u8);
    if most == 0 {
        return Err(Why::Damaged("more bytes than its header says"));
    }
    out.push(final_byte);
    let mut stack = Vec::with_capacity(256);
    while let Some(mut this) = code(next_free, &mut emptied) {
        if this == CLEAR {
            begins[..256].fill(0);
            emptied = true;
            next_free = CLEAR;
            match code(next_free, &mut emptied) {
                Some(after) => this = after,
                None => break,
            }
        }
        let read = this;
        stack.clear();
        // A code that isn't in the table yet is the string before it and that string's first byte once more.
        if this >= next_free {
            stack.push(final_byte);
            this = last;
        }
        while this >= 256 {
            // A string can't be longer than the table has codes. A damaged table can say otherwise, in a circle.
            if stack.len() > TABLE {
                return Err(Why::Damaged("its packing doesn't hold together"));
            }
            stack.push(ends[this]);
            this = usize::from(begins[this]);
        }
        final_byte = ends[this];
        stack.push(final_byte);
        if out.len() + stack.len() > most {
            return Err(Why::Damaged("more bytes than its header says"));
        }
        out.extend(stack.iter().rev());
        if next_free < TABLE {
            begins[next_free] = last as u16;
            ends[next_free] = final_byte;
            next_free += 1;
        }
        last = read;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_written_out() {
        // "a", then "a" four times in all, a real 0x90, and "b" three times in all.
        let packed = [b'x', b'a', 0x90, 4, 0x90, 0, b'b', 0x90, 3];
        assert_eq!(unpack(1, &packed, 100).unwrap(), b"xaaaa\x90bbb");
        // A run of the mark itself.
        assert_eq!(unpack(1, &[0x90, 0, 0x90, 3], 100).unwrap(), [0x90; 3]);
        assert_eq!(unpack(0, b"as it is", 100).unwrap(), b"as it is");
    }

    /// One sentence as the Mac's own `compress -b 14` packed it, without the three bytes that a `.Z` file begins with. (A
    /// sentence written here, packed by the system.)
    const SENTENCE: &[u8] =
        b"to be or not to be, that is the question: whether to be or not, to be or not to be.";
    const PACKED_BY_COMPRESS: &[u8] = &[
        0x74, 0xde, 0x80, 0x10, 0x53, 0x06, 0xc4, 0x1b, 0x39, 0x20, 0xdc, 0xbc, 0xa1, 0x03, 0x22,
        0xe0, 0xc0, 0x32, 0x2c, 0x1a, 0xa2, 0x09, 0xc3, 0x30, 0xcd, 0x1c, 0x89, 0x05, 0xe3, 0xd4,
        0x29, 0x33, 0x87, 0x4e, 0x9a, 0x37, 0x6e, 0x74, 0x80, 0xb8, 0x83, 0xa6, 0x0c, 0x9d, 0x92,
        0x08, 0x1d, 0x12, 0x34, 0x88, 0x50, 0x21, 0x9d, 0x88, 0x2a, 0x0b, 0x1e, 0x4c, 0xb8, 0xb0,
        0xa1, 0x40, 0x82, 0x2e, 0x00,
    ];

    #[test]
    fn what_compress_packed_is_unpacked() {
        assert_eq!(
            unpack(2, PACKED_BY_COMPRESS, SENTENCE.len()).unwrap(),
            SENTENCE
        );
        assert_eq!(unpack(2, &[], 10).unwrap(), b"");
        // It ends at the length it was told, and a stream that's cut off gives what it had.
        assert!(matches!(
            unpack(2, PACKED_BY_COMPRESS, 20),
            Err(Why::Damaged(_))
        ));
        let half = unpack(2, &PACKED_BY_COMPRESS[..30], SENTENCE.len()).unwrap();
        assert!(half.len() < SENTENCE.len() && SENTENCE.starts_with(&half));
    }

    /// Any bytes at all are unpacked to an end: codes for strings that aren't there, the code that empties the table again
    /// and again, a table whose strings go round in a circle.
    #[test]
    fn any_stream_of_codes_ends() {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        for round in 0..2000 {
            let length = 1 + round % 400;
            let bytes: Vec<u8> = (0..length)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    // Every third round has mostly the code that empties the table, which is 256: a nought and a one.
                    if round % 3 == 0 && i % 9 < 7 {
                        (i % 2) as u8
                    } else {
                        seed as u8
                    }
                })
                .collect();
            if let Ok(out) = unpack(2, &bytes, 5000) {
                assert!(out.len() <= 5000);
            }
        }
    }

    /// Against the program whose packing this is: Unix's `compress`, with codes of up to 14 bits. Its `.Z` file is three
    /// bytes and then the stream. Small texts, a long one whose words change on the way so that the table is emptied,
    /// noughts, and bytes with no pattern at all.
    #[test]
    #[ignore = "needs the system's compress"]
    fn what_compress_packs_comes_back() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let words = |count: usize, from: &[&str], random: &mut dyn FnMut() -> u64| -> Vec<u8> {
            (0..count)
                .flat_map(|_| {
                    from[(random() % from.len() as u64) as usize]
                        .bytes()
                        .chain(*b" ")
                })
                .collect()
        };
        let mut shifting = words(
            40_000,
            &[
                "the", "quick", "brown", "fox", "jumps", "over", "a", "lazy", "dog",
            ],
            &mut random,
        );
        shifting.extend((0..120_000).map(|_| random() as u8));
        shifting.extend(words(
            60_000,
            &["0101", "1100", "zzzz", "StuffIt", "1987"],
            &mut random,
        ));
        let inputs: Vec<Vec<u8>> = vec![
            b"a".to_vec(),
            b"to be or not to be, that is the question".to_vec(),
            words(
                1500,
                &["alpha", "beta", "gamma", "delta", "epsilon"],
                &mut random,
            ),
            shifting,
            vec![0u8; 100_000],
            (0..50_000).map(|_| random() as u8).collect(),
        ];
        for input in inputs {
            let mut compress = Command::new("compress")
                .args(["-b", "14", "-c", "-f"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("the system's compress");
            let mut stdin = compress.stdin.take().unwrap();
            let sent = input.clone();
            let writer = std::thread::spawn(move || stdin.write_all(&sent));
            let packed = compress.wait_with_output().unwrap().stdout;
            writer.join().unwrap().unwrap();
            assert_eq!(
                &packed[..3],
                &[0x1F, 0x9D, 0x80 | 14],
                "a .Z file of 14 bits, with a code that empties the table"
            );
            let back = unpack(2, &packed[3..], input.len())
                .unwrap_or_else(|why| panic!("{} bytes: {why}", input.len()));
            assert!(
                back == input,
                "{} bytes came back as {}",
                input.len(),
                back.len()
            );
        }
    }

    /// A few bytes can ask for 255 times as many. It ends where the header's length does, and never later.
    #[test]
    fn nothing_comes_out_past_the_length_it_was_told() {
        let mut bomb = vec![b'a'];
        bomb.extend([0x90, 255].repeat(1000));
        assert!(matches!(unpack(1, &bomb, 500), Err(Why::Damaged(_))));
        assert_eq!(unpack(1, &bomb, 1 + 254 * 1000).unwrap().len(), 254_001);
        assert!(matches!(unpack(0, b"too long", 3), Err(Why::Damaged(_))));
        assert!(matches!(
            unpack(1, &[b'a', 0x90], 100),
            Err(Why::Damaged(_))
        ));
        assert!(matches!(unpack(14, b"", 100), Err(Why::Method(14))));
    }
}
