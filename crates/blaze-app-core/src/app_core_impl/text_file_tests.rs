use super::super::test_support::{clipboard_text_effects, test_core};
use super::*;
use crate::contract::{CoreEvent, Modifiers};
use crate::settings::AsFits;
use crate::text_file::{force, Forced};

pub(in crate::app_core_impl) struct Bench {
    pub core: AppCore,
    _on: Forced,
    dir: tempfile::TempDir,
}

/// These files in a folder, with the first one on the screen.
pub(in crate::app_core_impl) fn files(files: &[(&str, &str)]) -> Bench {
    let bytes: Vec<_> = files.iter().map(|(n, t)| (*n, t.as_bytes())).collect();
    byte_files(&bytes)
}

pub(in crate::app_core_impl) fn byte_files(files: &[(&str, &[u8])]) -> Bench {
    let on = force(true);
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<_> = files.iter().map(|(n, _)| dir.path().join(n)).collect();
    for (path, (_, text)) in paths.iter().zip(files) {
        std::fs::write(path, text).unwrap();
    }
    let mut core = test_core();
    core.native_toast = true;
    core.draws_text_pages();
    core.source = Arc::new(FsSource::new(paths));
    core.playlist = Playlist::new(files.len(), 0);
    core.text_resize(10.0, 60);
    core.mark_resolved(0);
    let mut bench = Bench { core, _on: on, dir };
    bench.settle();
    bench
}

fn numbered(lines: usize) -> String {
    (1..=lines).map(|n| format!("line {n}\n")).collect()
}

impl Bench {
    pub fn folder(&self) -> &std::path::Path {
        self.dir.path()
    }

    pub fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let now = Instant::now();
            self.core.now = now;
            if self.core.tick_text_file(now).is_none() {
                return;
            }
            assert!(now < end);
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    pub fn key(&mut self, key: BlazeKey) {
        let mods = Modifiers::NONE;
        self.core.handle(CoreEvent::KeyDown {
            key,
            mods,
            repeat: false,
        });
        self.core.handle(CoreEvent::KeyUp { key });
        self.settle();
    }

    pub fn texts(&self) -> Vec<String> {
        let frame = self.core.text_frame().expect("a text");
        frame.lines.into_iter().map(|l| l.text).collect()
    }

    pub fn details(&self) -> Vec<(String, String)> {
        let pair = |row| match row {
            DetailRow::Pair { label, value } => Some((label, value)),
            _ => None,
        };
        let item = self.core.displayed_item.unwrap();
        self.core
            .text_rows(item)
            .into_iter()
            .filter_map(pair)
            .collect()
    }
}

#[test]
fn a_text_file_opens_when_its_on_the_screen() {
    let mut b = files(&[
        ("notes.txt", "one\r\ntwo\r\n"),
        ("main.rs", "fn main() {}\n"),
    ]);
    assert!(b.core.text_presented());
    assert_eq!(b.texts(), ["one", "two"]);
    let rows = |r: &[(&str, &str)]| {
        r.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect::<Vec<_>>()
    };
    let want = [
        ("File Size", "10 bytes"),
        ("Encoding", "UTF-8"),
        ("Lines", "2"),
        ("Line Endings", "CRLF"),
    ];
    assert_eq!(b.details(), rows(&want));
    let seq = b.core.text_seq();
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(b.texts(), ["fn main() {}"]);
    assert!(b.core.text_seq() > seq);
}

#[test]
fn without_the_switch_theres_no_text() {
    let b = files(&[("notes.txt", "one")]);
    let _off = force(false);
    assert!(!b.core.text_presented());
}

#[test]
fn keys_scroll_the_text_and_leave_the_folder_alone() {
    let mut b = files(&[("a.txt", &numbered(500)), ("b.txt", "b")]);
    for (key, first) in [
        (BlazeKey::ArrowDown, "line 2"),
        (BlazeKey::PageDown, "line 10"),
        (BlazeKey::ArrowUp, "line 9"),
        (BlazeKey::End, "line 491"),
        (BlazeKey::PageUp, "line 483"),
        (BlazeKey::Home, "line 1"),
    ] {
        b.key(key);
        assert_eq!(b.texts()[0], first, "{key:?}");
        assert_eq!(b.core.playlist.current(), Some(0));
    }
}

/// Whoever comes back to a file finds it where they left it.
#[test]
fn a_file_keeps_its_place() {
    let mut b = files(&[("a.txt", &numbered(50_000)), ("b.txt", "b")]);
    b.core.text_scroll_to(0.5);
    b.settle();
    let here = b.texts();
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(b.texts(), ["b"]);
    b.core.mark_resolved(0);
    b.settle();
    assert_eq!(b.texts(), here);
    // Another folder has other files.
    b.core.content_gen += 1;
    b.settle();
    assert_eq!(b.texts()[0], "line 1");
}

