mod text;

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Private bytes and peak private bytes of this process.
fn memory() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) };
    (c.PrivateUsage as u64, c.PeakPagefileUsage as u64)
}

fn words(s: &str) -> HashMap<String, usize> {
    let mut m = HashMap::new();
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
    let common: usize = b.iter().map(|(w, n)| (*n).min(*a.get(w).unwrap_or(&0))).sum();
    let (na, nb): (usize, usize) = (a.values().sum(), b.values().sum());
    (if nb == 0 { 1.0 } else { common as f64 / nb as f64 }, if na == 0 { 1.0 } else { common as f64 / na as f64 })
}

fn poppler(path: &str, page: usize) -> String {
    let out = std::process::Command::new("pdftotext")
        .args(["-q", "-enc", "UTF-8", "-f", &page.to_string(), "-l", &page.to_string(), path, "-"])
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static STARTED: AtomicU64 = AtomicU64::new(0);

fn corpus(list: &str, out: &str, skip: &[usize]) {
    let epoch = Instant::now();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let i = CURRENT.load(Ordering::Relaxed);
        let t = STARTED.load(Ordering::Relaxed);
        if i != usize::MAX && epoch.elapsed().as_secs() > t + 120 {
            eprintln!("HANG on file {i} (> 120 s)");
            std::process::exit(3);
        }
    });
    std::panic::set_hook(Box::new(|_| {}));
    let paths: Vec<String> = std::fs::read_to_string(list).unwrap().lines().map(str::to_owned).collect();
    let mut w = std::fs::File::create(out).unwrap();
    writeln!(w, "idx,bytes,pages,status,conv_ms,open_ms,pages_ms,first_page,first_content_ms,first_layer_ms,first_letters,mid_content_ms,mid_letters,ref_words,layer_recall,layer_precision,lines_recall,lines_precision").unwrap();
    for (i, path) in paths.iter().enumerate() {
        if skip.contains(&i) {
            writeln!(w, "{i},,,skipped").unwrap();
            continue;
        }
        CURRENT.store(i, Ordering::Relaxed);
        STARTED.store(epoch.elapsed().as_secs(), Ordering::Relaxed);
        let Ok(bytes) = std::fs::read(path) else {
            writeln!(w, "{i},,,unreadable").unwrap();
            continue;
        };
        let size = bytes.len();
        let row = std::panic::catch_unwind(|| {
            let t = Instant::now();
            let data: Arc<[u8]> = Arc::from(bytes.as_slice());
            let conv = ms(t.elapsed());
            let t = Instant::now();
            let doc = match pdftext::Document::open(data) {
                Ok(d) => d,
                Err(pdftext::Error::Password) => return format!("{size},,locked,{conv:.3}"),
                Err(e) => return format!("{size},,error:{},{conv:.3}", format!("{e}").replace(',', ";")),
            };
            let open = ms(t.elapsed());
            let t = Instant::now();
            let pages = doc.pages();
            let pages_ms = ms(t.elapsed());
            let n = pages.len();
            if n == 0 {
                return format!("{size},0,nopages,{conv:.3},{open:.3},{pages_ms:.3}");
            }
            // First page with letters (within the first 10), for timing and the comparison.
            let mut first = 0;
            let (mut fc, mut fl, mut letters, mut layer) = (0.0, 0.0, 0, String::new());
            for (k, p) in pages.iter().enumerate().take(10) {
                let t = Instant::now();
                let content = p.content();
                fc = ms(t.elapsed());
                let t = Instant::now();
                let tl = text::page_text(&content.letters, p.crop_box(), p.rotation());
                fl = ms(t.elapsed());
                first = k;
                letters = content.letters.len();
                if letters > 0 {
                    layer = tl.text;
                    break;
                }
            }
            let lines: String = if letters > 0 {
                pages[first].content().lines().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")
            } else {
                String::new()
            };
            let t = Instant::now();
            let mid = pages[n / 2].content();
            let mc = ms(t.elapsed());
            let reference = if letters > 0 { poppler(path, first + 1) } else { String::new() };
            let (lr, lp) = agreement(&layer, &reference);
            let (nr, np) = agreement(&lines, &reference);
            format!(
                "{size},{n},ok,{conv:.3},{open:.3},{pages_ms:.3},{first},{fc:.3},{fl:.3},{letters},{mc:.3},{},{},{lr:.4},{lp:.4},{nr:.4},{np:.4}",
                mid.letters.len(),
                words(&reference).values().sum::<usize>()
            )
        });
        match row {
            Ok(r) => writeln!(w, "{i},{r}").unwrap(),
            Err(_) => writeln!(w, "{i},{size},,panic").unwrap(),
        }
        if i % 50 == 0 {
            eprintln!("{i}/{}", paths.len());
        }
    }
    CURRENT.store(usize::MAX, Ordering::Relaxed);
}

