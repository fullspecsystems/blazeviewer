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
        let until = Instant::now() + Duration::from_secs(10);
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

/// Ticks until this is so. That it never will be takes ten seconds: the first picture can be slow to decode.
fn until(core: &mut AppCore, so: impl Fn(&AppCore) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    let (mut ticks, mut longest) = (0, Duration::ZERO);
    while !so(core) && Instant::now() < end {
        core.now = Instant::now();
        core.tick();
        (ticks, longest) = (ticks + 1, longest.max(core.now.elapsed()));
        std::thread::sleep(Duration::from_millis(1));
    }
    let so = so(core);
    if !so {
        let desk = &core.details_desk;
        let copy = desk.copy.as_ref().map(|c| (c.rounds, c.heard.elapsed()));
        let probe = core.details_probe.as_ref();
        eprintln!(
            "waited in vain: {ticks} ticks, the longest {longest:?}, copy {copy:?}, read {:?}, picture coming {:?}, caught up {}, failed {:?}, toast {:?}, readers {}, pool: {}",
            probe.map(|p| (p.item, p.looks, p.heard().elapsed())),
            desk.coming,
            core.target_caught_up(),
            core.failed_reason,
            core.toast_native.as_ref().map(|t| &t.message),
            desk.readers().threads(),
            core.pool.doing(),
        );
    }
    so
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
    // The read that fails, however long a busy computer takes for it (task #354: 200 ms weren't always enough)...
    let failed = |c: &AppCore| {
        let entry = c.exif_cache.get(&0);
        entry.is_some_and(|d| d.probe_state == ProbeState::Failed)
    };
    assert!(until(&mut core, failed), "the read failed");
    // ...and then no other, while the core goes on ticking.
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
    let most = crate::readers::Readers::MOST;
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

/// With two tools at once (task #351), Details can be on screen away from the Inspector, which is closed. What
/// a file says about itself is no analysis, so it's read for them however they came there, once, and for as
/// long as they're on screen.
#[test]
fn details_away_from_the_inspector_are_read_for() {
    use crate::tools::{Shown, Tool};
    let (mut core, slow) = looking_at_details();
    core.panels.inspector = None;
    core.tick();
    assert!(core.details_probe.is_none(), "nobody asks");
    core.present_tools(&[(Tool::Details, Shown::ByLayout)]);
    for _ in 0..5 {
        core.tick();
        assert!(
            core.details_probe.is_some(),
            "the tool asks, and goes on waiting"
        );
    }
    // The reader has a thread of its own, which may be late on a busy computer.
    let end = Instant::now() + Duration::from_secs(10);
    while slow.reads.load(SeqCst) == 0 && Instant::now() < end {
        core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..5 {
        core.tick();
    }
    assert_eq!(
        slow.reads.load(SeqCst),
        1,
        "one read, not one for every tick"
    );
    // Off screen, nobody waits.
    core.present_tools(&[]);
    core.tick();
    assert!(core.details_probe.is_none() && core.exif_cache.is_empty());
    // Back, it's read again, and this time it's there.
    slow.open.store(true, SeqCst);
    core.present_tools(&[(Tool::Details, Shown::ByLayout)]);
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
    let known = crate::media_details::read_photo(&source, 0, &Default::default())
        .unwrap()
        .details;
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
    let found = crate::media_details::read_photo(core.source.as_ref(), 0, &Default::default());
    let found = found.unwrap();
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

// Rafael's recheck of all this at b079ca43.

/// A photo in a folder of its own that was written a while ago, on screen with Details open. This core really decodes.
pub(super) fn a_photo_on_disk(make: &str) -> (tempfile::TempDir, std::path::PathBuf, AppCore) {
    on_disk("photo.jpg", |path| replace(path, make, 3600))
}

/// This photo on screen, and another one that comes after it.
fn on_disk(name: &str, write: impl Fn(&Path)) -> (tempfile::TempDir, std::path::PathBuf, AppCore) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(name);
    write(&path);
    let next = folder.path().join("next.jpg");
    replace(&next, "Pixel", 3600);
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(vec![path.clone(), next]));
    core.playlist = Playlist::new(2, 0);
    core.native_inspector = true;
    core.native_toast = true;
    core.panels.inspector = Some(InspectorTab::Details);
    let decode: Arc<crate::decode_pool::DecodeFn> =
        Arc::new(|src, item, fit, preview, purpose, stop| {
            crate::engine::decode_item_for(src, item, fit, preview, purpose, stop)
        });
    (core.pool, core.results) = crate::decode_pool::DecodePool::new(1, 1 << 24, decode);
    core.ring = ResidentRing::new(4);
    core.now = Instant::now();
    core.load_current_sync();
    core.mark_resolved(0);
    core.target_item = Some(0);
    // As if it had only been decoded, and nobody had looked at its file since.
    (folder, path, core)
}

/// A photo that can be decoded, with this in front of it.
fn picture(make: &str, name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let (picture, exif) = (std::fs::read(path).unwrap(), photo(make));
    [&exif[..exif.len() - 2], &picture[2..]].concat()
}

/// Another program puts another photo there, `ago` seconds old. All the makes here are as long as each other, so the
/// files are, too.
fn replace(path: &Path, make: &str, ago: u64) {
    assert_eq!(make.len(), 5);
    std::fs::write(path, picture(make, "orient6.jpg")).unwrap();
    date(
        path,
        std::time::SystemTime::now() - Duration::from_secs(ago),
    );
}

fn date(path: &Path, then: std::time::SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(then).unwrap();
}

/// The copy that was asked for, in an app that goes on as usual.
fn copied(core: &mut AppCore) -> Vec<String> {
    let done = |c: &AppCore| c.details_desk.copy.is_none();
    assert!(until(core, done), "{:?}", core.details_desk.coming);
    makes(core)
}

fn makes(core: &AppCore) -> Vec<String> {
    let make = |text: String| {
        let line = text.lines().find_map(|l| l.strip_prefix("Make: "));
        line.unwrap_or("none").to_string()
    };
    let copied = clipboard_text_effects(core).into_iter();
    copied.map(|(text, _)| make(text)).collect()
}

fn toast(core: &AppCore) -> Option<String> {
    core.toast_native.as_ref().map(|t| t.message.clone())
}

/// Finding 1: both copies had the camera of the photo that was there before.
#[test]
fn a_copy_is_about_the_file_that_is_there_now() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    core.exif_cache.clear();
    core.copy_image_details();
    // It has been read, and nobody has looked at the answer yet.
    let end = Instant::now() + Duration::from_secs(5);
    while core.details_desk.readers().threads() > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
    replace(&path, "Nikon", 1800);
    assert_eq!(copied(&mut core), ["Nikon"]);
    core.copy_image_details();
    assert_eq!(copied(&mut core), ["Nikon", "Nikon"]);
    // Known for a while, and replaced since.
    replace(&path, "Leica", 900);
    core.copy_image_details();
    assert_eq!(copied(&mut core).last().unwrap(), "Leica");
    assert!(text(&core).contains("Make: Leica"), "the panel, too");
}

