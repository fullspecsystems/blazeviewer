//! Bitmaps as QuickDraw stores them: rows of packed bytes or words, and pixels of 1 to 32 bits.

/// PackBits, by bytes: a count byte, then that many bytes as they are, or one byte to repeat. Fills `out` up to `want` bytes and
/// stops there or where `src` ends. What's missing stays zero.
pub(crate) fn unpack_bytes(src: &[u8], out: &mut Vec<u8>, want: usize) {
    out.clear();
    let mut at = 0;
    while at < src.len() && out.len() < want {
        let n = src[at];
        at += 1;
        if n < 128 {
            let count = (n as usize + 1).min(want - out.len());
            let end = (at + n as usize + 1).min(src.len());
            let take = count.min(end - at);
            out.extend_from_slice(&src[at..at + take]);
            at = end;
        } else if n > 128 {
            let count = (257 - n as usize).min(want - out.len());
            let Some(&byte) = src.get(at) else { break };
            at += 1;
            out.resize(out.len() + count, byte);
        }
    }
    out.resize(want, 0);
}

/// The same by words of two bytes, as pixels of 16 bits are packed.
pub(crate) fn unpack_words(src: &[u8], out: &mut Vec<u8>, want: usize) {
    out.clear();
    let mut at = 0;
    while at < src.len() && out.len() < want {
        let n = src[at];
        at += 1;
        if n < 128 {
            let bytes = (n as usize + 1) * 2;
            let end = (at + bytes).min(src.len());
            let take = (end - at).min(want - out.len());
            out.extend_from_slice(&src[at..at + take]);
            at = end;
        } else if n > 128 {
            let count = 257 - n as usize;
            let Some(word) = src.get(at..at + 2) else {
                break;
            };
            at += 2;
            for _ in 0..count {
                if out.len() + 2 > want {
                    break;
                }
                out.extend_from_slice(word);
            }
        }
    }
    out.resize(want, 0);
}

/// What the bytes of a row are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pixels {
    /// 1, 2, 4 or 8 bits that choose a colour.
    Indexed { bits: u32, colours: Vec<[u8; 3]> },
    /// 16 bits: five each of red, green and blue.
    Words,
    /// Four bytes a pixel, the first unused.
    Long,
    /// Three bytes a pixel.
    Triple,
    /// Three or four runs of one byte a pixel: all the red, then the green, then the blue, with a first run to skip if there
    /// are four.
    Planes(usize),
}

impl Pixels {
    /// How many bytes a row of `width` pixels takes, unpacked.
    pub fn row_bytes(&self, width: usize) -> usize {
        match self {
            Pixels::Indexed { bits, .. } => (width * *bits as usize).div_ceil(8),
            Pixels::Words => width * 2,
            Pixels::Long => width * 4,
            Pixels::Triple => width * 3,
            Pixels::Planes(count) => width * count,
        }
    }

    /// The colours of a row's first `width` pixels.
    pub fn colours(&self, row: &[u8], width: usize, out: &mut Vec<[u8; 3]>) {
        out.clear();
        let byte = |i: usize| row.get(i).copied().unwrap_or(0);
        match self {
            Pixels::Indexed { bits, colours } => {
                let bits = *bits as usize;
                let mask = (1usize << bits) - 1;
                for x in 0..width {
                    let bit = x * bits;
                    let shift = 8 - bits - (bit % 8);
                    let index = (byte(bit / 8) as usize >> shift) & mask;
                    // A colour the table doesn't have is a fault of the file: grey, so that it shows.
                    out.push(colours.get(index).copied().unwrap_or([128, 128, 128]));
                }
            }
            Pixels::Words => {
                let five = |v: u16| ((v << 3) | (v >> 2)) as u8;
                for x in 0..width {
                    let w = u16::from_be_bytes([byte(x * 2), byte(x * 2 + 1)]);
                    out.push([five((w >> 10) & 31), five((w >> 5) & 31), five(w & 31)]);
                }
            }
            Pixels::Long => {
                out.extend((0..width).map(|x| [byte(x * 4 + 1), byte(x * 4 + 2), byte(x * 4 + 3)]))
            }
            Pixels::Triple => {
                out.extend((0..width).map(|x| [byte(x * 3), byte(x * 3 + 1), byte(x * 3 + 2)]))
            }
            Pixels::Planes(count) => {
                let first = (count - 3) * width;
                out.extend((0..width).map(|x| {
                    [
                        byte(first + x),
                        byte(first + width + x),
                        byte(first + 2 * width + x),
                    ]
                }));
            }
        }
    }
}
