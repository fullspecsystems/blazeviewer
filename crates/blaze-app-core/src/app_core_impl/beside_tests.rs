//! What Blaze looks at besides the file somebody opened (task #316), and who waits for that (task #317).
use super::test_support::test_core;
use super::*;
use crate::live_movies::PATIENCE;
use crate::readers::Place;
use crate::song_file::SongFile;
use blaze_source::FsSource;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;

/// One file that may be read, wherever it is, and nothing else.
struct Alone {
    file: FsSource,
    /// How often all of it was asked for.
    whole: AtomicUsize,
}

impl ItemSource for Alone {
    fn len(&self) -> usize {
        self.file.len()
    }
    fn name(&self, i: usize) -> &str {
        self.file.name(i)
    }
    fn path(&self, i: usize) -> Option<&Path> {
        self.file.path(i)
    }
    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.whole.fetch_add(1, Ordering::Relaxed);
        self.file.bytes(i)
    }
}

fn alone(file: &Path) -> Arc<Alone> {
    let (file, whole) = (FsSource::new(vec![file.into()]), Default::default());
    Arc::new(Alone { file, whole })
}

fn picture(side: u32) -> Vec<u8> {
    let mut out = io::Cursor::new(Vec::new());
    let img = image::GrayImage::from_pixel(side, side, image::Luma([90]));
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// An MP3's tags, with or without a cover, and a bit of nothing.
fn song(cover: Option<&[u8]>) -> Vec<u8> {
    let frame = |id: &str, body: &[u8]| {
        let len = (body.len() as u32).to_be_bytes();
        [id.as_bytes(), &len, &[0, 0], body].concat()
    };
    let mut body = frame("TIT2", b"\0City Lights");
    if let Some(cover) = cover {
        body.extend(frame("APIC", &[b"\0image/png\0\x03\0", cover].concat()));
    }
    let size = [(body.len() >> 7) as u8 & 127, body.len() as u8 & 127];
    [
        &b"ID3\x03\0\0\0\0"[..],
        &size,
        &body,
        &[0xFF, 0xFB, 0x90, 0],
        &[0; 400],
    ]
    .concat()
}

/// A disc of an album with everything Blaze knows how to find beside a file.
fn album(dir: &Path) -> PathBuf {
    let disc = dir.join("Disc 1");
    std::fs::create_dir(&disc).unwrap();
    let list = b"FILE \"plain.mp3\" MP3\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:10:00\n";
    for (name, bytes) in [
        ("plain.mp3", song(None)),
        ("covered.mp3", song(Some(&picture(24)))),
        ("plain.cue", list.to_vec()),
        ("film.mp4", b"a film".to_vec()),
        (
            "film.en.srt",
            b"1\n00:00:01,000 --> 00:00:02,000\nHi\n".to_vec(),
        ),
        ("photo.png", picture(16)),
        ("photo.mov", b"a movie".to_vec()),
        ("box.scad", b"include <lid.scad>\ncube(1);".to_vec()),
        ("lid.scad", b"cube(2);".to_vec()),
    ] {
        std::fs::write(disc.join(name), bytes).unwrap();
    }
    std::fs::write(dir.join("cover.png"), picture(48)).unwrap();
    disc
}

/// How large the picture of a song is, or 0 when the window shows its card.
fn cover(source: &dyn ItemSource) -> u32 {
    let cancel = AtomicBool::new(false);
    let shown =
        crate::track_picture::on_screen(SongFile::new(source, 0), "MP3", None, &cancel).unwrap();
    shown.song.map_or(shown.orig_width, |card| {
        assert_eq!(card.title, "City Lights");
        0
    })
}

#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
fn moves(source: Arc<dyn ItemSource>) -> bool {
    let mut core = test_core();
    core.source = source;
    core.has_motion(0)
}

/// Opening a file or a folder finds what belongs to each file, as ever.
#[test]
fn what_is_beside_a_file_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let disc = album(dir.path());
    let open = |name: &str| Arc::new(FsSource::new(vec![disc.join(name)]));
    let plain = open("plain.mp3");
    assert_eq!(cover(plain.as_ref()), 48, "the album's, one folder up");
    assert_eq!(cover(open("covered.mp3").as_ref()), 24);
    let song = SongFile::new(plain.as_ref(), 0);
    assert_eq!(crate::cue_sheet::beside(song).len(), 2);
    let film = open("film.mp4");
    assert_eq!(crate::sidecar::discover(film.as_ref(), 0).len(), 1);
    let design = open("box.scad");
    let name = crate::engine::item_decode_name(design.as_ref(), 0);
    assert_eq!(Path::new(name.as_ref()), disc.join("box.scad"));
    #[cfg(any(target_os = "macos", windows, feature = "livephoto"))]
    assert!(moves(open("photo.png")));
}

