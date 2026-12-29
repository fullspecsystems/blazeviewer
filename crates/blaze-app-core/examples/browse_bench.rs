//! Browse, timed without a window (task #260): what typing in the filter costs the app's own thread, how long until the
//! rows are there, and what's left when it's closed or idle. For comparing two builds on the same machine.
//!
//!     cargo run --release -p blaze-app-core --example browse_bench
//!
//! Made-up names only: it opens no file and writes nothing. With a folder behind it, that folder is looked into instead,
//! as somebody would who digs through a tree, and still no file is opened. Dev tool.

use blaze_app_core::app_core::Nav;
use blaze_app_core::browse::{At, Sort, SortBy};
use blaze_app_core::{AppCore, CoreEffect, Viewport};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WORDS: [&str; 8] = [
    "Lake",
    "sunset",
    "IMG",
    "Café",
    "Concert",
    "Anniversary dinner",
    "DSC",
    "e\u{301}cole",
];

fn main() {
    if let Some(folder) = std::env::args_os().nth(1) {
        return look_into(folder.into());
    }
    for files in [1_000, 10_000, 100_000] {
        println!("\n{files} files");
        let mut core = open(files);
        report("closed: tick", &mut ticks(&mut core));
        let asked = Instant::now();
        core.show_browse(true);
        let (mut own, mut all) = (Vec::new(), Vec::new());
        wait(&mut core);
        println!("  first opened: rows after {:.2} ms", ms(asked.elapsed()));
        report("open, idle: tick", &mut ticks(&mut core));
        // Typed and deleted again, letter by letter.
        let typed = [
            "l", "la", "lak", "lake", "lake 1", "lake", "la", "", "c", "ca", "cafe", "zzz", "",
        ];
        for text in typed.iter().cycle().take(typed.len() * 20) {
            type_it(&mut core, |c| c.browse_set_filter(text), &mut own, &mut all);
        }
        report("typing: own thread", &mut own);
        report("typing: rows after", &mut all);
        let (mut own, mut all) = (Vec::new(), Vec::new());
        for i in 0..100 {
            let by = [SortBy::Name, SortBy::Folder][i % 2];
            let sort = Sort {
                by,
                reversed: i % 4 > 1,
            };
            type_it(&mut core, |c| c.browse_set_sort(sort), &mut own, &mut all);
        }
        report("sorting: rows after", &mut all);
        let mut draws = Vec::new();
        for i in 0..500 {
            let t = Instant::now();
            let view = core.browse_view();
            for row in 0..40 {
                std::hint::black_box(core.browse_row((i * 37 + row) % view.rows));
            }
            draws.push(t.elapsed());
        }
        report("40 rows to draw", &mut draws);
        let mut moves = Vec::new();
        for _ in 0..500 {
            let t = Instant::now();
            core.browse_move_focus(files as isize / 400 + 1);
            moves.push(t.elapsed());
        }
        report("arrow key", &mut moves);
        let version = core.browse_view().version;
        let t = Instant::now();
        core.browse_check_all(version);
        println!("  checking all: {:.2} ms", ms(t.elapsed()));
        let t = Instant::now();
        core.browse_check(
            At {
                version,
                row: files / 2,
            },
            false,
        );
        println!(
            "  checking one with the others checked: {:.2} ms",
            ms(t.elapsed())
        );
        core.deselect_all();
        report("open: Next", &mut steps(&mut core));
        core.show_browse(false);
        report("closed again: tick", &mut ticks(&mut core));
        let t = Instant::now();
        core.show_browse(true);
        let there = core.browse_view().rows;
        println!(
            "  opened again: {there} rows after {:.3} ms",
            ms(t.elapsed())
        );
    }
}

/// How long a folder on disk takes until its rows are there, with the sizes and dates of the first forty, and what it
/// costs the app's own thread meanwhile.
fn look_into(folder: PathBuf) {
    let mut core = open(10);
    core.show_browse(true);
    wait(&mut core);
    let (mut first, mut again, mut own, mut facts) = (vec![], vec![], vec![], vec![]);
    for round in 0..10 {
        let t = Instant::now();
        core.browse_to(folder.clone());
        let asked = t.elapsed();
        let ticks = wait(&mut core);
        if round == 0 {
            println!(
                "asking took {:.3} ms, the longest tick {:.3} ms",
                ms(asked),
                ms(ticks)
            );
        }
        own.push(asked.max(ticks));
        if round == 0 {
            first.push(t.elapsed())
        } else {
            again.push(t.elapsed())
        }
        let view = core.browse_view();
        if round == 0 {
            println!(
                "{} folders, {} files",
                view.folders,
                view.rows - view.folders
            );
        }
        let Some(last) = view.rows.checked_sub(1) else {
            return println!("{:?}", view.trouble);
        };
        let row = |row| At {
            version: view.version,
            row,
        };
        let t = Instant::now();
        // Sizes and dates only: no folder of made-up files has pictures to decode.
        core.browse_in_view(row(0), row(last.min(39)), 128);
        while core.browse_facts(last.min(39)).is_none() {
            tick(&mut core);
        }
        facts.push(t.elapsed());
        core.browse_up();
        wait(&mut core);
    }
    report("first time: rows after", &mut first);
    report("again: rows after", &mut again);
    report("own thread, longest", &mut own);
    report("sizes and dates of 40", &mut facts);
    go_through(folder);
}

