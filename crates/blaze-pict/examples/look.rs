//! Says what's in PICT files, one line each, and writes what was drawn as PPM pictures if asked to.
//!
//! ```sh
//! cargo run -p blaze-pict --example look -- [--ppm DIR] FILE...
//! ```
//!
//! No embedded picture is decoded here, as this crate has no decoder for them: their formats are named.

use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let mut ppm = None;
    if args.peek().map(String::as_str) == Some("--ppm") {
        args.next();
        ppm = args.next();
    }
    let limits = blaze_pict::Limits::default();
    for path in args {
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                println!("{name}\tunreadable\t{e}");
                continue;
            }
        };
        let began = std::time::Instant::now();
        let mut formats = Vec::new();
        let result = blaze_pict::read(&bytes, &limits, &mut |e| {
            formats.push(format!(
                "{} {}x{}",
                String::from_utf8_lossy(&e.codec).trim_end(),
                e.width,
                e.height
            ));
            None
        });
        let took = began.elapsed().as_millis();
        match result {
            Ok(p) => {
                let n = &p.notes;
                println!(
                    "{name}\tdrawn\t{}x{} v{} frame {}x{} bitmaps {} bad {} shapes {} texts {} unread {:?} simplified {} cut {}\t{took} ms",
                    p.width, p.height, n.version, n.frame.0, n.frame.1, n.bitmaps, n.bad_bitmaps, n.drawn_shapes, n.texts, formats, n.simplified, n.cut_short
                );
                if let Some(dir) = &ppm {
                    let mut out = format!("P6 {} {} 255\n", p.width, p.height).into_bytes();
                    out.extend(p.rgba.chunks_exact(4).flat_map(|px| [px[0], px[1], px[2]]));
                    let to = std::path::Path::new(dir).join(format!("{name}.ppm"));
                    if let Ok(mut file) = std::fs::File::create(to) {
                        let _ = file.write_all(&out);
                    }
                }
            }
            Err(blaze_pict::Error::NothingDrawn(n)) => println!(
                "{name}\tnothing\tv{} frame {}x{} shapes {} texts {} bad {} unread {:?} cut {}\t{took} ms",
                n.version, n.frame.0, n.frame.1, n.shapes, n.texts, n.bad_bitmaps, formats, n.cut_short
            ),
            Err(e) => println!("{name}\tno\t{e}\t{took} ms"),
        }
    }
}
