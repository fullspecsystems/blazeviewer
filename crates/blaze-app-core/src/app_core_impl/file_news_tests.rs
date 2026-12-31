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
