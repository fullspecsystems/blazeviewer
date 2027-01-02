//! RAW backend: the picture that the camera itself has made and put in the file, or one that's developed from what its sensor saw.
//!
//! Somebody chooses which ([`set_raw_look`], task #459). The camera's is there at once, and it's what the photographer saw on its back. Developing takes 100×+ as
//! long and our result often looks worse, but it has every pixel of the sensor: some cameras only put a small picture in the file.
//!
//! RAW containers (ARW/NEF/CR2/DNG/… — mostly TIFF, CR3 is ISOBMFF) embed one or
//! more JPEGs; we find every top-level JPEG by properly parsing segment lengths
//! (so a thumbnail nested in another preview's EXIF is skipped, not mistaken for
//! the end), then decode the largest via the tuned zune backend.
//!
//! Routed by file extension, not magic — a RAW's TIFF header is indistinguishable
//! from a plain TIFF's, so [`ImageDecoder::can_decode`] returns false and
//! `decode_image_file` dispatches here by extension.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::{common, DecodeError, DecodeRequest, DecodedImage, ImageDecoder};

/// The endings of RAW files, and what a Mac calls each kind.
const KINDS: [(&str, &std::ffi::CStr); 11] = [
    ("arw", c"com.sony.arw-raw-image"),
    ("nef", c"com.nikon.raw-image"),
    ("cr2", c"com.canon.cr2-raw-image"),
    ("cr3", c"com.canon.cr3-raw-image"),
    ("dng", c"com.adobe.raw-image"),
    ("raf", c"com.fuji.raw-image"),
    ("rw2", c"com.panasonic.rw2-raw-image"),
    ("orf", c"com.olympus.raw-image"),
    ("srw", c"com.samsung.raw-image"),
    ("pef", c"com.pentax.raw-image"),
    ("raw", c"com.panasonic.raw-image"),
];

/// Extensions handled by the RAW path.
pub fn is_raw_extension(ext: &str) -> bool {
    KINDS.iter().any(|(ending, _)| *ending == ext)
}

/// Which picture of a RAW file is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RawLook {
    /// The one that the camera made.
    #[default]
    Preview,
    /// The one that's developed from the sensor's data.
    Developed,
}

static LOOK: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// A test's own choice (see [`force_raw_look`]).
    static FORCED: std::cell::Cell<Option<RawLook>> = const { std::cell::Cell::new(None) };
}

/// A choice that holds for one thread until this is dropped (see [`force_raw_look`]).
pub struct ForcedRawLook(Option<RawLook>);

impl Drop for ForcedRawLook {
    fn drop(&mut self) {
        FORCED.with(|forced| forced.set(self.0));
    }
}

/// For tests: the choice for what this thread decodes, as [`crate::force_scene_look`] is for its pieces.
pub fn force_raw_look(look: RawLook) -> ForcedRawLook {
    ForcedRawLook(FORCED.with(|forced| forced.replace(Some(look))))
}

/// From now on. It's for the whole program, and a change moves the [look generation](crate::look_generation), so what was decoded before is decoded again.
pub fn set_raw_look(look: RawLook) {
    let before = raw_look();
    match FORCED.with(std::cell::Cell::get) {
        Some(_) => FORCED.with(|forced| forced.set(Some(look))),
        None => LOOK.store(look as u8, Ordering::Release),
    }
    if before != look {
        crate::model::look_changed();
    }
}

pub fn raw_look() -> RawLook {
    let chosen = || match LOOK.load(Ordering::Acquire) {
        1 => RawLook::Developed,
        _ => RawLook::Preview,
    };
    FORCED.with(std::cell::Cell::get).unwrap_or_else(chosen)
}

/// A picture with a shorter long edge than this is the camera's thumbnail, and nothing that somebody would look at. DJI's only have 960.
const PREVIEW_LEAST: u32 = 900;

/// For a file with this ending, in small letters.
#[derive(Debug, Clone, Copy, Default)]
pub struct RawDecoder<'a>(pub &'a str);

