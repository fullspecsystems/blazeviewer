//! Method 15, "Arsenic", what StuffIt 5 packed with by default: the file goes through in blocks, and each block is
//! sorted so that equal bytes come together (the Burrows-Wheeler transform), written as how far back each byte was last
//! seen, and those numbers are packed with an arithmetic coder whose tables learn as they go.
//!
//! Unpacking goes the other way, four steps for each block:
//! 1. the arithmetic coder gives selectors and numbers, and runs of noughts;
//! 2. each number is a place in a list of all bytes, whose byte then moves to the front (move-to-front);
//! 3. the block is put back in its order, from the one place the packer wrote down;
//! 4. runs are written out: after four equal bytes comes a count of how many more there are.
//!
//! A block may also be "randomized": at places a fixed table gives, a byte's lowest bit was turned round.
//!
//! The fork ends with a sum of everything that came out (CRC-32), which is the only one such a fork has.
//!
//! Written from a description of the format, with the Apache-licensed `sit-algos` as the second opinion. The table for
//! randomized blocks is the format's own and was taken from there (`tables15.rs`).

use crate::tables15::STEPS;
use crate::Why;

const BREAKS_OFF: Why = Why::Damaged("it breaks off");
const BROKEN: Why = Why::Damaged("its packing doesn't hold together");

/// The arithmetic coder counts in 26 bits.
const BITS: u32 = 26;
const ONE: u32 = 1 << (BITS - 1);
const HALF: u32 = 1 << (BITS - 2);
/// A packer writes a few bits more than a reader needs, or a few less. This many noughts are read past the end before
/// the fork counts as broken off.
const SLACK: usize = 64;

/// What the coder has seen of each symbol so far. Common ones get short codes, and the counts are halved now and then
/// so that what was common long ago is forgotten.
struct Model {
    first: u32,
    counts: Vec<u32>,
    total: u32,
    step: u32,
    limit: u32,
}

impl Model {
    fn new(first: u32, last: u32, step: u32, limit: u32) -> Model {
        let count = (last - first + 1) as usize;
        Model {
            first,
            counts: vec![step; count],
            total: step * count as u32,
            step,
            limit,
        }
    }

    fn forget(&mut self) {
        self.counts.fill(self.step);
        self.total = self.step * self.counts.len() as u32;
    }

    fn saw(&mut self, place: usize) {
        self.counts[place] += self.step;
        self.total += self.step;
        if self.total > self.limit {
            self.total = 0;
            for count in &mut self.counts {
                *count = (*count + 1) >> 1;
                self.total += *count;
            }
        }
    }
}

struct Coder<'a> {
    bytes: &'a [u8],
    /// How many bits have been read.
    at: usize,
    range: u32,
    code: u32,
}

impl Coder<'_> {
    fn bit(&mut self) -> Result<u32, Why> {
        let bit = match self.bytes.get(self.at / 8) {
            Some(byte) => u32::from(byte >> (7 - self.at % 8) & 1),
            None if self.at < self.bytes.len() * 8 + SLACK => 0,
            None => return Err(BREAKS_OFF),
        };
        self.at += 1;
        Ok(bit)
    }

    /// The next symbol by `model`, which learns from it.
    fn symbol(&mut self, model: &mut Model) -> Result<u32, Why> {
        let unit = self.range / model.total;
        let aim = self.code / unit;
        // The symbol whose share of the range the code lies in. Past all shares, which only damage does, it's the last.
        let (mut place, mut below) = (0, 0);
        while place + 1 < model.counts.len() && below + model.counts[place] <= aim {
            below += model.counts[place];
            place += 1;
        }
        let share = model.counts[place];
        let low = unit * below;
        self.code = self.code.checked_sub(low).ok_or(BROKEN)?;
        self.range = if below + share == model.total {
            self.range - low
        } else {
            share * unit
        };
        while self.range <= HALF {
            self.range <<= 1;
            self.code = self.code << 1 | self.bit()?;
        }
        // A code outside its range is damage, and would make the numbers grow without end.
        if self.code >> BITS != 0 {
            return Err(BROKEN);
        }
        model.saw(place);
        Ok(model.first + place as u32)
    }

    /// A number of `count` bits, each of them a symbol, the lowest first.
    fn number(&mut self, model: &mut Model, count: u32) -> Result<u32, Why> {
        let mut number = 0;
        for place in 0..count {
            number |= self.symbol(model)? << place;
        }
        Ok(number)
    }
}

