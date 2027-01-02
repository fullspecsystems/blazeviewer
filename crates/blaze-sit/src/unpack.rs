//! The ways a fork is packed, by the number in its entry's header. Each takes the packed bytes and gives what they were,
//! and stops at the length it was told: what comes out is counted while it comes out, whatever a header promises.

use crate::Why;

/// Whether this crate unpacks a method. Those it doesn't are named, so that an entry can say why it can't be shown.
pub(crate) fn reads(method: u8) -> bool {
    matches!(method, 0 | 1)
}

/// Unpacks `packed` into at most `most` bytes. More than that is a fault of the archive, not a reason to go on.
pub(crate) fn unpack(method: u8, packed: &[u8], most: usize) -> Result<Vec<u8>, Why> {
    match method {
        0 => match packed.len() <= most {
            true => Ok(packed.to_vec()),
            false => Err(Why::Damaged("more bytes than its header says")),
        },
        1 => run_length(packed, most),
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
        assert!(matches!(unpack(13, b"", 100), Err(Why::Method(13))));
    }
}
