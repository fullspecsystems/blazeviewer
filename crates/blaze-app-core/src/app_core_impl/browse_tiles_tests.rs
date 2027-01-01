use std::sync::Mutex;

use super::super::browse::folder_tests::tree;
use super::super::browse::tests::{at, filter, plays, rows, settle, shown};
use super::*;
use crate::app_core_impl::test_support::test_core;
use crate::browse::{Sort, SortBy};
use crate::decode_pool::{DecodePool, Purpose};
use crate::thumbs::THUMB_BUDGET_BYTES;

/// Which files tiles were made for, in that order.
type Made = Arc<Mutex<Vec<String>>>;

/// The viewer has `trip` open, Browse shows it, and every file is a picture as large as it's asked for. One that's called
/// "broken" isn't.
pub(in crate::app_core_impl) fn browsing(root: &Path) -> (AppCore, Made) {
    browsing_where(root, true)
}

/// `facts_come_along`: the system says sizes and dates together with the names, as macOS and Windows do.
fn browsing_where(root: &Path, facts_come_along: bool) -> (AppCore, Made) {
    let mut core = test_core();
    core.persist_prefs = false;
    let made = Made::default();
    let log = made.clone();
    let decode = move |source: &dyn ItemSource,
                       item: usize,
                       fit: Option<FitBox>,
                       preview: bool,
                       purpose,
                       off: &AtomicBool| {
        let name = source.name(item).to_string();
        if name.ends_with(".zip") {
            let _on = crate::audio::force(true); // this is another thread
            return crate::engine::decode_item_for(source, item, fit, preview, purpose, off);
        }
        if purpose == Purpose::Thumb {
            log.lock().unwrap().push(name.clone());
        }
        if name.contains("broken") {
            return Err(blaze_decode::DecodeError::Corrupt("it's broken".into()));
        }
        let edge = fit.map_or(8, |f| f.max_width);
        let mut picture = picture(edge, edge / 2);
        picture.pixels.fill(shade(&name));
        Ok(picture)
    };
    (core.pool, core.results) = DecodePool::new(1, 1 << 30, Arc::new(decode));
    let trip = root.join("trip");
    let files = crate::browse_folder::read(&trip, core.settings.shown(), &AtomicBool::new(false));
    let files = files.ok().unwrap().files;
    core.rebuild_playlist(files, trip.clone(), Some(trip), false, 0);
    core.browse.read = Some(Arc::new(move |folder, shown, off| {
        let mut listing = crate::browse_folder::read(folder, shown, off)?;
        if !facts_come_along {
            listing.facts = None;
        }
        Ok(listing)
    }));
    shown(&mut core);
    core.show_browse(true);
    settle(&mut core);
    (core, made)
}

/// Every file's picture is as bright as its first letter says.
fn shade(name: &str) -> u8 {
    name.as_bytes()[0]
}

pub(in crate::app_core_impl) fn picture(width: u32, height: u32) -> blaze_decode::DecodedImage {
    blaze_decode::DecodedImage {
        width,
        height,
        orig_width: 4000,
        orig_height: 2000,
        codec: "JPEG",
        format: blaze_decode::PixelFormat::Rgba8,
        pixels: vec![200; (width * height * 4) as usize],
        is_preview: false,
        color: blaze_decode::ColorTransform::srgb(),
        peak: 1.0,
        animated: None,
        pages: None,
        model: None,
        recovered: None,
        taken: None,
        facts: None,
        song: None,
        karaoke: false,
    }
}

/// These rows are in view, and all that can be made for them has been.
pub(in crate::app_core_impl) fn look(
    core: &mut AppCore,
    rows: std::ops::RangeInclusive<usize>,
    pixels: u32,
) {
    let version = core.browse_view().version;
    let at = |row| At { version, row };
    core.browse_in_view(at(*rows.start()), at(*rows.end()), pixels);
    finish(core);
}

pub(in crate::app_core_impl) fn finish(core: &mut AppCore) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        settle(core);
        let tiles = &core.browse.tiles;
        let busy = tiles.working() || tiles.asking.is_some() || tiles.planned.is_none();
        if !busy && core.browse.tiles.in_view.is_some() {
            // Once more, for what comes of the last one.
            let before = core.browse_tiles_version();
            core.tick();
            if core.browse_tiles_version() == before && !core.browse.tiles.working() {
                return;
            }
        }
        assert!(std::time::Instant::now() < end, "it never ends");
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn names(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("trip/{i:04}.jpg")).collect()
}

