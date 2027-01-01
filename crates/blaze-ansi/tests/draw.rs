//! How a grid is drawn, a rule at a time, on files made up here: a few cells in a font of four
//! rows whose glyphs are easy to check by eye.

use blaze_ansi::{open, xbin_header, Art, Error, Format, Limits, Look, MAX_PIXELS, MAX_SIDE};

const FULL: u8 = 0xDB;
const TOP_HALF: u8 = 0x02;
const CHECKER: u8 = 0x03;
/// A line that reaches the cell's right edge in its middle two rows.
const LINE: u8 = 0xC4;
/// A shade whose right edge is set in rows 0 and 2.
const SHADE: u8 = 0xB1;

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];
/// Half black and half white in linear light.
const HALF: [u8; 3] = [188, 188, 188];

/// The test font: four rows a glyph.
fn font() -> Vec<u8> {
    let mut table = vec![0u8; 256 * 4];
    let mut set = |code: u8, rows: [u8; 4]| table[code as usize * 4..][..4].copy_from_slice(&rows);
    set(FULL, [0xFF; 4]);
    set(TOP_HALF, [0xFF, 0xFF, 0, 0]);
    set(CHECKER, [0xAA, 0x55, 0xAA, 0x55]);
    set(LINE, [0, 0xFF, 0xFF, 0]);
    set(SHADE, [0x55, 0xAA, 0x55, 0xAA]);
    table
}

/// An XBIN of `width` columns in the test font: `cells` are character and attribute pairs.
fn art(width: u16, cells: &[(u8, u8)]) -> Art {
    let height = cells.len().div_ceil(width as usize) as u16;
    let mut file = xbin_header(width, height, 4, 2);
    file.extend(font());
    file.extend(
        cells
            .iter()
            .flat_map(|&(character, attribute)| [character, attribute]),
    );
    open(Format::Xbin, &file, &Limits::default()).unwrap()
}

const SQUARE: Look = Look {
    nine: false,
    dos_aspect: false,
    ice: false,
    blink_off: false,
};

struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Picture {
    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y * self.width + x) as usize * 4;
        assert_eq!(self.rgba[i + 3], 255, "every pixel is opaque");
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }
}

fn whole(art: &Art, look: Look, size: (u32, u32)) -> Picture {
    part(art, look, [0.0, 0.0, 1.0, 1.0], size)
}

fn part(art: &Art, look: Look, part: [f64; 4], size: (u32, u32)) -> Picture {
    let rgba = art.draw(look, part, size).unwrap();
    assert_eq!(rgba.len(), (size.0 * size.1 * 4) as usize);
    Picture {
        width: size.0,
        height: size.1,
        rgba,
    }
}

/// White on black.
const PLAIN: u8 = 0x0F;

#[test]
fn a_cell_is_eight_pixels_wide_and_as_tall_as_the_font() {
    let art = art(
        2,
        &[
            (TOP_HALF, PLAIN),
            (FULL, PLAIN),
            (CHECKER, PLAIN),
            (0, PLAIN),
        ],
    );
    assert_eq!(art.native_size(SQUARE), (16, 8));
    let p = whole(&art, SQUARE, (16, 8));
    // The top half: white above, black below.
    assert_eq!(
        (p.at(0, 0), p.at(7, 1), p.at(0, 2), p.at(7, 3)),
        (WHITE, WHITE, BLACK, BLACK)
    );
    // The full block beside it.
    assert_eq!((p.at(8, 0), p.at(15, 3)), (WHITE, WHITE));
    // The checker in the second row of cells: its leftmost pixel is the highest bit.
    assert_eq!(
        (p.at(0, 4), p.at(1, 4), p.at(0, 5), p.at(1, 5)),
        (WHITE, BLACK, BLACK, WHITE)
    );
    assert_eq!(p.at(12, 6), BLACK);
}

