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

/// The most pixels an embedded picture may have. It's shrunk into the PICT's own picture anyway.
const MOST_EMBEDDED: u64 = 64_000_000;

/// A picture in another format: whatever this crate's decoders know by its first bytes. Never a PICT again.
fn embedded(e: &blaze_pict::Embedded) -> Option<blaze_pict::Decoded> {
    if u64::from(e.width) * u64::from(e.height) > MOST_EMBEDDED {
        return None;
    }
    let picture = crate::decode_bytes_inner(e.data, None, false).ok()?;
    let fits = u64::from(picture.width) * u64::from(picture.height) <= MOST_EMBEDDED;
    (picture.format == PixelFormat::Rgba8 && fits).then_some(blaze_pict::Decoded {
        width: picture.width,
        height: picture.height,
        rgba: picture.pixels,
    })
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
