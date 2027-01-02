//! **Apple PICT** (task #457): the classic Mac's pictures, read by `blaze-pict` on every system.
//!
//! The system isn't asked, also on the Mac: ImageIO draws a third of the old files it's handed as a blank white page and says
//! nothing. Here a picture is either drawn or an error that says what's in it. A picture in another format inside a PICT, most
//! often a JPEG, is decoded by the decoders of this crate and drawn where the PICT says.
//!
//! Text is drawn here too, as `blaze-pict` has no fonts: in the font the picture names where this computer has it, and in one
//! of its kind where not. Geneva and Chicago were drawn for the screen, a dot at a time, and no computer has them now as they
//! were. So a label is a little wider or narrower than on the Mac that made it, and begins where it did.

use crate::{common, DecodeError, DecodeRequest, DecodedImage, PixelFormat};

/// What Details shows for a PICT beside what it shows for any picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictInfo {
    /// Its size in pixels, drawn whole.
    pub size: (u32, u32),
    /// What of it isn't drawn, in words. `None` when it's all there.
    pub not_drawn: Option<String>,
}

/// The endings a PICT has where it has one. `.pic` is many other things too, so that one is asked. A PNG that somebody has called `.pict` is shown as what it is. Only
/// these few go on from here: a damaged PICT never gets to the system's reader, which draws a white page.
pub(crate) fn is_pict_name(ext: &str, bytes: &[u8]) -> bool {
    let others = [
        &b"\x89PNG\r\n\x1a\n"[..],
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"II*\0",
        b"MM\0*",
    ];
    let another =
        || others.iter().any(|o| bytes.starts_with(o)) && !blaze_pict::looks_like_pict(bytes);
    match ext {
        "pict" | "pct" => !another(),
        _ => ext == "pic" && blaze_pict::looks_like_pict(bytes),
    }
}

/// Whether bytes without a telling name begin as a PICT does.
pub(crate) fn looks_like_pict(bytes: &[u8]) -> bool {
    blaze_pict::looks_like_pict(bytes)
}

/// Whether the first few kilobytes of a file are a PICT's, for whoever looks into a file whose name says nothing before
/// listing it as a picture: old Macs left most PICT files without an ending. It asks for more than the decoder does of a file
/// that nothing else knows, so that bytes which only look like a beginning aren't shown as a picture that can't be drawn.
pub fn begins_as_pict(sample: &[u8]) -> bool {
    blaze_pict::begins_as_pict(sample)
}

/// The most that's kept of the letters drawn so far, in bytes, and the most letters: enough for the pictures of a
/// folder that share a font and a size, which is what keeping them is for.
const MOST_KEPT: usize = 32 << 20;
const MOST_KEPT_LETTERS: usize = 8192;

/// The most pixels a picture inside a PICT may have, by its own header: 4,000 by 3,000, a camera's picture of 2010.
/// It's decoded whole beside the PICT's own picture, which can be as large as a PICT may be, 244 MB. The kind that
/// takes most while it's decoded is a progressive JPEG, which is kept whole as numbers before it has any pixels:
/// 8.6 bytes for each pixel, measured, so 104 MB at this size and 348 MB in all. (At 16 million pixels it was 382 MB,
/// and at 64 million one PNG of 253 KB inside a PICT took 732 MB.) The pictures of the years when QuickTime wrote
/// these files are far below this.
const MOST_EMBEDDED: u64 = 12_000_000;

/// Whether a decoded picture has the size its header said: that size, or the same turned on its side, as a camera's
/// picture is once it's decoded.
fn holds_to(said: (u32, u32), decoded: (u32, u32)) -> bool {
    decoded == said || decoded == (said.1, said.0)
}

/// How large a picture is by its own header, with nothing of it decoded. For the formats that QuickTime put into a
/// PICT and that are known by their first bytes: JPEG, PNG, TIFF, GIF and BMP. `None`: another format, one that
/// doesn't say its size, or one that takes several times its size while it's decoded: colours of more than 8 bits
/// each, a PNG marked as HDR, which goes through floats, or a picture in four inks, which has a third more to keep
/// than one in three colours. No PICT of QuickTime's years holds one of those.
fn own_size(data: &[u8]) -> Option<(u32, u32)> {
    use image::{ColorType, ImageDecoder, ImageFormat};
    let reader = image::ImageReader::new(std::io::Cursor::new(data));
    let reader = reader.with_guessed_format().ok()?;
    let format = reader.format()?;
    let known = matches!(
        format,
        ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::Tiff
            | ImageFormat::Gif
            | ImageFormat::Bmp
    );
    let hdr =
        format == ImageFormat::Png && crate::png_hdr::read_cicp(data).is_some_and(|c| c.is_hdr());
    if !known || hdr {
        return None;
    }
    // A JPEG's four inks are known only to the decoder that will read it: the one asked below calls them three colours.
    if format == ImageFormat::Jpeg {
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        let mut jpeg = zune_jpeg::JpegDecoder::new(data);
        jpeg.decode_headers().ok()?;
        let space = jpeg.get_input_colorspace();
        if matches!(space, Some(ColorSpace::CMYK | ColorSpace::YCCK)) {
            return None;
        }
    }
    let decoder = reader.into_decoder().ok()?;
    let plain = matches!(
        decoder.color_type(),
        ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8
    );
    let inks = matches!(
        decoder.original_color_type(),
        image::ExtendedColorType::Cmyk8 | image::ExtendedColorType::Unknown(_)
    );
    (plain && !inks).then(|| decoder.dimensions())
}

