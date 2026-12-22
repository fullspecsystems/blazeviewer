//! **DWG** (`.dwg`, AutoCAD's own binary drawing format), task #169. acadrust reads it and
//! writes the drawing back out as binary DXF, in RAM, which [`super::read`] then reads like any
//! DXF. So a DWG is drawn by exactly the code that draws the same drawing saved as DXF, and every
//! drawing fix serves both. Binary rather than text: about 40% quicker to write and smaller (2.7
//! times the DWG's size rather than 4.7), and it draws the same to the pixel over LibreDWG's
//! test drawings. It is dropped once read.
//!
//! acadrust is pinned exactly (blaze-decode's Cargo.toml) and re-checked with `spikes/dwg-reader`
//! before a bump. It reads with its own failsafe on (skip a damaged object, keep the rest), as
//! our DXF reader does, under a cap on what a file may decompress to, so a hostile file can't
//! claim gigabytes. Panics are caught by the decode entry points, as for every decoder.
//!
//! DWGs also carry the small picture AutoCAD saved with them (a BMP, or a PNG from 2013 on),
//! which [`preview`] reads straight from the header without parsing the drawing.

use std::io::Cursor;

use acadrust::document::PreviewFormat;
use acadrust::{DwgReadOptions, DwgReader, DxfWriter};

use crate::DecodeError;

/// The largest DWG we will read. DWG is compressed, so this is a larger drawing than the same
/// size of DXF.
const MAX_DWG_BYTES: usize = 128 * 1024 * 1024;

/// The most one DWG may decompress to while it is read: sections and page maps together.
pub(super) const MAX_DECOMPRESSED_BYTES: usize = 1024 * 1024 * 1024;

/// What a DWG says when nothing in it could be read.
const DAMAGED: &str = "the file is damaged: nothing in it could be read";

/// The longest error text kept from acadrust: enough to say what failed, not a page of detail.
const MAX_REASON_CHARS: usize = 160;

/// Whether `bytes` open like a DWG: `AC` and four version digits (`AC1009` is R12, `AC1032`
/// is 2018 and later).
pub(super) fn looks_like_dwg(bytes: &[u8]) -> bool {
    bytes.len() >= 6 && bytes.starts_with(b"AC") && bytes[2..6].iter().all(u8::is_ascii_digit)
}

/// The drawing in `bytes`, as the binary DXF acadrust writes for it, decompressing at most
/// `max_inflate` bytes ([`MAX_DECOMPRESSED_BYTES`] in the app; an OS preview's is smaller, #172).
pub(super) fn to_dxf(bytes: &[u8], max_inflate: usize) -> Result<Vec<u8>, DecodeError> {
    if bytes.len() > MAX_DWG_BYTES {
        return Err(DecodeError::Corrupt("DWG too large".into()));
    }
    if !looks_like_dwg(bytes) {
        return Err(DecodeError::Corrupt("not a DWG drawing".into()));
    }
    let options = DwgReadOptions::failsafe()
        .with_max_decompressed_bytes(max_inflate)
        // Nothing is saved back, so the bytes kept for a byte-exact save are waste, and 3D
        // solids aren't drawn, so their reference points needn't be worked out.
        .without_roundtrip_data()
        .with_deferred_solid_reference_point();
    let read = DwgReader::from_stream_with_options(Cursor::new(bytes), options)
        .read_with_stats()
        .map_err(|e| DecodeError::Corrupt(reason("DWG", &e.to_string())))?;
    // Failsafe reads past damage, so a cut-short or garbled file comes back as an empty drawing
    // with errors counted. Nothing read and something wrong is a damaged file, not an empty one.
    if read.stats.output_entities == 0 && read.stats.recovered_errors > 0 {
        return Err(DecodeError::Corrupt(DAMAGED.into()));
    }
    DxfWriter::new_binary(&read.document)
        .write_to_vec()
        .map_err(|e| DecodeError::Corrupt(reason("DWG to DXF", &e.to_string())))
}

/// `what: why`, with `why` clipped to [`MAX_REASON_CHARS`].
fn reason(what: &str, why: &str) -> String {
    let mut clipped: String = why.chars().take(MAX_REASON_CHARS).collect();
    if clipped.len() < why.len() {
        clipped.push('…');
    }
    format!("{what}: {clipped}")
}

