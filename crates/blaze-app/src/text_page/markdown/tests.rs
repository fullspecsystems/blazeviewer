use super::*;
use blaze_app_core::text_file::markdown;
use blaze_hud::text_lines::TextFont;
use lay::Laid;
use std::rc::Rc;

const TEXT: &str = "# The Title\n\nFirst **bold words** and [a link](https://example.com).\n\n\
    - one\n- two\n\n> A quote.\n\n| a | b |\n|---|--:|\n| left | right |\n\n```\nlet a = 1;\n\nlet b = 2;\n```\n\n\
    ## The End\n\nSee [above](#the-title).";

/// A page without a window, as large as this.
pub struct Bench {
    pub page: Markdown,
    pub font: Opened,
}

/// `None` on a PC without a font.
pub fn bench(text: &str, width: f32, height: f32) -> Option<Bench> {
    let font = Opened {
        font: TextFont::open_for_pages("")?,
        number: 1,
    };
    let sheet = Sheet::of(&markdown::page(text).unwrap());
    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(width, 40.0 + height));
    let look = Look::new(area, 2.0, 15.0, (1, true));
    let page = Markdown {
        number: 1,
        pictures: Pictures::new(sheet.all_pictures()),
        roll: Roll::new(lay::guesses(&sheet, &look)),
        look: Some(look),
        sheet,
        ..Markdown::default()
    };
    Some(Bench { page, font })
}

impl Bench {
    fn seen(&mut self) -> Vec<(usize, f32, Rc<Laid>)> {
        let (at, off) = (self.page.roll.at, self.page.roll.off);
        let view = self.page.look.unwrap().page.height();
        let see = |_: &mut Roll, set: &mut Set, _| set.in_sight(at, off, view);
        self.page.with(&mut self.font, see).unwrap()
    }

    /// The middle of this word in the window.
    pub fn at(&mut self, words: &str) -> Pos2 {
        let look = self.page.look.unwrap();
        for (n, y, laid) in self.seen() {
            let Some(from) = self.page.sheet.pieces[n].text.find(words) else {
                continue;
            };
            let (from, to) = (from as u32, (from + words.len()) as u32);
            for cell in &laid.cells {
                for row in &cell.flow.rows {
                    if let Some((a, b)) = row.line.parts(from, to).first() {
                        let x = look.page.left() + look.left + cell.x + (a + b) / 2.0;
                        let y = look.page.top() + y + cell.y + row.top + row.height / 2.0;
                        return pos2(x, y);
                    }
                }
            }
        }
        panic!("{words} isn't in the window");
    }

    fn click(&mut self, words: &str, clicks: u32) -> Option<String> {
        let at = self.at(words);
        self.page.press(&mut self.font, at, clicks, false);
        self.page.release(&mut self.font, at)
    }
}

#[test]
fn a_click_selects_a_word_or_a_paragraph() {
    let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
        return;
    };
    b.click("words", 1);
    assert_eq!(b.page.copied(), None);
    b.click("words", 2);
    assert_eq!(b.page.copied().unwrap(), "words");
    b.click("words", 3);
    assert_eq!(b.page.copied().unwrap(), "First bold words and a link.");
    // With Shift it goes on from there, and the mouse goes on from a word by words.
    let end = b.at("quote");
    b.page.press(&mut b.font, end, 1, true);
    let all = b.page.copied().unwrap();
    assert!(all.starts_with("First bold"), "{all}");
    assert!(all.contains("two\nA qu"), "{all}");
    b.click("bold", 2);
    let far = b.at("link");
    b.page.drag(&mut b.font, far);
    assert_eq!(b.page.copied().unwrap(), "bold words and a link");
    let back = b.at("First");
    b.page.drag(&mut b.font, back);
    assert_eq!(b.page.copied().unwrap(), "First bold");
}