/// A picture in another format, decoded by what its first bytes say it is. Never a PICT again.
///
/// Its size is what its own header says, and that's asked before anything is decoded. What the PICT says of it
/// (`e.width` and `e.height`) is only what somebody wrote there, and isn't believed: 10 by 10 stood over a PNG of
/// 8,000 by 8,000. One that's too large, or doesn't say, isn't decoded.
///
/// The decoder is held to that size as well. It reads the header again for itself, and it may be another reader than
/// the one that was asked, or a second one after the first gave up. Each of them refuses more pixels than were said
/// before it sets memory aside ([`common::within`]), and what comes out has to have the size that was said.
fn embedded(e: &blaze_pict::Embedded) -> Option<blaze_pict::Decoded> {
    let said = own_size(e.data)?;
    let pixels = u64::from(said.0) * u64::from(said.1);
    if pixels > MOST_EMBEDDED {
        return None;
    }
    #[cfg(test)]
    DECODES.with(|count| count.set(count.get() + 1));
    let picture = common::within(pixels, || crate::decode_bytes_inner(e.data, None, false)).ok()?;
    let held = holds_to(said, (picture.width, picture.height));
    (picture.format == PixelFormat::Rgba8 && held).then_some(blaze_pict::Decoded {
        width: picture.width,
        height: picture.height,
        rgba: picture.pixels,
    })
}

#[cfg(test)]
thread_local! {
    /// How many pictures inside a PICT this thread has had decoded.
    static DECODES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// What wasn't drawn, in words for Details: "12 shapes and 3 texts".
fn missing(notes: &blaze_pict::Notes) -> Option<String> {
    let count = |n: u32, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let mut parts: Vec<String> = [
        count(notes.shapes, "shape", "shapes"),
        count(notes.texts, "text", "texts"),
        count(notes.bad_bitmaps, "damaged bitmap", "damaged bitmaps"),
    ]
    .into_iter()
    .flatten()
    .collect();
    for codec in &notes.unread {
        parts.push(format!(
            "a picture in the format {}",
            String::from_utf8_lossy(codec).trim_end()
        ));
    }
    if notes.cut_short {
        parts.push("what came after the file broke off".into());
    }
    let last = parts.pop()?;
    Some(match parts.is_empty() {
        true => last,
        false => format!("{} and {last}", parts.join(", ")),
    })
}

/// The fonts of this computer and the letters drawn from them so far. Made when the first PICT with text comes by, which
/// takes a quarter of a second once, and kept: no decode is on the window's thread.
struct Type {
    fonts: cosmic_text::FontSystem,
    drawn: cosmic_text::SwashCache,
    /// Whether this computer has a font of a name, for the names asked about so far.
    has: std::collections::HashMap<String, bool>,
    /// How many letters `drawn` had when they were last counted.
    counted: usize,
}

/// Forgets the letters kept so far once they take more than [`MOST_KEPT`] or are more than [`MOST_KEPT_LETTERS`]. They're
/// kept for the whole run of the app, and a file decides how large its letters are and how many sizes it has: one of
/// 46 KB left 999 MB behind. All of them go, as they're kept without an order, and the next run brings back what it
/// needs. Counting them happens only after a run that added some, and the second limit keeps that short.
fn forget_if_too_much(drawn: &mut cosmic_text::SwashCache, counted: &mut usize) {
    let letters = drawn.image_cache.len();
    if letters == *counted {
        return;
    }
    let bytes = drawn
        .image_cache
        .values()
        .flatten()
        .map(|image| image.data.len());
    if bytes.sum::<usize>() > MOST_KEPT || letters > MOST_KEPT_LETTERS {
        *drawn = cosmic_text::SwashCache::new();
    }
    *counted = drawn.image_cache.len();
}

static TYPE: std::sync::Mutex<Option<Type>> = std::sync::Mutex::new(None);

/// How much is kept of the letters drawn so far: bytes, and letters.
#[cfg(test)]
fn kept() -> (usize, usize) {
    let kept = TYPE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(kept) = kept.as_ref() else {
        return (0, 0);
    };
    let letters = &kept.drawn.image_cache;
    let bytes = letters.values().flatten().map(|image| image.data.len());
    (bytes.sum(), letters.len())
}

/// The kind of font an old Mac's font was, for a computer that doesn't have it.
fn kind_of(font: &str) -> cosmic_text::Family<'static> {
    use cosmic_text::Family;
    let name = font.to_ascii_lowercase();
    let any = |names: &[&str]| names.iter().any(|n| name.contains(n));
    if any(&["monaco", "courier", "mono"]) {
        Family::Monospace
    } else if any(&[
        "times",
        "new york",
        "palatino",
        "bookman",
        "schoolbook",
        "garamond",
        "serif",
        "athens",
        "london",
    ]) && !name.contains("sans")
    {
        Family::Serif
    } else {
        Family::SansSerif
    }
}

