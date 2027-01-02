//! The two sums that StuffIt and MacBinary check their bytes with.

const fn table(polynomial: u16, mirrored: bool) -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut sum = if mirrored {
            byte as u16
        } else {
            (byte as u16) << 8
        };
        let mut bit = 0;
        while bit < 8 {
            sum = match (mirrored, sum & 1 != 0, sum & 0x8000 != 0) {
                (true, true, _) => (sum >> 1) ^ polynomial,
                (true, false, _) => sum >> 1,
                (false, _, true) => (sum << 1) ^ polynomial,
                (false, _, false) => sum << 1,
            };
            bit += 1;
        }
        table[byte] = sum;
        byte += 1;
    }
    table
}

static ARC: [u16; 256] = table(0xA001, true);
static XMODEM: [u16; 256] = table(0x1021, false);

/// The sum StuffIt keeps of a header, and of each fork as it was before packing: the one known as CRC-16/ARC.
pub(crate) fn sum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |sum, &byte| {
        (sum >> 8) ^ ARC[usize::from((sum as u8) ^ byte)]
    })
}

/// The sum MacBinary keeps of its header, and BinHex of its header and of each fork: the one known as CRC-16/XMODEM.
pub(crate) fn of_macbinary_header(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |sum, &byte| {
        (sum << 8) ^ XMODEM[usize::from((sum >> 8) as u8 ^ byte)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both against the numbers everybody checks these sums with.
    #[test]
    fn the_sums_are_the_known_ones() {
        assert_eq!(sum(b"123456789"), 0xBB3D);
        assert_eq!(of_macbinary_header(b"123456789"), 0x31C3);
    }
}
