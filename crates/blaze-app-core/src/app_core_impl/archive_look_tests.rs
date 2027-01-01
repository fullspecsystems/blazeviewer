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
        // They've been there for a while, as most archives have.
        aged(&path, 60);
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
    // Back at the first one, it's known at once. A worker asks whether it's still that file, and that changes nothing on the card.
    show(&mut core, 0);
    assert!(matches!(
        core.door_card().unwrap().contents,
        Contents::Known(_)
    ));
    core.effects.clear();
    assert!(matches!(settled(&mut core), Contents::Known(_)));
    assert_eq!(core.effects.iter().filter(told).count(), 0);
    assert_eq!(
        core.tick_archive_look(core.now),
        None,
        "and then nobody is woken"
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

/// Makes a file look as if it had been there for so long: one that was only just written may be written again without
/// looking any different, so nothing about it is taken from memory.
fn aged(path: &Path, seconds: u64) {
    let then = std::time::SystemTime::now() - Duration::from_secs(seconds);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(then).unwrap();
}

/// Another ZIP under the same name and of the same size, put there while something else was on screen (the review of
/// 2027-01-01): its card said what the old one had in it, from memory, and Move or Delete took the new one. What's in
/// memory is about one version of the file. Back at it, a worker asks the disk whether it's still that one, and looks
/// again if it isn't. Until then the card counts as unconfirmed.
#[test]
fn a_zip_thats_another_one_by_now_gets_a_new_look() {
    let red: &[Packed] = &[("a.jpg", b"a"), ("FILE_ID.DIZ", b"RED")];
    let tan: &[Packed] = &[("b.jpg", b"b"), ("FILE_ID.DIZ", b"TAN")];
    let (dir, mut core) = archives(&[("pack.zip", red), ("other.zip", red)]);
    let pack = dir.path().join("pack.zip");
    aged(&pack, 60);
    let diz = |core: &AppCore| core.door_diz().map(|diz| diz.text);
    assert!(matches!(settled(&mut core), Contents::Known(_)));
    assert_eq!(diz(&core).as_deref(), Some("RED"));
    assert!(!core.archive_card_is_unconfirmed());

    // Something else is on screen, and the ZIP becomes another one of the very same size.
    show(&mut core, 1);
    settled(&mut core);
    let size = std::fs::metadata(&pack).unwrap().len();
    let replacement = dir.path().join("new.zip");
    packed(&replacement, tan);
    assert_eq!(std::fs::metadata(&replacement).unwrap().len(), size);
    std::fs::rename(&replacement, &pack).unwrap();
    aged(&pack, 30);

    // Back at it: what's in memory is shown at once, as before, but it isn't confirmed.
    show(&mut core, 0);
    assert!(core.archive_card_is_unconfirmed());
    core.effects.clear();
    assert!(matches!(settled(&mut core), Contents::Known(_)));
    assert_eq!(
        diz(&core).as_deref(),
        Some("TAN"),
        "the card is about the file that's there"
    );
    assert!(!core.archive_card_is_unconfirmed());
    let told = |e: &&contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert_eq!(
        core.effects.iter().filter(told).count(),
        1,
        "one change, from the old to the new"
    );

    // The same file again: it's confirmed by asking, nothing is read, and nothing on the card changes.
    show(&mut core, 1);
    settled(&mut core);
    show(&mut core, 0);
    let reads = diz_reads(&core, 0);
    core.effects.clear();
    assert!(core.archive_card_is_unconfirmed());
    assert_eq!(diz(&core).as_deref(), Some("TAN"), "from memory, at once");
    settled(&mut core);
    assert!(!core.archive_card_is_unconfirmed());
    assert_eq!(diz_reads(&core, 0), reads, "it wasn't looked into again");
    assert_eq!(core.effects.iter().filter(told).count(), 0);
    // While it stays on screen, nobody asks again.
    assert_eq!(core.tick_archive_look(core.now), None);
}

/// A card from memory may be about a file that has gone, and says so until a worker has asked (see above). Until then no
/// command takes the archive: Quick Sort and Move to Trash would move the one that's there now, under the old one's
/// description (the second look at the repairs, 2027-01-01). All of them ask in one place.
#[test]
fn no_command_takes_an_archive_while_its_card_is_from_memory() {
    let red: &[Packed] = &[("a.jpg", b"a"), ("FILE_ID.DIZ", b"RED")];
    let (_dir, mut core) = archives(&[("pack.zip", red), ("other.zip", red)]);
    // The first look: nothing is known yet, so nothing on the card can mislead. The file is the one on the disk.
    assert_eq!(core.displayed_item_for_file_action(), Some(0));
    settled(&mut core);
    assert_eq!(core.displayed_item_for_file_action(), Some(0));
    show(&mut core, 1);
    settled(&mut core);
    // Back at it, the card is there at once, from memory.
    show(&mut core, 0);
    assert!(matches!(
        core.door_card().unwrap().contents,
        Contents::Known(_)
    ));
    assert!(core.archive_card_is_unconfirmed());
    assert_eq!(core.displayed_item_for_file_action(), None);
    settled(&mut core);
    assert_eq!(core.displayed_item_for_file_action(), Some(0));
}

/// The commands that don't ask about the file on screen: Move Checked To takes the checked files, a row's Trash the rows,
/// and P goes into the archive. With the archive's card from memory, each of them acted on whatever had its name by then
/// (the third look at the repairs, 2027-01-01). They ask by the archive's path now, and wait for the worker's answer too.
#[test]
fn no_command_by_another_way_takes_an_archive_with_a_card_from_memory() {
    use super::super::batch::tests::rig;
    let red: &[Packed] = &[("a.jpg", b"a"), ("FILE_ID.DIZ", b"RED")];
    let mut r = rig("card", &["pack.zip", "other.zip", "photo.jpg"]);
    let photos = r.dir.0.join("photos");
    for name in ["pack.zip", "other.zip"] {
        packed(&photos.join(name), red);
        aged(&photos.join(name), 60);
    }
    let at = |r: &super::super::batch::tests::Rig, name: &str| {
        r.deck().iter().position(|n| n == name).unwrap()
    };
    let (pack, other) = (at(&r, "pack.zip"), at(&r, "other.zip"));
    show(&mut r.core, pack);
    settled(&mut r.core);
    show(&mut r.core, other);
    settled(&mut r.core);
    show(&mut r.core, pack);
    assert!(r.core.archive_card_is_unconfirmed());
    // Checked, and moved with the checked files: not now.
    r.select(&["pack.zip", "photo.jpg"]);
    r.core.sort_selected(0);
    assert!(!r.core.batch_running());
    assert!(r.files("photos").contains(&"pack.zip".to_string()));
    // Nor does P go into it.
    r.core.effects.clear();
    r.core.toggle_play_pause();
    let opens =
        |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginArchiveOpen { .. });
    assert!(!r.core.effects.iter().any(opens), "it went in");
    // Once the worker has said that it's the same file, both do what they always did.
    settled(&mut r.core);
    r.core.sort_selected(0);
    r.settle();
    assert_eq!(r.files("keepers"), ["pack.zip", "photo.jpg"]);
}

