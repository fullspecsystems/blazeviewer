//! Pictures of old Macs (PICT, task #457) and scene art (task #173) that are made to fill the memory or to keep a worker
//! busy. After the pattern of `book/attack_tests.rs`, and with its limits: each test builds its file in memory, hands it
//! to the decoder as the viewer does, and nothing may take longer or need more than [`LONGEST`] and [`MOST`] say. They
//! have to run alone, as all tests together share one count of the memory:
//!
//! `cargo test --release -p blaze-app-core --lib -- attack_old_ --ignored --nocapture --test-threads=1`
//!
//! A picture is asked for three times, as the viewer asks: for the screen, small for a list, and whole for somebody who
//! zooms in. Random bytes are the fuzzers' part (`fuzz_targets/pict.rs`, `scene_art.rs`); these files are valid, and ask
//! for a great deal with little.

use std::time::{Duration, Instant};

use blaze_decode::{decode_named_bytes, FitBox};

/// In a release build on a fast Mac that does nothing else. A slow PC needs five times as long.
const LONGEST: Duration = Duration::from_secs(2);
const MOST: usize = 400 << 20;

pub(crate) fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

/// Runs `f`, says what it took, and holds it to the limits. Every attack is measured to its end first, so that one run
/// shows all of them: what went over is said when the test ends ([`Over`]).
pub(crate) fn measure<T>(over: &mut Over, what: &str, size: usize, f: impl FnOnce() -> T) -> T {
    let before = crate::test_memory::begins();
    let begun = Instant::now();
    let out = f();
    let took = begun.elapsed();
    let peak = crate::test_memory::peak().saturating_sub(before);
    let fine = took < LONGEST && peak < MOST;
    println!(
        "ATTACK {what}: file {:.3} MB, {took:.2?}, peak {:.0} MB{}",
        mb(size),
        mb(peak),
        if fine { "" } else { "   <== OVER" }
    );
    if !fine {
        over.0
            .push(format!("{what}: {took:.2?}, {:.0} MB", mb(peak)));
    }
    out
}

/// What went over the limits in one test.
#[derive(Default)]
pub(crate) struct Over(Vec<String>);

impl Over {
    pub(crate) fn none(self) {
        assert!(
            self.0.is_empty(),
            "over the limits:\n  {}",
            self.0.join("\n  ")
        );
    }
}

