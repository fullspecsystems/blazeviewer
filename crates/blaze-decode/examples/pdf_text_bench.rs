//! The PDF text reader, in-process against a helper process (task #182): the same reads both
//! ways, alternated page by page, with p50/p95/p99 of each. Dev only; never shipped.
//!
//! `pdf_text_bench <list of PDF paths> [pages per document, default 10]` runs two scenarios:
//!
//! - **paging**: pages of one document in turn, as in a page deck. The helper holds the document,
//!   so after its first page only the page number crosses the pipe.
//! - **browsing**: the first page of each document, as hovering over a folder's PDFs. Every read
//!   sends the helper a new document.
//!
//! It serves as its own helper (`--serve`), or times the app as the helper with `--helper <exe>`.
//! Counts and durations only: no path or text is printed.

#[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
mod imp {
    use blaze_decode::pdf::text::page_text;
    use blaze_decode::pdf::text_helper::{self, serve_stdio, Helper, Timing};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Samples {
        in_process: Vec<f64>,
        helper: Vec<f64>,
        helper_read: Vec<f64>,
        send: Vec<f64>,
        overhead: Vec<f64>,
        spawns: Vec<f64>,
        sent_mb: f64,
        outcomes: std::collections::BTreeMap<String, usize>,
        /// Pages the two readers answered differently.
        mismatches: usize,
        /// Pages the helper failed (crashed, hung, or couldn't start) where in-process read.
        helper_failures: usize,
    }