fn many(count: usize) -> (tempfile::TempDir, PathBuf) {
    let names = names(count);
    tree(&names.iter().map(String::as_str).collect::<Vec<_>>())
}

fn has_tile(core: &AppCore) -> Vec<bool> {
    let all = 0..core.browse_view().rows;
    all.map(|r| core.browse_tile(r).is_some()).collect()
}

/// A folder with a thousand files, of which ten are in view: those get their tiles first, then as many on either side, and
/// the others none at all. Sizes and dates are the same.
#[test]
fn only_whats_near_the_view_is_asked_for() {
    let (_dir, root) = many(1000);
    let (mut core, made) = browsing_where(&root, false);
    assert!(made.lock().unwrap().is_empty(), "nothing is in view yet");
    look(&mut core, 500..=509, 256);
    let mut log = made.lock().unwrap().clone();
    assert_eq!(log.len(), 30);
    let number = |n: &String| n[..4].parse::<usize>().unwrap();
    // By the order they were given in. Two are made at the same time, and on a busy machine one of them can take longer
    // than all the others together.
    let order: Vec<usize> = (core.browse.tiles.first_order.iter())
        .map(|name| number(&crate::browse::file_name(name).to_string()))
        .collect();
    let view = 500..=509;
    assert_eq!(order.len(), crate::thumbs::THUMB_MAX_FILL_JOBS);
    assert!(order[..10].iter().all(|n| view.contains(n)), "{order:?}");
    log.sort();
    assert_eq!((number(&log[0]), number(&log[29])), (490, 519));
    let there: Vec<_> = (0..1000)
        .filter(|&r| core.browse_tile(r).is_some())
        .collect();
    assert_eq!(there, (490..520).collect::<Vec<_>>());
    let known: Vec<_> = (0..1000)
        .filter(|&r| core.browse_facts(r).is_some())
        .collect();
    assert_eq!(known, there);
    let facts = core.browse_facts(500).unwrap();
    assert_eq!((facts.size, facts.modified.is_some()), (Some(1), true));
    let tile = core.browse_tile(500).unwrap();
    assert_eq!(
        (tile.width, tile.height, tile.rgba.len()),
        (256, 128, 256 * 128 * 4)
    );
}

/// Another order, a filter, another folder and back: a file keeps its tile, wherever its row is.
#[test]
fn a_tile_belongs_to_its_file() {
    let files = [
        "trip/a.jpg",
        "trip/b.jpg",
        "trip/c.jpg",
        "trip/in/x.jpg",
        "trip/in/y.jpg",
    ];
    let (_dir, root) = tree(&files);
    let (mut core, made) = browsing(&root);
    look(&mut core, 0..=3, 128);
    assert_eq!(made.lock().unwrap().len(), 3, "the folder has none");
    assert_eq!(has_tile(&core), [false, true, true, true]);
    let key = |core: &AppCore, name| core.browse_tile(at(core, name, 0).row).unwrap().key;
    let c = key(&core, "c.jpg");
    core.browse_set_sort(Sort {
        by: SortBy::Name,
        reversed: true,
    });
    settle(&mut core);
    assert_eq!(rows(&core), ["in", "c.jpg", "b.jpg", "a.jpg"]);
    assert_eq!(key(&core, "c.jpg"), c);
    filter(&mut core, "c");
    look(&mut core, 0..=0, 128);
    core.browse_to(root.join("trip/in"));
    settle(&mut core);
    look(&mut core, 0..=1, 128);
    assert_eq!(made.lock().unwrap().len(), 5);
    core.browse_back();
    settle(&mut core);
    look(&mut core, 0..=0, 128);
    assert_eq!(
        (rows(&core), key(&core, "c.jpg")),
        (vec!["c.jpg".to_string()], c)
    );
    // Closed and open again, too.
    core.show_browse(false);
    core.show_browse(true);
    look(&mut core, 0..=0, 128);
    assert_eq!(key(&core, "c.jpg"), c);
    assert_eq!(made.lock().unwrap().len(), 5, "each was made once");
}