/// A run of text as the letters' cover, for `blaze-pict` to lay on in the picture's colour.
fn letters(text: &blaze_pict::Text) -> Option<blaze_pict::Letters> {
    use cosmic_text::{
        Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Stretch, Style, SwashCache,
        Weight,
    };
    let size = text.size;
    // Smaller than anybody reads, or larger than any picture.
    if !(3.0..=2000.0).contains(&size) {
        return None;
    }
    let mut kept = TYPE.lock().unwrap_or_else(|e| e.into_inner());
    let Type {
        fonts,
        drawn,
        has,
        counted,
    } = kept.get_or_insert_with(|| Type {
        fonts: FontSystem::new(),
        drawn: SwashCache::new(),
        has: Default::default(),
        counted: 0,
    });
    let here = match has.get(text.font) {
        Some(here) => *here,
        None => {
            let named = |face: &cosmic_text::fontdb::FaceInfo| {
                face.families
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(text.font))
            };
            let here = !text.font.is_empty() && fonts.db().faces().any(named);
            if has.len() < 256 {
                has.insert(text.font.to_string(), here);
            }
            here
        }
    };
    let family = match here {
        true => Family::Name(text.font),
        false => kind_of(text.font),
    };
    let mut attrs = Attrs::new().family(family);
    if text.bold {
        attrs = attrs.weight(Weight::BOLD);
    }
    if text.italic {
        attrs = attrs.style(Style::Italic);
    }
    match (text.condensed, text.extended) {
        (true, false) => attrs = attrs.stretch(Stretch::Condensed),
        (false, true) => attrs = attrs.stretch(Stretch::Expanded),
        _ => {}
    }
    let line = (size * 1.25).ceil();
    let mut buffer = Buffer::new(fonts, Metrics::new(size, line));
    let mut laid = buffer.borrow_with(fonts);
    laid.set_size(None, None);
    laid.set_text(text.words, &attrs, Shaping::Advanced, None);
    laid.shape_until_scroll(false);
    // One line: how far its letters reach, and how far down its baseline is.
    let (mut reach, mut baseline) = (0f32, None);
    if let Some(run) = laid.layout_runs().next() {
        baseline = Some(run.line_y);
        reach = run
            .glyphs
            .iter()
            .fold(0f32, |most, glyph| most.max(glyph.x + glyph.w));
    }
    let baseline = baseline?;
    // Room around the letters for what leans or hangs out of its box.
    let room = (size / 3.0).ceil() as i32 + 1;
    let (width, height) = (reach.ceil() as i32 + 2 * room, line as i32 + 2 * room);
    if reach <= 0.0 || width > 16_384 || height > 16_384 {
        return None;
    }
    let mut cover = vec![0u8; width as usize * height as usize];
    laid.draw(
        drawn,
        Color::rgba(255, 255, 255, 255),
        |x, y, w, h, colour| {
            for row in y..y + h as i32 {
                for column in x..x + w as i32 {
                    let (column, row) = (column + room, row + room);
                    if column >= 0 && row >= 0 && column < width && row < height {
                        let at = (row * width + column) as usize;
                        // The most, not the sum: two letters' boxes may lie over each other.
                        cover[at] = cover[at].max(colour.a());
                    }
                }
            }
        },
    );
    forget_if_too_much(drawn, counted);
    if text.underline {
        let thick = (size / 14.0).round().max(1.0) as i32;
        let under = baseline.round() as i32 + room + thick;
        for row in under..(under + thick).min(height) {
            for column in room..room + reach.ceil() as i32 {
                cover[(row * width + column) as usize] = 255;
            }
        }
    }
    // A computer without a single font draws nothing, and that's text that wasn't drawn.
    if cover.iter().all(|&covered| covered == 0) {
        return None;
    }
    Some(blaze_pict::Letters {
        width: width as u32,
        height: height as u32,
        left: -room,
        top: -(baseline.round() as i32 + room),
        cover,
    })
}

/// What `blaze-pict` can't do itself: the other formats' decoders, and the fonts.
struct Reader;

impl blaze_pict::Host for Reader {
    fn picture(&mut self, picture: &blaze_pict::Embedded) -> Option<blaze_pict::Decoded> {
        embedded(picture)
    }
    fn draws_text(&self) -> bool {
        true
    }
    fn letters(&mut self, text: &blaze_pict::Text) -> Option<blaze_pict::Letters> {
        letters(text)
    }
}