impl ImageDecoder for RawDecoder<'_> {
    fn can_decode(&self, _bytes: &[u8]) -> bool {
        false // routed by extension; a RAW looks like TIFF to a magic sniff
    }

    fn decode(&self, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
        // The largest embedded preview, decoded to sensor-orientation pixels.
        let preview = largest_preview(req.bytes);
        let long = preview.as_ref().map_or(0, |p| p.width.max(p.height));
        let last = raw_look() == RawLook::Preview && long >= PREVIEW_LEAST;
        // Somebody goes past: developing here is what jammed scrolling through Sony's files, at ~1.4 s each with all workers stuck.
        if last || req.allow_preview {
            if let Some(preview) = preview {
                return preview.finish(req, !last);
            }
        }
        if let Some(img) = self.develop(req, long) {
            return Ok(img);
        }
        // That failed, as it does for cameras that our library doesn't know.
        if let Some(preview) = preview {
            return preview.finish(req, true);
        }
        Err(DecodeError::Corrupt(
            "no decodable embedded preview and demosaic failed".into(),
        ))
    }

    fn name(&self) -> &'static str {
        "raw"
    }
}

impl RawDecoder<'_> {
    /// The picture from the sensor's data. A Mac has an engine of its own for it, which knows the cameras of today and comes closest to their own pictures. Ours is
    /// for the other systems, and for what that one can't read (#250). `long`: the preview's long edge. One that's much smaller isn't the whole picture.
    fn develop(&self, req: &DecodeRequest, long: u32) -> Option<DecodedImage> {
        let whole = |img: &DecodedImage| img.orig_width.max(img.orig_height) >= long / 10 * 9;
        #[cfg(target_os = "macos")]
        if let Some((_, kind)) = KINDS.iter().find(|(ending, _)| *ending == self.0) {
            let img = crate::imageio::develop_raw(req, "RAW", kind).ok();
            if let Some(img) = img.filter(whole) {
                return Some(img);
            }
        }
        develop_ourselves(req).filter(whole)
    }
}

/// A picture that the camera has put in the file, as the sensor lies.
struct Preview {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    /// Which way is up, by what the file says.
    orientation: u32,
}

impl Preview {
    /// `coarse`: a better one can follow.
    fn finish(self, req: &DecodeRequest, coarse: bool) -> Result<DecodedImage, DecodeError> {
        let (w, h) = (self.width, self.height);
        common::finalize_oriented(
            self.rgba,
            w,
            h,
            self.orientation,
            RAW_PREVIEW,
            req.fit,
            coarse,
        )
    }
}

/// Decode the largest embedded JPEG (trying largest-first). `None` if there's no decodable one.
fn largest_preview(bytes: &[u8]) -> Option<Preview> {
    let mut spans = jpeg_spans(bytes);
    spans.sort_by_key(|&(start, end)| std::cmp::Reverse(end - start));
    for (start, end) in spans {
        let jpeg = &bytes[start..end];
        if let Ok((rgba, width, height)) = crate::zune::decode_rgba(jpeg) {
            return Some(Preview {
                rgba,
                width,
                height,
                orientation: orientation(bytes, jpeg),
            });
        }
    }
    None
}

/// Which way is up. Most RAW files are TIFFs, and say it themselves. Canon's `.cr3` is a box of boxes with a TIFF in one of them, and Fuji's `.raf` only has its
/// preview's own word for it. Nobody asked those two, and portraits lay on their side (#250).
fn orientation(bytes: &[u8], jpeg: &[u8]) -> u32 {
    let canon = || {
        let at = bytes.windows(4).take(1 << 20).position(|w| w == b"CMT1")?;
        let size = bytes.get(at.checked_sub(4)?..at)?;
        let size = u32::from_be_bytes(size.try_into().ok()?) as usize;
        common::orientation_said(bytes.get(at + 4..(at - 4).checked_add(size)?)?)
    };
    let said = common::orientation_said(bytes).or_else(canon);
    said.or_else(|| common::orientation_said(jpeg)).unwrap_or(1)
}

/// What Details calls the camera's picture, as it can have far fewer pixels than the file.
pub const RAW_PREVIEW: &str = "RAW preview";

/// The picture from the sensor's data, the same on every system, with rawloader and imagepipe. They know cameras up to about 2018. They turn it upright themselves.
#[doc(hidden)] // for the other systems' pictures on a Mac (`examples/raw_looks.rs`)
pub fn develop_ourselves(req: &DecodeRequest) -> Option<DecodedImage> {
    let (rgba, w, h) = demosaic_full(req.bytes)?;
    common::finalize_oriented(rgba, w, h, 1, "RAW", req.fit, false).ok()
}