    /// A comparison found the readers disagreeing, or the helper failing: the run is not a
    /// measurement of the same work, and exits with an error.
    static FAILED: AtomicBool = AtomicBool::new(false);

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1e3
    }

    fn summary(name: &str, v: &mut [f64]) {
        if v.is_empty() {
            return;
        }
        v.sort_by(f64::total_cmp);
        let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
        println!(
            "  {name:<26} n={:<6} p50 {:>8.2} p95 {:>8.2} p99 {:>8.2} max {:>9.2} ms",
            v.len(),
            q(0.5),
            q(0.95),
            q(0.99),
            v[v.len() - 1]
        );
    }

    fn report(title: &str, mut s: Samples) {
        println!("{title}");
        summary("in-process read", &mut s.in_process);
        summary("helper, request to result", &mut s.helper);
        summary("  of which the helper read", &mut s.helper_read);
        summary("  of which sending", &mut s.send);
        summary("  of which the rest (pipe)", &mut s.overhead);
        summary("helper starts", &mut s.spawns);
        println!("  bytes sent to the helper: {:.1} MB", s.sent_mb);
        if !s.outcomes.is_empty() {
            println!("  outcomes: {:?}", s.outcomes);
            println!(
                "  the readers disagreed on {} pages; the helper failed on {}",
                s.mismatches, s.helper_failures
            );
        }
        if s.mismatches + s.helper_failures > 0 {
            FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn record(s: &mut Samples, t: Timing, total: Duration) {
        s.helper.push(ms(total));
        s.helper_read.push(ms(t.read));
        s.send.push(ms(t.send));
        s.overhead.push(ms(
            total.saturating_sub(t.read + t.send + t.spawn.unwrap_or_default())
        ));
        if let Some(d) = t.spawn {
            s.spawns.push(ms(d));
        }
        s.sent_mb += t.sent as f64 / 1e6;
    }

    /// One page both ways, alternating which goes first.
    /// One page both ways, alternating which goes first. Their results are compared outside the
    /// timed calls: the timings mean something only if both did the same work.
    fn both(helper: &mut Helper, bytes: &Arc<Vec<u8>>, page: u32, flip: bool, s: &mut Samples) {
        let cancel = AtomicBool::new(false);
        let in_process = || {
            let t = Instant::now();
            let r = page_text(
                bytes.clone(),
                page,
                Arc::new(AtomicBool::new(false)),
                &|_| {},
            );
            (r, t.elapsed())
        };
        let mut through_helper = || {
            let t = Instant::now();
            let (r, timing) = helper.read(bytes, page, &[], &cancel, text_helper::deadline());
            (r, timing, t.elapsed())
        };
        let ((mine, d), (theirs, timing, total)) = if flip {
            let h = through_helper();
            (in_process(), h)
        } else {
            let i = in_process();
            (i, through_helper())
        };
        s.in_process.push(ms(d));
        record(s, timing, total);
        let outcome = match &mine {
            Ok(_) => "text".to_owned(),
            Err(e) => format!("{e:?}"),
        };
        *s.outcomes.entry(outcome).or_default() += 1;
        if timing.failed {
            s.helper_failures += 1;
        } else if mine != theirs {
            s.mismatches += 1;
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("--serve") {
            serve_stdio();
            return;
        }
        let Some(list) = args.get(1) else {
            eprintln!("pdf_text_bench <list of PDF paths> [pages per document] | --serve");
            std::process::exit(2);
        };
        let per_doc: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(10);
        // `--helper <exe>`: the app itself as the helper (`blazeviewer.exe --pdf-text-helper`),
        // to time its start; otherwise this example serves.
        let mut helper = match args.iter().position(|a| a == "--helper") {
            Some(i) => Helper::new(args[i + 1].clone().into(), vec!["--pdf-text-helper".into()]),
            None => Helper::new(std::env::current_exe().unwrap(), vec!["--serve".into()]),
        };
        let paths: Vec<String> = std::fs::read_to_string(list)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        // Each document is loaded only for its own reads: the reader is timed, not the disk.
        let load = |path: &str| -> Option<(Arc<Vec<u8>>, usize)> {
            let bytes = Arc::new(std::fs::read(path).ok()?);
            let pages = pdftext::Document::open_shared(bytes.clone(), &[])
                .ok()?
                .pages()
                .len();
            (pages > 0).then_some((bytes, pages))
        };

        let (mut paging, mut flip, mut documents) = (Samples::default(), false, 0);
        for path in &paths {
            let Some((bytes, pages)) = load(path) else {
                continue;
            };
            documents += 1;
            for page in 0..pages.min(per_doc) {
                both(&mut helper, &bytes, page as u32, flip, &mut paging);
                flip = !flip;
            }
        }
        println!("{documents} documents");
        if documents == 0 {
            eprintln!("no documents to read");
            std::process::exit(1);
        }
        report("paging (pages of one document in turn)", paging);

        let mut browsing = Samples::default();
        for path in &paths {
            // Loaded again: a new buffer, as a folder read gives, which the helper is sent anew.
            let Some((bytes, _)) = load(path) else {
                continue;
            };
            both(&mut helper, &bytes, 0, flip, &mut browsing);
            flip = !flip;
        }
        report("browsing (the first page of each document)", browsing);

        // A fresh helper for one small page, twenty times: what a read pays when its helper has
        // to start (the first read of a session, and the first after a crash).
        if let Some((bytes, _)) = paths
            .iter()
            .find_map(|p| load(p).filter(|(b, _)| b.len() < 1 << 20))
        {
            let mut cold = Samples::default();
            let cancel = AtomicBool::new(false);
            for _ in 0..20 {
                helper.stop();
                let t = Instant::now();
                let (theirs, timing) =
                    helper.read(&bytes, 0, &[], &cancel, text_helper::deadline());
                record(&mut cold, timing, t.elapsed());
                // Checked like the rest: a cold read must answer as in-process does.
                let mine = page_text(bytes.clone(), 0, Arc::new(AtomicBool::new(false)), &|_| {});
                if timing.failed {
                    cold.helper_failures += 1;
                } else if mine != theirs {
                    cold.mismatches += 1;
                }
            }
            report("a fresh helper's first read (a small page)", cold);
        }
        println!(
            "helper starts: {} in all, the cold starts above included",
            helper.started
        );
        if FAILED.load(std::sync::atomic::Ordering::Relaxed) {
            std::process::exit(1);
        }
    }
}

fn main() {
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
    imp::main();
}