/// A program that keeps the old date, as `exiftool -P` does.
#[cfg(unix)]
#[test]
fn even_when_it_has_the_old_date() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    core.copy_image_details();
    assert_eq!(copied(&mut core), ["Canon"]);
    let then = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    replace(&path, "Nikon", 0);
    date(&path, then);
    core.copy_image_details();
    assert_eq!(copied(&mut core), ["Canon", "Nikon"]);
}

/// The picture on screen was the old one's, so a copy would have had its size and the new one's camera.
#[test]
fn the_picture_is_the_new_files_too() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let size = |c: &AppCore| c.current.as_ref().map(|m| (m.w, m.h)).unwrap();
    let before = size(&core);
    let other = blaze_encode::encode_jpeg_rgba8(&[90; 64 * 48 * 4], 64, 48, 90).unwrap();
    std::fs::write(&path, &other).unwrap();
    date(
        &path,
        std::time::SystemTime::now() - Duration::from_secs(60),
    );
    core.copy_image_details();
    copied(&mut core);
    assert_eq!((before, size(&core)), ((before.0, before.1), (64, 48)));
    let (text, _) = clipboard_text_effects(&core).pop().unwrap();
    assert!(text.contains("Dimensions: 64 × 48"), "{text}");
    assert!(text.contains(&format!(
        "File Size: {}",
        blaze_hud::hud::format_thousands(other.len() as u64)
    )));
    assert!(!text.contains("Make"), "{text}");
    // A file that only got a tag, or another date, is looked at once more and changes nothing on screen.
    let gen = core.content_gen;
    core.copy_image_details();
    copied(&mut core);
    assert_eq!(core.content_gen, gen);
}

/// What came along with the pixels, a while before anybody looked at them. A JPEG's come twice: with the small picture
/// at its beginning, and with all of it.
#[test]
fn facts_from_the_decoder_are_looked_at_again_before_a_copy() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let (purpose, stop) = (crate::decode_pool::Purpose::Display, AtomicBool::new(false));
    core.exif_cache.clear();
    for preview in [true, false] {
        let of = core.source.as_ref();
        let img = crate::engine::decode_item_for(of, 0, None, preview, purpose, &stop);
        let facts = img.unwrap().facts;
        core.effects.clear();
        core.take_facts(0, facts);
        assert_eq!(core.exif_cache[&0].fields[0].1, "Canon");
        let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert_eq!(
            core.effects.iter().any(told),
            preview,
            "the second says the same"
        );
    }
    replace(&path, "Nikon", 1800);
    core.copy_image_details();
    assert_eq!(copied(&mut core), ["Nikon"]);
}

/// With Details open, going back to a photo looks whether its file is still the one that was read.
#[test]
fn the_panel_is_about_the_file_that_is_there_now() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    assert!(text(&core).contains("Make: Canon"));
    core.displayed_item = None;
    replace(&path, "Nikon", 1800);
    core.mark_resolved(0);
    assert!(until(&mut core, |c| text(c).contains("Make: Nikon")));
    // Once for each visit, not on every tick.
    let end = Instant::now() + Duration::from_millis(100);
    until(&mut core, |c| {
        c.details_probe.is_none() && Instant::now() > end
    });
    core.now = Instant::now();
    core.tick();
    assert!(core.details_probe.is_none() && core.details_wake().is_none());
}

/// Only the size, the fields, and whether there was a prompt at all were compared.
#[test]
fn a_changed_prompt_of_the_same_length_is_news() {
    let (mut core, _slow) = looking_at_details();
    let facts = |prompt: &str| {
        let recipe = format!("{prompt}\nSteps: 20, Seed: 7");
        let png = crate::app_core_impl::clipboard::tests::png_with_text("parameters", &recipe);
        Some(Arc::new(crate::media_details::of_photo(png.len() as u64, &png)) as _)
    };
    core.take_facts(0, facts("a red bird"));
    core.effects.clear();
    core.take_facts(0, facts("a tan fish"));
    let told = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert!(core.effects.iter().any(told));
    assert!(text(&core).contains("a tan fish"));
}