/// A source that only lets its item be read gets the item, with its own cover and tags, and nothing around it. And it
/// needn't be read whole for that, which is what happened to a song without a path.
#[test]
fn an_item_can_be_read_alone() {
    let dir = tempfile::tempdir().unwrap();
    let disc = album(dir.path());
    let open = |name: &str| alone(&disc.join(name));
    let plain = open("plain.mp3");
    assert_eq!(cover(plain.as_ref()), 0, "its card");
    assert_eq!(cover(open("covered.mp3").as_ref()), 24, "its own");
    let song = SongFile::new(plain.as_ref(), 0);
    assert!(crate::cue_sheet::beside(song).is_empty());
    song.input().unwrap();
    assert_eq!(plain.whole.load(Ordering::Relaxed), 0);
    assert!(crate::sidecar::discover(open("film.mp4").as_ref(), 0).is_empty());
    let design = open("box.scad");
    assert_eq!(
        crate::engine::item_decode_name(design.as_ref(), 0),
        "box.scad"
    );
    #[cfg(any(target_os = "macos", windows, feature = "livephoto"))]
    assert!(!moves(open("photo.png")));
    // Narrowing a deck down doesn't widen what may be looked at, nor the other way round. Its first item is the
    // deck's second.
    let two = || vec![disc.join("nowhere/x.mp3"), disc.join("plain.mp3")];
    let scoped = |deck: Arc<dyn ItemSource>| {
        let names = Named(deck, ["other/x.mp3", "here/plain.mp3"]);
        blaze_source::ScopedSource::new(Arc::new(names), "here")
    };
    let file = FsSource::new(two());
    let whole = Default::default();
    assert_eq!(cover(&scoped(Arc::new(Alone { file, whole }))), 0);
    assert_eq!(cover(&scoped(Arc::new(FsSource::new(two())))), 48);
}

/// A deck whose items have folders in their names, as an archive's do.
struct Named(Arc<dyn ItemSource>, [&'static str; 2]);

impl ItemSource for Named {
    fn len(&self) -> usize {
        self.1.len()
    }
    fn name(&self, i: usize) -> &str {
        self.1[i]
    }
    fn path(&self, i: usize) -> Option<&Path> {
        self.0.path(i)
    }
    fn beside(&self, i: usize) -> Option<&Path> {
        self.0.beside(i)
    }
    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.0.bytes(i)
    }
}

/// A source can offer a few files of its choice without letting anyone into the folder.
#[test]
fn a_subtitle_thats_offered_needs_no_folder() {
    struct Offers;
    impl ItemSource for Offers {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            "sub/film.mp4"
        }
        fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn sibling_names(&self, _: usize) -> Vec<String> {
            vec!["sub/film.fr.srt".into()]
        }
        fn sibling_bytes(&self, _: usize, name: &str) -> io::Result<Vec<u8>> {
            assert_eq!(name, "sub/film.fr.srt", "as it was offered");
            Ok(b"Salut".to_vec())
        }
    }
    let found = crate::sidecar::discover(&Offers, 0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].language.as_deref(), Some("fr"));
    let read = crate::subtitle_engine::read_sidecar(&Offers, 0, &found[0].origin);
    assert_eq!(read.as_deref(), Some(&b"Salut"[..]));
}

