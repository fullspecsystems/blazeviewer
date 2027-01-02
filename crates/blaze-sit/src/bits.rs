//! A packed fork as bits, and the codes that are read from them.

use crate::Why;

/// A fork's bytes, read a bit at a time: each byte from its lowest bit up, which is how StuffIt's later methods write.
pub(crate) struct Bits<'a> {
    bytes: &'a [u8],
    /// How many bits have been read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(bytes: &'a [u8]) -> Bits<'a> {
        Bits { bytes, at: 0 }
    }

    /// The next bit. `None` at the end.
    pub fn bit(&mut self) -> Option<u32> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    /// The next `count` bits as a number, the first one read lowest. Up to 32.
    pub fn number(&mut self, count: u32) -> Option<u32> {
        let mut number = 0;
        for place in 0..count {
            number |= self.bit()? << place;
        }
        Some(number)
    }
}

/// A code: strings of bits that each stand for a symbol, none of them the beginning of another. Kept as the tree that the
/// bits walk down.
pub(crate) struct Code {
    /// For each place in the tree, where a nought leads and where a one leads: another place, a symbol, or nowhere.
    nodes: Vec<[Branch; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Branch {
    Nowhere,
    Node(u32),
    Symbol(u32),
}

impl Code {
    fn empty() -> Code {
        Code {
            nodes: vec![[Branch::Nowhere; 2]],
        }
    }

    /// Gives `symbol` the code of these `length` bits, the first one to be read highest. `None` when that's the beginning of
    /// a code that's there, or goes on from one.
    fn add(&mut self, symbol: u32, bits: u32, length: u32) -> Option<()> {
        let mut at = 0usize;
        for place in (0..length).rev() {
            let way = (bits >> place & 1) as usize;
            match (self.nodes[at][way], place) {
                (Branch::Nowhere, 0) => self.nodes[at][way] = Branch::Symbol(symbol),
                (Branch::Nowhere, _) => {
                    self.nodes.push([Branch::Nowhere; 2]);
                    let next = self.nodes.len() - 1;
                    self.nodes[at][way] = Branch::Node(next as u32);
                    at = next;
                }
                (Branch::Node(next), 1..) => at = next as usize,
                _ => return None,
            }
        }
        Some(())
    }

    /// The code that lengths alone give: the shortest codes first and, among those of one length, the symbols in their
    /// order. A length of nought or less is a symbol that doesn't occur.
    pub fn from_lengths(lengths: &[i32]) -> Result<Code, Why> {
        const BROKEN: Why = Why::Damaged("its codes don't hold together");
        let mut code = Code::empty();
        // The next code to give out, which doubles with each bit a code gets longer. More codes than bits can tell apart
        // is a code that can't be.
        let mut next = 0u64;
        for length in 1..=32u32 {
            for (symbol, _) in lengths
                .iter()
                .enumerate()
                .filter(|(_, &l)| l == length as i32)
            {
                if next >> length != 0 {
                    return Err(BROKEN);
                }
                code.add(symbol as u32, next as u32, length).ok_or(BROKEN)?;
                next += 1;
            }
            next *= 2;
        }
        Ok(code)
    }

    /// A code given bit by bit: for each symbol its bits, the first one to be read lowest, and how many.
    pub fn from_codes(codes: &[(u16, u8)]) -> Result<Code, Why> {
        let mut code = Code::empty();
        for (symbol, &(bits, length)) in codes.iter().enumerate() {
            let turned = (0..length).fold(0u32, |turned, place| {
                turned << 1 | u32::from(bits >> place & 1)
            });
            code.add(symbol as u32, turned, length.into())
                .ok_or(Why::Damaged("its codes don't hold together"))?;
        }
        Ok(code)
    }

    /// The next symbol. `None` when the bits end, or lead where no code is.
    pub fn next(&self, bits: &mut Bits) -> Option<u32> {
        let mut at = 0usize;
        loop {
            match self.nodes[at][bits.bit()? as usize] {
                Branch::Symbol(symbol) => return Some(symbol),
                Branch::Node(next) => at = next as usize,
                Branch::Nowhere => return None,
            }
        }
    }
}