/// Memory at each stage of reading one page of `path`, as Blaze would hold it.
fn mem(path: &str, page: usize) {
    let report = |stage: &str| {
        let (p, peak) = memory();
        println!("{stage:<44} private {:>8.1} MB   peak {:>8.1} MB", p as f64 / 1e6, peak as f64 / 1e6);
    };
    report("start");
    let blaze: Arc<Vec<u8>> = Arc::new(std::fs::read(path).unwrap());
    report("Blaze's Arc<Vec<u8>> holds the file");
    let t = Instant::now();
    let shared: Arc<[u8]> = Arc::from(blaze.as_slice());
    println!("  conversion to Arc<[u8]>: {:.2} ms", ms(t.elapsed()));
    report("after the copy into Arc<[u8]>");
    let t = Instant::now();
    let doc = pdftext::Document::open(shared.clone()).unwrap();
    println!("  open: {:.2} ms", ms(t.elapsed()));
    report("after Document::open");
    let pages = doc.pages();
    report("after pages()");
    let t = Instant::now();
    let content = pages[page.min(pages.len() - 1)].content();
    println!("  content: {:.2} ms, {} letters", ms(t.elapsed()), content.letters.len());
    report("after content() of one page");
    drop(content);
    drop(pages);
    drop(doc);
    drop(shared);
    report("after dropping the extractor and its copy");
    drop(blaze);
    // The shared alternative: read straight into Arc<[u8]>, no second buffer.
    let len = std::fs::metadata(path).unwrap().len() as usize;
    let mut buf = Arc::<[u8]>::new_uninit_slice(len);
    {
        use std::io::Read;
        let slot = Arc::get_mut(&mut buf).unwrap();
        let slot = unsafe { &mut *(slot as *mut [std::mem::MaybeUninit<u8>] as *mut [u8]) };
        std::fs::File::open(path).unwrap().read_exact(slot).unwrap();
    }
    let buf = unsafe { buf.assume_init() };
    report("read straight into Arc<[u8]> (no Vec)");
    let doc = pdftext::Document::open(buf.clone()).unwrap();
    let _ = doc.pages()[0].content();
    report("opened and extracted from the shared buffer");
}

/// Character-level agreement (whitespace ignored, NFKC) and spacing symptoms for chosen files.
fn diag(list: &str, idxs: &str) {
    use unicode_normalization::UnicodeNormalization;
    let paths: Vec<String> = std::fs::read_to_string(list).unwrap().lines().map(str::to_owned).collect();
    let chars = |s: &str| {
        let mut m: HashMap<char, usize> = HashMap::new();
        for c in s.nfkc().filter(|c| !c.is_whitespace()) {
            *m.entry(c).or_default() += 1;
        }
        m
    };
    let agree = |a: &HashMap<char, usize>, b: &HashMap<char, usize>| {
        let common: usize = b.iter().map(|(c, n)| (*n).min(*a.get(c).unwrap_or(&0))).sum();
        let (na, nb): (usize, usize) = (a.values().sum(), b.values().sum());
        (common as f64 / nb.max(1) as f64, common as f64 / na.max(1) as f64)
    };
    println!("idx,chars_recall,chars_precision,ref_chars,our_chars,merged_words,split_words,private_use,replacement");
    for i in idxs.split(',').filter_map(|x| x.parse::<usize>().ok()) {
        let path = &paths[i];
        let doc = pdftext::Document::open(std::fs::read(path).unwrap()).unwrap();
        let pages = doc.pages();
        let Some((k, p)) = pages.iter().enumerate().take(10).find(|(_, p)| !p.content().letters.is_empty()) else { continue };
        let layer = text::page_text(&p.content().letters, p.crop_box(), p.rotation()).text;
        let reference = poppler(path, k + 1);
        let (cr, cp) = agree(&chars(&layer), &chars(&reference));
        // Spacing symptoms: reference words found glued inside one of ours, or ours glued in theirs.
        let ours: Vec<&str> = layer.split_whitespace().collect();
        let theirs: Vec<&str> = reference.split_whitespace().collect();
        let ow: std::collections::HashSet<&str> = ours.iter().copied().collect();
        let tw: std::collections::HashSet<&str> = theirs.iter().copied().collect();
        let merged = theirs.windows(2).filter(|w| !ow.contains(w[0]) && ow.contains(format!("{}{}", w[0], w[1]).as_str())).count();
        let split = ours.windows(2).filter(|w| !tw.contains(w[0]) && tw.contains(format!("{}{}", w[0], w[1]).as_str())).count();
        let pua = layer.chars().filter(|c| ('\u{E000}'..='\u{F8FF}').contains(c)).count();
        let repl = layer.chars().filter(|c| *c == '\u{FFFD}').count();
        println!("{i},{cr:.4},{cp:.4},{},{},{merged},{split},{pua},{repl}", chars(&reference).values().sum::<usize>(), chars(&layer).values().sum::<usize>());
    }
}