/// Full demosaic via rawloader + imagepipe → upright RGBA8 (imagepipe applies
/// orientation). Runs on a large-stack thread: some RAW decoders recurse deeply
/// enough to overflow the default 8 MB stack on certain files (a Nikon D800 NEF
/// does). `None` on any decode error (or, in dev builds, a caught panic).
fn demosaic_full(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let owned = bytes.to_vec();
    std::thread::Builder::new()
        .name("blaze-raw-demosaic".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || -> Option<(Vec<u8>, u32, u32)> {
            let raw = rawloader::decode(&mut std::io::Cursor::new(&owned)).ok()?;
            let mut pipe =
                imagepipe::Pipeline::new_from_source(imagepipe::ImageSource::Raw(raw)).ok()?;
            let lab = &mut pipe.ops.tolab;
            if let Some(matrix) = with_a_white_that_is_white(&lab.xyz_to_cam) {
                lab.cam_to_xyz_normalized = matrix;
            }
            pipe.ops.basecurve.points = CURVE.to_vec();
            let img = pipe.output_8bit(None).ok()?;
            let (w, h) = (img.width as u32, img.height as u32);
            Some((common::rgb_to_rgba(&img.data), w, h))
        })
        .ok()?
        .join()
        .ok()
        .flatten()
}

/// How light a picture gets from dark to bright, where a camera's own one would be. imagepipe's only has the point (0.5, 0.6), and everything was too dark. Rachula
/// fitted this to the pictures of a Sony a7 III (2027-01-01).
const CURVE: [(f32, f32); 9] = [
    (0.1, 0.139),
    (0.2, 0.317),
    (0.3, 0.457),
    (0.4, 0.621),
    (0.5, 0.749),
    (0.6, 0.835),
    (0.7, 0.897),
    (0.8, 0.947),
    (0.9, 0.978),
];

/// From the camera's colours to XYZ, where a white paper stays white. imagepipe 0.5 makes it XYZ (1, 1, 1), and the steps after that take the white of daylight for
/// white, which is (0.95, 1, 1.09). So every grey was pink (Rachula, 2027-01-01). This is how dcraw does it: the way from linear sRGB to the camera, with each row
/// scaled so that white is 1, and that turned around. `None` for a camera with four colours, or without a matrix.
fn with_a_white_that_is_white(xyz_to_cam: &[[f32; 3]; 4]) -> Option<[[f32; 4]; 3]> {
    const SRGB_TO_XYZ: [[f32; 3]; 3] = [
        [0.4124564, 0.3575761, 0.1804375],
        [0.2126729, 0.7151522, 0.0721750],
        [0.0193339, 0.119_192, 0.9503041],
    ];
    if xyz_to_cam[3].iter().any(|v| *v != 0.0) {
        return None;
    }
    let mut cam = [[0.0f32; 3]; 3];
    for (row, from) in cam.iter_mut().zip(xyz_to_cam) {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| from[k] * SRGB_TO_XYZ[k][j]).sum();
        }
        let white: f32 = row.iter().sum();
        if !white.is_normal() {
            return None;
        }
        row.iter_mut().for_each(|cell| *cell /= white);
    }
    let back = inverse(&cam)?;
    let mut out = [[0.0f32; 4]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for j in 0..3 {
            row[j] = (0..3).map(|k| SRGB_TO_XYZ[i][k] * back[k][j]).sum();
        }
    }
    Some(out)
}