/// With 9 pixels, the ninth column repeats the eighth for lines and solid blocks (0xC0 to
/// 0xDF), and is background for everything else. So a shade keeps a thin gap.
#[test]
fn the_ninth_column_joins_lines_and_blocks_and_leaves_shades_apart() {
    let art = art(3, &[(LINE, PLAIN), (SHADE, PLAIN), (FULL, PLAIN)]);
    let nine = Look {
        nine: true,
        ..SQUARE
    };
    assert_eq!(art.native_size(nine), (27, 4));
    let p = whole(&art, nine, (27, 4));
    // The line's middle rows reach into the ninth column, its empty rows don't.
    assert_eq!((p.at(7, 1), p.at(8, 1), p.at(8, 2)), (WHITE, WHITE, WHITE));
    assert_eq!((p.at(8, 0), p.at(8, 3)), (BLACK, BLACK));
    // The shade's eighth column is set in rows 0 and 2, and its ninth stays empty.
    assert_eq!((p.at(16, 0), p.at(16, 2)), (WHITE, WHITE));
    assert!((0..4).all(|y| p.at(17, y) == BLACK));
    // The solid block fills all nine.
    assert!((0..4).all(|y| p.at(26, y) == WHITE));
    // With 8 pixels there's no ninth column at all.
    assert_eq!(art.native_size(SQUARE), (24, 4));
}

/// Enlarged by a whole number, every pixel is exactly one of the font's.
#[test]
fn a_whole_multiple_stays_sharp() {
    let art = art(
        2,
        &[
            (CHECKER, 0x1E),
            (SHADE, 0x4A),
            (TOP_HALF, 0x2F),
            (LINE, 0x5B),
        ],
    );
    for look in [
        SQUARE,
        Look {
            nine: true,
            ..SQUARE
        },
    ] {
        let (w, h) = art.native_size(look);
        let one = whole(&art, look, (w, h));
        for times in [2, 3, 5] {
            let big = whole(&art, look, (w * times, h * times));
            for y in 0..big.height {
                for x in 0..big.width {
                    assert_eq!(
                        big.at(x, y),
                        one.at(x / times, y / times),
                        "x{times} at {x},{y}"
                    );
                }
            }
        }
    }
}

/// A part is what a crop of the whole would be, so parts can be laid side by side as tiles.
#[test]
fn a_part_is_a_crop_of_the_whole() {
    let cells: Vec<(u8, u8)> = (0..16u8)
        .map(|i| {
            (
                [CHECKER, SHADE, TOP_HALF, LINE][i as usize % 4],
                0x10 + i * 13,
            )
        })
        .collect();
    let art = art(4, &cells);
    let (w, h) = art.native_size(SQUARE);
    // At the font's own size, twice it, and a size that's no multiple at all.
    for (sw, sh) in [(w, h), (w * 2, h * 2), (w * 3 / 2, h * 5 / 4)] {
        let all = whole(&art, SQUARE, (sw, sh));
        let tile = part(&art, SQUARE, [0.25, 0.5, 0.75, 1.0], (sw / 2, sh / 2));
        for y in 0..tile.height {
            for x in 0..tile.width {
                assert_eq!(
                    tile.at(x, y),
                    all.at(x + sw / 4, y + sh / 2),
                    "{sw}x{sh} at {x},{y}"
                );
            }
        }
    }
}

/// A DOS screen's pixels are taller than wide: 20% with 8-pixel cells. A row that lies within
/// one of the font's rows has its colour, and one that straddles two has their mix.
#[test]
fn a_dos_screen_is_taller_and_smooth_between_rows() {
    let art = art(1, &[(TOP_HALF, PLAIN)]);
    let dos = Look {
        dos_aspect: true,
        ..SQUARE
    };
    assert_eq!(art.size(dos), (8, 5));
    let p = whole(&art, dos, (8, 5));
    let column: Vec<[u8; 3]> = (0..5).map(|y| p.at(3, y)).collect();
    // Four rows over five: the third straddles the white half and the black one evenly.
    assert_eq!(column, [WHITE, WHITE, HALF, BLACK, BLACK]);
    // With 9-pixel cells it's 35%: 720 by 400 becomes 720 by 540.
    let nine = Look { nine: true, ..dos };
    assert_eq!(nine.stretch(), (27, 20));
    assert_eq!(art.size(nine), (9, 5));
    assert_eq!(SQUARE.stretch(), (1, 1));
}

/// Enlarging a stretched picture by a whole number of the *font's* rows is sharp again: 35% of
/// extra height times 20 is 27 whole rows for each of the font's.
#[test]
fn the_stretch_is_sharp_where_it_comes_out_whole() {
    let art = art(1, &[(TOP_HALF, PLAIN)]);
    let dos = Look {
        nine: true,
        dos_aspect: true,
        ..SQUARE
    };
    let p = whole(&art, dos, (9 * 20, 4 * 27));
    for y in 0..p.height {
        assert_eq!(p.at(0, y), if y < 54 { WHITE } else { BLACK }, "row {y}");
    }
}

