//! Small files that claim to be enormous. Each must be an error, quickly: setting aside the
//! memory they ask for ends the process, which would end this test run too.

use crate::{decode_animation, decode_named_bytes, FitBox};

const WIDE: u32 = 0x7FFF_FFFF;
const TALL: u32 = 0x0010_0000;

fn refused(name: &str, bytes: &[u8]) {
    let fit = FitBox {
        max_width: 1920,
        max_height: 1080,
    };
    for fit in [Some(fit), None] {
        for preview in [false, true] {
            let result = decode_named_bytes(name, bytes, fit, preview);
            assert!(result.is_err(), "{name} was drawn");
        }
    }
    let _ = crate::export::decode_named_bytes_for_export(name, bytes);
    let _ = crate::exif_thumbnail(bytes);
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [kind.as_slice(), data].concat();
    let mut crc = flate2::Crc::new();
    crc.update(&body);
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend(body);
    chunk.extend(crc.sum().to_be_bytes());
    chunk
}

fn png(depth: u8) -> Vec<u8> {
    let mut header = WIDE.to_be_bytes().to_vec();
    header.extend(TALL.to_be_bytes());
    header.extend([depth, 6, 0, 0, 0]);
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    file.extend(png_chunk(b"IHDR", &header));
    file.extend(png_chunk(b"IDAT", &[0x78, 0x9C, 3, 0, 0, 0, 0, 1]));
    file.extend(png_chunk(b"IEND", &[]));
    file
}

#[test]
fn a_png() {
    assert!(png(8).len() < 80);
    refused("a.png", &png(8));
    refused("a.png", &png(16));
    let gif = b"GIF89a\xFF\xFF\xFF\xFF\0\0\0,\0\0\0\0\xFF\xFF\xFF\xFF\0\x02\0;";
    for motion in [png(8).as_slice(), gif] {
        assert!(decode_animation(motion, None).is_err());
    }
}

#[test]
fn a_jpeg() {
    let mut file = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    file.extend([1; 64]);
    file.extend([0xFF, 0xC0, 0, 17, 8, 0xFF, 0xFF, 0xFF, 0xFF, 3]);
    file.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    file.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0, 0xFF, 0xD9]);
    refused("a.jpg", &file);
}

/// A real panorama is wider than some decoders like. It opens, and isn't called damaged.
#[test]
fn a_wide_jpeg_is_not_refused() {
    let wide = blaze_encode::encode_jpeg_rgba8(&vec![90; 20_000 * 8 * 4], 20_000, 8, 90).unwrap();
    let img = decode_named_bytes("a.jpg", &wide, None, false).unwrap();
    assert_eq!((img.width, img.height), (20_000, 8));
    assert_eq!(img.recovered, None);
}

#[test]
fn a_psd() {
    for (w, h) in [(WIDE, TALL), (30_000, 30_000), (u32::MAX, 1)] {
        for compression in [0u8, 1] {
            let mut file = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
            file.extend(h.to_be_bytes());
            file.extend(w.to_be_bytes());
            file.extend([0, 8, 0, 3]);
            file.extend([0; 12]);
            file.extend([0, compression]);
            file.extend([0; 64]);
            refused("a.psd", &file);
        }
    }
}

#[test]
fn a_tiff() {
    let mut file = b"II*\0\x08\0\0\0".to_vec();
    let entry = |tag: u16, kind: u16, value: u32| {
        [
            &tag.to_le_bytes()[..],
            &kind.to_le_bytes(),
            &1u32.to_le_bytes(),
            &value.to_le_bytes(),
        ]
        .concat()
    };
    let entries = [
        entry(256, 4, WIDE),
        entry(257, 4, TALL),
        entry(258, 3, 8),
        entry(259, 3, 1),
        entry(262, 3, 1),
        entry(273, 4, 8),
        entry(277, 3, 1),
        entry(278, 4, TALL),
        entry(279, 4, 8),
    ];
    file.extend((entries.len() as u16).to_le_bytes());
    file.extend(entries.concat());
    file.extend([0; 4]);
    refused("a.tif", &file);
}

