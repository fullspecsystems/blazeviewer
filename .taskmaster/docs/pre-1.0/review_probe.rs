//! #309. Run in a disposable export of a45ef275. No input or window required.
use blaze_app_core::{
    folder_tree::DiskTarget, fs_tree::FsTree, image_text::ImageText, scan, Action, AppCore,
    InspectorTab, Viewport,
};
use blaze_core::Playlist;
use blaze_source::{FsSource, ItemSource};
use std::{
    fs,
    hint::black_box,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

fn report(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let us = |q: usize| samples[(samples.len() - 1) * q / 100usize].as_secs_f64() * 1e6;
    println!(
        "{label:<32} n={:<5} us {:10.3} {:10.3} {:10.3}",
        samples.len(),
        us(50),
        us(95),
        us(99)
    );
}

fn time(label: &str, n: usize, mut f: impl FnMut()) {
    for _ in 0..5 {
        f()
    }
    report(
        label,
        (0..n)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .collect(),
    );
}

fn core() -> AppCore {
    let mut c = AppCore::headless(Viewport {
        width: 1920,
        height: 1080,
        scale_factor: 1.0,
    });
    c.root = PathBuf::from("/synthetic");
    c.source = Arc::new(FsSource::new(vec![c.root.join("first.jpg")]));
    c.playlist = Playlist::new(1, 1);
    c.displayed_item = Some(0);
    c
}

fn ticks() {
    let mut c = core();
    println!(
        "actions {} with a default binding {}",
        Action::ALL.len(),
        Action::ALL
            .iter()
            .filter(|&&a| !c.keymap.bindings_for(a).is_empty())
            .count()
    );
    c.native_tree = true;
    for n in [100, 1000, 10000, 50000] {
        let mut tree = FsTree::new(c.root.clone());
        tree.set_show_archives(c.settings.show_archives);
        tree.set_current(c.root.clone());
        tree.set_children(
            &c.root,
            (0..n)
                .map(|i| DiskTarget::Directory(c.root.join(format!("Trip-{i:06}"))))
                .collect(),
        );
        c.fs_tree = Some(tree);
        for show in [false, true] {
            c.folder_tree_open = show;
            time(&format!("tick children={n} open={show}"), 250, || {
                c.now = Instant::now();
                c.tick();
                c.effects.clear()
            });
            assert_eq!(c.tree_panel_visible(), show);
            assert_eq!(c.fs_tree_rows().len(), n + 1);
            assert!(c.fs_tree_io.is_none());
        }
    }
    c.folder_tree_open = false;
    c.native_inspector = true;
    c.panels.inspector = Some(InspectorTab::Text);
    for n in [1, 100, 10000] {
        c.recognized_text.insert(
            0,
            ImageText {
                lines: vec!["x".repeat(80); n],
                ..Default::default()
            },
        );
        time(&format!("tick OCR paragraphs={n}"), 250, || {
            c.now = Instant::now();
            c.tick();
            c.effects.clear()
        });
        assert_eq!(
            c.inspector_snapshot(),
            c.last_inspector_snap.clone().unwrap()
        );
    }
}

struct Slow(thread::ThreadId, AtomicUsize);
impl ItemSource for Slow {
    fn len(&self) -> usize {
        1
    }
    fn name(&self, _: usize) -> &str {
        "example.jpg"
    }
    fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
        assert_eq!(thread::current().id(), self.0);
        self.1.fetch_add(1, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(20));
        Ok(vec![0; 32])
    }
}

fn details() {
    let mut c = core();
    let src = Arc::new(Slow(thread::current().id(), AtomicUsize::new(0)));
    c.source = src.clone();
    time("details injected 20ms", 100, || {
        c.exif_cache.clear();
        c.ensure_exif_cached(0)
    });
    time("details repeated", 100, || c.ensure_exif_cached(0));
    assert_eq!(src.1.load(Ordering::Relaxed), 105);
}

fn walk(flat: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for i in 0..100 {
        let dir = if flat {
            root.to_owned()
        } else {
            root.join(format!("Trip-{i:03}"))
        };
        fs::create_dir_all(&dir).unwrap();
        for j in 0..100 {
            let ext = if j % 2 == 0 { "jpg" } else { "txt" };
            fs::write(dir.join(format!("IMG-{i:03}-{j:03}.{ext}")), []).unwrap();
        }
    }
    let mut first = Vec::new();
    let mut all = Vec::new();
    for run in 0..101 {
        let t = Instant::now();
        let mut items = scan::image_walker(root, true).filter(|e| e.is_item());
        let hit = items.next().unwrap();
        let delay = t.elapsed();
        assert_eq!(hit.file_name(), "IMG-000-000.jpg");
        assert_eq!(1 + items.count(), 10000);
        if run > 0 {
            first.push(delay);
            all.push(t.elapsed())
        }
    }
    report(&format!("walker flat={flat} first"), first);
    report(&format!("walker flat={flat} all"), all);
    let (tx, rx) = std::sync::mpsc::channel();
    scan::stream_scan(
        vec![root.to_owned()],
        true,
        scan::Shown::ALL,
        blaze_core::open::Cursor::First,
        root.to_owned(),
        Some(root.to_owned()),
        1,
        scan::ScanProgress::new(),
        tx,
    );
    let mut last = 0;
    for (_, update) in rx {
        if let scan::ScanUpdate::Batch(batch) = update {
            last = batch.source.len();
        }
    }
    println!("walker 10000, playlist {last}");
    assert_eq!(last, 5000);
}

