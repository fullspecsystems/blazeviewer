//! Fuzz XBIN (task #173): a header with a size, a palette, a font and packed cells, any of them
//! cut off or lying. The input's first bytes become the header's fields, so that every flag and
//! size is reached at once. Nothing may panic, and a size past the limits must be refused before
//! anything is made for it.
#![no_main]

use blaze_ansi::{open, xbin_header, Format, Kind, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_cells: 3_000,
        max_columns: 200,
    };
    let [w0, w1, h0, h1, font, flags, rest @ ..] = data else {
        return;
    };
    let (width, height) = (
        u16::from_le_bytes([*w0, *w1]),
        u16::from_le_bytes([*h0, *h1]),
    );
    let mut file = xbin_header(width, height, *font, *flags);
    file.extend(rest);
    let Ok(art) = open(Format::Xbin, &file, &limits) else {
        return;
    };
    assert_eq!(art.kind, Kind::Xbin);
    // The header's size is what the grid has, whatever the cells did.
    assert_eq!(
        (art.grid.width(), art.grid.height()),
        (width as u32, height as u32)
    );
    assert!(width as usize * height as usize <= limits.max_cells);
    assert!((1..=32).contains(&art.font.height()));
    let look = art.look();
    let size = art.size_within(look, (64, 64));
    let drawn = art.draw(look, [0.0, 0.0, 1.0, 1.0], size).unwrap();
    assert_eq!(drawn.len(), (size.0 * size.1 * 4) as usize);
});
