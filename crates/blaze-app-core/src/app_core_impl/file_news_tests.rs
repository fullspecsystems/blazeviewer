use super::*;
use crate::app_core_impl::test_support::{test_core, FakeArchive};
use blaze_source::FsSource;

struct Rig {
    core: AppCore,
    files: Vec<PathBuf>,
    _dir: tempfile::TempDir,
}

/// Three photos from an hour ago, the first of them on screen, and all their pictures in memory.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<PathBuf> = ["a.jpg", "b.jpg", "c.jpg"]
        .iter()
        .map(|n| dir.path().join(n))
        .collect();
    for f in &files {
        write(f, "first", 3600);
    }
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(files.clone()));
    core.playlist = Playlist::new(files.len(), 0);
    core.displayed_item = Some(0);
    let gen = core.content_gen;
    (0..files.len()).for_each(|i| core.still_there.news.came(i, gen));
    Rig {
        core,
        files,
        _dir: dir,
    }
}

/// `text` in the file, from so many seconds ago.
fn write(file: &Path, text: &str, ago: u64) {
    std::fs::write(file, text).unwrap();
    let file = std::fs::File::options().write(true).open(file).unwrap();
    let then = SystemTime::now() - Duration::from_secs(ago);
    file.set_modified(then).unwrap();
}

impl Rig {
    /// Until there's nothing more to look for. How often a picture was read again.
    fn looks(&mut self) -> u32 {
        let before = self.core.content_gen;
        let end = Instant::now() + Duration::from_secs(20);
        while let Some(wake) = self.core.tick_file_news(self.core.now) {
            assert!(Instant::now() < end, "it never ends");
            std::thread::sleep(Duration::from_millis(1));
            self.core.now = self.core.now.max(wake);
        }
        (self.core.content_gen - before) as u32
    }

    fn go(&mut self, item: usize) -> u32 {
        self.core.displayed_item = Some(item);
        self.core.target_item = Some(item);
        self.looks()
    }
}

/// As Armin found it: another program changes the photo on screen, and somebody comes back to Blaze.
#[test]
fn an_edited_photo_is_read_again() {
    let mut r = rig();
    assert_eq!(r.looks(), 0);
    write(&r.files[0], "second, and longer", 5);
    assert_eq!(r.looks(), 0, "nobody watches it");
    r.core.came_to_front();
    assert_eq!(r.looks(), 1);
    r.core.came_to_front();
    assert_eq!(r.looks(), 0, "once");
    // One that was written beside it and has taken its name, and is as large.
    let new = r.files[0].with_extension("new");
    write(&new, "zweite, and longer", 1);
    std::fs::rename(&new, &r.files[0]).unwrap();
    r.core.came_to_front();
    assert_eq!(r.looks(), 1);
    // An older one, from a backup.
    write(&r.files[0], "the first", 7200);
    r.core.came_to_front();
    assert_eq!(r.looks(), 1);
}

/// One photo on and back, which had the old picture as well. And a neighbour that's changed before anybody has got there.
/// A file on screen that becomes another one may be another kind of file, too: a recording where the code was. What a look
/// once said of it is asked again before it's read anew, or the recording is opened as a text and fails as one (the
/// second look at the repairs, 2027-01-01).
#[test]
fn a_file_thats_another_kind_now_is_looked_into_again() {
    use crate::text_file::proven;
    use crate::video::LibraryItemKind;
    let mut r = rig();
    let clip = r._dir.path().join("clip.mts");
    write(&clip, "export const a = 1;", 3600);
    proven::look(&clip);
    assert!(matches!(
        proven::known(&clip),
        Some(LibraryItemKind::Text(_))
    ));
    r.files.push(clip.clone());
    r.core.source = Arc::new(FsSource::new(r.files.clone()));
    r.core.playlist = Playlist::new(r.files.len(), 0);
    let gen = r.core.content_gen;
    r.core.still_there.news.came(3, gen);
    assert_eq!(r.go(3), 0);
    let mut packets = vec![0u8; 188 * 20];
    packets.iter_mut().step_by(188).for_each(|b| *b = 0x47);
    std::fs::write(&clip, packets).unwrap();
    let file = std::fs::File::options().write(true).open(&clip).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(10))
        .unwrap();
    drop(file);
    r.core.still_there.news.look_again();
    assert_eq!(r.looks(), 1);
    assert!(matches!(
        proven::known(&clip),
        Some(LibraryItemKind::Video(_))
    ));
}

#[test]
fn its_seen_on_coming_back_to_the_photo() {
    let mut r = rig();
    assert_eq!((r.looks(), r.go(1)), (0, 0));
    write(&r.files[0], "second, and longer", 0);
    assert_eq!(r.go(0), 1);
    assert_eq!((r.go(1), r.go(0)), (0, 0));
    // Its picture is in memory since a while ago, as with the neighbours, and nobody has looked at the file.
    let long_ago = SystemTime::now() - Duration::from_secs(600);
    r.core.still_there.news.came(2, r.core.content_gen);
    r.core.still_there.news.came.insert(2, long_ago);
    write(&r.files[2], "second", 60);
    assert_eq!(r.go(2), 1);
}