pub(crate) fn decode(req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    let limits = blaze_pict::Limits::default();
    let picture =
        blaze_pict::read_with(req.bytes, &limits, &mut Reader).map_err(|why| match why {
            blaze_pict::Error::NotPict => DecodeError::Unsupported,
            // It's a PICT, and Blaze can't draw what's in it. That's information about the file, not a fault of it.
            blaze_pict::Error::NothingDrawn(_) => {
                DecodeError::NothingToShow(sentence(&why.to_string()))
            }
        })?;
    let (size, not_drawn) = ((picture.width, picture.height), missing(&picture.notes));
    // A PICT is drawn on white paper and nothing of it is transparent, so it's made smaller without the copy that
    // transparency would need: a frame of 8,000 by 8,000 took 548 MB to be shown small, and 244 MB of that is the picture.
    let (rgba, width, height) = match req.fit {
        Some(fit) => common::downscale_opaque_to_fit(picture.rgba, size.0, size.1, fit)?,
        None => (picture.rgba, size.0, size.1),
    };
    let mut image = common::finalize(rgba, width, height, None, "PICT", None, false)?;
    (image.orig_width, image.orig_height) = size;
    image.model = Some(std::sync::Arc::new(crate::ModelInfo {
        source_bytes: req.bytes.len() as u64,
        geometry: None,
        metadata: Vec::new(),
        label: None,
        scene: None,
        pict: Some(PictInfo { size, not_drawn }),
    }));
    Ok(image)
}