#[test]
fn all_of_it_is_copied_as_text() {
    let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
        return;
    };
    let end = b.page.sheet.pieces.len() - 1;
    let last = b.page.sheet.pieces[end].text.len() as u32;
    b.page.chosen = Some(((0, 0), (end, last)));
    let all = "The Title\nFirst bold words and a link.\n\u{2022} one\n\u{2022} two\nA quote.\na\tb\nleft\tright\n\
        let a = 1;\n\nlet b = 2;\nThe End\nSee above.";
    assert_eq!(b.page.copied().unwrap(), all);
}

#[test]
fn a_link_is_followed_when_the_button_comes_up_on_it() {
    let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
        return;
    };
    assert_eq!(b.click("a link", 1).unwrap(), "https://example.com");
    assert_eq!(b.click("bold", 1), None);
    // Somebody selects, and ends on it or begins there.
    let (from, to) = (b.at("words"), b.at("a link"));
    b.page.press(&mut b.font, from, 1, false);
    b.page.drag(&mut b.font, to);
    assert_eq!(b.page.release(&mut b.font, to), None);
    b.page.press(&mut b.font, to, 1, false);
    b.page.drag(&mut b.font, from);
    assert_eq!(b.page.release(&mut b.font, from), None);
    assert!(b.page.copied().unwrap().contains(" and a "));
}

/// Nobody's download begins because a page is looked at. A click on the picture's name begins it, and the next one follows the link around it.
#[test]
fn a_picture_that_waits_comes_with_a_click() {
    use pictures::State;
    let text = "![a tree](tree.png) and [![a badge](badge.png)](https://example.com)";
    let Some(mut b) = bench(text, 1600.0, 2400.0) else {
        return;
    };
    let states = |b: &Bench| (b.page.pictures.files.iter().map(|f| f.state)).collect::<Vec<_>>();
    let link = Some("https://example.com".to_string());
    assert_eq!(b.click("a tree", 1), None);
    assert_eq!(b.click("a badge", 1), link);
    assert_eq!(states(&b), [State::New; 2]);
    for file in &mut b.page.pictures.files {
        file.state = State::Waits;
    }
    let tree = b.at("a tree");
    b.page.hovers(&mut b.font, tree, Instant::now());
    assert!(b.page.is_on_link());
    assert_eq!(b.click("and", 1), None);
    assert_eq!(b.click("a tree", 2), None, "a word is selected");
    assert_eq!(states(&b), [State::Waits; 2]);
    assert_eq!(b.click("a tree", 1), None);
    assert_eq!(states(&b), [State::New, State::Waits]);
    assert_eq!(b.click("a badge", 1), None);
    assert_eq!(states(&b), [State::New; 2]);
    assert_eq!(b.click("a badge", 1), link);
}

#[test]
fn a_links_address_shows_after_a_moment() {
    let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
        return;
    };
    let now = Instant::now();
    let (link, word) = (b.at("a link"), b.at("bold"));
    b.page.hovers(&mut b.font, word, now);
    assert!(!b.page.is_on_link() && b.page.tick(now).is_none());
    b.page.hovers(&mut b.font, link, now);
    assert!(b.page.is_on_link());
    b.page.dirty = false;
    assert_eq!(b.page.tick(now), Some(now + WAIT));
    assert!(!b.page.dirty);
    assert_eq!(b.page.tick(now + WAIT), None);
    assert!(b.page.dirty && b.page.hover.unwrap().says);
    b.page.dirty = false;
    b.page.hovers(&mut b.font, word, now + WAIT);
    assert!(b.page.dirty && !b.page.is_on_link());
}

#[test]
fn words_are_found_in_all_of_the_page() {
    let long = format!(
        "{TEXT}\n\n{}\n\nThe last BOLD one.",
        "Some text.\n\n".repeat(300)
    );
    let Some(mut b) = bench(&long, 1600.0, 900.0) else {
        return;
    };
    b.page.look_for(&mut b.font, "bold", Default::default());
    let found = b.page.search().unwrap();
    assert_eq!((found.at, found.count, found.more), (1, 2, false));
    b.page.find_next(&mut b.font, false);
    assert_eq!(b.page.search().unwrap().at, 2);
    b.at("BOLD");
    b.page.find_next(&mut b.font, false);
    b.at("bold");
    b.page.find_next(&mut b.font, true);
    b.at("BOLD");
    b.page.look_for(&mut b.font, "nowhere", Default::default());
    assert_eq!(b.page.search().unwrap().count, 0);
    b.page.look_for(&mut b.font, "", Default::default());
    assert_eq!(b.page.search(), None);
}

