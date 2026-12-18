//! Fuzz the Windows PDF text reader (`blaze_decode::pdf::text::page_text`, task #182) with hostile
//! files, and measure what each read costs. Dev only; never shipped.
//!
//! `pdf_text_fuzz <seed dir> <iterations> <rng seed> <out dir>` reads `iterations` generated files:
//! mutations of the seeds, and structured attacks (reference cycles, deep nesting, filter chains,
//! lying counts, font tables). Before each read the input is written to `<out dir>/current.pdf`,
//! so a crash leaves it behind; `scripts/pdf-text-fuzz.ps1` restarts the run and keeps it. A read
//! slower than [`SLOW`] or with a peak heap above [`HEAVY`] is saved for a look; one past
//! [`HANG`] aborts the run like a crash. A counting allocator measures each read's peak heap, and
//! refuses (so the process aborts) past [`CEILING`], which counts as a crash too.
//!
//! `pdf_text_fuzz --one <file>` reads one file and reports.

#[cfg(windows)]
mod imp {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Heap held at once, past which an allocation fails and the run aborts.
    const CEILING: usize = 3 << 30;
    /// Peak heap above this, for one read, is worth keeping.
    pub const HEAVY: usize = 1 << 30;
    pub const SLOW: Duration = Duration::from_secs(3);
    pub const HANG: Duration = Duration::from_secs(30);