/// The viewer goes from photo to photo in the same folder, and Browse's mark and its selected row go along.
fn go_through(folder: PathBuf) {
    let scan = blaze_core::open::Source::Scan {
        roots: vec![folder.clone()],
        recursive: false,
    };
    let mut core = open(10);
    let first = blaze_core::open::Cursor::First;
    let found = blaze_app_core::scan::resolve_scan(&scan, &first, core.settings.shown(), None);
    core.rebuild_playlist(found.source, folder.clone(), Some(folder), false, 0);
    core.show_browse(true);
    wait(&mut core);
    let files = core.source.len();
    for (what, by) in [("beside", 1), ("anywhere", 7919)] {
        photos_go_by(&mut core, what, by, files);
    }
}

fn photos_go_by(core: &mut AppCore, what: &str, by: usize, files: usize) {
    let (mut own, mut draws) = (Vec::new(), Vec::new());
    for i in 0..500 {
        core.displayed_item = Some((files / 2 + i * by) % files);
        core.now = Instant::now();
        let t = Instant::now();
        core.tick_browse(core.now);
        own.push(t.elapsed());
        let t = Instant::now();
        std::hint::black_box(core.browse_view());
        draws.push(t.elapsed());
        core.effects.clear();
    }
    report(&format!("the next photo is {what}: own thread"), &mut own);
    report("  asking the state", &mut draws);
}

fn open(files: usize) -> AppCore {
    let name = |i: usize| format!("/nowhere/trip/{} {:06}.jpg", WORDS[i * 7 % WORDS.len()], i);
    let mut paths: Vec<PathBuf> = (0..files).map(|i| PathBuf::from(name(i))).collect();
    paths.sort();
    let mut core = AppCore::headless(Viewport {
        width: 1,
        height: 1,
        scale_factor: 1.0,
    });
    core.persist_prefs = false;
    let deck = Arc::new(blaze_source::FsSource::new(paths));
    core.rebuild_playlist(deck, PathBuf::from("/nowhere/trip"), None, false, 0);
    core.displayed_item = core.playlist.current();
    core.target_item = core.displayed_item;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(200) {
        tick(&mut core);
    }
    core
}

fn tick(core: &mut AppCore) -> (Duration, bool) {
    core.now = Instant::now();
    let t = Instant::now();
    core.tick();
    let took = t.elapsed();
    let woken = core
        .effects
        .iter()
        .any(|e| matches!(e, CoreEffect::SetWake(Some(_))));
    core.effects.clear();
    (took, woken)
}

fn ticks(core: &mut AppCore) -> Vec<Duration> {
    let all: Vec<_> = (0..20_000).map(|_| tick(core)).collect();
    let woken = all.iter().filter(|(_, w)| *w).count();
    if woken > 0 {
        println!("  {woken} of {} ticks asked to be woken", all.len());
    }
    all.into_iter().map(|(t, _)| t).collect()
}

fn steps(core: &mut AppCore) -> Vec<Duration> {
    let step = |_| {
        core.displayed_item = core.target_item; // as if it had been drawn
        core.now = Instant::now();
        let t = Instant::now();
        core.advance(Nav::Forward);
        let took = t.elapsed();
        tick(core);
        took
    };
    (0..500).map(step).collect()
}

fn wait(core: &mut AppCore) -> Duration {
    let mut own = Duration::ZERO;
    loop {
        own = own.max(tick(core).0);
        if !core.browse_view().pending {
            return own;
        }
    }
}

fn type_it(
    core: &mut AppCore,
    what: impl Fn(&mut AppCore),
    own: &mut Vec<Duration>,
    all: &mut Vec<Duration>,
) {
    let t = Instant::now();
    what(core);
    let asked = t.elapsed();
    let longest = wait(core);
    all.push(t.elapsed());
    own.push(asked.max(longest));
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn report(what: &str, times: &mut [Duration]) {
    times.sort();
    let at = |q: f64| ms(times[((times.len() - 1) as f64 * q) as usize]);
    println!(
        "  {what}: p50 {:.4}  p95 {:.4}  p99 {:.4}  most {:.3} ms  ({})",
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0),
        times.len()
    );
}
