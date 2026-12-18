//! What reading a hostile PDF's text really allocates (task #182): a counting allocator measures
//! each read's peak heap, which the reader's own meter can't see. Each case is built to make the
//! reader allocate far past its budget if a safeguard failed. The cases run one after another in
//! one test, so their peaks don't mix.
#![cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        if new > layout.size() {
            let now = NOW.fetch_add(new - layout.size(), Ordering::Relaxed) + new - layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        } else {
            NOW.fetch_sub(layout.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// The budget is 384 MiB; vectors double, so a read may hold somewhat more than it charged.
const CEILING: usize = 700 << 20;

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend(data);
    v.extend(b"\nendstream");
    v
}

fn pdf_of(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let x = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn page_of(content: Vec<u8>, resources: &str, extra: Vec<Vec<u8>>) -> Vec<u8> {
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << {resources} >> /Contents 4 0 R >>").into_bytes(),
        content,
    ];
    objs.extend(extra);
    pdf_of(&objs)
}

/// Read page 0 and return its peak heap above what was held before.
fn peak_of(bytes: Vec<u8>) -> (usize, String) {
    let bytes = Arc::new(bytes);
    let base = NOW.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let r = blaze_decode::pdf::text::page_text(bytes, 0, Arc::new(AtomicBool::new(false)), &|_| {});
    let outcome = match r {
        Ok(t) => format!("text({})", t.text.chars().count()),
        Err(e) => format!("{e:?}"),
    };
    (PEAK.load(Ordering::Relaxed) - base, outcome)
}

fn deflate(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

#[test]
fn hostile_reads_stay_within_their_memory() {
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();

    // RunLength: two bytes in, 128 out, past the budget.
    let rl = [0x81u8, 0x00].repeat(5 << 20);
    cases.push((
        "run-length bomb",
        page_of(stream("/Filter /RunLengthDecode", &rl), "", vec![]),
    ));

    // Flate of Flate: each stage capped, the read refused.
    let inner = deflate(&vec![b' '; 400 << 20]);
    let outer = deflate(&inner);
    drop(inner);
    cases.push((
        "flate of flate",
        page_of(
            stream("/Filter [/FlateDecode /FlateDecode]", &outer),
            "",
            vec![],
        ),
    ));

    // A glyph name of a thousand parts, drawn a hundred thousand times.
    let name = vec!["a"; 1000].join("_");
    let font = format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Differences [65 /{name}] >> >>");
    let mut content = b"BT /F1 1 Tf 0 700 Td (".to_vec();
    content.extend(b"A".repeat(100_000));
    content.extend(b") Tj ET");
    cases.push((
        "long glyph names",
        page_of(
            stream("", &content),
            "/Font << /F1 5 0 R >>",
            vec![font.into_bytes()],
        ),
    ));

    // Three thousand fonts sharing one width array of a hundred thousand entries: each resolves
    // its own copy.
    const FONTS: usize = 3000;
    let fonts: String = (0..FONTS)
        .map(|i| format!("/F{i} {} 0 R ", 6 + 2 * i))
        .collect();
    let mut content = Vec::new();
    for i in 0..FONTS {
        content.extend(format!("BT /F{i} 12 Tf 72 700 Td <0041> Tj ET\n").as_bytes());
    }
    let widths = format!("[0 [{}]]", "500 ".repeat(100_000));
    let mut extra = vec![widths.into_bytes()];
    for i in 0..FONTS {
        extra.push(format!("<< /Type /Font /Subtype /Type0 /BaseFont /C /Encoding /Identity-H /DescendantFonts [{} 0 R] >>", 7 + 2 * i).into_bytes());
        extra.push(b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /C /W 5 0 R >>".to_vec());
    }
    cases.push((
        "shared widths",
        page_of(stream("", &content), &format!("/Font << {fonts} >>"), extra),
    ));

    // One large dictionary as the parameters of every filter, many times over: each reference
    // resolves to a copy, and the copies are kept while the stream decodes.
    let big: String = (0..20_000).map(|i| format!("/K{i} {i} ")).collect();
    let mut data = b"BT /F1 12 Tf 72 700 Td (A) Tj ET".to_vec();
    for _ in 0..16 {
        data = data
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .into_bytes();
        data.push(b'>');
    }
    let filters = "/AHx ".repeat(16);
    let params = "5 0 R ".repeat(128);
    cases.push((
        "shared decode parameters",
        page_of(
            stream(
                &format!("/Filter [{filters}] /DecodeParms [{params}]"),
                &data,
            ),
            "/Font << /F1 6 0 R >>",
            vec![
                format!("<< {big} >>").into_bytes(),
                b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            ],
        ),
    ));

    // Twelve forms each drawing the next, none with resources of its own, under a page with a
    // megabyte of resources: each level borrowed a copy of them.
    let extra_keys: String = (0..40_000).map(|i| format!("/P{i} 5 0 R ")).collect();
    let mut objs = vec![b"<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 9 >>\nstream\nBT ET    \nendstream".to_vec()];
    for k in 1..12 {
        objs.push(format!("<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 5 >>\nstream\n/X{} Do\nendstream", k - 1).into_bytes());
    }
    let names: String = (0..12).map(|k| format!("/X{k} {} 0 R ", 5 + k)).collect();
    cases.push((
        "nested forms",
        page_of(
            stream("", b"/X11 Do"),
            &format!("/XObject << {names} {extra_keys} >>"),
            objs,
        ),
    ));

    // Four million rectangles: paths are never built for text.
    let content = b"0 0 1 1 re ".repeat(3_900_000);
    cases.push(("rectangles", page_of(stream("", &content), "", vec![])));

    let mut over = Vec::new();
    for (name, bytes) in cases {
        let (peak, outcome) = peak_of(bytes);
        println!("{name}: {} MB peak, {outcome}", peak >> 20);
        if peak > CEILING {
            over.push(format!("{name}: {} MB", peak >> 20));
        }
        // A caught panic comes back as Unreadable: none of these files should cause one.
        if outcome == "Unreadable" {
            over.push(format!("{name}: unreadable (a panic?)"));
        }
    }
    assert!(
        over.is_empty(),
        "past {} MB or failed: {over:?}",
        CEILING >> 20
    );
}
