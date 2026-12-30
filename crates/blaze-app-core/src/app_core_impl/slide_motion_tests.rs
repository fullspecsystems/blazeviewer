//! A slideshow through a library: photos, and between them `b`, a Live Photo, and `c`, a video of 75
//! seconds. Only a Mac has one.
#![cfg(target_os = "macos")]

use super::*;
use crate::app_core_impl::library_view::tests::{opened, Rig};
use crate::app_core_impl::test_support::FakeArchive;
use crate::library_fetch::{Downloads, UNATTENDED};

/// The slideshow, with a photo for four seconds.
fn show(from: &str) -> Rig {
    let mut r = opened();
    r.core.native_toast = true;
    r.core.settings.slideshow_motion = true;
    r.core.slideshow.interval = Duration::from_secs(4);
    r.jump(from);
    r.pass(50);
    r.core.dispatch_action(Action::SlideshowToggle);
    r.pass(3000); // until the word about that is gone
    r
}

fn here(r: &Rig) -> String {
    r.at().1.unwrap()
}

/// What Photos was asked for last: the session, whether it's a Live Photo, and whether it may come from
/// iCloud.
fn asked(r: &Rig) -> Option<(u64, bool, bool)> {
    r.core.effects.iter().rev().find_map(|e| match e {
        contract::CoreEffect::PlayLibraryVideo {
            session_id,
            motion,
            may_download,
            ..
        } => Some((session_id.0, *motion, *may_download)),
        _ => None,
    })
}

fn stopped(r: &Rig, session: u64) -> bool {
    let stop = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::StopVideo { session_id } if session_id.0 == session);
    r.core.effects.iter().any(stop)
}

/// Nobody hears of a video that wouldn't play. That a picture is still on its way is something else.
fn quiet(r: &Rig) {
    let said = r.said().unwrap_or("Waiting for iCloud…");
    assert_eq!(said, "Waiting for iCloud…");
}

/// The Mac's player runs from `from` to `to`, in milliseconds.
fn plays(r: &mut Rig, session: u64, from: u64, to: u64) {
    r.core.native_video_state_changed(session, 2);
    let begun = r.core.now;
    loop {
        let ms = from + (r.core.now - begun).as_millis() as u64;
        if ms >= to {
            return;
        }
        r.core
            .native_video_progress(session, ms as f64 / 1000.0, 75.0);
        r.pass(50);
    }
}

#[test]
fn without_the_setting_everything_goes_by_as_a_picture() {
    let mut r = show("a");
    r.core.settings.slideshow_motion = false;
    r.pass(10_000);
    assert_eq!((here(&r), asked(&r)), ("d".into(), None));
}

#[test]
fn a_live_photo_plays_and_then_a_video_to_its_end() {
    let mut r = show("a");
    r.pass(1100);
    assert_eq!(here(&r), "b");
    let (live, motion, _) = asked(&r).unwrap();
    assert!(motion);
    plays(&mut r, live, 0, 3000);
    r.core.native_video_ended(live);
    r.pass(3900);
    assert_eq!(here(&r), "b", "a photo again, for the usual time");
    r.pass(200);
    assert_eq!(here(&r), "c");
    let (video, motion, may) = asked(&r).unwrap();
    assert!(video != live && !motion && may);
    plays(&mut r, video, 0, 20_000);
    assert_eq!(here(&r), "c", "however long it takes");
    r.core.native_video_ended(video);
    r.pass(50);
    assert_eq!(here(&r), "d");
    quiet(&r);
}

/// Three of fourteen videos from iCloud never got anywhere, and didn't fail either (2026-12-23).
#[test]
fn a_video_that_never_comes_gives_way_without_a_word() {
    let mut r = show("b");
    let (live, ..) = asked(&r).unwrap();
    r.pass(2900);
    assert_eq!(here(&r), "b");
    r.pass(200);
    assert!(stopped(&r, live));
    assert_eq!(here(&r), "c");
    quiet(&r);
    // This one breaks off halfway.
    let (video, ..) = asked(&r).unwrap();
    plays(&mut r, video, 0, 2000);
    r.core.native_video_state_changed(video, 1);
    r.pass(5800);
    assert_eq!(here(&r), "c");
    r.pass(300);
    assert!(stopped(&r, video));
    assert_eq!(here(&r), "d");
    quiet(&r);
}

