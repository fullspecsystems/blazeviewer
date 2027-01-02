//! **Apple PICT** (task #457): the classic Mac's pictures, read by `blaze-pict` on every system.
//!
//! The system isn't asked, also on the Mac: ImageIO draws a third of the old files it's handed as a blank white page and says
//! nothing. Here a picture is either drawn or an error that says what's in it. A picture in another format inside a PICT, most
//! often a JPEG, is decoded by the decoders of this crate and drawn where the PICT says.

use crate::{common, DecodeError, DecodeRequest, DecodedImage, PixelFormat};

/// What Details shows for a PICT beside what it shows for any picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictInfo {
    /// Its size in pixels, drawn whole.
    pub size: (u32, u32),
    /// What of it isn't drawn, in words. `None` when it's all there.
    pub not_drawn: Option<String>,
}

/// The endings a PICT has where it has one. `.pic` is many other things too, so that one is asked.
pub(crate) fn is_pict_name(ext: &str, bytes: &[u8]) -> bool {
    matches!(ext, "pict" | "pct") || (ext == "pic" && blaze_pict::looks_like_pict(bytes))
}

/// Whether bytes without a telling name begin as a PICT does.
pub(crate) fn looks_like_pict(bytes: &[u8]) -> bool {
    blaze_pict::looks_like_pict(bytes)
}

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

pub(crate) fn decode(req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    let limits = blaze_pict::Limits::default();
    let picture = blaze_pict::read(req.bytes, &limits, &mut embedded).map_err(|why| match why {
        blaze_pict::Error::NotPict => DecodeError::Unsupported,
        // It's a PICT, and Blaze can't draw what's in it. That's information about the file, not a fault of it.
        blaze_pict::Error::NothingDrawn(_) => {
            DecodeError::NothingToShow(sentence(&why.to_string()))
        }
    })?;
    let (size, not_drawn) = ((picture.width, picture.height), missing(&picture.notes));
    let mut image = common::finalize(picture.rgba, size.0, size.1, None, "PICT", req.fit, false)?;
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

    /// A drawing of lines and text, which isn't drawn yet, says so. It's never a white page.
    #[test]
    fn a_pict_that_cant_be_drawn_says_what_it_is() {
        let mut file = vec![0u8; 512];
        file.extend([0, 0, 0, 0, 0, 0, 0, 10, 0, 10, 0x11, 0x01]);
        file.extend([0x20, 0, 0, 0, 0, 0, 5, 0, 5, 0xFF]);
        let err = decode_named_bytes("map.pict", &file, None, false).unwrap_err();
        let DecodeError::NothingToShow(why) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            why,
            "A PICT picture with only drawing commands, which Blaze doesn't draw yet."
        );
        // And something that only has the name is no picture of ours.
        let not = decode_named_bytes("notes.pict", b"just some text", None, false);
        assert!(matches!(not, Err(DecodeError::Unsupported)), "{not:?}");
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
