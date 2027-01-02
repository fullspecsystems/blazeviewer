use super::super::text_file::tests::{byte_files, Bench};
use super::*;
use crate::text_file::names::TextKind;
use crate::LibraryItemKind;

/// One of Rachula's made-up books.
fn book(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
    std::fs::read(format!("{folder}{name}.epub")).unwrap()
}

fn open(name: &str) -> Bench {
    byte_files(&[("a.epub", &book(name))])
}

/// The words of the page, without the line at its end that leads on.
fn page(core: &AppCore) -> String {
    let all = words(core.text_page().expect("a page"));
    all.split("\n\n").next().unwrap().to_string() + if all.contains("\n\n") { "\n" } else { "" }
}

fn leads_on(core: &AppCore) -> Vec<(String, String)> {
    let Some(ways) = core
        .text_page()
        .unwrap()
        .blocks
        .last()
        .unwrap()
        .ways
        .clone()
    else {
        return Vec::new();
    };
    let arrows = [(ways.back, "Back", BACK), (ways.next, "Next", NEXT)];
    let there = arrows.into_iter().filter(|a| a.0);
    there.map(|a| (a.1.into(), a.2.into())).collect()
}

#[test]
fn a_book_opens_at_its_first_part_and_goes_on_from_there() {
    let mut b = open("mimetype-last");
    let about = b.core.book().unwrap();
    assert_eq!((&*about.title, about.parts.len()), ("A made-up book", 2));
    assert_eq!(
        page(&b.core),
        "The first chapter\nIt begins on a quiet morning.\n"
    );
    assert_eq!(b.core.book_says().as_deref(), Some("Part 1 of 2"));
    assert_eq!(
        (b.core.text_shows_source(), b.core.text_sides()),
        (None, None)
    );
    let (key, number) = (b.core.text_page_key(), b.core.text_page_number());
    // Nothing comes before the first part. The line at its end leads on, and so does Page Down there.
    assert!(!b.core.book_turn(false));
    let [(text, link)] = &leads_on(&b.core)[..] else {
        panic!("{:?}", leads_on(&b.core));
    };
    assert_eq!(text, "Next");
    assert_eq!(b.core.follow_link(link), Leads::Nowhere);
    b.settle();
    assert_eq!(page(&b.core), "The second chapter\nAnd here it ends.\n");
    assert_eq!(b.core.page_begins(), Begins::Top);
    assert_ne!(b.core.text_page_key(), key);
    assert_ne!(b.core.text_page_number(), number);
    assert!(!b.core.book_turn(true), "the book is over");
    assert_eq!(leads_on(&b.core)[0].0, "Back");
    // Whoever goes back is at the end of the part before.
    assert!(b.core.book_turn(false));
    b.settle();
    assert_eq!(
        (b.core.page_begins(), b.core.text_page_key()),
        (Begins::End, key)
    );
    // The words of the page are the text, for whatever works on a text.
    assert_eq!(b.texts()[0], "The first chapter");
}

#[test]
fn links_lead_to_places_in_the_book() {
    let mut b = open("everything");
    let runs: Vec<_> = {
        let page = b.core.text_page().unwrap();
        page.blocks.iter().flat_map(|b| b.words.clone()).collect()
    };
    let link = |text: &str| runs.iter().find(|r| r.text == text).unwrap().link.clone();
    // To another part: it comes by itself.
    assert_eq!(b.core.follow_link(&link("a place in it")), Leads::Nowhere);
    b.settle();
    let Begins::Block(n) = b.core.page_begins() else {
        panic!("{:?}", b.core.page_begins());
    };
    let there = &b.core.text_page().unwrap().blocks[n];
    assert_eq!(there.words[0].text, "Here is the place.");
    // And on the web, as everywhere.
    let Leads::Out(to) = b.core.follow_link(&link("the web")) else {
        panic!();
    };
    assert!(to.starts_with("https://"));
    // On the same page the host scrolls.
    b.core.book_go_to(0, "");
    b.settle();
    assert!(matches!(b.core.follow_link(&link("¹")), Leads::Block(n) if n > 0));
    assert_eq!(b.core.follow_link("book:99#x"), Leads::Nowhere);
    assert_eq!(b.core.follow_link("book:x"), Leads::Nowhere);
}

