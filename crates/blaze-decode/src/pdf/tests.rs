use super::info::{clean, date, Label};
use super::*;

#[cfg(all(target_os = "linux", feature = "linux-pdf"))]
#[test]
fn linux_discovers_pdfs_and_renders_on_multiple_workers() {
    assert!(crate::is_supported_extension("PDF"));
    assert!(is_pdf("album/preview.PdF"));
    let bytes = Arc::new(include_bytes!("../../tests/fixtures/pages.pdf").to_vec());
    std::thread::scope(|scope| {
        for i in 0..8 {
            let bytes = bytes.clone();
            scope.spawn(move || {
                let doc = Document::open(bytes, None).unwrap();
                assert!(doc
                    .decode(
                        i % doc.page_count(),
                        Some(FitBox {
                            max_width: 600,
                            max_height: 600,
                        })
                    )
                    .is_ok());
                assert!(doc.decode(doc.page_count(), None).is_err());
            });
        }
    });
}

#[test]
fn sizes_respect_paper_orientation_and_budget() {
    assert_eq!(paper_size(612., 792.), "Letter, 8.5 × 11 in");
    assert_eq!(paper_size(842., 595.), "A4, 297 × 210 mm, landscape");
    assert_eq!(paper_size(396., 612.), "5.5 × 8.5 in (140 × 216 mm)");
    assert_eq!(
        fit_size(
            (612., 792.),
            Some(FitBox {
                max_width: 2048,
                max_height: 1584
            })
        )
        .unwrap(),
        (1224, 1584)
    );
    // Export and Copy have no fit box: big enough to read, at any paper size.
    assert_eq!(fit_size((612., 792.), None).unwrap(), (1275, 1650));
    assert_eq!(fit_size((841.89, 595.28), None).unwrap(), (1754, 1240));
    for bad in [0., -1., f64::INFINITY, f64::NAN] {
        assert!(fit_size((bad, 100.), None).is_err());
    }
    let (w, h) = fit_size((100_000., 100_000.), None).unwrap();
    assert!(w as u64 * h as u64 <= crate::MAX_REGION_PIXELS);
}

#[test]
fn uv_starts_at_the_top_and_rotation_is_clockwise() {
    for (rotation, expected) in [
        (0, (100., 60.)),
        (90, (60., 100.)),
        (180, (100., 60.)),
        (-90, (60., 100.)),
    ] {
        let g = Geometry::new([10., 20., 100., 60.], rotation).unwrap();
        assert_eq!(g.size(), expected);
        let r = g.region([0.25, 0., 0.75, 0.5]);
        assert_eq!(
            (r.x, r.y, r.w, r.h),
            (expected.0 / 4., 0., expected.0 / 2., expected.1 / 2.)
        );
    }
}

#[test]
fn render_carries_page_identity_and_upright_region_to_backend() {
    struct Fake;
    impl PdfDoc for Fake {
        fn open(_: Arc<Vec<u8>>, _: Option<&str>) -> Result<Self, PdfError> {
            Ok(Self)
        }
        fn count(&self) -> u32 {
            7
        }
        fn page(&self, _: u32) -> Result<Geometry, PdfError> {
            Geometry::new([10., 20., 100., 60.], 90)
        }
        fn draw(
            &self,
            index: u32,
            _: Geometry,
            src: Rect,
            out: (u32, u32),
        ) -> Result<(Vec<u8>, ColorTransform), PdfError> {
            assert_eq!(index, 5);
            assert_eq!((src.x, src.y, src.w, src.h), (30., 0., 30., 50.));
            assert_eq!(out, (6, 10));
            Ok((vec![255; 6 * 10 * 4], ColorTransform::srgb()))
        }
    }
    let img = render(&Fake, 5, Fake.page(5).unwrap(), [0.5, 0., 1., 0.5], (6, 10)).unwrap();
    assert_eq!(img.pages, Some(7));
    assert!(img.is_well_formed());
}

#[cfg(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", feature = "linux-pdf")
))]
mod native {
    use super::*;
    use crate::{decode_named_bytes, VectorPicture};
    use std::fmt::Write;

