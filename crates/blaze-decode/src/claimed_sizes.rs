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
