//! #309. No input or window required. Run in a disposable export.
//!
//! Rafael wrote it for a45ef275 (at 3da22636) and then b079ca43 (at 76cd8a2f). Rowan's changes for the fixes after that are
//! marked "Since the recheck". The calls of the core are the same ones, so its answers can be compared.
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
        atomic::{AtomicBool, AtomicUsize, Ordering},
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

fn ticks(connected: bool) {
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
        if connected {
            let (tx, rx) = std::sync::mpsc::channel();
            c.fs_tree_io = Some(blaze_app_core::app_core::FsTreeIo {
                tx,
                rx,
                pending: Default::default(),
                asked: None,
                looked_at: 0,
                waiting: Vec::new(),
            });
        }
        for show in [false, true] {
            c.folder_tree_open = show;
            time(&format!("tick children={n} open={show}"), 250, || {
                c.now = Instant::now();
                c.tick();
                c.effects.clear()
            });
            assert_eq!(c.tree_panel_visible(), show);
            assert_eq!(c.fs_tree_rows().len(), n + 1);
            assert_eq!(c.fs_tree_io.is_some(), connected);
        }
        if let Some(io) = &c.fs_tree_io {
            assert_eq!(io.looked_at, c.fs_tree_version());
            assert!(io.pending.is_empty());
        }
        let rows = c.fs_tree_rows();
        assert!(Arc::ptr_eq(&rows, &c.fs_tree_rows()));
    }
    if connected {
        return;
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
        assert_ne!(thread::current().id(), self.0);
        self.1.fetch_add(1, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(20));
        Ok(vec![0; 32])
    }
}

fn wait(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "probe timed out");
        thread::sleep(Duration::from_millis(1));
    }
}

fn finish(c: &mut AppCore) {
    wait(|| {
        c.poll_details_probe();
        c.details_probe.is_none()
    });
}

fn details() {
    let mut c = core();
    let src = Arc::new(Slow(thread::current().id(), AtomicUsize::new(0)));
    c.source = src.clone();
    c.native_inspector = true;
    c.panels.inspector = Some(InspectorTab::Details);
    let (mut calls, mut completions) = (vec![], vec![]);
    for i in 0..105 {
        c.exif_cache.clear();
        c.effects.clear();
        c.now = Instant::now();
        let start = Instant::now();
        c.ensure_exif_cached(0);
        let call = start.elapsed();
        finish(&mut c);
        let elapsed = start.elapsed();
        assert_eq!(c.exif_cache[&0].size, 32);
        if i >= 5 {
            calls.push(call);
            completions.push(elapsed);
        }
    }
    report("details injected 20ms, caller", calls);
    report("details through poll", completions);
    time("details repeated", 100, || c.ensure_exif_cached(0));
    assert_eq!(src.1.load(Ordering::Relaxed), 105);
}

// Moving up keeps outstanding reads for the old subtree. Simulate both reply orders.
fn up_during_read() {
    for parent_first in [false, true] {
        let mut c = core();
        c.native_tree = true;
        c.folder_tree_open = true;
        let root = c.root.clone();
        let parent = root.parent().unwrap().to_owned();
        let child = root.join("child");
        let mut t = FsTree::new(root.clone());
        t.set_current(root.clone());
        t.set_show_archives(c.settings.show_archives);
        c.fs_tree = Some(t);
        let (tx, rx) = std::sync::mpsc::channel();
        c.fs_tree_io = Some(blaze_app_core::app_core::FsTreeIo {
            tx: tx.clone(),
            rx,
            pending: [root.clone()].into(),
            asked: Some(c.now),
            looked_at: 0,
            waiting: Vec::new(),
        });
        let version = c.fs_tree_version();
        c.fs_tree_extend_up();
        assert_ne!(version, c.fs_tree_version());
        c.fs_tree_io
            .as_mut()
            .unwrap()
            .pending
            .insert(parent.clone());
        let mut replies = [
            (parent.clone(), root.clone()),
            (root.clone(), child.clone()),
        ];
        if !parent_first {
            replies.reverse();
        }
        for (path, folder) in replies {
            tx.send((path, vec![DiskTarget::Directory(folder)]))
                .unwrap();
            c.tick();
        }
        let rows = c.fs_tree_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(*rows[0].path, *parent);
        assert!(rows[1].is_current && rows[1].expanded);
        assert_eq!(*rows[2].path, *child);
        assert!(c.fs_tree_io.as_ref().unwrap().pending.is_empty());
    }
    println!("up during read: both reply orders passed");
}

