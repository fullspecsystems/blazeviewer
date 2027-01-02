//! Method 3: each byte is written as a code, short for the bytes that are common in this fork.
//!
//! A fork begins with its own code, written as the tree that the bits walk down: a 1 and eight bits are a byte, a 0 is a
//! fork in the tree, followed by what a 0 leads to and then what a 1 leads to. After the tree come the codes, one for each
//! byte of the file. Bits are read from each byte's highest down.

use crate::Why;

const BREAKS_OFF: Why = Why::Damaged("it breaks off");
const BROKEN: Why = Why::Damaged("its codes don't hold together");

/// A tree for all 256 bytes needs 255 forks. StuffIt's own go up to 256, with one byte in two places (6 of 780 real forks
/// looked at have that, and a limit of 255 called them damaged). This is four times that: one that asks for more is
/// damaged, or made to go on for ever. Walking down costs a bit of the fork for every step, whatever the tree's shape.
const MOST_FORKS: usize = 1024;
/// Marks a place in the tree as a byte. Without it, it's the number of another fork.
const BYTE: u16 = 0x8000;

struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<usize> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    fn byte(&mut self) -> Option<u16> {
        (0..8).try_fold(0, |byte, _| Some(byte << 1 | self.bit()? as u16))
    }
}

/// Reads the tree: its forks, and where it begins. Without calling itself, so that a tree of any shape costs no more than
/// its forks.
fn tree(bits: &mut Bits) -> Result<(Vec<[u16; 2]>, u16), Why> {
    let mut forks: Vec<[u16; 2]> = Vec::new();
    // The forks that aren't finished: which one, and which of its two sides comes next.
    let mut open: Vec<(usize, usize)> = Vec::new();
    loop {
        let mut read = match bits.bit().ok_or(BREAKS_OFF)? {
            1 => BYTE | bits.byte().ok_or(BREAKS_OFF)?,
            _ => {
                if forks.len() == MOST_FORKS {
                    return Err(BROKEN);
                }
                forks.push([0; 2]);
                open.push((forks.len() - 1, 0));
                continue;
            }
        };
        // What was read is one side of the last open fork. A fork with both sides is itself a side of the one before.
        loop {
            let Some((fork, side)) = open.last_mut() else {
                return Ok((forks, read));
            };
            forks[*fork][*side] = read;
            if *side == 0 {
                *side = 1;
                break;
            }
            read = *fork as u16;
            open.pop();
        }
    }
}