    // Small PDF with ink in the top-left quarter of an offset crop, and white paper elsewhere.
    pub(super) fn fixture(rotation: i32) -> Vec<u8> {
        let stream = "1 0 0 rg 10 50 50 30 re f\n";
        let mut s = "%PDF-1.7\n".to_owned();
        let mut offsets = vec![];
        for body in [
            "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >>] >> /Outlines 6 0 R /AcroForm << /Fields [7 0 R] >> /OpenAction << /S /JavaScript /JS (void 0) >> /Names << /EmbeddedFiles << /Names [(a) << >>] >> >> >>".to_string(),
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /CropBox [10 20 110 80] /Rotate {rotation} /Resources << >> /Contents 4 0 R /Annots [7 0 R 9 0 R] >>"),
            format!("<< /Length {} >>\nstream\n{stream}endstream",stream.len()),
            "<< /Title (Test) /Author (A) /CreationDate (D:20260101120000Z) >>".into(),
            "<< /Type /Outlines /First 10 0 R /Last 10 0 R /Count 1 >>".into(),
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (Test) /V (Filled) /Rect [70 30 90 40] /AP << /N 8 0 R >> >>".into(),
            "<< /Type /XObject /Subtype /Form /Resources << >> /BBox [0 0 20 10] /Length 24 >>\nstream\n0 0 1 rg 0 0 20 10 re f\nendstream".into(),
            "<< /Type /Annot /Subtype /Stamp /Rect [70 50 90 60] /AP << /N 8 0 R >> >>".into(),
            "<< /Title (Here) /Parent 6 0 R /Dest [3 0 R /Fit] >>".into(),
        ] {
            offsets.push(s.len());
            writeln!(s,"{} 0 obj\n{body}\nendobj",offsets.len()).unwrap();
        }
        let pos = s.len();
        writeln!(s, "xref\n0 {}\n0000000000 65535 f ", offsets.len() + 1).unwrap();
        for off in &offsets {
            writeln!(s, "{off:010} 00000 n ").unwrap();
        }
        writeln!(
            s,
            "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{pos}\n%%EOF",
            offsets.len() + 1
        )
        .unwrap();
        s.into_bytes()
    }