fn inverse(m: &[[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let minor = |r: usize, c: usize| {
        let ((a, b), (x, y)) = (((r + 1) % 3, (r + 2) % 3), ((c + 1) % 3, (c + 2) % 3));
        m[a][x] * m[b][y] - m[a][y] * m[b][x]
    };
    let size: f32 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    let mut out = [[0.0f32; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = minor(j, i) / size;
        }
    }
    out.iter().flatten().all(|v| v.is_finite()).then_some(out)
}

/// Byte ranges `[start, end)` of every top-level embedded JPEG. Nested JPEGs
/// (e.g. a thumbnail inside a preview's APP1/EXIF) are skipped because we advance
/// past each JPEG's true end.
fn jpeg_spans(b: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i + 3 < b.len() {
        if b[i] == 0xFF && b[i + 1] == 0xD8 && b[i + 2] == 0xFF {
            if let Some(end) = jpeg_end(b, i) {
                spans.push((i, end));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    spans
}

/// Exclusive end index of the JPEG that starts at `start` (an `FFD8` SOI), found
/// by walking markers and honoring segment lengths. `None` if it runs off the end
/// without a clean EOI.
fn jpeg_end(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 2; // past SOI
    loop {
        // Seek the next marker; markers may be preceded by fill `FF` bytes.
        while i < b.len() && b[i] != 0xFF {
            i += 1;
        }
        while i < b.len() && b[i] == 0xFF {
            i += 1; // skip the FF(s); i now points at the marker code
        }
        let marker = *b.get(i)?;
        i += 1;
        match marker {
            0xD9 => return Some(i),  // EOI
            0x01 | 0xD0..=0xD7 => {} // standalone markers: no length
            0xDA => {
                // SOS: 2-byte header length, then entropy data until a real marker.
                let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
                i = i.checked_add(len)?;
                while i + 1 < b.len() {
                    if b[i] == 0xFF {
                        let n = b[i + 1];
                        // Stuffed FF00 and restart markers stay inside the scan.
                        if n == 0x00 || (0xD0..=0xD7).contains(&n) {
                            i += 2;
                            continue;
                        }
                        break; // real marker — resume the outer loop
                    }
                    i += 1;
                }
            }
            _ => {
                // Segment with a 2-byte big-endian length (includes the 2 bytes).
                let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
                if len < 2 {
                    return None;
                }
                i = i.checked_add(len)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_extensions_recognized() {
        assert!(is_raw_extension("arw"));
        assert!(is_raw_extension("nef"));
        assert!(is_raw_extension("dng"));
        assert!(!is_raw_extension("jpg"));
        assert!(!is_raw_extension("tiff"));
    }

    /// A picture with four colours, one in each quarter, as a JPEG. `up`: what its EXIF says.
    fn picture(width: u32, height: u32, up: Option<u16>) -> Vec<u8> {
        let colour = |x: u32, y: u32| match (x * 2 < width, y * 2 < height) {
            (true, true) => [200, 0, 0],
            (false, true) => [0, 200, 0],
            (true, false) => [0, 0, 200],
            (false, false) => [200, 200, 200],
        };
        let image = image::RgbImage::from_fn(width, height, |x, y| image::Rgb(colour(x, y)));
        let mut jpeg = std::io::Cursor::new(Vec::new());
        let format = image::ImageFormat::Jpeg;
        image.write_to(&mut jpeg, format).unwrap();
        let mut jpeg = jpeg.into_inner();
        if let Some(up) = up {
            let mut app1 = b"Exif\0\0".to_vec();
            app1.extend(tiff(up));
            let size = (app1.len() as u16 + 2).to_be_bytes();
            let segment = [&[0xFF, 0xE1][..], &size, &app1].concat();
            jpeg.splice(2..2, segment);
        }
        jpeg
    }

    /// A TIFF with nothing in it but which way is up.
    fn tiff(up: u16) -> Vec<u8> {
        let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
        tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0]);
        tiff.extend([up as u8, 0, 0, 0, 0, 0, 0, 0]);
        tiff
    }

    fn decode(bytes: &[u8], allow_preview: bool) -> DecodedImage {
        let req = DecodeRequest {
            bytes,
            fit: None,
            allow_preview,
        };
        RawDecoder("arw").decode(&req).unwrap()
    }

    /// The camera's own picture stays as it is, and nothing better is waited for. Only one that's too small to be looked at is no picture (task #459).
    #[test]
    fn the_cameras_picture_is_the_last_word_when_somebody_wants_that() {
        let of = |w, h| [b"made up ".to_vec(), picture(w, h, None)].concat();
        let (small, large, thumb) = (of(1616, 1080), of(4200, 300), of(160, 120));
        for (look, file, passing, parked) in [
            (RawLook::Preview, &small, false, false),
            (RawLook::Developed, &small, true, true), // no library knows this camera, so it's what there is
            (RawLook::Preview, &large, false, false),
            (RawLook::Developed, &large, true, true),
            (RawLook::Preview, &thumb, true, true),
        ] {
            let _look = force_raw_look(look);
            let seen = [true, false].map(|going| decode(file, going).is_preview);
            assert_eq!(seen, [passing, parked], "{look:?}, {} bytes", file.len());
        }
        assert_eq!(decode(&small, false).width, 1616);
    }

    /// Each kind of file says it somewhere else. The red quarter is at the top left of the sensor, and ends up at the top right when the camera was turned.
    #[test]
    fn a_portrait_stands_upright_in_every_kind_of_file() {
        let _look = force_raw_look(RawLook::Preview);
        let (turned, plain) = (picture(1200, 800, Some(6)), picture(1200, 800, None));
        // Most of them: a TIFF from its first byte on.
        let nikon = [tiff(6), plain.clone()].concat();
        // Fuji: nothing but the preview knows it.
        let fuji = [b"FUJIFILMCCD-RAW 0201".to_vec(), turned].concat();
        // Canon since 2018: boxes, with a TIFF in one of them.
        let cmt1 = tiff(6);
        let size = (cmt1.len() as u32 + 8).to_be_bytes();
        let box_ = [&size[..], b"CMT1", &cmt1].concat();
        let canon = [
            b"\0\0\0\x18ftypcrx \0\0\0\x01crx isom".to_vec(),
            box_,
            plain.clone(),
        ]
        .concat();
        for (name, file) in [("nikon", nikon), ("fuji", fuji), ("canon", canon)] {
            let img = decode(&file, false);
            assert_eq!((img.width, img.height), (800, 1200), "{name}");
            let at = |x: u32, y: u32| img.pixels[((y * img.width + x) * 4) as usize];
            assert!(
                at(700, 100) > 150 && at(100, 100) < 90,
                "{name}: red is at the top right"
            );
        }
        let flat = decode(&[b"FUJIFILMCCD-RAW 0201".to_vec(), plain].concat(), false);
        assert_eq!(
            (flat.width, flat.height),
            (1200, 800),
            "nobody said anything"
        );
    }

    /// A grey paper: as much of each colour in the camera, and the white of daylight in XYZ. It was pink.
    #[test]
    fn a_white_paper_is_white() {
        // A Sony a7 III's, and one that's far from it.
        let sony = [
            [0.7374, -0.2389, -0.0551],
            [-0.5435, 1.3162, 0.2519],
            [-0.1006, 0.1795, 0.6552],
        ];
        let other = [[0.9, 0.1, -0.2], [-0.3, 1.1, 0.3], [0.05, -0.1, 0.8]];
        for camera in [sony, other] {
            let all = [camera[0], camera[1], camera[2], [0.0; 3]];
            let matrix = with_a_white_that_is_white(&all).unwrap();
            for (row, white) in matrix.iter().zip([0.95047, 1.0, 1.08883]) {
                let sum: f32 = row.iter().sum();
                assert!((sum - white).abs() < 1e-3, "{sum}, and white is {white}");
            }
        }
        assert!(
            with_a_white_that_is_white(&[[0.0; 3]; 4]).is_none(),
            "no matrix"
        );
        let four = [sony[0], sony[1], sony[2], [0.1, 0.9, 0.1]];
        assert!(with_a_white_that_is_white(&four).is_none(), "four colours");
    }

    #[test]
    fn finds_minimal_jpeg_span() {
        // SOI + APP0(len=2, empty) + SOS(len=2) + entropy 'AB' + EOI, wrapped in noise.
        let jpeg = [
            0xFF, 0xD8, // SOI
            0xFF, 0xE0, 0x00, 0x02, // APP0, length 2 (no payload)
            0xFF, 0xDA, 0x00, 0x02, // SOS, header length 2
            0x41, 0x42, // entropy data
            0xFF, 0xD9, // EOI
        ];
        let mut buf = vec![0x00, 0x11, 0x22];
        buf.extend_from_slice(&jpeg);
        buf.extend_from_slice(&[0x33, 0x44]);
        let spans = jpeg_spans(&buf);
        assert_eq!(spans, vec![(3, 3 + jpeg.len())]);
    }

    #[test]
    fn skips_nested_thumbnail_via_segment_length() {
        // An APP1 segment whose payload *contains* a full FFD8…FFD9 thumbnail must
        // be stepped over by its length, not mistaken for the outer JPEG's end.
        let thumb = [0xFF, 0xD8, 0xFF, 0xD9]; // 4-byte "JPEG" inside the payload
        let app1_len = 2 + thumb.len(); // length field counts itself + payload
        let mut jpeg = vec![0xFF, 0xD8]; // SOI
        jpeg.extend_from_slice(&[0xFF, 0xE1]); // APP1 marker
        jpeg.extend_from_slice(&(app1_len as u16).to_be_bytes());
        jpeg.extend_from_slice(&thumb); // nested thumbnail in the payload
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]); // SOS
        jpeg.extend_from_slice(&[0x10, 0x20]); // entropy
        jpeg.extend_from_slice(&[0xFF, 0xD9]); // outer EOI
        let spans = jpeg_spans(&jpeg);
        assert_eq!(
            spans,
            vec![(0, jpeg.len())],
            "outer JPEG spans the whole buffer"
        );
    }
}