#[test]
fn copy_means_the_selected_text_and_without_any_the_file() {
    let mut b = files(&[("a.txt", "one\n\ttwo\nthree\n")]);
    assert!(!b.core.text_command(Action::Copy), "nothing selected");
    let lines = b.core.text_frame().unwrap().lines;
    b.core.text_press(&lines[0], 1, 1, false);
    b.core.text_drag(&lines[1], 6);
    b.core.dispatch_action(Action::Copy);
    b.settle();
    let copied = clipboard_text_effects(&b.core);
    assert_eq!(
        copied,
        [("ne\n\ttw".to_string(), Some("Copied text".to_string()))]
    );
    b.core.effects.clear();
    b.core.dispatch_action(Action::SelectAll);
    b.core.dispatch_action(Action::Copy);
    b.settle();
    assert_eq!(clipboard_text_effects(&b.core)[0].0, "one\n\ttwo\nthree\n");
    b.core.dispatch_action(Action::DeselectAll);
    assert!(!b.core.text_has_selection());
}

/// A text somebody copies after they've gone on isn't put over something newer.
#[test]
fn a_copy_of_a_file_thats_closed_never_comes() {
    let mut b = files(&[("a.txt", "one"), ("b.txt", "two")]);
    b.core.dispatch_action(Action::SelectAll);
    b.core.dispatch_action(Action::Copy);
    b.core.mark_resolved(1);
    b.settle();
    assert!(clipboard_text_effects(&b.core).is_empty());
}

#[test]
fn line_numbers_are_on_except_for_short_documents() {
    let mut b = files(&[
        ("short.txt", &numbered(99)),
        ("long.md", &numbered(100)),
        ("a.rs", "fn a() {}"),
        ("b.json", "{}"),
    ]);
    for (item, margin) in [(0, 0), (1, 6), (2, 5), (3, 5)] {
        b.core.mark_resolved(item);
        b.settle();
        assert_eq!(b.core.text_margin(), margin, "{item}");
        let numbered = b.core.text_frame().unwrap().lines[0].number.is_some();
        assert_eq!(numbered, margin > 0, "{item}");
    }
    b.core.settings.text_line_numbers = AsFits::Never;
    b.core.text_settings_changed();
    assert_eq!(b.core.text_margin(), 0);
}

#[test]
fn documents_wrap_and_code_doesnt() {
    let long = "word ".repeat(40);
    let mut b = files(&[("a.txt", &long), ("a.rs", &long)]);
    assert!(b.texts().len() > 1 && b.core.text_wraps());
    b.core.text_resize(10.0, 500);
    b.settle();
    assert!(
        b.texts()[0].trim_end().len() <= MEASURE as usize,
        "never wider than this"
    );
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(b.texts(), [long.as_str()]);
    b.core.settings.text_wrap = AsFits::Always;
    b.core.text_settings_changed();
    b.settle();
    assert!(!b.texts()[0].is_empty() && b.texts().len() == 1);
}

#[test]
fn zoom_changes_the_texts_size() {
    let mut b = files(&[("a.txt", "one")]);
    b.core.dispatch_action(Action::ZoomIn);
    b.core.dispatch_action(Action::ZoomIn);
    assert_eq!(b.core.settings.text_size, 15.0);
    b.core.dispatch_action(Action::ScaleFit);
    assert_eq!(b.core.settings.text_size, SIZE);
    for _ in 0..50 {
        b.core.dispatch_action(Action::ZoomOut);
    }
    assert_eq!(b.core.settings.text_size, 8.0);
    assert_eq!(b.core.view.zoom, 1.0, "the photo's zoom is left alone");
}

#[test]
fn what_cant_be_shown_says_why() {
    let b = files(&[("a.txt", "nothing\0but\0zeros\0")]);
    assert!(b.core.text_frame().is_none());
    assert_eq!(b.core.text_trouble().unwrap().0, "This isn't a text file");
    // Somebody knows better.
    let mut b = b;
    b.core.choose_text_encoding(Some(Encoding::Windows1252));
    b.settle();
    assert_eq!(b.texts(), ["nothing␀but␀zeros␀"]);
    assert_eq!(b.core.text_encoding(), Some((Encoding::Windows1252, true)));
    std::fs::remove_file(b.dir.path().join("a.txt")).unwrap();
    b.core.choose_text_encoding(None);
    b.settle();
    assert_eq!(
        b.core.text_trouble().unwrap().0,
        "This file isn't there anymore"
    );
}