/// The bare JPEG XL header: a size, and nothing else out of the ordinary.
#[test]
fn a_jpeg_xl() {
    let (mut bits, mut n) = (0u128, 0);
    let mut put = |value: u64, count: u32| {
        bits |= u128::from(value) << n;
        n += count;
    };
    put(0, 1);
    for side in [TALL, 0x3FFF_FFFF] {
        put(3, 2);
        put(u64::from(side - 1), 30);
        if side == TALL {
            put(0, 3);
        }
    }
    put(1, 1);
    let mut file = vec![0xFF, 0x0A];
    file.extend(bits.to_le_bytes());
    file.extend([0; 64]);
    refused("a.jxl", &file);
}

/// An SVG has no pixels of its own, so a vast one is drawn, at a size that makes sense.
#[test]
fn an_svg_is_drawn_smaller() {
    let svg = |w: &str, h: &str| {
        format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'><rect width='9' height='9'/></svg>")
    };
    let fit = FitBox {
        max_width: 1920,
        max_height: 1080,
    };
    for (w, h) in [("1e9", "1e9"), ("1e9", "1"), ("50000", "50000")] {
        let file = svg(w, h);
        let shown = decode_named_bytes("a.svg", file.as_bytes(), Some(fit), false).unwrap();
        assert!(shown.width <= 1920 && shown.height <= 1080, "{w} x {h}");
    }
    let whole = decode_named_bytes("a.svg", svg("50000", "50000").as_bytes(), None, false).unwrap();
    assert_eq!((whole.width, whole.height), (10_000, 10_000));
    let small = decode_named_bytes("a.svg", svg("40", "30").as_bytes(), None, false).unwrap();
    assert_eq!((small.width, small.height), (40, 30));
}

/// A picture inside an SVG is drawn. One it names by path is not even opened.
/// An SVG of 100 by 50 with one picture inside it, or the same one many times.
fn svg_with(mime: &str, picture: &[u8], times: usize) -> Vec<u8> {
    let data: String = picture.iter().map(|b| format!("%{b:02X}")).collect();
    let image =
        format!("<image x='10' y='10' width='30' height='30' xlink:href='data:{mime},{data}'/>");
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='100' height='50'>\
         <rect width='100' height='50' fill='#fff'/><rect x='60' y='10' width='30' height='30' fill='#00f'/>{}</svg>",
        image.repeat(times)
    )
    .into_bytes()
}

/// How many pixels are red, and how many are blue.
fn red_and_blue(svg: &[u8]) -> (usize, usize) {
    let img = decode_named_bytes("a.svg", svg, None, false).unwrap();
    let count = |want: [u8; 3]| {
        let near = |p: &&[u8]| p[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) < 40);
        img.pixels.chunks(4).filter(near).count()
    };
    (count([255, 0, 0]), count([0, 0, 255]))
}

#[test]
fn an_svg_shows_the_pictures_inside_it() {
    use image::ImageFormat as F;
    let red = image::RgbImage::from_pixel(16, 16, image::Rgb([255, 0, 0]));
    for (mime, format) in [
        ("image/png", F::Png),
        ("image/jpeg", F::Jpeg),
        ("image/gif", F::Gif),
        ("image/webp", F::WebP),
        // What the picture is counts, not what the file calls it.
        ("text/plain", F::Png),
    ] {
        let mut file = std::io::Cursor::new(Vec::new());
        red.write_to(&mut file, format).unwrap();
        let (red, blue) = red_and_blue(&svg_with(mime, &file.into_inner(), 1));
        assert_eq!(blue, 900, "{mime}");
        assert!((800..=900).contains(&red), "{mime}: {red} red pixels");
    }
}

