use super::*;
use std::io::Write;
use std::time::Instant;

fn wait(session: &mut Session) -> Result<Window, Trouble> {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(window) = session.poll() {
            return window;
        }
        assert!(Instant::now() < end, "no answer");
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn look(session: &mut Session, at: u64, above: usize, below: usize) -> Window {
    session.look(Look {
        at,
        above,
        below,
        columns: 0,
    });
    wait(session).expect("rows")
}

fn words(window: &Window) -> Vec<String> {
    let text = |l: &Line| l.shown.text.clone();
    window.lines.iter().map(text).collect()
}

fn a_file(text: &str) -> (tempfile::TempDir, PathBuf, Session) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, text).unwrap();
    let session = Session::new(Input::File(path.clone()), Readers::default());
    (dir, path, session)
}

#[test]
fn rows_around_a_place_come_from_top_to_bottom() {
    let (_dir, _, mut session) = a_file("one\ntwo\nthree\nfour\nfive");
    let window = look(&mut session, 9, 1, 1);
    assert_eq!(words(&window), ["two", "three", "four"]);
    assert_eq!((window.wanted, window.len, window.edition), (1, 23, 0));
    let window = look(&mut session, 0, 5, 1);
    assert_eq!(words(&window), ["one", "two"]);
    assert_eq!(window.wanted, 0);
    let window = look(&mut session, u64::MAX, 2, 9);
    assert_eq!(words(&window), ["three", "four", "five"]);
    assert_eq!(window.wanted, 2);
    assert!(!session.waits());
}

#[test]
fn a_file_without_text_has_no_rows() {
    let (_dir, _, mut session) = a_file("");
    let window = look(&mut session, 0, 9, 9);
    assert_eq!((window.lines.len(), window.len), (0, 0));
}

/// A log that goes on being written keeps its places, its last line included, which was only begun before.
#[test]
fn a_log_that_grows_keeps_its_places() {
    let (_dir, path, mut session) = a_file("first\nsec");
    assert_eq!(words(&look(&mut session, 0, 0, 9)), ["first", "sec"]);
    for more in ["ond\nthird", "\n", &"x\n".repeat(50_000)] {
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(more.as_bytes()).unwrap();
        drop(file);
        let window = look(&mut session, 0, 0, 2);
        assert_eq!(window.edition, 0);
        assert_eq!(window.len, std::fs::metadata(&path).unwrap().len());
    }
    assert_eq!(
        words(&look(&mut session, 0, 0, 3)),
        ["first", "second", "third", "x"]
    );
    assert_eq!(words(&look(&mut session, u64::MAX, 0, 0)), ["x"]);
}

/// Another file under the same name, one that's shorter, and one of the same size right away.
#[test]
fn a_file_that_is_replaced_begins_a_new_edition() {
    let (_dir, path, mut session) = a_file("one\ntwo\n");
    assert_eq!(look(&mut session, 0, 0, 9).edition, 0);
    for (n, text) in ["a\nb\n", "ONE\nTWO\nTHREE\n", "one\ntwo\nthree\n"]
        .iter()
        .enumerate()
    {
        std::fs::write(&path, text).unwrap();
        let window = look(&mut session, 0, 0, 9);
        assert_eq!(words(&window), text.lines().collect::<Vec<_>>());
        assert_eq!(window.edition, n as u64 + 1);
    }
}

#[test]
fn whats_wrong_is_said() {
    let (dir, path, mut session) = a_file("one\n");
    std::fs::remove_file(&path).unwrap();
    session.look(Look {
        at: 0,
        above: 0,
        below: 0,
        columns: 0,
    });
    assert_eq!(wait(&mut session), Err(Trouble::Gone));
    // It's back, and so are its rows.
    std::fs::write(&path, "two\n").unwrap();
    assert_eq!(words(&look(&mut session, 0, 0, 0)), ["two"]);
    drop(dir);
}

/// Somebody drags the scroll bar through the file: what the disk hasn't begun isn't read at all.
#[test]
fn only_the_last_look_counts() {
    let (_dir, _, mut session) = a_file(&"line\n".repeat(1000));
    for at in 0..500 {
        session.look(Look {
            at: at * 10,
            above: 0,
            below: 0,
            columns: 0,
        });
    }
    let mut seen = Vec::new();
    while session.waits() {
        seen.push(wait(&mut session).unwrap().look.at);
    }
    assert!(seen.len() <= 2, "{seen:?}");
    assert_eq!(seen.last(), Some(&4990));
}