#[test]
fn a_page_gets_its_pictures_from_the_book() {
    let mut b = open("everything");
    let page = Arc::clone(b.core.text_page().unwrap());
    let pictures = page
        .blocks
        .iter()
        .flat_map(|b| &b.words)
        .filter(|r| !r.picture.is_empty());
    let link = pictures.map(|r| r.picture.clone()).next().unwrap();
    assert!(
        b.core.page_picture(&link).is_none(),
        "it's no file on the disk"
    );
    let seq = b.core.text_seq();
    assert!(b.core.book_picture(&link).is_none(), "on its way");
    b.settle();
    assert_ne!(b.core.text_seq(), seq);
    let bytes = b.core.book_picture(&link).unwrap().expect("a picture");
    assert!(bytes.starts_with(b"\x89PNG"));
    // One that isn't there, and one that leads out.
    assert!(b.core.book_picture("book:nowhere.png").is_none());
    b.settle();
    assert_eq!(b.core.book_picture("book:nowhere.png"), Some(None));
    assert_eq!(b.core.book_picture("https://example.com/a.png"), Some(None));
}

#[test]
fn a_book_that_doesnt_open_says_why() {
    for (name, says) in [
        ("adobe", "This book is locked"),
        ("lcp", "This book is locked"),
        ("cut-off", "Blaze can't read this book"),
        ("just-a-zip", "This isn't a book"),
    ] {
        let b = open(name);
        assert_eq!(b.core.text_trouble().map(|t| t.0), Some(says), "{name}");
        assert!(b.core.text_page().is_none());
    }
}

