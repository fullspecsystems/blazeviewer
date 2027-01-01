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
    session.look(Look { at, above, below });
    wait(session).expect("rows")
}

fn words(window: &Window) -> Vec<String> {
    let text = |l: &Line| String::from_utf8(l.bytes.clone()).unwrap();
    window.lines.iter().map(text).collect()
}

fn a_file(text: &str) -> (tempfile::TempDir, PathBuf, Session) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, text).unwrap();
    let session = Session::new(path.clone(), Readers::default());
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
    let mut session = Session::new(files[0].clone(), readers);
    session.look(Look {
        at: 0,
        above: 0,
        below: 50,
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
    let mut session = Session::new(path.into(), Readers::default());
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