/// Finding 2: every thread there was hung in a share that didn't answer, and a photo on this computer waited with them.
#[test]
fn a_share_that_doesnt_answer_keeps_nobody_else_waiting() {
    let (mut core, slow) = looking_at_details();
    let stuck = crate::readers::Readers::IN_ONE_PLACE;
    for n in 1..=stuck {
        show(&mut core, n - 1);
        assert!(until(&mut core, |_| slow.now.load(SeqCst) == n), "{n}");
    }
    // One more would be too many there.
    show(&mut core, 2);
    core.tick();
    assert!(core.details_probe.is_some());
    let (_folder, path, _) = a_photo_on_disk("Nikon");
    let root = path.parent().unwrap().to_path_buf();
    core.rebuild_playlist(Arc::new(FsSource::new(vec![path])), root, None, false, 0);
    show(&mut core, 0);
    core.copy_image_details();
    let copied = |c: &AppCore| !clipboard_text_effects(c).is_empty();
    assert!(until(&mut core, copied));
    assert_eq!(slow.now.load(SeqCst), stuck, "and they're still stuck");
    assert_eq!(makes(&core), ["Nikon"]);
}

/// A copy doesn't wait for ever, and it says so. What comes in the end is still good for the panel.
#[test]
fn a_copy_gives_up_on_a_share_that_doesnt_answer() {
    let (mut core, slow) = looking_at_details();
    core.native_toast = true;
    core.tick();
    core.copy_image_details();
    core.tick();
    core.now += Duration::from_secs(9);
    core.poll_details_probe();
    assert_eq!(toast(&core).as_deref(), Some("Reading photo details…"));
    core.now += Duration::from_secs(2);
    core.poll_details_probe();
    let told = toast(&core).unwrap();
    assert!(told.starts_with("Nothing copied."), "{told}");
    assert!(text(&core).contains("Still reading"), "{}", text(&core));
    let next = core.details_wake().unwrap() - core.now;
    assert!(
        next >= Duration::from_secs(1),
        "no hurry any more: {next:?}"
    );
    // The share is back.
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
    assert!(
        clipboard_text_effects(&core).is_empty(),
        "too late for that"
    );
    core.copy_image_details();
    assert_eq!(makes(&core), ["Canon"]);
}

/// Finding 3: a photo without any data and one that couldn't be read looked the same.
#[test]
fn a_file_that_cant_be_read_isnt_one_without_data() {
    let plain = b"\xff\xd8\xff\xd9".to_vec();
    let details = |broken: bool| {
        let (mut core, slow) = looking_at_details();
        core.native_toast = true;
        *slow.file.lock().unwrap() = plain.clone();
        slow.open.store(true, SeqCst);
        slow.broken.store(broken, SeqCst);
        core.copy_image_details();
        wait_for_details(&mut core);
        let copied = clipboard_text_effects(&core).pop().unwrap().0;
        (text(&core), copied, core, slow)
    };
    let (panel, copied, ..) = details(false);
    assert!(
        !panel.contains("read") && !copied.contains("read"),
        "{panel}"
    );
    let (panel, copied, mut core, slow) = details(true);
    for said in [&panel, &copied] {
        assert!(
            said.contains("Couldn't read the rest of this file"),
            "{said}"
        );
        // What the picture on screen says is known all the same.
        assert!(said.contains("Dimensions: 4 × 4"), "{said}");
    }
    // Asked again, it's read again, once each time.
    let reads = slow.reads.load(SeqCst);
    core.copy_image_details();
    wait_for_details(&mut core);
    assert_eq!(slow.reads.load(SeqCst), reads + 1);
    slow.broken.store(false, SeqCst);
    *slow.file.lock().unwrap() = photo("Canon");
    core.copy_image_details();
    wait_for_details(&mut core);
    assert_eq!(makes(&core).last().unwrap(), "Canon");
    assert!(!text(&core).contains("Couldn't"));
}

/// With nothing known at all there's nothing to copy, and the reason isn't that the photo has no data.
#[test]
fn nothing_known_of_a_file_that_cant_be_read() {
    let (mut core, slow) = looking_at_details();
    core.native_toast = true;
    core.current = None;
    slow.open.store(true, SeqCst);
    slow.broken.store(true, SeqCst);
    core.copy_image_details();
    wait_for_details(&mut core);
    assert_eq!(toast(&core).as_deref(), Some("Can't read this file"));
    assert!(clipboard_text_effects(&core).is_empty());
}

/// The file went away after it was read. What's known is about the photo that's still on screen.
#[test]
fn a_photo_whose_file_is_gone_can_still_be_copied() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    assert!(until(&mut core, |c| text(c).contains("Make: Canon")));
    std::fs::remove_file(&path).unwrap();
    core.copy_image_details();
    assert_eq!(copied(&mut core), ["Canon"]);
    let (_, said) = clipboard_text_effects(&core).pop().unwrap();
    assert_eq!(
        said.as_deref(),
        Some("Copied details. The file can't be read now")
    );
}

/// Whoever waits for a copy hears that there won't be one, wherever they've gone.
#[test]
fn going_somewhere_else_ends_a_copy() {
    let ways: [fn(&mut AppCore); 3] = [
        |c| show(c, 1),
        |c| {
            let other = Arc::new(FsSource::new(vec!["/x/other.jpg".into()]));
            c.rebuild_playlist(other, "/x".into(), None, false, 0);
        },
        |c| c.enter_empty_state(),
    ];
    for go in ways {
        let (mut core, slow) = looking_at_details();
        core.native_toast = true;
        core.copy_image_details();
        go(&mut core);
        core.poll_details_probe();
        let told = toast(&core).unwrap_or_default();
        assert!(told.contains("Nothing copied"), "{told}");
        slow.open.store(true, SeqCst);
        let end = Instant::now() + Duration::from_millis(50);
        until(&mut core, |_| Instant::now() > end);
        assert!(clipboard_text_effects(&core).is_empty());
    }
}

