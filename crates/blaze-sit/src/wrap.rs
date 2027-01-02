//! What an archive travels in: MacBinary, which puts a Mac's two forks and its type into one file for computers that
//! have one fork and no types. Of the files on the old public collections that are called plain `.sit`, nearly all are
//! inside it.

use crate::{classic, five};

/// A MacBinary file begins with a header of this many bytes, and its data fork comes right after.
pub(crate) const HEADER: u64 = 128;

/// Whether an archive is inside MacBinary, in a file of `length` bytes that begins with `head`: how many bytes of the file
/// after the header are the archive's.
///
/// The header isn't asked whether it's a good one. Hundreds of real wrappers aren't: junk where noughts should be, a sum
/// that's wrong, no filling after the last fork. The Unarchiver refuses those. An archive's own first bytes right after
/// the header say enough, and the header's length for the data fork is taken as far as it can be true.
pub(crate) fn in_macbinary(head: &[u8], length: u64) -> Option<u64> {
    let at = HEADER as usize;
    // An archive that begins at the file's start is that, whatever is 128 bytes into it.
    let inside = head.get(at..)?;
    if classic::begins(head)
        || five::begins(head)
        || !(classic::begins(inside) || five::begins(inside))
    {
        return None;
    }
    let said = u64::from(u32::from_be_bytes([head[83], head[84], head[85], head[86]]));
    let rest = length.saturating_sub(HEADER);
    Some(if said >= 22 && said <= rest {
        said
    } else {
        rest
    })
}
