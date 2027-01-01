use super::super::karaoke::tests::zip as packed;
use super::super::test_support::test_core;
use super::*;

/// A file in an archive.
type Packed<'a> = (&'a str, &'a [u8]);

/// A folder with these archives, and the first one on screen.
fn archives(files: &[(&str, &[Packed])]) -> (tempfile::TempDir, AppCore) {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for (name, inside) in files {
        let path = dir.path().join(name);
        match inside.is_empty() {
            true => std::fs::write(&path, b"no archive").unwrap(),
            false => packed(&path, inside),
        }
        paths.push(path);
    }
    let mut core = test_core();
    core.playlist = blaze_core::Playlist::new(paths.len(), 1);
    core.source = Arc::new(blaze_source::FsSource::new(paths));
    show(&mut core, 0);
    (dir, core)
}

fn show(core: &mut AppCore, item: usize) {
    core.playlist.jump_to(item);
    (core.displayed_item, core.target_item) = (Some(item), Some(item));
    core.presented_epoch = Some(core.epoch);
}

fn settled(core: &mut AppCore) -> Contents {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while core.tick_archive_look(core.now).is_some() {
        assert!(std::time::Instant::now() < end, "it never ends");
        std::thread::sleep(Duration::from_millis(1));
    }
    core.door_card().unwrap().contents
}

/// The card says what's in there, as soon as a worker knows, and the host hears of it once.
#[test]
fn the_card_says_whats_inside() {
    let (_dir, mut core) = archives(&[
        (
            "trip.zip",
            &[("Trip/a.jpg", b"a"), ("Trip/Rome/b.jpg", b"b")],
        ),
        ("broken.zip", &[]),
        ("all.tar.gz", &[]),
        ("texts.zip", &[("a.docx", b"a")]),
    ]);
    let card = core.door_card().unwrap();
    assert_eq!(card.contents, Contents::Coming);
    assert!(card.size.ends_with("bytes"), "{}", card.size);
    core.effects.clear();
    let Contents::Known(inside) = settled(&mut core) else {
        panic!("nothing is known");
    };
    assert_eq!(inside.what, "2 photos");
    assert_eq!(inside.rows[0].name, "Rome");
    let told = |e: &&contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert_eq!(core.effects.iter().filter(told).count(), 1);
    // One that can't be read says so, and can be tried all the same.
    show(&mut core, 1);
    let damaged = settled(&mut core);
    assert_eq!(damaged, Contents::Damaged);
    assert!(damaged.note().unwrap().contains("damaged") && damaged.can_be_opened());
    // There's nothing to open one for that has nothing to show.
    show(&mut core, 3);
    let texts = settled(&mut core);
    assert!(texts.note().is_none() && !texts.can_be_opened());
    // One without a table of contents keeps the plain card.
    show(&mut core, 2);
    assert_eq!(core.door_card().unwrap().contents, Contents::Unknown);
    assert_eq!(core.tick_archive_look(core.now), None);
    // Back at the first one, it's known at once.
    show(&mut core, 0);
    assert!(matches!(
        core.door_card().unwrap().contents,
        Contents::Known(_)
    ));
    assert_eq!(
        core.tick_archive_look(core.now),
        None,
        "and nobody is woken"
    );
}

/// The card has a padlock when a file in there asks for a password, and the names are listed all the same.
#[test]
fn an_archive_with_something_encrypted_has_a_padlock() {
    use std::io::Write;
    let (dir, mut core) = archives(&[("open.zip", &[("a.jpg", b"a")]), ("locked.zip", &[])]);
    let mut writer =
        zip::ZipWriter::new(std::fs::File::create(dir.path().join("locked.zip")).unwrap());
    let plain = zip::write::SimpleFileOptions::default();
    writer.start_file("a.jpg", plain).unwrap();
    writer.write_all(b"a").unwrap();
    let locked = plain.with_aes_encryption(zip::AesMode::Aes256, "hunter2");
    writer.start_file("b.jpg", locked).unwrap();
    writer.write_all(b"b").unwrap();
    writer.finish().unwrap();
    assert!(
        !core.door_card().unwrap().contents.is_locked(),
        "not known yet"
    );
    assert!(!settled(&mut core).is_locked());
    show(&mut core, 1);
    let contents = settled(&mut core);
    assert!(contents.is_locked() && contents.can_be_opened());
    assert!(matches!(contents, Contents::Known(inside) if inside.what == "2 photos"));
    assert!(Contents::Encrypted.is_locked() && !Contents::Damaged.is_locked());
}

/// While somebody holds a key, nobody looks into the archives that fly by. And whoever goes on doesn't wait for the last one.
#[test]
fn nobody_looks_while_archives_fly_by() {
    let inside: &[Packed] = &[("a.jpg", b"a")];
    let (_dir, mut core) = archives(&[("a.zip", inside), ("b.zip", inside)]);
    core.held.insert(BlazeKey::Space, Action::Next);
    assert!(core.held_nav().is_some());
    core.tick_archive_look(core.now);
    assert!(core.archive_look.looking.is_none());
    core.held.clear();
    core.tick_archive_look(core.now);
    let first = core.archive_look.looking.as_ref().unwrap();
    let (progress, off) = (first.progress.clone(), first.off.clone());
    show(&mut core, 1);
    // It may have finished by now, and then its answer is kept.
    core.tick_archive_look(core.now);
    let kept = !core.archive_look.known.is_empty();
    assert!(kept || progress.is_cancelled() && off.load(std::sync::atomic::Ordering::Relaxed));
    assert!(matches!(settled(&mut core), Contents::Known(_)));
}
