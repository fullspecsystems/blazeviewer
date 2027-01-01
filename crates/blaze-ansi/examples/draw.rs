//! Draws a scene file into a PPM picture, to look at or to compare with another program's
//! render.
//!
//! ```text
//! cargo run -p blaze-ansi --example draw -- FILE OUT.ppm [options]
//!   --nine | --eight      cells 9 or 8 pixels wide
//!   --dos | --square      a DOS screen's tall pixels, or square ones
//!   --ice | --blink       the blink bit as a bright background, or as blinking
//!   --native              the font's own pixels, without the DOS screen's extra height
//!   --fit WxH             the largest size within a box
//!   --part L,T,R,B        a part only, each from 0 to 1
//!   --font16 TABLE        another 8 by 16 font: 4,096 bytes
//!   --narrow LIST         other letters for cells 8 pixels wide: entries of a code and 16 rows
//! ```
//!
//! Without options it's drawn as the file asks, at the size it's meant to be seen at.

use std::path::Path;

use blaze_ansi::{Font, Format, Limits};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(file), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("usage: draw FILE OUT.ppm [options], see the top of examples/draw.rs");
        std::process::exit(2);
    };
    let bytes = std::fs::read(file).expect("the file can be read");
    let extension = Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let format = Format::from_extension(extension).unwrap_or(Format::Ansi);
    let mut art = blaze_ansi::open(format, &bytes, &Limits::default()).expect("a scene file");
    let mut look = art.look();
    let (mut native, mut fit, mut part) = (false, None, [0.0, 0.0, 1.0, 1.0]);
    let mut options = args[2..].iter();
    while let Some(option) = options.next() {
        let mut value = || options.next().expect("the option's value").as_str();
        match option.as_str() {
            "--nine" => look.nine = true,
            "--eight" => look.nine = false,
            "--dos" => look.dos_aspect = true,
            "--square" => look.dos_aspect = false,
            "--ice" => look.ice = true,
            "--blink" => look.ice = false,
            "--native" => native = true,
            "--fit" => {
                let (w, h) = value().split_once('x').expect("WxH");
                fit = Some((w.parse().expect("a width"), h.parse().expect("a height")));
            }
            "--part" => {
                let sides: Vec<f64> = value()
                    .split(',')
                    .map(|v| v.parse().expect("0 to 1"))
                    .collect();
                part = sides.try_into().expect("four sides");
            }
            "--font16" => {
                let table = std::fs::read(value()).expect("the font table can be read");
                art.font = Font::from_table(16, &table).expect("4,096 bytes");
            }
            "--narrow" => {
                let list = std::fs::read(value()).expect("the list can be read");
                art.font = art.font.clone().with_narrow_letters(&list);
            }
            other => panic!("unknown option {other}"),
        }
    }
    let whole = match (native, fit) {
        (true, _) => art.native_size(look),
        (false, Some(max)) => art.size_within(look, max),
        (false, None) => art.size(look),
    };
    // A part keeps the whole's scale.
    let size = (
        ((part[2] - part[0]) * whole.0 as f64).round().max(1.0) as u32,
        ((part[3] - part[1]) * whole.1 as f64).round().max(1.0) as u32,
    );
    let started = std::time::Instant::now();
    let rgba = art.draw(look, part, size).expect("a drawable part");
    let took = started.elapsed();
    let mut ppm = format!("P6\n{} {}\n255\n", size.0, size.1).into_bytes();
    ppm.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(out, ppm).expect("the picture can be written");
    let grid = &art.grid;
    println!(
        "{}x{} cells, {:?}, font {} tall{}, {look:?}{}{} -> {}x{} in {took:.1?}",
        grid.width(),
        grid.height(),
        art.kind,
        art.font.height(),
        art.missing_font
            .as_ref()
            .map(|name| format!(" (wants {name})"))
            .unwrap_or_default(),
        if art.has_blink { ", has blink" } else { "" },
        if art.cut_short { ", cut short" } else { "" },
        size.0,
        size.1,
    );
}