#[test]
fn a_video_that_cant_be_played_is_a_picture() {
    let mut r = show("c");
    let (video, ..) = asked(&r).unwrap();
    r.core
        .native_video_failed(video, "not for you".into(), false);
    r.pass(800);
    assert_eq!(here(&r), "c");
    quiet(&r);
    r.pass(400);
    assert_eq!(here(&r), "d", "after the usual time");
}

#[test]
fn space_goes_on_and_p_pauses() {
    let mut r = show("c");
    let (video, ..) = asked(&r).unwrap();
    plays(&mut r, video, 0, 1000);
    r.core.dispatch_action(Action::PlayPause);
    let pauses = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PauseVideo { .. });
    assert!(r.core.effects.iter().any(pauses));
    r.core.native_video_state_changed(video, 3);
    r.pass(60_000);
    assert_eq!(here(&r), "c", "someone wanted it to stay");
    assert!(!r.core.space_toggles_video());
    r.core.nav_press(BlazeKey::Space, Action::Next);
    r.core.held.clear();
    r.pass(100);
    assert_eq!(here(&r), "d");
    // One that someone plays by hand is theirs: Space pauses it.
    let mut r = opened();
    r.jump("c");
    r.pass(50);
    r.core.dispatch_action(Action::PlayPause);
    let (video, ..) = asked(&r).unwrap();
    plays(&mut r, video, 0, 1000);
    assert!(r.core.space_toggles_video());
}

/// It may be running for an empty room.
#[test]
fn an_hour_after_the_last_touch_nothing_new_comes_from_icloud() {
    let mut r = show("a");
    r.core.library.as_mut().unwrap().touched = Some(r.core.now);
    r.pass(1100);
    assert_eq!(asked(&r).map(|a| a.2), Some(true));
    let mut r = show("a");
    r.core.library.as_mut().unwrap().touched = Some(r.core.now - UNATTENDED);
    r.pass(1100);
    assert_eq!(asked(&r).map(|a| a.2), Some(false));
    // Someone who conserves space gets the ones that are on this Mac.
    let mut r = show("a");
    r.core.library.as_mut().unwrap().downloads = Downloads::Conserve;
    r.pass(1100);
    assert_eq!(asked(&r).map(|a| a.2), Some(false));
    // Whoever asks for it by hand gets it all the same.
    let mut r = opened();
    r.core.library.as_mut().unwrap().downloads = Downloads::Conserve;
    r.jump("c");
    r.pass(50);
    r.core.dispatch_action(Action::PlayPause);
    assert_eq!(asked(&r).map(|a| a.2), Some(true));
}

/// The films that were asked for ahead, and `-` for none any more.
fn ahead(r: &mut Rig) -> Vec<String> {
    let film = |e: &contract::CoreEffect| match e {
        contract::CoreEffect::PrepareLibraryVideo(film) => Some(match film {
            Some(f) => format!("{} {} {}", f.id, f.motion, f.may_download),
            None => "-".into(),
        }),
        _ => None,
    };
    let all = r.core.effects.iter().filter_map(film).collect();
    r.core.effects.clear();
    all
}

#[test]
fn the_next_film_is_asked_for_while_this_slide_is_up() {
    let mut r = show("a");
    assert_eq!(ahead(&mut r), ["b true true"]);
    r.pass(1100);
    let (live, ..) = asked(&r).unwrap();
    r.pass(1000);
    let nothing: [&str; 0] = [];
    assert_eq!(ahead(&mut r), nothing, "this one comes first");
    plays(&mut r, live, 0, 1000);
    assert_eq!(ahead(&mut r), ["c false true"], "once");
    // The show is over.
    r.core.dispatch_action(Action::SlideshowToggle);
    r.pass(50);
    assert_eq!(ahead(&mut r), ["-"]);
    // Nobody is there.
    let mut r = show("a");
    r.core.slides.ahead = None;
    r.core.library.as_mut().unwrap().touched = Some(r.core.now - UNATTENDED);
    r.core.effects.clear();
    r.pass(50);
    assert_eq!(ahead(&mut r), ["b true false"]);
}

/// What the slideshow's button was told, in percent and tenths of a second. `-1`: no progress any more.
fn told(r: &mut Rig) -> Vec<(i32, Option<i32>)> {
    let tell = |e: &contract::CoreEffect| match e {
        contract::CoreEffect::SlideProgress(p) => Some(p.map_or((-1, None), |p| {
            let left = p.left.map(|l| (l * 10.0).round() as i32);
            ((p.part * 100.0).round() as i32, left)
        })),
        _ => None,
    };
    let all = r.core.effects.iter().filter_map(tell).collect();
    r.core.effects.clear();
    all
}