/// The picture inside that asks for too much is left out. The rest of the drawing shows.
#[test]
fn an_svg_leaves_out_an_enormous_picture() {
    let gif = b"GIF89a\xFF\xFF\xFF\xFF\0\0\0,\0\0\0\0\xFF\xFF\xFF\xFF\0\x02\0;";
    for (mime, picture) in [
        ("image/png", png(8)),
        ("image/png", png(16)),
        ("image/gif", gif.to_vec()),
    ] {
        assert_eq!(
            red_and_blue(&svg_with(mime, &picture, 1)),
            (0, 900),
            "{mime}"
        );
    }
}

/// Each is decoded for itself, so many copies of one are as slow as many pictures.
#[test]
fn an_svg_has_one_budget_for_all_its_pictures() {
    let mut file = std::io::Cursor::new(Vec::new());
    image::GrayImage::new(5_000, 5_000)
        .write_to(&mut file, image::ImageFormat::Png)
        .unwrap();
    let svg = svg_with("image/png", &file.into_inner(), 50);
    let tree = crate::svg::parse(&svg).unwrap();
    fn pictures(group: &resvg::usvg::Group) -> usize {
        let of = |n: &resvg::usvg::Node| match n {
            resvg::usvg::Node::Group(g) => pictures(g),
            resvg::usvg::Node::Image(_) => 1,
            _ => 0,
        };
        group.children().iter().map(of).sum()
    }
    assert_eq!(pictures(tree.root()), 4);
}

/// One drawing inside another may be compressed as well. What it unpacks to counts.
#[test]
fn an_svg_unpacks_the_ones_inside_it_within_a_limit() {
    use std::io::Write;
    let packed = |padding: usize| {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4' fill='#f00'/>").unwrap();
        gz.write_all(&vec![b' '; padding]).unwrap();
        gz.write_all(b"</svg>").unwrap();
        gz.finish().unwrap()
    };
    let shown = |padding, times| red_and_blue(&svg_with("image/svg+xml", &packed(padding), times));
    assert_eq!(shown(0, 1), (900, 900));
    assert_eq!(shown(70 << 20, 1), (0, 900));
    // Three of 30 MB are too much together, so the last one is left out.
    let tree = crate::svg::parse(&svg_with("image/svg+xml", &packed(30 << 20), 3)).unwrap();
    assert_eq!(tree.root().children().len(), 2 + 2);
}

/// Each level is read by a call inside the one around it, and running out of stack ends the app.
#[test]
fn an_svg_goes_only_so_deep() {
    let mut svg = svg_with("text/plain", b"", 0);
    for _ in 0..6 {
        let hex: String = svg.iter().map(|b| format!("{b:02x}")).collect();
        svg = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='100' height='50'><image width='100' height='50' xlink:href='data:image/svg+xml,{}'/></svg>",
            hex.as_bytes().chunks(2).map(|b| format!("%{}", std::str::from_utf8(b).unwrap())).collect::<String>()).into_bytes();
    }
    fn depth(tree: &resvg::usvg::Group) -> usize {
        let of = |n: &resvg::usvg::Node| match n {
            resvg::usvg::Node::Group(g) => depth(g),
            resvg::usvg::Node::Image(i) => match i.kind() {
                resvg::usvg::ImageKind::SVG(t) => 1 + depth(t.root()),
                _ => 1,
            },
            _ => 0,
        };
        tree.children().iter().map(of).max().unwrap_or(0)
    }
    assert_eq!(depth(crate::svg::parse(&svg).unwrap().root()), 4);
}

#[test]
fn an_svg_cannot_open_another_file() {
    let photo = std::env::temp_dir().join(format!("blaze_svg_{}.png", std::process::id()));
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&photo)
        .unwrap();
    let draw = |href: &str| {
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='10' height='10'><image width='10' height='10' xlink:href='{href}'/></svg>");
        let tree = crate::svg::parse(svg.as_bytes()).unwrap();
        tree.root().children().len()
    };
    let named = draw(&photo.display().to_string());
    std::fs::remove_file(&photo).unwrap();
    assert_eq!(named, 0);
    let inside = "data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 width=%224%22 height=%224%22%3E%3Crect width=%224%22 height=%224%22/%3E%3C/svg%3E";
    assert_eq!(draw(inside), 1);
}