/// A part without a word in it is no blank page that somebody has to get past.
#[test]
fn an_empty_part_is_gone_past() {
    use crate::book::tests::book_of;
    let (one, none): (&[u8], &[u8]) = (b"<p>One</p>", b"<html><body>\n</body></html>");
    let two: &[u8] = b"<p>Two</p>";
    let mut b = byte_files(&[("a.epub", &book_of(&[none, one, none, none, two, none]))]);
    assert_eq!(page(&b.core), "One\n");
    assert!(b.core.book_turn(true));
    b.settle();
    assert_eq!(page(&b.core), "Two\n");
    let ways = |b: &Bench| {
        leads_on(&b.core)
            .into_iter()
            .map(|l| l.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(ways(&b), ["Back", "Next"]);
    // Nobody knew that there's nothing after it. Now the line says so, and the key has nothing to do there.
    b.core.book_turn(true);
    b.settle();
    assert_eq!(
        (page(&b.core), ways(&b)),
        ("Two\n".into(), vec!["Back".into()])
    );
    assert!(!b.core.book_turn(true));
    assert!(b.core.book_turn(false));
    b.settle();
    assert_eq!(page(&b.core), "One\n");
    b.core.book_turn(false);
    b.settle();
    assert_eq!(
        (page(&b.core), ways(&b)),
        ("One\n".into(), vec!["Next".into()])
    );
    assert!(!b.core.book_turn(false));
}

/// A chapter that was asked for first doesn't take away the place that somebody has clicked since.
/// A book can have thousands of those, and each is read from its beginning.
#[test]
fn a_book_of_empty_parts_isnt_read_to_its_end() {
    let mut parts: Vec<&[u8]> = vec![b"<html><body><p> </p></body></html>"; 250];
    parts.push(b"<html><body><p>Words at last</p></body></html>");
    let file = crate::book::tests::book_of(&parts);
    let mut b = byte_files(&[("a.epub", &file)]);
    b.settle();
    assert!(page(&b.core).contains("There's nothing to show in this part."));
    // The next press goes on from there.
    for _ in 0..3 {
        b.core.book_turn(true);
        b.settle();
    }
    assert!(page(&b.core).contains("Words at last"), "{}", page(&b.core));
}

#[test]
fn the_last_click_counts() {
    let mut b = open("everything");
    let runs: Vec<_> = {
        let page = b.core.text_page().unwrap();
        page.blocks.iter().flat_map(|b| b.words.clone()).collect()
    };
    let link = |text: &str| runs.iter().find(|r| r.text == text).unwrap().link.clone();
    let before = b.core.text_page_number();
    assert_eq!(b.core.follow_link(&link("a place in it")), Leads::Nowhere);
    assert!(matches!(b.core.follow_link(&link("¹")), Leads::Block(_)));
    b.settle();
    std::thread::sleep(Duration::from_millis(100));
    b.settle();
    assert_eq!(b.core.text_page_number(), before, "the same page");
}

/// Whoever holds the key goes past the books without opening one. A tap opens its book at once, and so does letting go.
#[test]
fn a_book_that_somebody_only_goes_past_isnt_opened() {
    use crate::blaze_key::BlazeKey;
    use crate::Action;
    let mut b = open("mimetype-last");
    let asks = |b: &mut Bench, held: Option<u64>| {
        b.core.text_view.open = None;
        b.core.held.clear();
        b.core.now = Instant::now();
        if let Some(ms) = held {
            b.core.held.insert(BlazeKey::Space, Action::Next);
            b.core.hold_start = b.core.now.checked_sub(Duration::from_millis(ms));
            b.core.initial_delay = Duration::from_millis(400);
        }
        b.core.tick_text_file(b.core.now);
        b.core.reading().unwrap().asks.is_some()
    };
    assert!(asks(&mut b, None));
    assert!(asks(&mut b, Some(50)), "a tap");
    assert!(!asks(&mut b, Some(900)), "held");
    b.core.held.clear();
    b.settle();
    assert!(page(&b.core).starts_with("The first chapter"));
}

/// A part that can't be read and one that's too long say so, and the book goes on after them.
#[test]
fn a_part_that_isnt_all_there_says_so() {
    use crate::book::tests::book_of;
    let long = format!(
        "<p>Long</p>{}",
        "<p>x</p>".repeat(crate::book::MOST_IN_A_PART / 8 + 10)
    );
    let mut b = byte_files(&[(
        "a.epub",
        &book_of(&[b"<p>One</p>", long.as_bytes(), b"<p>Two</p>"]),
    )]);
    b.core.book_turn(true);
    b.settle();
    while b.core.reading().unwrap().page + 1 < b.core.reading().unwrap().pages.len() {
        b.core.book_turn(true);
        b.settle();
    }
    let all = words(b.core.text_page().unwrap());
    assert!(
        all.contains("This part is too long to be shown whole."),
        "{}",
        all.len()
    );
    b.core.book_turn(true);
    b.settle();
    assert_eq!(page(&b.core), "Two\n");
}

/// A book is a document like a text, and whoever goes on and comes back is where they were.
#[test]
fn a_book_is_one_file_among_others() {
    let mut b = byte_files(&[("a.epub", &book("mimetype-last")), ("b.txt", b"words")]);
    assert!(b.core.item_is_text(0) && is_book("A.EPUB") && !is_book("epub"));
    b.core.book_turn(true);
    b.settle();
    b.core.mark_resolved(1);
    b.settle();
    assert!(b.core.book().is_none() && b.core.text_page().is_none());
    assert_eq!(b.texts(), ["words"]);
    b.core.mark_resolved(0);
    b.settle();
    assert_eq!(page(&b.core), "The second chapter\nAnd here it ends.\n");
    assert_eq!(b.core.page_begins(), Begins::Own, "the host knows where");
}

#[test]
fn details_say_what_book_it_is() {
    let mut b = open("everything");
    let rows = b.core.text_rows(0).into_iter();
    let rows = rows.filter_map(|row| match row {
        DetailRow::Pair { label, value } => Some(format!("{label}: {value}")),
        _ => None,
    });
    let rows: Vec<_> = rows.collect();
    assert!(rows.contains(&"Format: EPUB 3".to_string()), "{rows:?}");
    assert!(rows.contains(&"Parts: 2".to_string()), "{rows:?}");
    assert!(!rows
        .iter()
        .any(|r| r.starts_with("Lines") || r.starts_with("Encoding")));
    assert_eq!(b.core.text_size_in_line().as_deref(), Some("Part 1 of 2"));
    // It says for itself which encoding each part has, and choosing one doesn't take its page away.
    assert!(b.core.text_is_book() && b.core.text_encoding().is_none());
    let other = Some(crate::text_file::encoding::Encoding::Utf8);
    b.core.choose_text_encoding(other);
    b.settle();
    assert!(b.core.text_page().is_some());
}

/// Books of the other kinds go the same way.
#[test]
fn a_fictionbook_opens_too() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
    let bytes = std::fs::read(format!("{folder}everything.fb2")).unwrap();
    let mut b = byte_files(&[("a.fb2", &bytes)]);
    assert_eq!(b.core.book_says().as_deref(), Some("Part 1 of 5"));
    assert!(shows(&mut b).is_some(), "its cover is a photo");
    b.core.book_turn(true);
    shows(&mut b);
    assert!(page(&b.core).starts_with("Chapter\n"), "{}", page(&b.core));
}

/// RTF goes the way of Markdown: its page comes first, and the source is one click away.
#[test]
fn an_rtf_is_a_page_with_a_source() {
    use super::super::text_forms::Side;
    let text = r"{\rtf1\ansi\pard\b Dear\b0  reader\par And goodbye\par}";
    let mut b = byte_files(&[("a.rtf", text.as_bytes())]);
    assert_eq!(
        words(b.core.text_page().unwrap()),
        "Dear reader\nAnd goodbye\n"
    );
    assert_eq!(
        b.core.text_sides().map(|s| (s.preview, s.now)),
        Some((true, Side::Preview))
    );
    b.core.show_side(Side::Source);
    b.settle();
    assert!(b.texts()[0].starts_with("{\\rtf1"));
}

/// What stands between the arrows: the chapter's name from the contents, and how far it is.
#[test]
fn the_end_of_a_page_says_where_somebody_is() {
    let mut b = open("everything");
    let ways = |b: &Bench| {
        b.core
            .text_page()
            .unwrap()
            .blocks
            .last()
            .unwrap()
            .ways
            .clone()
            .unwrap()
    };
    let parts = b.core.book().unwrap().parts.len();
    let named = b
        .core
        .book()
        .unwrap()
        .contents
        .iter()
        .find(|l| l.part == Some(1))
        .map(|l| l.title.clone());
    let first = ways(&b);
    assert_eq!(
        (first.part, first.parts, first.back, first.next),
        (1, parts, false, true)
    );
    assert!(b.core.book_turn(true));
    b.settle();
    let second = ways(&b);
    assert_eq!((second.part, second.back), (2, true));
    assert_eq!(Some(second.title), named.or(Some(String::new())));
    // It isn't a part of the text, for whoever copies or looks for something.
    assert!(!b.texts().iter().any(|t| t.contains("2 of")));
}

/// A book with these pages: a colour for one that's a picture, and words for the others.
fn made_of(pages: &[Result<[u8; 3], &str>]) -> Vec<u8> {
    use crate::book::attack_tests::{epub, package};
    let (mut files, mut items, mut spine) = (Vec::new(), String::new(), String::new());
    for (n, page) in pages.iter().enumerate() {
        // The names go the other way than the book.
        let name = format!("p{:03}", 900 - n);
        let html = match page {
            Ok(colour) => {
                let png = image::RgbImage::from_pixel(8, 12, image::Rgb(*colour));
                let mut bytes = std::io::Cursor::new(Vec::new());
                png.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
                files.push((format!("{name}.png"), bytes.into_inner()));
                format!("<html><body><div><img src=\"{name}.png\" alt=\"Page {n}\"/></div></body></html>")
            }
            Err(words) => format!("<html><body><p>{words}</p></body></html>"),
        };
        files.push((format!("{name}.xhtml"), html.into_bytes()));
        items += &format!("<item id=\"i{n}\" href=\"{name}.xhtml\"/>");
        spine += &format!("<itemref idref=\"i{n}\"/>");
    }
    let all = package(&items, &format!("<spine>{spine}</spine>"));
    let files: Vec<_> = files.iter().map(|(n, b)| (&**n, &**b)).collect();
    epub("b.opf", &all, &files)
}

#[test]
fn p_goes_into_a_comic_as_into_an_archive() {
    use contract::CoreEffect::BeginArchiveOpen;
    let words = "Somebody has written all of these words, and they're more than a dozen, so this is no picture";
    let colours: Vec<[u8; 3]> = (0..6).map(|n| [40 * n, 0, 200]).collect();
    let mut pages: Vec<_> = colours.iter().map(|c| Ok(*c)).collect();
    pages.insert(1, Err(words));
    let mut b = byte_files(&[("a.epub", &made_of(&pages)), ("b.txt", b"words")]);
    b.settle();
    assert!(b.core.comic_openable(0));
    b.core.toggle_play_pause();
    let path = b.folder().join("a.epub");
    let opens =
        |e: &contract::CoreEffect| matches!(e, BeginArchiveOpen { path: p, .. } if *p == path);
    assert!(b.core.effects.iter().any(opens));
    b.core.begin_archive_open(path.clone(), None);
    let end = Instant::now() + Duration::from_secs(20);
    while b.core.source.container().is_none() && Instant::now() < end {
        b.core.poll_archive_load();
        std::thread::sleep(Duration::from_millis(2));
    }
    // The pictures alone, in the book's order and not in that of their names.
    let source = Arc::clone(&b.core.source);
    assert_eq!((source.len(), source.name(0)), (6, "Page 1.png"));
    for (n, colour) in colours.iter().enumerate() {
        let page = crate::engine::decode_item(source.as_ref(), n, None, false).unwrap();
        assert_eq!(page.pixels[..3], colour[..], "page {n}");
    }
    assert_eq!(b.core.archive_title().as_deref(), Some("a.epub"));
}

#[test]
fn a_novel_with_a_cover_is_no_comic() {
    let text = "It was a dark and stormy night, and somebody had to write a whole chapter about the weather";
    let red = Ok([200, 0, 0]);
    let novel = made_of(&[red, Err(text), Err(text), red, red, red]);
    let short = made_of(&[red, red]);
    for file in [novel, short] {
        let mut b = byte_files(&[("a.epub", &file)]);
        b.settle();
        assert!(!b.core.comic_openable(0));
        b.core.effects.clear();
        b.core.toggle_play_pause();
        let opens =
            |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::BeginArchiveOpen { .. });
        assert!(!b.core.effects.iter().any(opens));
    }
}

