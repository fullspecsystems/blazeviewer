//! Prints what scene files say about themselves and what's in their grids: one line a file.
//!
//! ```text
//! cargo run -p blaze-ansi --example facts -- FILE...
//! ```

use std::path::Path;

use blaze_ansi::{Format, Ink, Limits};

fn main() {
    for file in std::env::args().skip(1) {
        let name = Path::new(&file)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(bytes) = std::fs::read(&file) else {
            println!("{name}: can't be read");
            continue;
        };
        let extension = Path::new(&file)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let format = Format::from_extension(extension).unwrap_or(Format::Ansi);
        match blaze_ansi::open(format, &bytes, &Limits::default()) {
            Err(why) => println!("{name}: {why}"),
            Ok(art) => {
                let cells = (0..art.grid.height()).flat_map(|row| art.grid.row(row).iter());
                let (mut all, mut blink, mut rgb, mut bright) = (0u32, 0u32, 0u32, 0u32);
                for cell in cells {
                    all += 1;
                    blink += cell.blink as u32;
                    rgb += matches!((cell.fg, cell.bg), (Ink::Rgb(_), _) | (_, Ink::Rgb(_))) as u32;
                    bright += matches!(cell.bg, Ink::Palette(8..)) as u32;
                }
                let look = art.look();
                let (w, h) = art.size(look);
                let year = art.sauce.as_ref().and_then(|s| s.date).map(|d| d.year);
                println!(
                    "{name}: {:?} {}x{} cells, {w}x{h} px, {} px cells, {} aspect, ice {}, year {year:?}, font {:?}, \
                     blink {blink} ({:.1}%), 24-bit {rgb}, bright bg {bright}{}",
                    art.kind,
                    art.grid.width(),
                    art.grid.height(),
                    if look.nine { 9 } else { 8 },
                    if look.dos_aspect { "DOS" } else { "square" },
                    art.ice,
                    art.missing_font.as_deref().unwrap_or("bundled"),
                    100.0 * blink as f64 / all.max(1) as f64,
                    if art.cut_short { ", CUT SHORT" } else { "" },
                );
            }
        }
    }
}