/// A text that its archive can't hand over says why in the archive's own terms. In the test Mac a locked page of a
/// StuffIt archive read "The system doesn't allow it.", and one packed in a way that isn't read would have said "The
/// drive reported an error." (Fabio, 2027-01-02): the words went by the kind of the error alone.
#[test]
fn what_an_archive_cant_hand_over_says_why() {
    const LOCKED: &[u8] =
        include_bytes!("../../../blaze-source/tests/fixtures/stuffit/says-locked.sit");
    const PACKED: &[u8] =
        include_bytes!("../../../blaze-source/tests/fixtures/stuffit/method-9.sit");
    const DAMAGED: &[u8] =
        include_bytes!("../../../blaze-source/tests/fixtures/stuffit/wrong-checksum.sit");
    for (archive, says) in [
        (LOCKED, "This file is locked with a password"),
        (
            PACKED,
            "This file is packed in a way that Blaze doesn't read",
        ),
        (DAMAGED, "This file is damaged in its archive"),
    ] {
        let on = force(true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Notebook.sit");
        std::fs::write(&path, archive).unwrap();
        let opened = crate::scan::open_archive(&path, None).expect("it opens, with one page");
        assert_eq!(opened.source.len(), 1);
        let mut core = test_core();
        core.native_toast = true;
        core.draws_text_pages();
        core.source = opened.source;
        core.playlist = Playlist::new(1, 0);
        core.text_resize(10.0, 60);
        core.mark_resolved(0);
        let mut bench = Bench { core, _on: on, dir };
        bench.settle();
        assert!(bench.core.text_frame().is_none());
        assert_eq!(bench.core.text_trouble().map(|words| words.0), Some(says));
    }
}

/// Viewing leaves nothing behind (privacy): no file in the folder, and no settings saved for it.
#[test]
fn viewing_a_text_file_writes_nothing_to_disk() {
    let mut b = files(&[("a.txt", &numbered(5000))]);
    b.key(BlazeKey::End);
    b.core.dispatch_action(Action::SelectAll);
    b.core.dispatch_action(Action::Copy);
    b.settle();
    let left: Vec<_> = std::fs::read_dir(b.dir.path()).unwrap().collect();
    assert_eq!(left.len(), 1);
    assert!(b.core.settings == crate::settings::Settings::default());
}

#[test]
fn a_slideshow_passes_over_text() {
    let on = force(true);
    let mut core = test_core();
    core.source = super::super::test_support::photos_named(&["a.jpg", "b.txt", "c.rs", "d.jpg"]);
    core.playlist = Playlist::new(4, 0).with_cursor(1);
    core.pass_over_songs(Nav::Forward, None);
    assert_eq!(core.playlist.current(), Some(3));
    drop(on);
}

#[test]
fn code_gets_its_colours_and_a_note_doesnt() {
    let mut b = files(&[
        ("a.rs", "fn main() {}\n// done\n"),
        ("a.txt", "fn main() {}\n"),
    ]);
    let spans = |b: &Bench| {
        b.core
            .text_frame()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.spans.clone())
            .collect::<Vec<_>>()
    };
    let before = spans(&b);
    assert!(before.iter().all(|s| !s.is_empty()), "{before:?}");
    // The other theme has other colours for the same words.
    b.core.hud_dark = !b.core.hud_dark;
    b.settle();
    let after = spans(&b);
    assert_eq!(after[0].len(), before[0].len());
    assert!(after[0][0].colour != before[0][0].colour);
    b.core.mark_resolved(1);
    b.settle();
    assert!(spans(&b)[0].is_empty());
}

/// The colours go on with the text while somebody scrolls, and each row is painted once.
#[test]
fn colours_follow_the_scrolling() {
    let text: String = (0..3000)
        .map(|n| format!("let x{n} = {n}; // number {n}\n"))
        .collect();
    let mut b = files(&[("a.rs", &text)]);
    for part in [0.3, 0.9, 0.1] {
        b.core.text_scroll_to(part);
        b.settle();
        let frame = b.core.text_frame().unwrap();
        assert!(frame.lines.iter().all(|l| l.spans.len() > 3), "{part}");
        assert!(frame
            .lines
            .iter()
            .all(|l| l.spans.iter().all(|s| s.to as usize <= l.text.len())));
    }
}

/// Nothing of a text is recognized, asked about, turned or exported, and nothing is sent for it.
#[test]
fn commands_for_pictures_leave_a_text_alone() {
    let mut b = files(&[("a.txt", "one")]);
    assert!(b.core.no_picture().is_some());
    for action in [Action::AskImage, Action::CopyImageText, Action::RotateCw] {
        b.core.dispatch_action(action);
        assert!(
            b.core.describe_scan.is_none() && b.core.rotations.is_empty(),
            "{action:?}"
        );
        // In a message, or in the tab that it opens.
        let said = b.core.toast_native.is_some() || b.core.panels.inspector.is_some();
        assert!(said, "{action:?} says why");
        b.core.toast_native = None;
    }
    assert!(!b.core.can_export());
}

#[test]
fn finding_goes_to_the_nearest_one_and_on_from_there() {
    let text: String = (0..30_000)
        .map(|n| {
            if n % 10_000 == 5_000 {
                format!("here is a Needle {n}\n")
            } else {
                format!("line {n}\n")
            }
        })
        .collect();
    let mut b = files(&[("a.log", &text)]);
    b.core.text_scroll_to(0.4);
    b.settle();
    b.core.text_find("needle");
    b.settle();
    let on_screen = |b: &Bench| {
        let frame = b.core.text_frame().unwrap();
        let line = frame
            .lines
            .into_iter()
            .find(|l| l.selected.is_some())
            .expect("it's on the screen");
        let (from, to) = line.selected.unwrap();
        assert_eq!(&line.text[from as usize..to as usize], "Needle");
        assert_eq!(line.found, [(from, to)]);
        line.text
    };
    assert_eq!(on_screen(&b), "here is a Needle 15000");
    let search = b.core.text_search().unwrap();
    assert_eq!(
        (search.at, search.count, search.done, search.covered),
        (2, 3, true, 1.0)
    );
    for (back, line, at) in [
        (false, 25_000, 3),
        (false, 5_000, 1),
        (true, 25_000, 3),
        (true, 15_000, 2),
    ] {
        b.core.text_find_next(back);
        b.settle();
        assert_eq!(on_screen(&b), format!("here is a Needle {line}"));
        assert_eq!(b.core.text_search().unwrap().at, at);
    }
    // What isn't there, and letters that the file can't have.
    b.core.text_find("needles");
    b.settle();
    assert_eq!(
        b.core.text_search().map(|s| (s.count, s.done)),
        Some((0, true))
    );
    b.core.text_find("");
    assert!(b.core.text_search().is_none());
    assert!(b
        .core
        .text_frame()
        .unwrap()
        .lines
        .iter()
        .all(|l| l.found.is_empty()));
}