/// Like [`Bench::settle`], with the picture that the decoder has for the item on the screen.
fn shows(b: &mut Bench) -> Option<[u8; 3]> {
    b.settle();
    if b.core.text_view.turns.is_some() {
        // No window draws here, so the frame is there as soon as it's asked for.
        b.core.presented_epoch = Some(b.core.content_epoch);
        b.settle();
    }
    let item = b.core.displayed_item?;
    let image = crate::engine::decode_item(b.core.source.as_ref(), item, None, false).ok()?;
    (!b.core.item_is_text(item)).then(|| [image.pixels[0], image.pixels[1], image.pixels[2]])
}

/// "A page that's only a picture behaves like a photo", by the page and not by the book.
#[test]
fn a_page_thats_only_a_picture_is_a_photo() {
    let (red, blue) = ([200, 0, 0], [0, 0, 200]);
    let words = "Somebody has written all of these words, and they're more than a dozen, so this is no picture";
    let file = made_of(&[Ok(red), Err(words), Ok(blue), Ok(red)]);
    let mut b = byte_files(&[("a.epub", &file), ("b.txt", b"words")]);
    assert_eq!(shows(&mut b), Some(red), "the cover");
    assert!(b.core.book_shows_a_photo() && !b.core.text_presented());
    assert_eq!(
        (b.core.text_page_number(), b.core.text_page().is_none()),
        (0, true)
    );
    let ways = b.core.book_photo_ways().unwrap();
    assert_eq!(
        (ways.part, ways.parts, ways.back, ways.next),
        (1, 4, false, true)
    );
    assert!(
        b.core.content_insets.bottom > 0,
        "the arrows have their room"
    );
    assert_eq!(b.core.host_insets().bottom, 0);
    // For everybody else the file is the book that it was.
    assert_eq!(
        crate::video::file_kind(b.core.source.as_ref(), 0),
        LibraryItemKind::Text(TextKind::Document)
    );
    assert!(crate::video::is_book(b.core.source.as_ref(), 0));
    b.key(BlazeKey::PageDown);
    assert_eq!(shows(&mut b), None);
    assert!(page(&b.core).starts_with("Somebody has written"));
    assert_eq!(
        (b.core.content_insets.bottom, b.core.book_photo_ways()),
        (0, None)
    );
    // On a page of words the host knows when its end is there.
    assert!(b.core.book_turn(true));
    assert_eq!(shows(&mut b), Some(blue));
    b.key(BlazeKey::PageDown);
    assert_eq!(shows(&mut b), Some(red), "from a photo to a photo");
    let ways = b.core.book_photo_ways().unwrap();
    assert_eq!((ways.part, ways.next), (4, false));
    b.key(BlazeKey::PageUp);
    assert_eq!(shows(&mut b), Some(blue));
    // Another file, and back: it's where it was.
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(
        (b.texts(), b.core.content_insets.bottom),
        (vec!["words".to_string()], 0)
    );
    let path = b.folder().join("a.epub");
    assert!(!crate::book::photo::is_on(&path), "nothing is left of it");
    b.core.mark_resolved(0);
    assert_eq!(shows(&mut b), Some(blue));
    drop(b);
    assert!(!crate::book::photo::is_on(&path));
}

