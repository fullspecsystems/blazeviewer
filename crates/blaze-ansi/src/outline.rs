//! A font of bitmaps as a TrueType font, made in memory, for text that should stay text: an `.nfo` in a text view looks as it did on a DOS screen,
//! and can be selected, searched and read aloud, because the system draws it like any other font.
//!
//! Each pixel is a square of 64 units, so at sizes where it's a whole number of the screen's pixels, every edge is sharp. The blocks and
//! lines reach the edges of their cells. With lines exactly as high as the font they join, as they did.

use crate::cp437;
use crate::font::Font;

/// Units for a pixel of the bitmap.
const PIXEL: i32 = 64;
/// The name that systems list fonts by. Nobody sees it.
pub const FAMILY: &str = "Blaze DOS";

/// The first 256 glyphs of `font`, each at the characters that code page 437 has for it.
pub fn truetype(font: &Font) -> Vec<u8> {
    let height = font.height() as i32;
    // The letters stand on the line with a quarter of the cell below it, as VGA's do.
    let below = height / 4;
    let (mut glyf, mut loca) = (Vec::new(), Vec::new());
    // How wide each one is, and where its ink begins. A system moves the ink there, so it has to be true.
    let mut hmtx = Vec::new();
    let (mut most_points, mut most_contours) = (0, 0);
    for code in 0..256u16 {
        loca.push(glyf.len() as u32);
        let boxes = boxes(font.glyph(code, false));
        let begins = boxes.iter().map(|b| b.0).min().unwrap_or(0);
        hmtx.extend(words(&[8 * PIXEL, begins * PIXEL]));
        if boxes.is_empty() {
            continue;
        }
        most_contours = most_contours.max(boxes.len());
        most_points = most_points.max(4 * boxes.len());
        glyph(&boxes, height - below, &mut glyf);
    }
    loca.push(glyf.len() as u32);
    let (up, down) = ((height - below) * PIXEL, below * PIXEL);
    let tables: [([u8; 4], Vec<u8>); 10] = [
        (*b"OS/2", os2(up, down)),
        (*b"cmap", cmap()),
        (*b"glyf", glyf),
        (*b"head", head(height, up, down)),
        (*b"hhea", hhea(up, down)),
        (*b"hmtx", hmtx),
        (
            *b"loca",
            loca.iter().flat_map(|at| at.to_be_bytes()).collect(),
        ),
        (*b"maxp", maxp(most_points, most_contours)),
        (*b"name", name()),
        (*b"post", post()),
    ];
    file(&tables)
}

/// Left, top, right and bottom, in pixels. Rows that are the same become one box.
type Box4 = (i32, i32, i32, i32);

fn boxes(rows: &[u8]) -> Vec<Box4> {
    let mut all: Vec<Box4> = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let (y, mut x) = (y as i32, 0);
        while x < 8 {
            if row & (0x80 >> x) == 0 {
                x += 1;
                continue;
            }
            let from = x;
            while x < 8 && row & (0x80 >> x) != 0 {
                x += 1;
            }
            match all.iter_mut().find(|b| (b.0, b.2, b.3) == (from, x, y)) {
                Some(above) => above.3 = y + 1,
                None => all.push((from, y, x, y + 1)),
            }
        }
    }
    all
}

