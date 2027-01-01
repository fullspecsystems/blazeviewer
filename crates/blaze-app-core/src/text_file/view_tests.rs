use super::super::session::{Input, Session};
use super::*;
use crate::readers::Readers;
use proptest::prelude::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Bench {
    session: Session,
    view: View,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl Bench {
    fn new(text: impl AsRef<[u8]>, height: f32, columns: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, text).unwrap();
        let session = Session::new(Input::File(path.clone()), Readers::default());
        let mut view = View::new(0);
        view.resize(height, columns);
        let mut bench = Bench {
            session,
            view,
            path,
            _dir: dir,
        };
        bench.settle();
        bench
    }

    /// As the app does with each tick, until nothing more is wanted.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        let mut asked = 0;
        while let Some(look) = self.view.wants(false) {
            self.ask(look, end);
            asked += 1;
            assert!(asked < 12, "asks forever: {look:?}");
        }
    }

    fn ask(&mut self, look: Look, end: Instant) {
        self.session.look(look);
        loop {
            if let Some(got) = self.session.poll() {
                self.view.take(got);
                return;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_micros(100));
        }
    }

    fn texts(&self) -> Vec<String> {
        self.view
            .frame()
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect()
    }

    fn copied(&mut self) -> String {
        let (from, to) = self.view.selected().expect("something selected");
        self.session.copy(from, to, Encoding::Utf8, None);
        loop {
            if let Some(text) = self.session.poll_copy() {
                return text.unwrap();
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    }
}

fn numbered(lines: usize) -> String {
    (1..=lines).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn scrolling_shows_one_line_after_the_other() {
    let mut b = Bench::new(numbered(5000), 10.0, 0);
    assert_eq!(b.texts()[0], "line 1");
    assert_eq!(b.texts().len(), 10);
    assert!(!b.view.scroll(-3.0), "nothing above the first line");
    for _ in 0..3000 {
        b.view.scroll(1.5);
        b.settle();
    }
    let frame = b.view.frame();
    assert_eq!(
        (frame.lines[0].text.as_str(), frame.off),
        ("line 4501", 0.0)
    );
    assert_eq!(frame.lines[0].number, Some(4501));
    b.view.scroll(0.25);
    assert_eq!((b.view.frame().off, b.texts().len()), (0.25, 11));
    // The last line stays at the bottom.
    for _ in 0..80 {
        b.view.page(true);
        b.settle();
    }
    assert_eq!(b.texts().last().unwrap(), "line 5000");
    assert_eq!(b.texts().len(), 10);
}

#[test]
fn a_page_leaves_two_lines_in_sight() {
    let mut b = Bench::new(numbered(100), 10.5, 0);
    b.view.page(true);
    assert_eq!(b.texts()[0], "line 9");
    b.view.page(false);
    assert_eq!(b.texts()[0], "line 1");
}

#[test]
fn the_scroll_bar_goes_anywhere() {
    let mut b = Bench::new(numbered(200_000), 20.0, 0);
    b.view.go_to_part(0.5);
    b.settle();
    let middle: usize = b.texts()[0][5..].parse().unwrap();
    assert!((95_000..110_000).contains(&middle), "{middle}");
    let (at, size) = b.view.frame().thumb;
    assert!((at - 0.5).abs() < 0.001 && size < 0.001);
    b.view.go_to_part(1.0);
    b.settle();
    assert_eq!(b.texts().last().unwrap(), "line 200000");
    assert_eq!(b.texts().len(), 20);
    b.view.go_to_part(0.0);
    b.settle();
    assert_eq!(b.texts()[0], "line 1");
}

/// The bar of a file that's loaded whole goes by lines, and ends at its end.
#[test]
fn a_small_files_scroll_bar_is_exact() {
    let mut b = Bench::new(numbered(40), 10.0, 0);
    assert_eq!(b.view.frame().thumb, (0.0, 0.25));
    b.view.go_to_part(0.5);
    assert_eq!(b.texts()[0], "line 21");
    b.view.go_to_part(1.0);
    assert_eq!(b.texts()[0], "line 31");
    assert_eq!(b.view.frame().thumb, (0.75, 0.25));
    // One that fits has nothing to scroll.
    let mut b = Bench::new("one\ntwo", 10.0, 0);
    assert!(!b.view.scroll(5.0));
    assert_eq!(b.view.frame().thumb, (0.0, 1.0));
}

#[test]
fn a_resize_keeps_the_same_words_on_top() {
    let text = "word ".repeat(40_000);
    let mut b = Bench::new(&text, 10.0, 50);
    b.view.go_to_part(0.4);
    b.settle();
    let at = b.view.place_on_top();
    for columns in [31, 200, 7, 50] {
        b.view.resize(10.0, columns);
        b.settle();
        assert!(b.view.place_on_top().abs_diff(at) <= 200, "{columns}");
        assert!(b
            .texts()
            .iter()
            .all(|l| l.trim_end().len() <= columns as usize));
    }
}

/// From somewhere in the middle backwards, far past what's loaded, then copied.
#[test]
fn a_selection_goes_past_whats_loaded() {
    let text = numbered(50_000);
    let mut b = Bench::new(&text, 10.0, 0);
    b.view.go(text.find("line 40000\n").unwrap() as u64, 0.0);
    b.settle();
    let drawn = b.view.frame().lines[0].clone();
    b.view.press(&drawn, 4, 1, false);
    assert_eq!(b.view.selected(), None, "a click selects nothing");
    b.view.go(text.find("line 300\n").unwrap() as u64, 0.0);
    b.settle();
    let drawn = b.view.frame().lines[2].clone();
    b.view.drag(&drawn, 5);
    let from = text.find("302\n").unwrap();
    let to = text.find("line 40000\n").unwrap() + 4;
    assert_eq!(b.view.selected(), Some((from as u64, to as u64)));
    assert_eq!(b.copied(), text[from..to]);
    let frame = b.view.frame();
    assert_eq!(frame.lines[1].selected, None);
    assert_eq!(
        (frame.lines[2].selected, frame.lines[2].selected_past),
        (Some((5, 8)), true)
    );
    assert_eq!(frame.lines[3].selected, Some((0, 8)));
}

#[test]
fn a_double_click_selects_words_and_a_third_lines() {
    let text = "let größe = foo(1);\n\tnext line\nend";
    let mut b = Bench::new(text, 10.0, 0);
    let lines = b.view.frame().lines;
    b.view.press(&lines[0], 5, 2, false);
    assert_eq!(b.copied(), "größe");
    // Dragging on takes whole words, in both directions.
    b.view.drag(&lines[0], 16);
    assert_eq!(b.copied(), "größe = foo");
    b.view.drag(&lines[0], 1);
    assert_eq!(b.copied(), "let größe");
    b.view.press(&lines[1], 6, 3, false);
    assert_eq!(b.copied(), "\tnext line\n");
    b.view.drag(&lines[2], 0);
    assert_eq!(b.copied(), "\tnext line\nend");
    // Shift-click goes on from where it began.
    b.view.press(&lines[0], 0, 1, false);
    b.view.press(&lines[0], 3, 1, true);
    assert_eq!(b.copied(), "let");
    b.view.select_all();
    assert_eq!(b.copied(), text);
    assert!(b.view.deselect() && b.view.selected().is_none());
}

/// A window that grows at the end of a file shows more above, and nothing empty below.
#[test]
fn a_taller_window_is_full_at_the_end_too() {
    let mut b = Bench::new(numbered(5000), 10.0, 0);
    b.view.go_to_part(1.0);
    b.settle();
    assert!(b.view.resize(30.0, 0));
    b.settle();
    assert_eq!((b.texts().len(), b.texts()[0].as_str()), (30, "line 4971"));
}

/// A letter takes more bytes than columns, a tab fewer, and a wrapped row begins somewhere in the middle.
#[test]
fn a_click_finds_its_letter_in_a_wrapped_row() {
    let text = "\täöü äöü äöü äöü äöü";
    let mut b = Bench::new(text, 10.0, 9);
    let lines = b.view.frame().lines;
    assert_eq!(lines[1].text, "äöü äöü ");
    assert_eq!((lines[0].number, lines[1].number), (Some(1), None));
    b.view.press(&lines[1], "äöü ".len(), 1, false);
    b.view.drag(&lines[2], "ä".len());
    assert_eq!(b.copied(), "äöü ä");
    let lines = b.view.frame().lines;
    assert_eq!(lines[1].selected, Some((7, 14)));
    assert_eq!(lines[2].selected, Some((0, 2)));
}

/// A log that's written to and a file that's replaced.
#[test]
fn another_file_loses_the_selection_and_a_longer_one_doesnt() {
    let mut b = Bench::new(numbered(100), 10.0, 0);
    b.view.go_to_part(0.5);
    b.settle();
    b.view.select(7, 13);
    let top = b.texts();
    let end = Instant::now() + Duration::from_secs(20);
    std::fs::write(&b.path, numbered(200)).unwrap();
    b.ask(b.view.wants(true).unwrap(), end);
    assert_eq!((b.texts(), b.view.selected()), (top, Some((7, 13))));
    std::fs::write(&b.path, "another\nfile").unwrap();
    b.ask(b.view.wants(true).unwrap(), end);
    b.settle();
    assert_eq!(
        (b.texts(), b.view.selected()),
        (vec!["another".into(), "file".into()], None)
    );
    std::fs::remove_file(&b.path).unwrap();
    b.ask(b.view.wants(true).unwrap(), end);
    assert_eq!(
        (b.view.trouble(), b.texts().len()),
        (Some(Trouble::Gone), 0)
    );
}

#[test]
fn whats_looked_for_comes_into_sight() {
    let text = numbered(50_000);
    let mut b = Bench::new(&text, 12.0, 0);
    assert!(b.view.reveal(text.find("line 5\n").unwrap() as u64));
    assert_eq!(b.texts()[0], "line 1", "in sight already, so nothing moves");
    let at = text.find("line 30000\n").unwrap() as u64;
    assert!(!b.view.reveal(at));
    b.settle();
    assert_eq!(b.texts()[4], "line 30000");
}

#[test]
fn an_empty_file_has_an_empty_screen() {
    let mut b = Bench::new("", 10.0, 80);
    assert_eq!(b.texts().len(), 0);
    b.view.select_all();
    assert_eq!(b.view.selected(), None);
    assert!(!b.view.scroll(3.0) && !b.view.page(true));
    b.view.go_to_part(0.7);
    b.settle();
}

/// All lines on the screen that the text has, the slow way.
fn all_lines(text: &str, columns: u32) -> Vec<String> {
    use super::super::{shown::shown, wrap::breaks};
    let mut all = Vec::new();
    for line in text.split_inclusive('\n') {
        let line = shown(Encoding::Utf8, line.trim_end_matches('\n').as_bytes()).text;
        let breaks = breaks(&line, columns);
        let ends = breaks.iter().map(|b| *b as usize).chain([line.len()]);
        let mut from = 0;
        for to in ends {
            all.push(line[from..to].to_string());
            from = to;
        }
    }
    all
}

/// What's too much at an end is what a Mac's text springs by.
#[test]
fn a_scroll_past_an_end_says_how_far() {
    let text = "line\n".repeat(100);
    let mut b = Bench::new(&text, 10.0, 0);
    assert_eq!(b.view.scroll_and_rest(4.0), 0.0);
    assert_eq!(b.view.scroll_and_rest(-6.5), -2.5);
    assert_eq!(b.view.scroll_and_rest(-1.0), -1.0);
    b.view.go_to_part(1.0);
    b.settle();
    assert_eq!(b.view.scroll_and_rest(3.0), 3.0);
    assert_eq!(b.view.scroll_and_rest(-3.0), 0.0);
    // All of it is on the screen, so there's no end to come to.
    let mut short = Bench::new("one\ntwo\n", 10.0, 0);
    assert_eq!(short.view.scroll_and_rest(5.0), 0.0);
}

/// The rows of a large file come a few at a time. Where they only haven't come yet is no end.
#[test]
fn rows_that_havent_come_yet_are_no_end() {
    let text = "a line of a long file\n".repeat(400_000);
    let mut b = Bench::new(&text, 10.0, 0);
    let loaded = b.view.window().unwrap().lines.len() as f32;
    assert!(loaded < 400_000.0);
    assert_eq!(b.view.scroll_and_rest(loaded + 50.0), 0.0);
    assert!(b.view.scroll_and_rest(-2.0 * loaded) < 0.0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(120))]
    /// Whatever somebody does: what's on the screen are lines of the file that follow each other, and the screen is full as long as
    /// the file has that many.
    #[test]
    fn the_screen_is_always_a_part_of_the_file(
        lines in prop::collection::vec("[a-zé \t]{0,60}", 0..400),
        steps in prop::collection::vec((0u8..6, -40.0f32..40.0, 1u32..60), 1..25),
    ) {
        let text = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        let (mut height, mut columns) = (10.0f32, 0);
        let mut b = Bench::new(&text, height, columns);
        for (what, much, wide) in steps {
            match what {
                0 | 1 => _ = b.view.scroll(much),
                2 => _ = b.view.page(much > 0.0),
                3 => _ = b.view.go_to_part(f64::from(much) / 40.0),
                4 => {
                    (height, columns) = (much.abs() / 2.0 + 1.0, wide);
                    b.view.resize(height, columns);
                }
                _ => _ = b.view.reveal((text.len() as f32 * much.abs() / 40.0) as u64),
            }
            b.settle();
            let (all, frame) = (all_lines(&text, columns), b.view.frame());
            let on_screen = b.texts();
            let most = (height + frame.off - 0.001).ceil() as usize;
            prop_assert!(on_screen.len() == most.min(all.len()), "{} of {}", on_screen.len(), all.len());
            prop_assert!(on_screen.is_empty() || all.windows(on_screen.len()).any(|w| w == on_screen));
            let (from, size) = frame.thumb;
            prop_assert!(from >= 0.0 && size > 0.0 && from + size <= 1.000_001, "{from} {size}");
        }
    }
}