/// An answer that nobody can use leaves nothing behind that says it's still being read.
#[test]
fn an_answer_for_another_deck_leaves_no_loading_behind() {
    for (gen, name) in [(1, "a.jpg"), (0, "another.jpg")] {
        let (mut core, _slow) = looking_at_details();
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = crate::media_details::DetailsProbe::answering(
            core.details_gen.wrapping_sub(gen),
            0,
            name.into(),
            rx,
        );
        core.exif_cache
            .insert(0, crate::app_core::ItemDetails::loading());
        core.details_probe = Some(probe);
        tx.send(crate::app_core::ItemDetails::ready(1, vec![]).into())
            .unwrap();
        core.poll_details_probe();
        assert!(!core.exif_cache.contains_key(&0), "{gen} {name}");
    }
}

/// Finding 4: a thousand photos with long prompts would have been 40 MB, on top of everything else.
#[test]
fn what_is_known_of_photos_has_a_limit_in_bytes() {
    let (mut core, _slow) = looking_at_details();
    let words = "x".repeat(16 * 1024);
    let recipe = format!("{words}\nNegative prompt: {words}\nSteps: 20, Seed: 7");
    let png = crate::app_core_impl::clipboard::tests::png_with_text("parameters", &recipe);
    let long = crate::media_details::of_photo(png.len() as u64, &png);
    assert!(long.bytes() >= 2 * words.len(), "{}", long.bytes());
    for i in 1..1200 {
        core.exif_cache.insert(i, long.clone());
    }
    core.tick();
    let most = crate::media_details::DetailsCache::MOST_BYTES;
    assert!(
        core.exif_cache.bytes() <= most,
        "{}",
        core.exif_cache.bytes()
    );
    // Those nearby stay, and the count is right.
    let near = most / long.bytes() / 2;
    assert!(
        (1..near).all(|i| core.exif_cache.contains_key(&i)),
        "{near}"
    );
    let sum = |c: &AppCore| c.exif_cache.values().map(|d| d.bytes()).sum::<usize>();
    assert_eq!(core.exif_cache.bytes(), sum(&core));
    for i in 0..400 {
        core.exif_cache.remove(&i);
    }
    assert_eq!((core.exif_cache.bytes(), core.exif_cache.len()), (0, 0));
}

/// A file made to have as much to say as it can.
#[test]
fn one_file_cant_say_more_than_so_much() {
    let long = "y".repeat(450_000);
    let recipe = format!("a bird\nSteps: 20, Model: {long}, Sampler: {long}");
    let png = crate::app_core_impl::clipboard::tests::png_with_text("parameters", &recipe);
    let found = crate::media_details::of_photo(png.len() as u64, &png);
    assert!(
        found.gen.is_some() && found.bytes() < 8 * 1024,
        "{}",
        found.bytes()
    );
    // A TIFF with 20,000 tags of 200 characters.
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    let tags = 20_000u16;
    tiff.extend(tags.to_le_bytes());
    let text = 8 + 2 + 12 * u32::from(tags) + 4;
    for tag in 0..tags {
        tiff.extend((tag + 40_000).to_le_bytes());
        tiff.extend(2u16.to_le_bytes());
        tiff.extend(200u32.to_le_bytes());
        tiff.extend(text.to_le_bytes());
    }
    tiff.extend([0; 4]);
    tiff.extend([b'z'; 199]);
    tiff.push(0);
    let found = crate::media_details::of_photo(tiff.len() as u64, &tiff);
    assert!(!found.fields.is_empty());
    assert!(found.bytes() < 256 * 1024, "{}", found.bytes());
}

/// Four huge files at once were all in memory whole, and then only their first few KB mattered.
#[test]
fn a_huge_file_isnt_read_whole() {
    let (_folder, path, _core) = a_photo_on_disk("Canon");
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_len(200 << 20).unwrap(); // with nothing in it, so that takes no time
    let source = FsSource::new(vec![path]);
    let clock = Instant::now();
    let read = crate::media_details::Reading::default();
    let found = crate::media_details::read_photo(&source, 0, &read).unwrap();
    assert!(
        clock.elapsed() < Duration::from_secs(5),
        "{:?}",
        clock.elapsed()
    );
    assert_eq!(read.bytes(), crate::media_details::MOST_OF_A_FILE);
    assert_eq!(found.details.size, 200 << 20);
    assert_eq!(found.details.fields[0].1, "Canon");
}

/// A share that doesn't answer can hold on to each question, so there are no more of them once nobody waits. Even a read
/// that failed used to be followed by one about the size.
#[test]
fn a_read_thats_called_off_asks_nothing_more() {
    struct Hangs(crate::media_details::Reading, AtomicUsize);
    impl ItemSource for Hangs {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            "a.jpg"
        }
        fn size_hint(&self, _: usize) -> Option<u64> {
            self.1.fetch_add(1, SeqCst);
            None
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            self.0.stop(); // meanwhile somebody goes on to the next photo
            Err(std::io::Error::other("the share is gone"))
        }
    }
    let read = crate::media_details::Reading::default();
    let source = Hangs(read.clone(), AtomicUsize::new(0));
    assert!(crate::media_details::read_photo(&source, 0, &read).is_none());
    assert_eq!(source.1.load(SeqCst), 1, "before it began to read");
}

