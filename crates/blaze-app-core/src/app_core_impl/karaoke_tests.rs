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
            .is_some_and(|a| a.karaoke.is_opening() || a.karaoke.may_get_better());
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

/// Another program puts an ordinary ZIP in the place of a song, and then a song again. The folder is the same one all the time. It stayed the first song until Blaze was closed, and
/// Play said that the file can't be read (Armin, 2026-12-31).
#[test]
fn a_song_that_becomes_an_ordinary_zip_is_a_door() {
    use crate::decode_pool::Purpose;
    use crate::video::{item_kind, LibraryItemKind};
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Song.zip");
    let song: [(&str, &[u8]); 2] = [("Song.cdg", &made_up(60, 120)), ("Song.flac", b"fLaC")];
    zip(&path, &song);
    let source = blaze_source::FsSource::new(vec![path.clone()]);
    let never = std::sync::atomic::AtomicBool::new(false);
    let decode =
        |purpose| crate::engine::decode_item_for(&source, 0, None, false, purpose, &never).unwrap();
    for purpose in [Purpose::Display, Purpose::Thumb] {
        assert!(decode(purpose).karaoke);
        zip(&path, &[("a.jpg", b"a"), ("b.jpg", b"b"), ("c.jpg", b"c")]);
        assert!(!decode(purpose).karaoke, "{purpose:?}");
        assert!(matches!(item_kind(&source, 0), LibraryItemKind::Archive(_)));
        zip(&path, &song);
        assert!(decode(purpose).karaoke, "{purpose:?}");
        assert!(matches!(item_kind(&source, 0), LibraryItemKind::Audio(_)));
    }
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

fn listed(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let all = crate::scan::Shown::ALL;
    crate::scan::collect_images(folder, false, all, None, &mut found);
    let found = crate::scan::dedup_companions(found, None);
    let mut names: Vec<_> = found
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Graphics are their song's picture, so they aren't listed beside it. Without a song they're a file like any other (JD, 2026-12-31). The same in an archive, and whoever opens
/// the graphics gets the song.
#[test]
fn graphics_are_listed_without_a_song() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let all = [
        ("Pair.cdg", made_up(9, 9)),
        ("Pair.FLAC", b"fLaC".to_vec()),
        ("alone.CDG", made_up(9, 9)),
        ("photo.jpg", b"photo".to_vec()),
    ];
    for (name, bytes) in &all {
        std::fs::write(dir.path().join(name), bytes).unwrap();
    }
    let without = ["Pair.FLAC", "alone.CDG", "photo.jpg"];
    assert_eq!(listed(dir.path()), without);
    let files: Vec<_> = all.iter().map(|(n, b)| (*n, &b[..])).collect();
    let packed = dir.path().join("all.zip");
    zip(&packed, &files);
    let inside = crate::scan::open_archive(&packed, None).unwrap().source;
    let mut names: Vec<_> = (0..inside.len())
        .map(|i| inside.name(i).to_string())
        .collect();
    names.sort();
    assert_eq!(names, without);
    let i = (0..inside.len()).find(|&i| inside.name(i) == "Pair.FLAC");
    let song = SongFile::new(inside.as_ref(), i.unwrap());
    assert!(
        crate::karaoke::read(song, None).is_some(),
        "and they're still beside it"
    );

    let opens = |name: &str| {
        let plan = crate::opening::plan(vec![dir.path().join(name)], false, None);
        match plan.cursor {
            blaze_core::open::Cursor::At(at) => at.file_name().unwrap().to_owned(),
            other => panic!("{other:?}"),
        }
    };
    assert!(opens("Pair.cdg").eq_ignore_ascii_case("Pair.flac"));
    assert_eq!(opens("alone.CDG"), "alone.CDG");
}

/// Without a song they play all the same, silently and as long as they are, and a message says why there's nothing to hear.
#[test]
fn graphics_play_by_themselves() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alone.cdg");
    std::fs::write(&path, made_up(60, 120)).unwrap();
    let source: Arc<dyn blaze_source::ItemSource> =
        Arc::new(blaze_source::FsSource::new(vec![path.clone()]));
    let file = SongFile::new(source.as_ref(), 0);
    let title = crate::karaoke::still(file, "CD+G", true).unwrap();
    assert!(title.karaoke);
    let song = crate::karaoke::read(file, None).unwrap();
    let wav = crate::karaoke::silence(&song);
    assert_eq!(wav.len(), 44 + 60 * 8000);
    assert!(wav[44..].iter().all(|&b| b == 128));

    let mut core = super::super::test_support::test_core();
    core.native_toast = true;
    core.source = source.clone();
    core.playlist = blaze_core::Playlist::new(1, 1);
    (core.displayed_item, core.target_item) = (Some(0), Some(0));
    let meta = crate::engine::meta_for(source.as_ref(), 0, dir.path(), &title);
    core.meta_cache.insert(0, meta.clone());
    core.current = Some(meta);
    core.toggle_play_pause();
    let says = core.toast_native.as_ref().unwrap().message.clone();
    assert!(says.contains("no sound"), "{says}");
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let starts = |fx: Vec<contract::CoreEffect>| {
        fx.iter()
            .any(|e| matches!(e, contract::CoreEffect::StartAudio { .. }))
    };
    while !starts(effects(&mut core)) {
        assert!(std::time::Instant::now() < end, "it never starts");
        core.poll_audio();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Delete takes both files of a karaoke song, and one of the graphics leaves the song (JD, 2026-12-31). Graphics that another song needs stay, and so does a file that's only
/// called like that.
#[test]
fn a_songs_graphics_go_with_it() {
    use crate::live_pair::other_half;
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let write = |name: &str, bytes: &[u8]| std::fs::write(at(name), bytes).unwrap();
    let half = |name: &str| other_half(&at(name)).map(|(p, _)| p);
    write("a.flac", b"fLaC");
    assert_eq!(half("a.flac"), None);
    write("a.cdg", b"notes about a CD, and no graphics");
    assert_eq!(half("a.flac"), None, "it isn't what it's called");
    write("a.cdg", &made_up(9, 9));
    assert_eq!(half("a.flac"), Some(at("a.cdg")));
    assert_eq!(half("a.cdg"), None);
    write("a b.flac", b"fLaC");
    assert_eq!(half("a.flac"), Some(at("a.cdg")), "that's another song");
    write("a.mp3", b"the same song once more");
    assert_eq!((half("a.flac"), half("a.mp3")), (None, None));

    // Moving and renaming take them along, by the same rule as for lyrics.
    let beside: Vec<String> = ["b.mp3", "b.cdg", "b.lrc", "c.cdg"]
        .map(String::from)
        .into();
    let names = |of: &str| {
        let all = crate::quick_sort::companions_in(of, &beside);
        all.into_iter()
            .map(|c| c.renamed_for("new.mp3"))
            .collect::<Vec<_>>()
    };
    assert_eq!(names("b.mp3"), ["new.cdg", "new.lrc"]);
    assert!(names("b.cdg").is_empty(), "the graphics take nothing along");
}

/// Details say what the file is and whether it was damaged, and nothing about the silence that's played.
#[test]
fn details_tell_the_condition() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let says = |name: &str, graphics: &[u8]| {
        std::fs::write(dir.path().join(name), graphics).unwrap();
        let source = blaze_source::FsSource::new(vec![dir.path().join(name)]);
        let rows = crate::media_details::probe_job(&source, 0, 1)
            .track
            .unwrap()
            .rows;
        let rows = rows.iter().filter_map(|r| match r {
            crate::panels::DetailRow::Pair { label, value } => Some(format!("{label}: {value}")),
            _ => None,
        });
        rows.collect::<Vec<_>>().join("; ")
    };
    let good = made_up(60, 120);
    let all = says("good.cdg", &good);
    assert!(
        all.contains("CD+G karaoke graphics") && all.contains("1:00"),
        "{all}"
    );
    assert!(all.ends_with("Condition: No damage found"), "{all}");
    assert!(!all.contains("PCM") && !all.contains("kHz"), "{all}");
    let packet = |n: usize| (2 * 300 + n) * 24;
    let mut bad = good.clone();
    bad[packet(3) + 9] ^= 0x11;
    let all = says("bad.cdg", &bad);
    assert!(
        all.ends_with("Condition: 1 damaged piece, repaired"),
        "{all}"
    );
    bad[packet(9) + 9] ^= 0x11;
    let all = says("two.cdg", &bad);
    assert!(
        all.ends_with("Condition: 2 damaged pieces, all repaired"),
        "{all}"
    );
    // Two whole packets that nothing can be known about.
    for i in 0..48 {
        bad[packet(40) + i] = (i * 37 + 11) as u8 & 0x3F;
    }
    (bad[packet(40)], bad[packet(41)]) = (9, 9);
    let all = says("worse.cdg", &bad);
    let (_, condition) = all.rsplit_once("Condition: ").unwrap();
    assert!(
        condition.contains(" of ") && condition.ends_with("damaged pieces repaired"),
        "{all}"
    );
    // Somebody took the parity away, so nobody can tell.
    let mut without = good.clone();
    for packet in without.chunks_exact_mut(24) {
        (packet[2], packet[3]) = (0, 0);
        packet[20..].fill(0);
    }
    let all = says("without.cdg", &without);
    assert!(
        all.ends_with("Condition: Can't be checked for damage"),
        "{all}"
    );
}

/// In any archive (JD, 2026-12-31), also in one that has no way of its own to say what's beside a file: a compressed tar, as a 7z, keeps only what Blaze can show.
#[test]
fn karaoke_plays_in_an_archive_that_is_unpacked() {
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("songs.tar.gz");
    let gz = std::fs::File::create(&path).unwrap();
    let gz = flate2::write::GzEncoder::new(gz, flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    let graphics = made_up(60, 120);
    for (name, bytes) in [
        ("One/a.cdg", &graphics[..]),
        ("One/a.flac", b"fLaC"),
        ("Two/a.flac", b"fLaC"),
        ("Two/b.CDG", &graphics[..]),
        ("Three/a.flac", b"fLaC"),
        ("Three/b.flac", b"fLaC"),
        ("Three/c.cdg", &graphics[..]),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    let source = crate::scan::open_archive(&path, None).unwrap().source;
    let names: Vec<_> = (0..source.len()).map(|i| source.name(i)).collect();
    // One song and one file with graphics belong together whatever they're called. With two songs nobody knows.
    let three = ["Three/a.flac", "Three/b.flac", "Three/c.cdg"];
    assert_eq!(
        names,
        [&["One/a.flac"], &three[..], &["Two/a.flac"]].concat()
    );
    let has = |i| {
        let file = SongFile::new(source.as_ref(), i);
        let (all, first) = (
            crate::karaoke::read(file, None),
            crate::karaoke::read(file, Some(9)),
        );
        assert_eq!(all.is_some(), first.is_some());
        all.is_some()
    };
    assert_eq!([0, 1, 2, 3, 4].map(has), [true, false, false, true, true]);
    assert!(
        source.sibling_bytes(0, "One/a.cdg", 100).is_err(),
        "too much"
    );
    assert!(
        source.sibling_bytes(4, "One/a.cdg", 1 << 30).is_err(),
        "another folder"
    );
}

/// The Transcript tab has the words from the picture. JD opened it for a karaoke song and got "All transcribed" above nothing: a speech engine had listened to music without a singer.
#[test]
fn the_transcript_of_a_karaoke_song_is_what_the_disc_shows() {
    use super::super::transcription::tests::FakeHost;
    use crate::karaoke_lyrics::{Lyrics, SungLine, SungWord};
    use crate::overlay::InspectorTab;
    let (mut core, _on, _log) = karaoke_core();
    let host = FakeHost::new(crate::transcription::fake::Behaviour::Answers);
    core.set_transcriber(Some(host.clone()));
    core.native_inspector = true;
    let line = |at: &[u64], text: &str, screen| SungLine {
        words: (text.split(' ').zip(at))
            .map(|(text, at)| SungWord {
                at: Duration::from_secs(*at),
                text: text.into(),
            })
            .collect(),
        end: Duration::from_secs(at.last().unwrap() + 1),
        screen,
    };
    let lines = [
        line(&[10, 11, 12], "One two three", 0),
        line(&[13, 14], "Four five", 0),
        line(&[16, 17], "Six seven", 1),
    ];
    let song = (core.details_gen, 0);
    let lyrics = |lines: &[SungLine]| Lyrics {
        lines: lines.into(),
        all: true,
        timed: true,
    };
    core.reading.lyrics.learn(song, lyrics(&lines));
    assert!(core.inspector_tabs().contains(&InspectorTab::Transcript));
    core.toggle_transcript();
    core.toggle_play_pause();
    let id = core.audio_play.as_ref().unwrap().session.id();
    core.video_audio_clock(sample(id, AudioClockState::Playing, 14.2));
    for _ in 0..3 {
        core.tick();
    }
    assert!(core.transcript_asked_for());
    assert!(!core.wants_speech(), "nobody sings on it");
    let texts: Vec<_> = core
        .transcript_page()
        .paragraphs
        .iter()
        .map(|p| p.text())
        .collect();
    assert_eq!(texts, ["One two three\nFour five", "Six seven"]);
    // The line that's sung is lit, without the line break in front of it.
    let (paragraph, from, to) = core.transcript_here().unwrap();
    assert_eq!((paragraph, &texts[0][from..to]), (0, "Four five"));
    assert_eq!(
        core.transcript_status(),
        "Read from the picture, so a few words may be wrong"
    );
    assert_eq!(core.transcript_progress(), None, "it's all there");
    // A disc on which nothing changes colour doesn't say which line it is.
    let mut untimed = lyrics(&lines);
    untimed.timed = false;
    core.reading.lyrics.learn(song, untimed);
    core.tick();
    assert_eq!(core.transcript_here(), None);
    // Copied as somebody would write it down.
    effects(&mut core);
    core.copy_transcript();
    let copied = super::super::test_support::clipboard_text_effects(&core);
    let all = "One two three\nFour five\n\nSix seven\n";
    assert_eq!(
        copied,
        [(all.to_string(), Some("Copied lyrics".to_string()))]
    );
    // A build without a speech engine has the tab as well.
    core.set_transcriber(None);
    assert!(core.inspector_tabs().contains(&InspectorTab::Transcript));
    core.set_transcriber(Some(host.clone()));
    // A disc without words, or with lettering that nobody can read.
    core.reading.lyrics.learn(song, lyrics(&[]));
    for _ in 0..3 {
        core.tick();
    }
    assert!(core.transcript_page().is_empty());
    assert_eq!(
        core.transcript_status(),
        "The words of this song can't be read"
    );
    assert_eq!(host.inputs().len(), 0, "no engine has listened to it");
}