/// Smaller is the mean of what a pixel covers, in linear light: a checker of black and white
/// becomes the grey that's half as bright, which is 188 and not 128.
#[test]
fn smaller_is_the_mean_in_linear_light() {
    let art = art(1, &[(CHECKER, PLAIN)]);
    for size in [(1, 1), (4, 2), (2, 1)] {
        let p = whole(&art, SQUARE, size);
        for y in 0..size.1 {
            for x in 0..size.0 {
                assert_eq!(p.at(x, y), HALF, "{size:?} at {x},{y}");
            }
        }
    }
    // A quarter of white: three rows of black to one of white, squeezed into one.
    let quarter = self::art(1, &[(TOP_HALF, PLAIN), (0, PLAIN)]);
    let p = whole(&quarter, SQUARE, (1, 1));
    assert_eq!(p.at(0, 0), [137, 137, 137]);
}

/// A flat colour stays that colour at any size: no speckle from the arithmetic.
#[test]
fn a_flat_colour_stays_flat_at_any_size() {
    let art = art(3, &[(FULL, 0x06); 9]);
    let brown = [0xAA, 0x55, 0x00];
    for size in [(7, 5), (24, 12), (100, 37), (1, 1), (333, 211)] {
        let p = whole(
            &art,
            Look {
                dos_aspect: true,
                ..SQUARE
            },
            size,
        );
        assert!(
            p.rgba.chunks_exact(4).all(|px| px[..3] == brown),
            "{size:?}"
        );
    }
}

/// The blink bit: a bright background with iCE colours, and text that comes and goes without.
#[test]
fn ice_colours_brighten_the_background_and_blinking_hides_the_text() {
    // White on blue, with the blink bit.
    let art = art(1, &[(TOP_HALF, 0x9F)]);
    let (blue, bright_blue) = ([0, 0, 0xAA], [0x55, 0x55, 0xFF]);
    let colours = |look: Look| {
        let p = whole(&art, look, (8, 4));
        (p.at(0, 0), p.at(0, 3))
    };
    assert_eq!(colours(SQUARE), (WHITE, blue));
    assert_eq!(
        colours(Look {
            ice: true,
            ..SQUARE
        }),
        (WHITE, bright_blue)
    );
    // The dark half of blinking: the text is gone.
    assert_eq!(
        colours(Look {
            blink_off: true,
            ..SQUARE
        }),
        (blue, blue)
    );
    // Nothing blinks with iCE colours.
    let ice_off = Look {
        ice: true,
        blink_off: true,
        ..SQUARE
    };
    assert_eq!(colours(ice_off), (WHITE, bright_blue));
    // And a cell without the bit never changes.
    let steady = art_steady();
    let p = whole(
        &steady,
        Look {
            blink_off: true,
            ice: true,
            ..SQUARE
        },
        (8, 4),
    );
    assert_eq!((p.at(0, 0), p.at(0, 3)), (WHITE, blue));
}

fn art_steady() -> Art {
    art(1, &[(TOP_HALF, 0x1F)])
}

#[test]
fn a_files_own_palette_is_used() {
    let mut file = xbin_header(1, 1, 4, 1 | 2);
    let mut palette = [0u8; 48];
    palette[3..6].copy_from_slice(&[63, 21, 0]);
    palette[6..9].copy_from_slice(&[0, 0, 42]);
    file.extend(palette);
    file.extend(font());
    file.extend([TOP_HALF, 0x21]);
    let art = open(Format::Xbin, &file, &Limits::default()).unwrap();
    let p = whole(&art, art.look(), (8, 4));
    assert_eq!((p.at(0, 0), p.at(0, 3)), ([255, 0x55, 0], [0, 0, 0xAA]));
}

/// With two fonts, a code over 255 is drawn from the second.
#[test]
fn the_second_font_is_drawn_for_bright_cells() {
    let mut file = xbin_header(2, 1, 4, 2 | 16);
    file.extend(font());
    // The second font: code 2 is the bottom half there.
    let mut second = vec![0u8; 256 * 4];
    second[TOP_HALF as usize * 4..][..4].copy_from_slice(&[0, 0, 0xFF, 0xFF]);
    file.extend(second);
    file.extend([TOP_HALF, 0x07, TOP_HALF, 0x0F]);
    let art = open(Format::Xbin, &file, &Limits::default()).unwrap();
    let p = whole(&art, SQUARE, (16, 4));
    let grey = [0xAA, 0xAA, 0xAA];
    assert_eq!((p.at(0, 0), p.at(0, 3)), (grey, BLACK));
    assert_eq!((p.at(8, 0), p.at(8, 3)), (BLACK, WHITE));
}