// Keep the current folder and expansion fixed while a streaming batch arrives.
fn badges() {
    let mut c = core();
    c.native_tree = true;
    c.folder_tree_open = true;
    c.recursive = true;
    let mut t = FsTree::new(c.root.clone());
    t.set_show_archives(c.settings.show_archives);
    t.set_children(&c.root, vec![]);
    c.fs_tree = Some(t);
    c.tick();
    let before = c.fs_tree_rows()[0].count;
    assert_eq!(before, Some(1));
    let version = c.fs_tree_version();
    c.extend_playlist(Arc::new(FsSource::new(vec![
        c.root.join("first.jpg"),
        c.root.join("second.jpg"),
    ])));
    for _ in 0..5 {
        c.tick();
    }
    assert_eq!(c.source.len(), 2);
    println!(
        "badge {before:?} -> {:?}, items {}, unchanged version {}",
        c.fs_tree_rows()[0].count,
        c.source.len(),
        version == c.fs_tree_version()
    );
}

// Shared bytes can be inside a blocking read when its consumer disappears.
// Only the first N calls wait. A deadline also releases them if a check fails.
#[derive(Default)]
struct Gate {
    limit: usize,
    started: AtomicUsize,
    open: AtomicBool,
    bytes: Vec<u8>,
}
impl ItemSource for Gate {
    fn len(&self) -> usize {
        self.limit
    }
    fn name(&self, i: usize) -> &str {
        ["a.jpg", "b.jpg", "c.jpg"][i]
    }
    fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
        if self.started.fetch_add(1, Ordering::SeqCst) < self.limit {
            let until = Instant::now() + Duration::from_secs(10);
            while !self.open.load(Ordering::SeqCst) && Instant::now() < until {
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(self.bytes.clone())
    }
}

// `n` items, of which `held` are being read.
fn gated(n: usize, held: usize) -> (AppCore, Arc<Gate>) {
    let mut c = core();
    let gate = Arc::new(Gate {
        limit: n,
        bytes: photo("Canon"),
        ..Gate::default()
    });
    c.native_inspector = true;
    c.panels.inspector = Some(InspectorTab::Details);
    c.source = gate.clone();
    c.playlist = Playlist::new(n, 1);
    for i in 0..held {
        c.displayed_item = Some(i);
        c.ensure_exif_cached(i);
        wait(|| gate.started.load(Ordering::SeqCst) == i + 1);
    }
    (c, gate)
}

// A synthetic Make field in front of the repository's small JPEG fixture.
fn photo(make: &str) -> Vec<u8> {
    let jpeg = include_bytes!("../tests/fixtures/orient6.jpg");
    let mut tiff = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0".to_vec();
    tiff.extend((make.len() as u32 + 1).to_le_bytes());
    tiff.extend(26u32.to_le_bytes());
    tiff.extend([0; 4]);
    tiff.extend(make.as_bytes());
    tiff.push(0);
    let mut bytes = b"\xff\xd8\xff\xe1".to_vec();
    bytes.extend((tiff.len() as u16 + 8).to_be_bytes());
    bytes.extend(b"Exif\0\0");
    bytes.extend(tiff);
    bytes.extend(&jpeg[2..]);
    bytes
}

fn copies(c: &AppCore) -> Vec<&str> {
    use blaze_app_core::{contract::ClipboardPayload, CoreEffect};
    c.effects
        .iter()
        .filter_map(|e| match e {
            CoreEffect::WriteClipboard(ClipboardPayload::Text { text, .. }) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

// Since the recheck a source gets two of the four threads, so three reads inside it never begin. Two are stuck in there, and
// a third wants to be.
fn saturated() {
    let stuck = blaze_app_core::readers::Readers::IN_ONE_PLACE;
    let (mut c, gate) = gated(3, stuck);
    c.displayed_item = Some(stuck);
    c.ensure_exif_cached(stuck);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.jpg");
    fs::write(&path, photo("Nikon")).unwrap();
    // A new deck invalidates all three old probes but keeps the same reader queue.
    c.rebuild_playlist(
        Arc::new(FsSource::new(vec![path])),
        dir.path().into(),
        None,
        false,
        0,
    );
    c.copy_image_details();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        c.now = Instant::now();
        c.poll_details_probe();
        thread::sleep(Duration::from_millis(1));
    }
    println!(
        "fresh deck after 500ms: {:?}, copied {}, reads that began in the old one {}",
        c.exif_cache[&0].probe_state,
        copies(&c).len(),
        gate.started.load(Ordering::SeqCst)
    );
    gate.open.store(true, Ordering::SeqCst);
    finish(&mut c);
    assert_eq!(copies(&c).len(), 1);
    assert!(copies(&c)[0].contains("Nikon"));
    println!("after release: new facts only");
}

fn replacement() {
    let mut c = core();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.jpg");
    fs::write(&path, photo("Canon")).unwrap();
    let source = Arc::new(FsSource::new(vec![path.clone()]));
    c.source = source.clone();
    c.copy_image_details();
    // Wait until the worker has dropped its own source reference. Do not poll yet.
    wait(|| Arc::strong_count(&source) == 2);
    fs::write(&path, photo("Nikon")).unwrap();
    finish(&mut c);
    c.copy_image_details();
    finish(&mut c); // Since the recheck a copy looks at the file first.
    println!(
        "same path: {} stale copies of {}",
        copies(&c).iter().filter(|s| s.contains("Canon")).count(),
        copies(&c).len()
    );
    c.rebuild_playlist(source, dir.path().into(), None, false, 0);
    c.copy_image_details();
    finish(&mut c);
    assert!(copies(&c).last().unwrap().contains("Nikon"));
}

// Run both consumers while Details' first read is still outstanding.
struct Echo;
impl blaze_app_core::describe::HostDescriber for Echo {
    fn availability(&self) -> Result<(), String> {
        Ok(())
    }
    fn describe(
        &self,
        _: &blaze_app_core::describe::PreparedImage,
        prompt: &str,
        _: u32,
    ) -> Result<String, blaze_app_core::describe::DescribeError> {
        Ok(prompt.into())
    }
}

fn consumers() {
    use blaze_app_core::CoreEffect;
    let (mut c, gate) = gated(1, 1);
    c.copy_image_details();
    c.settings.describe_backend = blaze_app_core::settings::DescribeBackend::AppleOnDevice;
    c.host_describer = Some(Arc::new(Echo));
    c.describe_image();
    // Since the recheck: an export that keeps the metadata, while Details is still waiting for them.
    let mut settings = blaze_app_core::export_panel::ExportSettings {
        strip_metadata: false,
        ..Default::default()
    };
    settings.keep.camera = true;
    c.export_cmd(settings);
    let panel = |c: &AppCore| {
        c.effects.iter().find_map(|e| match e {
            CoreEffect::ShowSavePanel { request_id, .. } => Some(*request_id),
            _ => None,
        })
    };
    wait(|| {
        c.poll_export();
        panel(&c).is_some()
    });
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("export.png");
    c.save_panel_resolved(panel(&c).unwrap(), Some(out.clone()));
    wait(|| {
        c.poll_export();
        !c.export.busy()
    });
    let png = fs::read(out).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    let (kept, _) = blaze_decode::read_exif_facts(&png, &[], 256);
    assert!(kept.contains(&("Make".into(), "Canon".into())), "{kept:?}");
    wait(|| {
        c.poll_describe_scan();
        c.descriptions.contains_key(&0)
    });
    assert!(c.descriptions[&0].as_ref().unwrap().contains("Canon"));
    assert!(copies(&c).is_empty() && c.details_probe.is_some());
    gate.open.store(true, Ordering::SeqCst);
    finish(&mut c);
    assert_eq!(copies(&c).len(), 1);
    assert!(copies(&c)[0].contains("Canon"));
    println!(
        "export, mock prompt and delayed copy passed, {} source reads",
        gate.started.load(Ordering::SeqCst)
    );
}

struct KnownSize(bool, Vec<u8>);
impl ItemSource for KnownSize {
    fn len(&self) -> usize {
        1
    }
    fn name(&self, _: usize) -> &str {
        "test.jpg"
    }
    fn size_hint(&self, _: usize) -> Option<u64> {
        Some(self.1.len() as u64)
    }
    fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
        if self.0 {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(self.1.clone())
        }
    }
}

fn failure() {
    let plain = blaze_encode::encode_jpeg_rgba8(&[255; 64], 4, 4, 90).unwrap();
    let details = blaze_app_core::media_details::of_photo(plain.len() as u64, &plain);
    assert!(details.fields.is_empty() && details.gen.is_none());
    let read = |failed| {
        let mut c = core();
        c.source = Arc::new(KnownSize(failed, plain.clone()));
        c.native_toast = true;
        c.copy_image_details();
        finish(&mut c);
        let body = c.details_panel().copy_text();
        let copy = copies(&c)[0].to_owned();
        c.copy_generation_prompt();
        finish(&mut c); // Since the recheck a file that couldn't be read is tried again.
        println!(
            "{:?}, generation copy: {}",
            c.exif_cache[&0].probe_state,
            c.toast_native.as_ref().unwrap().message
        );
        (body, copy)
    };
    let (good, a) = read(false);
    let (bad, b) = read(true);
    println!("same panel {}, same Copy Details {}", good == bad, a == b);
}

fn facts() {
    let bytes = photo("Canon");
    let parse = || blaze_app_core::media_details::of_photo(bytes.len() as u64, &bytes);
    time("parse one-tag photo", 1000, || {
        black_box(parse());
    });
    let d = parse();
    let inline = size_of_val(&d);
    let fields = size_of_val(d.fields.as_slice())
        + d.fields
            .iter()
            .map(|(a, b)| a.len() + b.len())
            .sum::<usize>();
    let text = "x".repeat(16384);
    let parameters = format!("{text}\nNegative prompt: {text}\nSteps: 20, Seed: 7, Sampler: Euler");
    let parsed =
        blaze_app_core::genmeta::parse(&[("parameters".into(), parameters)], None).unwrap();
    let prompts = [parsed.positive, parsed.negative]
        .into_iter()
        .map(|p| p.unwrap().text.unwrap().len())
        .sum::<usize>();
    println!("bytes: inline {inline}, one-tag payload >= {fields}, two long prompts {prompts}");
}

fn retention() {
    let mut c = core();
    let text = "x".repeat(16384);
    let parameters = format!("{text}\nNegative prompt: {text}\nSteps: 20, Seed: 7, Sampler: Euler");
    let meta = blaze_app_core::genmeta::parse(&[("parameters".into(), parameters)], None).unwrap();
    let details = blaze_app_core::app_core::ItemDetails::ready(1, vec![]).with_gen(Some(meta));
    for i in 0..1280 {
        c.exif_cache.insert(i, details.clone());
    }
    c.tick();
    let before = c.exif_cache.len();
    c.exif_cache.insert(1280, details);
    c.tick();
    println!(
        "cache at 1280: {before}, after 1281: {}, bytes {}",
        c.exif_cache.len(),
        c.exif_cache.bytes()
    );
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
            asked: Some(c.now),
            looked_at: 0,
            waiting: Vec::new(),
        });
        match command {
            "hide" => c.toggle_panels(),
            "close" => c.toggle_folder_tree(),
            "strip" => c.toggle_thumbnails(),
            _ => {}
        }
        // Let the strip's independent thumbnail work settle before the controlled reply.
        if command == "strip" {
            wait(|| {
                c.now += c.frame_interval;
                c.tick();
                !c.work_pending()
            });
        }
        tx.send((c.root.clone(), vec![])).unwrap();
        let mut wakes = 0;
        let mut deadlines = 0;
        for _ in 0..120 {
            c.effects.clear();
            c.now += c.frame_interval;
            c.tick();
            deadlines += usize::from(
                c.effects
                    .iter()
                    .any(|e| matches!(e, CoreEffect::SetWake(Some(_)))),
            );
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
            "{command} wakes={wakes}/120 any={deadlines} pending={pending} remaining={remaining} after reveal={}",
            c.work_pending()
        );
        assert_eq!(c.fs_tree_io.as_ref().unwrap().pending.len(), 0);
    }
}

fn main() {
    if std::env::args().any(|s| s == "--connected-tree") {
        ticks(true);
        retention();
        return;
    }
    pending_tree();
    if std::env::args().any(|s| s == "--idle-only") {
        return;
    }
    up_during_read();
    badges();
    saturated();
    replacement();
    consumers();
    failure();
    if std::env::args().any(|s| s == "--checks-only") {
        return;
    }
    words();
    facts();
    println!("microseconds p50 p95 p99");
    ticks(false);
    details();
    for flat in [false, true] {
        walk(flat)
    }
    for n in [10000, 100000, 1000000] {
        query(n)
    }
}