#[test]
fn a_link_leads_to_a_heading_of_the_page() {
    let long = TEXT.replace(
        "## The End",
        &format!("{}## The End", "Some text.\n\n".repeat(300)),
    );
    let Some(mut b) = bench(&long, 1600.0, 900.0) else {
        return;
    };
    b.page.go_to(&mut b.font, "the-end");
    b.at("The End");
    let heading = b.page.sheet.anchors["the-end"];
    assert!(b.page.top.0 <= heading);
    b.page.go_to(&mut b.font, "the-title");
    assert_eq!(b.page.top, (0, 0));
    b.page.go_to(&mut b.font, "nothing");
    assert_eq!(b.page.top, (0, 0));
}

/// In a book, links lead to blocks. A table or a program is one block and many pieces.
#[test]
fn a_link_leads_to_a_block_of_the_page() {
    let Some(mut b) = bench(TEXT, 1600.0, 60.0) else {
        return;
    };
    let blocks = markdown::page(TEXT).unwrap().blocks.len();
    assert_eq!(b.page.sheet.starts.len(), blocks);
    let last = b.page.sheet.pieces.len() - 1;
    assert_eq!(b.page.sheet.starts[blocks - 1], last);
    b.page.go_to_block(&mut b.font, 2);
    assert_eq!(b.page.sheet.pieces[b.page.top.0].text, "one");
    // One that isn't there leads nowhere.
    b.page.go_to_block(&mut b.font, 1000);
    assert_eq!(b.page.sheet.pieces[b.page.top.0].text, "one");
}

/// Another size or width of the window leaves the same words on top.
#[test]
fn the_same_words_stay_on_top() {
    let long: String = (0..400)
        .map(|n| format!("Paragraph {n} {}\n\n", "with words ".repeat(n % 40)))
        .collect();
    let (Some(mut wide), Some(mut narrow)) =
        (bench(&long, 1600.0, 900.0), bench(&long, 700.0, 900.0))
    else {
        return;
    };
    wide.page.show(&mut wide.font, (200, 0), true);
    assert_eq!(wide.page.top, (200, 0));
    narrow.page.show(&mut narrow.font, wide.page.top, true);
    assert_eq!(narrow.page.top, (200, 0));
    narrow.page.by(&mut narrow.font, 300.0);
    assert!(narrow.page.top > (200, 0));
}

/// A picture that arrives above the words on top doesn't move them.
#[test]
fn a_picture_that_comes_moves_nothing() {
    let text = format!(
        "# Title\n\n![A cat](cat.png)\n\n{}",
        "Some text.\n\n".repeat(300)
    );
    let Some(mut b) = bench(&text, 1600.0, 900.0) else {
        return;
    };
    let small = b.seen()[1].2.height;
    b.page.show(&mut b.font, (1, 3), true);
    b.page.by(&mut b.font, 200.0);
    let (top, y) = (b.page.top, b.seen()[0].1);
    b.page.pictures.files[0].size = Some((600, 500));
    b.page.cache.forget(&b.page.sheet, 1);
    b.page.by(&mut b.font, 0.0);
    assert_eq!((b.page.top, b.seen()[0].1), (top, y));
    b.page.show(&mut b.font, (0, 0), true);
    let large = b.seen()[1].2.height;
    assert!(large > small + 400.0, "{small} and {large}");
}