/// The menu's switches are for now, and for the kind of text that's on the screen.
#[test]
fn wrapping_and_line_numbers_can_be_switched_for_now() {
    let long = "word ".repeat(100);
    let mut b = files(&[("a.txt", &long), ("b.rs", &long)]);
    assert!(b.core.text_wraps() && !b.core.text_has_numbers());
    b.core.toggle_text_wrap();
    b.core.toggle_text_numbers();
    b.settle();
    assert!(!b.core.text_wraps() && b.core.text_margin() > 0);
    assert_eq!(b.core.text_frame().unwrap().lines.len(), 1);
    assert_eq!(
        b.core.settings.text_wrap,
        AsFits::Automatic,
        "the settings stay"
    );
    b.core.mark_resolved(1);
    b.settle();
    assert!(
        !b.core.text_wraps() && b.core.text_has_numbers(),
        "code goes its own way"
    );
    b.core.toggle_text_wrap();
    b.settle();
    assert!(b.core.text_frame().unwrap().lines.len() > 1);
    let settings = &b.core.settings;
    let chosen = TextSettings {
        font: String::new(),
        size: settings.text_size,
        line_numbers: settings.text_line_numbers,
        wrap: AsFits::Never,
        ligatures: true,
    };
    b.core.set_text_settings(chosen);
    assert!(!b.core.text_wraps(), "what's set counts again");
}

#[test]
fn a_page_goes_to_the_browser_from_a_disk() {
    let b = files(&[("page.HTML", "<p>"), ("a.txt", "")]);
    assert!(b
        .core
        .text_for_a_browser()
        .is_some_and(|p| p.ends_with("page.HTML")));
    let b = files(&[("a.txt", "")]);
    assert_eq!(b.core.text_for_a_browser(), None);
}

/// Another encoding can be tried, and Automatic is what the file itself says once more.
#[test]
fn an_encoding_can_be_chosen_and_given_up() {
    let mut b = files(&[("a.txt", "Größe")]);
    let first = b.texts();
    b.core.choose_text_encoding(Some(Encoding::Windows1252));
    b.settle();
    assert_eq!(b.texts(), ["GrÃ¶ÃŸe"]);
    b.core.choose_text_encoding(None);
    b.settle();
    assert_eq!(b.texts(), first);
    assert_eq!(b.core.text_encoding(), Some((Encoding::Utf8, false)));
}

/// Files of the DOS days have their own font, 80 columns in the middle and no wrapping, or their pictures of letters break.
#[test]
fn a_file_from_dos_looks_like_one() {
    let art = [&[0xDB; 90][..], b"\r\n\xB0\xB1\xB2 hi\r\n"].concat();
    let b = byte_files(&[("a.nfo", &art)]);
    assert!(b.core.text_is_dos() && !b.core.text_wraps());
    assert_eq!((b.core.text_measure(), b.core.text_margin()), (80, 0));
    assert_eq!(b.texts()[1], "░▒▓ hi");
    assert!(
        byte_files(&[("READ.ME", &art)]).core.text_is_dos(),
        "by its letters"
    );
    assert!(files(&[("file_id.diz", "plain words")]).core.text_is_dos());
    for (name, text) in [
        ("film.nfo", "\u{feff}<?xml version=\"1.0\"?>"),
        ("a.txt", "words"),
        ("a.asc", "-----BEGIN PGP"),
    ] {
        let b = files(&[(name, text)]);
        assert!(!b.core.text_is_dos(), "{name}");
    }
}

