//! What an archive travels in: MacBinary, which puts a Mac's two forks and its type into one file for computers that
//! have one fork and no types. (`.sit.bin`, `.sea.bin`, and many a plain `.bin`.)

use crate::crc;

/// The forks inside a MacBinary file: how long each is. The data fork begins after the header of 128 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Inside {
    pub data: u64,
    pub resource: u64,
}

/// Whether a file's first 128 bytes are a MacBinary header, in a file of `length` bytes.
///
/// A header has no bytes that only it has, so everything it says has to fit: the bytes that must be nought, a name of 1
/// to 63 bytes, forks that are inside the file, and for MacBinary II and III the sum over the header. The first MacBinary
/// had no sum, and has noughts where the later ones keep theirs.
pub(crate) fn macbinary(head: &[u8], length: u64) -> Option<Inside> {
    let head: &[u8; 128] = head.get(..128)?.try_into().ok()?;
    let long = |at: usize| {
        u64::from(u32::from_be_bytes([
            head[at],
            head[at + 1],
            head[at + 2],
            head[at + 3],
        ]))
    };
    let (data, resource) = (long(83), long(87));
    let named = (1..=63).contains(&head[1]);
    let noughts = head[0] == 0 && head[74] == 0 && head[82] == 0;
    // Each fork is filled up to a whole 128 bytes, though many a file leaves out the last filling.
    let padded = |fork: u64| fork.div_ceil(128) * 128;
    let fits = 128 + padded(data) + resource <= length;
    let summed =
        u16::from_be_bytes([head[124], head[125]]) == crc::of_macbinary_header(&head[..124]);
    let first_kind = head[99..128].iter().all(|&byte| byte == 0);
    (named && noughts && fits && (summed || first_kind)).then_some(Inside { data, resource })
}