/// A share that has stopped answering never says whether the archive is still the one the card is about. Nobody waits for
/// it for good: the card from memory stayed up, and no command took the file, for as long as the share said nothing (the
/// third look at the repairs, 2027-01-01). After a while without an answer the card says that it doesn't know what's in
/// the archive, which is true, and nothing is remembered of it. A silence is never taken for "it's the same file".
#[test]
fn a_share_that_doesnt_answer_gets_an_honest_card() {
    let red: &[Packed] = &[("a.jpg", b"a"), ("FILE_ID.DIZ", b"RED")];
    let (_dir, mut core) = archives(&[("pack.zip", red), ("other.zip", red)]);
    settled(&mut core);
    show(&mut core, 1);
    settled(&mut core);
    show(&mut core, 0);
    // The worker that asks hangs: whoever has the other end of this never says anything.
    let (_hangs, answer) = std::sync::mpsc::channel();
    let at = core.archive_to_look_into().unwrap().0;
    core.archive_look.looking = Some(Looking {
        at: at.clone(),
        deck: core.content_gen,
        answer,
        progress: Default::default(),
        off: Default::default(),
        since: core.now,
        done: 0,
    });
    assert!(core.archive_card_is_unconfirmed());
    assert!(core.tick_archive_look(core.now).is_some());
    let told = |e: &&contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    core.effects.clear();
    // Still nothing, and it's been too long.
    core.now += QUIET;
    assert_eq!(
        core.tick_archive_look(core.now),
        None,
        "nobody is woken for it again"
    );
    assert_eq!(core.door_card().unwrap().contents, Contents::Unknown);
    assert_eq!(core.door_diz(), None);
    assert!(
        !core.archive_card_is_unconfirmed(),
        "the card says nothing that could mislead"
    );
    assert!(
        !core.archive_look.known.contains_key(&at),
        "and nothing is remembered"
    );
    assert_eq!(core.effects.iter().filter(told).count(), 1);
    assert_eq!(core.displayed_item_for_file_action(), Some(0));
    // While it stays on screen nobody asks again. Whoever comes back to it does.
    assert!(core.archive_look.looking.is_none());
    assert_eq!(core.tick_archive_look(core.now), None);
    show(&mut core, 1);
    settled(&mut core);
    show(&mut core, 0);
    assert!(matches!(settled(&mut core), Contents::Known(_)));

    // A worker that's slow and getting on isn't one that hangs.
    show(&mut core, 1);
    settled(&mut core);
    show(&mut core, 0);
    let (_slow, answer) = std::sync::mpsc::channel();
    let progress = Arc::new(OpenProgress::new());
    core.archive_look.looking = Some(Looking {
        at,
        deck: core.content_gen,
        answer,
        progress: progress.clone(),
        off: Default::default(),
        since: core.now,
        done: 0,
    });
    for step in 1..=4 {
        core.now += QUIET / 2;
        progress.add_done(step);
        assert!(core.tick_archive_look(core.now).is_some(), "step {step}");
    }
    assert!(core.archive_look.looking.is_some());
}

