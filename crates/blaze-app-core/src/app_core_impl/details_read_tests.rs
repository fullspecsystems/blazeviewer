//! What a photo's file says about it, from a source that's slow (task #312). It's read on a worker, and never while
//! somebody waits for the next key.

use super::*;
use crate::app_core_impl::test_support::{clipboard_text_effects, test_core, wait_for_details};
use crate::media_details::ProbeState;
use crate::overlay::InspectorTab;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

/// Photos as in an archive, without files of their own. Reading one takes until somebody opens the gate.
struct Slow {
    names: Vec<String>,
    file: Mutex<Vec<u8>>,
    open: AtomicBool,
    broken: AtomicBool,
    reads: AtomicUsize,
    now: AtomicUsize,
    most: AtomicUsize,
}

impl Slow {
    fn wait(&self) -> std::io::Result<Vec<u8>> {
        self.reads.fetch_add(1, SeqCst);
        self.most
            .fetch_max(self.now.fetch_add(1, SeqCst) + 1, SeqCst);
        let until = Instant::now() + Duration::from_millis(1500);
        while !self.open.load(SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.now.fetch_sub(1, SeqCst);
        match self.broken.load(SeqCst) {
            true => Err(std::io::Error::other("the share is gone")),
            false => Ok(self.file.lock().unwrap().clone()),
        }
    }
}

struct Deck(Arc<Slow>);

impl ItemSource for Deck {
    fn len(&self) -> usize {
        self.0.names.len()
    }
    fn name(&self, i: usize) -> &str {
        &self.0.names[i]
    }
    fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
        self.0.wait()
    }
}

/// A small JPEG from a camera of this make.
fn photo(make: &str) -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0".to_vec();
    tiff.extend((make.len() as u32 + 1).to_le_bytes());
    tiff.extend(26u32.to_le_bytes());
    tiff.extend([0; 4]);
    tiff.extend(make.as_bytes());
    tiff.push(0);
    let mut jpeg = b"\xff\xd8\xff\xe1".to_vec();
    jpeg.extend((tiff.len() as u16 + 8).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(tiff);
    jpeg.extend(b"\xff\xd9");
    jpeg
}

/// Three photos, the first of them on screen, and Details open.
fn looking_at_details() -> (AppCore, Arc<Slow>) {
    let slow = Arc::new(Slow {
        names: ["a.jpg", "b.jpg", "c.jpg"].map(String::from).to_vec(),
        file: Mutex::new(photo("Canon")),
        open: AtomicBool::new(false),
        broken: AtomicBool::new(false),
        reads: AtomicUsize::new(0),
        now: AtomicUsize::new(0),
        most: AtomicUsize::new(0),
    });
    let mut core = test_core();
    core.source = Arc::new(Deck(Arc::clone(&slow)));
    core.playlist = Playlist::new(3, 0);
    core.native_inspector = true;
    core.panels.inspector = Some(InspectorTab::Details);
    show(&mut core, 0);
    (core, slow)
}

/// This photo has come up. Its pixels were there already.
fn show(core: &mut AppCore, item: usize) {
    core.displayed_item = Some(item);
    let picture = crate::app_core_impl::test_support::rgba_full(4, 4, 4, 4);
    let meta = meta_for(core.source.as_ref(), item, Path::new(""), &picture);
    core.current = Some(meta);
}