/// The picture as the viewer asks for it: for a screen, small, and whole.
fn shown(over: &mut Over, what: &str, name: &str, file: &[u8]) {
    let screen = FitBox {
        max_width: 2560,
        max_height: 1600,
    };
    let small = FitBox {
        max_width: 256,
        max_height: 256,
    };
    for (how, fit) in [
        ("for the screen", Some(screen)),
        ("small", Some(small)),
        ("whole", None),
    ] {
        let picture = measure(over, &format!("{what}, {how}"), file.len(), || {
            decode_named_bytes(name, file, fit, false)
        });
        match picture {
            Ok(p) => println!(
                "       {} by {}, of {} by {}",
                p.width, p.height, p.orig_width, p.orig_height
            ),
            Err(why) => println!("       no picture: {why}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- PICT

fn rect(top: i16, left: i16, bottom: i16, right: i16) -> Vec<u8> {
    [top, left, bottom, right]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

fn point(across: i16, down: i16) -> Vec<u8> {
    [down, across]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

/// A picture of version 2 being written, command by command, as a file: with the 512 bytes before it.
struct Pict(Vec<u8>);

impl Pict {
    fn new(height: i16, width: i16) -> Pict {
        let mut bytes = vec![0u8; 512];
        bytes.extend([0, 0]);
        bytes.extend(rect(0, 0, height, width));
        bytes.extend([0x00, 0x11, 0x02, 0xFF, 0x0C, 0x00]);
        bytes.extend([0xFF; 4]);
        bytes.extend([0u8; 20]);
        Pict(bytes)
    }

    fn op(mut self, op: u16, data: &[u8]) -> Pict {
        self.add(op, data);
        self
    }

    fn add(&mut self, op: u16, data: &[u8]) {
        if (self.0.len() - 512) % 2 == 1 {
            self.0.push(0);
        }
        self.0.extend(op.to_be_bytes());
        self.0.extend(data);
    }

    fn end(self) -> Vec<u8> {
        self.op(0xFF, &[]).0
    }
}

/// What a pixel map says after its bounds: packing, bits a pixel, parts.
fn pixel_map(pack_type: u16, bits: u16, parts: u16) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend(pack_type.to_be_bytes());
    out.extend([0u8; 4]);
    out.extend([0, 72, 0, 0, 0, 72, 0, 0]);
    out.extend(if bits > 8 { 16u16 } else { 0 }.to_be_bytes());
    out.extend(bits.to_be_bytes());
    out.extend(parts.to_be_bytes());
    out.extend((bits / parts.max(1)).to_be_bytes());
    out.extend([0u8; 12]);
    out
}

fn colour_table(colours: &[[u8; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; 6];
    out.extend((colours.len() as u16 - 1).to_be_bytes());
    for (i, c) in colours.iter().enumerate() {
        out.extend((i as u16).to_be_bytes());
        out.extend(c.iter().flat_map(|&v| [v, v]));
    }
    out
}

/// A row of `bytes` bytes that are all `value`, packed as runs (two bytes for every 128), behind its length.
fn row_of_runs(bytes: usize, value: u8) -> Vec<u8> {
    let mut runs = Vec::new();
    let mut left = bytes;
    while left > 0 {
        let run = left.min(128);
        match run {
            1 => runs.extend([0, value]),
            run => runs.extend([(257 - run) as u8, value]),
        }
        left -= run;
    }
    let mut out = match bytes > 250 {
        true => (runs.len() as u16).to_be_bytes().to_vec(),
        false => vec![runs.len() as u8],
    };
    out.extend(runs);
    out
}

/// A bitmap with a colour table, 8 bits a pixel, of `height` by `width` with every row one run, drawn into `to`.
fn packed_bitmap(height: i16, width: i16, to: [i16; 4]) -> Vec<u8> {
    let mut data = (0x8000u16 | width as u16).to_be_bytes().to_vec();
    data.extend(rect(0, 0, height, width));
    data.extend(pixel_map(0, 8, 1));
    data.extend(colour_table(&[[200, 30, 30], [30, 30, 200]]));
    data.extend(rect(0, 0, height, width));
    data.extend(rect(to[0], to[1], to[2], to[3]));
    data.extend([0, 0]);
    for y in 0..height {
        data.extend(row_of_runs(width as usize, (y % 2) as u8));
    }
    data
}

/// A frame as large as it can be said, and one command that paints all of it: a file of 600 bytes.
#[test]
#[ignore]
fn attack_old_pict_01_the_largest_frame() {
    let mut over = Over::default();
    for side in [8_000i16, 20_000, 32_000] {
        let file = Pict::new(side, side)
            .op(0x31, &rect(0, 0, side, side))
            .end();
        shown(
            &mut over,
            &format!("a frame of {side} by {side}, painted once"),
            "a.pict",
            &file,
        );
    }
    over.none();
}

/// The whole picture painted, filled with a pattern and inverted, again and again: twenty bytes a time.
#[test]
#[ignore]
fn attack_old_pict_02_painted_over_and_over() {
    let mut over = Over::default();
    for (side, times) in [(8_000i16, 2_000), (8_000, 100_000), (1_000, 300_000)] {
        let mut pict = Pict::new(side, side);
        for n in 0..times {
            let whole = rect(0, 0, side, side);
            match n % 3 {
                0 => pict.add(0x31, &whole),
                1 => {
                    pict.add(0x0A, &[0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55]);
                    pict.add(0x34, &whole);
                }
                _ => pict.add(0x33, &whole),
            }
        }
        let file = pict.end();
        shown(
            &mut over,
            &format!("{side} by {side} painted, filled and inverted {times} times"),
            "a.pict",
            &file,
        );
    }
    over.none();
}

/// Shapes whose cost isn't their size: polygons of sixteen thousand points that cross every row, lines with a pen as large
/// as the picture, ovals, arcs and rounded corners of the whole frame.
#[test]
#[ignore]
fn attack_old_pict_03_shapes_that_cost_more_than_they_show() {
    let mut over = Over::default();
    let side = 8_000i16;
    // A zigzag from the top to the bottom and back, 16,000 times: every row crosses every edge.
    let zigzag = |points: usize| {
        let mut data = ((10 + points * 4) as u16).to_be_bytes().to_vec();
        data.extend(rect(0, 0, side, side));
        for n in 0..points {
            let across = (n * side as usize / points) as i16;
            data.extend(point(across, if n % 2 == 0 { 0 } else { side }));
        }
        data
    };
    for (points, times) in [(16_000usize, 1), (16_000, 50), (16_000, 250)] {
        let mut pict = Pict::new(side, side);
        for _ in 0..times {
            pict.add(0x71, &zigzag(points));
        }
        let file = pict.end();
        shown(
            &mut over,
            &format!("{times} polygons of {points} points over {side} by {side}"),
            "a.pict",
            &file,
        );
    }
    // The same as outlines, with a thick pen.
    let mut pict = Pict::new(side, side).op(0x07, &point(64, 64));
    for _ in 0..50 {
        pict.add(0x70, &zigzag(16_000));
    }
    shown(
        &mut over,
        "50 outlines of 16,000 points with a pen of 64",
        "a.pict",
        &pict.end(),
    );
    // Lines from corner to corner with a pen as large as the picture.
    for (pen, times) in [(side, 1), (side, 200), (2_000, 5_000)] {
        let mut pict = Pict::new(side, side).op(0x07, &point(pen, pen));
        for n in 0..times {
            let mut line = point(0, (n % 7) as i16);
            line.extend(point(side, side));
            pict.add(0x20, &line);
        }
        shown(
            &mut over,
            &format!("{times} lines across {side} by {side} with a pen of {pen}"),
            "a.pict",
            &pict.end(),
        );
    }
    // Ovals, arcs and rounded rectangles of the whole frame, framed with a thick pen and painted.
    let mut pict = Pict::new(side, side)
        .op(0x07, &point(500, 500))
        .op(0x0B, &point(side, side));
    for n in 0..30_000i16 {
        let whole = rect(0, 0, side, side);
        match n % 6 {
            0 => pict.add(0x50, &whole),
            1 => pict.add(0x51, &whole),
            2 => pict.add(0x40, &whole),
            3 => pict.add(0x41, &whole),
            4 => pict.add(0x60, &[whole.clone(), vec![0, 0, 1, 103]].concat()),
            _ => pict.add(0x61, &[whole.clone(), vec![0, 0, 1, 103]].concat()),
        }
    }
    shown(
        &mut over,
        "30,000 ovals, arcs and rounded rectangles of the whole frame",
        "a.pict",
        &pict.end(),
    );
    over.none();
}

/// Regions: a shape of thirty thousand rows that each change at thousands of places, painted, and as the clip for
/// thousands of small shapes.
#[test]
#[ignore]
fn attack_old_pict_04_regions() {
    let mut over = Over::default();
    let side = 8_000i16;
    // As many rows as fit into 64 KB, each with as many places: `rows` rows of `places` places.
    let comb = |rows: i16, places: i16| {
        let mut words: Vec<i16> = Vec::new();
        for row in 0..rows {
            words.push(row * (side / rows));
            for place in 0..places {
                words.push(place * (side / places));
            }
            words.push(0x7FFF);
        }
        words.push(0x7FFF);
        let mut data = ((10 + words.len() * 2) as u16).to_be_bytes().to_vec();
        data.extend(rect(0, 0, side, side));
        data.extend(words.iter().flat_map(|v| v.to_be_bytes()));
        data
    };
    for (rows, places, times) in [
        (15i16, 2_000i16, 1),
        (15, 2_000, 200),
        (2_000, 14, 200),
        (170, 190, 240),
    ] {
        let mut pict = Pict::new(side, side);
        for _ in 0..times {
            pict.add(0x81, &comb(rows, places));
        }
        let file = pict.end();
        shown(
            &mut over,
            &format!("{times} regions of {rows} rows with {places} places"),
            "a.pict",
            &file,
        );
    }
    // One comb as the clip, and then small rectangles, each of which has to be cut to it.
    let mut pict = Pict::new(side, side).op(0x01, &comb(170, 190));
    for n in 0..200_000i32 {
        let (x, y) = ((n % 7_900) as i16, ((n * 7) % 7_900) as i16);
        pict.add(0x31, &rect(y, x, y + 90, x + 90));
    }
    shown(
        &mut over,
        "200,000 small rectangles under a clip of 170 rows with 190 places",
        "a.pict",
        &pict.end(),
    );
    // The clip set anew before every shape.
    let mut pict = Pict::new(side, side);
    for n in 0..240i16 {
        pict.add(0x01, &comb(170, 190));
        pict.add(0x31, &rect(0, 0, side, side - n));
    }
    shown(
        &mut over,
        "240 clips of 170 rows with 190 places, each with the frame painted under it",
        "a.pict",
        &pict.end(),
    );
    over.none();
}

/// Bitmaps that say they're huge and hold next to nothing: every row is one run.
#[test]
#[ignore]
fn attack_old_pict_05_bitmaps_of_a_huge_size_and_little_data() {
    let mut over = Over::default();
    for (height, width, times) in [
        (8_000i16, 8_000i16, 1),
        (30_000, 16_000, 1),
        (30_000, 16_000, 8),
        (2_000, 2_000, 400),
    ] {
        let mut pict = Pict::new(8_000, 8_000);
        for _ in 0..times {
            pict.add(0x98, &packed_bitmap(height, width, [0, 0, 8_000, 8_000]));
        }
        let file = pict.end();
        shown(
            &mut over,
            &format!("{times} bitmaps of {height} by {width} in runs, each over 8,000 by 8,000"),
            "a.pict",
            &file,
        );
    }
    // A bitmap that says it has thirty thousand rows and ends after its header, many times.
    let mut pict = Pict::new(8_000, 8_000).op(0x31, &rect(0, 0, 10, 10));
    let mut empty = packed_bitmap(0, 16_000, [0, 0, 8_000, 8_000]);
    empty[2..10].copy_from_slice(&rect(0, 0, 30_000, 16_000));
    for _ in 0..20_000 {
        pict.add(0x98, &empty);
    }
    shown(
        &mut over,
        "20,000 bitmaps that say 30,000 rows and have none",
        "a.pict",
        &pict.end(),
    );
    // Eight pixels stretched over the whole picture, again and again. (Rows of fewer than eight bytes aren't packed.)
    let mut pict = Pict::new(8_000, 8_000);
    for _ in 0..100_000 {
        pict.add(0x98, &packed_bitmap(1, 8, [0, 0, 8_000, 8_000]));
    }
    shown(
        &mut over,
        "a bitmap of 1 by 8 stretched over 8,000 by 8,000, 100,000 times",
        "a.pict",
        &pict.end(),
    );
    over.none();
}

/// Text: the most runs a picture may have, each of the most letters, in sizes and fonts that change with every run, so
/// that nothing drawn before is of use. And the same beside the picture, where nothing of it shows and all of it has
/// to be drawn to find that out.
#[test]
#[ignore]
fn attack_old_pict_06_text() {
    let mut over = Over::default();
    // The first letter of a run of the app has the computer's fonts read, once: 0.02 to 0.06 s here. It's measured by
    // itself, so that it isn't counted to the first file below.
    let mut one = Pict::new(100, 100);
    one.add(0x0D, &12i16.to_be_bytes());
    let mut text = point(50, 10);
    text.extend([1, b'A']);
    one.add(0x28, &text);
    let one = one.end();
    measure(
        &mut over,
        "the first letter of a run of the app: the computer's fonts are read",
        one.len(),
        || decode_named_bytes("a.pict", &one, None, false).is_ok(),
    );
    // `beside`: far to the right of the picture and below it, where nothing of it shows.
    let run = |pict: &mut Pict, n: usize, size: i16, letters: usize, beside: bool| {
        pict.add(0x0D, &size.to_be_bytes());
        pict.add(0x04, &[(n % 64) as u8]);
        let mut text = match beside {
            true => point(20_000, 20_000),
            false => point(0, (n % 4_000) as i16),
        };
        text.push(letters as u8);
        text.extend((0..letters).map(|i| 33 + ((n * 7 + i) % 90) as u8));
        pict.add(0x28, &text);
    };
    for (runs, size, letters, beside, what) in [
        (
            10_000usize,
            12i16,
            255usize,
            false,
            "10,000 runs of 255 letters at 12 points",
        ),
        (
            10_000,
            0,
            255,
            false,
            "10,000 runs of 255 letters, each in another size up to 400 points",
        ),
        (
            2_000,
            2_000,
            8,
            false,
            "2,000 runs of 8 letters at 2,000 points",
        ),
        (
            10_000,
            -1,
            40,
            false,
            "10,000 runs of 40 letters, each in another size up to 2,000 points",
        ),
        (
            10_000,
            2_000,
            8,
            true,
            "10,000 runs of 8 letters at 2,000 points beside the picture",
        ),
        (
            10_000,
            0,
            255,
            true,
            "10,000 runs of 255 letters in sizes up to 400 points beside the picture",
        ),
    ] {
        // Something to draw, so that there's a picture also when all the text is beside it.
        let mut pict = Pict::new(4_000, 4_000).op(0x31, &rect(0, 0, 10, 10));
        for n in 0..runs {
            let size = match size {
                0 => 3 + (n % 398) as i16,
                -1 => 3 + (n % 1_998) as i16,
                size => size,
            };
            run(&mut pict, n, size, letters, beside);
        }
        shown(&mut over, what, "a.pict", &pict.end());
    }
    over.none();
}

/// A picture of one colour, as a PNG: next to nothing in the file, and `side` by `side` once it's read.
fn flat_png(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, side, side);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Best);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&vec![90u8; side as usize * side as usize * 4])
        .unwrap();
    writer.finish().unwrap();
    out
}

/// The checksum at the end of a PNG's chunk, over its four letters and what it holds.
fn png_sum(chunk: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for &byte in chunk {
        sum ^= u32::from(byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(sum & 1));
        }
    }
    !sum
}

/// QuickTime's command for a picture in another format, which says it's `size` and holds `picture`.
fn embedded(codec: &[u8; 4], size: (u16, u16), picture: &[u8], to: [i16; 4]) -> Vec<u8> {
    let mut q = vec![0u8, 0];
    for m in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        q.extend(m.to_be_bytes());
    }
    q.extend([0u8; 4]);
    q.extend(rect(0, 0, 0, 0));
    q.extend([0, 0]);
    q.extend(rect(to[0], to[1], to[2], to[3]));
    q.extend([0u8; 8]);
    let mut about = 86u32.to_be_bytes().to_vec();
    about.extend(codec);
    about.resize(32, 0);
    about.extend(size.0.to_be_bytes());
    about.extend(size.1.to_be_bytes());
    about.resize(44, 0);
    about.extend((picture.len() as u32).to_be_bytes());
    about.resize(82, 0);
    about.extend(24u16.to_be_bytes());
    about.resize(86, 0);
    q.extend(about);
    q.extend(picture);
    let mut data = (q.len() as u32).to_be_bytes().to_vec();
    data.extend(q);
    data
}

/// Pictures in other formats inside a PICT: one that unpacks to sixty-four million pixels from a few kilobytes, and the
/// same one many times over. What it says of its size is one thing, and what's in it another.
#[test]
#[ignore]
fn attack_old_pict_07_pictures_inside() {
    let mut over = Over::default();
    let large = flat_png(8_000);
    println!(
        "       a PNG of 8,000 by 8,000 in one colour has {:.3} MB",
        mb(large.len())
    );
    // For comparison, and not held to the limits here: the same PNG by itself, which is every decoder's way to a size.
    shown(
        &mut Over::default(),
        "for comparison, the PNG of 8,000 by 8,000 by itself",
        "a.png",
        &large,
    );
    for times in [1usize, 4, 16, 64] {
        let mut pict = Pict::new(8_000, 8_000);
        for _ in 0..times {
            pict.add(
                0x8200,
                &embedded(b"png ", (8_000, 8_000), &large, [0, 0, 8_000, 8_000]),
            );
        }
        let file = pict.end();
        shown(
            &mut over,
            &format!("{times} PNGs of 8,000 by 8,000 inside a PICT of 8,000 by 8,000"),
            "a.pict",
            &file,
        );
    }
    // It says it's small, and isn't.
    let mut pict = Pict::new(100, 100);
    for _ in 0..16 {
        pict.add(
            0x8200,
            &embedded(b"png ", (10, 10), &large, [0, 0, 100, 100]),
        );
    }
    shown(
        &mut over,
        "16 PNGs of 8,000 by 8,000 that say 10 by 10, in a PICT of 100 by 100",
        "a.pict",
        &pict.end(),
    );
    // As large as a picture inside may be, each drawn into one pixel: one, a few, and two hundred of them.
    let largest = flat_png(3_464);
    for times in [1usize, 2, 4, 200] {
        let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
        for _ in 0..times {
            pict.add(
                0x8200,
                &embedded(b"png ", (3_464, 3_464), &largest, [0, 0, 1, 1]),
            );
        }
        shown(
            &mut over,
            &format!("{times} PNGs of 3,464 by 3,464, each drawn into one pixel"),
            "a.pict",
            &pict.end(),
        );
    }
    // Its own header says 10 by 10, over data for 8,000 by 8,000: the large PNG with its first chunk rewritten.
    let mut lying = large.clone();
    lying[16..24].copy_from_slice(&[0, 0, 0, 10, 0, 0, 0, 10]);
    let sum = png_sum(&lying[12..29]);
    lying[29..33].copy_from_slice(&sum.to_be_bytes());
    let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
    for _ in 0..16 {
        pict.add(
            0x8200,
            &embedded(b"png ", (8_000, 8_000), &lying, [0, 0, 2_000, 2_000]),
        );
    }
    shown(
        &mut over,
        "16 PNGs whose header says 10 by 10 over data for 8,000 by 8,000",
        "a.pict",
        &pict.end(),
    );
    // Marked as HDR, which the decoder takes through floats: 16 bytes for each pixel where the others have 4.
    let mut hdr = Vec::new();
    let mut encoder = png::Encoder::new(&mut hdr, 4_000, 3_000);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_chunk(png::chunk::ChunkType(*b"cICP"), &[9, 16, 0, 1])
        .unwrap();
    writer
        .write_image_data(&vec![90u8; 4_000 * 3_000 * 4])
        .unwrap();
    writer.finish().unwrap();
    let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
    for _ in 0..4 {
        pict.add(
            0x8200,
            &embedded(b"png ", (4_000, 3_000), &hdr, [0, 0, 2_000, 2_000]),
        );
    }
    shown(
        &mut over,
        "4 PNGs of 4,000 by 3,000 marked as HDR",
        "a.pict",
        &pict.end(),
    );
    // JPEGs of noise, as large as a picture inside may be: the most work a decoder has for each pixel. Plain ones, and
    // progressive ones, which a decoder goes over several times and keeps whole in numbers before it has any pixels.
    // Those are only made in a build with the export's own JPEG encoder (`--features export-codecs`).
    let mut seed = 0x2545_F491u32;
    let noise: Vec<u8> = (0..4_000usize * 3_000 * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    let rgba: Vec<u8> = noise
        .chunks_exact(3)
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    let plain = blaze_encode::encode_jpeg_rgba8(&rgba, 4_000, 3_000, 60).unwrap();
    drop(rgba);
    let progressive = blaze_encode::encode_jpeg(
        &blaze_encode::ExportImage {
            width: 4_000,
            height: 3_000,
            channels: blaze_encode::Channels::Rgb,
            samples: blaze_encode::Samples::U8(noise),
            color: blaze_encode::OutputColor::Srgb,
            notes: Vec::new(),
            metadata: Default::default(),
        },
        60,
    )
    .unwrap();
    let is_progressive = progressive.windows(2).any(|pair| pair == [0xFF, 0xC2]);
    assert_eq!(is_progressive, blaze_encode::jpeg::JPEGLI);
    if !is_progressive {
        println!("       no progressive JPEG in this build: run with --features export-codecs for that one");
    }
    for (jpeg, kind) in [(&plain, "plain"), (&progressive, "progressive")] {
        if kind == "progressive" && !is_progressive {
            continue;
        }
        println!(
            "       a {kind} JPEG of noise, 4,000 by 3,000, has {:.1} MB",
            mb(jpeg.len())
        );
        for times in [1usize, 12] {
            let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
            for _ in 0..times {
                pict.add(
                    0x8200,
                    &embedded(b"jpeg", (4_000, 3_000), jpeg, [0, 0, 2_000, 2_000]),
                );
            }
            shown(
                &mut over,
                &format!("{times} {kind} JPEGs of noise, 4,000 by 3,000"),
                "a.pict",
                &pict.end(),
            );
        }
        // The most memory: one in a PICT that says the picture inside has 8,000 by 8,000, and is drawn as large as a
        // PICT may be to keep that detail.
        let pict = Pict::new(8_000, 8_000).op(
            0x8200,
            &embedded(b"jpeg", (8_000, 8_000), jpeg, [0, 0, 8_000, 8_000]),
        );
        shown(
            &mut over,
            &format!("1 {kind} JPEG of noise, 4,000 by 3,000, in a PICT drawn at 8,000 by 8,000"),
            "a.pict",
            &pict.end(),
        );
    }
    // PNGs of noise, which have to be unpacked byte for byte: four of 4,000 by 3,000.
    let mut noisy = Vec::new();
    let mut encoder = png::Encoder::new(&mut noisy, 4_000, 3_000);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().unwrap();
    let mut seed = 0x9E37_79B9u32;
    let noise: Vec<u8> = (0..4_000usize * 3_000 * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    writer.write_image_data(&noise).unwrap();
    writer.finish().unwrap();
    drop(noise);
    println!(
        "       a PNG of noise, 4,000 by 3,000, has {:.1} MB",
        mb(noisy.len())
    );
    for times in [1usize, 4] {
        let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
        for _ in 0..times {
            pict.add(
                0x8200,
                &embedded(b"png ", (4_000, 3_000), &noisy, [0, 0, 2_000, 2_000]),
            );
        }
        shown(
            &mut over,
            &format!("{times} PNGs of noise, 4,000 by 3,000"),
            "a.pict",
            &pict.end(),
        );
    }
    drop(noisy);
    // Many small ones.
    let small = flat_png(64);
    let mut pict = Pict::new(2_000, 2_000);
    for n in 0..50_000i32 {
        let (x, y) = ((n % 1_900) as i16, ((n * 3) % 1_900) as i16);
        pict.add(
            0x8200,
            &embedded(b"png ", (64, 64), &small, [y, x, y + 64, x + 64]),
        );
    }
    shown(
        &mut over,
        "50,000 PNGs of 64 by 64 inside a PICT",
        "a.pict",
        &pict.end(),
    );
    over.none();
}

/// Sixteen megabytes of commands that draw nothing: no-ops, comments, colours, and commands nobody knows.
#[test]
#[ignore]
fn attack_old_pict_08_commands_that_draw_nothing() {
    let mut over = Over::default();
    let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
    pict.0.resize(16 << 20, 0);
    shown(
        &mut over,
        "16 MB of commands that do nothing",
        "a.pict",
        &pict.end(),
    );
    let mut pict = Pict::new(2_000, 2_000).op(0x31, &rect(0, 0, 10, 10));
    while pict.0.len() < 16 << 20 {
        pict.add(0xA1, &[0, 100, 0, 4, 1, 2, 3, 4]);
        pict.add(0x1A, &[255, 255, 0, 0, 0, 0]);
        pict.add(0x01, &[&[0u8, 10][..], &rect(0, 0, 2_000, 2_000)].concat());
    }
    shown(
        &mut over,
        "16 MB of comments, colours and clips",
        "a.pict",
        &pict.end(),
    );
    over.none();
}

/// Small files whose every unit of work was more work than a painted pixel: pieces of a pie, outlines, and spans
/// behind a clip of thousands of pieces (the second review, 2027-01-02: three to five seconds for files of a few
/// hundred bytes, and minutes for lines behind a comb).
#[test]
#[ignore]
fn attack_old_pict_09_work_that_was_worth_more_than_its_count() {
    let mut over = Over::default();
    let side = 8_000i16;
    let all = rect(0, 0, side, side);
    let angles = |from: i16, sweep: i16| [from.to_be_bytes(), sweep.to_be_bytes()].concat();
    // A comb of 4,000 teeth over every row.
    let comb = {
        let mut words: Vec<i16> = Vec::new();
        for row in [0, side] {
            words.push(row);
            words.extend(0..side);
            words.push(0x7FFF);
        }
        words.push(0x7FFF);
        let mut data = ((10 + words.len() * 2) as u16).to_be_bytes().to_vec();
        data.extend(&all);
        data.extend(words.iter().flat_map(|v| v.to_be_bytes()));
        data
    };
    let mut pies = Pict::new(side, side).op(0x61, &[&all[..], &angles(0, 180)].concat());
    let mut outlines = Pict::new(side, side).op(0x50, &all);
    let mut behind = Pict::new(side, side).op(0x01, &comb);
    let mut mixed = Pict::new(side, side)
        .op(0x08, &[0, 32])
        .op(0x31, &all)
        .op(0x39, &[])
        .op(0x39, &[])
        .op(0x50, &all);
    for n in 0..50_000 {
        if n < 20 {
            pies.add(0x69, &angles(90, 180));
        }
        outlines.add(0x58, &[]);
        behind.add(0x20, &all);
        mixed.add(0x58, &[]);
    }
    let zigzag: Vec<u8> = (0..side)
        .flat_map(|n| point(n, if n % 2 == 0 { 0 } else { side }))
        .collect();
    let mut shape = ((10 + zigzag.len()) as u16).to_be_bytes().to_vec();
    shape.extend(&all);
    shape.extend(zigzag);
    let mut zigzags = Pict::new(side, side).op(0x70, &shape);
    for _ in 0..50 {
        zigzags.add(0x78, &[]);
    }
    for (what, pict) in [
        ("halves of a pie, over and over", pies),
        ("50,000 outlines of an oval", outlines),
        ("50,000 lines behind a comb of 4,000 teeth", behind),
        (
            "the outline of a zigzag of 8,000 points, over and over",
            zigzags,
        ),
        ("rectangles that mix, and then outlines", mixed),
    ] {
        shown(&mut over, what, "a.pict", &pict.end());
    }
    over.none();
}

// ----------------------------------------------------------------------------------------------------------- scene art

/// The most a scene file may have, which whoever reads one for the viewer holds to.
const SCENE: usize = blaze_decode::MAX_SCENE_BYTES;

/// Everything the viewer does with a scene file: its picture, what Details says of it, its text for selecting and for
/// the Text tab, and, where it's one that's played, all of it through the player as a modem of 28,800 baud brings it.
fn scene(over: &mut Over, what: &str, name: &str, file: &[u8]) {
    shown(over, what, name, file);
    let info = measure(over, &format!("{what}, for Details"), file.len(), || {
        blaze_decode::scene_info(name, file)
    });
    match info {
        Ok(info) => println!(
            "       {} columns, {} rows, meant to be seen at {:?}, cut short {}",
            info.columns, info.rows, info.size, info.cut_short
        ),
        Err(why) => println!("       no details: {why}"),
    }
    let text = measure(over, &format!("{what}, as text"), file.len(), || {
        blaze_decode::scene_text_and_words(name, file)
    });
    if let Ok((text, words)) = text {
        println!(
            "       {:.1} MB of text, {:.1} MB of words",
            mb(text.len()),
            mb(words.len())
        );
    }
    let steps = measure(
        over,
        &format!("{what}, played to its end"),
        file.len(),
        || {
            let (mut play, _look) = blaze_decode::scene_playback(name, file)?;
            let mut steps = 0u64;
            while play.advance(2880) {
                steps += 1;
            }
            Some(steps)
        },
    );
    if let Some(steps) = steps {
        println!("       {steps} seconds of a modem");
    }
}

/// `piece` again and again, up to the most a scene file may have.
fn filled(begins: &[u8], piece: &[u8]) -> Vec<u8> {
    let mut file = begins.to_vec();
    while file.len() + piece.len() <= SCENE {
        file.extend(piece);
    }
    file
}

/// A jump to a far row, and one letter there: twelve bytes.
#[test]
#[ignore]
fn attack_old_scene_01_jumps_to_far_rows() {
    let mut over = Over::default();
    scene(
        &mut over,
        "a jump to row 25,000 and a letter",
        "a.ans",
        b"\x1b[25000;80H#",
    );
    scene(
        &mut over,
        "a jump to row 9,999,999 and a letter",
        "a.ans",
        b"\x1b[9999999;1H#",
    );
    let there_and_back = filled(b"", b"\x1b[1;1H#\x1b[25000;80H#");
    scene(
        &mut over,
        "the first row and row 25,000 in turns",
        "a.ans",
        &there_and_back,
    );
    let down = filled(b"", b"\x1b[30000B#\x1b[30000A#");
    scene(
        &mut over,
        "30,000 rows down and up in turns",
        "a.ans",
        &down,
    );
    over.none();
}

/// A screen of 25,000 rows, and then fourteen megabytes of commands that clear it.
#[test]
#[ignore]
fn attack_old_scene_02_cleared_over_and_over() {
    let mut over = Over::default();
    let mut rows = Vec::new();
    for _ in 0..25_000 {
        rows.extend([b'#'; 80]);
    }
    for (what, piece) in [
        ("cleared whole", &b"\x1b[2J"[..]),
        (
            "cleared whole, with a letter at its end each time",
            b"\x1b[2J\x1b[25000;80H#",
        ),
        ("cleared from the top to the end", b"\x1b[1;1H\x1b[J#"),
        ("cleared from the end to the top", b"\x1b[25000;80H\x1b[1J#"),
        ("its last line cleared", b"\x1b[25000;1H\x1b[2K#"),
    ] {
        let file = filled(&rows, piece);
        scene(
            &mut over,
            &format!("25,000 rows, {what}, over and over"),
            "a.ans",
            &file,
        );
    }
    over.none();
}

/// Sixteen megabytes of one thing.
#[test]
#[ignore]
fn attack_old_scene_03_sixteen_megabytes_of_one_thing() {
    let mut over = Over::default();
    let mut one_code = b"\x1b[".to_vec();
    one_code.resize(SCENE - 1, b';');
    one_code.push(b'm');
    let mut digits = b"\x1b[".to_vec();
    digits.resize(SCENE - 1, b'9');
    digits.push(b'H');
    for (what, file) in [
        ("letters", filled(b"", b"#")),
        ("new lines", filled(b"", b"\n")),
        (
            "letters, each in colours of its own",
            filled(b"", b"\x1b[1;5;31;44m#"),
        ),
        (
            "letters, each in a colour of 24 bits",
            filled(b"", b"\x1b[1;255;128;0t#"),
        ),
        ("letters that overwrite one row", filled(b"", b"\r#")),
        ("tabs", filled(b"", b"\t")),
        ("codes that begin and never end", filled(b"", b"\x1b[")),
        ("one code of 16 MB of semicolons", one_code),
        ("one code with a number of 16 MB of digits", digits),
        (
            "places kept and gone back to",
            filled(b"#", b"\x1b[s\x1b[99999B#\x1b[u"),
        ),
    ] {
        scene(&mut over, &format!("16 MB of {what}"), "a.ans", &file);
    }
    over.none();
}

/// The record at a file's end says how wide it is.
#[test]
#[ignore]
fn attack_old_scene_04_as_wide_as_the_record_says() {
    use blaze_decode::blaze_ansi::sauce;
    let mut over = Over::default();
    for columns in [4_096u16, 4_097, 65_535] {
        let mut file = filled(b"", b"#");
        file.truncate(SCENE - 200);
        file.push(0x1A);
        file.extend(sauce::record(1, 1, [columns, 0], 0, ""));
        scene(
            &mut over,
            &format!("16 MB of letters in {columns} columns"),
            "a.ans",
            &file,
        );
    }
    // A screen's memory (BinaryText), which the record gives a width of two columns, and one of 510.
    for half in [1u8, 255] {
        let mut file = filled(b"", &[0xDB, 0x1F]);
        file.truncate(SCENE - 200);
        file.push(0x1A);
        file.extend(sauce::record(5, half, [0, 0], 0, ""));
        scene(
            &mut over,
            &format!(
                "16 MB of a screen's memory, {} columns wide",
                u32::from(half) * 2
            ),
            "a.bin",
            &file,
        );
    }
    over.none();
}

/// XBIN: a header that says 65,535 by 65,535, cells in runs of 64, and a font of its own.
#[test]
#[ignore]
fn attack_old_scene_05_xbin() {
    use blaze_decode::blaze_ansi::xbin_header;
    let mut over = Over::default();
    for (width, height) in [
        (65_535u16, 65_535u16),
        (4_096, 65_535),
        (160, 65_535),
        (1, 65_535),
    ] {
        // Runs of 64 cells of one character and one colour: three bytes each.
        let file = filled(&xbin_header(width, height, 16, 4), &[0xFF, 0xDB, 0x1F]);
        scene(
            &mut over,
            &format!("an XBIN of {width} by {height} in runs"),
            "a.xb",
            &file,
        );
        let file = filled(&xbin_header(width, height, 16, 0), &[0xDB, 0x1F]);
        scene(
            &mut over,
            &format!("an XBIN of {width} by {height}, cell by cell"),
            "a.xb",
            &file,
        );
    }
    // With a font of 32 rows and 512 characters, and a palette.
    let mut begins = xbin_header(80, 65_535, 32, 1 | 2 | 4 | 16);
    begins.extend([63u8; 48]);
    begins.extend(vec![0xFFu8; 512 * 32]);
    let file = filled(&begins, &[0xFF, 0xDB, 0x1F]);
    scene(
        &mut over,
        "an XBIN of 80 by 65,535 with a font of 512 characters 32 rows high",
        "a.xb",
        &file,
    );
    over.none();
}

/// The files of the drawing programs: iCE Draw's runs, Artworx's cells, and TundraDraw's jumps to a row.
#[test]
#[ignore]
fn attack_old_scene_06_the_drawing_programs() {
    let mut over = Over::default();
    let tail = vec![0u8; 4096 + 48];
    for width in [1u16, 80, 4_096] {
        let mut begins = b"\x041.4".to_vec();
        begins.extend([0, 0, 0, 0]);
        begins.extend((width - 1).to_le_bytes());
        begins.extend([0, 0]);
        let mut file = filled(&begins, &[1, 0, 255, 255, 0xDB, 0x1F]);
        file.truncate(SCENE - tail.len());
        file.truncate(file.len() - (file.len() - begins.len()) % 6);
        file.extend(&tail);
        scene(
            &mut over,
            &format!("iCE Draw, {width} columns, 16 MB of runs of 255"),
            "a.idf",
            &file,
        );
    }
    let mut begins = vec![1u8];
    begins.extend(vec![0u8; 192 + 4096]);
    let file = filled(&begins, &[0xDB, 0x1F]);
    scene(&mut over, "Artworx, 16 MB of cells", "a.adf", &file);
    // TundraDraw says where it goes on, as a row and a column of 32 bits each.
    let jump = |row: u32, column: u32| {
        let mut to = vec![1u8];
        to.extend(row.to_be_bytes());
        to.extend(column.to_be_bytes());
        to.push(b'#');
        to
    };
    let begins = b"\x18TUNDRA24".to_vec();
    let far = [begins.clone(), jump(4_000_000_000, 0)].concat();
    scene(
        &mut over,
        "TundraDraw, one jump to row 4,000,000,000",
        "a.tnd",
        &far,
    );
    let turns = filled(&begins, &[jump(0, 0), jump(24_999, 79)].concat());
    scene(
        &mut over,
        "TundraDraw, the first row and row 25,000 in turns",
        "a.tnd",
        &turns,
    );
    let colours = filled(&begins, &[6, b'#', 0, 255, 0, 0, 0, 0, 0, 255]);
    scene(
        &mut over,
        "TundraDraw, 16 MB of letters in colours of 24 bits",
        "a.tnd",
        &colours,
    );
    over.none();
}

// ------------------------------------------------------------------------------------------------------------- StuffIt

/// The fork of the second review's archive: 223 bytes in StuffIt's slowest packing that unpack to 128 MB.
const A_FORK_OF_TWO_RUNS: &[u8] =
    include_bytes!("../../blaze-source/tests/fixtures/stuffit/two-runs.method15");

/// A file on the disk for as long as the test runs.
fn on_disk(name: &str, bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (folder, path)
}

/// A few hundred packed bytes that say they're pictures of 128 MB, ten of them in an archive of 3 KB (the second
/// review, 2027-01-02: 13 s for each, which nothing could call off). Each picture is asked for as the viewer does.
#[test]
#[ignore]
fn attack_old_sit_01_a_few_bytes_that_say_many_megabytes() {
    use blaze_source::ItemSource;
    let mut over = Over::default();
    for says in [256u32 << 20, 128 << 20, 16 << 20] {
        let mut file = b"SIT!\0\x0A".to_vec();
        file.extend((22 + 10 * (112 + A_FORK_OF_TWO_RUNS.len() as u32)).to_be_bytes());
        file.extend(b"rLau\x01\0\0\0\0\0\0\0");
        for n in 0..10 {
            let mut header = vec![0u8; 112];
            header[1] = 15;
            let name = format!("{n}.jpg");
            header[2] = name.len() as u8;
            header[3..3 + name.len()].copy_from_slice(name.as_bytes());
            header[88..92].copy_from_slice(&says.to_be_bytes());
            header[96..100].copy_from_slice(&(A_FORK_OF_TWO_RUNS.len() as u32).to_be_bytes());
            file.extend(header);
            file.extend(A_FORK_OF_TWO_RUNS);
        }
        let (_folder, path) = on_disk("a.sit", &file);
        let what = format!("ten pictures that say {} MB each, all ten read", says >> 20);
        let read = measure(&mut over, &what, file.len(), || {
            let source =
                blaze_source::SitSource::open(&path, |_: &str| true, None, 4 << 30).unwrap();
            (0..source.len())
                .filter(|&i| source.bytes(i).is_ok())
                .count()
        });
        println!("       {read} of them came out");
    }
    over.none();
}

/// Folders in folders with long names, and very many small files in the innermost: each file takes 113 bytes in the
/// archive and 4,000 as a name with its folders (the second review: 35 s and 148 MB for the card of 2 MB).
#[test]
#[ignore]
fn attack_old_sit_02_names_that_grow() {
    use blaze_source::ItemSource;
    let mut over = Over::default();
    let deep = |bytes: usize| {
        let header = |first: [u8; 2], name: &[u8], size: u32| {
            let mut header = vec![0u8; 112];
            header[..2].copy_from_slice(&first);
            header[2] = name.len() as u8;
            header[3..3 + name.len()].copy_from_slice(name);
            header[88..92].copy_from_slice(&size.to_be_bytes());
            header[96..100].copy_from_slice(&size.to_be_bytes());
            header
        };
        let mut body = Vec::new();
        for _ in 0..21 {
            body.extend(header([32, 32], &[0xF0; 63], 0));
        }
        let mut n = 0u32;
        while body.len() < bytes {
            body.extend(header([0, 0], format!("{n:x}.jpg").as_bytes(), 1));
            body.push(1);
            n += 1;
        }
        for _ in 0..21 {
            body.extend(header([33, 33], b"", 0));
        }
        let mut all = b"SIT!\0\x01".to_vec();
        all.extend((22 + body.len() as u32).to_be_bytes());
        all.extend(b"rLau\x01\0\0\0\0\0\0\0");
        all.extend(body);
        all
    };
    let shows = |_: &str| true;
    for kb in [500usize, 1024, 1700, 2048, 10 << 10] {
        let file = deep(kb << 10);
        let (_folder, path) = on_disk("a.sit", &file);
        let progress = blaze_source::OpenProgress::new();
        let card = measure(
            &mut over,
            &format!("the card of {kb} KB of deep folders"),
            file.len(),
            || {
                let kind = blaze_source::ArchiveKind::StuffIt;
                blaze_source::contents(&path, kind, &shows, &progress).map(|list| list.len())
            },
        );
        println!("       {:?}", card.map_err(|why| why.to_string()));
        let opened = measure(
            &mut over,
            &format!("opening {kb} KB of deep folders"),
            file.len(),
            || {
                blaze_source::SitSource::open(&path, shows, None, 4 << 30)
                    .map(|source| source.len())
            },
        );
        println!("       {:?}", opened.map_err(|why| why.to_string()));
    }
    over.none();
}

/// BinHex packs runs: three megabytes of letters hold 250 MB (the second review: 386 MB for its card).
#[test]
#[ignore]
fn attack_old_sit_03_binhex_that_holds_much() {
    let mut over = Over::default();
    const LETTERS: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
    let holds = |long: u32| {
        let mut bytes = vec![1, b'a', 0];
        bytes.extend(b"TEXTttxt");
        bytes.extend([0, 0]);
        bytes.extend(long.to_be_bytes());
        bytes.extend([0; 6]);
        bytes.push(7);
        bytes.extend([0x90, 0xFF].repeat(long as usize / 254 + 2));
        let mut text = b"(This file must be converted with BinHex 4.0)\n:".to_vec();
        for three in bytes.chunks(3) {
            let n =
                three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
            text.extend((0..4).map(|i| LETTERS[(n >> (18 - 6 * i) & 63) as usize]));
        }
        text.push(b':');
        text
    };
    let shows = |_: &str| true;
    for mb in [250u32, 65, 63, 16] {
        let file = holds(mb << 20);
        let (_folder, path) = on_disk("a.hqx", &file);
        let progress = blaze_source::OpenProgress::new();
        let card = measure(
            &mut over,
            &format!("the card of a BinHex file that holds {mb} MB"),
            file.len(),
            || {
                let kind = blaze_source::ArchiveKind::StuffIt;
                blaze_source::contents(&path, kind, &shows, &progress).map(|list| list.len())
            },
        );
        println!("       {:?}", card.map_err(|why| why.to_string()));
    }
    over.none();
}
