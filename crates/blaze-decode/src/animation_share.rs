//! An animated image for the clipboard (task #282): the whole file, every frame as it was, without
//! what it says about whoever made it. Copy leaves a photo's location, camera data and comments out,
//! and an animation is no exception.
//!
//! Nothing is decoded or encoded again. The file is walked by its blocks, and the ones that show
//! something are kept. A file that can't be followed to its end gives nothing: then only the picture is
//! copied, as from any photo.

use crate::{detect_animation, AnimationKind};

/// The file to share, if it's an animation in a format other apps take. Neither text fields nor web
/// pages took a WebP (measured on macOS 15.8), and an animated HEIC or AVIF is rarer still.
pub fn animation_to_share(bytes: &[u8]) -> Option<(AnimationKind, Vec<u8>)> {
    let kind = detect_animation(bytes)?;
    let clean = match kind {
        AnimationKind::Gif => gif(bytes),
        AnimationKind::Apng => png(bytes),
        AnimationKind::Webp | AnimationKind::Heif | AnimationKind::LivePhoto => None,
    }?;
    (detect_animation(&clean) == Some(kind)).then_some((kind, clean))
}

/// Without comments, and without application data other than how often it repeats and its colors.
fn gif(b: &[u8]) -> Option<Vec<u8>> {
    let table = |packed: u8| match packed & 0x80 {
        0 => 0,
        _ => 3 * (2usize << (packed & 7)),
    };
    // Behind a row of data blocks, each with its length in front and an empty one at the end.
    let behind = |mut at: usize| loop {
        let len = *b.get(at)? as usize;
        at += 1 + len;
        if len == 0 {
            return Some(at);
        }
    };
    let mut at = 13 + table(*b.get(10)?);
    let mut out = b.get(..at)?.to_vec();
    loop {
        let (end, keep) = match b.get(at) {
            // Some leave the last byte out, and every app shows those.
            None | Some(0x3B) => {
                out.push(0x3B);
                return Some(out);
            }
            Some(0x2C) => (behind(at + 11 + table(*b.get(at + 9)?))?, true),
            Some(0x21) => {
                const KNOWN: [&[u8]; 3] = [b"NETSCAPE2.0", b"ANIMEXTS1.0", b"ICCRGBG1012"];
                let keep = match b.get(at + 1)? {
                    0x01 | 0xF9 => true, // text in the picture, and a frame's time
                    0xFF => b.get(at + 3..at + 14).is_some_and(|id| KNOWN.contains(&id)),
                    _ => false,
                };
                (behind(at + 2)?, keep)
            }
            Some(_) => return None,
        };
        let block = b.get(at..end)?;
        if keep {
            out.extend_from_slice(block);
        }
        at = end;
    }
}

/// Only the chunks that have to do with how it looks.
fn png(b: &[u8]) -> Option<Vec<u8>> {
    const SHOWN: [&[u8; 4]; 18] = [
        b"IHDR", b"PLTE", b"IDAT", b"acTL", b"fcTL", b"fdAT", b"tRNS", b"gAMA", b"cHRM", b"sRGB",
        b"iCCP", b"cICP", b"mDCV", b"cLLI", b"sBIT", b"bKGD", b"pHYs", b"IEND",
    ];
    let mut out = b.get(..8)?.to_vec();
    let mut at = 8usize;
    loop {
        let head = b.get(at..at + 8)?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let end = at.checked_add(len)?.checked_add(12)?;
        let chunk = b.get(at..end)?;
        if SHOWN.iter().any(|name| head[4..] == name[..]) {
            out.extend_from_slice(chunk);
        }
        if &head[4..] == b"IEND" {
            return Some(out);
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"49.28,-123.12 by someone";

    /// Two frames, with everything a GIF can say beside them.
    fn a_gif(end: bool) -> (Vec<u8>, Vec<u8>) {
        let mut said = b"GIF89a\x01\0\x01\0\x80\0\0\xFF\0\0\0\0\xFF".to_vec();
        let mut plain = said.clone();
        let blocks = |data: &[u8]| [&[data.len() as u8], data, &[0]].concat();
        let app = |id: &[u8], data: &[u8]| [b"\x21\xFF\x0B", id, &blocks(data)].concat();
        let mut add = |part: &[u8], keep: bool| {
            said.extend_from_slice(part);
            if keep {
                plain.extend_from_slice(part);
            }
        };
        add(&app(b"NETSCAPE2.0", b"\x01\0\0"), true);
        add(&app(b"XMP DataXMP", SECRET), false);
        for color in [b"\x02\x02\x44\x01\0", b"\x02\x02\x4C\x01\0"] {
            add(&[b"\x21\xFE", &blocks(SECRET)[..]].concat(), false);
            add(b"\x21\xF9\x04\0\x32\0\0\0", true);
            // With a color table of its own.
            add(
                b"\x2C\0\0\0\0\x01\0\x01\0\x80\x01\x02\x03\x04\x05\x06",
                true,
            );
            add(color, true);
        }
        if end {
            said.push(0x3B);
            said.extend_from_slice(SECRET);
        }
        plain.push(0x3B);
        (said, plain)
    }

    fn a_png() -> (Vec<u8>, Vec<u8>) {
        let chunk = |name: &[u8; 4], data: &[u8]| {
            let len = (data.len() as u32).to_be_bytes();
            [&len, &name[..], data, b"crc!"].concat()
        };
        let mut said = b"\x89PNG\r\n\x1A\n".to_vec();
        let mut plain = said.clone();
        for (name, data, keep) in [
            (b"IHDR", &[1; 13][..], true),
            (b"iCCP", b"colors", true),
            (b"tEXt", SECRET, false),
            (b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0], true),
            (b"eXIf", SECRET, false),
            (b"IDAT", b"first", true),
            (b"fcTL", b"when", true),
            (b"fdAT", b"second", true),
            (b"tIME", SECRET, false),
            (b"IEND", b"", true),
        ] {
            said.extend(chunk(name, data));
            if keep {
                plain.extend(chunk(name, data));
            }
        }
        said.extend_from_slice(SECRET);
        (said, plain)
    }

    #[test]
    fn every_frame_goes_and_nothing_about_whoever_made_it() {
        for (kind, (said, plain)) in [
            (AnimationKind::Gif, a_gif(true)),
            (AnimationKind::Gif, a_gif(false)),
            (AnimationKind::Apng, a_png()),
        ] {
            assert_eq!(animation_to_share(&said), Some((kind, plain.clone())));
            // There's nothing left to take out.
            assert_eq!(animation_to_share(&plain), Some((kind, plain)));
        }
    }

    #[test]
    fn a_still_or_a_damaged_file_isnt_shared_whole() {
        assert_eq!(animation_to_share(b"\xFF\xD8\xFF\xE0 a photo"), None);
        let (mut strange, _) = a_gif(true);
        strange[19] = 0x55; // no block starts like this
        assert_eq!(animation_to_share(&strange), None);
        // However short, and with any byte wrong, it's an answer.
        for (said, _) in [a_gif(true), a_png()] {
            for n in 0..said.len() {
                let _ = animation_to_share(&said[..n]);
                for wrong in [0, 0x7F, 0xFF] {
                    let mut said = said.clone();
                    said[n] = wrong;
                    if let Some((_, clean)) = animation_to_share(&said) {
                        assert!(clean.len() <= said.len() + 1);
                    }
                }
            }
        }
    }
}