/// Drawn larger, a tile is made again, and the small one stays until then. Drawn smaller, the large one will do.
#[test]
fn larger_tiles_are_made_when_theyre_drawn_larger() {
    let (_dir, root) = tree(&["trip/a.jpg"]);
    let (mut core, made) = browsing(&root);
    look(&mut core, 0..=0, 90);
    assert_eq!(core.browse_tile(0).unwrap().width, 128);
    let version = core.browse_view().version;
    let first = At { version, row: 0 };
    core.browse_in_view(first, first, 400);
    assert!(core.browse_tile(0).is_some());
    finish(&mut core);
    assert_eq!(core.browse_tile(0).unwrap().width, 512);
    look(&mut core, 0..=0, 90);
    assert_eq!(core.browse_tile(0).unwrap().width, 512);
    assert_eq!(made.lock().unwrap().len(), 2);
}

/// A file that was edited meanwhile gets another tile once the folder is read again. One that couldn't be read is only
/// tried again then.
#[test]
fn a_changed_file_gets_another_tile() {
    a_changed_file(true);
    a_changed_file(false);
}

fn a_changed_file(facts_come_along: bool) {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/broken.jpg"]);
    let (mut core, made) = browsing_where(&root, facts_come_along);
    look(&mut core, 0..=2, 128);
    assert_eq!(has_tile(&core), [true, true, false]);
    let count = |name: &str| made.lock().unwrap().iter().filter(|n| *n == name).count();
    for _ in 0..3 {
        look(&mut core, 0..=1, 128);
        look(&mut core, 0..=2, 128);
    }
    assert_eq!(
        (count("a.jpg"), count("broken.jpg")),
        (1, 1),
        "nobody tries that over and over"
    );
    let before = core.browse_tile(1).unwrap().key;
    std::fs::write(root.join("trip/b.jpg"), b"longer").unwrap();
    std::fs::write(root.join("trip/broken.jpg"), b"longer").unwrap();
    core.browse_refresh();
    settle(&mut core);
    look(&mut core, 0..=2, 128);
    assert_eq!(core.browse_facts(1).unwrap().size, Some(6));
    assert_eq!(
        (count("a.jpg"), count("b.jpg"), count("broken.jpg")),
        (1, 2, 2)
    );
    assert_ne!(core.browse_tile(1).unwrap().key, before);
}

/// Another look for ANSI art is another shape for every piece, in Browse's own small pictures too. They were made once and
/// kept, so the grid showed pieces in the old look beside a viewer in the new one, most plainly where Browse is in another
/// folder than the viewer and the viewer has no piece at all (the review of 2027-01-01). The pieces' tiles are made anew,
/// the old ones stay until then, and no photo's tile is touched.
#[test]
fn another_look_for_ansi_art_makes_the_pieces_tiles_anew() {
    use crate::settings::AnsiArtLook;
    let _look = blaze_decode::force_scene_look(
        blaze_decode::SceneLook::AsFile,
        blaze_decode::SceneIce::AsFile,
    );
    let (_dir, root) = tree(&["trip/a.jpg", "art/b.jpg", "art/p.ans"]);
    let (mut core, made) = browsing(&root);
    core.browse_to(root.join("art"));
    settle(&mut core);
    look(&mut core, 0..=1, 128);
    assert_eq!(has_tile(&core), [true, true]);
    let count = |name: &str| made.lock().unwrap().iter().filter(|n| *n == name).count();
    assert_eq!((count("b.jpg"), count("p.ans")), (1, 1));
    let before = (
        core.browse_tile(0).unwrap().key,
        core.browse_tile(1).unwrap().key,
    );

    core.set_ansi_art_look(AnsiArtLook::Square);
    assert!(
        core.browse_tile(1).is_some(),
        "the old one stays until the new one is there"
    );
    finish(&mut core);
    assert_eq!((count("b.jpg"), count("p.ans")), (1, 2));
    let after = (
        core.browse_tile(0).unwrap().key,
        core.browse_tile(1).unwrap().key,
    );
    assert_eq!(after.0, before.0, "the photo's is the one it was");
    assert_ne!(after.1, before.1);

    // The same choice again is no change, and nothing is made.
    core.set_ansi_art_look(AnsiArtLook::Square);
    finish(&mut core);
    assert_eq!((count("b.jpg"), count("p.ans")), (1, 2));
}