/// The app had been asleep for a while when the key came, and its clock with it. The copy gave up at once.
#[test]
fn a_copy_after_a_long_rest_has_all_its_time() {
    let (mut core, slow) = looking_at_details();
    core.native_toast = true;
    let Some(before) = Instant::now().checked_sub(Duration::from_secs(60)) else {
        return; // this computer has only just started
    };
    core.now = before;
    core.copy_image_details();
    core.now = Instant::now();
    core.tick();
    assert_eq!(toast(&core), None);
    slow.open.store(true, SeqCst);
    let done = |c: &AppCore| c.details_desk.copy.is_none();
    assert!(until(&mut core, done));
    assert_eq!(makes(&core), ["Canon"]);
}

/// The picture waits in a queue with a limit, and what the file says about it counts there, too.
#[test]
fn facts_count_in_the_decode_queue() {
    let words = "x".repeat(16 * 1024);
    let recipe = format!("{words}\nSteps: 20, Seed: 7");
    let png = crate::app_core_impl::clipboard::tests::png_with_text("parameters", &recipe);
    let mut img = crate::app_core_impl::test_support::rgba_full(4, 4, 4, 4);
    let pixels = crate::decode_pool::held_by(&img);
    assert_eq!(pixels, img.pixels.len());
    img.facts = Some(Arc::new(crate::media_details::of_photo(png.len() as u64, &png)) as _);
    assert!(crate::decode_pool::held_by(&img) >= pixels + words.len());
}

/// A screenshot that was taken just now. Nobody can be sure of a file that new by looking at it, so it's read again, and
/// when it says the same, that's as good.
#[test]
fn a_file_written_just_now_can_be_copied() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    for (ago, make) in [(0, "Nikon"), (0, "Leica")] {
        replace(&path, make, ago);
        core.copy_image_details();
        assert_eq!(copied(&mut core).last().unwrap(), make);
        core.copy_image_details();
        assert_eq!(copied(&mut core).last().unwrap(), make);
    }
    // And one from a computer whose clock is ahead.
    replace(&path, "Canon", 0);
    date(
        &path,
        std::time::SystemTime::now() + Duration::from_secs(7200),
    );
    core.copy_image_details();
    assert_eq!(copied(&mut core).last().unwrap(), "Canon");
    assert_eq!(clipboard_text_effects(&core).len(), 5);
}

/// The raw data is read for the copy, and it's about the same file as everything else.
#[test]
fn generation_data_is_about_the_file_that_is_there_now() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let write = |prompt: &str| {
        let recipe = format!("{prompt}\nSteps: 20, Seed: 7");
        let png = crate::app_core_impl::clipboard::tests::png_with_text("parameters", &recipe);
        std::fs::write(&path, png).unwrap();
        date(
            &path,
            std::time::SystemTime::now() - Duration::from_secs(60),
        );
        recipe
    };
    let last = |c: &AppCore| clipboard_text_effects(c).pop().map(|(text, _)| text);
    let done = |c: &AppCore| c.details_desk.copy.is_none();
    write("a red bird");
    core.copy_generation_prompt();
    assert!(until(&mut core, done));
    assert_eq!(last(&core).as_deref(), Some("a red bird"));
    let recipe = write("a tan fish");
    core.copy_generation_data();
    assert!(until(&mut core, done));
    assert_eq!(last(&core), Some(recipe));
    // An ordinary photo took its place, so there's none, and nothing is copied.
    let before = clipboard_text_effects(&core).len();
    replace(&path, "Nikon", 60);
    core.copy_generation_data();
    assert!(until(&mut core, done));
    assert_eq!(toast(&core).as_deref(), Some("No generation metadata"));
    assert_eq!(clipboard_text_effects(&core).len(), before);
}

/// Describe and export have readers of their own. They don't wait for the one that Details waits for, they have all that
/// the file says, and each of them reads it once.
#[test]
fn a_description_and_an_export_dont_wait_for_details() {
    use crate::describe::{DescribeError, HostDescriber, PreparedImage};
    struct Echo;
    impl HostDescriber for Echo {
        fn availability(&self) -> Result<(), String> {
            Ok(())
        }
        fn describe(&self, _: &PreparedImage, ask: &str, _: u32) -> Result<String, DescribeError> {
            Ok(ask.into())
        }
    }
    /// Only the first read of all is held up.
    struct First(Arc<Slow>);
    impl ItemSource for First {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            "a.jpg"
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            if self.0.reads.load(SeqCst) == 0 {
                return self.0.wait();
            }
            self.0.reads.fetch_add(1, SeqCst);
            Ok(self.0.file.lock().unwrap().clone())
        }
    }
    let (mut core, slow) = looking_at_details();
    *slow.file.lock().unwrap() = picture("Canon", "orient6.jpg");
    core.source = Arc::new(First(Arc::clone(&slow)));
    core.playlist = Playlist::new(1, 0);
    core.copy_image_details();
    assert!(until(&mut core, |_| slow.reads.load(SeqCst) == 1));
    core.settings.describe_backend = crate::settings::DescribeBackend::AppleOnDevice;
    core.host_describer = Some(Arc::new(Echo));
    core.ensure_describe_scan(None);
    let described = |c: &AppCore| c.descriptions.contains_key(&0);
    assert!(until(&mut core, described));
    let prompt = core.descriptions[&0].clone().unwrap();
    assert!(prompt.contains("Canon"), "{prompt}");
    // An export that keeps what the file says.
    let mut settings = crate::export_panel::ExportSettings {
        strip_metadata: false,
        ..Default::default()
    };
    settings.keep.camera = true;
    core.export_cmd(settings);
    let asked = |c: &AppCore| {
        c.effects.iter().find_map(|e| match e {
            contract::CoreEffect::ShowSavePanel { request_id, .. } => Some(*request_id),
            _ => None,
        })
    };
    assert!(until(&mut core, |c| asked(c).is_some()));
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("a.png");
    core.save_panel_resolved(asked(&core).unwrap(), Some(out.clone()));
    assert!(until(&mut core, |c| !c.export.busy()));
    let (kept, _) = blaze_decode::read_exif_facts(&std::fs::read(&out).unwrap(), &[], 256);
    assert!(kept.contains(&("Make".into(), "Canon".into())), "{kept:?}");
    // The copy is still waiting, and nobody has read the file more than once.
    assert!(clipboard_text_effects(&core).is_empty() && core.details_probe.is_some());
    assert_eq!(slow.reads.load(SeqCst), 3);
    slow.open.store(true, SeqCst);
    assert!(until(&mut core, |c| makes(c) == ["Canon"]));
}