pub(crate) fn unpack(packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    let mut out = Vec::with_capacity(most.min(packed.len().saturating_mul(8)).min(1 << 20));
    if most == 0 {
        return Ok(out);
    }
    let mut bits = Bits {
        bytes: packed,
        at: 0,
    };
    let (forks, begins) = tree(&mut bits)?;
    // A file of one byte over and over has a tree that's only that byte, and its codes take no bits at all.
    if begins & BYTE != 0 {
        out.resize(most, begins as u8);
        return Ok(out);
    }
    while out.len() < most {
        let mut at = begins;
        while at & BYTE == 0 {
            at = forks[at as usize][bits.bit().ok_or(BREAKS_OFF)?];
        }
        out.push(at as u8);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs as method 3 does, with a tree made the usual way: the two rarest go under one fork, again and again.
    fn pack(bytes: &[u8]) -> Vec<u8> {
        enum Tree {
            Byte(u8),
            Fork(Box<Tree>, Box<Tree>),
        }
        fn walk(tree: &Tree, path: Vec<bool>, bits: &mut Vec<bool>, codes: &mut [Vec<bool>]) {
            match tree {
                Tree::Byte(byte) => {
                    bits.push(true);
                    bits.extend((0..8).rev().map(|place| byte >> place & 1 == 1));
                    codes[*byte as usize] = path;
                }
                Tree::Fork(nought, one) => {
                    bits.push(false);
                    walk(nought, [path.clone(), vec![false]].concat(), bits, codes);
                    walk(one, [path, vec![true]].concat(), bits, codes);
                }
            }
        }
        let mut counts = [0usize; 256];
        bytes.iter().for_each(|&byte| counts[byte as usize] += 1);
        let mut trees: Vec<(usize, Tree)> = (0..=255u8)
            .filter(|&byte| counts[byte as usize] > 0)
            .map(|byte| (counts[byte as usize], Tree::Byte(byte)))
            .collect();
        while trees.len() > 1 {
            trees.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
            let (a, b) = (trees.pop().unwrap(), trees.pop().unwrap());
            trees.push((a.0 + b.0, Tree::Fork(Box::new(a.1), Box::new(b.1))));
        }
        let (mut bits, mut codes) = (Vec::new(), vec![Vec::new(); 256]);
        if let Some((_, tree)) = trees.first() {
            walk(tree, Vec::new(), &mut bits, &mut codes);
        }
        bytes
            .iter()
            .for_each(|&byte| bits.extend(&codes[byte as usize]));
        bits.chunks(8)
            .map(|eight| {
                eight
                    .iter()
                    .enumerate()
                    .fold(0u8, |byte, (i, &bit)| byte | u8::from(bit) << (7 - i))
            })
            .collect()
    }

    fn sample() -> Vec<u8> {
        let mut seed = 0x6A09_E667_F3BC_C908u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut bytes: Vec<u8> = (0..4000)
            .map(|_| b"  eeeetttaaoinshrdlu.\r"[(random() % 22) as usize])
            .collect();
        bytes.extend((0..600).map(|_| random() as u8));
        bytes
    }

    #[test]
    fn what_is_packed_comes_back() {
        let bytes = sample();
        let packed = pack(&bytes);
        assert!(packed.len() < bytes.len());
        assert!(unpack(&packed, bytes.len()).unwrap() == bytes);
        // Two different bytes: the smallest tree with a fork.
        assert_eq!(unpack(&pack(b"abba"), 4).unwrap(), b"abba");
        assert_eq!(unpack(&[], 0).unwrap(), b"");
        // It stops at the length it was told, whatever codes come after.
        assert_eq!(unpack(&packed, 100).unwrap(), &bytes[..100]);
    }

    /// One byte over and over: the tree is that byte, and no code takes a bit.
    #[test]
    fn a_file_of_one_byte_has_a_tree_of_one_byte() {
        let packed = pack(&[b'A'; 500]);
        assert_eq!(packed, [0b1010_0000, 0b1000_0000]);
        assert_eq!(unpack(&packed, 500).unwrap(), [b'A'; 500]);
    }

    /// A tree that never ends (The Unarchiver 1.10.7 crashes on it), one that ends nowhere, and codes that break off.
    #[test]
    fn damage_is_said() {
        assert_eq!(unpack(&[0u8; 100_000], 209), Err(BROKEN));
        assert_eq!(unpack(&[0u8; 20], 209), Err(BREAKS_OFF));
        assert_eq!(unpack(&[], 5), Err(BREAKS_OFF));
        let bytes = sample();
        let packed = pack(&bytes);
        assert_eq!(
            unpack(&packed[..packed.len() / 2], bytes.len()),
            Err(BREAKS_OFF)
        );
        let all: Vec<u8> = (0..=255).collect();
        assert!(unpack(&pack(&all), 256).unwrap() == all);
    }

    /// StuffIt writes trees with one byte in two places: 256 forks, which is one more than 256 bytes need. Here as a row
    /// of forks, each with a byte on one side and the next fork on the other, and byte 0 once more at the very end.
    #[test]
    fn a_tree_with_one_byte_twice_is_read() {
        let mut bits: Vec<bool> = Vec::new();
        for byte in 0..=255u8 {
            bits.push(false);
            bits.push(true);
            bits.extend((0..8).rev().map(|place| byte >> place & 1 == 1));
        }
        bits.push(true);
        bits.extend([false; 8]);
        // Three codes: the byte 2 (two ones and a nought), the byte 0 (a nought), and the other byte 0 (256 ones).
        bits.extend([true, true, false, false]);
        bits.extend([true; 256]);
        let packed: Vec<u8> = bits
            .chunks(8)
            .map(|eight| {
                eight
                    .iter()
                    .enumerate()
                    .fold(0u8, |byte, (i, &bit)| byte | u8::from(bit) << (7 - i))
            })
            .collect();
        assert_eq!(unpack(&packed, 3).unwrap(), [2, 0, 0]);
    }

    #[test]
    fn any_bytes_end() {
        let mut seed = 0x0BAD_5EED_0BAD_5EEDu64;
        for round in 0..3000usize {
            let bytes: Vec<u8> = (0..1 + round % 600)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    // Every other round has few ones, which makes deep trees.
                    if round % 2 == 0 {
                        seed as u8 & (seed >> 8) as u8 & (seed >> 16) as u8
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
