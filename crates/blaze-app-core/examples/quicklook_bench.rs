//! Time the Quick Look extension's preview path over folders of files (task #172, Phase 4).
//! The same calls the extension makes through `blaze-mac-ffi`, at the same sizes: the formats read
//! whole through `blaze_decode::preview::render`, the path-read ones (comics, video posters, video
//! facts) through `blaze_app_core::file_preview`. Not shipped; prints durations and file names to
//! the terminal only.
//!
//! ```sh
//! cargo run --release -p blaze-app-core --features ffvideo --example quicklook_bench -- DIR... [--runs N]
//! ```
//!
//! Per format: files, results by outcome, p50/p95/p99/max of each file's best-of-runs time (the
//! render work itself; the extension's process start, ~70-140 ms cold, comes on top), the
//! slowest files, and the process's peak resident memory.

use std::path::{Path, PathBuf};
use std::time::Instant;

use blaze_app_core::file_preview;
use blaze_decode::preview::{render, PreviewError, PreviewFormat, PreviewLimits};

fn format_of(path: &Path) -> Option<PreviewFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "dxf" => PreviewFormat::Dxf,
        "dwg" => PreviewFormat::Dwg,
        "3mf" => PreviewFormat::ThreeMf,
        "step" | "stp" => PreviewFormat::Step,
        "qoi" => PreviewFormat::Qoi,
        "pnm" | "pam" => PreviewFormat::Pnm,
        "ff" => PreviewFormat::Farbfeld,
        "lbx" => PreviewFormat::Label,
        "cbz" => PreviewFormat::ComicZip,
        "cbr" => PreviewFormat::ComicRar,
        "mkv" | "webm" | "avi" | "wmv" | "asf" => PreviewFormat::Video,
        _ => return None,
    })
}

/// The process's peak resident memory in MB (macOS only: blaze-app-core depends on `libc` there).
#[cfg(target_os = "macos")]
fn peak_rss_mb() -> Option<f64> {
    // SAFETY: a zeroed rusage is a valid out-buffer for getrusage.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: RUSAGE_SELF with a valid buffer.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    // macOS reports bytes.
    Some(ru.ru_maxrss as f64 / 1048576.0)
}

#[cfg(not(target_os = "macos"))]
fn peak_rss_mb() -> Option<f64> {
    None
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if format_of(&p).is_some() {
            out.push(p);
        }
    }
}

fn label(r: &Result<(), PreviewError>) -> &'static str {
    match r {
        Ok(()) => "ok",
        Err(PreviewError::TooLarge) => "too-large",
        Err(PreviewError::Unreadable) => "unreadable",
        Err(PreviewError::Empty) => "empty",
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((p * (sorted.len() - 1) as f64).round() as usize).min(sorted.len() - 1)]
}

fn main() {
    let mut dirs = Vec::new();
    let mut runs = 3usize;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--runs" {
            runs = args.next().and_then(|n| n.parse().ok()).unwrap_or(3).max(1);
        } else {
            dirs.push(PathBuf::from(a));
        }
    }
    let mut files = Vec::new();
    for d in &dirs {
        walk(d, &mut files);
    }
    // The extension's sizes: 2560 x 1600 for pictures, 1600 x 1600 for a video's poster.
    let pictures = PreviewLimits::for_size(2560, 1600);
    let posters = PreviewLimits::for_size(1600, 1600);

    // (format name, file, best ms, outcome)
    let mut rows: Vec<(String, PathBuf, f64, &'static str)> = Vec::new();
    for path in &files {
        let format = format_of(path).expect("filtered above");
        let mut best = f64::MAX;
        let mut outcome = "ok";
        for _ in 0..runs {
            let t0 = Instant::now();
            let r: Result<(), PreviewError> = if format.reads_from_path() {
                let limits = if format == PreviewFormat::Video {
                    &posters
                } else {
                    &pictures
                };
                file_preview::render_file(format, path, limits).map(|_| ())
            } else {
                match std::fs::read(path) {
                    Ok(b) if b.len() > pictures.max_input_bytes => Err(PreviewError::TooLarge),
                    Ok(b) => render(format, &b, &pictures).map(|_| ()),
                    Err(_) => Err(PreviewError::Unreadable),
                }
            };
            best = best.min(t0.elapsed().as_secs_f64() * 1e3);
            outcome = label(&r);
        }
        rows.push((format!("{format:?}"), path.clone(), best, outcome));
        if format == PreviewFormat::Video {
            let mut best = f64::MAX;
            for _ in 0..runs {
                let t0 = Instant::now();
                let facts = file_preview::video_facts(path);
                best = best.min(t0.elapsed().as_secs_f64() * 1e3);
                outcome = if facts.is_empty() { "empty" } else { "ok" };
            }
            rows.push(("VideoFacts".into(), path.clone(), best, outcome));
        }
    }

    let mut kinds: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    kinds.sort();
    kinds.dedup();
    println!(
        "{:<11} {:>5}  {:<38} {:>8} {:>8} {:>8} {:>8}",
        "format", "files", "outcomes", "p50 ms", "p95 ms", "p99 ms", "max ms"
    );
    for k in &kinds {
        let these: Vec<_> = rows.iter().filter(|r| &r.0 == k).collect();
        let mut ms: Vec<f64> = these.iter().map(|r| r.2).collect();
        ms.sort_by(|a, b| a.total_cmp(b));
        let mut outcomes: Vec<&str> = these.iter().map(|r| r.3).collect();
        outcomes.sort();
        let mut summary = Vec::new();
        for o in ["ok", "too-large", "unreadable", "empty"] {
            let n = outcomes.iter().filter(|x| **x == o).count();
            if n > 0 {
                summary.push(format!("{o} {n}"));
            }
        }
        println!(
            "{:<11} {:>5}  {:<38} {:>8.1} {:>8.1} {:>8.1} {:>8.1}",
            k,
            these.len(),
            summary.join(", "),
            pct(&ms, 0.5),
            pct(&ms, 0.95),
            pct(&ms, 0.99),
            pct(&ms, 1.0)
        );
    }
    let mut slow: Vec<_> = rows.iter().collect();
    slow.sort_by(|a, b| b.2.total_cmp(&a.2));
    println!("\nslowest:");
    for r in slow.iter().take(8) {
        println!(
            "  {:>8.1} ms  {:<11} {:<10} {}",
            r.2,
            r.0,
            r.3,
            r.1.display()
        );
    }
    if let Some(mb) = peak_rss_mb() {
        println!("\npeak resident memory: {mb:.0} MB");
    }
}