#[test]
fn the_button_hears_once_for_each_slide() {
    let mut r = show("a");
    assert_eq!(told(&mut r), [(0, Some(40))]);
    r.pass(1100);
    assert_eq!(told(&mut r), [(0, None)], "the film is on its way");
    r.pass(500);
    let (live, ..) = {
        r.core.slideshow.interval = Duration::from_secs(4);
        (
            r.core
                .video
                .as_ref()
                .unwrap()
                .as_native()
                .unwrap()
                .session_id
                .0,
            (),
        )
    };
    r.core.native_video_opened(live, 3000, false);
    plays(&mut r, live, 0, 3000);
    assert_eq!(told(&mut r), [(0, Some(70))], "film and photo are one");
    r.core.native_video_ended(live);
    r.pass(4100);
    assert_eq!(here(&r), "c");
    assert_eq!(told(&mut r), [(0, None)], "the photo's part needed no word");
    r.core.dispatch_action(Action::SlideshowToggle);
    r.pass(50);
    assert_eq!(told(&mut r), [(-1, None)]);
    // Too fast to follow.
    let mut r = opened();
    r.core.slideshow.interval = Duration::from_millis(1900);
    r.core.dispatch_action(Action::SlideshowToggle);
    r.pass(3000);
    assert_eq!(told(&mut r), []);
}

/// Photos makes a film of an hour from a Live Photo that repeats.
#[test]
fn a_live_photo_that_repeats_is_seen_once_through() {
    let mut r = show("b");
    let (live, ..) = asked(&r).unwrap();
    r.core.native_video_opened(live, 3_600_000, false);
    plays(&mut r, live, 0, 4900);
    assert_eq!(here(&r), "b");
    plays(&mut r, live, 4900, 5200);
    assert_eq!(here(&r), "c");
}

/// The app sleeps until the time it was told. A video whose picture was here already came up, and only
/// began to play when the next slide was due (seen on the test Mac, 2026-12-24).
#[test]
fn a_slide_that_has_just_come_up_is_looked_at_right_away() {
    use crate::app_core_impl::test_support::{make_resident, photos_named, test_core};
    let mut core = test_core();
    core.source = photos_named(&["a.jpg", "b.mov", "c.jpg", "d.jpg"]);
    core.playlist = Playlist::new(4, 0).with_cursor(0);
    core.targets = vec![0];
    core.target_item = Some(0);
    core.ring = ResidentRing::new(8);
    let fit = core.display_rep();
    for item in 0..4 {
        make_resident(&mut core, item, fit, &[0, 1, 2, 3]); // or fetching them keeps it awake
    }
    assert!(core.try_present_target());
    core.settings.slideshow_motion = true;
    core.slideshow.on = true;
    core.slideshow.interval = Duration::from_secs(4);
    core.now += Duration::from_secs(4);
    core.tick();
    assert_eq!(core.displayed_item, Some(1));
    assert_eq!(core.last_present, Some(core.now));
    assert_eq!(core.play_hint_kind(), 0, "nobody has to press P");
    let wake = core.effects.iter().rev().find_map(|e| match e {
        contract::CoreEffect::SetWake(at) => Some(*at),
        _ => None,
    });
    let wake = wake.flatten().expect("it hasn't been looked at");
    let wait = wake - core.now;
    assert!(wait < Duration::from_millis(100), "{wait:?}");
    core.now = wake;
    core.tick();
    assert!(core.slides.here.is_some(), "and now it plays");
    assert_eq!(core.slide_wake(), None);
}

/// Videos in a folder. None of them has a picture, which counts as shown at once.
fn folder(names: &[&str]) -> AppCore {
    use crate::app_core_impl::test_support::{photos_named, test_core};
    let mut core = test_core();
    core.native_toast = true;
    core.source = photos_named(names);
    core.scan_root = Some(std::env::temp_dir()); // one that's there, or the slideshow ends
    core.playlist = Playlist::new(names.len(), 0).with_cursor(0);
    core.targets = vec![0];
    core.target_item = Some(0);
    core.mark_resolved(0);
    core.failed.extend(0..names.len());
    core.settings.slideshow_motion = true;
    core.slideshow.on = true;
    core.slideshow.interval = Duration::from_secs(4);
    core.last_present = Some(core.now);
    core
}

