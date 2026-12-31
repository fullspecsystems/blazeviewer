//! Karaoke while its song plays (task #418).

use super::super::audio_play::tests::{effects, sample, song_core};
use super::super::test_support::{AuxLog, AuxOk};
use super::*;
use crate::karaoke::tests::made_up;
use crate::video::AudioClockState;
use std::sync::{Arc, Mutex};

/// A karaoke song on screen with its first picture, and how often something was drawn over it.
fn karaoke_core() -> (
    AppCore,
    (crate::audio::Forced, tempfile::TempDir),
    Arc<Mutex<AuxLog>>,
) {
    let (mut core, on) = song_core();
    let dir = tempfile::tempdir().unwrap();
    let song = dir.path().join("song.flac");
    std::fs::write(&song, b"fLaC").unwrap();
    std::fs::write(song.with_extension("cdg"), made_up(60, 120)).unwrap();
    core.source = Arc::new(blaze_source::FsSource::new(vec![song]));
    let file = SongFile::new(core.source.as_ref(), 0);
    let image = crate::karaoke::still(file, "FLAC", true).unwrap();
    assert_eq!((image.width, image.height), SIZE);
    let meta = crate::engine::meta_for(core.source.as_ref(), 0, Path::new("/"), &image);
    assert!(meta.karaoke);
    core.meta_cache.insert(0, meta.clone());
    core.current = Some(meta);
    let log = Arc::<Mutex<AuxLog>>::default();
    core.renderer = Some(Box::new(AuxOk(log.clone())));
    (core, (on, dir), log)
}