/// How long a key waits for a text, and a step of scrolling for its lines. To be read, in an optimized build:
/// `cargo test --release -p blaze-app-core --lib -- --ignored --nocapture how_fast_a_text_is`
#[test]
#[ignore = "a measurement"]
fn how_fast_a_text_is() {
    let said = |name: &str, mut all: Vec<Duration>| {
        all.sort();
        let at = |part: f64| all[((all.len() - 1) as f64 * part) as usize].as_secs_f64() * 1e3;
        let (n, [half, most, nearly]) = (all.len(), [0.5, 0.95, 0.99].map(at));
        println!("{name}: {n} times, p50 {half:.2} ms, p95 {most:.2} ms, p99 {nearly:.2} ms");
    };
    let code = include_str!("text_file.rs").repeat(3);
    let all: Vec<(String, String)> = (0..300)
        .map(|n| (format!("{n:03}.rs"), format!("// {n}\n{code}")))
        .collect();
    let all: Vec<(&str, &str)> = all.iter().map(|(n, t)| (&**n, &**t)).collect();
    let mut b = files(&all);
    let mut lands = Vec::new();
    for item in 1..300 {
        let began = Instant::now();
        b.core.mark_resolved(item);
        loop {
            b.core.now = Instant::now();
            b.core.tick_text_file(b.core.now);
            if b.core.text_frame().is_some_and(|f| !f.lines.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        lands.push(began.elapsed());
    }
    said("from a key to the first lines, cold", lands);
    let long = code.repeat(60);
    let mut b = files(&[("long.rs", &long)]);
    b.core.text_resize(60.0, 160);
    b.settle();
    let mut steps = Vec::new();
    for n in 0..20_000u32 {
        let began = Instant::now();
        b.core.now = began;
        b.core.text_scroll(if n % 4000 < 2000 { 3.0 } else { -3.0 });
        b.core.tick_text_file(began);
        assert!(!b.core.text_frame().unwrap().lines.is_empty());
        steps.push(began.elapsed());
    }
    let size = long.len() as f64 / 1e6;
    said(&format!("a step of scrolling in {size:.0} MB"), steps);
}

/// What somebody looks for goes on in another encoding, with its places there.
#[test]
fn another_encoding_looks_for_the_same_words_again() {
    let mut b = files(&[("a.txt", "ää one\nää one")]);
    b.core.text_find("one");
    b.settle();
    assert_eq!(b.core.text_search().map(|s| s.count), Some(2));
    b.core.choose_text_encoding(Some(Encoding::Utf16Le));
    b.settle();
    assert_eq!(
        b.core.text_search().map(|s| s.count),
        Some(0),
        "there's no such word"
    );
    b.core.choose_text_encoding(None);
    b.settle();
    let search = b.core.text_search().unwrap();
    assert_eq!((search.at, search.count), (1, 2));
    let frame = b.core.text_frame().unwrap();
    assert!(frame.lines.iter().all(|l| l.found.len() == 1));
}

/// Somebody chooses another encoding and changes what they look for before the file is read again. The newest words count, or none.
#[test]
fn what_is_typed_during_another_encoding_counts() {
    for (typed, count) in [("", None), ("two", Some(1))] {
        let mut b = files(&[("a.txt", "one one\ntwo")]);
        b.core.text_find("one");
        b.settle();
        b.core.choose_text_encoding(Some(Encoding::Windows1252));
        b.core.text_find(typed);
        b.settle();
        assert_eq!(b.core.text_search().map(|s| s.count), count, "{typed:?}");
    }
}

/// A path that was copied after a text stays on the clipboard, however long the text takes.
#[test]
fn a_late_copy_doesnt_replace_a_newer_one() {
    let mut b = files(&[("a.txt", &numbered(100))]);
    b.core.dispatch_action(Action::SelectAll);
    b.core.dispatch_action(Action::Copy);
    b.core.dispatch_action(Action::CopyPath);
    b.core.effects.clear();
    std::thread::sleep(Duration::from_millis(50));
    b.settle();
    assert!(clipboard_text_effects(&b.core).is_empty());
}

/// From deep in a line of three megabytes the lines after it are still known by their numbers, and nothing is read over and over for it.
#[test]
fn a_line_after_a_very_long_one_has_its_number() {
    let text = "x".repeat(3 << 20) + "\nend\nof it\n";
    let mut b = files(&[("a.log", &text)]);
    b.key(BlazeKey::End);
    let frame = b.core.text_frame().unwrap();
    let ends: Vec<_> = frame
        .lines
        .iter()
        .rev()
        .take(2)
        .map(|l| (l.text.as_str(), l.number))
        .collect();
    assert_eq!(ends, [("of it", Some(3)), ("end", Some(2))]);
}

/// A window with room for many lines of a file that's one line of megabytes.
#[test]
fn a_huge_line_can_be_read_in_a_tall_window() {
    let text = "{\"a\": 1}, ".repeat(3 << 20 >> 3);
    let mut b = files(&[("a.log", &text)]);
    b.core.toggle_text_wrap();
    b.core.text_resize(90.0, 200);
    b.settle();
    b.core.text_scroll_to(0.5);
    b.settle();
    assert_eq!(b.core.text_trouble(), None);
    assert!(b.core.text_frame().unwrap().lines.len() >= 90);
}

/// The keys that Windows' programs have for the ends of a text and for its usual size.
#[test]
fn control_goes_to_the_ends_and_back_to_the_usual_size() {
    let mut b = files(&[("a.log", &numbered(900))]);
    let press = |b: &mut Bench, key| {
        let seen = b.core.text_key(key, Modifiers::CTRL, false);
        b.settle();
        seen
    };
    assert!(press(&mut b, BlazeKey::End));
    assert_eq!(b.texts().last().map(String::as_str), Some("line 900"));
    assert!(press(&mut b, BlazeKey::Home));
    assert_eq!(b.texts()[0], "line 1");
    assert!(
        !press(&mut b, BlazeKey::ArrowDown),
        "that one is somebody else's"
    );
    b.core.persist_prefs = false;
    let usual = b.core.settings.text_size;
    b.core.dispatch_action(Action::ZoomIn);
    assert!(b.core.settings.text_size > usual);
    b.core.dispatch_action(Action::ToggleOriginal);
    assert_eq!(b.core.settings.text_size, usual);
}

/// A screen reader goes on past the last line on the screen. The lines there are the same ones that come with the next frames.
#[test]
fn a_screen_reader_gets_the_lines_around() {
    let mut b = files(&[("a.log", &numbered(900))]);
    b.core.text_scroll(100.0);
    b.settle();
    let frame = b.core.text_frame().unwrap();
    let (all, before) = b.core.text_lines_around(20).unwrap();
    assert_eq!((before, all.len()), (20, frame.lines.len() + 40));
    let text = |l: &Drawn| l.text.clone();
    let on_screen: Vec<_> = all[before..before + frame.lines.len()]
        .iter()
        .map(text)
        .collect();
    assert_eq!(on_screen, frame.lines.iter().map(text).collect::<Vec<_>>());
    let number = |l: &Drawn| -> u32 { l.text["line ".len()..].parse().unwrap() };
    let first = number(&frame.lines[0]);
    let all: Vec<u32> = all.iter().map(number).collect();
    assert_eq!(
        all,
        (first - 20..first + frame.lines.len() as u32 + 20).collect::<Vec<_>>()
    );
    b.core.text_scroll_to(0.0);
    b.settle();
    let (all, before) = b.core.text_lines_around(20).unwrap();
    assert_eq!((before, &*all[0].text), (0, "line 1"));
    // However many somebody wants, only those that are loaded.
    let (all, _) = b.core.text_lines_around(100_000).unwrap();
    assert!(all.len() < 900, "{}", all.len());
}

/// Somebody chooses another background for photos while a text is open. The text gets it at once.
#[test]
fn a_text_follows_the_background_of_photos() {
    let mut b = files(&[("a.txt", "one")]);
    let paper = || crate::text_file::theme::page(true).background;
    b.core.refresh_theme();
    let (before, seq) = (paper(), b.core.text_seq());
    b.core.refresh_theme();
    assert_eq!(
        (paper(), b.core.text_seq()),
        (before, seq),
        "nothing changed"
    );
    b.core.settings.letterbox = [0, 0, 40];
    b.core.refresh_theme();
    assert_eq!(paper(), 0x0000_28FF);
    assert!(b.core.text_seq() > seq);
}

/// Ninety-nine thousand texts between two photos. A slideshow goes past all of them at once. It was 58 ms on the Studio, once between two slides.
///
/// Ten times as many take about ten times as long, and that's what is checked: a limit in seconds failed three times in a night, each time because other tests had the computer
/// (2027-01-02).
#[test]
fn a_slideshow_goes_past_a_hundred_thousand_texts() {
    let _on = crate::text_file::force(true);
    let goes_past = |texts: usize| {
        let mut core = test_core();
        let names = (0..texts).map(|n| format!("/trip/m{n:05}.txt"));
        let all = std::iter::once("/trip/a.jpg".to_string()).chain(names);
        let all = all.chain(["/trip/z.jpg".to_string()]).map(PathBuf::from);
        let deck = Arc::new(FsSource::new(all.collect()));
        core.install_playlist(deck, "/trip".into(), None, false, 0, false);
        let began = Instant::now();
        core.move_playlist(Nav::Forward);
        core.pass_over_songs(Nav::Forward, Some(0));
        let took = began.elapsed();
        assert_eq!(core.playlist.current(), Some(texts + 1));
        took
    };
    let best_of_three = |texts| (0..3).map(|_| goes_past(texts)).min().unwrap();
    let (few, many) = (best_of_three(9_900), best_of_three(99_000));
    assert!(many < few * 50, "{few:?} and {many:?}");
}

/// Somebody holds the key down through a folder whose texts are only in the cloud. Each would be downloaded on the way. The one they stop at is read.
#[test]
fn a_text_in_the_cloud_is_read_when_somebody_stops_at_it() {
    let _on = crate::text_file::force(true);
    let dir = tempfile::tempdir().unwrap();
    let cloud = dir.path().join(crate::browse_counts::TEST_CLOUD);
    std::fs::create_dir(&cloud).unwrap();
    let paths = [
        cloud.join("a.txt"),
        dir.path().join("here.txt"),
        cloud.join("b.txt"),
    ];
    paths
        .iter()
        .for_each(|p| std::fs::write(p, "words").unwrap());
    let mut core = test_core();
    core.source = Arc::new(FsSource::new(paths.to_vec()));
    core.playlist = Playlist::new(3, 0);
    core.draws_text_pages();
    core.text_resize(10.0, 60);
    let shows = |core: &mut AppCore, time: u64| {
        let end = Instant::now() + Duration::from_millis(time);
        loop {
            core.now = Instant::now();
            core.tick_text_file(core.now);
            let there = core.text_frame().is_some_and(|f| !f.lines.is_empty());
            if there || Instant::now() > end {
                return there;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    core.pointer_nav = Some(Action::Next);
    core.mark_resolved(0);
    assert!(!shows(&mut core, 150), "they only go past it");
    core.mark_resolved(1);
    assert!(shows(&mut core, 20_000), "one that's here shows on the way");
    core.mark_resolved(2);
    assert!(!shows(&mut core, 150));
    core.pointer_nav = None;
    assert!(shows(&mut core, 20_000), "they've stopped");
}

/// A DOS text and a document are switched apart, and another size in Settings leaves what the menu has switched.
#[test]
fn the_menus_wrapping_is_for_one_kind_until_settings_say_otherwise() {
    let mut b = files(&[("a.nfo", "greets"), ("b.txt", "words")]);
    let show = |b: &mut Bench, item: usize| {
        b.core.displayed_item = Some(item);
        b.settle();
        b.core.text_wraps()
    };
    assert!(!show(&mut b, 0) && b.core.text_is_dos());
    b.core.toggle_text_wrap();
    assert!(b.core.text_wraps(), "the one it was for");
    assert!(show(&mut b, 1), "as before");
    b.core.toggle_text_wrap();
    assert!(
        !b.core.text_wraps() && show(&mut b, 0),
        "and not the other one"
    );
    let chosen = |b: &Bench, size, wrap| {
        let s = &b.core.settings;
        TextSettings {
            font: s.text_font.clone(),
            size,
            line_numbers: s.text_line_numbers,
            wrap,
            ligatures: s.text_ligatures,
        }
    };
    let bigger = chosen(&b, 20.0, b.core.settings.text_wrap);
    b.core.set_text_settings(bigger);
    assert!(b.core.text_wraps() && !show(&mut b, 1));
    let always = chosen(&b, 20.0, AsFits::Always);
    b.core.set_text_settings(always);
    assert!(b.core.text_wraps() && show(&mut b, 0));
}

/// Somebody picks a photo's caption in the list. It's there, and when they go on, Next and Previous go past it as past every other, however they've left it.
/// A text of its own keeps its place.
#[test]
fn a_caption_has_no_turn_once_somebody_has_left_it() {
    let _on = crate::text_file::force(true);
    for (picked, comes_back) in [("7.txt", false), ("7.jpg.txt", false), ("notes.txt", true)] {
        for how in ["a key", "a click", "read again"] {
            let dir = tempfile::tempdir().unwrap();
            let mut names = ["6.jpg", "7.jpg", "8.jpg", picked];
            names.sort();
            let paths: Vec<PathBuf> = names.iter().map(|n| dir.path().join(n)).collect();
            paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
            let at = |name: &str| names.iter().position(|n| *n == name).unwrap();
            let mut core = test_core();
            let open = |core: &mut AppCore, start: usize| {
                let (root, files) = (dir.path().to_path_buf(), FsSource::new(paths.clone()));
                let root = (root.clone(), Some(root));
                core.install_playlist(Arc::new(files), root.0, root.1, false, start, false);
            };
            open(&mut core, at(picked));
            assert_eq!(core.playlist.current(), Some(at(picked)));
            match how {
                "a click" => core.thumb_jump(at("8.jpg")),
                "read again" => open(&mut core, at("8.jpg")),
                _ => {}
            }
            for nav in [Nav::Backward, Nav::Forward] {
                let mut came = Vec::new();
                for _ in 0..8 {
                    core.mark_resolved(core.playlist.current().unwrap());
                    core.advance(nav);
                    came.push(names[core.playlist.current().unwrap()]);
                }
                assert_eq!(came.contains(&picked), comes_back, "{how}: {came:?}");
                let photos = ["6.jpg", "7.jpg", "8.jpg"];
                assert!(photos.iter().all(|n| came.contains(n)), "{how}: {came:?}");
            }
        }
    }
}

/// Every text begins at the left edge, as in an editor. Only the text of a DOS screen has its 80 columns in the middle (the owner, 2027-01-01).
#[test]
fn a_text_begins_at_the_left_edge() {
    for name in ["a.txt", "README", "letter.text", "a.rs", "a.json", "a.log"] {
        let b = files(&[(name, "some words")]);
        assert_eq!(b.core.text_measure(), 0, "{name}");
    }
    let mut b = files(&[("page.md", "# A page\n\nwords")]);
    b.core
        .show_side(crate::app_core_impl::text_forms::Side::Source);
    b.settle();
    assert_eq!(b.core.text_measure(), 0, "the source of a page");
    assert_eq!(files(&[("a.nfo", "words")]).core.text_measure(), DOS);
}

/// A line that's wrapped goes on below, and nothing of it is at the right. It was counted as a whole, and the text scrolled far into an empty room (the owner,
/// 2027-01-01).
#[test]
fn wrapped_text_has_nothing_at_the_right() {
    let long = "word ".repeat(60);
    for name in ["a.txt", "a.rs"] {
        let mut b = files(&[(name, &long)]);
        let wide = |b: &Bench| b.core.text_frame().unwrap().widest;
        if !b.core.text_wraps() {
            assert_eq!(
                wide(&b),
                300,
                "{name}: not wrapped, it goes on at the right"
            );
            b.core.toggle_text_wrap();
            b.settle();
        }
        assert!(b.core.text_wraps() && b.texts().len() > 1, "{name}");
        assert_eq!(wide(&b), 0, "{name}");
    }
}

/// A model that says what it was asked.
#[derive(Default)]
struct Reader {
    asked: std::sync::Mutex<Vec<(String, String)>>,
}

impl crate::describe::HostDescriber for Reader {
    fn availability(&self) -> Result<(), String> {
        Ok(())
    }

    fn describe(
        &self,
        about: crate::describe::About,
        prompt: &str,
        _: u32,
    ) -> Result<String, crate::describe::DescribeError> {
        let crate::describe::About::Text(text) = about else {
            return Ok("A drawing.".into());
        };
        self.asked
            .lock()
            .unwrap()
            .push((prompt.into(), text.into()));
        Ok("It's about ferries.".into())
    }
}

fn with_reader(texts: &[(&str, &str)]) -> (Bench, Arc<Reader>) {
    let mut b = files(texts);
    let reader = Arc::new(Reader::default());
    b.core.host_describer = Some(reader.clone());
    b.core.native_inspector = true;
    (b, reader)
}

/// Until there's an answer, or nobody is asked.
fn until_said(b: &mut Bench) -> crate::panels::DescribePanel {
    use crate::panels::DescribeBody;
    for _ in 0..1000 {
        b.core.poll_describe_scan();
        b.core.tick_tools(false);
        b.settle();
        let panel = b.core.describe_panel();
        if !matches!(panel.body, DescribeBody::Busy(_)) && b.core.describe_scan.is_none() {
            return panel;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("no answer");
}

/// D on a text asks for a summary, and the panel says whose words they are (task #450).
#[test]
fn a_text_is_summarized_when_somebody_asks() {
    use crate::panels::{DescribeBody, DescribePanel};
    let long = "The ferry leaves at nine and comes back in the evening. ".repeat(20);
    let huge = "The ferry leaves at nine and comes back in the evening.\n".repeat(20_000);
    let (mut b, reader) =
        with_reader(&[("ferry.txt", &long), ("all.log", &huge), ("a.txt", "one")]);
    let ready = DescribeBody::Ready("It's about ferries.".into());
    b.core.dispatch_action(Action::DescribeImage);
    let panel = until_said(&mut b);
    assert_eq!(
        (panel.title, panel.asks, &panel.body),
        (DescribePanel::SUMMARY, false, &ready)
    );
    let asked = || reader.asked.lock().unwrap().clone();
    assert_eq!(asked().len(), 1);
    assert!(asked()[0].0.contains("ferry.txt") && !asked()[0].1.contains("ferry.txt"));
    assert_eq!(asked()[0].1, long.trim());

    // Of a large one it's the beginning, and the panel says so.
    b.core.displayed_item = Some(1);
    b.core.mark_resolved(1);
    b.settle();
    let offer = DescribeBody::Idle(crate::panels::Offer {
        label: "Summarize",
        key: "D".into(),
        action: Action::DescribeImage,
    });
    assert_eq!(
        b.core.describe_panel().body,
        offer,
        "nothing begins by itself"
    );
    b.core.dispatch_action(Action::DescribeImage);
    let panel = until_said(&mut b);
    assert_eq!(
        (panel.title, &panel.body),
        (DescribePanel::OF_THE_BEGINNING, &ready)
    );
    assert!(asked()[1].1.chars().count() <= crate::summary::LETTERS);
    assert!(asked()[1].0.contains("only the beginning"));

    // A short one is sent to nobody.
    b.core.displayed_item = Some(2);
    b.core.mark_resolved(2);
    b.settle();
    b.core.dispatch_action(Action::DescribeImage);
    let panel = until_said(&mut b);
    assert_eq!(
        panel.body,
        DescribeBody::Error(crate::summary::TOO_SHORT.into())
    );
    assert_eq!(asked().len(), 2);
}

/// An `.nfo` with colour codes is a picture, and described as one.
#[test]
fn a_drawn_text_is_described_as_a_picture() {
    use crate::panels::{DescribeBody, DescribePanel};
    let art = "\u{1b}[1;31mCONDO LANE\u{1b}[0m and some more words\r\n".repeat(30);
    let (mut b, reader) = with_reader(&[("a.nfo", &art)]);
    b.settle();
    b.core.dispatch_action(Action::DescribeImage);
    let panel = until_said(&mut b);
    assert_eq!(panel.body, DescribeBody::Ready("A drawing.".into()));
    assert!(panel.asks && panel.title == DescribePanel::TITLE);
    assert!(reader.asked.lock().unwrap().is_empty());
}

/// A text can hold passwords and keys. The switch that describes each photo by itself doesn't count for it, and nobody can ask anything else about it.
#[test]
fn no_text_goes_to_a_model_by_itself() {
    let long = "password: made up, and some more words around it. ".repeat(20);
    let (mut b, reader) = with_reader(&[("a.txt", &long), ("b.txt", &long)]);
    b.core.settings.describe_auto = true;
    b.core.panels.open_inspector(InspectorTab::Describe);
    for item in [0, 1, 0] {
        b.core.displayed_item = Some(item);
        b.core.mark_resolved(item);
        for _ in 0..20 {
            b.core.tick_tools(false);
            b.core.show_overlay();
            b.settle();
        }
        assert!(b.core.describe_scan.is_none());
    }
    b.core.dispatch_action(Action::AskImage);
    b.core.ask_describe("What's the password?".into());
    assert!(b.core.describe_scan.is_none());
    assert!(reader.asked.lock().unwrap().is_empty());
}