/// An answer is about the stay it was asked for. One that was asked for before the deck was made anew says what's in
/// the file, which is kept, but it doesn't confirm the card of the new deck: that one asks for itself.
#[test]
fn an_answer_from_before_the_deck_changed_confirms_nothing() {
    let red: &[Packed] = &[("a.jpg", b"a"), ("FILE_ID.DIZ", b"RED")];
    let (_dir, mut core) = archives(&[("pack.zip", red)]);
    // A look is under way, and its answer is there when the deck is made anew with the same archive on screen.
    assert!(core.tick_archive_look(core.now).is_some());
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while diz_reads(&core, 0) == 0 {
        assert!(std::time::Instant::now() < end, "it never ends");
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(50)); // the DIZ is the last thing a look reads
    core.content_gen += 1;
    assert!(core.tick_archive_look(core.now).is_some());
    assert!(
        core.archive_look.confirmed.is_none(),
        "what has come is from the deck before"
    );
    // Mostly the answer was there, and then the card has it already, from memory.
    let known = matches!(core.door_card().unwrap().contents, Contents::Known(_));
    assert_eq!(core.archive_card_is_unconfirmed(), known);
    settled(&mut core);
    assert!(!core.archive_card_is_unconfirmed());
    assert!(matches!(
        core.door_card().unwrap().contents,
        Contents::Known(_)
    ));
}

/// A pack as the scene made them: a few pieces and a `FILE_ID.DIZ` that says what it is.
const PACK: &[Packed] = &[
    ("piece.ans", b"art"),
    ("FILE_ID.DIZ", b"Blaze Art Pack\r\ntwelve pieces"),
];

fn diz_reads(core: &AppCore, item: usize) -> usize {
    crate::scene_art::read_for_tests::times(core.source.path(item).unwrap())
}

/// Going past ZIPs at full speed reads no `FILE_ID.DIZ` and draws none (the owner's condition
/// for having it on the card, 2027-01-01). Only the ZIP that somebody stops at gets one, and
/// it's read once however long they stay and however often they come back.
#[test]
fn going_past_zips_reads_no_diz() {
    let (_dir, mut core) = archives(&[("a.zip", PACK), ("b.zip", PACK), ("c.zip", PACK)]);
    // A key is held, and each ZIP is on screen for a tick or two.
    core.held.insert(BlazeKey::Space, Action::Next);
    for item in 0..3 {
        show(&mut core, item);
        for _ in 0..3 {
            core.tick_archive_look(core.now);
            assert!(core.archive_look.looking.is_none(), "nobody looks");
        }
        // Its card is there all the same, as it is today, without a word about the inside.
        let card = core.door_card().expect("the card");
        assert_eq!(card.contents, Contents::Coming);
        assert!(core.door_diz().is_none());
    }
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        core.archive_look.known.is_empty(),
        "nothing was looked into"
    );
    assert_eq!((0..3).map(|i| diz_reads(&core, i)).sum::<usize>(), 0);

    // The key is let go at the last one: that one is looked into, and its DIZ is there.
    core.held.clear();
    let Contents::Known(inside) = settled(&mut core) else {
        panic!("nothing is known");
    };
    assert_eq!(
        inside.diz.as_ref().unwrap().text,
        "Blaze Art Pack\ntwelve pieces"
    );
    assert_eq!(
        core.door_diz().unwrap().text,
        "Blaze Art Pack\ntwelve pieces"
    );
    assert_eq!([0, 1, 2].map(|i| diz_reads(&core, i)), [0, 0, 1]);
    // Staying, and coming back, reads nothing more.
    for _ in 0..5 {
        assert_eq!(core.tick_archive_look(core.now), None);
    }
    show(&mut core, 1);
    core.held.insert(BlazeKey::Space, Action::Prev);
    core.tick_archive_look(core.now);
    show(&mut core, 2);
    core.held.clear();
    assert!(matches!(settled(&mut core), Contents::Known(_)));
    assert_eq!([0, 1, 2].map(|i| diz_reads(&core, i)), [0, 0, 1]);
}