/// Ctrl+End went to the end of what was there, and the last pictures, which are only read then, pushed that out of the window.
#[test]
fn the_end_stays_until_somebody_moves() {
    let text =
        "Some text.\n\n".repeat(100) + "![A](a.png)\n\nBetween.\n\n![B](b.png)\n\nThe last words.";
    let Some(mut b) = bench(&text, 1600.0, 900.0) else {
        return;
    };
    for by_the_bar in [false, true] {
        b.page.show(&mut b.font, (0, 0), true);
        match by_the_bar {
            true => b.page.go_to_part(&mut b.font, 1.0),
            false => b.page.go_to_the_end(&mut b.font),
        }
        for (file, high) in [(1, 500), (0, 700), (1, 800)] {
            let high = high + u32::from(by_the_bar);
            b.page.pictures.files[file].size = Some((600, high));
            b.page.make_room(&mut b.font, file);
            b.at("last words");
        }
    }
    b.page.by(&mut b.font, -100.0);
    let (top, y) = (b.page.top, b.seen()[0].1);
    b.page.pictures.files[1].size = Some((600, 900));
    b.page.make_room(&mut b.font, 1);
    assert_eq!((b.page.top, b.seen()[0].1), (top, y));
}

#[test]
fn laid_out_pieces_take_only_so_much_memory() {
    let long = format!("{}\n\n", "some words ".repeat(300)).repeat(40);
    let Some(mut b) = bench(&long, 1600.0, 900.0) else {
        return;
    };
    for piece in 0..40 {
        b.page.show(&mut b.font, (piece, 0), true);
    }
    let all = b.page.cache.bytes();
    assert!(all > 40 * 3300 * 30, "{all}");
    b.page.cache.tidy(all);
    assert_eq!(b.page.cache.bytes(), all);
    b.page.cache.tidy(all);
    b.seen();
    b.page.cache.tidy(all - 1);
    let left = b.page.cache.bytes();
    assert!(left > 0 && left < all / 8, "{left} of {all}");
}

/// A book's picture that stands alone is in the middle of its column.
#[test]
fn a_picture_alone_is_in_the_middle() {
    let Some(mut b) = bench("![A cat](cat.png)\n", 900.0, 600.0) else {
        return;
    };
    b.page.pictures.files[0].size = Some((60, 50));
    let mut left = |centered| {
        b.page.sheet.pieces[0].centered = centered;
        b.page.cache = Cache::default();
        let laid = b.seen()[0].2.clone();
        let (_, row) = laid.rows_in(0, 1).next().unwrap();
        (row.line.parts(0, 1)[0].0, laid.cells[0].width)
    };
    assert_eq!(left(false).0, 0.0);
    let (x, width) = left(true);
    assert!((x - (width - 60.0) / 2.0).abs() <= 1.0, "{x} of {width}");
}

/// As wide as it's laid out, in the text and in a table.
#[test]
fn a_picture_knows_how_wide_it_is_drawn() {
    let text = "![A cat](cat.png)\n\n- ![A cat](cat.png)\n\n| a | b | c |\n|---|---|---|\n\
        | ![A cat](cat.png) | some words | ![A tree](tree.png) ![A cat](cat.png) |\n";
    let Some(mut b) = bench(text, 900.0, 2400.0) else {
        return;
    };
    assert_eq!(b.page.pictures.files.len(), 2);
    for sizes in [[(3000, 50), (40, 40)], [(60, 50), (1500, 40)]] {
        for (file, size) in b.page.pictures.files.iter_mut().zip(sizes) {
            file.size = Some(size);
        }
        b.page.cache = Cache::default();
        let seen = b.seen();
        let drawn: Vec<f32> = (b.page.sheet.pictures.iter())
            .map(|p| {
                let laid = &seen.iter().find(|s| s.0 == p.piece).unwrap().2;
                let (_, row) = laid.rows_in(p.from, p.to).next().unwrap();
                let (from, to) = row.line.parts(p.from, p.to)[0];
                to - from
            })
            .collect();
        let look = b.page.look.unwrap();
        let page = &mut b.page;
        let (font, cache) = (&mut b.font, &mut page.cache);
        let mut set = Markdown::set(&page.sheet, &page.pictures, &look, cache, font);
        let widths: Vec<f32> = (0..drawn.len()).map(|n| set.width_of(n)).collect();
        for (drawn, width) in drawn.iter().zip(&widths) {
            assert!((drawn - width).abs() <= 1.0, "{drawn:?} and {widths:?}");
        }
    }
}