/// "a PICT with only …" as a sentence of its own.
fn sentence(why: &str) -> String {
    let mut text = why.replacen("a PICT", "A PICT picture", 1);
    text.push('.');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, FitBox};

    /// A picture of version 1 with one bitmap of a bit a pixel, 16 by 2, as a file.
    fn one_bit() -> Vec<u8> {
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0x11, 0x01, 0x90, 0, 2]);
        for _ in 0..3 {
            file.extend([0, 0, 0, 0, 0, 2, 0, 16]);
        }
        file.extend([0, 0, 0xFF, 0x00, 0x00, 0xFF, 0xFF]);
        file
    }

    /// A PICT is drawn by its name, and by how it begins when its name says nothing or something else.
    #[test]
    fn another_picture_with_this_ending_is_shown_as_what_it_is() {
        let mut png = std::io::Cursor::new(Vec::new());
        let red = image::RgbImage::from_pixel(7, 5, image::Rgb([200, 0, 0]));
        red.write_to(&mut png, image::ImageFormat::Png).unwrap();
        for name in ["a.pict", "b.PCT"] {
            let got = crate::decode_named_bytes(name, png.get_ref(), None, false).unwrap();
            assert_eq!(
                (got.width, got.height, got.pixels[0]),
                (7, 5, 200),
                "{name}"
            );
        }
        // A damaged one is still a PICT that can't be read, and nobody else's business.
        assert!(is_pict_name("pict", &[0x11; 600]) && is_pict_name("pct", b"BM and more"));
    }

    #[test]
    fn a_pict_is_drawn_whatever_its_called() {
        for name in ["old.pict", "OLD.PCT", "old.pic", "Old Picture"] {
            let image = decode_named_bytes(name, &one_bit(), None, false)
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(
                (image.width, image.height, image.codec),
                (16, 2, "PICT"),
                "{name}"
            );
            assert_eq!(&image.pixels[..4], &[0, 0, 0, 255]);
            assert_eq!(&image.pixels[8 * 4..8 * 4 + 4], &[255, 255, 255, 255]);
            let facts = image.model.as_ref().unwrap().pict.as_ref().unwrap();
            assert_eq!((facts.size, &facts.not_drawn), ((16, 2), &None));
        }
        // Fitted to a window like any picture.
        let fit = Some(FitBox {
            max_width: 8,
            max_height: 8,
        });
        let small = decode_named_bytes("old.pict", &one_bit(), fit, false).unwrap();
        assert_eq!(
            (
                small.width,
                small.height,
                small.orig_width,
                small.orig_height
            ),
            (8, 1, 16, 2)
        );
        assert!(crate::is_supported_extension("pict") && crate::is_supported_extension("PCT"));
    }

    /// Export and Copy take a PICT's own picture, at its own size, also from a window that showed it smaller.
    #[test]
    fn a_pict_is_exported_at_its_own_size() {
        for name in ["old.pict", "Old Picture"] {
            let source = crate::decode_named_bytes_for_export(name, &one_bit())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((source.width, source.height), (16, 2), "{name}");
        }
    }

    /// A picture with nothing in it that can be drawn says so. It's never a white page.
    #[test]
    fn a_pict_that_cant_be_drawn_says_what_it_is() {
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 0, 10, 0, 10, 0x11, 0x01, 0xFF]);
        let err = decode_named_bytes("empty.pict", &file, None, false).unwrap_err();
        let DecodeError::NothingToShow(why) = err else {
            panic!("{err:?}")
        };
        assert_eq!(why, "A PICT picture with nothing in it to draw.");
        // And something that only has the name is no picture of ours.
        let not = decode_named_bytes("notes.pict", b"just some text", None, false);
        assert!(matches!(not, Err(DecodeError::Unsupported)), "{not:?}");
    }

    /// A PNG of `side` by `side` in one grey, written row by row: millions of pixels in a few kilobytes.
    fn grey_png(side: u32) -> Vec<u8> {
        use std::io::Write;
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let mut rows = writer.stream_writer().unwrap();
        let row = vec![200u8; side as usize];
        for _ in 0..side {
            rows.write_all(&row).unwrap();
        }
        rows.finish().unwrap();
        drop(writer);
        out
    }

    /// A picture inside a PICT is as large as its own header says, and that's asked before anything of it is decoded.
    /// What the PICT around it says of its size is only what somebody wrote there: one that said 10 by 10 over a PNG
    /// of 8,000 by 8,000 had all 64 million pixels decoded, 488 MB, to be drawn into a picture of 100 by 100 (found
    /// by the attack tests, 2027-01-02).
    #[test]
    fn a_picture_inside_is_as_large_as_its_own_header_says() {
        let inside = |data: &[u8], said: (u16, u16)| {
            let before = DECODES.with(|count| count.get());
            let picture = embedded(&blaze_pict::Embedded {
                codec: *b"png ",
                data,
                width: said.0,
                height: said.1,
            });
            (
                picture.map(|p| (p.width, p.height)),
                DECODES.with(|count| count.get()) - before,
            )
        };
        // 5,000 by 5,000 is 25 million pixels, more than a picture inside may have. Nothing of it is decoded, whatever
        // the PICT says it is. Twelve million are the most: 3,464 by 3,464.
        let large = grey_png(5000);
        assert!(large.len() < 200_000, "{} bytes", large.len());
        for said in [(10, 10), (5000, 5000)] {
            assert_eq!(inside(&large, said), (None, 0), "the PICT says {said:?}");
        }
        // One of 1,000 by 1,000 comes at its own size, whatever the PICT says of it.
        let small = grey_png(1000);
        for said in [(10, 10), (1000, 1000), (30000, 30000)] {
            assert_eq!(
                inside(&small, said),
                (Some((1000, 1000)), 1),
                "the PICT says {said:?}"
            );
        }
        assert_eq!(inside(&grey_png(3464), (10, 10)), (Some((3464, 3464)), 1));
        assert_eq!(inside(&grey_png(3465), (10, 10)), (None, 0));
        // A JPEG in four inks, made by hand as no encoder here writes one: 8 by 8, every block of it nothing. The
        // JPEG decoder knows it for what it is by its header, and it isn't decoded.
        let mut inks = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        inks.extend([1u8; 64]);
        inks.extend([0xFF, 0xC0, 0, 20, 8, 0, 8, 0, 8, 4]);
        inks.extend([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0]);
        for table in [0x00, 0x10] {
            inks.extend([0xFF, 0xC4, 0, 20, table, 1]);
            inks.extend([0u8; 16]);
        }
        inks.extend([0xFF, 0xDA, 0, 14, 4, 1, 0, 2, 0, 3, 0, 4, 0, 0, 63, 0]);
        inks.extend([0x00, 0xFF, 0xD9]);
        {
            use image::ImageDecoder;
            let reader = image::ImageReader::new(std::io::Cursor::new(&inks[..]));
            let decoder = reader
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            // It's a picture of 8 by 8 to the reader of headers, which takes its inks for three colours.
            assert_eq!(decoder.dimensions(), (8, 8));
            assert_eq!(
                decoder.original_color_type(),
                image::ExtendedColorType::Rgb8
            );
        }
        assert_eq!(inside(&inks, (8, 8)), (None, 0));
        // Colours of 16 bits each take several times the picture's size while they're decoded: not decoded either.
        let mut deep = Vec::new();
        let mut encoder = png::Encoder::new(&mut deep, 100, 100);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![7u8; 100 * 100 * 8]).unwrap();
        writer.finish().unwrap();
        assert_eq!(inside(&deep, (100, 100)), (None, 0));
        // One marked as HDR goes through floats, four times the size: not decoded either.
        let mut hdr = Vec::new();
        let mut encoder = png::Encoder::new(&mut hdr, 100, 100);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_chunk(png::chunk::cICP, &[9, 16, 0, 1])
            .unwrap();
        writer.write_image_data(&vec![7u8; 100 * 100 * 4]).unwrap();
        writer.finish().unwrap();
        assert_eq!(inside(&hdr, (100, 100)), (None, 0));
        // A header that says 10 by 10 over data for 8,000 by 8,000: the PNG of 8,000 with its first chunk rewritten.
        // The decoder goes by the header too, so ten rows of ten come out and the rest is never unpacked.
        let mut lying = grey_png(8000);
        assert_eq!(&lying[12..16], b"IHDR");
        lying[16..24].copy_from_slice(&[0, 0, 0, 10, 0, 0, 0, 10]);
        let sum = crate::png_text::crc32(b"IHDR", &lying[16..29]);
        lying[29..33].copy_from_slice(&sum.to_be_bytes());
        let began = std::time::Instant::now();
        let (picture, decodes) = inside(&lying, (8000, 8000));
        assert!(
            decodes == 1 && matches!(picture, None | Some((10, 10))),
            "{picture:?}"
        );
        assert!(began.elapsed().as_millis() < 500, "{:?}", began.elapsed());
        // Each decoder refuses by its own reading of the header when it's held to fewer pixels than that says: the
        // one for PNG and the one for JPEG, which is another.
        let mut jpeg = Vec::new();
        let grey = image::GrayImage::from_pixel(64, 64, image::Luma([90]));
        grey.write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        assert_eq!(inside(&jpeg, (1, 1)), (Some((64, 64)), 1));
        for (bytes, pixels) in [(&small, 1_000_000u64), (&jpeg, 64 * 64)] {
            assert!(
                common::within(pixels, || crate::decode_bytes_inner(bytes, None, false)).is_ok()
            );
            let refused =
                common::within(pixels - 1, || crate::decode_bytes_inner(bytes, None, false));
            assert!(refused.is_err_and(|why| common::is_too_large(&why)));
        }
        // Only what QuickTime put into a PICT: the same picture comes as a GIF or a BMP, and not as a QOI, a format
        // from long after.
        let tiny = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
        for (format, comes) in [
            (image::ImageFormat::Gif, true),
            (image::ImageFormat::Bmp, true),
            (image::ImageFormat::Qoi, false),
        ] {
            let mut bytes = Vec::new();
            tiny.write_to(&mut std::io::Cursor::new(&mut bytes), format)
                .unwrap();
            let expected = if comes { (Some((8, 8)), 1) } else { (None, 0) };
            assert_eq!(inside(&bytes, (8, 8)), expected, "{format:?}");
        }
        // What doesn't say its size isn't decoded to find out: a header that breaks off, and bytes of nothing known.
        assert_eq!(inside(&small[..20], (10, 10)), (None, 0));
        assert_eq!(
            inside(b"neither a picture nor a header", (10, 10)),
            (None, 0)
        );
        // And the decoder has to hold to what the header said: the same size, or that size turned on its side, as a
        // camera's picture is turned after it's decoded.
        assert!(holds_to((640, 480), (640, 480)) && holds_to((640, 480), (480, 640)));
        assert!(!holds_to((10, 10), (8000, 8000)) && !holds_to((640, 480), (640, 481)));
    }

    /// A PICT that's shown smaller than it is comes out the same, byte for byte, as when it's made smaller the way every
    /// other picture is, and still says how large it is. Only the memory differs: see `downscale_opaque_to_fit`.
    #[test]
    fn a_pict_shown_smaller_is_the_same_picture() {
        // 600 by 400. The left half painted in a pattern of single pixels, and thin lines across the right half: what
        // looks different first if a picture is made smaller another way.
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 1, 144, 2, 88, 0x11, 0x01]);
        file.extend([0x09, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55]);
        file.extend([0x31, 0, 0, 0, 0, 1, 144, 1, 44]);
        file.extend([0x09, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        for n in 0..20u16 {
            file.push(0x20);
            for edge in [n * 20, 300, 400 - n * 20, 600] {
                file.extend(edge.to_be_bytes());
            }
        }
        file.push(0xFF);
        let whole = decode_named_bytes("a.pict", &file, None, false).unwrap();
        assert_eq!((whole.width, whole.height), (600, 400));
        assert!(
            whole.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255),
            "nothing of a PICT is transparent"
        );
        for (max_width, max_height) in [(256, 256), (200, 300), (599, 399), (97, 31)] {
            let fit = FitBox {
                max_width,
                max_height,
            };
            let smaller = decode_named_bytes("a.pict", &file, Some(fit), false).unwrap();
            let (pixels, width, height) =
                common::downscale_to_fit(whole.pixels.clone(), 600, 400, fit).unwrap();
            assert_eq!((smaller.width, smaller.height), (width, height), "{fit:?}");
            assert!(smaller.pixels == pixels, "{fit:?}: the pixels differ");
            assert_eq!(
                (smaller.orig_width, smaller.orig_height),
                (600, 400),
                "{fit:?}"
            );
        }
        // One that fits is left as it is.
        let fit = FitBox {
            max_width: 2560,
            max_height: 1600,
        };
        let same = decode_named_bytes("a.pict", &file, Some(fit), false).unwrap();
        assert!((same.width, same.height) == (600, 400) && same.pixels == whole.pixels);
    }

    /// When the first decoder gives up on a picture, a second one tries, and it reads the header for itself. It's held
    /// to the size that was said as well: that's the way around the limit that a lying header would take.
    #[test]
    fn the_second_decoder_is_held_to_the_size_as_well() {
        // A JPEG of 16 by 16 with stray bytes between its first two parts: the strict pass gives up on it, and the
        // lenient one after it reads it.
        let good = blaze_encode::encode_jpeg_rgba8(&[200u8; 16 * 16 * 4], 16, 16, 90).unwrap();
        let boundary = 4 + usize::from(u16::from_be_bytes([good[4], good[5]]));
        let mut bad = good[..boundary].to_vec();
        bad.extend([0, 0, 0]);
        bad.extend(&good[boundary..]);
        let whole =
            common::within(16 * 16, || crate::decode_bytes_inner(&bad, None, false)).unwrap();
        assert!(
            whole.recovered.is_some(),
            "the first pass gave up, and the second read it"
        );
        assert_eq!((whole.width, whole.height), (16, 16));
        let refused = common::within(16 * 16 - 1, || crate::decode_bytes_inner(&bad, None, false));
        assert!(refused.is_err_and(|why| common::is_too_large(&why)));

        // And the decoders that come after the first has given up for good, each of which would read this PNG of
        // 1,000 by 1,000: with nothing said they do, and held to one pixel less none of them does.
        let png = grey_png(1000);
        let req = crate::DecodeRequest {
            bytes: &png,
            fit: None,
            allow_preview: false,
        };
        let gave_up = || DecodeError::Corrupt("the first one gave up".into());
        let second = crate::recover_via_fallback(&req, gave_up()).unwrap();
        assert!(second.recovered.is_some() && (second.width, second.height) == (1000, 1000));
        let held = common::within(1_000_000, || crate::recover_via_fallback(&req, gave_up()));
        assert!(held.is_ok());
        let refused = common::within(999_999, || crate::recover_via_fallback(&req, gave_up()));
        assert!(
            refused.is_err(),
            "a second decoder read what the first was refused"
        );
    }

    /// The letters drawn for one picture are kept for the next run that has the same ones, and for the next picture.
    /// What's kept has a limit: a file of 46 KB with runs at 2,000 points left 999 MB behind, for as long as the app
    /// ran (found by the attack tests, 2027-01-02).
    #[test]
    fn the_letters_kept_have_a_limit() {
        // 200 runs of eight letters, each run in a size of its own from 200 to 399 points, in a picture of 2,000 by 2,000.
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 7, 208, 7, 208, 0x11, 0x01]);
        for n in 0..200u16 {
            file.extend([0x0D]);
            file.extend((200 + n).to_be_bytes());
            file.extend([0x28, 1, 144, 0, 10, 8]);
            file.extend((0..8).map(|i| b'A' + ((n + i) % 26) as u8));
        }
        file.push(0xFF);
        for _ in 0..2 {
            let drawn = decode_named_bytes("sizes.pict", &file, None, false);
            // On a computer without a single font nothing is drawn and nothing kept.
            assert!(drawn.is_ok() || kept() == (0, 0));
        }
        let (bytes, letters) = kept();
        assert!(bytes <= MOST_KEPT, "{} MB of letters are kept", bytes >> 20);
        assert!(letters <= MOST_KEPT_LETTERS, "{letters} letters are kept");
    }

    /// Text is drawn in a font this computer has: dark letters where the run begins, and nothing missing. On a computer
    /// without a single font, which a bare container can be, it's text that wasn't drawn, and the picture says so.
    #[test]
    fn text_in_a_pict_is_drawn_in_a_font_of_this_computer() {
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 0, 40, 0, 120, 0x11, 0x01]);
        // Helvetica at 24 points, bold, and the word 30 down and 10 across.
        file.extend([0x03, 0, 21, 0x0D, 0, 24, 0x04, 1]);
        file.extend([0x28, 0, 30, 0, 10, 5, b'H', b'e', b'l', b'l', b'o', 0xFF]);
        match decode_named_bytes("word.pict", &file, None, false) {
            Ok(image) => {
                assert_eq!((image.width, image.height), (120, 40));
                let dark = |x: u32, y: u32| image.pixels[((y * 120 + x) * 4) as usize] < 128;
                let inked: Vec<(u32, u32)> = (0..40)
                    .flat_map(|y| (0..120).map(move |x| (x, y)))
                    .filter(|&(x, y)| dark(x, y))
                    .collect();
                assert!(inked.len() > 100, "{} dark pixels", inked.len());
                // The letters stand on their line, 30 down, and begin where the run does.
                let (left, right) = (
                    inked.iter().map(|p| p.0).min().unwrap(),
                    inked.iter().map(|p| p.0).max().unwrap(),
                );
                let (top, bottom) = (
                    inked.iter().map(|p| p.1).min().unwrap(),
                    inked.iter().map(|p| p.1).max().unwrap(),
                );
                assert!(
                    (9..=14).contains(&left) && right > 60 && right < 110,
                    "{left} to {right}"
                );
                assert!(
                    (8..=16).contains(&top) && (28..=31).contains(&bottom),
                    "{top} to {bottom}"
                );
                assert_eq!(
                    image
                        .model
                        .as_ref()
                        .unwrap()
                        .pict
                        .as_ref()
                        .unwrap()
                        .not_drawn,
                    None
                );
            }
            Err(DecodeError::NothingToShow(why)) => {
                assert_eq!(why, "A PICT picture with only text that couldn't be drawn.")
            }
            Err(other) => panic!("{other:?}"),
        }
    }

    /// Every file of a folder of real PICTs, with the decoders of this crate for what's embedded in them. The files stay out of the
    /// repository, so this runs only where `BLAZE_PICT_CORPUS` names their folder. With `BLAZE_PICT_OUT` it leaves each drawn
    /// picture there as a PPM, to look at.
    #[test]
    #[ignore = "needs a folder of real PICT files in BLAZE_PICT_CORPUS"]
    fn real_files() {
        let root = std::env::var_os("BLAZE_PICT_CORPUS").expect("BLAZE_PICT_CORPUS");
        let out = std::env::var_os("BLAZE_PICT_OUT").map(std::path::PathBuf::from);
        let mut files = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                match entry.file_type() {
                    Ok(t) if t.is_dir() => folders.push(entry.path()),
                    Ok(t) if t.is_file() => files.push(entry.path()),
                    _ => {}
                }
            }
        }
        files.sort();
        let fit = Some(FitBox {
            max_width: 512,
            max_height: 512,
        });
        let (mut drawn, mut whole) = (0, 0);
        for path in &files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = std::fs::read(path).unwrap();
            let began = std::time::Instant::now();
            match decode_named_bytes(&name, &bytes, fit, false) {
                Ok(image) => {
                    drawn += 1;
                    let facts = image.model.as_ref().and_then(|m| m.pict.clone());
                    let missing = facts.and_then(|p| p.not_drawn);
                    whole += usize::from(missing.is_none());
                    let (w, h, ow, oh) = (
                        image.width,
                        image.height,
                        image.orig_width,
                        image.orig_height,
                    );
                    println!(
                        "{name}\tdrawn\t{ow}x{oh}\t{}\t{} ms",
                        missing.unwrap_or_default(),
                        began.elapsed().as_millis()
                    );
                    if let Some(out) = &out {
                        let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
                        ppm.extend(
                            image
                                .pixels
                                .chunks_exact(4)
                                .flat_map(|p| [p[0], p[1], p[2]]),
                        );
                        std::fs::write(out.join(format!("{name}.ppm")), ppm).unwrap();
                    }
                }
                Err(why) => println!("{name}\tno\t{why:?}"),
            }
        }
        println!(
            "{} files: {drawn} drawn, {whole} of them with nothing missing",
            files.len()
        );
    }

    /// The same files, each damaged forty times, through the whole decoder: the other formats' decoders and the fonts get
    /// what a broken PICT hands them. Nothing may panic or hang. (`blaze-pict` has the longer run of this, without them.)
    #[test]
    #[ignore = "needs a folder of real PICT files in BLAZE_PICT_CORPUS"]
    fn real_files_survive_damage() {
        let root = std::env::var_os("BLAZE_PICT_CORPUS").expect("BLAZE_PICT_CORPUS");
        let mut files = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                match entry.file_type() {
                    Ok(t) if t.is_dir() => folders.push(entry.path()),
                    Ok(t) if t.is_file() => files.push(entry.path()),
                    _ => {}
                }
            }
        }
        files.sort();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let fit = Some(FitBox {
            max_width: 256,
            max_height: 256,
        });
        let (mut reads, mut drawn) = (0, 0);
        for path in &files {
            let whole = std::fs::read(path).unwrap();
            for round in 0..40 {
                let mut bytes = whole.clone();
                match round % 4 {
                    3 => bytes.truncate((next() as usize) % (bytes.len() + 1)),
                    _ => {
                        for _ in 0..1 + next() % 6 {
                            let at = (next() as usize) % bytes.len().max(1);
                            if let Some(byte) = bytes.get_mut(at) {
                                *byte = next() as u8;
                            }
                        }
                    }
                }
                reads += 1;
                drawn +=
                    usize::from(decode_named_bytes("damaged.pict", &bytes, fit, false).is_ok());
            }
        }
        println!(
            "{} files, {reads} damaged copies decoded, {drawn} of them drew something",
            files.len()
        );
    }

    #[test]
    fn what_wasnt_drawn_is_put_in_words() {
        let notes = blaze_pict::Notes {
            shapes: 12,
            texts: 1,
            ..Default::default()
        };
        assert_eq!(missing(&notes).as_deref(), Some("12 shapes and 1 text"));
        let notes = blaze_pict::Notes {
            unread: vec![*b"rpza"],
            cut_short: true,
            bad_bitmaps: 2,
            ..Default::default()
        };
        let words = "2 damaged bitmaps, a picture in the format rpza and what came after the file broke off";
        assert_eq!(missing(&notes).as_deref(), Some(words));
        assert_eq!(missing(&blaze_pict::Notes::default()), None);
    }
}