fn run(core: &mut AppCore, ms: u64) {
    for _ in 0..ms.div_ceil(16) {
        core.now += Duration::from_millis(16);
        core.tick();
    }
}

/// How often something began to play since the last look, and the last one's session.
fn began(core: &mut AppCore) -> (usize, u64) {
    let plays = |e: &contract::CoreEffect| match e {
        contract::CoreEffect::PlayVideo { session_id, .. } => Some(session_id.0),
        _ => None,
    };
    let all: Vec<u64> = core.effects.iter().filter_map(plays).collect();
    core.effects.clear();
    (all.len(), all.last().copied().unwrap_or_default())
}

#[test]
fn deleting_the_film_that_plays_goes_to_the_next_one() {
    let mut core = folder(&["a.mov", "b.mov", "c.mov"]);
    run(&mut core, 50);
    assert_eq!(began(&mut core).0, 1);
    core.stop_video();
    core.pending_delete = Some((core.now + Duration::from_millis(100), 0));
    run(&mut core, 300);
    assert!(core.pending_delete.is_none());
    let here = core.playlist.current().unwrap();
    assert_eq!((core.source.len(), core.source.name(here)), (2, "b.mov"));
}

#[test]
fn a_film_that_comes_round_again_is_played_again() {
    let mut core = folder(&["a.mov", "b.mov"]);
    run(&mut core, 50);
    began(&mut core);
    // Someone goes all the way round while the show waits, as it does while a key is held.
    core.dialog_open = true;
    core.stop_video();
    for item in [1, 0] {
        core.playlist = Playlist::new(2, 0).with_cursor(item);
        (core.target_item, core.targets) = (Some(item), vec![item]);
        core.mark_resolved(item);
        run(&mut core, 16);
    }
    core.dialog_open = false;
    assert_eq!(began(&mut core).0, 0);
    run(&mut core, 50);
    assert_eq!((began(&mut core).0, core.displayed_item), (1, Some(0)));
}

#[test]
fn a_broken_film_by_itself_is_tried_once_for_each_slide() {
    let mut core = folder(&["a.mov"]);
    let mut tries = 0;
    for _ in 0..(12_000 / 16) {
        run(&mut core, 16);
        let (new, session) = began(&mut core);
        tries += new;
        if new > 0 {
            core.native_video_failed(session, "broken".into(), false);
        }
    }
    assert!((3..=4).contains(&tries), "{tries} in 12 seconds");
    assert!(core.toast_native.is_none());
}

/// The decoder has shown a few frames, and hangs.
#[test]
fn a_live_photo_that_hangs_halfway_gives_way() {
    let mut core = folder(&["a.jpg", "b.jpg"]);
    let film = Some(PathBuf::from("p/a.mov"));
    core.live_motion_cache.insert(0, film);
    let key = (core.content_gen, 0);
    core.slides.here = Some(Slide::new(key, Kind::LivePhoto, core.now, core.now));
    core.slides.looked = Some(key);
    core.playback = Some(crate::animation::tests::hanging());
    let run = |core: &mut AppCore, ms| {
        run(core, ms);
        core.anim_frame_shown_at = Some(core.now); // its last picture is shown again and again
    };
    (0..86).for_each(|_| run(&mut core, 64));
    assert_eq!(core.displayed_item, Some(0));
    let next = (0..60).any(|_| {
        run(&mut core, 16);
        core.displayed_item == Some(1)
    });
    assert!(next, "within a second");
}

/// A GIF on the first slide of two.
fn gif(playback: crate::animation::Playback) -> AppCore {
    let mut core = folder(&["a.gif", "b.jpg"]);
    let key = (core.content_gen, 0);
    core.slides.here = Some(Slide::new(key, Kind::Repeats, core.now, core.now));
    core.slides.looked = Some(key);
    core.playback = Some(playback);
    core.anim_frame_shown_at = Some(core.now);
    core
}

/// One that takes its time isn't one that hangs.
#[test]
fn a_gif_with_a_very_slow_picture_is_shown_in_full() {
    let mut core = gif(crate::animation::tests::frames(&[8000, 100, 1000], 0));
    run(&mut core, 7900);
    assert_eq!(core.displayed_item, Some(0));
    assert!(core.playback.is_some(), "it still moves");
    run(&mut core, 800); // the next one can't be read, so it's up for a second
    assert_eq!(core.playlist.current(), Some(1));
}