/// The strip and Browse at once, both with more in view than there's room for: together they never hold more than the
/// strip did alone.
#[test]
fn the_strip_and_browse_share_the_memory() {
    let (_dir, root) = many(600);
    let (mut core, _) = browsing(&root);
    core.native_thumbs = true;
    core.show_browse(false);
    core.thumbs.enable();
    let fill = |core: &mut AppCore| {
        for item in 0..600 {
            let demand = core.thumbs.demand(300);
            let pixels = crate::thumbs::ThumbPixels {
                rgba: Vec::new(),
                pages: None,
                orig_w: 1,
                orig_h: 1,
                codec: "JPEG",
            };
            let (bytes, tier) = (512 * 512 * 4, ThumbTier::Full);
            core.thumbs
                .cache
                .insert(item, tier, 512, 512, bytes, pixels, &demand);
        }
    };
    let used =
        |core: &AppCore| core.thumbs.cache.used_bytes() + core.browse.tiles.cache.used_bytes();
    let budget = |core: &AppCore| core.thumbs.cache.budget() + core.browse.tiles.cache.budget();
    fill(&mut core);
    assert!(
        used(&core) > THUMB_BUDGET_BYTES * 9 / 10,
        "the strip has it all"
    );
    core.show_browse(true);
    settle(&mut core);
    look(&mut core, 0..=299, 512);
    fill(&mut core);
    assert!(core.browse.tiles.cache.used_bytes() > THUMB_BUDGET_BYTES / 3);
    assert!(used(&core) <= THUMB_BUDGET_BYTES && budget(&core) <= THUMB_BUDGET_BYTES);
    core.show_browse(false);
    fill(&mut core);
    assert!(used(&core) <= THUMB_BUDGET_BYTES && budget(&core) <= THUMB_BUDGET_BYTES);
    assert!(
        core.thumbs.cache.used_bytes() > THUMB_BUDGET_BYTES * 3 / 4,
        "it has most of it back"
    );
}

/// A tile that the strip has already isn't made again.
#[test]
fn the_strips_tiles_are_used() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "trip/in/x.jpg"]);
    let (mut core, made) = browsing(&root);
    core.thumbs.enable();
    let demand = core.thumbs.demand(0);
    let pixels = crate::thumbs::ThumbPixels {
        rgba: vec![7; 4],
        pages: None,
        orig_w: 1,
        orig_h: 1,
        codec: "JPEG",
    };
    core.thumbs
        .cache
        .insert(0, ThumbTier::Full, 1, 1, 4, pixels, &demand);
    look(&mut core, 0..=2, 256);
    assert_eq!(*made.lock().unwrap(), ["b.jpg"]);
    assert_eq!(core.browse_tile(1).unwrap().rgba, [7; 4]);
}

/// A film that can't be read is a dark box in the strip. Browse shows its icon there, and takes the strip's picture as soon as there is one (Ember, 2026-12-31).
#[test]
fn a_dark_box_of_the_strip_isnt_a_picture() {
    let (_dir, root) = tree(&["trip/broken.mp4", "trip/photo.jpg"]);
    let (mut core, _) = browsing(&root);
    core.thumbs.enable();
    let put = |core: &mut AppCore, img: blaze_decode::DecodedImage| {
        let small = blaze_decode::derive_thumbnail(img, crate::thumbs::THUMB_EDGE).unwrap();
        let demand = core.thumbs.demand(0);
        let pixels = crate::thumbs::ThumbPixels {
            rgba: small.pixels,
            pages: None,
            orig_w: small.orig_width,
            orig_h: small.orig_height,
            codec: small.codec,
        };
        let (w, h, bytes) = (small.width, small.height, pixels.rgba.len() as u64);
        let cache = &mut core.thumbs.cache;
        cache.clear();
        cache.insert(0, ThumbTier::Full, w, h, bytes, pixels, &demand);
    };
    let dark = crate::engine::video_placeholder(crate::video::VideoContainer::Mp4);
    put(&mut core, dark);
    assert_eq!(has_tile(&core), [false, false]);
    // A real picture, also one that's as large as the box.
    let mut real = crate::engine::video_placeholder(crate::video::VideoContainer::Mp4);
    let middle = real.pixels.len() / 2;
    real.pixels[..middle].fill(180);
    put(&mut core, real);
    assert_eq!(has_tile(&core), [true, false]);
}