/// What a source lets others see decides, and not where the item happens to be.
#[test]
fn a_design_is_built_where_its_source_says() {
    struct Lends(PathBuf, PathBuf);
    impl ItemSource for Lends {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            "box.scad"
        }
        fn path(&self, _: usize) -> Option<&Path> {
            Some(&self.0)
        }
        fn beside(&self, _: usize) -> Option<&Path> {
            Some(&self.1)
        }
        fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }
    let (private, lent) = (Path::new("private"), Path::new("lent"));
    let source = Lends(private.join("box.scad"), lent.into());
    let name = crate::engine::item_decode_name(&source, 0);
    assert_eq!(Path::new(name.as_ref()), lent.join("box.scad"));
}

/// The same, going by what the system was asked: `scripts/fs-trace/run.sh` runs this one. An attempt that fails counts,
/// too, so nothing may even be tried.
#[test]
#[ignore = "run by scripts/fs-trace/run.sh"]
fn trace_of_an_item_alone() {
    let log = std::env::var_os("FS_TRACE_LOG").expect("FS_TRACE_LOG");
    let dir = PathBuf::from(std::env::var_os("FS_TRACE").expect("FS_TRACE"));
    let disc = album(&dir);
    let asked = |source: Arc<dyn ItemSource>| {
        std::fs::write(&log, "").unwrap();
        let name = source.name(0).to_owned();
        if name.ends_with(".mp3") {
            cover(source.as_ref());
            crate::cue_sheet::beside(SongFile::new(source.as_ref(), 0));
        }
        crate::sidecar::discover(source.as_ref(), 0);
        let mut core = test_core();
        core.source = Arc::clone(&source);
        core.has_motion(0);
        crate::media_details::probe_job(source.as_ref(), 0, 1);
        let _ = crate::engine::decode_item(source.as_ref(), 0, None, false);
        let lines = std::fs::read_to_string(&log).unwrap();
        let mut asked: Vec<_> = lines
            .lines()
            .map(|l| {
                let parts: Vec<_> = l.split('\t').collect();
                (parts[2].to_owned(), PathBuf::from(parts[4]))
            })
            .collect();
        asked.sort();
        asked.dedup();
        asked
    };
    for name in [
        "plain.mp3",
        "covered.mp3",
        "film.mp4",
        "photo.png",
        "box.scad",
    ] {
        let file = disc.join(name);
        let everything = asked(Arc::new(FsSource::new(vec![file.clone()])));
        let others = |asked: &[(String, PathBuf)]| {
            let other = |(what, at): &&(String, PathBuf)| *at != file || what == "list";
            asked.iter().filter(other).cloned().collect::<Vec<_>>()
        };
        println!("{name}, opened as usual: {:#?}", others(&everything));
        assert!(!others(&everything).is_empty(), "the trace sees nothing");
        let only = asked(alone(&file));
        assert_eq!(others(&only), [], "{name}, on its own");
    }
}

/// A path on another drive, which nobody asks about here.
fn elsewhere() -> PathBuf {
    let drive = if cfg!(windows) {
        r"Q:\"
    } else {
        "/Volumes/Blaze Test Share"
    };
    let still = Path::new(drive).join("IMG_1.HEIC");
    assert_ne!(Place::of(&still), Place::Here);
    still
}

fn on_a_share() -> AppCore {
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(vec![elsewhere()]));
    core.playlist = blaze_core::Playlist::new(1, 1);
    core.displayed_item = Some(0);
    core.target_item = Some(0);
    core.presented_epoch = Some(core.epoch);
    core
}

fn share() -> Place {
    Place::of(&elsewhere())
}

