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