/// All of it in the page's texture: words, a link, the box of a program, and a picture.
#[test]
fn a_page_is_drawn_in_its_colours() {
    use super::super::place::{Cell, Place, Set};
    use super::super::tests::{read, screen, SIZE};
    use blaze_app_core::text_file::view::Frame;

    let text = "A [link](https://example.com) ![A cat](cat.png)\n\n```\nlet a = 1;\n```";
    let (wide, high) = (SIZE.0 as f32, SIZE.1 as f32 - 40.0);
    let (Some(mut b), Some(mut screen)) = (bench(text, wide, high), screen("")) else {
        return;
    };
    b.page.pictures.files[0].size = Some((60, 60));
    b.page.come.push((0, Made::red_pixel()));
    screen.page.fonts.put_for_pages("", b.font.font);
    screen.page.markdown = b.page;
    let mut drawn = |dark: bool| {
        let cell = Cell {
            px: 30.0,
            width: 18.0,
            height: 45.0,
            baseline: 30.0,
            underline: 1.0,
            plain: false,
        };
        let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(wide, 40.0 + high));
        let place = Place::new(area, 2.0, cell, Set::default(), 0.0, 0.0);
        let frame = Frame {
            thumb: (0.0, 1.0),
            ..Frame::default()
        };
        let (device, queue) = (&screen.device, &screen.queue);
        (screen.page).draw_page(device, queue, SIZE, dark, false, &frame, &place);
        read(&screen)
    };
    for dark in [true, false] {
        let pixels = drawn(dark);
        let at = |x: u32, y: u32| pixels[(y * SIZE.0 + x) as usize];
        let count = |test: &dyn Fn([u8; 4]) -> bool| pixels.iter().filter(|p| test(**p)).count();
        assert_eq!(at(5, 5), [0; 4], "the toolbar's");
        let paper = at(5, 45);
        assert_eq!((paper[3], paper[0] < 80), (255, dark), "{paper:?}");
        assert_eq!(count(&|p| p == [255, 0, 0, 255]), 60 * 60, "the picture");
        let blue = count(&|p| p[2] > p[0].saturating_add(60) && p[3] == 255);
        assert!(blue > 50, "{blue} blue pixels");
        // The box is as wide as the page's column, and has another colour than the paper.
        let box_ = at(SIZE.0 / 2, SIZE.1 - 1 - 200);
        let boxes = count(&|p| p != paper && p[3] == 255);
        assert!(boxes > 20_000, "{boxes} that aren't paper, {box_:?}");
    }
}

/// What a page as long as they get costs the window's thread. Run by hand, with `--release -- --ignored --nocapture`.
#[test]
#[ignore = "it measures"]
fn how_long_a_long_page_takes() {
    let part = "## Part\n\nSome **bold words** and [a link](https://example.com), and as many more as a line has.\n\n\
        - one\n- two\n\n| a | b |\n|---|--:|\n| left | right |\n\n```rust\nlet a = 1;\n```\n\n";
    let clock = |what: &str, since: Instant| {
        eprintln!("  {what}: {:.1} ms", since.elapsed().as_secs_f64() * 1000.0);
        Instant::now()
    };
    let lines = format!("```\n{}x\n```\n", "\n".repeat(50_000));
    for text in [
        part.repeat(10),
        part.repeat(1_000),
        part.repeat(10_000),
        lines,
    ] {
        let blocks = markdown::page(&text).unwrap();
        let mut now = Instant::now();
        let sheet = Sheet::of(&blocks);
        eprintln!("{} KB, {} pieces", text.len() / 1024, sheet.pieces.len());
        now = clock("into pieces", now);
        let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1600.0, 1240.0));
        let look = Look::new(area, 2.0, 15.0, (1, true));
        let guesses = lay::guesses(&sheet, &look);
        now = clock("heights", now);
        drop((sheet, guesses));
        now = clock("and gone", now);
        let Some(mut b) = bench(&text, 1600.0, 1200.0) else {
            return;
        };
        now = clock("all of it, with the file read and the font opened", now);
        b.page.show(&mut b.font, (0, 0), true);
        now = clock("the first screen", now);
        b.page.by(&mut b.font, 90.0);
        now = clock("a turn of the wheel", now);
        b.page.go_to_part(&mut b.font, 0.5);
        now = clock("to the middle", now);
        b.page.look_for(&mut b.font, "bold", Default::default());
        now = clock("Find", now);
        b.page.look_for(&mut b.font, "nowhere", Default::default());
        now = clock("Find without a match", now);
        b.page.go_to_part(&mut b.font, 1.0);
        clock("to the end", now);
    }
}