/// No window draws here, so a file is on the screen as soon as it's asked for.
fn goes_to(b: &mut Bench, item: usize) {
    (b.core.displayed_item, b.core.target_item) = (Some(item), Some(item));
    b.settle();
}

/// Four chapters. The second has two parts of its own, and the first of those one more.
fn with_contents() -> Vec<u8> {
    use crate::book::attack_tests::{epub, package};
    let line = |part: usize, title: &str, more: &str| {
        format!("<li><a href=\"p{part}.xhtml\">{title}</a>{more}</li>")
    };
    let deep = line(3, "Load", "");
    let inner = line(2, "A shelf", &format!("<ol>{deep}</ol>"))
        + "<li><a href=\"p1.xhtml#x\">The start</a></li>";
    let nav = [
        line(0, "Before", ""),
        line(1, "Setting up", &format!("<ol>{inner}</ol>")),
        line(4, "Memory", ""),
    ]
    .concat();
    let nav = format!("<html><body><nav epub:type=\"toc\"><ol>{nav}</ol></nav></body></html>");
    let mut files = vec![("nav.xhtml".to_string(), nav.into_bytes())];
    let mut items = "<item id=\"n\" href=\"nav.xhtml\" properties=\"nav\"/>".to_string();
    let mut spine = String::new();
    for n in 0..5 {
        let words = format!("<html><body><p>Part {n}</p><p id=\"x\">More of it.</p></body></html>");
        files.push((format!("p{n}.xhtml"), words.into_bytes()));
        items += &format!("<item id=\"i{n}\" href=\"p{n}.xhtml\"/>");
        spine += &format!("<itemref idref=\"i{n}\"/>");
    }
    let all = package(&items, &format!("<spine>{spine}</spine>"));
    let files: Vec<_> = files.iter().map(|(n, b)| (&**n, &**b)).collect();
    epub("b.opf", &all, &files)
}