/// While somebody holds the arrow key to go through photos, nothing is made for Browse. While a film plays it goes on, on
/// threads that aren't the viewer's.
#[test]
fn whoever_blazes_gets_the_machine() {
    let (_dir, root) = many(300);
    let (mut core, made) = browsing(&root);
    core.pointer_nav = Some(Action::Next);
    let version = core.browse_view().version;
    core.browse_in_view(At { version, row: 0 }, At { version, row: 9 }, 256);
    for _ in 0..20 {
        core.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(made.lock().unwrap().is_empty());
    core.pointer_nav = None;
    let film = plays(&mut core);
    finish(&mut core);
    assert_eq!(made.lock().unwrap().len(), 20);
    assert!(core.video.is_some(), "{film:?}");
}

/// Everything in view is there: nobody is woken, and nothing is asked again.
#[test]
fn with_all_tiles_there_nobody_is_woken() {
    let (_dir, root) = many(50);
    let (mut core, made) = browsing(&root);
    look(&mut core, 0..=49, 256);
    let (count, version) = (made.lock().unwrap().len(), core.browse_tiles_version());
    for _ in 0..50 {
        core.now += Duration::from_millis(16);
        assert_eq!(core.tick_browse(core.now), None);
    }
    core.show_browse(false);
    for _ in 0..50 {
        assert_eq!(core.tick_browse(core.now), None);
    }
    assert_eq!(made.lock().unwrap().len(), count);
    assert_eq!(core.browse_tiles_version(), version);
}

/// A drive that doesn't answer about sizes and dates holds up neither the app nor the next folder.
#[test]
fn facts_that_never_come_hold_nobody_up() {
    let (_dir, root) = tree(&["trip/a.jpg", "other/b.jpg"]);
    let (mut core, _) = browsing(&root);
    look(&mut core, 0..=0, 128);
    let (_never, answer) = std::sync::mpsc::channel();
    let off = Arc::<AtomicBool>::default();
    core.browse.tiles.asking = Some(Asking {
        about: vec![0],
        listing: core.browse.tiles.listing,
        off: off.clone(),
        answer,
        asked: core.now,
    });
    core.now += Duration::from_secs(1);
    let next = core.tick_browse(core.now).unwrap();
    assert!(
        next >= core.now + Duration::from_millis(50),
        "looked at now and then"
    );
    core.browse_to(root.join("other"));
    settle(&mut core);
    look(&mut core, 0..=0, 128);
    assert!(off.load(Ordering::Relaxed), "nobody waits for it any more");
    assert_eq!(core.browse_facts(0).unwrap().size, Some(1));
}

/// A picture that was finished in the moment when somebody went to another folder. There, its number belongs to another
/// file.
#[test]
fn a_late_picture_never_lands_on_another_file() {
    let (_dir, root) = tree(&["trip/a.jpg", "trip/b.jpg", "other/x.jpg", "other/y.jpg"]);
    let (mut core, made) = browsing(&root);
    let version = core.browse_view().version;
    core.browse_in_view(At { version, row: 0 }, At { version, row: 1 }, 128);
    core.tick();
    // Both are finished, and nobody has taken them in.
    while made.lock().unwrap().len() < 2 || !core.browse.tiles.pool.as_ref().unwrap().0.idle() {
        std::thread::sleep(Duration::from_micros(200));
    }
    let old = core.browse.tiles.listing;
    core.browse_to(root.join("other"));
    settle(&mut core);
    look(&mut core, 0..=1, 128);
    // And one that comes even later, when the tiles for this folder have been ordered.
    let mut late = picture(128, 64);
    late.pixels.fill(shade("a.jpg"));
    let kind = blaze_core::RepKind::Fit;
    let mut late = crate::decode_pool::Outcome::synthetic(0, 0, old, kind, Ok(late));
    late.key.purpose = Purpose::Thumb;
    let sender = core.browse.tiles.pool.as_ref().unwrap().0.test_sender();
    sender.send(late).unwrap();
    core.tick();
    for (row, name) in rows(&core).iter().enumerate() {
        let tile = core.browse_tile(row).unwrap();
        assert_eq!(tile.rgba[0], shade(name), "{name}");
    }
}

/// A file that's only in the cloud gets no tile, and nobody reads it: that would download it (OneDrive's folder backup
/// makes Pictures such a folder). Made up here with FILE_ATTRIBUTE_OFFLINE, the one a program may set; the others have
/// their tiles.
#[cfg(windows)]
#[test]
fn a_file_only_in_the_cloud_gets_no_tile_and_isnt_read() {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE};
    let (_dir, root) = many(6);
    let away = root.join("trip").join("0002.jpg");
    let wide: Vec<u16> = away.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a nul-terminated path to a file of our own.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_OFFLINE).unwrap() };
    let (mut core, made) = browsing_where(&root, true);
    look(&mut core, 0..=5, 64);
    let read = made.lock().unwrap().clone();
    assert!(!read.iter().any(|n| n.ends_with("0002.jpg")), "{read:?}");
    assert_eq!(has_tile(&core), [true, true, false, true, true, true]);
}

