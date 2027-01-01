//! Fuzz the files of the drawing programs (task #173): Artworx, iCE Draw and TundraDraw. The
//! input's first byte says which, and the rest is put where that file has what the input can
//! say: the palette and the cells, the width and the runs, the commands. The fonts are blank,
//! so that no input has to carry four kilobytes of one. Nothing may panic, a file of runs
//! must stop at the limit, and whatever opens is drawn.
#![no_main]

use blaze_ansi::{open, Format, Kind, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_cells: 3_000,
        max_columns: 200,
    };
    let [which, rest @ ..] = data else {
        return;
    };
    let (format, kind, file) = match which % 3 {
        0 => {
            // A version, 64 colours from the input (some of them too bright), a font, cells.
            let (colours, cells) = rest.split_at(rest.len().min(192));
            let mut file = vec![if which & 0x80 == 0 { 1 } else { *which }];
            file.extend(colours);
            file.resize(193, 0);
            file.extend([0u8; 4096]);
            file.extend(cells);
            (Format::Adf, Kind::Artworx, file)
        }
        1 => {
            // The header's numbers and the cells from the input, then a font and colours.
            let mut file = b"\x041.4".to_vec();
            file.extend(rest);
            if file.len() < 12 {
                file.resize(12, 0);
            }
            file.extend([0u8; 4096]);
            file.extend([which.wrapping_mul(7) % 64; 48]);
            (Format::Idf, Kind::IceDraw, file)
        }
        _ => {
            let mut file = b"\x18TUNDRA24".to_vec();
            file.extend(rest);
            (Format::Tundra, Kind::Tundra, file)
        }
    };
    let Ok(art) = open(format, &file, &limits) else {
        return;
    };
    assert_eq!(art.kind, kind);
    let grid = &art.grid;
    assert!(grid.width() >= 1 && grid.height() >= 1);
    assert!(grid.width() <= limits.max_columns);
    assert!(grid.width() as usize * grid.height() as usize <= limits.max_cells);
    assert_eq!(art.font.height(), 16);
    let _ = grid.text();
    let look = art.look();
    let size = art.size_within(look, (64, 64));
    let drawn = art.draw(look, [0.0, 0.0, 1.0, 1.0], size).unwrap();
    assert_eq!(drawn.len(), (size.0 * size.1 * 4) as usize);
});