/// The picture AutoCAD saved in the DWG's header, as RGBA: `None` when there is none or it is
/// a Windows metafile (the oldest DWGs), which we don't draw.
pub(super) fn preview(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if !looks_like_dwg(bytes) {
        return None;
    }
    // Every DWG version keeps the preview's file offset at 0x0D, the "preview seeker".
    let seeker = i32::from_le_bytes(bytes.get(0x0D..0x11)?.try_into().ok()?);
    let base = usize::try_from(seeker).ok().filter(|&b| b > 0)?;
    let found = acadrust::io::dwg::preview::parse_preview(bytes.get(base..)?, base as u64)?;
    let img = match found.format {
        PreviewFormat::Png => {
            image::load_from_memory_with_format(&found.data, image::ImageFormat::Png).ok()?
        }
        // A Windows DIB: a BMP without its 14-byte file header.
        PreviewFormat::Bmp => {
            let data = Cursor::new(&found.data);
            let bmp = image::codecs::bmp::BmpDecoder::new_without_file_header(data).ok()?;
            crate::image_backend::check_claim(&bmp).ok()?;
            image::DynamicImage::from_decoder(bmp).ok()?
        }
        PreviewFormat::Wmf => return None,
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    (w > 0 && h > 0).then(|| (rgba.into_raw(), w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_dwg_signature_looks_like_a_dwg() {
        assert!(looks_like_dwg(b"AC1032\0\0"));
        assert!(looks_like_dwg(b"AC1009"));
        for not in [&b"AC10"[..], b"ACAD12", b"  0\nSECTION", b"", b"\x89PNG"] {
            assert!(!looks_like_dwg(not), "{not:?}");
        }
    }

    #[test]
    fn a_damaged_dwg_is_a_clean_error_and_has_no_preview() {
        let mut bytes = b"AC1032".to_vec();
        bytes.extend(std::iter::repeat_n(0xA5, 4096));
        assert_eq!(
            to_dxf(&bytes, MAX_DECOMPRESSED_BYTES),
            Err(DecodeError::Corrupt(DAMAGED.into()))
        );
        assert!(preview(&bytes).is_none());
        assert!(matches!(
            to_dxf(b"hello", MAX_DECOMPRESSED_BYTES),
            Err(DecodeError::Corrupt(_))
        ));
    }

    /// The previews in a corpus of DWGs (`PB_DXF_CORPUS`, searched recursively): size and time
    /// beside the full read, and PNGs of them in `PB_DXF_OUT` if set.
    #[test]
    #[ignore = "needs PB_DXF_CORPUS"]
    fn the_corpus_previews() {
        let Ok(dir) = std::env::var("PB_DXF_CORPUS") else {
            return;
        };
        let out = std::env::var("PB_DXF_OUT").ok();
        let root = std::path::PathBuf::from(&dir);
        let mut files = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dwg")) {
                    files.push(p);
                }
            }
        }
        files.sort();
        let (mut with, mut total) = (0, 0);
        for p in &files {
            let bytes = std::fs::read(p).unwrap();
            let t = std::time::Instant::now();
            let prev = preview(&bytes);
            let ms_prev = t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            let full = super::super::open(&bytes, super::super::Format::Dwg).is_ok();
            let ms_full = t.elapsed().as_secs_f64() * 1000.0;
            let rel = p.strip_prefix(&root).unwrap_or(p).to_string_lossy();
            let name = rel.replace(['/', '\\'], "__");
            total += 1;
            match prev {
                Some((rgba, w, h)) => {
                    with += 1;
                    println!(
                        "{w:4}x{h:<4} {ms_prev:6.2} ms  read+layout {ms_full:7.1} ms {full}  {}k  {name}",
                        bytes.len() / 1024
                    );
                    if let Some(out) = &out {
                        image::RgbaImage::from_raw(w, h, rgba)
                            .unwrap()
                            .save(format!("{out}/{name}.preview.png"))
                            .unwrap();
                    }
                }
                None => println!(
                    "     none {ms_prev:6.2} ms  read+layout {ms_full:7.1} ms {full}  {}k  {name}",
                    bytes.len() / 1024
                ),
            }
        }
        println!("\n{with} of {total} have a preview");
    }

    #[test]
    fn a_long_reason_is_clipped() {
        let long = "x".repeat(1000);
        let r = reason("DWG", &long);
        assert!(r.chars().count() <= MAX_REASON_CHARS + 8, "{}", r.len());
    }
}