/// A folder full of karaoke ZIPs is a folder full of songs (task #418). Nobody has looked into them yet, and their small pictures bring it out. Another ZIP keeps its icon.
#[test]
fn a_karaoke_zip_gets_its_title() {
    let _on = crate::audio::force(true);
    let (_dir, root) = tree(&["trip/a.jpg"]);
    let zip = crate::app_core_impl::karaoke::tests::zip;
    let graphics = crate::karaoke::tests::made_up(60, 120);
    let song = root.join("trip/b.zip");
    zip(&song, &[("b.cdg", &graphics), ("b.flac", b"fLaC")]);
    zip(&root.join("trip/c.zip"), &[("c.jpg", b"no song")]);
    let (mut core, _) = browsing(&root);
    assert_eq!(rows(&core), ["a.jpg", "b.zip", "c.zip"]);
    let archives = |core: &AppCore| [1, 2].map(|r| core.browse_row(r).unwrap().is_archive);
    look(&mut core, 0..=2, 64);
    assert_eq!(archives(&core), [false, true]);
    assert_eq!(has_tile(&core)[1..], [true, false]);
}

/// On Windows a film's quick preview is only a flat placeholder, and Browse kept that: black boxes in the grid. It asks for the real picture there, and for two films
/// at a time, as each takes a decoder of the system. A film that has none keeps its icon.
#[test]
fn films_have_their_picture_in_browse() {
    let mut names: Vec<String> = (0..5).map(|n| format!("trip/film {n}.mp4")).collect();
    names.extend(["trip/no picture.mp4".into(), "trip/photo.jpg".into()]);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, root) = tree(&names);
    let (mut core, _) = browsing(&root);
    let at_once = Arc::new(Mutex::new((0, 0)));
    let quick = Arc::new(Mutex::new(Vec::new()));
    let (count, log) = (at_once.clone(), quick.clone());
    let decode = move |source: &dyn ItemSource,
                       item: usize,
                       fit: Option<FitBox>,
                       preview: bool,
                       purpose: Purpose,
                       _: &AtomicBool| {
        let name = source.name(item).to_string();
        let film = name.ends_with(".mp4");
        if purpose == Purpose::Thumb && film {
            log.lock().unwrap().push(preview);
        }
        if film && preview && crate::engine::poster_select_supported()
            || name.contains("no picture")
        {
            return Ok(crate::engine::video_placeholder(
                crate::video::VideoContainer::Mp4,
            ));
        }
        if film {
            let mut n = count.lock().unwrap();
            n.0 += 1;
            n.1 = n.1.max(n.0);
            drop(n);
            std::thread::sleep(Duration::from_millis(20));
            count.lock().unwrap().0 -= 1;
        }
        let edge = fit.map_or(8, |f| f.max_width);
        Ok(picture(edge, edge / 2))
    };
    (core.pool, core.results) = DecodePool::new(4, 1 << 30, Arc::new(decode));
    look(&mut core, 0..=6, 256);
    let there: Vec<_> = rows(&core).into_iter().zip(has_tile(&core)).collect();
    let windows = crate::engine::poster_select_supported();
    for (name, tile) in there {
        // Elsewhere the viewer's strip has the flat one by then, and Browse takes that.
        if windows || !name.contains("no picture") {
            assert_eq!(tile, !name.contains("no picture"), "{name}");
        }
    }
    assert!(quick
        .lock()
        .unwrap()
        .iter()
        .all(|&preview| preview != windows));
    if windows {
        assert_eq!(
            at_once.lock().unwrap().1,
            crate::browse_tiles::FILMS_AT_ONCE
        );
    }
}
