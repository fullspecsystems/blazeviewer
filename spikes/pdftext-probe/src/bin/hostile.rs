//! Hostile inputs for pdftext: form fan-out, a decompression-sized content stream, and fuzzing.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn peak_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) };
    c.PeakPagefileUsage as f64 / 1e6
}

/// A PDF from (object number, body) pairs, object 1 the catalog.
fn assemble(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let x = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend(data);
    v.extend(b"\nendstream");
    v
}

/// Each form draws the one below it `fanout` times; form 0 shows one letter.
fn fanout_pdf(depth: usize, fanout: usize) -> Vec<u8> {
    // 1 catalog, 2 pages, 3 page, 4 font, 5 page content, 6.. forms
    let form = |k: usize| 6 + k;
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /X {} 0 R >> >> /Contents 5 0 R >>", form(depth)).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream("", b"/X Do"),
    ];
    for k in 0..=depth {
        let body = if k == 0 { b"BT /F1 12 Tf 72 700 Td (A) Tj ET".to_vec() } else { b"/X Do\n".repeat(fanout) };
        let res = if k == 0 { "/Font << /F1 4 0 R >>".to_owned() } else { format!("/XObject << /X {} 0 R >>", form(k - 1)) };
        objs.push(stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << {res} >>"), &body));
    }
    assemble(&objs)
}

/// One page whose Flate content stream inflates to `mb` megabytes of text-showing operators.
fn big_stream_pdf(mb: usize) -> Vec<u8> {
    let line = b"(ABCDEFGHIJ) Tj\n";
    let raw = [b"BT /F1 1 Tf 72 700 Td\n".as_slice(), &line.repeat(mb * 1_000_000 / line.len()), b"ET"].concat();
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream("/Filter /FlateDecode", &packed),
    ];
    assemble(&objs)
}

fn extract(bytes: Vec<u8>) -> (usize, Duration) {
    let t = Instant::now();
    let doc = match pdftext::Document::open(bytes) {
        Ok(d) => d,
        Err(_) => return (0, t.elapsed()),
    };
    let n: usize = doc.pages().iter().take(3).map(|p| p.content().letters.len()).sum();
    (n, t.elapsed())
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + rng.below(8) {
        match rng.below(5) {
            0 => { let i = rng.below(v.len()); v[i] ^= 1 << rng.below(8); }
            1 => { let i = rng.below(v.len()); v[i] = rng.next() as u8; }
            2 => { let n = rng.below(v.len()); v.truncate(n.max(16)); }
            3 => { let i = rng.below(v.len()); let j = (i + 1 + rng.below(64)).min(v.len()); let chunk = v[i..j].to_vec(); let k = rng.below(v.len()); v.splice(k..k, chunk); }
            _ => { let i = rng.below(v.len()); let digits = b"0123456789"; v[i] = digits[rng.below(10)]; }
        }
        if v.is_empty() { v.push(b'%'); }
    }
    v
}

static ITER: AtomicU64 = AtomicU64::new(0);
static ITER_START_MS: AtomicU64 = AtomicU64::new(0);

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "fanout" => {
            let (d, f) = (a[2].parse().unwrap(), a[3].parse().unwrap());
            let pdf = fanout_pdf(d, f);
            let (n, t) = extract(pdf.clone());
            println!("fanout depth {d} x{f}: {} bytes of PDF -> {n} letters in {:.1} ms, peak {:.0} MB", pdf.len(), t.as_secs_f64() * 1e3, peak_mb());
        }
        "stream" => {
            let mb = a[2].parse().unwrap();
            let pdf = big_stream_pdf(mb);
            let (n, t) = extract(pdf.clone());
            println!("stream {mb} MB inflated: {} bytes of PDF -> {n} letters in {:.1} ms, peak {:.0} MB", pdf.len(), t.as_secs_f64() * 1e3, peak_mb());
        }
        "write" => {
            // The same hostile files, for other readers (spikes/pdfium-probe).
            let dir = std::path::Path::new(&a[2]);
            for d in [5, 6, 7] {
                std::fs::write(dir.join(format!("fanout-{d}x10.pdf")), fanout_pdf(d, 10)).unwrap();
            }
            for mb in [1, 4] {
                std::fs::write(dir.join(format!("stream-{mb}mb.pdf")), big_stream_pdf(mb)).unwrap();
            }
        }
        "fuzz" => {
            let iters: u64 = a[2].parse().unwrap();
            let seeds: Vec<Vec<u8>> = a[3..].iter().map(|p| std::fs::read(p).unwrap()).collect();
            let epoch = Instant::now();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(500));
                let started = ITER_START_MS.load(Ordering::Relaxed);
                if epoch.elapsed().as_millis() as u64 > started + 10_000 {
                    eprintln!("HANG at iteration {} (> 10 s)", ITER.load(Ordering::Relaxed));
                    std::process::exit(3);
                }
            });
            std::panic::set_hook(Box::new(|info| {
                if let Some(l) = info.location() {
                    let f = l.file();
                    let f = f.rsplit(['/', '\\']).take(2).collect::<Vec<_>>();
                    eprintln!("panic at {}/{}:{}", f[1], f[0], l.line());
                }
            }));
            let (mut panics, mut slow, mut worst) = (0, 0, 0.0f64);
            let mut panic_kinds = std::collections::BTreeMap::<String, usize>::new();
            for it in 0..iters {
                ITER.store(it, Ordering::Relaxed);
                ITER_START_MS.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                let mut rng = Rng(0x9E3779B97F4A7C15 ^ (it + 1).wrapping_mul(0xD1B54A32D192ED03));
                let seed = &seeds[rng.below(seeds.len())];
                let input = mutate(seed, &mut rng);
                let t = Instant::now();
                match std::panic::catch_unwind(|| extract(input)) {
                    Ok(_) => {}
                    Err(e) => {
                        panics += 1;
                        let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                        *panic_kinds.entry(msg.chars().take(80).collect()).or_default() += 1;
                    }
                }
                let ms = t.elapsed().as_secs_f64() * 1e3;
                worst = worst.max(ms);
                if ms > 1000.0 { slow += 1; }
            }
            println!("fuzz: {iters} inputs, {panics} panics, {slow} over 1 s, slowest {worst:.1} ms, peak {:.0} MB", peak_mb());
            for (k, n) in panic_kinds { println!("  {n}x {k}"); }
        }
        _ => {}
    }
}
