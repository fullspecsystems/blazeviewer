//! Previews read from a path, for an OS file-preview surface (task #172: the macOS Quick Look
//! extension): a comic's first page, and a video's poster frame with the facts the Details
//! panel shows. The formats read whole from bytes are `pb_decode::preview`'s; these live here
//! because they need the archive readers (`pb-source`) and the Details rows (`tracks`), which
//! `pb-decode` can't reach. Plan: `.taskmaster/docs/quicklook-plan.md`.
//!
//! The same rules as `pb_decode::preview`: an allow-list dispatched by format id, preview-sized
//! limits, fixed content-free errors, and nothing written. Archives are read entry by entry in
//! RAM, never extracted; a page is decoded only if its extension is a page extension, so the
//! OpenSCAD runner and the model readers are out of reach whatever an archive holds.

use std::path::Path;

use pb_decode::preview::{self, PreviewError, PreviewFormat, PreviewImage, PreviewLimits};
use pb_source::{ItemSource, OpenError, RarSource, ZipDirectory, ZipSource};

/// The most a CBR's solid groups may decompress into RAM before its first page can be read.
/// Solid RAR has no random access, so a big solid comic is refused rather than unpacked whole.
pub const COMIC_RAR_BUDGET: u64 = 192 << 20;

/// The most entries a comic ZIP's directory may list: past this it isn't plausibly a comic,
/// and the zip crate would read the whole directory into RAM before any page limit applies.
const COMIC_MAX_ENTRIES: u64 = 10_000;

/// The longest a comic ZIP's directory may be, in bytes (10,000 entries with long names).
const COMIC_MAX_DIRECTORY: u64 = 4 << 20;

/// How many pages are tried, in order, before a comic is called unreadable.
const PAGES_TRIED: usize = 3;

/// How long a video's poster may take, opening the file included, before it settles for the
/// best frame so far.
pub const VIDEO_POSTER_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);

/// How long reading a video's facts may take, opening the file included (a normal file takes a
/// few milliseconds). With the poster, a video preview is bounded at about 4 s.
pub const VIDEO_FACTS_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

/// Draw `path`, a file of a path-read `format`, to fit the limits' box.
pub fn render_file(
    format: PreviewFormat,
    path: &Path,
    limits: &PreviewLimits,
) -> Result<PreviewImage, PreviewError> {
    match format {
        PreviewFormat::ComicZip => comic_zip(path, limits),
        PreviewFormat::ComicRar => comic_rar(path, limits),
        PreviewFormat::Video => video_poster(path, limits),
        _ => Err(PreviewError::Unreadable),
    }
}

fn comic_zip(path: &Path, limits: &PreviewLimits) -> Result<PreviewImage, PreviewError> {
    // Measure the directory from its end record before the zip crate reads it whole.
    let mut file = std::fs::File::open(path).map_err(|_| PreviewError::Unreadable)?;
    let dir = pb_source::zip_directory(&mut file).ok_or(PreviewError::Unreadable)?;
    if !directory_fits(dir) {
        return Err(PreviewError::TooLarge);
    }
    drop(file);
    let src = ZipSource::open(path, None, preview::is_page_extension).map_err(open_error)?;
    if src.needs_password() {
        return Err(PreviewError::Unreadable);
    }
    first_page(&src, limits)
}

fn directory_fits(dir: ZipDirectory) -> bool {
    dir.entries <= COMIC_MAX_ENTRIES && dir.bytes <= COMIC_MAX_DIRECTORY
}

fn comic_rar(path: &Path, limits: &PreviewLimits) -> Result<PreviewImage, PreviewError> {
    // The preview's own limits: entries, names and solid decompression held well under the
    // app's, so a hostile archive is refused instead of worked through.
    let src = RarSource::open_for_preview(path, preview::is_page_extension, COMIC_RAR_BUDGET)
        .map_err(open_error)?;
    first_page(&src, limits)
}