/// The drive has gone quiet after the photo was read. What's known is copied after a moment, with a word about it: by the
/// time ten seconds are over somebody has pasted whatever was there before.
#[test]
fn what_is_known_is_copied_when_the_drive_goes_quiet() {
    use crate::readers::{Place, Readers};
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let (gate, wait) = std::sync::mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    for _ in 0..Readers::IN_ONE_PLACE {
        let wait = Arc::clone(&wait);
        let hangs = move || {
            let _ = wait.lock().unwrap().recv();
        };
        assert!(core.details_desk.readers().run_now(Place::of(&path), hangs));
    }
    core.copy_image_details();
    core.now += Duration::from_secs(1);
    core.poll_details_probe();
    assert!(
        clipboard_text_effects(&core).is_empty(),
        "it may still answer"
    );
    core.now += Duration::from_secs(2);
    core.poll_details_probe();
    assert_eq!(makes(&core), ["Canon"]);
    let (_, said) = clipboard_text_effects(&core).pop().unwrap();
    let said = said.unwrap();
    assert_eq!(said, "Copied details. The file can't be read now");
    assert!(core.details_desk.copy.is_none());
    drop(gate);
}

/// How large the picture on screen is.
fn size(core: &AppCore) -> (u32, u32) {
    core.current.as_ref().map(|m| (m.w, m.h)).unwrap()
}

/// Another program puts a picture without any data there, a minute old.
fn replace_with(path: &Path, w: u32, h: u32) {
    let pixels = vec![90; (w * h * 4) as usize];
    let jpeg = blaze_encode::encode_jpeg_rgba8(&pixels, w, h, 90).unwrap();
    std::fs::write(path, jpeg).unwrap();
    let then = std::time::SystemTime::now() - Duration::from_secs(60);
    date(path, then);
}

/// Waits for whoever reads, without looking at the answer.
fn has_been_read(core: &AppCore) {
    let end = Instant::now() + Duration::from_secs(5);
    while core.details_desk.readers().threads() > 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Codex's finding 1: the answer came when the next photo was on screen already. The new file's facts were taken and its
/// picture wasn't, so the photo had the old size and the new camera from then on.
#[test]
fn an_answer_that_comes_after_going_on_leaves_picture_and_facts_together() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    assert!(until(&mut core, |c| c.details_probe.is_none()
        && c.exif_cache.contains_key(&0)));
    let before = size(&core);
    replace_with(&path, 64, 48);
    core.copy_image_details();
    has_been_read(&core);
    show(&mut core, 1);
    core.poll_details_probe();
    let make = |c: &AppCore| c.exif_cache.get(&0).map(|d| d.fields[0].1.clone());
    assert_eq!(make(&core).as_deref(), Some("Canon"), "as in the picture");
    assert_ne!(before, (64, 48));
    // Back there, it's found out again.
    core.displayed_item = Some(0);
    core.mark_resolved(0);
    assert!(until(&mut core, |c| size(c) == (64, 48)));
    assert!(core.exif_cache[&0].fields.is_empty());
}