/// While it's being written it's another file with each look, and half of it would be read.
#[test]
fn a_file_thats_being_written_is_left_alone() {
    let mut r = rig();
    assert_eq!(r.looks(), 0);
    r.core.came_to_front();
    let gen = r.core.content_gen;
    let mut text = String::from("second");
    let end = Instant::now() + Duration::from_secs(20);
    for _ in 0..4 {
        text += ", and more";
        write(&r.files[0], &text, 0);
        // To the look after the next, which finds it larger again.
        while r.core.still_there.news.another.is_none() || r.core.still_there.news.looking.is_some()
        {
            assert!(Instant::now() < end);
            r.core.tick_file_news(r.core.now);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(r.core.content_gen, gen);
        text += "!";
        write(&r.files[0], &text, 0);
        r.core.now += HOLDS_STILL;
        r.core.tick_file_news(r.core.now);
    }
    assert_eq!(r.looks(), 1, "and then it's read");
}

/// A film or a song goes on with what it has, and what's in an archive has no file of its own. A host's word counts only for the file on screen.
#[test]
fn what_isnt_looked_at() {
    let mut r = rig();
    assert_eq!(r.core.shown_file(), Some(&*r.files[0]));
    let (gen, other) = (r.core.content_gen, r.files[1].clone());
    r.core.shown_file_changed(&other);
    assert_eq!(r.core.content_gen, gen);
    r.core.shown_file_changed(&r.files[0].clone());
    assert_eq!(r.core.content_gen, gen + 1);
    // While photos go by, no drive is asked.
    r.core.held.insert(BlazeKey::Space, Action::Next);
    r.core.hold_start = Some(r.core.now);
    assert!(r.core.held_nav().is_some());
    r.core.came_to_front();
    assert_eq!(r.core.tick_file_news(r.core.now), None);
    r.core.held.clear();
    r.core.source = Arc::new(FakeArchive {
        names: vec!["a.jpg".into()],
        container: "/x/a.zip".into(),
    });
    assert_eq!(r.core.shown_file(), None);
    let (mut core, _on) = crate::app_core_impl::audio_play::tests::song_core();
    assert!(core.shown_file().is_some());
    core.toggle_play_pause();
    assert_eq!(core.shown_file(), None);
}

/// A karaoke song in a ZIP, on screen and not playing, and another program puts an ordinary ZIP in its place. A song on screen is parked at its beginning, and that counted as playing, so
/// nobody ever looked (Armin, 2026-12-31).
#[test]
fn a_song_that_only_waits_is_looked_at() {
    use crate::app_core_impl::karaoke::tests::zip;
    let _on = crate::audio::force(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Song.zip");
    let graphics = crate::karaoke::tests::made_up(60, 120);
    let song: [(&str, &[u8]); 2] = [("Song.cdg", &graphics), ("Song.flac", b"fLaC")];
    let ordinary: [(&str, &[u8]); 2] = [("a.jpg", b"a"), ("b.jpg", b"b")];
    zip(&path, &song);
    let source = FsSource::new(vec![path.clone()]);
    assert!(crate::engine::is_packed_song(&source, 0));
    let mut core = test_core();
    core.source = Arc::new(source);
    core.playlist = Playlist::new(1, 0);
    core.displayed_item = Some(0);
    let mut rig = Rig {
        core,
        files: vec![path.clone()],
        _dir: dir,
    };
    rig.core.park_audio(0, Duration::ZERO);
    assert_eq!(rig.looks(), 0, "nothing has changed");
    // While it plays, it goes on with what it has.
    zip(&path, &ordinary);
    rig.core.audio_play.as_mut().unwrap().parked = false;
    rig.core.still_there.news.look_again();
    assert_eq!((rig.looks(), rig.core.item_is_audio(0)), (0, true));
    // Come back to it, and it's parked, and looked at.
    rig.core.audio_play.as_mut().unwrap().parked = true;
    assert_eq!(rig.looks(), 1);
    assert!(rig.core.audio_play.is_none() && !rig.core.item_is_audio(0));
    assert!(rig.core.item_archive_kind(0).is_some());
    let size = std::fs::metadata(&path).unwrap().len();
    let gen = rig.core.content_gen;
    assert_eq!(rig.core.still_there.news.size_of(0, gen), Some(size));
    // A host that notices by itself, and the way back to a song.
    zip(&path, &song);
    rig.core.shown_file_changed(&path);
    rig.core.still_there.news.look_again();
    assert!(rig.looks() <= 1);
    assert!(crate::engine::is_packed_song(rig.core.source.as_ref(), 0));
    rig.core.park_audio(0, Duration::ZERO);
    rig.core.still_there.news.look_again();
    rig.looks();
    zip(&path, &ordinary);
    rig.core.shown_file_changed(&path);
    assert_eq!(rig.looks(), 1);
    assert!(!rig.core.item_is_audio(0));
}

/// Somebody edits the tags of a song on screen. The bar had no length then, until the song was played (Armin, 2026-12-31).
#[test]
fn a_songs_length_is_asked_for_again() {
    let _on = crate::audio::force(true);
    let mut r = rig();
    let song = r.files[0].with_extension("mp3");
    write(&song, "first", 3600);
    r.core.source = Arc::new(FsSource::new(vec![song.clone()]));
    r.core.playlist = Playlist::new(1, 0);
    r.core.park_audio(0, Duration::ZERO);
    assert_eq!((r.looks(), r.core.poster_probe), (0, None));
    write(&song, "other tags", 5);
    r.core.came_to_front();
    assert_eq!((r.looks(), r.core.poster_probe), (1, Some(0)));
}