/// As in plain text: what was found last is selected when the field is closed, so that somebody can copy it or read on from there.
/// The window lost the mouse while the button was down on a link, or it went down on the scroll bar after that. Wherever it comes up now,
/// no browser opens.
#[test]
fn a_link_isnt_followed_after_the_mouse_was_lost() {
    use super::super::tests::screen;
    use super::super::Held;
    let (Some(b), Some(mut screen)) = (bench(TEXT, 1600.0, 2400.0), screen("")) else {
        return;
    };
    let mut b = b;
    let at = b.at("a link");
    let there = Some((f64::from(at.x), f64::from(at.y)));
    screen.page.fonts.put_for_pages("", b.font.font);
    screen.page.markdown = b.page;
    let page = &mut screen.page;
    let press = |page: &mut super::super::TextPage| {
        let font = page.fonts.pages().unwrap();
        page.markdown.press(font, at, 1, false);
        page.held = Some(Held::Selects((at.x, at.y), None));
    };
    press(page);
    let link = Some("https://example.com".to_string());
    assert_eq!(page.release(there), (true, link));
    assert_eq!(page.release(there), (false, None), "only once");
    press(page);
    page.cancel();
    assert_eq!(page.release(there), (false, None));
    press(page);
    page.held = Some(Held::Thumb(3.0));
    assert_eq!(page.release(there), (true, None), "it was the scroll bar");
    press(page);
    assert_eq!(page.release(None), (true, None));
    assert_eq!(page.release(there), (false, None));
}

#[test]
fn what_was_found_stays_selected() {
    let Some(mut b) = bench(TEXT, 1600.0, 2400.0) else {
        return;
    };
    b.page.look_for(&mut b.font, "bold", Default::default());
    b.page
        .look_for(&mut b.font, "bold words", Default::default());
    b.page.look_for(&mut b.font, "", Default::default());
    assert_eq!(b.page.copied().as_deref(), Some("bold words"));
    // A reader is there as well while the field is still open.
    b.page.look_for(&mut b.font, "left", Default::default());
    let (parts, chosen) = b.page.spoken(&mut b.font).unwrap();
    let ((key, from), _) = chosen.unwrap();
    let mut lines = parts.iter().flat_map(|p| &p.lines);
    let line = lines.find(|l| l.key == key).unwrap();
    assert!(line.text[from as usize..].starts_with("left"));
}

/// A picture is read again when it's drawn larger, or on another screen. Its room on the page stays the same, and the page showed the old one until something else drew it
/// (Codex, 2027-01-01).
#[test]
fn a_sharper_picture_of_the_same_size_is_drawn_at_once() {
    let Some(mut b) = bench("![A cat](cat.png)", 1600.0, 900.0) else {
        return;
    };
    for first in [true, false] {
        b.page.pictures.comes(0, Ok(Made::red_pixel()), 2.0);
        b.page.dirty = false;
        let come = b.page.come_now().expect("it has come");
        assert_eq!(come.2, first, "whether its size is another one");
        assert!(b.page.dirty);
    }
    b.page.dirty = false;
    assert!(b.page.come_now().is_none() && !b.page.dirty);
}

