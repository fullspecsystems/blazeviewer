//! Fuzz the scene art player and the drawing (task #173): any bytes, read as each kind of scene
//! file, must never panic, hang, or grow past the limits. Whatever opens is drawn, small and by
//! the part, so the drawing sees hostile grids too (a width of one, a font of one row, a cell
//! count at the limit).
//!
//! Seeds: the synthetic files in `crates/blaze-ansi/tests`, and any ANSI file.
#![no_main]

use blaze_ansi::{open, Format, Limits, Look, Playback};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Small limits keep each input fast and make the ways out at a limit reachable. Drawing a
    // whole picture small looks at every pixel of it, so the cells are what an input costs.
    let limits = Limits {
        max_cells: 3_000,
        max_columns: 200,
    };
    for format in [
        Format::Ansi,
        Format::Ice,
        Format::Text,
        Format::Diz,
        Format::Bin,
        Format::Xbin,
        Format::Tundra,
    ] {
        let Ok(art) = open(format, data, &limits) else {
            continue;
        };
        let grid = &art.grid;
        assert!(grid.width() >= 1 && grid.height() >= 1);
        assert!(grid.width() <= limits.max_columns);
        assert!(grid.width() as usize * grid.height() as usize <= limits.max_cells);
        let _ = grid.text();
        // Played a few bytes at a time, it must end as the same picture. On the way, a screen
        // of a few rows that follows the cursor is what modem speed shows: every such window
        // is a piece that can be drawn. Started over, it ends the same once more.
        if let Some(mut playback) = Playback::new(format, data, &limits) {
            let step = 1 + data.len() % 13;
            let rows = 1 + data.len() as u32 % 7;
            for round in 0..2 {
                let (mut steps, mut drawn) = (0, 0);
                while playback.advance(step) {
                    steps += 1;
                    // A few screens a round: drawing is most of what an input costs.
                    if steps % 5 == round && drawn < 3 {
                        drawn += 1;
                        let (_, row) = playback.cursor();
                        let screen = playback.so_far().window(row.saturating_sub(rows - 1), rows);
                        assert_eq!(screen.grid.height(), rows);
                        assert_eq!(screen.grid.width(), playback.so_far().grid.width());
                        let look = screen.look();
                        let size = screen.size_within(look, (24, 24));
                        let drawn = screen.draw(look, [0.0, 0.0, 1.0, 1.0], size).unwrap();
                        assert_eq!(drawn.len(), (size.0 * size.1 * 4) as usize);
                    }
                }
                assert_eq!(playback.so_far().grid, art.grid);
                assert_eq!(playback.so_far().ice, art.ice);
                playback.rewind();
                assert_eq!(playback.position(), 0);
            }
        }
        let mut look = art.look();
        let cells = grid.width() as usize * grid.height() as usize;
        for _ in 0..2 {
            // The whole picture small looks at every pixel of it, which is most of what an input
            // costs. So only small grids are drawn whole, and the player gets the time.
            if cells <= 400 {
                let size = art.size_within(look, (48, 48));
                let drawn = art.draw(look, [0.0, 0.0, 1.0, 1.0], size).unwrap();
                assert_eq!(drawn.len(), (size.0 * size.1 * 4) as usize);
            }
            // The bottom right corner at twice the font's own size.
            let (w, h) = art.native_size(look);
            let (tw, th) = (w.min(12), h.min(6));
            let corner = [
                1.0 - tw as f64 / w as f64,
                1.0 - th as f64 / h as f64,
                1.0,
                1.0,
            ];
            let tile = art.draw(look, corner, (tw * 2, th * 2)).unwrap();
            assert_eq!(tile.len(), (tw * th * 16) as usize);
            look = Look {
                nine: !look.nine,
                dos_aspect: !look.dos_aspect,
                ice: !look.ice,
                blink_off: true,
            };
        }
    }
});