/// Finding 2: the full size is only read once somebody stays, and by then it can be of another file.
#[test]
fn a_full_size_from_another_file_brings_its_picture_along() {
    let (purpose, stop) = (crate::decode_pool::Purpose::Display, AtomicBool::new(false));
    let full = |core: &AppCore| {
        let of = core.source.as_ref();
        let img = crate::engine::decode_item_for(of, 0, None, false, purpose, &stop);
        img.unwrap().facts
    };
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    replace_with(&path, 64, 48);
    let facts = full(&core);
    core.take_facts(0, facts);
    assert!(
        core.details_wake().is_some(),
        "and the app doesn't go to sleep"
    );
    assert!(until(&mut core, |c| size(c) == (64, 48)));
    // One that's still being written would be taken in again and again.
    let gen = core.content_gen;
    replace(&path, "Nikon", 0);
    let facts = full(&core);
    core.take_facts(0, facts);
    assert!(core.details_desk.outdated.is_none());
    core.poll_details_probe();
    assert_eq!(core.content_gen, gen);
    // It's looked at once more when that's over. Until then the full size is of the one and the rest of the other.
    let at = core.details_wake().unwrap();
    assert!(at > core.now + Duration::from_secs(2));
    core.now = at;
    core.poll_details_probe();
    assert_ne!(core.content_gen, gen);
    assert!(until(&mut core, |c| size(c) != (64, 48)));
    assert_eq!(core.exif_cache[&0].fields[0].1, "Nikon");
    assert!(core.details_desk.later.is_empty());
    // And in passing, what's known stays with the picture that's there.
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let fit = blaze_core::Representation::Fit { geometry_epoch: 0 };
    crate::app_core_impl::test_support::make_resident(&mut core, 0, fit, &[0]);
    show(&mut core, 1);
    replace(&path, "Nikon", 60);
    let facts = full(&core);
    core.take_facts(0, facts);
    assert_eq!(core.exif_cache[&0].fields[0].1, "Canon");
    // Both pictures are there by then, so everything is taken in anew when somebody comes back.
    core.displayed_item = Some(0);
    core.now = core.now.max(Instant::now());
    assert!(core.details_wake().is_some_and(|at| at <= core.now));
    let gen = core.content_gen;
    core.poll_details_probe();
    assert_ne!(core.content_gen, gen);
    // Without a picture of the old one, everything is the new one's. That goes for its size when the rest of what was known
    // is long gone, too.
    for forgotten in [false, true] {
        core.invalidate_content();
        let mut old = core.current.clone().unwrap();
        (old.w, old.h) = (1, 1);
        core.meta_cache.insert(0, old);
        if forgotten {
            core.exif_cache.remove(&0);
        }
        show(&mut core, 1);
        core.request_prefetch();
        let new = |c: &AppCore| c.meta_cache.get(&0).is_some_and(|m| m.w > 1);
        assert!(until(&mut core, new), "{forgotten}");
        assert_eq!(core.exif_cache[&0].fields[0].1, "Nikon");
    }
}

/// Codex's finding: the look that was due later was called off by going on. Back there, the picture was of one file and its
/// full size of the other, for good.
#[test]
fn a_look_thats_due_waits_until_somebody_comes_back() {
    let (_folder, _path, mut core) = a_photo_on_disk("Canon");
    let at = core.now + Duration::from_secs(2);
    core.details_desk.later.insert(0, at);
    show(&mut core, 1);
    core.details_come_up(1);
    assert_eq!(core.details_wake(), None);
    core.now += Duration::from_secs(3);
    let gen = core.content_gen;
    core.poll_details_probe();
    assert_eq!(core.content_gen, gen);
    core.displayed_item = Some(0);
    core.details_come_up(0);
    core.poll_details_probe();
    assert_ne!(core.content_gen, gen);
    assert!(core.details_desk.later.is_empty());
}

/// Finding 3: nothing in this one says that it's another picture, and only ctime says that it's another file.
#[cfg(unix)]
#[test]
fn a_picture_that_says_the_same_is_taken_in_all_the_same() {
    fn bmp(path: &Path, w: u32, h: u32) {
        let mut file = b"BM".to_vec();
        for n in [
            54 + w * h * 4,
            0,
            54,
            40,
            w,
            h,
            1 | 32 << 16,
            0,
            w * h * 4,
            0,
            0,
            0,
            0,
        ] {
            file.extend(n.to_le_bytes());
        }
        file.resize(54 + (w * h * 4) as usize, 200);
        std::fs::write(path, file).unwrap();
        date(path, std::time::UNIX_EPOCH + Duration::from_secs(1 << 30));
    }
    let (_folder, path, mut core) = on_disk("photo.bmp", |path| bmp(path, 100, 200));
    assert_eq!(size(&core), (100, 200));
    core.copy_image_details();
    copied(&mut core);
    std::thread::sleep(Duration::from_millis(20));
    bmp(&path, 200, 100);
    core.copy_image_details();
    copied(&mut core);
    assert_eq!(size(&core), (200, 100));
    let (text, _) = clipboard_text_effects(&core).pop().unwrap();
    assert!(text.contains("Dimensions: 200 × 100"), "{text}");
}

/// Finding 4: a look at a film's file was under way when somebody pressed Play. What it brought replaced the tracks that
/// the player goes by.
#[test]
fn a_film_that_has_begun_to_play_keeps_its_tracks() {
    use crate::app_core_impl::test_support::{core_with_a_native_video, seed_details, track};
    let catalog = |id: u64, codec: &str| {
        let sound = blaze_decode::TrackSet::complete(vec![track(codec, "eng")]);
        let none = blaze_decode::TrackSet::complete(vec![]);
        blaze_decode::MediaTrackCatalog::new(id, blaze_decode::MediaBackend::FFmpeg, sound, none)
    };
    let (_folder, path, _) = a_photo_on_disk("Canon");
    let version = || {
        let (_, revision) = FsSource::new(vec![path.clone()])
            .bytes_and_revision(0, None)
            .unwrap();
        let (revision, read) = (revision.unwrap(), Instant::now());
        Some(crate::media_details::Origin { revision, read })
    };
    let mut core = core_with_a_native_video();
    seed_details(&mut core, 0, Some(catalog(1, "AAC")), Some(true));
    let known = version();
    core.exif_cache.change(0, |d| d.from = known);
    replace(&path, "Nikon", 1800);
    let mut other = core.exif_cache[&0].clone();
    (other.media, other.from) = (Some(catalog(2, "Opus")), version());
    let (tx, rx) = std::sync::mpsc::channel();
    let name = core.source.name(0).to_string();
    let gen = core.details_gen;
    let probe = |rx| crate::media_details::DetailsProbe::answering(gen, 0, name.clone(), rx);
    core.details_probe = Some(probe(rx));
    tx.send(other.clone().into()).unwrap();
    core.poll_details_probe();
    let id = |c: &AppCore| c.exif_cache[&0].media.as_ref().unwrap().generation;
    assert_eq!(id(&core), catalog(1, "AAC").generation);
    let from = core.exif_cache[&0].from.unwrap().revision;
    assert!(
        !from.is_another(&known.unwrap().revision),
        "and it's still known as the old one"
    );
    // One without tracks takes them, whatever plays: the Mac says what it can of a film in an archive, and that's less.
    let known = core.exif_cache[&0].clone();
    core.exif_cache
        .change(0, |d| (d.media, d.from) = (None, None));
    let (tx, rx) = std::sync::mpsc::channel();
    core.details_probe = Some(probe(rx));
    tx.send(known.clone().into()).unwrap();
    core.poll_details_probe();
    assert_eq!(id(&core), catalog(1, "AAC").generation);
    // And an answer without any takes nothing away.
    let (tx, rx) = std::sync::mpsc::channel();
    core.details_probe = Some(probe(rx));
    core.exif_cache.change(0, |d| d.from = None);
    let nothing = crate::app_core::ItemDetails::ready(1, vec![]);
    tx.send(nothing.into()).unwrap();
    core.poll_details_probe();
    assert_eq!(id(&core), catalog(1, "AAC").generation);
    core.exif_cache.insert(0, known);
    // Without a player it's the other film's turn.
    core.video = None;
    let (tx, rx) = std::sync::mpsc::channel();
    core.details_probe = Some(probe(rx));
    tx.send(other.into()).unwrap();
    core.poll_details_probe();
    assert_eq!(id(&core), catalog(2, "Opus").generation);
}