    pub struct Counting;
    static NOW: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            if now > CEILING {
                NOW.fetch_sub(layout.size(), Ordering::Relaxed);
                return std::ptr::null_mut();
            }
            PEAK.fetch_max(now, Ordering::Relaxed);
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            NOW.fetch_sub(layout.size(), Ordering::Relaxed);
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
            if new > layout.size() {
                let grow = new - layout.size();
                let now = NOW.fetch_add(grow, Ordering::Relaxed) + grow;
                if now > CEILING {
                    NOW.fetch_sub(grow, Ordering::Relaxed);
                    return std::ptr::null_mut();
                }
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                NOW.fetch_sub(layout.size() - new, Ordering::Relaxed);
            }
            unsafe { System.realloc(ptr, layout, new) }
        }
    }

    /// xorshift64*, enough for fuzzing.
    pub struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
        fn chance(&mut self, one_in: usize) -> bool {
            self.below(one_in) == 0
        }
    }

    /// Tokens a mutation splices in: the ones parsers trip on.
    const TOKENS: &[&[u8]] = &[
        b")",
        b"(",
        b"<<",
        b">>",
        b"[",
        b"]",
        b"{",
        b"}",
        b"<",
        b">",
        b" obj ",
        b" endobj ",
        b"stream\n",
        b"\nendstream",
        b" R ",
        b" 0 R ",
        b"/Length ",
        b"/Kids ",
        b"/Type /Pages ",
        b"/Type /Page ",
        b"/Type /ObjStm ",
        b"/N 99999999999999 ",
        b"/First 4 ",
        b"/Filter /FlateDecode ",
        b"/Filter [/FlateDecode /FlateDecode] ",
        b"/Filter /LZWDecode ",
        b"/Filter /RunLengthDecode ",
        b"/Filter /ASCII85Decode ",
        b"/DecodeParms << /Predictor 12 /Columns 1048576 /Colors 32 >> ",
        b"/W [8 8 8] ",
        b"/Index [0 99999999] ",
        b" Tj ",
        b" TJ ",
        b" q ",
        b" Q ",
        b" Do ",
        b" cm ",
        b" BT ",
        b" ET ",
        b" Tf ",
        b"/Prev ",
        b"startxref\n",
        b"trailer\n",
        b"xref\n0 99999999\n",
        b"-1",
        b"4294967295",
        b"18446744073709551615",
        b"1e308",
        b"-0.0",
        b"/uni00E9",
        b"/uni#C3#A9AB",
        b"/ToUnicode ",
        b"beginbfrange <0000> <FFFF> <0000> endbfrange ",
        b"/Encrypt ",
        b"/P -1 ",
        b"/Contents ",
        b"/Resources ",
        b"/XObject << /X 1 0 R >> ",
        b"/Subtype /Form ",
        b"/Subtype /Type0 ",
        b"/DescendantFonts ",
        b"/W [0 65535 1000] ",
        b"/FontFile2 ",
        b"/CIDToGIDMap ",
        b"/Differences [0 /a /b] ",
        b"/Widths [",
        b"/MediaBox [0 0 0 0] ",
        b"/CropBox [1e300 1e300 -1e300 -1e300] ",
        b"/Rotate 450 ",
    ];

    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        v.extend(data);
        v.extend(b"\nendstream");
        v
    }

    fn pdf_of(objs: &[Vec<u8>], xref: bool) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend(o);
            out.extend(b"\nendobj\n");
        }
        if xref {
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
        } else {
            out.extend(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
        }
        out
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
    }

    /// A random object: numbers, names, strings, references, nested a little.
    fn object(r: &mut Rng, depth: usize, max_ref: usize) -> String {
        match r.below(if depth > 4 { 5 } else { 8 }) {
            0 => format!("{}", r.next() as i64 >> r.below(64)),
            1 => format!("/N{}", r.below(50)),
            2 => format!("({})", "x".repeat(r.below(20))),
            3 => format!("{} 0 R", 1 + r.below(max_ref)),
            4 => format!("{}.{}", r.below(1000), r.below(1000)),
            5 => {
                let n = r.below(6);
                let items: Vec<String> = (0..n).map(|_| object(r, depth + 1, max_ref)).collect();
                format!("[{}]", items.join(" "))
            }
            _ => {
                let n = r.below(6);
                let items: Vec<String> = (0..n)
                    .map(|_| format!("/K{} {}", r.below(20), object(r, depth + 1, max_ref)))
                    .collect();
                format!("<< {} >>", items.join(" "))
            }
        }
    }

    /// A structured attack.
    fn attack(r: &mut Rng) -> Vec<u8> {
        let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned();
        let page = |content: u32, res: &str| {
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << {res} >> /Contents {content} 0 R >>"
            )
            .into_bytes()
        };
        let head = |rest: Vec<Vec<u8>>| {
            let mut objs = vec![
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            ];
            objs.extend(rest);
            objs
        };
        let xref = !r.chance(4);
        match r.below(12) {
            // Reference cycles through lengths, kids, resources and fonts.
            0 => {
                let n = 3 + r.below(30);
                let mut objs = head(vec![page(4, "/Font << /F1 5 0 R >>")]);
                for _ in 0..n {
                    let target = 3 + r.below(n + 3);
                    objs.push(match r.below(4) {
                        0 => format!("<< /Length {target} 0 R >>\nstream\nBT /F1 9 Tf (A) Tj ET\nendstream").into_bytes(),
                        1 => format!("<< /Type /Pages /Kids [{target} 0 R {target} 0 R] >>").into_bytes(),
                        2 => format!("<< /Type /Font /Subtype /Type0 /DescendantFonts [{target} 0 R] /ToUnicode {target} 0 R >>").into_bytes(),
                        _ => format!("{target} 0 R").into_bytes(),
                    });
                }
                pdf_of(&objs, xref)
            }
            // A deep or wide page tree.
            1 => {
                let depth = r.below(200_000);
                let mut objs = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()];
                for k in 0..depth {
                    let kids = if r.chance(1000) {
                        (0..r.below(10_000))
                            .map(|_| format!("{} 0 R", k + 3))
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        format!("{} 0 R", k + 3)
                    };
                    objs.push(format!("<< /Type /Pages /Kids [{kids}] >>").into_bytes());
                }
                objs.push(b"<< /Type /Page >>".to_vec());
                pdf_of(&objs, xref)
            }
            // Filter chains over compressible data.
            2 => {
                let mut data = b"BT /F1 12 Tf 72 700 Td (A) Tj ET ".repeat(1 + r.below(1000));
                data.extend(vec![b' '; r.below(64 << 20)]);
                let mut filters = Vec::new();
                for _ in 0..1 + r.below(4) {
                    match r.below(4) {
                        0 => {
                            data = deflate(&data);
                            filters.push("/FlateDecode");
                        }
                        1 => {
                            data = data
                                .iter()
                                .flat_map(|b| [0x81u8, *b])
                                .take(4 << 20)
                                .collect();
                            filters.push("/RunLengthDecode");
                        }
                        2 => {
                            // Each stage doubles the data: kept small, or four of them make the
                            // generator, not the reader, run out of memory.
                            data.truncate(8 << 20);
                            let mut hex = Vec::with_capacity(data.len() * 2);
                            for b in &data {
                                hex.extend_from_slice(format!("{b:02x}").as_bytes());
                            }
                            data = hex;
                            filters.push("/ASCIIHexDecode");
                        }
                        _ => {
                            filters.push("/Crypt");
                        }
                    }
                }
                filters.reverse();
                let content = stream(&format!("/Filter [{}]", filters.join(" ")), &data);
                pdf_of(
                    &head(vec![
                        page(4, "/Font << /F1 5 0 R >>"),
                        content,
                        font.into_bytes(),
                    ]),
                    xref,
                )
            }
            // Object streams with lying counts and offsets, maybe nested.
            3 => {
                let n = r.below(50);
                let header: String = (0..n)
                    .map(|i| format!("{} {} ", 10 + i, r.next() % 1000))
                    .collect();
                let mut data = header.clone().into_bytes();
                for i in 0..n {
                    data.extend(object(r, 0, 10 + n).into_bytes());
                    data.push(b' ');
                    let _ = i;
                }
                let claim = match r.below(3) {
                    0 => u64::MAX.to_string(),
                    1 => n.to_string(),
                    _ => (r.next() % 1_000_000_000_000).to_string(),
                };
                let mut out = b"%PDF-1.7\n".to_vec();
                for (num, body) in [
                    (1, b"<< /Type /Catalog /Pages 10 0 R >>".to_vec()),
                    (
                        9,
                        stream(
                            &format!(
                                "/Type /ObjStm /N {claim} /First {} /Length {} 0 R",
                                header.len(),
                                9 + r.below(3)
                            ),
                            &data,
                        ),
                    ),
                ] {
                    out.extend(format!("{num} 0 obj\n").as_bytes());
                    out.extend(body);
                    out.extend(b"\nendobj\n");
                }
                out.extend(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
                out
            }
            // Content streams of junk tokens.
            4 => {
                let mut content = Vec::new();
                for _ in 0..r.below(200_000) {
                    content.extend(TOKENS[r.below(TOKENS.len())]);
                    if r.chance(3) {
                        content.extend(object(r, 0, 10).into_bytes());
                    }
                    content.push(b' ');
                }
                pdf_of(
                    &head(vec![
                        page(4, "/Font << /F1 5 0 R >>"),
                        stream("", &content),
                        font.into_bytes(),
                    ]),
                    xref,
                )
            }
            // Forms drawing forms.
            5 => {
                let depth = 1 + r.below(15);
                let fanout = 1 + r.below(40);
                let mut objs = head(vec![page(
                    4,
                    &format!("/XObject << /X 5 0 R >> /Font << /F1 {} 0 R >>", 5 + depth),
                )]);
                objs.push(stream("", b"/X Do"));
                for k in 0..depth {
                    let body = if k + 1 == depth {
                        b"BT /F1 12 Tf (A) Tj ET".to_vec()
                    } else {
                        b"/X Do ".repeat(fanout)
                    };
                    objs.push(stream(
                        &format!("/Subtype /Form /Resources << /XObject << /X {} 0 R >> /Font << /F1 {} 0 R >> >>", 6 + k, 5 + depth),
                        &body,
                    ));
                }
                objs.push(font.into_bytes());
                pdf_of(&objs, xref)
            }
            // CMaps with huge or overlapping ranges.
            6 => {
                let mut cmap = b"begincodespacerange <0000> <FFFF> endcodespacerange ".to_vec();
                for _ in 0..r.below(5000) {
                    let lo = r.below(65536);
                    let hi = lo + r.below(65536 - lo);
                    match r.below(3) {
                        0 => cmap.extend(
                            format!(
                                "1 beginbfrange <{lo:04x}> <{hi:04x}> <{:04x}> endbfrange ",
                                r.below(65536)
                            )
                            .as_bytes(),
                        ),
                        1 => cmap.extend(
                            format!(
                                "1 beginbfchar <{lo:04x}> <{}> endbfchar ",
                                "0041".repeat(r.below(400))
                            )
                            .as_bytes(),
                        ),
                        _ => cmap.extend(
                            format!(
                                "1 begincidrange <{lo:04x}> <{hi:04x}> {} endcidrange ",
                                r.below(65536)
                            )
                            .as_bytes(),
                        ),
                    }
                }
                let content: Vec<u8> = (0..r.below(100_000))
                    .flat_map(|_| [(r.next() & 0xFF) as u8])
                    .collect();
                let mut show = b"BT /F1 12 Tf 72 700 Td <".to_vec();
                show.extend(
                    content
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                        .into_bytes(),
                );
                show.extend(b"> Tj ET");
                let type0 = "<< /Type /Font /Subtype /Type0 /BaseFont /C /Encoding 7 0 R /ToUnicode 7 0 R /DescendantFonts [8 0 R] >>";
                let cid = format!(
                    "<< /Type /Font /Subtype /CIDFontType2 /W [{}] >>",
                    (0..r.below(3000))
                        .map(|i| format!("{i} [{}]", "500 ".repeat(r.below(50))))
                        .collect::<String>()
                );
                pdf_of(
                    &head(vec![
                        page(4, "/Font << /F1 5 0 R >>"),
                        stream("", &show),
                        type0.into(),
                        b"null".to_vec(),
                        stream("", &cmap),
                        cid.into_bytes(),
                    ]),
                    xref,
                )
            }
            // A TrueType program of random tables, embedded.
            7 => {
                let mut ttf = vec![0, 1, 0, 0];
                let tables = r.below(12) as u16;
                ttf.extend(tables.to_be_bytes());
                ttf.extend([0u8; 6]);
                let names: [&[u8; 4]; 7] = [
                    b"cmap", b"head", b"maxp", b"loca", b"glyf", b"post", b"hhea",
                ];
                for _ in 0..tables {
                    ttf.extend(names[r.below(names.len())]);
                    ttf.extend(0u32.to_be_bytes());
                    ttf.extend((r.next() as u32 % 4096).to_be_bytes());
                    ttf.extend((r.next() as u32).to_be_bytes());
                }
                ttf.extend((0..r.below(4096)).map(|_| {
                    if r.chance(3) {
                        0xFF
                    } else {
                        (r.next() & 0xFF) as u8
                    }
                }));
                let font =
                    "<< /Type /Font /Subtype /TrueType /BaseFont /T /FontDescriptor 6 0 R >>";
                let desc = "<< /Type /FontDescriptor /Flags 4 /FontFile2 7 0 R >>";
                pdf_of(
                    &head(vec![
                        page(4, "/Font << /F1 5 0 R >>"),
                        stream("", b"BT /F1 12 Tf 72 700 Td (Hello) Tj ET"),
                        font.into(),
                        desc.into(),
                        stream("", &ttf),
                    ]),
                    xref,
                )
            }
            // Cross-reference streams with wild widths and indexes.
            8 => {
                let w = [r.below(12), r.below(12), r.below(12)];
                let rows: Vec<u8> = (0..r.below(1 << 16))
                    .map(|_| (r.next() & 0xFF) as u8)
                    .collect();
                let data = deflate(&rows);
                let mut out = pdf_of(&head(vec![page(4, ""), stream("", b"BT ET")]), false);
                let at = out.len();
                out.extend(format!("99 0 obj\n<< /Type /XRef /Size 100 /W [{} {} {}] /Index [0 {}] /Root 1 0 R /Filter /FlateDecode /Length {} >>\nstream\n", w[0], w[1], w[2], r.next() % 100_000_000, data.len()).as_bytes());
                out.extend(&data);
                out.extend(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").as_bytes());
                out
            }
            // Many fonts, many saved states, long strings.
            9 => {
                let fonts: String = (0..r.below(3000))
                    .map(|i| format!("/F{i} 5 0 R "))
                    .collect();
                let mut content = Vec::new();
                for i in 0..r.below(20_000) {
                    content.extend(
                        format!(
                            "q BT /F{} {} Tf ({}) Tj ET ",
                            i % 3000,
                            r.below(50),
                            "W".repeat(r.below(100))
                        )
                        .as_bytes(),
                    );
                }
                let name = "N".repeat(r.below(1 << 20));
                pdf_of(
                    &head(vec![
                        page(4, &format!("/Font << {fonts} >>")),
                        stream("", &content),
                        format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>").into_bytes(),
                    ]),
                    xref,
                )
            }
            // Encryption dictionaries that lie.
            10 => {
                let p = r.next() as i64 >> r.below(64);
                let enc = format!(
                    "<< /Filter /Standard /V {} /R {} /Length {} /O <{}> /U <{}> /P {p} /Perms <{}> >>",
                    r.below(7), r.below(8), r.next() as i32, "00".repeat(r.below(64)), "00".repeat(r.below(64)), "11".repeat(r.below(32))
                );
                let mut out = pdf_of(
                    &head(vec![
                        page(4, "/Font << /F1 5 0 R >>"),
                        stream("", b"BT /F1 12 Tf (A) Tj ET"),
                        font.into_bytes(),
                        enc.into_bytes(),
                    ]),
                    false,
                );
                out.extend(b"trailer\n<< /Root 1 0 R /Encrypt 6 0 R /ID [<00> <00>] >>\n");
                out
            }
            // Random objects all referring to each other.
            _ => {
                let n = 5 + r.below(500);
                let mut objs = head(vec![page(4, "/Font << /F1 5 0 R >>")]);
                for _ in 0..n {
                    objs.push(object(r, 0, n + 3).into_bytes());
                }
                pdf_of(&objs, xref)
            }
        }
    }

    fn mutate(r: &mut Rng, seed: &[u8]) -> Vec<u8> {
        let mut v = seed.to_vec();
        for _ in 0..1 + r.below(16) {
            if v.is_empty() {
                v.extend(TOKENS[r.below(TOKENS.len())]);
                continue;
            }
            let at = r.below(v.len());
            match r.below(6) {
                0 => v[at] = (r.next() & 0xFF) as u8,
                1 => {
                    let t = TOKENS[r.below(TOKENS.len())];
                    v.splice(at..at, t.iter().copied());
                }
                2 => {
                    let len = r.below(v.len() - at).min(4096);
                    let chunk: Vec<u8> = v[at..at + len].to_vec();
                    for _ in 0..r.below(64) {
                        v.splice(at..at, chunk.iter().copied());
                        if v.len() > 32 << 20 {
                            break;
                        }
                    }
                }
                3 => {
                    let len = r.below(v.len() - at).min(256);
                    v.drain(at..at + len);
                }
                4 => {
                    let digits = format!("{}", r.next() >> r.below(64));
                    v.splice(at..at, digits.bytes());
                }
                _ => v.truncate(at),
            }
        }
        v
    }

    pub fn read_one(bytes: Vec<u8>) -> (String, Duration, usize) {
        let base = NOW.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let t = Instant::now();
        let mut out = String::new();
        let bytes = Arc::new(bytes);
        for page in 0..3 {
            let r = blaze_decode::pdf::text::page_text(
                bytes.clone(),
                page,
                Arc::new(AtomicBool::new(false)),
                &|_| {},
            );
            out.push_str(&match r {
                Ok(p) => format!("text({}) ", p.text.chars().count()),
                Err(e) => format!("{e:?} "),
            });
        }
        (
            out,
            t.elapsed(),
            PEAK.load(Ordering::Relaxed).saturating_sub(base),
        )
    }

    pub fn run(seeds: &Path, iterations: u64, seed: u64, out: &Path) {
        std::fs::create_dir_all(out).unwrap();
        let mut seed_files: Vec<Vec<u8>> = Vec::new();
        if let Ok(dir) = std::fs::read_dir(seeds) {
            for e in dir.flatten() {
                if let Ok(b) = std::fs::read(e.path()) {
                    seed_files.push(b);
                }
            }
        }
        // Mixed, so neighbouring seeds don't start alike (`seed | 1` made 2 and 3 the same).
        let mut r = Rng(seed.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let started = AtomicU64::new(0);
        let started = Arc::new(started);
        // The watchdog: a read past HANG aborts the run, leaving current.pdf.
        {
            let started = started.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                let s = started.load(Ordering::Relaxed);
                if s != 0 && now_secs().saturating_sub(s) > HANG.as_secs() {
                    eprintln!("HANG");
                    std::process::abort();
                }
            });
        }
        let (mut worst_ms, mut worst_heap) = (0u128, 0usize);
        for i in 0..iterations {
            // Gone while the next input is made: a crash then leaves no input, and the driver
            // reports the generator, not the last file read.
            let _ = std::fs::remove_file(out.join("current.pdf"));
            let input = if seed_files.is_empty() || r.chance(2) {
                attack(&mut r)
            } else {
                let s = &seed_files[r.below(seed_files.len())];
                mutate(&mut r, s)
            };
            std::fs::write(out.join("current.pdf"), &input).unwrap();
            started.store(now_secs(), Ordering::Relaxed);
            let (result, took, heap) = read_one(input.clone());
            started.store(0, Ordering::Relaxed);
            worst_ms = worst_ms.max(took.as_millis());
            worst_heap = worst_heap.max(heap);
            if took > SLOW || heap > HEAVY {
                let name = format!(
                    "kept-{seed}-{i}-{}ms-{}MB.pdf",
                    took.as_millis(),
                    heap >> 20
                );
                std::fs::write(out.join(&name), &input).unwrap();
                println!("kept {name}: {result}");
            }
            if i % 500 == 0 {
                println!(
                    "{i}/{iterations} worst {worst_ms} ms, {} MB",
                    worst_heap >> 20
                );
            }
        }
        println!(
            "done {iterations}: worst {worst_ms} ms, {} MB",
            worst_heap >> 20
        );
    }

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn words(s: &str) -> std::collections::HashMap<String, usize> {
        let mut m = std::collections::HashMap::new();
        for w in s.split_whitespace() {
            let w: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
            if !w.is_empty() {
                *m.entry(w).or_insert(0) += 1;
            }
        }
        m
    }

    /// (recall, precision) of `ours` against `reference`, by word multiset.
    fn agreement(ours: &str, reference: &str) -> (f64, f64) {
        let (a, b) = (words(ours), words(reference));
        let common: usize = b
            .iter()
            .map(|(w, n)| (*n).min(*a.get(w).unwrap_or(&0)))
            .sum();
        let (na, nb): (usize, usize) = (a.values().sum(), b.values().sum());
        (
            if nb == 0 {
                1.0
            } else {
                common as f64 / nb as f64
            },
            if na == 0 {
                1.0
            } else {
                common as f64 / na as f64
            },
        )
    }

    /// `--agree <list> <poppler dir>`: for each `<index>-<page>.txt` Poppler wrote for a file of
    /// the list, the reader's word agreement with it (the evaluation's measure: the share of pages
    /// with recall and precision both at least 0.98). Counts only.
    fn agree(list: &Path, poppler: &Path) {
        let paths: Vec<String> = std::fs::read_to_string(list)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let (mut pages, mut both, mut recall) = (0usize, 0usize, 0.0f64);
        for e in std::fs::read_dir(poppler).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some((idx, page)) = name.trim_end_matches(".txt").split_once('-') else {
                continue;
            };
            let (Ok(idx), Ok(page)) = (idx.parse::<usize>(), page.parse::<u32>()) else {
                continue;
            };
            let (Some(path), Ok(reference)) = (paths.get(idx), std::fs::read_to_string(e.path()))
            else {
                continue;
            };
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            use blaze_decode::pdf::text::TextError;
            let ours = match blaze_decode::pdf::text::page_text(
                Arc::new(bytes),
                page - 1,
                Arc::new(AtomicBool::new(false)),
                &|_| {},
            ) {
                Ok(t) => t.text,
                // Not a reading question: the file forbids copying, or needs a password.
                Err(TextError::NotAllowed | TextError::Locked) => continue,
                Err(_) => String::new(),
            };
            let (r, p) = agreement(&ours, &reference);
            pages += 1;
            recall += r;
            both += usize::from(r >= 0.98 && p >= 0.98);
        }
        println!(
            "{pages} pages: both >= 0.98 on {:.1}%, mean recall {:.3}",
            100.0 * both as f64 / pages.max(1) as f64,
            recall / pages.max(1) as f64
        );
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("--agree") {
            agree(Path::new(&args[2]), Path::new(&args[3]));
            return;
        }
        if args.get(1).map(String::as_str) == Some("--one") {
            let bytes = std::fs::read(&args[2]).unwrap();
            let (result, took, heap) = read_one(bytes);
            println!("{result} {} ms {} MB", took.as_millis(), heap >> 20);
            return;
        }
        let [_, seeds, iterations, seed, out] = &args[..] else {
            eprintln!("pdf_text_fuzz <seed dir> <iterations> <rng seed> <out dir> | --one <file>");
            std::process::exit(2);
        };
        run(
            &PathBuf::from(seeds),
            iterations.parse().unwrap(),
            seed.parse().unwrap(),
            &PathBuf::from(out),
        );
    }
}

#[cfg(windows)]
#[global_allocator]
static ALLOC: imp::Counting = imp::Counting;

fn main() {
    #[cfg(windows)]
    imp::main();
}