/// The first page that draws, in natural order (`p2` before `p10`, as a reader counts pages),
/// skipping macOS's AppleDouble litter (`__MACOSX/`, `._name.jpg`), which carries page
/// extensions but holds no picture. A page that can't be read is skipped (it may not be a
/// picture at all); one that is too large ends the search, because it is still the cover.
fn first_page(src: &dyn ItemSource, limits: &PreviewLimits) -> Result<PreviewImage, PreviewError> {
    let mut last = PreviewError::Empty;
    let mut pages: Vec<usize> = (0..src.len())
        .filter(|&i| !is_apple_double(src.name(i)))
        .collect();
    pages.sort_by(|&a, &b| natural_cmp(src.name(a), src.name(b)));
    for i in pages.into_iter().take(PAGES_TRIED) {
        if src
            .size_hint(i)
            .is_some_and(|n| n > limits.max_input_bytes as u64)
        {
            return Err(PreviewError::TooLarge);
        }
        let bytes = match src.bytes(i) {
            Ok(b) => b,
            Err(_) => {
                last = PreviewError::Unreadable;
                continue;
            }
        };
        match preview::render_page(src.name(i), &bytes, limits) {
            Ok(img) => return Ok(img),
            Err(PreviewError::TooLarge) => return Err(PreviewError::TooLarge),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Natural order: runs of digits compare by value, everything else case-insensitively, so
/// `p2` < `p10` and `Page 9` < `page 10`. Equal values with different zero padding fall back to
/// the plain comparison, which keeps the order total.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (m, n) = (run(&mut x), run(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let by_value = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if by_value != Ordering::Equal {
                    return by_value;
                }
            }
            (Some(c), Some(d)) => {
                let by_char = c.to_lowercase().cmp(d.to_lowercase());
                if by_char != Ordering::Equal {
                    return by_char;
                }
                x.next();
                y.next();
            }
        }
    }
}

fn is_apple_double(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    name.starts_with("__MACOSX/") || name.contains("/__MACOSX/") || base.starts_with("._")
}

fn open_error(e: OpenError) -> PreviewError {
    match e {
        OpenError::TooLarge { .. } | OpenError::OutOfMemory => PreviewError::TooLarge,
        _ => PreviewError::Unreadable,
    }
}

#[cfg(feature = "ffvideo")]
fn video_poster(path: &Path, limits: &PreviewLimits) -> Result<PreviewImage, PreviewError> {
    let input = pb_decode::VideoInput::Path(path.to_path_buf());
    let fit = pb_decode::FitBox {
        max_width: limits.max_width.max(1),
        max_height: limits.max_height.max(1),
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let img =
        pb_decode::ff_decode_video_poster_within(&input, Some(fit), &cancel, VIDEO_POSTER_BUDGET)
            .map_err(preview::error_for)?;
    preview::from_decoded(img, limits)
}

#[cfg(not(feature = "ffvideo"))]
fn video_poster(_path: &Path, _limits: &PreviewLimits) -> Result<PreviewImage, PreviewError> {
    Err(PreviewError::Unreadable)
}

/// One line of a video preview's facts: a section heading or a label and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactRow {
    Heading(String),
    Pair(String, String),
}

/// What a video preview shows beside its poster: the Details panel's rows for the file
/// (duration, size, codec, frame rate, Dolby Vision, then the audio and subtitle tracks).
/// Empty when FFmpeg can't read the container, or in a build without it.
#[cfg(feature = "ffvideo")]
pub fn video_facts(path: &Path) -> Vec<FactRow> {
    let input = pb_decode::VideoInput::Path(path.to_path_buf());
    let Ok(probe) = pb_decode::ff_probe_video_details_within(&input, 0, VIDEO_FACTS_BUDGET) else {
        return Vec::new();
    };
    let info = &probe.video;
    let mut rows = Vec::new();
    let mut pair = |l: &str, v: String| rows.push(FactRow::Pair(l.to_string(), v));
    if let Some(d) = info.duration {
        pair("Duration", crate::video::format_video_duration(d));
    }
    let (w, h) = if info.rotation % 180 == 90 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    if w > 0 && h > 0 {
        pair("Dimensions", format!("{w} × {h}"));
    }
    pair("Video codec", info.codec.to_string());
    if info.fps > 0.0 {
        pair("Frame rate", format!("{:.2} fps", info.fps));
    }
    if let Some(dovi) = info.dovi {
        pair("Dolby Vision", crate::media_details::dovi_row_value(&dovi));
    }
    for row in crate::tracks::track_rows(&probe.tracks, Some(info.has_audio)) {
        match row {
            crate::panels::DetailRow::Span { text, .. } => rows.push(FactRow::Heading(text)),
            crate::panels::DetailRow::Pair { label, value } => {
                rows.push(FactRow::Pair(label, value))
            }
            _ => {}
        }
    }
    rows
}