/// The size of block that StuffIt wrote: 512 KB, in every one of 782 forks from 1,600 real archives. The packing
/// allows up to 16 MB.
const OWN_BLOCK_BITS: u32 = 19;
/// The most work one fork may ask for, in bytes of blocks of StuffIt's own size: as much as the largest fork that's
/// unpacked anywhere. A byte in a larger block counts as many times as the block is larger ([`unpack`]).
const MOST_WORK: u64 = 256 << 20;

/// What came out, and whether its sum is the one the fork ends with. `go_on` is asked before every block, and the
/// unpacking ends when it says no.
///
/// Putting a block back in its order jumps through a table of four bytes for each of its bytes, once for every byte
/// that comes out. For StuffIt's own blocks that table has 2 MB and is in the processor's cache. For a block of
/// 16 MB it has 64 MB, and every byte waits for the memory: 81 ns against 9, measured. A few packed bytes can
/// describe such a block. So a byte counts by the size of its block, and a fork may ask for [`MOST_WORK`].
pub(crate) fn unpack(
    packed: &[u8],
    most: usize,
    go_on: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, bool), Why> {
    unpack_within(packed, most, go_on, MOST_WORK)
}

fn unpack_within(
    packed: &[u8],
    most: usize,
    go_on: &dyn Fn() -> bool,
    most_work: u64,
) -> Result<(Vec<u8>, bool), Why> {
    let mut out = Vec::with_capacity(most.min(packed.len().saturating_mul(8)).min(1 << 20));
    let mut coder = Coder {
        bytes: packed,
        at: 0,
        range: ONE,
        code: 0,
    };
    for _ in 0..BITS {
        coder.code = coder.code << 1 | coder.bit()?;
    }
    // One table for the plain bits, one for the selectors, and seven for numbers of growing size.
    let mut plain = Model::new(0, 1, 1, 256);
    let mut selectors = Model::new(0, 10, 8, 1024);
    let mut sized = [
        Model::new(2, 3, 8, 1024),
        Model::new(4, 7, 4, 1024),
        Model::new(8, 15, 4, 1024),
        Model::new(16, 31, 4, 1024),
        Model::new(32, 63, 2, 1024),
        Model::new(64, 127, 2, 1024),
        Model::new(128, 255, 1, 1024),
    ];
    if coder.number(&mut plain, 8)? != u32::from(b'A')
        || coder.number(&mut plain, 8)? != u32::from(b's')
    {
        return Err(Why::Damaged("it doesn't begin as this packing does"));
    }
    let block_bits = coder.number(&mut plain, 4)? + 9;
    let block_size = 1usize << block_bits;
    // No block can have more bytes than come out of it and a quarter more (four bytes and a count of nought are five
    // for four). So a few bytes can't ask for a block of 16 megabytes when the file is small.
    let most_in_a_block = block_size.min(most.saturating_add(most / 4).saturating_add(16));
    let mut ended = coder.symbol(&mut plain)? != 0;
    let mut sum_kept = None;
    let mut sum = Crc32::new();
    // The run that's being written out: the last byte, how many equal ones came, and how many more are owed.
    let mut owed = 0usize;
    let mut block: Vec<u8> = Vec::new();
    let mut order: Vec<u32> = Vec::new();
    let (mut work, weight) = (0u64, 1u64 << block_bits.saturating_sub(OWN_BLOCK_BITS));
    while out.len() < most {
        if owed > 0 {
            // A run that reaches over the end of a block. Its byte is the last one written.
            let byte = *out.last().ok_or(BROKEN)?;
            let more = owed.min(most - out.len());
            out.resize(out.len() + more, byte);
            sum.add_run(byte, more);
            owed -= more;
            continue;
        }
        if ended {
            return Err(Why::Damaged("fewer bytes than its header says"));
        }
        if !go_on() {
            return Err(Why::CalledOff);
        }
        // Step 1 and 2: the block's bytes, still sorted.
        let mut front: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut to_front = |place: usize| {
            let byte = front[place];
            front.copy_within(0..place, 1);
            front[0] = byte;
            byte
        };
        let randomized = coder.symbol(&mut plain)? != 0;
        let mut index = coder.number(&mut plain, block_bits)? as usize;
        block.clear();
        loop {
            let mut selector = coder.symbol(&mut selectors)?;
            if selector < 2 {
                // A run of the byte at the front, its length written in the selectors 0 and 1.
                let (mut run, mut weight) = (0usize, 1usize);
                while selector < 2 {
                    run = run.saturating_add(weight.saturating_mul(selector as usize + 1));
                    weight = weight.saturating_mul(2);
                    if block.len().saturating_add(run) > most_in_a_block {
                        return Err(Why::Damaged("more bytes than its header says"));
                    }
                    selector = coder.symbol(&mut selectors)?;
                }
                let byte = to_front(0);
                block.resize(block.len() + run, byte);
            }
            let place = match selector {
                10 => break,
                2 => 1,
                other => coder.symbol(&mut sized[other as usize - 3])?,
            };
            if block.len() >= most_in_a_block {
                return Err(Why::Damaged("more bytes than its header says"));
            }
            block.push(to_front(place as usize));
        }
        if index >= block.len().max(1) {
            return Err(BROKEN);
        }
        selectors.forget();
        sized.iter_mut().for_each(Model::forget);
        if coder.symbol(&mut plain)? != 0 {
            sum_kept = Some(coder.number(&mut plain, 32)?);
            ended = true;
        }
        // What this block costs, before the part that costs it.
        work = work.saturating_add(block.len() as u64 * weight);
        if work > most_work {
            return Err(Why::TooLarge);
        }
        // Step 3: where each byte of the sorted block goes. The bytes of one value keep their order. A block has
        // 16 MB at most, so a place in it has 24 bits, and the byte that stands there goes into the other eight:
        // the next step then asks the memory once for each byte and not twice.
        let mut starts = [0u32; 256];
        block.iter().for_each(|&byte| starts[byte as usize] += 1);
        let mut total = 0;
        for start in &mut starts {
            (*start, total) = (total, total + *start);
        }
        order.clear();
        order.resize(block.len(), 0);
        for (i, &byte) in block.iter().enumerate() {
            order[starts[byte as usize] as usize] = i as u32 | u32::from(byte) << 24;
            starts[byte as usize] += 1;
        }
        // Step 4: the bytes in their order, with runs written out.
        let (mut last, mut equal) = (0u8, 0u32);
        let (mut turn_at, mut step) = (usize::from(STEPS[0]), 0usize);
        for count in 0..block.len() {
            let next = order[index];
            index = (next & 0x00FF_FFFF) as usize;
            let mut byte = (next >> 24) as u8;
            if randomized && count == turn_at {
                byte ^= 1;
                step = (step + 1) & 255;
                turn_at += usize::from(STEPS[step]);
            }
            if equal == 4 {
                // After four equal bytes: how many more of them there are.
                equal = 0;
                let more = usize::from(byte).min(most - out.len());
                owed = usize::from(byte) - more;
                out.resize(out.len() + more, last);
                sum.add_run(last, more);
            } else {
                if byte == last && equal > 0 {
                    equal += 1;
                } else {
                    (last, equal) = (byte, 1);
                }
                out.push(byte);
                sum.add_run(byte, 1);
            }
            if out.len() >= most {
                break;
            }
        }
    }
    // The sum is known once the last block has been seen. A fork whose header asks for fewer bytes than it holds ends
    // before that, and nothing says then that what came out is right.
    Ok((out, sum_kept == Some(sum.value())))
}