/// Ticks until this is so, or for two seconds.
fn until(core: &mut AppCore, so: impl Fn(&AppCore) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    while !so(core) && Instant::now() < end {
        core.now = Instant::now();
        core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    so(core)
}

fn text(core: &AppCore) -> String {
    core.details_panel().copy_text()
}

#[test]
fn the_next_key_doesnt_wait_for_a_slow_file() {
    let (mut core, slow) = looking_at_details();
    let clock = Instant::now();
    core.tick();
    core.copy_image_details();
    core.tick();
    let took = clock.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert!(
        clipboard_text_effects(&core).is_empty(),
        "nothing to copy yet"
    );
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
    let copied = clipboard_text_effects(&core);
    assert_eq!(copied.len(), 1, "{copied:?}");
    assert!(copied[0].0.contains("Make: Canon"), "{copied:?}");
}

/// It was asked for again on every tick, on the thread that waits for keys.
#[test]
fn a_file_that_cant_be_read_is_tried_once() {
    let (mut core, slow) = looking_at_details();
    slow.open.store(true, SeqCst);
    slow.broken.store(true, SeqCst);
    let end = Instant::now() + Duration::from_millis(200);
    until(&mut core, |_| Instant::now() > end);
    assert_eq!(slow.reads.load(SeqCst), 1);
}

/// Holding an arrow on a dead share left a thread behind for every photo.
#[test]
fn only_a_few_files_are_read_at_once_and_a_late_answer_goes_nowhere() {
    let (mut core, slow) = looking_at_details();
    for turn in 0..20 {
        show(&mut core, turn % 3);
        core.tick();
        let probe = core.details_probe.as_ref().map(|p| p.item);
        assert_eq!(probe, Some(turn % 3));
        let loading = |d: &&crate::app_core::ItemDetails| d.probe_state != ProbeState::Ready;
        assert_eq!(core.exif_cache.values().filter(loading).count(), 1);
    }
    let most = crate::media_details::Readers::MOST;
    let end = Instant::now() + Duration::from_millis(100);
    until(&mut core, |_| Instant::now() > end);
    assert!(slow.most.load(SeqCst) <= most);
    slow.open.store(true, SeqCst);
    // The last one may have waited for its turn, and most of the others never had one.
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
    assert!(slow.reads.load(SeqCst) <= most + 1);
    let known: Vec<_> = core.exif_cache.keys().copied().collect();
    assert_eq!(known, [1], "the others came too late");
}

/// With Details hidden nobody asks, and the app can sleep.
#[test]
fn a_hidden_panel_waits_for_nothing() {
    let (mut core, slow) = looking_at_details();
    core.tick();
    assert!(core.details_probe.is_some());
    core.panels.hidden = true;
    core.tick();
    assert!(core.details_probe.is_none() && core.exif_cache.is_empty());
    assert_eq!(core.details_wake(), None);
    // Shown again, it's read again, and this time it's there.
    slow.open.store(true, SeqCst);
    core.panels.hidden = false;
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
}

#[test]
fn somebody_who_waits_for_a_copy_hears_about_it() {
    let (mut core, slow) = looking_at_details();
    core.native_toast = true;
    let toast = |c: &AppCore| c.toast_native.as_ref().map(|t| t.message.clone());
    core.panels.inspector = None;
    core.copy_generation_data();
    core.poll_details_probe();
    assert_eq!(toast(&core), None, "it mostly takes no time at all");
    core.now += Duration::from_millis(300);
    core.poll_details_probe();
    assert_eq!(toast(&core).as_deref(), Some("Reading photo details…"));
    show(&mut core, 1);
    core.poll_details_probe();
    let told = toast(&core).unwrap();
    assert!(told.contains("Nothing copied"), "{told}");
    // And one that can't be read says that.
    slow.broken.store(true, SeqCst);
    slow.open.store(true, SeqCst);
    for copy in [
        AppCore::copy_generation_data,
        AppCore::copy_generation_prompt,
    ] {
        copy(&mut core);
        wait_for_details(&mut core);
        assert_eq!(toast(&core).as_deref(), Some("Can't read this file"));
        core.toast_native = None;
    }
    assert!(clipboard_text_effects(&core).is_empty());
}

/// Its file is read once more for this: the raw text isn't kept.
#[test]
fn generation_data_is_copied_without_a_wait() {
    let (mut core, slow) = looking_at_details();
    let recipe = "a red bird\nNegative prompt: blurry\nSteps: 20, Seed: 7, Sampler: Euler";
    *slow.file.lock().unwrap() =
        crate::app_core_impl::clipboard::tests::png_with_text("parameters", recipe);
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| text(c).contains("a red bird")));
    slow.open.store(false, SeqCst);
    let clock = Instant::now();
    core.copy_generation_data();
    core.copy_generation_data(); // impatient
    core.tick();
    assert!(clock.elapsed() < Duration::from_millis(500));
    assert!(text(&core).contains("a red bird"), "they stay meanwhile");
    assert!(clipboard_text_effects(&core).is_empty());
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| !clipboard_text_effects(c).is_empty()));
    let copied = clipboard_text_effects(&core);
    assert_eq!((copied.len(), copied[0].0.as_str()), (1, recipe));
    assert_eq!(slow.reads.load(SeqCst), 2);
}