/// A look that somebody has walked away from reads no DIZ either: it has the names by then,
/// or not, and the one file more is only for whoever is still there.
#[test]
fn a_look_thats_left_reads_no_diz() {
    let (_dir, core) = archives(&[("a.zip", PACK)]);
    let path = core.source.path(0).unwrap();
    let left = OpenProgress::new();
    left.request_cancel();
    let found = look(path, ArchiveKind::Zip, &left);
    assert!(!matches!(&found, Contents::Known(inside) if inside.diz.is_some()));
    assert_eq!(diz_reads(&core, 0), 0);
    // And with somebody there, it's read.
    let found = look(path, ArchiveKind::Zip, &OpenProgress::new());
    assert!(matches!(&found, Contents::Known(inside) if inside.diz.is_some()));
    assert_eq!(diz_reads(&core, 0), 1);
}

/// The card is there as fast as it is today, and the DIZ comes into it with the names, in
/// one step: the host hears of one change, and that change has both. So the names and Open
/// move once, as they do without a DIZ, and never a second time for it.
#[test]
fn the_diz_comes_with_the_names_in_one_step() {
    let (_dir, mut core) = archives(&[("pack.zip", PACK), ("plain.zip", &[("a.jpg", b"a")])]);
    // At once, before anybody has looked: the card with its name and size.
    let card = core.door_card().expect("the card is there at once");
    assert_eq!(
        (card.name.as_str(), card.contents.clone()),
        ("pack.zip", Contents::Coming)
    );
    assert!(core.door_diz().is_none());
    core.effects.clear();
    let Contents::Known(inside) = settled(&mut core) else {
        panic!("nothing is known");
    };
    let told = |e: &&contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    assert_eq!(core.effects.iter().filter(told).count(), 1, "one change");
    assert!(
        !inside.rows.is_empty() && inside.diz.is_some(),
        "with both in it"
    );
    // The same picture for as long as it's the same look: a host that asks by its number
    // doesn't fetch its pixels again.
    let (first, again) = (core.door_diz().unwrap(), core.door_diz().unwrap());
    assert!(first.id == again.id && Arc::ptr_eq(&first.rgba, &again.rgba));
    // A ZIP without one has the card it always had, in one step as well.
    show(&mut core, 1);
    core.effects.clear();
    assert!(matches!(settled(&mut core), Contents::Known(_)));
    assert_eq!(core.effects.iter().filter(told).count(), 1);
    assert!(core.door_diz().is_none());
}

/// How long the look into a ZIP takes with a `FILE_ID.DIZ` and without, on this disk, for a pack of 40 files and for a ZIP of 2,000. To be
/// read, in an optimized build:
/// `cargo test --release -p blaze-app-core --lib -- --ignored --nocapture how_long_a_diz_takes`
#[test]
#[ignore = "a measurement"]
fn how_long_a_diz_takes() {
    let row = b"\x1b[1;36m0123456789012345678901234567890123456789012\x1b[0m\r\n";
    let diz: Vec<u8> = (0..16).flat_map(|_| row.to_vec()).collect();
    let dir = tempfile::tempdir().unwrap();
    for (count, size, times) in [(40, 20_000, 300), (2_000, 200, 100)] {
        let piece = vec![b'x'; size];
        let names: Vec<String> = (0..count).map(|i| format!("piece{i:04}.ans")).collect();
        let mut files: Vec<Packed> = names
            .iter()
            .map(|n| (n.as_str(), piece.as_slice()))
            .collect();
        let without = dir.path().join(format!("without{count}.zip"));
        packed(&without, &files);
        files.push(("FILE_ID.DIZ", &diz));
        let with = dir.path().join(format!("with{count}.zip"));
        packed(&with, &files);
        let time = |path: &Path| {
            let start = std::time::Instant::now();
            let found = look(path, ArchiveKind::Zip, &OpenProgress::new());
            assert!(matches!(found, Contents::Known(_)));
            start.elapsed()
        };
        // In turns, so that neither has the better moment.
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for _ in 0..times {
            a.push(time(&with));
            b.push(time(&without));
        }
        let said = |name: &str, mut all: Vec<Duration>| {
            all.sort();
            let at = |part: f64| all[((all.len() - 1) as f64 * part) as usize].as_secs_f64() * 1e3;
            let (half, most, nearly) = (at(0.5), at(0.95), at(0.99));
            println!("{count} files, {name}: p50 {half:.3} ms, p95 {most:.3} ms, p99 {nearly:.3} ms of {}", all.len());
        };
        said("with a DIZ", a);
        said("without one", b);
    }
}