/// It has played once and stands still until its time is up. Nothing has to be looked at until then.
#[test]
fn a_gif_thats_over_lets_the_computer_rest() {
    let mut core = gif(crate::animation::tests::frames(&[100, 100], 1));
    core.slideshow.interval = Duration::from_secs(60);
    run(&mut core, 1000);
    assert_eq!(core.slide_sees(0), Sees::Ended);
    let mut looks = 0;
    let end = core.now + Duration::from_secs(50);
    while core.now < end {
        let SlideMotion::Yes(Some(wake)) = core.tick_slide_motion(false) else {
            panic!("this slide is ours");
        };
        core.now = wake;
        looks += 1;
    }
    assert!(looks < 40, "{looks} looks in 50 seconds");
    assert_eq!(core.displayed_item, Some(0));
}

/// Someone has pressed P and gone away: the display may sleep.
#[test]
fn a_paused_gif_doesnt_keep_the_display_awake() {
    let mut core = gif(crate::animation::tests::frames(&[500, 500], 0));
    run(&mut core, 100);
    assert!(core.wants_display_awake());
    core.toggle_play_pause();
    run(&mut core, 100);
    assert_eq!(core.slide_sees(0), Sees::Paused);
    assert!(!core.wants_display_awake());
    core.toggle_play_pause();
    run(&mut core, 100);
    assert!(core.wants_display_awake());
}

/// A film in an archive on a slow drive: while one is still being read, the next ones go by as pictures.
#[test]
fn films_out_of_an_archive_are_read_one_at_a_time() {
    let mut core = folder(&["a.mov", "b.mov"]);
    core.source = Arc::new(FakeArchive {
        names: vec!["a.mov".into(), "b.mov".into()],
        container: "films.zip".into(),
    });
    let reading = crate::slide_motion::Reading::of(&core.slides);
    run(&mut core, 100);
    assert!(core.video.is_none());
    drop(reading);
    (core.slides.here, core.slides.looked) = (None, None); // the next slide
    run(&mut core, 100);
    assert!(core.video.is_some());
}

/// Someone presses M while a film is still coming out of its archive.
#[test]
fn mute_counts_for_a_film_thats_still_being_read() {
    let mut core = folder(&["a.mov"]);
    core.settings.mute_live_audio = false;
    core.source = Arc::new(FakeArchive {
        names: vec!["a.mov".into()],
        container: "films.zip".into(),
    });
    core.start_video_session(0);
    assert!(!core.effective_mute());
    core.dispatch_action(Action::MuteLiveAudio);
    let end = Instant::now() + Duration::from_secs(5);
    let muted = loop {
        core.drain_archive_video_read();
        let plays = |e: &contract::CoreEffect| match e {
            contract::CoreEffect::PlayVideoBytes { muted, .. } => Some(*muted),
            _ => None,
        };
        if let Some(muted) = core.effects.iter().find_map(plays) {
            break muted;
        }
        assert!(Instant::now() < end, "it never came");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(muted);
    // The player gets the core's own bytes, and nobody else needs a copy either.
    let bytes = core.take_pending_video_bytes();
    let Some(crate::video::VideoInput::Bytes { data, .. }) = core.film_in_memory(0) else {
        panic!("nothing in memory")
    };
    assert!(Arc::ptr_eq(&data, &bytes) && !bytes.is_empty());
}

/// A film out of an archive is read elsewhere, and nobody wakes the app when that's done.
#[test]
fn the_app_stays_awake_for_a_film_out_of_an_archive() {
    let mut core = folder(&["a.mov", "b.mov"]);
    run(&mut core, 1000);
    let native = |core: &mut AppCore, reading| {
        let video = core.video.as_mut().and_then(|v| v.as_native_mut());
        video.unwrap().reading = reading;
        core.details_probe = None;
        core.work_pending()
    };
    assert!(native(&mut core, true));
    assert!(!native(&mut core, false));
}

#[test]
fn leaving_the_library_forgets_the_film_that_was_asked_for() {
    let mut r = show("a");
    assert_eq!(ahead(&mut r), ["b true true"]);
    r.core.source = crate::app_core_impl::test_support::photos_named(&["a.jpg", "b.jpg"]);
    r.core.content_gen += 1;
    r.pass(50);
    assert_eq!(ahead(&mut r), ["-"]);
}