/// A drive that doesn't answer keeps its thread, and nobody waits for it, also not when the file is closed.
#[test]
fn a_dead_drive_holds_up_nobody() {
    let readers = Readers::default();
    let (_dir, files) = crate::readers::drive_with(&["log.txt"]);
    let (open, gate) = mpsc::channel::<()>();
    let gate = Arc::new(std::sync::Mutex::new(gate));
    for _ in 0..Readers::IN_ONE_PLACE {
        let gate = Arc::clone(&gate);
        let stuck = move || _ = gate.lock().unwrap().recv();
        assert!(readers.run_now(Place::of(&files[0]), stuck));
    }
    let begun = Instant::now();
    let mut session = Session::new(Input::File(files[0].clone()), readers);
    session.look(Look {
        at: 0,
        above: 0,
        below: 50,
        columns: 0,
    });
    assert!(session.poll().is_none() && session.waits());
    drop(session);
    assert!(begun.elapsed() < Duration::from_millis(500));
    drop(open);
}

/// Terabytes that take no room on the disk: the first screen, one in the middle and the last one.
#[cfg(unix)]
#[test]
fn a_file_of_terabytes_opens_at_once() {
    use std::os::unix::fs::FileExt;
    let (_dir, path, mut session) = a_file("");
    let len = 4u64 << 40;
    let file = File::options().write(true).open(&path).unwrap();
    if file.set_len(len).is_err() {
        return; // not every disk can have one
    }
    file.write_all_at(b"the first\nthe second\n", 0).unwrap();
    file.write_all_at(b"\nthe middle\n", len / 2).unwrap();
    file.write_all_at(b"\nthe last", len - 9).unwrap();
    drop(file);
    // What takes no room is zeros, and a file with those isn't text by itself.
    session.choose(Some(Encoding::Utf8));
    let begun = Instant::now();
    assert_eq!(
        words(&look(&mut session, 0, 9, 1)),
        ["the first", "the second"]
    );
    assert_eq!(
        words(&look(&mut session, len / 2 + 3, 0, 0)),
        ["the middle"]
    );
    assert_eq!(words(&look(&mut session, u64::MAX, 0, 9)), ["the last"]);
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "{:?}",
        begun.elapsed()
    );
}

/// `PB_TEXT_FILE=/a/large.log cargo test -p blaze-app-core how_long_a_look_takes -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, needs a file"]
fn how_long_a_look_takes() {
    let Some(path) = std::env::var_os("PB_TEXT_FILE") else {
        return;
    };
    let len = std::fs::metadata(&path).unwrap().len();
    let mut session = Session::new(Input::File(path.into()), Readers::default());
    let mut time = |what: &str, looks: Vec<Look>| {
        let mut took = Vec::new();
        for look in looks {
            let begun = Instant::now();
            session.look(look);
            let window = wait(&mut session).unwrap();
            assert!(!window.lines.is_empty());
            took.push(begun.elapsed());
        }
        took.sort();
        let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
        println!(
            "{what}: median {:?}, p99 {:?}, longest {:?}",
            at(0.5),
            at(0.99),
            at(1.0)
        );
    };
    let screen = |at| Look {
        at,
        above: 60,
        below: 120,
        columns: 0,
    };
    time("first screen", vec![screen(0)]);
    time(
        "jumps",
        (0..400u64)
            .map(|n| screen(n * 7919 % 400 * (len / 400)))
            .collect(),
    );
    time(
        "scrolling",
        (0..400u64).map(|n| screen(len / 2 + n * 2000)).collect(),
    );
}

fn numbers(window: &Window) -> Vec<Option<u64>> {
    window.lines.iter().map(|l| l.number).collect()
}