fn contents(core: &AppCore) -> Vec<String> {
    let rows = core.book_contents().map(|c| c.rows).unwrap_or_default();
    rows.iter()
        .map(|r| {
            let sign = match r.open {
                Some(true) => "v ",
                Some(false) => "> ",
                None => "",
            };
            let here = if r.here { " *" } else { "" };
            format!("{}{sign}{}{here}", " ".repeat(r.level.into()), r.title)
        })
        .collect()
}

#[test]
fn p_opens_the_contents_of_a_book() {
    let book = with_contents();
    let mut b = byte_files(&[("a.epub", &book), ("b.epub", &book), ("c.txt", b"words")]);
    assert!(!b.core.book_contents_shown() && b.core.book_contents_seq() == 0);
    assert!(b.core.book_has_contents());
    b.core.toggle_play_pause();
    b.settle();
    assert!(b.core.book_contents_shown());
    let begins = [
        "Before *",
        "v Setting up",
        " > A shelf",
        " The start",
        "Memory",
    ];
    assert_eq!(contents(&b.core), begins);
    // Somebody goes on, and what's folded around the part opens.
    let seq = b.core.book_contents_seq();
    b.core.book_go_to(3, "");
    b.settle();
    assert_ne!(b.core.book_contents_seq(), seq);
    let all = [
        "Before",
        "v Setting up",
        " v A shelf",
        "  Load *",
        " The start",
        "Memory",
    ];
    assert_eq!(contents(&b.core), all);
    // A click on a line that leads into the middle of a part is there, also with the part's own line before it.
    b.core.book_contents_go(4);
    b.settle();
    assert!(page(&b.core).starts_with("Part 1"));
    assert!(contents(&b.core)[4].ends_with("The start *"));
    assert!(matches!(b.core.page_begins(), Begins::Block(1)));
    // What's folded is gone, and where somebody is stays what it is.
    b.core.book_contents_fold(1);
    b.settle();
    assert_eq!(contents(&b.core), ["Before", "> Setting up", "Memory"]);
    // The next book has its own, and a text has none: the pane goes with them.
    goes_to(&mut b, 1);
    assert!(b.core.book_contents_shown());
    assert_eq!(contents(&b.core), begins);
    goes_to(&mut b, 2);
    assert!(!b.core.folder_tree_open && !b.core.book_has_contents());
}

/// P and P again, and the pane is as it was.
#[test]
fn the_contents_give_the_pane_back() {
    use crate::overlay::LeftTab;
    let mut b = byte_files(&[("a.epub", &with_contents()), ("b.txt", b"words")]);
    b.core.native_thumbs = true;
    b.core.toggle_thumbnails();
    for leave in [false, true] {
        b.core.toggle_play_pause();
        b.settle();
        assert!(b.core.book_contents_shown() && !b.core.thumbs_visible());
        match leave {
            true => goes_to(&mut b, 1),
            false => b.core.toggle_play_pause(),
        }
        b.settle();
        assert!(b.core.thumbs_visible(), "{leave}");
    }
    // Another tab that somebody has chosen stays.
    goes_to(&mut b, 0);
    b.core.toggle_play_pause();
    b.core.toggle_folder_tree();
    b.settle();
    assert_eq!(
        (b.core.left_tab, b.core.folder_tree_open),
        (LeftTab::Folders, true)
    );
    b.core.toggle_play_pause();
    b.core.toggle_play_pause();
    b.settle();
    assert_eq!(
        (b.core.left_tab, b.core.folder_tree_open),
        (LeftTab::Folders, true)
    );
}