    #[test]
    fn crop_rotation_white_paper_and_zoom() {
        for (rot, ink) in [(0, 0), (90, 1), (180, 3), (270, 2)] {
            let bytes = fixture(rot);
            let img = decode_named_bytes(
                "a.PDF",
                &bytes,
                Some(FitBox {
                    max_width: 400,
                    max_height: 400,
                }),
                false,
            )
            .unwrap();
            assert_eq!(img.pages, Some(1));
            assert_eq!(img.codec, "PDF");
            assert_eq!(
                (img.width, img.height),
                if rot % 180 == 0 {
                    (400, 240)
                } else {
                    (240, 400)
                }
            );
            assert_eq!(img.color.enabled, cfg!(target_os = "macos"));
            let vector = VectorPicture::open("a.pdf", &bytes).unwrap();
            for i in 0..4 {
                let (x, y) = ((i % 2) as f32 * 0.5, (i / 2) as f32 * 0.5);
                let q = vector
                    .render_region((img.width, img.height), [x, y, x + 0.5, y + 0.5], (80, 60))
                    .unwrap();
                // Sample near each outside corner, clear of the widget and stamp.
                let (u, v) = (
                    if x == 0. { 0.1 } else { 0.9 },
                    if y == 0. { 0.1 } else { 0.9 },
                );
                for (im, u, v) in [(&img, x + 0.5 * u, y + 0.5 * v), (&q, u, v)] {
                    let off = 4
                        * ((v * im.height as f32) as usize * im.width as usize
                            + (u * im.width as f32) as usize);
                    let pixel = &im.pixels[off..off + 4];
                    if i == ink {
                        assert!(
                            pixel[0] > 200 && pixel[1] < 95 && pixel[3] == 255,
                            "{rot} {i} {pixel:?}"
                        );
                    } else {
                        assert_eq!(pixel, [255; 4], "{rot} {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_face_is_page_one_and_protected_documents_are_notes() {
        let bytes = include_bytes!("../../tests/fixtures/pages.pdf");
        let img = decode_named_bytes("inside.pdf", bytes, None, true).unwrap();
        assert_eq!((img.width, img.height, img.pages), (1275, 1650, Some(3)));
        assert!(img.pixels[4 * (1275 * 208 + 208)] > 200);
        let exported = crate::decode_named_bytes_for_export("inside.pdf", bytes).unwrap();
        assert_eq!((exported.width, exported.height), (1275, 1650));
        let locked = include_bytes!("../../tests/fixtures/locked.pdf");
        assert!(matches!(
            decode_named_bytes("a.pdf", locked, None, false),
            Err(DecodeError::NothingToShow(_))
        ));
        assert!(decode_named_bytes(
            "a.pdf",
            include_bytes!("../../tests/fixtures/owner.pdf"),
            None,
            false
        )
        .is_ok());
        for bad in [b"junk".as_slice(), &bytes[..48], b""] {
            assert!(decode_named_bytes("bad.pdf", bad, None, false).is_err());
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn native_renderer_opens_aes256_revision_six() {
        let locked = Arc::new(include_bytes!("../../tests/fixtures/aes256-locked.pdf").to_vec());
        let owner = Arc::new(include_bytes!("../../tests/fixtures/aes256-owner.pdf").to_vec());
        assert_eq!(
            Document::open(locked.clone(), None).err(),
            Some(PdfError::Locked)
        );
        for (bytes, password) in [(locked, Some("blaze")), (owner, None)] {
            let doc = Document::open(bytes, password).unwrap();
            assert!(doc.decode(0, None).is_ok());
        }
    }

    const AES_LOCKED: &[u8] = include_bytes!("../../tests/fixtures/aes256-locked.pdf");
    const AES_OWNER: &[u8] = include_bytes!("../../tests/fixtures/aes256-owner.pdf");

    /// Windows refuses AES-256 revision 6, even when no password is needed, so those documents
    /// are decrypted in memory first. Every page must come out as the plain document's does.
    #[cfg(windows)]
    #[test]
    fn aes_256_opens_with_its_password_and_draws_like_the_plain_document() {
        let shared = |b: &[u8]| Arc::new(b.to_vec());
        let plain = Document::open(
            shared(include_bytes!("../../tests/fixtures/pages.pdf")),
            None,
        )
        .unwrap();
        assert!(plain.decrypted().is_none(), "Windows read it itself");
        for wrong in [None, Some(""), Some("Blaze")] {
            let opened = Document::open(shared(AES_LOCKED), wrong);
            assert_eq!(opened.err(), Some(PdfError::Locked), "{wrong:?}");
        }
        for (bytes, password) in [(AES_LOCKED, Some("blaze")), (AES_OWNER, None)] {
            let doc = Document::open(shared(bytes), password).unwrap();
            // What a deck of its pages draws from, with no password and no second decryption.
            let copy = Document::open(doc.decrypted().unwrap(), None).unwrap();
            assert!(copy.decrypted().is_none());
            assert_eq!(copy.page_count(), plain.page_count());
            for i in 0..plain.page_count() {
                let want = plain.decode(i, None).unwrap().pixels;
                assert!(doc.decode(i, None).unwrap().pixels == want, "page {i}");
                assert!(copy.decode(i, None).unwrap().pixels == want, "page {i}");
            }
        }
    }

    /// Encryption nobody here can read (a certificate's, say) must not read as damage, nor as a
    /// locked note whose password prompt could never succeed.
    #[cfg(windows)]
    #[test]
    fn unreadable_encryption_is_neither_damage_nor_a_password_prompt() {
        for bytes in [AES_LOCKED, AES_OWNER] {
            let mut bytes = bytes.to_vec();
            let at = bytes.windows(9).position(|w| w == b"/Standard").unwrap();
            bytes[at..at + 9].copy_from_slice(b"/SomeCert");
            for password in [None, Some("blaze")] {
                let opened = Document::open(Arc::new(bytes.clone()), password);
                assert_eq!(opened.err(), Some(PdfError::Encryption), "{password:?}");
            }
        }
        let shown = DecodeError::from(PdfError::Encryption);
        assert!(matches!(shown, DecodeError::Corrupt(why) if why.contains("encryption")));
    }

    /// Loops and bottomless nesting end, on a worker's small stack, and keep what could be read.
    #[cfg(windows)]
    #[test]
    fn looping_and_bottomless_objects_are_bounded() {
        let plain = String::from_utf8(fixture(0)).unwrap();
        let deep = format!("/Title {}{}", "[".repeat(50_000), "]".repeat(50_000));
        for (from, to) in [
            ("/Title (Test)", deep.as_str()),
            ("<< /Names [(a) << >>] >>", "1 0 R"),
            ("<< /Nums [0 << /S /r >>] >>", "<< /Kids [1 0 R 1 0 R] >>"),
            ("/Kids [3 0 R]", "/Kids [2 0 R 3 0 R]"),
            ("/Annots [7 0 R 9 0 R]", "/Annots 3 0 R"),
        ] {
            assert!(plain.contains(from), "{from}");
            // The offsets no longer match, so this also covers rebuilding a damaged table.
            let bytes = plain.replace(from, to).into_bytes();
            std::thread::spawn(move || {
                let _ = objects::page_index(&bytes, None);
                let _ = objects::info(&bytes, None);
                let _ = objects::decrypt(&bytes, None);
            })
            .join()
            .unwrap();
        }
        // A name tree that points back at itself counts its files once.
        let looped = plain.replace(
            "<< /Names [(a) << >>] >>",
            "<< /Names [(a) << >>] /Kids [1 0 R 6 0 R 1 0 R] >>",
        );
        assert_eq!(objects::info(looped.as_bytes(), None).attachments, 1);
    }

    /// The facts come from the file as it is on disk, not from its decrypted copy.
    #[test]
    fn security_is_the_original_documents() {
        let security = |bytes: &[u8], password| {
            let doc = Document::open(Arc::new(bytes.to_vec()), password).unwrap();
            let rows = doc.details(0, true, password).unwrap();
            let row = rows.into_iter().find(|(k, _)| k == "Security");
            row.unwrap().1
        };
        assert_eq!(security(AES_LOCKED, Some("blaze")), "Password to open");
        assert_eq!(security(AES_OWNER, None), "None");
        // AES-128 fixtures restrict copying, with and without an opening password.
        let aes128 = include_bytes!("../../tests/fixtures/locked.pdf");
        assert_eq!(
            security(aes128, Some("blaze")),
            "Password to open, Copying restricted"
        );
        assert_eq!(
            security(include_bytes!("../../tests/fixtures/owner.pdf"), None),
            "Copying restricted"
        );
    }
}

#[test]
fn labels_dates_and_untrusted_text_are_bounded() {
    let labels = Labels(vec![
        Label {
            start: 0,
            style: b'r',
            prefix: String::new(),
            first: 1,
        },
        Label {
            start: 3,
            style: b'A',
            prefix: "A-".into(),
            first: 26,
        },
    ]);
    assert_eq!(labels.get(2).as_deref(), Some("iii"));
    assert_eq!(labels.get(4).as_deref(), Some("A-AA"));
    assert_eq!(clean("A\0B\u{202e}C"), "ABC");
    assert_eq!(clean(&"🍏".repeat(1200)).chars().count(), 1000);
    assert_eq!(date("D:20260304110000-07'00'"), date("D:20260304180000Z"));
    assert!(date("D:20260304180000Z").is_some());
    assert_eq!(
        date("D:20260304110000").as_deref(),
        Some("2026-03-04 11:00:00")
    );
    assert_eq!(date("D:20260230"), None);
    assert_eq!(date("D:🐕"), None);
}

#[cfg(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", feature = "linux-pdf")
))]
#[test]
fn document_metadata_and_annotation_appearances() {
    let doc = Document::open(Arc::new(native::fixture(0)), None).unwrap();
    let fields = doc.details(0, true, None).unwrap();
    let field = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap()
    };
    assert_eq!(field("Title"), "Test");
    assert_eq!(field("Author"), "A");
    assert_eq!(field("PDF version"), "1.7");
    assert_eq!(field("Security"), "None");
    for word in [
        "Bookmarks",
        "form fields",
        "1 attachment",
        "JavaScript",
        "comments",
    ] {
        assert!(field("Contains").contains(word), "{fields:?}");
    }
    let index = doc.page_index(None);
    assert_eq!(index.labels.get(0).as_deref(), Some("i"));
    #[cfg(any(windows, target_os = "linux"))]
    assert_eq!(
        doc.page_details(0, index.fields.as_ref().unwrap()).unwrap(),
        fields
    );
    let points = FitBox {
        max_width: 100,
        max_height: 60,
    };
    let img = doc.decode(0, Some(points)).unwrap();
    for (name, row) in [("stamp", 25), ("filled widget", 45)] {
        #[cfg(not(target_os = "macos"))]
        let i = 4 * (row * 100 + 70);
        #[cfg(target_os = "linux")]
        assert_eq!(
            &img.pixels[i..i + 4],
            &[0, 0, 255, 255],
            "{name} appearance"
        );
        #[cfg(target_os = "macos")]
        // PDFKit can draw the field text across the middle of its background.
        assert_blue_appearance(&img.pixels, 100, 70, row, name);
        #[cfg(windows)]
        eprintln!("{name} appearance pixel {:?}", &img.pixels[i..i + 4]);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_field_without_an_appearance_can_still_show_its_saved_value() {
    // Keep the byte offsets of the original xref, but remove both /AP entries.
    let key = "/AP << /N 8 0 R >>";
    let pdf = String::from_utf8(native::fixture(0))
        .unwrap()
        .replace(key, &" ".repeat(key.len()));
    let doc = Document::open(Arc::new(pdf.into_bytes()), None).unwrap();
    let img = doc
        .decode(
            0,
            Some(FitBox {
                max_width: 400,
                max_height: 240,
            }),
        )
        .unwrap();
    let ink = (160..200)
        .flat_map(|y| (240..320).map(move |x| 4 * (y * 400 + x)))
        .filter(|&i| img.pixels[i] < 150)
        .count();
    assert!(ink > 15, "missing field value ({ink} dark pixels)");
}

#[cfg(target_os = "macos")]
fn assert_blue_appearance(pixels: &[u8], width: usize, x: usize, y: usize, name: &str) {
    // Look around the sample, not in the rest of the page. The stamp and
    // widget are ten points apart even at the smallest tested scale.
    let blue = (y - 4..=y + 4).any(|row| {
        (x - 8..=x + 8).any(|col| {
            let i = 4 * (row * width + col);
            pixels[i + 2] > 175 && pixels[i] < 64 && pixels[i + 1] < 64
        })
    });
    assert!(blue, "missing {name}");
}

#[cfg(any(target_os = "macos", all(target_os = "linux", feature = "linux-pdf")))]
#[test]
fn form_appearance_follows_the_cropped_page_into_a_zoomed_tile() {
    for (rotation, x, y) in [
        (0, 0.7, 0.75),
        (90, 0.25, 0.7),
        (180, 0.3, 0.25),
        (270, 0.75, 0.3),
    ] {
        let v = crate::VectorPicture::open("form.pdf", &native::fixture(rotation)).unwrap();
        let tile = v
            .render_region((400, 400), [x - 0.2, y - 0.2, x + 0.2, y + 0.2], (160, 100))
            .unwrap();
        #[cfg(target_os = "macos")]
        assert_blue_appearance(
            &tile.pixels,
            160,
            80,
            50,
            &format!("widget rotated {rotation}"),
        );
        #[cfg(target_os = "linux")]
        let center = 4 * (50 * 160 + 80);
        #[cfg(target_os = "linux")]
        assert_eq!(
            &tile.pixels[center..center + 4],
            &[0, 0, 255, 255],
            "rotation {rotation}"
        );
    }
}

/// PB_PDF_CORPUS=<folder> cargo test --release -p blaze-decode --lib pdf_corpus -- --ignored --nocapture
#[cfg(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", feature = "linux-pdf")
))]
#[test]
#[ignore = "requires PB_PDF_CORPUS"]
fn pdf_corpus() {
    let root = std::env::var_os("PB_PDF_CORPUS").expect("set PB_PDF_CORPUS");
    let mut timings = [Vec::new(), Vec::new(), Vec::new()];
    let mut docs = 0;
    let mut failures = 0;
    let mut titled = 0;
    let fits = [(1024, 1024), (3840, 2160), (7680, 3840)];
    for entry in std::fs::read_dir(root).unwrap().flatten() {
        if !is_pdf(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let bytes = Arc::new(std::fs::read(entry.path()).unwrap());
        let Ok(doc) = Document::open(bytes.clone(), None) else {
            failures += 1;
            continue;
        };
        docs += 1;
        if doc
            .details(0, true, None)
            .unwrap()
            .iter()
            .any(|(k, _)| k == "Title")
        {
            titled += 1;
        }
        for i in 0..doc.page_count() {
            for (j, (max_width, max_height)) in fits.iter().copied().enumerate() {
                // Production opens a fresh native document for each worker request.
                let start = std::time::Instant::now();
                let d = Document::open(bytes.clone(), None).unwrap();
                let img = d
                    .decode(
                        i,
                        Some(FitBox {
                            max_width,
                            max_height,
                        }),
                    )
                    .unwrap();
                assert!(img.is_well_formed());
                timings[j].push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
    }
    assert!(docs > 0);
    eprintln!("PDF documents {docs}, titled {titled}, skipped {failures}");
    for (mut samples, (w, h)) in timings.into_iter().zip(fits) {
        samples.sort_by(f64::total_cmp);
        let p = |pct: usize| samples[(samples.len() * pct).div_ceil(100) - 1];
        eprintln!(
            "{w}×{h} pages {} open+draw ms p50 {:.2} p95 {:.2} p99 {:.2}",
            samples.len(),
            p(50),
            p(95),
            p(99)
        );
    }
}