/// The window's own thread asked a share up to four times about each photo, and waited.
#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
#[test]
fn nobody_waits_for_a_shares_word_on_a_movie() {
    let mut core = on_a_share();
    let (go, gate) = channel::<()>();
    let (now, readers) = (core.now, core.details_desk.readers().clone());
    let look = move || {
        let _ = gate.recv();
        None
    };
    core.live_motion_cache
        .look(0, now, (&readers, share()), look);
    let began = Instant::now();
    assert!(!core.has_motion(0) && !core.current_has_motion());
    core.poll_live_movies();
    assert!(core.live_motion_cache.get(&0).is_none(), "nobody knows yet");
    assert!(began.elapsed() < Duration::from_secs(1));
    // The app looks again at once for a moment, and hardly ever after that.
    let frame = core.frame_interval;
    assert_eq!(core.live_motion_cache.wake(now, frame), Some(now + frame));
    let later = now + PATIENCE;
    assert_eq!(
        core.live_motion_cache.wake(later, frame),
        Some(later + PATIENCE)
    );
    drop(go);
    until_known(&mut core);
    assert!(!core.has_motion(0));
    assert_eq!(core.live_motion_cache.wake(later, frame), None);
    // Whoever goes on takes the question back.
    core.live_motion_cache.clear();
    core.has_motion(0);
    until_known(&mut core);
    assert_eq!(core.live_motion_cache.get(&0), Some(&None));
}

fn until_known(core: &mut AppCore) {
    let end = Instant::now() + Duration::from_secs(5);
    while core.live_motion_cache.get(&0).is_none() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
        core.poll_live_movies();
    }
}

/// A Live Photo on a share that answers when it's told to.
fn a_live_photo_on_a_share() -> (AppCore, std::sync::mpsc::Sender<()>) {
    let mut core = on_a_share();
    core.live_route = crate::animation::LiveRoute::Animation;
    let (go, gate) = channel::<()>();
    let (now, readers) = (core.now, core.details_desk.readers().clone());
    let look = move || {
        let _ = gate.recv();
        Some(elsewhere().with_extension("MOV"))
    };
    core.live_motion_cache
        .look(0, now, (&readers, share()), look);
    (core, go)
}

/// P right after a Live Photo came up, before anybody knows that it is one. The key counts for a second from when it was
/// pressed, however long the share has been at it.
#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
#[test]
fn a_press_of_p_isnt_lost_meanwhile() {
    let plays = |before: Duration, after: Duration, presses: u32| {
        let (mut core, go) = a_live_photo_on_a_share();
        core.now += before;
        for _ in 0..presses {
            core.toggle_play_pause();
        }
        assert!(core.anim_stream.is_none() && core.anim_decode.is_none());
        let frame = core.frame_interval;
        core.now += after;
        let wake = core.live_motion_cache.wake(core.now, frame).unwrap() - core.now;
        let soon = after < PATIENCE && presses == 1 || before + after < PATIENCE;
        assert_eq!(wake, if soon { frame } else { PATIENCE });
        drop(go);
        until_known(&mut core);
        assert!(core.has_motion(0));
        core.anim_stream.is_some()
    };
    let ms = Duration::from_millis;
    assert!(plays(ms(0), ms(0), 1));
    assert!(plays(ms(0), ms(900), 1));
    assert!(plays(ms(900), ms(900), 1), "it's the key that counts");
    assert!(plays(ms(5_000), ms(100), 1));
    assert!(!plays(ms(0), ms(1_100), 1), "nobody expects it any more");
    assert!(!plays(ms(0), ms(0), 2), "P again takes it back");
}

/// Somebody presses P, goes to another photo and comes back, and nothing starts by itself then.
#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
#[test]
fn a_press_of_p_is_for_this_visit() {
    let (mut core, go) = a_live_photo_on_a_share();
    core.toggle_play_pause();
    core.stop_playback(); // as every step to another photo does
    drop(go);
    until_known(&mut core);
    assert!(core.has_motion(0) && core.anim_stream.is_none());
}

/// The first press of the key for a single frame was lost, and holding it didn't help.
#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
#[test]
fn a_step_waits_for_it_too() {
    let (mut core, go) = a_live_photo_on_a_share();
    core.frame_step(1);
    drop(go);
    until_known(&mut core);
    let want = core.anim_stream.as_ref().map(|s| s.want);
    assert_eq!(want, Some(crate::animation::AnimWant::Step(1)));
}