/// An ANSI file's colours of its own, in the bundled font: a solid block shows the text colour
/// and a blank the background.
#[test]
fn any_colour_is_drawn_as_given() {
    let file = b"\x1b[1;10;20;30t\x1b[0;200;100;50t\xdb \x1b[0m\x1b[34m\xdb";
    let art = open(Format::Ansi, file, &Limits::default()).unwrap();
    let p = whole(&art, SQUARE, art.native_size(SQUARE));
    assert_eq!(p.at(0, 0), [10, 20, 30]);
    assert_eq!(p.at(8, 0), [200, 100, 50]);
    assert_eq!(p.at(16, 0), [0, 0, 0xAA]);
    // The rest of the 80 columns is black.
    assert_eq!(p.at(639, 15), BLACK);
}

#[test]
fn parts_and_sizes_that_cannot_be_drawn_are_refused() {
    let art = art(1, &[(FULL, PLAIN)]);
    let all = [0.0, 0.0, 1.0, 1.0];
    for (part, size) in [
        ([0.5, 0.0, 0.5, 1.0], (8, 4)),
        ([0.0, 0.8, 1.0, 0.2], (8, 4)),
        ([0.0, 0.0, 1.5, 1.0], (8, 4)),
        ([-0.1, 0.0, 1.0, 1.0], (8, 4)),
        ([f64::NAN, 0.0, 1.0, 1.0], (8, 4)),
        (all, (0, 4)),
        (all, (8, 0)),
        (all, (100_000, 100_000)),
        (all, (u32::MAX, u32::MAX)),
    ] {
        assert_eq!(
            art.draw(SQUARE, part, size),
            Err(Error::BadRegion),
            "{part:?} {size:?}"
        );
    }
    // Just over the most there may be.
    let over = ((MAX_PIXELS / 1000) as u32 + 1, 1000);
    assert_eq!(art.draw(SQUARE, all, over), Err(Error::BadRegion));
    // Few pixels, but one side far longer than any screen.
    assert_eq!(
        art.draw(SQUARE, all, (MAX_SIDE + 1, 1)),
        Err(Error::BadRegion)
    );
    assert_eq!(
        art.draw(SQUARE, all, (1, MAX_SIDE + 1)),
        Err(Error::BadRegion)
    );
    assert!(art.draw(SQUARE, all, (MAX_SIDE, 1)).is_ok());
    // A sliver of a part is fine.
    assert!(art.draw(SQUARE, [0.0, 0.0, 1e-9, 1e-9], (3, 3)).is_ok());
}

/// The widest piece known is 2,500 columns: 20,000 by 4,848 pixels, 370 MB in full. It's never
/// drawn in full. The whole is made at a size for a screen, and a part at the font's own size.
#[test]
fn a_huge_piece_is_drawn_to_fit_or_by_the_part() {
    let (columns, rows) = (2500u16, 303u16);
    // Packed: runs of 64 of the same cell, a shade in changing colours.
    let mut file = xbin_header(columns, rows, 16, 4);
    let cells = columns as usize * rows as usize;
    for run in 0..cells.div_ceil(64) {
        file.extend([0xFF, 0xB1, 0x10 + (run % 200) as u8]);
    }
    let art = open(Format::Xbin, &file, &Limits::default()).unwrap();
    assert!(!art.cut_short);
    assert_eq!(art.native_size(SQUARE), (20_000, 4_848));
    // In full it's refused, not attempted.
    let full = art.draw(SQUARE, [0.0, 0.0, 1.0, 1.0], (20_000, 4_848));
    assert_eq!(full, Err(Error::BadRegion));
    let fit = art.size_within(SQUARE, (2560, 1440));
    assert_eq!(fit, (2560, 621));
    let small = whole(&art, SQUARE, fit);
    assert_eq!(small.rgba.len(), 2560 * 621 * 4);
    // A tile of 1,000 by 480 of the font's own pixels from the middle is exact: it's the same
    // as that part of a tile twice as wide.
    let tile = part(
        &art,
        SQUARE,
        [0.5, 0.5, 0.55, 0.5 + 480.0 / 4848.0],
        (1000, 480),
    );
    let wider = part(
        &art,
        SQUARE,
        [0.5, 0.5, 0.6, 0.5 + 480.0 / 4848.0],
        (2000, 480),
    );
    for y in (0..480).step_by(7) {
        for x in 0..1000 {
            assert_eq!(tile.at(x, y), wider.at(x, y), "{x},{y}");
        }
    }
}