/// Ticks until the graphics are read, and says how often it drew since.
fn drawn(core: &mut AppCore, log: &Mutex<AuxLog>) -> usize {
    let before = log.lock().unwrap().viewer_presents;
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        core.tick_karaoke(core.now);
        let reads = core
            .audio_play
            .as_ref()
            .is_some_and(|a| a.karaoke.is_opening());
        if !reads {
            return log.lock().unwrap().viewer_presents - before;
        }
        assert!(std::time::Instant::now() < end, "it's never read");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The song has the window to itself, and before it plays nothing else happens.
#[test]
fn a_karaoke_song_gets_the_whole_window() {
    let (mut core, _on, log) = karaoke_core();
    assert!(core.is_karaoke(0) && core.item_is_audio(0));
    assert_eq!(core.view_for(0).room, None);
    assert_eq!(core.waveform_frame(), None);
    core.tick_song_words();
    core.sound_picture_changed();
    assert_eq!(core.view.room, None, "and nothing takes it back");
    assert_eq!(core.tick_karaoke(core.now), None, "it waits for P");
    assert_eq!(log.lock().unwrap().viewer_presents, 0);
    // Any other song keeps its place above the waveform.
    core.current.as_mut().unwrap().karaoke = false;
    core.meta_cache.get_mut(&0).unwrap().karaoke = false;
    assert!(core.view_for(0).room.is_some());
}

/// The picture follows the song, draws only when something is different, and sleeps until then.
#[test]
fn the_picture_moves_with_the_song() {
    let (mut core, _on, log) = karaoke_core();
    core.toggle_play_pause();
    let id = core.audio_play.as_ref().unwrap().session.id();
    effects(&mut core);
    let heard = |core: &mut AppCore, state, secs: f64| {
        core.video_audio_clock(sample(id, state, secs));
    };
    heard(&mut core, AudioClockState::Playing, 0.0);
    // At the very beginning the screen is empty. The title that's up already stays instead.
    assert_eq!(drawn(&mut core, &log), 0);
    core.now += Duration::from_secs(3);
    heard(&mut core, AudioClockState::Playing, 3.0);
    assert_eq!(drawn(&mut core, &log), 1, "the title has come");
    // From here to 20 s nothing changes, and nobody is woken for it.
    let wake = core.tick_karaoke(core.now).unwrap();
    let sleeps = wake.duration_since(core.now).as_secs_f64();
    assert!((16.5..17.1).contains(&sleeps), "{sleeps}");
    core.now += Duration::from_secs(1);
    heard(&mut core, AudioClockState::Playing, 4.0);
    assert_eq!(drawn(&mut core, &log), 0);
    // A picture that was put up again, as with another size of the window, is drawn over at once.
    core.last_present = Some(core.now);
    assert_eq!(drawn(&mut core, &log), 1);
    assert_eq!(drawn(&mut core, &log), 0);
    // Paused, nothing wakes. After a jump back it's the picture from there.
    heard(&mut core, AudioClockState::Paused, 25.0);
    assert_eq!(drawn(&mut core, &log), 1);
    assert_eq!(core.tick_karaoke(core.now), None);
    heard(&mut core, AudioClockState::Paused, 3.0);
    assert_eq!(drawn(&mut core, &log), 1);
}

/// The words are where the controls would be, so those come and go as with a film.
#[test]
fn the_controls_get_out_of_the_words_way() {
    let (mut core, _on, _log) = karaoke_core();
    (core.native_info, core.info_line) = (true, false);
    core.viewport.height = 1000;
    core.toggle_play_pause();
    assert!(core.info_line_visible(), "for a moment");
    core.video_osd = None; // its time is up
    assert!(!core.info_line_visible(), "and then they're gone");
    core.video_hover_reveal(900.0);
    assert!(core.info_line_visible(), "the pointer brings them back");
}

/// A ZIP with these files in it.
pub(in crate::app_core_impl) fn zip(path: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, bytes) in files {
        let how = zip::write::SimpleFileOptions::default();
        zip.start_file(*name, how).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

/// JD, 2026-12-31: a folder full of karaoke ZIPs is a folder full of songs. Another ZIP stays a door, and what's done with files is done with the ZIP.
#[test]
fn a_karaoke_zip_is_a_song_in_its_folder() {
    use crate::decode_pool::Purpose;
    use crate::video::{item_kind, LibraryItemKind};
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let (song, photos) = (dir.path().join("Song.zip"), dir.path().join("photos.zip"));
    zip(
        &song,
        &[("Song.cdg", &made_up(60, 120)), ("Song.flac", b"fLaC")],
    );
    zip(&photos, &[("a.jpg", b"a"), ("b.jpg", b"b")]);
    let source: Arc<dyn blaze_source::ItemSource> =
        Arc::new(blaze_source::FsSource::new(vec![song.clone(), photos]));
    let never = std::sync::atomic::AtomicBool::new(false);
    let decode = |i, purpose| {
        crate::engine::decode_item_for(source.as_ref(), i, None, false, purpose, &never).unwrap()
    };
    for purpose in [Purpose::Thumb, Purpose::Display] {
        let title = decode(0, purpose);
        assert!(title.karaoke, "{purpose:?}");
        assert_eq!(title.codec, "FLAC");
        assert!(!decode(1, purpose).karaoke);
    }
    let kind = |i| item_kind(source.as_ref(), i);
    assert!(matches!(kind(0), LibraryItemKind::Audio(_)));
    assert!(matches!(kind(1), LibraryItemKind::Archive(_)));

    let mut core = super::super::test_support::test_core();
    core.source = source.clone();
    core.playlist = blaze_core::Playlist::new(2, 1);
    (core.displayed_item, core.target_item) = (Some(0), Some(0));
    let meta =
        crate::engine::meta_for(source.as_ref(), 0, dir.path(), &decode(0, Purpose::Display));
    core.meta_cache.insert(0, meta.clone());
    core.current = Some(meta);
    core.toggle_play_pause();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let plays = |fx: Vec<contract::CoreEffect>| {
        let starts = |e: &_| matches!(e, contract::CoreEffect::StartAudio { .. });
        fx.iter().any(starts)
    };
    while !plays(effects(&mut core)) {
        assert!(std::time::Instant::now() < end, "it never starts");
        core.poll_audio();
        core.tick_karaoke(core.now);
        std::thread::sleep(Duration::from_millis(1));
    }
    while core.audio_play.as_ref().unwrap().karaoke.is_opening() {
        assert!(std::time::Instant::now() < end, "no graphics");
        core.tick_karaoke(core.now);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(core.source.path(0), Some(&*song), "the file is the ZIP");
    let details = crate::media_details::probe_job(source.as_ref(), 0, 1);
    assert!(details.track.is_some());
}

/// Looking into a ZIP that's only in the cloud would download it. It stays a door.
#[test]
fn a_zip_in_the_cloud_is_left_alone() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let cloud = dir.path().join(crate::browse_counts::TEST_CLOUD);
    std::fs::create_dir(&cloud).unwrap();
    let song = cloud.join("Song.zip");
    zip(
        &song,
        &[("Song.cdg", &made_up(60, 120)), ("Song.flac", b"fLaC")],
    );
    let source = blaze_source::FsSource::new(vec![song]);
    assert!(!crate::engine::is_packed_song(&source, 0));
}

/// A song as a CD drive reads it: sound and graphics in turn, in one file.
fn rip(graphics: &[u8]) -> Vec<u8> {
    let sectors = graphics.chunks_exact(96);
    sectors.flat_map(|g| [&[0; 2352][..], g].concat()).collect()
}

/// A `.bin` can be anything. Listing a folder finds out which ones are a song or a disc, and leaves the others out (tasks #420 and #421).
#[test]
fn a_folder_lists_the_bins_that_it_knows() {
    use crate::video::{item_kind, LibraryItemKind};
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| std::fs::write(dir.path().join(name), bytes).unwrap();
    let mut disc = vec![0; 2352 * 30];
    disc[1..11].fill(255);
    disc[15] = 1;
    file("a disc.bin", &disc);
    file("firmware.bin", &vec![7; 2448 * 90]);
    file("song.bin", &rip(&made_up(60, 120)));
    // Without a disc's parity it isn't known to be graphics.
    file("without.bin", &rip(&vec![9; 24 * 300 * 5]));
    let mut found = Vec::new();
    let all = crate::scan::Shown::ALL;
    crate::scan::collect_images(dir.path(), false, all, None, &mut found);
    found.sort();
    let source = blaze_source::FsSource::new(found);
    let kinds: Vec<_> = (0..source.len())
        .map(|i| (source.name(i).to_string(), item_kind(&source, i)))
        .collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    let disc = LibraryItemKind::Archive(blaze_source::ArchiveKind::Disc);
    assert_eq!(kinds[0], ("a disc.bin".to_string(), disc));
    assert!(matches!(kinds[1].1, LibraryItemKind::Audio(_)));
    let title = crate::karaoke::still(SongFile::new(&source, 1), "WAV", true).unwrap();
    assert!(title.karaoke);
    // Everybody else calls it what it is, too.
    let known = |name: &str| crate::video::classify_library_file(&dir.path().join(name));
    assert_eq!(known("song.bin"), Some(kinds[1].1));
    assert_eq!(known("firmware.bin"), None);
}