fn query(n: usize) {
    let names: Vec<_> = (0..n)
        .map(|i| {
            format!(
                "Travel/Trip-{:04}/Day-{:02}/IMG-{i:07}.JPG",
                i / 1000,
                i % 31
            )
        })
        .collect();
    let lower = || {
        names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect::<Vec<_>>()
    };
    let folded = lower();
    println!(
        "paths {n} extra string bytes incl headers {} (no allocator overhead)",
        folded.iter().map(String::capacity).sum::<usize>()
            + folded.capacity() * size_of::<String>()
    );
    let q = black_box("day-17");
    let a = || {
        names
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.to_ascii_lowercase().contains(q).then_some(i))
            .collect::<Vec<_>>()
    };
    let b = || {
        folded
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.contains(q).then_some(i))
            .collect::<Vec<_>>()
    };
    assert_eq!(a(), b());
    for i in 0..2 {
        let f = |k| if k == 0 { a() } else { b() };
        time(&format!("filter {n} prepared={}", i == 1), 100, || {
            black_box(f(i));
        });
    }
    let mut c = core();
    c.source = Arc::new(FsSource::new(
        names
            .iter()
            .map(|s| Path::new("/synthetic").join(s))
            .collect(),
    ));
    c.playlist = Playlist::new(n, 1);
    c.select_all();
    assert_eq!(c.selection.len(), n);
    let mut at = 0;
    time(&format!("selected random x16 {n}"), 100, || {
        for _ in 0..16 {
            at = c.selection.random(at, false, 1).unwrap()
        }
        black_box(at);
    });
}

fn words() {
    use blaze_app_core::transcription::{plan::Spans, text::Page, Word};
    let words = [" Rush,", " brush", " rushing", " RUSH."]
        .into_iter()
        .enumerate()
        .map(|(i, text)| Word {
            start: Duration::from_secs(i as u64),
            end: Duration::from_millis(1000 * i as u64 + 400),
            text: text.to_owned(),
        })
        .collect::<Vec<_>>();
    let mut spans = Spans::default();
    spans.add(Duration::ZERO, Duration::from_secs(4));
    let page = Page::of_words(&words, &spans, &[]);
    let hits = page.find("Rush");
    let times: Vec<_> = hits.iter().map(|m| m.at.as_secs()).collect();
    println!("Rush substring times {times:?}");
    assert_eq!(times, [0, 1, 2, 3]);
}

// Simulate exactly one directory completion, delayed until the tree has gone away.
// Count requested wakes, not host calls or CPU use. No live threads touch the tree.
fn pending_tree() {
    use blaze_app_core::{app_core::FsTreeIo, CoreEffect};
    for command in ["visible", "hide", "close", "strip"] {
        let mut c = core();
        c.native_tree = true;
        c.native_thumbs = true;
        c.folder_tree_open = true;
        let mut t = FsTree::new(c.root.clone());
        t.set_current(c.root.clone());
        t.set_show_archives(c.settings.show_archives);
        c.fs_tree = Some(t);
        let (tx, rx) = std::sync::mpsc::channel();
        c.fs_tree_io = Some(FsTreeIo {
            tx: tx.clone(),
            rx,
            pending: [c.root.clone()].into(),
        });
        match command {
            "hide" => c.toggle_panels(),
            "close" => c.toggle_folder_tree(),
            "strip" => c.toggle_thumbnails(),
            _ => {}
        }
        tx.send((c.root.clone(), vec![])).unwrap();
        let mut wakes = 0;
        for _ in 0..120 {
            c.effects.clear();
            c.now += c.frame_interval;
            c.tick();
            if c.effects
                .iter()
                .any(|e| matches!(e,CoreEffect::SetWake(Some(at)) if *at <= c.now+c.frame_interval))
            {
                wakes += 1;
            }
        }
        let remaining = c.fs_tree_io.as_ref().map_or(0, |io| io.pending.len());
        let pending = c.work_pending();
        if command == "hide" {
            c.toggle_panels()
        } else if command != "visible" {
            c.toggle_folder_tree()
        }
        c.now += c.frame_interval;
        c.tick();
        println!(
            "{command} wakes={wakes}/120 pending={pending} remaining={remaining} after reveal={}",
            c.work_pending()
        );
        assert_eq!(c.fs_tree_io.as_ref().unwrap().pending.len(), 0);
    }
}

fn main() {
    pending_tree();
    if std::env::args().any(|s| s == "--idle-only") {
        return;
    }
    words();
    println!("microseconds p50 p95 p99");
    ticks();
    details();
    for flat in [false, true] {
        walk(flat)
    }
    for n in [10000, 100000, 1000000] {
        query(n)
    }
}