/// The sum that zip and PNG use too, counted as the bytes come.
struct Crc32 {
    state: u32,
}

impl Crc32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 != 0 {
                    value >> 1 ^ 0xEDB8_8320
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };

    fn new() -> Crc32 {
        Crc32 { state: !0 }
    }

    fn add_run(&mut self, byte: u8, count: usize) {
        for _ in 0..count {
            self.state =
                Self::TABLE[((self.state ^ u32::from(byte)) & 255) as usize] ^ self.state >> 8;
        }
    }

    fn value(&self) -> u32 {
        !self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packer's side of the arithmetic coder: the same tables, and the numbers the reader takes away are added here.
    struct Writer {
        bits: Vec<bool>,
        low: u32,
        range: u32,
    }

    impl Writer {
        fn new() -> Writer {
            Writer {
                bits: Vec::new(),
                low: 0,
                range: ONE,
            }
        }

        fn symbol(&mut self, model: &mut Model, symbol: u32) {
            let place = (symbol - model.first) as usize;
            let below: u32 = model.counts[..place].iter().sum();
            let unit = self.range / model.total;
            self.low += unit * below;
            if self.low >> BITS != 0 {
                // Past the bits that are held back: one more goes into those that went out, as far as it carries.
                self.low &= (1 << BITS) - 1;
                let at = self
                    .bits
                    .iter()
                    .rposition(|bit| !bit)
                    .expect("a carry before anything was written");
                self.bits[at] = true;
                self.bits[at + 1..].fill(false);
            }
            self.range = if below + model.counts[place] == model.total {
                self.range - unit * below
            } else {
                model.counts[place] * unit
            };
            while self.range <= HALF {
                self.range <<= 1;
                self.bits.push(self.low >> (BITS - 1) & 1 == 1);
                self.low = self.low << 1 & ((1 << BITS) - 1);
            }
            model.saw(place);
        }

        fn number(&mut self, model: &mut Model, number: u32, count: u32) {
            (0..count).for_each(|place| self.symbol(model, number >> place & 1));
        }

        fn done(mut self) -> Vec<u8> {
            (0..BITS)
                .rev()
                .for_each(|place| self.bits.push(self.low >> place & 1 == 1));
            self.bits
                .chunks(8)
                .map(|eight| {
                    eight
                        .iter()
                        .enumerate()
                        .fold(0u8, |byte, (i, &bit)| byte | u8::from(bit) << (7 - i))
                })
                .collect()
        }
    }

    /// The beginning of a fork packed as method 15, for blocks of `2^block_bits` bytes: the packer and its first two
    /// tables.
    fn begun(block_bits: u32) -> (Writer, Model, Model) {
        let mut out = Writer::new();
        let mut plain = Model::new(0, 1, 1, 256);
        out.number(&mut plain, b'A'.into(), 8);
        out.number(&mut plain, b's'.into(), 8);
        out.number(&mut plain, block_bits - 9, 4);
        out.symbol(&mut plain, 0);
        (out, plain, Model::new(0, 10, 8, 1024))
    }

    /// A fork whose blocks are each two long runs, `in_a_block` bytes in all, in a packing that says its blocks have
    /// `2^block_bits`. Put back in their order, the bytes of such a block are visited in jumps that go through all
    /// of it, one byte at a time: the slowest thing this packing can ask for, and a few packed bytes for each block.
    /// Enough blocks for `most` bytes. (After the second review's proof of 2027-01-02.)
    fn two_runs(block_bits: u32, in_a_block: usize, most: usize) -> Vec<u8> {
        let (mut out, mut plain, mut selectors) = begun(block_bits);
        let run = |mut n: usize, out: &mut Writer, selectors: &mut Model| {
            while n > 0 {
                let digit = if n % 2 == 1 { 0 } else { 1 };
                out.symbol(selectors, digit);
                n = (n - (digit as usize + 1)) / 2;
            }
        };
        // The first run's length has no divisor in common with the block's, so that every byte is visited, and it's
        // the golden part of the block, so that no two jumps land near each other: a stride that repeats after a few
        // steps is one that a processor sees coming.
        let common = |mut a: usize, mut b: usize| {
            while b > 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let golden = (in_a_block as f64 * 0.381_966_011) as usize;
        let first = (golden..in_a_block)
            .find(|&first| common(first, in_a_block) == 1)
            .unwrap();
        for _ in 0..most / (in_a_block / 2) + 2 {
            out.symbol(&mut plain, 0);
            out.number(&mut plain, 0, block_bits);
            // The byte 1 and a run of it, then the byte 0 and a run of it.
            out.symbol(&mut selectors, 2);
            run(first - 1, &mut out, &mut selectors);
            out.symbol(&mut selectors, 2);
            run(in_a_block - first - 1, &mut out, &mut selectors);
            out.symbol(&mut selectors, 10);
            selectors.forget();
            out.symbol(&mut plain, 0);
        }
        out.done()
    }

    /// A byte in a block of 16 MB takes many times as long as one in a block of 512 KB, which is what StuffIt wrote:
    /// putting a block back in its order jumps through a table of four bytes for each of its bytes, and a table of
    /// 64 MB is in no cache. So such a byte counts for more, and a fork of such blocks ends early. Found by the second
    /// review: 223 packed bytes gave 128 MB, in 13 s that nothing could call off.
    #[test]
    fn a_block_larger_than_stuffit_wrote_counts_for_more() {
        let full = (1 << 24) - 3;
        let packed = two_runs(24, full, 24 << 20);
        assert!(packed.len() < 1000, "{} bytes", packed.len());
        assert_eq!(
            unpack(&packed, 24 << 20, &|| true).err(),
            Some(Why::TooLarge)
        );
        // In blocks of StuffIt's own size as much comes out as is asked for.
        let packed = two_runs(19, (1 << 19) - 3, 4 << 20);
        let (bytes, _) = unpack(&packed, 4 << 20, &|| true).unwrap();
        assert_eq!(bytes.len(), 4 << 20);
        // And a fork that says its blocks have 16 MB and holds 2 MB in one of them is read.
        let packed = two_runs(24, (2 << 20) - 3, 2 << 20);
        let (bytes, _) = unpack(&packed, 2 << 20, &|| true).unwrap();
        assert_eq!(bytes.len(), 2 << 20);
    }

    /// Whoever asked is asked in turn before every block, and a no ends it there.
    #[test]
    fn unpacking_ends_between_blocks_when_its_called_off() {
        let packed = two_runs(19, (1 << 19) - 3, 8 << 20);
        let asked = std::cell::Cell::new(0);
        let twice = || {
            asked.set(asked.get() + 1);
            asked.get() <= 2
        };
        assert_eq!(unpack(&packed, 8 << 20, &twice).err(), Some(Why::CalledOff));
        assert_eq!(asked.get(), 3, "two blocks, and the no before the third");
        // Left alone, it's asked once for each block of half a megabyte.
        asked.set(0);
        let always = || {
            asked.set(asked.get() + 1);
            true
        };
        assert_eq!(unpack(&packed, 8 << 20, &always).unwrap().0.len(), 8 << 20);
        assert!((16..=18).contains(&asked.get()), "{} times", asked.get());
    }

    /// What a byte costs by the size of its block, with the slowest blocks there are. Prints nanoseconds: run it
    /// alone, in a release build, on a computer that does nothing else.
    #[test]
    #[ignore = "a measurement"]
    fn what_a_byte_costs_by_the_size_of_its_block() {
        for bits in [16, 19, 20, 21, 22, 23, 24] {
            let most = 64 << 20;
            let packed = two_runs(bits, (1 << bits) - 3, most);
            let began = std::time::Instant::now();
            let got =
                unpack_within(&packed, most, &|| true, u64::MAX).map(|(bytes, _)| bytes.len());
            let each = began.elapsed().as_nanos() as f64 / most as f64;
            println!("blocks of 2^{bits}: {each:.1} ns a byte, {got:?}");
        }
    }

    /// Packs as method 15 does: in blocks of 512 sorted bytes, `randomized` or not.
    fn pack(bytes: &[u8], randomized: bool) -> Vec<u8> {
        let mut out = Writer::new();
        let mut plain = Model::new(0, 1, 1, 256);
        let mut selectors = Model::new(0, 10, 8, 1024);
        let mut sized = [
            Model::new(2, 3, 8, 1024),
            Model::new(4, 7, 4, 1024),
            Model::new(8, 15, 4, 1024),
            Model::new(16, 31, 4, 1024),
            Model::new(32, 63, 2, 1024),
            Model::new(64, 127, 2, 1024),
            Model::new(128, 255, 1, 1024),
        ];
        out.number(&mut plain, b'A'.into(), 8);
        out.number(&mut plain, b's'.into(), 8);
        out.number(&mut plain, 0, 4);
        // Runs first: after four equal bytes, how many more there are. Cut so that no run is in two blocks, each of which
        // begins counting anew.
        let mut blocks: Vec<Vec<u8>> = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let mut block = Vec::new();
            while at < bytes.len() && block.len() < 500 {
                let run = bytes[at..]
                    .iter()
                    .take_while(|&&byte| byte == bytes[at])
                    .count()
                    .min(4 + 255);
                block.extend(std::iter::repeat_n(bytes[at], run.min(4)));
                if run >= 4 {
                    block.push((run - 4) as u8);
                }
                at += run;
            }
            blocks.push(block);
        }
        out.symbol(&mut plain, u32::from(blocks.is_empty()));
        let sum = {
            let mut sum = Crc32::new();
            bytes.iter().for_each(|&byte| sum.add_run(byte, 1));
            sum.value()
        };
        for (number, mut block) in blocks.iter().cloned().enumerate() {
            if randomized {
                let (mut turn_at, mut step) = (usize::from(STEPS[0]), 0usize);
                while turn_at < block.len() {
                    block[turn_at] ^= 1;
                    step = (step + 1) & 255;
                    turn_at += usize::from(STEPS[step]);
                }
            }
            // The block sorted: all its turns in order, and the last byte of each. Where the unturned one is, is written down.
            let length = block.len();
            let mut turns: Vec<usize> = (0..length).collect();
            turns.sort_by(|&a, &b| {
                (0..length)
                    .map(|i| block[(a + i) % length])
                    .cmp((0..length).map(|i| block[(b + i) % length]))
            });
            let index = turns.iter().position(|&turn| turn == 0).unwrap();
            let sorted: Vec<u8> = turns
                .iter()
                .map(|&turn| block[(turn + length - 1) % length])
                .collect();
            out.symbol(&mut plain, u32::from(randomized));
            out.number(&mut plain, index as u32, 9);
            // Each byte as its place in the list of bytes, which it then leads. Places of nought are counted up.
            let mut front: Vec<u8> = (0..=255).collect();
            let mut noughts = 0usize;
            let run = |noughts: &mut usize, out: &mut Writer, selectors: &mut Model| {
                while *noughts > 0 {
                    let digit = if *noughts % 2 == 1 { 0 } else { 1 };
                    out.symbol(selectors, digit);
                    *noughts = (*noughts - (digit as usize + 1)) / 2;
                }
            };
            for &byte in &sorted {
                let place = front.iter().position(|&b| b == byte).unwrap();
                front.remove(place);
                front.insert(0, byte);
                if place == 0 {
                    noughts += 1;
                    continue;
                }
                run(&mut noughts, &mut out, &mut selectors);
                match place {
                    1 => out.symbol(&mut selectors, 2),
                    _ => {
                        let size = usize::BITS - 1 - place.leading_zeros();
                        out.symbol(&mut selectors, size + 2);
                        out.symbol(&mut sized[size as usize - 1], place as u32);
                    }
                }
            }
            run(&mut noughts, &mut out, &mut selectors);
            out.symbol(&mut selectors, 10);
            selectors.forget();
            sized.iter_mut().for_each(Model::forget);
            let last = number + 1 == blocks.len();
            out.symbol(&mut plain, u32::from(last));
            if last {
                out.number(&mut plain, sum, 32);
            }
        }
        out.done()
    }

    fn sample() -> Vec<u8> {
        let mut seed = 0x1357_9BDF_0246_8ACEu64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let words = [
            "the ", "lake ", "in ", "1999 ", "was ", "as ", "still ", "as ", "glass.\r",
        ];
        let mut bytes: Vec<u8> = (0..500)
            .flat_map(|_| words[(random() % 9) as usize].bytes())
            .collect();
        bytes.extend((0..700).map(|_| random() as u8));
        // Runs of every kind: four, five, 259, one that's cut at 259, and many short ones.
        bytes.extend([7u8; 4]);
        bytes.extend([8u8; 5]);
        bytes.extend([9u8; 259]);
        bytes.extend([0u8; 2000]);
        bytes.extend((0..600).map(|i| (i / 3) as u8));
        bytes
    }

    #[test]
    fn what_is_packed_comes_back_with_its_sum() {
        let bytes = sample();
        for randomized in [false, true] {
            let packed = pack(&bytes, randomized);
            assert!(packed.len() < bytes.len(), "it packs");
            let (back, holds) = unpack(&packed, bytes.len(), &|| true)
                .unwrap_or_else(|why| panic!("randomized {randomized}: {why}"));
            assert!(back == bytes, "randomized {randomized}");
            assert!(holds, "randomized {randomized}: the sum");
        }
        // A short one, of one block, and the shortest.
        for short in [
            &b"Read Me"[..],
            b"a",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert_eq!(
                unpack(&pack(short, false), short.len(), &|| true).unwrap(),
                (short.to_vec(), true)
            );
        }
    }

    /// A header that asks for fewer bytes than the fork holds gets that many, and nothing says they're right. One that
    /// asks for more is told that there aren't as many.
    #[test]
    fn the_length_it_was_told_is_kept() {
        let bytes = sample();
        let packed = pack(&bytes, false);
        let (some, holds) = unpack(&packed, 1000, &|| true).unwrap();
        assert!(some == bytes[..1000] && !holds);
        // In the middle of the long run of noughts, which is written as four bytes and a count, again and again.
        let inside = bytes
            .windows(2000)
            .position(|run| run.iter().all(|&byte| byte == 0))
            .unwrap()
            + 1000;
        assert!(bytes[inside - 300..inside + 300]
            .iter()
            .all(|&byte| byte == 0));
        let (some, _) = unpack(&packed, inside, &|| true).unwrap();
        assert!(some == bytes[..inside]);
        assert_eq!(
            unpack(&packed, bytes.len() + 1, &|| true),
            Err(Why::Damaged("fewer bytes than its header says"))
        );
        assert_eq!(unpack(&packed, 0, &|| true).unwrap().0, b"");
    }

    #[test]
    fn damage_is_said() {
        let bytes = sample();
        let packed = pack(&bytes, false);
        // It doesn't begin as this packing does.
        assert!(matches!(
            unpack(&[0u8; 40], 100, &|| true),
            Err(Why::Damaged(_))
        ));
        assert!(matches!(unpack(&[], 100, &|| true), Err(Why::Damaged(_))));
        // It breaks off: what's there comes out wrong or not at all, and never as whole.
        for cut in [packed.len() / 4, packed.len() / 2, packed.len() - 40] {
            match unpack(&packed[..cut], bytes.len(), &|| true) {
                Ok((_, holds)) => assert!(!holds, "cut at {cut}"),
                Err(why) => assert!(matches!(why, Why::Damaged(_)), "cut at {cut}"),
            }
        }
        // One bit changed: the sum doesn't hold, if anything comes out at all.
        let mut changed = packed.clone();
        changed[packed.len() / 3] ^= 0x10;
        match unpack(&changed, bytes.len(), &|| true) {
            Ok((back, holds)) => assert!(!holds && back != bytes),
            Err(why) => assert!(matches!(why, Why::Damaged(_))),
        }
    }

    /// A few bytes can't ask for much: a run of noughts that says it's 16 megabytes long ends at what the header allows.
    #[test]
    fn a_small_fork_cant_ask_for_a_large_block() {
        let mut out = Writer::new();
        let mut plain = Model::new(0, 1, 1, 256);
        let mut selectors = Model::new(0, 10, 8, 1024);
        out.number(&mut plain, b'A'.into(), 8);
        out.number(&mut plain, b's'.into(), 8);
        // Blocks of 16 megabytes.
        out.number(&mut plain, 15, 4);
        out.symbol(&mut plain, 0);
        out.symbol(&mut plain, 0);
        out.number(&mut plain, 0, 24);
        // A run whose length doubles with every selector.
        (0..40).for_each(|_| out.symbol(&mut selectors, 1));
        out.symbol(&mut selectors, 10);
        let packed = out.done();
        assert!(packed.len() < 40);
        assert_eq!(
            unpack(&packed, 1000, &|| true),
            Err(Why::Damaged("more bytes than its header says"))
        );
    }

    #[test]
    fn any_bytes_end() {
        let begins = pack(&sample(), true);
        let mut seed = 0xFEED_FACE_CAFE_BEEFu64;
        for round in 0..1500usize {
            // Half of them begin as a real fork does, so that what follows is taken for blocks.
            let keep = if round % 2 == 0 { 3 + round % 200 } else { 0 };
            let bytes: Vec<u8> = (0..keep + 1 + round % 500)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    if i < keep {
                        begins[i]
                    } else {
                        seed as u8
                    }
                })
                .collect();
            if let Ok((out, _)) = unpack(&bytes, 30_000, &|| true) {
                assert!(out.len() <= 30_000);
            }
        }
    }
}