/// Word agreement with Poppler for several gap thresholds, one Poppler run per page.
fn spacing(list: &str, idxs: &str) {
    let paths: Vec<String> = std::fs::read_to_string(list).unwrap().lines().map(str::to_owned).collect();
    let gaps = [0.08, 0.1, 0.12, 0.15, 0.2];
    let mut recall: Vec<Vec<f64>> = vec![vec![]; gaps.len()];
    let mut precision: Vec<Vec<f64>> = vec![vec![]; gaps.len()];
    for i in idxs.split(',').filter_map(|x| x.parse::<usize>().ok()) {
        let path = &paths[i];
        let Ok(doc) = pdftext::Document::open(std::fs::read(path).unwrap()) else { continue };
        let pages = doc.pages();
        let Some((k, p)) = pages.iter().enumerate().take(10).find(|(_, p)| !p.content().letters.is_empty()) else { continue };
        let content = p.content();
        let reference = poppler(path, k + 1);
        for (g, gap) in gaps.iter().enumerate() {
            let t = text::page_text_gap(&content.letters, p.crop_box(), p.rotation(), *gap).text;
            let (r, pr) = agreement(&t, &reference);
            recall[g].push(r);
            precision[g].push(pr);
        }
    }
    for (g, gap) in gaps.iter().enumerate() {
        let n = recall[g].len() as f64;
        let ok = recall[g].iter().zip(&precision[g]).filter(|(r, p)| **r >= 0.98 && **p >= 0.98).count();
        let low = recall[g].iter().filter(|r| **r < 0.9).count();
        let mean_r: f64 = recall[g].iter().sum::<f64>() / n;
        let mean_p: f64 = precision[g].iter().sum::<f64>() / n;
        println!("gap {gap:.2} em: {n} pages, both >= 0.98: {:.1}%, recall < 0.9: {low}, mean recall {mean_r:.4}, mean precision {mean_p:.4}", 100.0 * ok as f64 / n);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("corpus") => {
            let skip: Vec<usize> = a.get(4).map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
            corpus(&a[2], &a[3], &skip)
        }
        Some("diag") => diag(&a[2], &a[3]),
        Some("spacing") => spacing(&a[2], &a[3]),
        Some("fonts") => {
            let paths: Vec<String> = std::fs::read_to_string(&a[2]).unwrap().lines().map(str::to_owned).collect();
            let path = &paths[a[3].parse::<usize>().unwrap()];
            let doc = pdftext::Document::open(std::fs::read(path).unwrap()).unwrap();
            let pages = doc.pages();
            let (k, p) = pages.iter().enumerate().take(10).find(|(_, p)| !p.content().letters.is_empty()).unwrap();
            let mut by: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
            for l in p.content().letters {
                let e = by.entry(l.font_name.to_string()).or_default();
                e.0 += 1;
                e.1 += l.text.chars().filter(|c| c.is_whitespace() || c.is_control()).count();
            }
            println!("page {}: letters by font (count, blank)", k + 1);
            for (f, (n, b)) in by { println!("  {n:>6} {b:>5}  {f}"); }
            let out = std::process::Command::new("pdffonts").args(["-f", &(k + 1).to_string(), "-l", &(k + 1).to_string(), path]).output().unwrap();
            print!("{}", String::from_utf8_lossy(&out.stdout));
        }
        Some("mem") => mem(&a[2], a.get(3).and_then(|s| s.parse().ok()).unwrap_or(0)),
        _ => eprintln!("usage: corpus <list> <out.csv> [skip,idx] | mem <file> [page]"),
    }
}