#[cfg(not(feature = "ffvideo"))]
pub fn video_facts(_path: &Path) -> Vec<FactRow> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn limits() -> PreviewLimits {
        PreviewLimits::for_size(64, 64)
    }

    /// A solid blue `w` x `h` PNG.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&[0, 0, 255, 255].repeat((w * h) as usize))
                .unwrap();
        }
        out
    }

    /// A fresh scratch directory, removed when dropped.
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new() -> Scratch {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let d = std::env::temp_dir().join(format!(
                "pb-file-preview-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A ZIP of `(name, bytes)` entries, written into a fresh scratch directory.
    fn zip_file(entries: &[(&str, Vec<u8>)]) -> (Scratch, std::path::PathBuf) {
        let dir = Scratch::new();
        let path = dir.path().join("book.cbz");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for (n, d) in entries {
            z.start_file(*n, o).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
        (dir, path)
    }

    #[test]
    fn a_cbz_shows_its_first_page() {
        let (_d, path) = zip_file(&[("p02.png", png(4, 4)), ("p01.png", png(8, 2))]);
        let img = render_file(PreviewFormat::ComicZip, &path, &limits()).expect("a page");
        assert_eq!(
            (img.width, img.height),
            (8, 2),
            "p01, by name, not by position"
        );
    }

    #[test]
    fn pages_come_in_natural_order() {
        let (_d, path) = zip_file(&[
            ("book/p10.png", png(10, 1)),
            ("book/p11.png", png(11, 1)),
            ("book/p2.png", png(2, 1)),
        ]);
        let img = render_file(PreviewFormat::ComicZip, &path, &limits()).expect("a page");
        assert_eq!(img.width, 2, "p2, not p10");
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("p2", "p10"), Less);
        assert_eq!(natural_cmp("Page 9", "page 10"), Less);
        assert_eq!(natural_cmp("a", "a1"), Less);
        assert_eq!(
            natural_cmp("x01", "x1"),
            "x01".cmp("x1"),
            "total: padding breaks the tie"
        );
        assert_eq!(natural_cmp("b", "B"), "b".cmp("B"));
    }

    #[test]
    fn a_cbz_never_treats_a_design_or_text_as_a_page() {
        // The .scad and the .txt sort first; neither is ever decoded (no OpenSCAD run).
        let (_d, path) = zip_file(&[
            ("a.scad", b"cube(1);".to_vec()),
            ("b.txt", b"notes".to_vec()),
            ("c.png", png(3, 5)),
        ]);
        let img = render_file(PreviewFormat::ComicZip, &path, &limits()).expect("the png");
        assert_eq!((img.width, img.height), (3, 5));
    }

    #[test]
    fn apple_double_litter_is_skipped() {
        let (_d, path) = zip_file(&[
            ("__MACOSX/book/._01.png", b"\0\x05\x16\x07junk".to_vec()),
            ("book/._00.png", b"\0\x05\x16\x07junk".to_vec()),
            ("book/01.png", png(6, 1)),
        ]);
        let img = render_file(PreviewFormat::ComicZip, &path, &limits()).expect("the real page");
        assert_eq!((img.width, img.height), (6, 1));
        assert!(is_apple_double("__MACOSX/x/._a.jpg") && is_apple_double("x/._a.jpg"));
        assert!(!is_apple_double("x/a.jpg"));
    }

    #[test]
    fn a_cbz_without_pages_is_empty_and_junk_is_unreadable() {
        let (_d, path) = zip_file(&[("readme.txt", b"hi".to_vec())]);
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &path, &limits()),
            Err(PreviewError::Empty)
        );
        let (_d2, bad) = zip_file(&[("01.jpg", b"not a jpeg".to_vec())]);
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &bad, &limits()),
            Err(PreviewError::Unreadable)
        );
        let dir = Scratch::new();
        let garbage = dir.path().join("x.cbz");
        std::fs::write(&garbage, b"PK\x03\x04 not really").unwrap();
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &garbage, &limits()),
            Err(PreviewError::Unreadable)
        );
    }

    #[test]
    fn a_comic_zip_is_measured_before_its_directory_is_read() {
        // The zip crate reads the whole central directory into RAM, so a preview refuses one
        // too big to be a comic from the end record first (task #172 review).
        use pb_source::ZipDirectory;
        assert!(directory_fits(ZipDirectory {
            entries: 500,
            bytes: 40_000
        }));
        assert!(!directory_fits(ZipDirectory {
            entries: COMIC_MAX_ENTRIES + 1,
            bytes: 1
        }));
        assert!(!directory_fits(ZipDirectory {
            entries: 1,
            bytes: COMIC_MAX_DIRECTORY + 1
        }));
        // No end record at all: refused before the zip crate sees it.
        let dir = Scratch::new();
        let path = dir.path().join("book.cbz");
        std::fs::write(&path, b"PK\x03\x04 and nothing else").unwrap();
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &path, &limits()),
            Err(PreviewError::Unreadable)
        );
    }

    #[test]
    fn a_too_large_cover_is_not_replaced_by_page_two() {
        // Skipping on is for entries that aren't pictures; a cover that is merely too big is
        // still the cover, and page 2 under its name would mislead.
        let (_d, path) = zip_file(&[("001.png", png(8, 8)), ("002.png", png(2, 2))]);
        let mut l = limits();
        l.max_pixels = 10;
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &path, &l),
            Err(PreviewError::TooLarge)
        );
    }

    #[test]
    fn an_oversized_page_is_too_large() {
        let (_d, path) = zip_file(&[("01.png", png(8, 8))]);
        let mut l = limits();
        l.max_pixels = 10;
        assert_eq!(
            render_file(PreviewFormat::ComicZip, &path, &l),
            Err(PreviewError::TooLarge)
        );
    }

    #[test]
    fn a_cbr_shows_its_first_real_page_in_rar4_and_rar5_solid_or_not() {
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../pb-source/tests/fixtures/rar"
        ));
        let page = |f: &str| render_file(PreviewFormat::ComicRar, &dir.join(f), &limits());
        // Real pictures (photo.jpg, gradient.bmp): RAR4 plain, solid, filtered; RAR5 solid with
        // the Delta filter, where the made-up a.jpg sorts first, fails to decode, and the next
        // page is tried.
        for f in [
            "rar4_lz_nonsolid.rar",
            "rar4_lz_solid.rar",
            "rar4_filter_delta.rar",
            "delta_solid.rar",
        ] {
            let img = page(f).unwrap_or_else(|e| panic!("{f}: {e:?}"));
            assert!(img.width > 0 && img.height > 0, "{f}");
        }
        // pb-source's RAR5 fixtures hold made-up bytes under picture names: nothing draws.
        for f in ["lz_nonsolid.rar", "lz_solid.rar", "store_nonsolid.rar"] {
            assert_eq!(page(f), Err(PreviewError::Unreadable), "{f}");
        }
        // Password protected, per file or whole header: no preview, never a prompt.
        for f in [
            "encrypted.rar",
            "encrypted_solid.rar",
            "hdr_encrypted.rar",
            "rar4_encrypted.rar",
        ] {
            assert_eq!(page(f), Err(PreviewError::Unreadable), "{f}");
        }
        // Text only.
        for f in ["rar4_ppmd.rar", "rar4_unicode.rar"] {
            assert_eq!(page(f), Err(PreviewError::Empty), "{f}");
        }
    }

    #[test]
    fn only_path_formats_are_drawn_here() {
        let (_d, path) = zip_file(&[("01.png", png(2, 2))]);
        assert_eq!(
            render_file(PreviewFormat::Qoi, &path, &limits()),
            Err(PreviewError::Unreadable)
        );
    }

    #[cfg(feature = "ffvideo")]
    #[test]
    fn a_video_shows_a_poster_and_its_details() {
        let mkv = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../pb-decode/tests/fixtures/video/multitrack.mkv"
        );
        let img = render_file(
            PreviewFormat::Video,
            Path::new(mkv),
            &PreviewLimits::for_size(320, 240),
        )
        .expect("a poster");
        assert!(img.width <= 320 && img.height <= 240 && img.width > 0);
        let facts = video_facts(Path::new(mkv));
        assert!(
            facts
                .iter()
                .any(|r| matches!(r, FactRow::Pair(l, _) if l == "Video codec")),
            "{facts:?}"
        );
        assert!(
            facts
                .iter()
                .any(|r| matches!(r, FactRow::Heading(h) if h.starts_with("Audio"))),
            "{facts:?}"
        );
    }

    #[test]
    fn a_missing_or_broken_video_is_a_fixed_error() {
        let dir = Scratch::new();
        let junk = dir.path().join("x.mkv");
        std::fs::write(&junk, b"\x1a\x45\xdf\xa3 not much of a matroska").unwrap();
        for p in [junk.as_path(), Path::new("/nonexistent/x.mkv")] {
            assert!(matches!(
                render_file(PreviewFormat::Video, p, &limits()),
                Err(PreviewError::Unreadable | PreviewError::Empty)
            ));
            assert!(video_facts(p).is_empty());
        }
    }
}
