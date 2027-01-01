//! The 16 colours of a DOS screen, and how the codes of other palettes map onto them.

/// 16 colours in the order of a DOS attribute.
pub type Palette = [[u8; 3]; 16];

/// VGA's own. Colour 6 is brown, not dark yellow: the screen's hardware halves its green.
pub const VGA: Palette = [
    [0x00, 0x00, 0x00],
    [0x00, 0x00, 0xAA],
    [0x00, 0xAA, 0x00],
    [0x00, 0xAA, 0xAA],
    [0xAA, 0x00, 0x00],
    [0xAA, 0x00, 0xAA],
    [0xAA, 0x55, 0x00],
    [0xAA, 0xAA, 0xAA],
    [0x55, 0x55, 0x55],
    [0x55, 0x55, 0xFF],
    [0x55, 0xFF, 0x55],
    [0x55, 0xFF, 0xFF],
    [0xFF, 0x55, 0x55],
    [0xFF, 0x55, 0xFF],
    [0xFF, 0xFF, 0x55],
    [0xFF, 0xFF, 0xFF],
];

/// An ANSI colour code (the 1 of `31` is red) as a DOS colour (red is 4): the two count red
/// and blue the other way round.
pub(crate) const FROM_ANSI: [u8; 8] = [0, 4, 2, 6, 1, 5, 3, 7];

/// One of a palette's 64 levels as one of 256, so that the brightest is 255.
pub(crate) fn from_six_bits(level: u8) -> u8 {
    let level = level & 63;
    (level << 2) | (level >> 4)
}

/// A colour of the 256 that newer terminals have: the 16, a cube of 6 by 6 by 6, and 24 greys.
pub(crate) fn of_256(n: u8) -> crate::Ink {
    use crate::Ink;
    match n {
        0..=7 => Ink::Palette(FROM_ANSI[n as usize]),
        8..=15 => Ink::Palette(FROM_ANSI[n as usize - 8] | 8),
        16..=231 => {
            let n = n - 16;
            let level = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
            Ink::Rgb([level(n / 36), level(n / 6 % 6), level(n % 6)])
        }
        _ => {
            let grey = 8 + 10 * (n - 232);
            Ink::Rgb([grey; 3])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Ink;

    #[test]
    fn six_bits_reach_from_black_to_white() {
        assert_eq!(from_six_bits(0), 0);
        assert_eq!(from_six_bits(63), 255);
        assert_eq!(from_six_bits(42), 0xAA);
        assert_eq!(from_six_bits(21), 0x55);
        // What's over six bits is dropped, not wrapped into a crash.
        assert_eq!(from_six_bits(0xFF), 255);
    }

    #[test]
    fn ansi_red_is_dos_red() {
        assert_eq!(VGA[FROM_ANSI[1] as usize], [0xAA, 0, 0]);
        assert_eq!(VGA[FROM_ANSI[4] as usize], [0, 0, 0xAA]);
        assert_eq!(VGA[FROM_ANSI[3] as usize], [0xAA, 0x55, 0]);
    }

    #[test]
    fn the_256_are_the_16_a_cube_and_greys() {
        assert_eq!(of_256(1), Ink::Palette(4));
        assert_eq!(of_256(9), Ink::Palette(12));
        assert_eq!(of_256(16), Ink::Rgb([0, 0, 0]));
        assert_eq!(of_256(196), Ink::Rgb([255, 0, 0]));
        assert_eq!(of_256(231), Ink::Rgb([255, 255, 255]));
        assert_eq!(of_256(232), Ink::Rgb([8, 8, 8]));
        assert_eq!(of_256(255), Ink::Rgb([238, 238, 238]));
    }
}