/// One glyph, with a contour for each box. `line` is the row that the letters stand on.
fn glyph(boxes: &[Box4], line: i32, out: &mut Vec<u8>) {
    let across = |x: i32| x * PIXEL;
    let up = |y: i32| (line - y) * PIXEL;
    let most = |of: fn(&Box4) -> i32| boxes.iter().map(of).max().unwrap_or(0);
    let least = |of: fn(&Box4) -> i32| boxes.iter().map(of).min().unwrap_or(0);
    out.extend(be16(boxes.len() as i32));
    for side in [
        across(least(|b| b.0)),
        up(most(|b| b.3)),
        across(most(|b| b.2)),
        up(least(|b| b.1)),
    ] {
        out.extend(be16(side));
    }
    for n in 1..=boxes.len() {
        out.extend(be16(4 * n as i32 - 1));
    }
    out.extend(be16(0)); // no instructions
    out.extend(std::iter::repeat_n(0x01, 4 * boxes.len())); // every point is on the line, and has two bytes each way
                                                            // Around each box as a clock goes, which means that it's filled.
    let points: Vec<(i32, i32)> = boxes
        .iter()
        .flat_map(|&(l, t, r, b)| [(l, b), (l, t), (r, t), (r, b)])
        .map(|(x, y)| (across(x), up(y)))
        .collect();
    let steps = |of: fn(&(i32, i32)) -> i32| {
        let mut last = 0;
        points.iter().flat_map(move |p| {
            let step = of(p) - last;
            last = of(p);
            be16(step)
        })
    };
    let (x, y): (Vec<u8>, Vec<u8>) = (steps(|p| p.0).collect(), steps(|p| p.1).collect());
    out.extend(x);
    out.extend(y);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn be16(n: i32) -> [u8; 2] {
    (n as i16).to_be_bytes()
}

fn words(all: &[i32]) -> Vec<u8> {
    all.iter().flat_map(|n| be16(*n)).collect()
}

/// Which character has which glyph, as ranges of characters that follow each other (format 4).
fn cmap() -> Vec<u8> {
    let has = |c: u32| char::from_u32(c).and_then(cp437::from_char);
    // 0 is no character, and the last one has to be there as the end of the list.
    let all = (1..0xFFFF).filter_map(|c| has(c).map(|code| (c, u32::from(code))));
    let mut ranges: Vec<(u32, u32, u32)> = Vec::new();
    for (c, code) in all {
        match ranges.last_mut() {
            Some((from, to, first)) if *to + 1 == c && *first + (c - *from) == code => *to = c,
            _ => ranges.push((c, c, code)),
        }
    }
    let mut ends: Vec<i32> = ranges.iter().map(|r| r.1 as i32).collect();
    let mut starts: Vec<i32> = ranges.iter().map(|r| r.0 as i32).collect();
    let mut deltas: Vec<i32> = ranges.iter().map(|r| r.2 as i32 - r.0 as i32).collect();
    ends.push(0xFFFF);
    starts.push(0xFFFF);
    deltas.push(1);
    let n = ends.len() as i32;
    let power = 1 << n.ilog2();
    let head = [
        4,
        16 + 8 * n,
        0,
        2 * n,
        2 * power,
        power.ilog2() as i32,
        2 * (n - power),
    ];
    let table = [
        words(&head),
        words(&ends),
        words(&[0]),
        words(&starts),
        words(&deltas),
        words(&vec![0; n as usize]),
    ];
    // For Windows, and for everybody else.
    let mut out = words(&[0, 2]);
    for (platform, encoding) in [(0, 3), (3, 1)] {
        out.extend(words(&[platform, encoding]));
        out.extend(20u32.to_be_bytes());
    }
    out.extend(table.concat());
    out
}

fn head(height: i32, up: i32, down: i32) -> Vec<u8> {
    let mut out = Vec::new();
    for n in [0x0001_0000u32, 0x0001_0000, 0, 0x5F0F_3CF5] {
        out.extend(n.to_be_bytes());
    }
    out.extend(words(&[0b1011, height * PIXEL]));
    out.extend([0; 16]); // made and changed: never, so that it's the same file each time
    out.extend(words(&[0, -down, 8 * PIXEL, up, 0, 8, 2, 1, 0]));
    out
}

fn hhea(up: i32, down: i32) -> Vec<u8> {
    let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
    out.extend(words(&[
        up,
        -down,
        0,
        8 * PIXEL,
        0,
        0,
        8 * PIXEL,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        256,
    ]));
    out
}

fn maxp(points: usize, contours: usize) -> Vec<u8> {
    let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
    out.extend(words(&[
        256,
        points as i32,
        contours as i32,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ]));
    out
}

fn os2(up: i32, down: i32) -> Vec<u8> {
    let mut out = words(&[4, 8 * PIXEL, 400, 5, 0]);
    out.extend(words(&[
        8 * PIXEL,
        8 * PIXEL,
        0,
        down / 2,
        8 * PIXEL,
        8 * PIXEL,
        0,
        up / 2,
        PIXEL,
        up / 3,
        0,
    ]));
    out.extend([2, 0, 5, 9, 0, 0, 0, 0, 0, 0]); // every letter is equally wide
    out.extend([0; 16]);
    out.extend(*b"BLZE");
    out.extend(words(&[0x40, 1, 0xFFFF, up, -down, 0, up, down]));
    out.extend([0; 8]);
    out.extend(words(&[up / 2, up * 3 / 4, 0, 32, 1]));
    out
}

fn name() -> Vec<u8> {
    let full = FAMILY.replace(' ', "");
    let names = [
        (1, FAMILY),
        (2, "Regular"),
        (3, FAMILY),
        (4, FAMILY),
        (5, "Version 1.0"),
        (6, full.as_str()),
    ];
    let (mut list, mut text) = (Vec::new(), Vec::new());
    for (id, name) in names {
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        list.extend(words(&[
            3,
            1,
            0x409,
            id,
            utf16.len() as i32,
            text.len() as i32,
        ]));
        text.extend(utf16);
    }
    let count = names.len() as i32;
    [words(&[0, count, 6 + 12 * count]), list, text].concat()
}

fn post() -> Vec<u8> {
    let mut out = 0x0003_0000u32.to_be_bytes().to_vec();
    out.extend([0; 4]);
    out.extend(words(&[-PIXEL, PIXEL]));
    out.extend(1u32.to_be_bytes()); // every letter is equally wide
    out.extend([0; 16]);
    out
}

fn sum(bytes: &[u8]) -> u32 {
    let word = |w: &[u8]| u32::from_be_bytes([0, 1, 2, 3].map(|i| w.get(i).copied().unwrap_or(0)));
    bytes.chunks(4).fold(0, |all, w| all.wrapping_add(word(w)))
}

fn file(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let n = tables.len() as i32;
    let power = 1 << n.ilog2();
    let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
    out.extend(words(&[
        n,
        16 * power,
        power.ilog2() as i32,
        16 * (n - power),
    ]));
    let mut at = 12 + 16 * tables.len();
    let mut head = 0;
    for (tag, table) in tables {
        out.extend(tag);
        for n in [sum(table), at as u32, table.len() as u32] {
            out.extend(n.to_be_bytes());
        }
        if tag == b"head" {
            head = at;
        }
        at += table.len().next_multiple_of(4);
    }
    for (_, table) in tables {
        out.extend(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let whole = 0xB1B0_AFBAu32.wrapping_sub(sum(&out));
    out[head + 8..head + 12].copy_from_slice(&whole.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draw a glyph's outline back into pixels: the same ones, and nothing else.
    struct Ink(Vec<(f32, f32)>, Vec<[f32; 4]>);

    impl ttf_parser::OutlineBuilder for Ink {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0 = vec![(x, y)];
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push((x, y));
        }
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
            panic!("a curve");
        }
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
            panic!("a curve");
        }
        fn close(&mut self) {
            let side = |of: fn(&(f32, f32)) -> f32, pick: fn(f32, f32) -> f32| {
                self.0.iter().map(of).reduce(pick).unwrap()
            };
            let sides = [
                side(|p| p.0, f32::min),
                side(|p| p.1, f32::min),
                side(|p| p.0, f32::max),
                side(|p| p.1, f32::max),
            ];
            self.1.push(sides);
        }
    }

    #[test]
    fn every_glyph_has_the_pixels_of_its_bitmap() {
        for font in [Font::vga16(), Font::vga14(), Font::vga8()] {
            let made = truetype(&font);
            let face = ttf_parser::Face::parse(&made, 0).expect("a font");
            let (height, line) = (
                font.height() as i32,
                (font.height() - font.height() / 4) as i32,
            );
            assert!(face.is_monospaced());
            assert_eq!(i32::from(face.units_per_em()), height * PIXEL);
            assert_eq!(i32::from(face.height()), height * PIXEL, "lines join");
            for code in 0..256u16 {
                let mut ink = Ink(Vec::new(), Vec::new());
                let glyph = ttf_parser::GlyphId(code);
                let _ = face.outline_glyph(glyph, &mut ink);
                // Core Text and DirectWrite go by the margin, and letters moved to the left when it was 0 for all of them.
                let begins = face.glyph_bounding_box(glyph).map_or(0, |b| b.x_min);
                assert_eq!(
                    face.glyph_hor_side_bearing(glyph),
                    Some(begins),
                    "{code:#x}"
                );
                assert_eq!(face.glyph_hor_advance(glyph), Some(512));
                for (y, row) in font.glyph(code, false).iter().enumerate() {
                    for x in 0..8 {
                        let set = row & (0x80 >> x) != 0;
                        let middle = [
                            (x as f32 + 0.5) * 64.0,
                            (line as f32 - y as f32 - 0.5) * 64.0,
                        ];
                        let inked = ink.1.iter().filter(|b| {
                            b[0] < middle[0]
                                && middle[0] < b[2]
                                && b[1] < middle[1]
                                && middle[1] < b[3]
                        });
                        assert_eq!(inked.count(), usize::from(set), "{code:#x} {x} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_character_of_the_code_page_is_found() {
        let font = Font::vga16();
        let made = truetype(&font);
        let face = ttf_parser::Face::parse(&made, 0).unwrap();
        for code in 1..=255u8 {
            let c = cp437::to_char(code);
            assert_eq!(
                face.glyph_index(c).map(|g| g.0),
                cp437::from_char(c).map(u16::from),
                "{c:?}"
            );
        }
        assert_eq!(face.glyph_index('█').map(|g| g.0), Some(0xDB));
        assert_eq!(face.glyph_index('日'), None, "the system has those");
        let name = face
            .names()
            .into_iter()
            .find(|n| n.name_id == 1)
            .and_then(|n| n.to_string());
        assert_eq!(name.as_deref(), Some(FAMILY));
    }

    #[test]
    fn its_the_same_file_each_time_and_its_sums_are_right() {
        let made = truetype(&Font::vga16());
        assert_eq!(made, truetype(&Font::vga16()));
        assert_eq!(sum(&made), 0xB1B0_AFBA);
        assert!(made.len() < 64 << 10, "{}", made.len());
    }
}