/// Another setting for ligatures is another look, so what's placed already is placed again.
#[test]
fn the_page_is_placed_again_without_ligatures() {
    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1600.0, 1240.0));
    let [with, without] = [true, false].map(|on| Look::new(area, 2.0, 15.0, (1, on)));
    assert_ne!(with, without);
    let sheet = Sheet::of(&markdown::page("```\na -> b\n```").unwrap());
    let joins = |look: Look| look.manner(&sheet.pieces[0]).ligatures;
    assert_eq!((joins(with), joins(without)), (true, false));
}

/// A book's page, with the line at its end.
fn of_a_book(part: usize, parts: usize, width: f32, height: f32) -> Option<Bench> {
    use blaze_app_core::text_file::markdown::{Block, Kind, Ways};
    let mut b = bench("# The Title\n\nSome words.", width, height)?;
    let mut page = markdown::page("# The Title\n\nSome words.").unwrap();
    page.blocks.push(Block {
        kind: Kind::Ways,
        ways: Some(Ways {
            title: "The long way home".into(),
            part,
            parts,
            back: part > 1,
            next: part < parts,
            ..Ways::default()
        }),
        ..Block::default()
    });
    b.page.sheet = Sheet::of(&page);
    b.page.roll = Roll::new(lay::guesses(&b.page.sheet, &b.page.look.unwrap()));
    Some(b)
}

#[test]
fn the_arrows_at_the_end_of_a_page_turn_it() {
    use blaze_app_core::app_core_impl::book::{BACK, NEXT};
    for (part, back, next) in [
        (1, None, Some(NEXT)),
        (2, Some(BACK), Some(NEXT)),
        (3, Some(BACK), None),
    ] {
        let Some(mut b) = of_a_book(part, 3, 1600.0, 2000.0) else {
            return;
        };
        let (_, y, laid) = b.seen().pop().unwrap();
        let (look, placed) = (b.page.look.unwrap(), laid.ways.clone().unwrap());
        let from = egui::vec2(look.page.left() + look.left, look.page.top() + y);
        for (arrow, leads) in placed.middles().into_iter().zip([back, next]) {
            let at = arrow + from;
            b.page.press(&mut b.font, at, 1, false);
            let got = b.page.release(&mut b.font, at);
            assert_eq!(got.as_deref(), leads);
            // A second click soon after it is another one, and no word is selected.
            b.page.press(&mut b.font, at, 2, false);
            assert_eq!(b.page.release(&mut b.font, at).as_deref(), leads);
            b.page.hovers(&mut b.font, at, Instant::now());
            assert_eq!(b.page.is_on_link(), leads.is_some());
            b.page.left();
        }
        // A piece of the line leads to its part.
        let (b2, n2) = (placed.middles()[0], placed.middles()[1]);
        let at = b2.lerp(n2, 0.5) + from;
        b.page.press(&mut b.font, at, 1, false);
        assert_eq!(b.page.release(&mut b.font, at).as_deref(), Some("book:1#"));
        // None of it is in what's copied or found.
        b.page.chosen = Some(((0, 0), (2, 0)));
        assert_eq!(
            b.page.copied().unwrap().trim_end(),
            "The Title\nSome words."
        );
        b.page.look_for(&mut b.font, "home", How::default());
        assert!(b.page.find.found.is_empty());
        // A reader hears where somebody is, and has the arrows that lead somewhere.
        let (parts, _) = b.page.spoken(&mut b.font).unwrap();
        let lines: Vec<&str> = (parts.last().unwrap().lines.iter())
            .map(|l| l.text.as_str())
            .collect();
        let mut want = vec![format!("The long way home, part {part} of 3")];
        want.extend(back.map(|_| "Previous Part".to_string()));
        want.extend(next.map(|_| "Next Part".to_string()));
        assert_eq!(lines, want);
    }
}