#[test]
fn small_files_have_their_line_numbers_at_once() {
    let long = "y".repeat(20_000);
    let (_dir, _, mut session) = a_file(&format!("one\r\ntwo\n{long}\nfour\n"));
    let window = look(&mut session, 0, 0, 9);
    let some = [Some(0), Some(1), Some(2), None, Some(3)];
    assert_eq!(numbers(&window), some);
    assert_eq!(window.total, Some(4));
    // From the middle of the long line on.
    let window = look(&mut session, 17_000, 0, 1);
    assert_eq!(numbers(&window), [None, Some(3)]);
}

/// A large file's lines are counted beside it. Until then, those at the beginning have numbers, and those further on have none.
#[test]
fn a_large_file_gets_its_line_numbers_later() {
    let text: String = (0..400_000).map(|n| format!("line {n}\n")).collect();
    let (_dir, _, mut session) = a_file(&text);
    let window = look(&mut session, 0, 0, 2);
    assert_eq!(numbers(&window), [Some(0), Some(1), Some(2)]);
    assert_eq!(window.total, None);
    let end = Instant::now() + Duration::from_secs(20);
    while session.total().is_none() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    let at = text.find("line 312345\n").unwrap() as u64;
    assert!(session.knows_line_at(at));
    let window = look(&mut session, at, 1, 1);
    assert_eq!(
        numbers(&window),
        [Some(312_344), Some(312_345), Some(312_346)]
    );
    assert_eq!(window.total, Some(400_000));
    // It grows, and so do the numbers.
    let path = match &session.input {
        Input::File(path) => path.clone(),
        _ => unreachable!(),
    };
    File::options()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b"more\n")
        .unwrap();
    assert_eq!(words(&look(&mut session, u64::MAX, 0, 0)), ["more"]);
    while session.total() != Some(400_001) {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn an_old_encoding_is_read_and_another_one_can_be_chosen() {
    let (_dir, path, mut session) = a_file("");
    std::fs::write(&path, b"Caf\x8e, na\x95ve\rSecond\r").unwrap();
    let window = look(&mut session, 0, 0, 9);
    assert_eq!(window.encoding, Encoding::MacRoman);
    assert_eq!(words(&window), ["Café, naïve", "Second"]);
    session.choose(Some(Encoding::Cp437));
    let window = look(&mut session, 0, 0, 0);
    assert_eq!(words(&window), ["CafÄ, naòve"]);
    session.choose(None);
    assert_eq!(look(&mut session, 0, 0, 0).edition, window.edition);
}

/// A file that isn't text, whatever its name says, isn't shown as text, unless somebody wants that.
#[test]
fn whats_no_text_says_so() {
    let (_dir, path, mut session) = a_file("");
    std::fs::write(&path, b"GIF89a\0\0\x01\0\x02").unwrap();
    session.look(Look {
        at: 0,
        above: 0,
        below: 9,
        columns: 0,
    });
    assert_eq!(wait(&mut session), Err(Trouble::NotText(None)));
    session.choose(Some(Encoding::Windows1252));
    assert!(words(&look(&mut session, 0, 0, 0))[0].starts_with("GIF89a"));
}

fn wait_copy(session: &mut Session) -> Result<String, Trouble> {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(text) = session.poll_copy() {
            return text;
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// With the file's own line breaks and tabs, and without the cuts in a long line.
#[test]
fn a_copy_is_the_files_own_text() {
    let long = "z".repeat(30_000);
    let text = format!("one\r\n\ttwo\r\n{long}\nend");
    let (_dir, path, mut session) = a_file(&text);
    let window = look(&mut session, 0, 0, 9);
    let window = Some(&window);
    session.copy(0, text.len() as u64, Encoding::Utf8, window);
    assert_eq!(wait_copy(&mut session).as_ref(), Ok(&text));
    session.copy(1, 8, Encoding::Utf8, window);
    assert_eq!(wait_copy(&mut session).unwrap(), "ne\r\n\ttw");
    session.copy(0, MOST_COPIED + 1, Encoding::Utf8, window);
    assert_eq!(wait_copy(&mut session), Err(Trouble::TooLarge));
    // Another file took its place. Nobody gets that one's letters for what they have selected.
    std::fs::write(&path, "something else entirely").unwrap();
    session.copy(0, 8, Encoding::Utf8, window);
    assert_eq!(wait_copy(&mut session), Err(Trouble::Changing));
}

#[test]
fn a_file_in_an_archive_is_read_once() {
    use std::sync::atomic::AtomicUsize;
    #[derive(Default)]
    struct Packed(AtomicUsize);
    impl ItemSource for Packed {
        fn len(&self) -> usize {
            1
        }
        fn name(&self, _: usize) -> &str {
            "notes.txt"
        }
        fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(b"one\ntwo\n".to_vec())
        }
    }
    let packed = Arc::new(Packed::default());
    let source: Arc<dyn ItemSource> = packed.clone();
    let mut session = Session::new(Input::of(&source, 0), Readers::default());
    let window = look(&mut session, 0, 0, 9);
    assert_eq!((words(&window).len(), window.total), (2, Some(2)));
    look(&mut session, 5, 0, 9);
    session.copy(4, 8, Encoding::Utf8, None);
    assert_eq!(wait_copy(&mut session).unwrap(), "two\n");
    assert_eq!(packed.0.load(Ordering::Relaxed), 1);
}

/// Another program changes one word deep in the file, and its length stays. That's another file, and nobody copies words that aren't on the screen.
#[test]
fn an_edit_in_the_middle_is_seen() {
    let text = "line of text\n".repeat(2000);
    let (_dir, path, mut session) = a_file(&text);
    let window = look(&mut session, 0, 0, 9);
    let mut file = File::options().write(true).open(&path).unwrap();
    std::io::Seek::seek(&mut file, io::SeekFrom::Start(13_000)).unwrap();
    file.write_all(b"LINE").unwrap();
    drop(file);
    session.copy(13_000, 13_012, window.encoding, Some(&window));
    assert_eq!(wait_copy(&mut session), Err(Trouble::Changing));
    let window = look(&mut session, 13_000, 0, 1);
    assert_eq!(
        (words(&window)[0].as_str(), window.edition),
        ("LINE of text", 1)
    );
}

/// Somebody counts while the log grows. The old end isn't the end, and half a letter there isn't counted twice.
#[test]
fn a_log_that_grows_while_its_lines_are_counted() {
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.log");
    let mut all = vec![0xFF, 0xFE];
    all.extend(wide(&"line\n".repeat(300_000)));
    let more = wide(&"more\n".repeat(1000));
    all.push(more[0]);
    std::fs::write(&path, &all).unwrap();
    let mut session = Session::new(Input::File(path.clone()), Readers::default());
    look(&mut session, 0, 0, 9);
    let mut file = File::options().append(true).open(&path).unwrap();
    file.write_all(&more[1..]).unwrap();
    drop(file);
    let end = Instant::now() + Duration::from_secs(20);
    while session.total() != Some(301_000) {
        assert!(Instant::now() < end, "{:?}", session.total());
        look(&mut session, 0, 0, 9);
        std::thread::sleep(Duration::from_millis(2));
    }
    let window = look(&mut session, u64::MAX, 2, 0);
    assert_eq!(window.lines.last().unwrap().number, Some(300_999));
    assert_eq!(window.edition, 0);
}

/// Colours that were asked for before somebody chose another encoding are for other letters.
#[test]
fn colours_of_another_encoding_are_dropped() {
    let (_dir, _, mut session) = a_file(&"fn main() {}\n".repeat(50));
    let first = look(&mut session, 0, 0, 9);
    for late in [false, true] {
        session.paint("a.rs", &first, (0, 100), true);
        if late {
            session.choose(Some(Encoding::Utf16Le));
        }
        let now = look(&mut session, 0, 0, 9);
        assert_eq!(session.is_of_now(&first), !late);
        let end = Instant::now() + Duration::from_secs(20);
        let mut got = None;
        while session.waits() && got.is_none() {
            assert!(Instant::now() < end);
            got = session.poll_paint(Some(&now), true);
        }
        assert_eq!(got.is_some(), !late);
    }
}

/// Somebody goes through a folder on a slow drive. What nobody looks at any more doesn't take a thread when its turn comes.
#[test]
fn whats_left_behind_isnt_read_any_more() {
    let (_dir, _, mut session) = a_file("one");
    session.look(Look {
        at: 0,
        above: 0,
        below: 9,
        columns: 0,
    });
    let gone = Arc::clone(&session.gone);
    drop(session);
    assert!(gone.load(Ordering::Relaxed));
}

/// Another program changes a word and adds a line, and then the file looks as if it had only grown. What's on the screen is what's copied, or nothing.
#[test]
fn nobody_copies_a_word_that_isnt_on_the_screen() {
    let text = "line of text\n".repeat(2000);
    let (_dir, path, mut session) = a_file(&text);
    let window = look(&mut session, 13_000, 2, 9);
    let changed = text
        .clone()
        .replacen("line", "LINE", 1001)
        .replacen("LINE", "line", 1000)
        + "more\n";
    assert_eq!(&changed[13_000..13_004], "LINE");
    std::fs::write(&path, &changed).unwrap();
    session.copy(13_000, 13_012, window.encoding, Some(&window));
    assert_eq!(wait_copy(&mut session), Err(Trouble::Changing));
    session.forget_all();
    let window = look(&mut session, 13_000, 0, 1);
    assert_eq!(words(&window)[0], "LINE of text");
    session.copy(13_000, 13_012, window.encoding, Some(&window));
    assert_eq!(wait_copy(&mut session).unwrap(), "LINE of text");
    // A log that only grows is copied all the time.
    std::fs::write(&path, changed + "and more\n").unwrap();
    session.copy(13_000, 13_012, window.encoding, Some(&window));
    assert_eq!(wait_copy(&mut session).unwrap(), "LINE of text");
}

/// The file changes while it's on the screen, and somebody scrolls to rows without colours. It's read anew once, and not painted over and over.
#[test]
fn painting_an_old_file_asks_for_the_new_one() {
    let text = "fn main() {}\n".repeat(2000);
    let (_dir, path, mut session) = a_file(&text);
    let window = look(&mut session, 0, 0, 99);
    std::fs::write(&path, text.replacen("main", "MAIN", 1)).unwrap();
    session.paint("a.rs", &window, (0, 100), true);
    let end = Instant::now() + Duration::from_secs(20);
    while session.waits() {
        assert!(Instant::now() < end);
        // Without a window, too: a file that's gone has none, and the app mustn't go on asking.
        assert!(session.poll_paint(None, true).is_none());
    }
    assert!(
        !session.can_paint(),
        "not before there's something new to paint"
    );
    assert!(session.take_changed() && !session.take_changed());
    look(&mut session, 0, 0, 99);
    assert!(session.can_paint());
}

/// 80 rows of a line without end, with the count long past it: everything that's read for it stays within what one look may read.
#[test]
fn a_window_in_a_line_without_end_is_read() {
    let (_dir, _, mut session) = a_file(&"x".repeat(8 << 20));
    for at in [u64::MAX, 2 << 20, 0, 5 << 20] {
        let window = look(&mut session, at, 243, 324);
        assert!(window.lines.len() > 90);
        assert!(window
            .lines
            .iter()
            .all(|l| l.number.is_some() == l.row.begins));
    }
}

/// An archive's own word on one of its files isn't the system's: such an error carries a sentence, and one from the
/// system carries none. A file on a disk keeps the words it had.
#[test]
fn an_archives_word_on_its_file_isnt_the_systems() {
    use std::io::ErrorKind::{InvalidData, PermissionDenied, Unsupported};
    let archive = |kind| Trouble::of(&io::Error::new(kind, "what the archive says"));
    assert_eq!(archive(PermissionDenied), Trouble::Locked);
    assert_eq!(archive(Unsupported), Trouble::Packed);
    assert_eq!(archive(InvalidData), Trouble::Damaged);
    let system = |kind: io::ErrorKind| Trouble::of(&io::Error::from(kind));
    assert_eq!(system(PermissionDenied), Trouble::Forbidden);
    assert_eq!(system(Unsupported), Trouble::Failed);
    assert_eq!(system(InvalidData), Trouble::Failed);
    // "Permission denied", as the system says it of a file.
    assert_eq!(
        // By its number, as the system says it: 13 is another one on Windows.
        Trouble::of(&io::Error::from_raw_os_error(if cfg!(windows) {
            5
        } else {
            13
        })),
        Trouble::Forbidden
    );
}