/// What was wanted on one photo isn't for the next one.
#[test]
fn a_wish_doesnt_go_to_another_photo() {
    let (mut core, _go) = a_live_photo_on_a_share();
    let (now, readers) = (core.now, core.details_desk.readers().clone());
    let step = crate::animation::AnimWant::Step(1);
    assert!(core.live_motion_cache.when_known(0, step, now));
    core.live_motion_cache
        .look(1, now, (&readers, Place::Here), || None);
    let end = Instant::now() + Duration::from_secs(5);
    let answer = loop {
        if let Some(answer) = core.live_motion_cache.collect(now) {
            break answer;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(answer, (1, None));
}

/// Another program has put another photo there, and somebody only sees that when they come back.
#[test]
fn another_photo_may_have_another_movie() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("photo.png");
    let facts = |side: u32| {
        std::fs::write(&file, picture(side)).unwrap();
        let source = FsSource::new(vec![file.clone()]);
        let decoded = crate::engine::decode_item(&source, 0, None, false).unwrap();
        assert!(decoded.facts.is_some());
        decoded.facts
    };
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(vec![file.clone()]));
    core.take_facts(0, facts(8));
    core.live_motion_cache.insert(0, None);
    core.take_facts(0, facts(9));
    assert_eq!(core.live_motion_cache.get(&0), None);
}

/// Without a mouse that moves, only what the tick asks for wakes the app.
#[cfg(any(
    target_os = "macos",
    windows,
    all(unix, not(target_os = "macos"), feature = "livephoto")
))]
#[test]
fn the_hint_comes_with_the_answer() {
    let mut core = on_a_share();
    let (go, gate) = channel::<()>();
    let (now, readers) = (core.now, core.details_desk.readers().clone());
    let look = move || {
        let _ = gate.recv();
        Some(elsewhere().with_extension("MOV"))
    };
    core.live_motion_cache
        .look(0, now, (&readers, share()), look);
    let wake = |core: &mut AppCore| {
        core.effects.clear();
        core.now = Instant::now();
        core.tick();
        let mut said = core.effects.iter();
        said.find_map(|e| match e {
            contract::CoreEffect::SetWake(at) => Some(*at),
            _ => None,
        })
    };
    let hints = core.play_hint_seq;
    assert!(wake(&mut core).flatten().is_some());
    assert_eq!(core.play_hint_seq, hints);
    drop(go);
    let end = Instant::now() + Duration::from_secs(5);
    let mut next = wake(&mut core).flatten();
    while core.play_hint_seq == hints && Instant::now() < end {
        let next_at = next.expect("nobody would wake the app");
        std::thread::sleep(next_at.saturating_duration_since(Instant::now()));
        next = wake(&mut core).flatten();
    }
    assert_eq!(core.play_hint_seq, hints + 1);
}

/// A slide can be a Live Photo as well. A share that says nothing doesn't hold up the slideshow, and a late answer
/// doesn't start the slide over.
#[test]
fn a_slide_waits_for_it_but_not_for_long() {
    use super::slide_motion::SlideMotion;
    let (mut core, go) = a_live_photo_on_a_share();
    (core.slideshow.on, core.settings.slideshow_motion) = (true, true);
    let now = core.now;
    let held = core.tick_slide_motion(false);
    assert!(matches!(held, SlideMotion::Yes(Some(at)) if at > now));
    core.now += PATIENCE;
    assert!(matches!(core.tick_slide_motion(false), SlideMotion::No));
    drop(go);
    until_known(&mut core);
    assert!(matches!(core.tick_slide_motion(false), SlideMotion::No));
    assert!(core.anim_stream.is_none());
    #[cfg(any(target_os = "macos", windows, feature = "livephoto"))]
    {
        // A slideshow that begins later knows it.
        core.slideshow.on = false;
        assert!(matches!(core.tick_slide_motion(false), SlideMotion::No));
        core.slideshow.on = true;
        assert!(matches!(core.tick_slide_motion(false), SlideMotion::Yes(_)));
    }
}