/// A recording that's only shown where it was left has no player yet, and its file can be another one by now.
#[test]
fn a_song_that_only_waits_is_looked_at_again() {
    let (mut core, _on) = crate::app_core_impl::audio_play::tests::song_core();
    let (_, revision) = core.source.bytes_and_revision(0, None).unwrap();
    crate::app_core_impl::test_support::seed_details(&mut core, 0, None, Some(true));
    let read = Instant::now();
    let from = revision.map(|revision| crate::media_details::Origin { revision, read });
    core.exif_cache.change(0, |d| d.from = from);
    core.park_audio(0, Duration::ZERO);
    core.ensure_exif_cached(0);
    assert!(core.details_probe.take().is_some());
    core.audio_play.as_mut().unwrap().parked = false;
    core.ensure_exif_cached(0);
    assert!(core.details_probe.is_none(), "it plays");
}

/// Finding 6: eleven seconds of steady reading, and then the copy gave up because it was so long ago that somebody asked.
#[test]
fn a_copy_waits_for_the_picture_after_a_long_read() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    assert!(until(&mut core, |c| c.details_probe.is_none()
        && c.exif_cache.contains_key(&0)));
    replace_with(&path, 64, 48);
    core.copy_image_details();
    has_been_read(&core);
    core.now = Instant::now() + Duration::from_secs(9);
    core.poll_details_probe();
    assert_eq!(core.details_desk.coming, Some(0));
    assert!(core.details_wake().is_some());
    core.now += Duration::from_secs(8);
    core.poll_details_probe();
    assert!(core.details_desk.copy.is_some(), "{:?}", toast(&core));
    // The picture never comes.
    core.now += Duration::from_secs(3);
    core.poll_details_probe();
    assert!(core.details_desk.copy.is_none());
    assert!(toast(&core).unwrap().starts_with("Nothing copied."));
}

/// Finding 7: a film on a dead share woke the app every second for as long as the share was gone, wherever people went.
#[test]
fn nobody_waits_for_a_stuck_film_that_went_by() {
    let (mut core, _slow) = looking_at_details();
    let (_tx, rx) = std::sync::mpsc::channel();
    let name = core.source.name(0).to_string();
    let probe = crate::media_details::DetailsProbe::answering(core.details_gen, 0, name, rx);
    core.details_probe = Some(probe);
    core.exif_cache
        .insert(0, crate::app_core::ItemDetails::loading());
    // For as long as it's on screen somebody may hear of it yet: drives take that long to wake up.
    core.panels.inspector = None;
    core.now = Instant::now() + Duration::from_secs(11);
    core.poll_details_probe();
    assert!(core.details_probe.is_some());
    core.now = Instant::now();
    show(&mut core, 1);
    core.poll_details_probe();
    let its = |c: &AppCore| c.details_probe.as_ref().is_some_and(|p| p.item == 0);
    assert!(its(&core), "it's nearly there, perhaps");
    core.now += Duration::from_secs(11);
    core.poll_details_probe();
    assert!(!its(&core) && !core.exif_cache.contains_key(&0));
    assert_eq!(core.details_wake(), None);
}

/// Finding 10: text that was being read off the old picture came in afterwards, as if it were in the new one.
#[test]
fn what_was_being_read_off_the_old_picture_is_dropped() {
    let (_folder, path, mut core) = a_photo_on_disk("Canon");
    let (tx, rx) = std::sync::mpsc::channel();
    core.text_scan = Some(crate::image_text::TextScan {
        gen: core.text_gen,
        item: 0,
        frame: Default::default(),
        copy_when_done: true,
        rx,
    });
    replace_with(&path, 64, 48);
    core.copy_image_details();
    assert!(until(&mut core, |c| c.details_desk.coming.is_some()));
    assert!(core.text_scan.is_none());
    let told = toast(&core).unwrap();
    assert!(told.starts_with("Nothing copied."), "{told}");
    let old = crate::app_core_impl::test_support::text_result(&[], &["old"]);
    assert!(tx.send(old).is_err() && !core.recognized_text.contains_key(&0));
}