/// A photo that was decoded has been read already.
#[test]
fn facts_come_with_the_pixels() {
    let picture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/orient6.jpg");
    let (picture, exif) = (std::fs::read(picture).unwrap(), photo("Canon"));
    let file = [&exif[..exif.len() - 2], &picture[2..]].concat();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photo.jpg");
    std::fs::write(&path, &file).unwrap();
    let source = FsSource::new(vec![path.clone(), path]);
    let size = file.len() as u64;
    let of = |img: blaze_decode::DecodedImage| {
        let facts = img
            .facts
            .unwrap()
            .downcast::<crate::app_core::ItemDetails>();
        facts.unwrap()
    };
    let known = crate::media_details::read_photo(&source, 0, &AtomicBool::new(false)).details;
    assert_eq!(known.size, size);
    assert_eq!(known.fields, [("Make".to_string(), "Canon".to_string())]);
    for preview in [true, false] {
        let purpose = crate::decode_pool::Purpose::Display;
        let stop = AtomicBool::new(false);
        let img = crate::engine::decode_item_for(&source, 0, None, preview, purpose, &stop);
        let facts = of(img.unwrap());
        assert_eq!((facts.size, &facts.fields), (size, &known.fields));
    }
    // The first picture, and those decoded ahead of it.
    let mut core = test_core();
    core.source = Arc::new(source);
    core.playlist = Playlist::new(2, 0);
    core.native_inspector = true;
    core.panels.inspector = Some(InspectorTab::Details);
    let decode: Arc<crate::decode_pool::DecodeFn> =
        Arc::new(|src, item, fit, preview, purpose, stop| {
            crate::engine::decode_item_for(src, item, fit, preview, purpose, stop)
        });
    (core.pool, core.results) = crate::decode_pool::DecodePool::new(1, 1 << 24, decode);
    core.ring = ResidentRing::new(4);
    core.load_current_sync();
    assert!(core.exif_cache.contains_key(&0));
    core.request_prefetch();
    assert!(until(&mut core, |c| c.exif_cache.contains_key(&1)));
    assert_eq!(core.exif_cache[&1].fields, known.fields);
    assert!(core.details_probe.is_none());
}

/// They're newer than what's known, and whoever waits for them needn't any longer.
#[test]
fn facts_that_arrive_end_the_wait() {
    let (mut core, slow) = looking_at_details();
    core.tick();
    core.copy_image_details();
    let facts = |make: &str| {
        let bytes = photo(make);
        Some(Arc::new(crate::media_details::of_photo(bytes.len() as u64, &bytes)) as _)
    };
    core.take_facts(0, facts("Nikon"));
    assert!(core.details_probe.is_none());
    let copied = clipboard_text_effects(&core);
    assert!(
        copied.len() == 1 && copied[0].0.contains("Make: Nikon"),
        "{copied:?}"
    );
    let told = |c: &AppCore| {
        c.effects
            .iter()
            .any(|e| matches!(e, contract::CoreEffect::PanelsChanged))
    };
    core.effects.clear();
    core.take_facts(0, facts("Nikon"));
    core.take_facts(1, facts("Leica"));
    assert!(!told(&core), "nothing new on screen");
    core.take_facts(0, facts("Sony"));
    assert!(told(&core) && text(&core).contains("Make: Sony"));
    // Saving a rotation changes the file.
    core.forget_details(0);
    assert!(!core.exif_cache.contains_key(&0));
    *slow.file.lock().unwrap() = photo("Fuji");
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| text(c).contains("Make: Fuji")));
}

#[test]
fn a_file_that_couldnt_be_read_gets_another_try_on_the_next_visit() {
    let (mut core, slow) = looking_at_details();
    slow.open.store(true, SeqCst);
    slow.broken.store(true, SeqCst);
    let failed =
        |c: &AppCore| c.exif_cache.get(&0).map(|d| d.probe_state) == Some(ProbeState::Failed);
    assert!(until(&mut core, failed));
    let rows = text(&core);
    assert!(
        !rows.contains("File Size") && !rows.contains("Reading"),
        "{rows}"
    );
    slow.broken.store(false, SeqCst);
    core.mark_resolved(1);
    core.mark_resolved(0);
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
}

/// The prompt has the same facts as ever, but it's the description's own worker that reads them.
#[test]
fn a_description_reads_the_facts_by_itself() {
    let (mut core, slow) = looking_at_details();
    let clock = Instant::now();
    assert_eq!(core.default_describe_prompt(0), None);
    assert!(clock.elapsed() < Duration::from_millis(500));
    assert!(core.details_probe.is_none() && slow.reads.load(SeqCst) == 0);
    slow.open.store(true, SeqCst);
    let found = crate::media_details::read_photo(core.source.as_ref(), 0, &AtomicBool::new(false));
    let late = super::describe::file_prompt("a.jpg", &found.details.fields, &core.settings);
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
    assert_eq!(core.default_describe_prompt(0).as_ref(), Some(&late));
    assert!(late.contains("Canon"), "{late}");
}

/// Asking a dead share how large an archive is can take as long as reading it.
#[test]
fn an_archives_size_is_asked_for_on_a_worker_too() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photos.zip");
    std::fs::write(&path, [0; 1234]).unwrap();
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(vec![path]));
    core.displayed_item = Some(0);
    core.ensure_exif_cached(0);
    assert_eq!(core.exif_cache[&0].probe_state, ProbeState::Loading);
    assert_eq!(core.reading_details(0), "Reading archive details…");
    wait_for_details(&mut core);
    let known = &core.exif_cache[&0];
    let format = ("Format".to_string(), "ZIP archive".to_string());
    assert_eq!((known.size, &known.fields[..]), (1234, &[format][..]));
}
