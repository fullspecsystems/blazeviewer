use super::super::text_file::tests::{byte_files, Bench};
use super::*;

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
    let last = core.text_page().unwrap().blocks.last().unwrap();
    let links = last.words.iter().filter(|r| r.link.len() > 1);
    links.map(|r| (r.text.clone(), r.link.clone())).collect()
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
    assert_eq!(text, "Next ›");
    assert_eq!(b.core.follow_link(link), Leads::Nowhere);
    b.settle();
    assert_eq!(page(&b.core), "The second chapter\nAnd here it ends.\n");
    assert_eq!(b.core.page_begins(), Begins::Top);
    assert_ne!(b.core.text_page_key(), key);
    assert_ne!(b.core.text_page_number(), number);
    assert!(!b.core.book_turn(true), "the book is over");
    assert_eq!(leads_on(&b.core)[0].0, "‹ Back");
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
    assert!(matches!(b.core.follow_link(&link("1")), Leads::Block(n) if n > 0));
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
    b.core.book_turn(true);
    b.settle();
    assert_eq!(
        (page(&b.core), b.core.book_turn(false)),
        ("Two\n".into(), true)
    );
    b.settle();
    assert_eq!(page(&b.core), "One\n");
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
    let cover = b.core.text_page().unwrap().blocks[0].words[0]
        .picture
        .clone();
    assert!(b.core.book_picture(&cover).is_none());
    b.settle();
    assert!(b.core.book_picture(&cover).unwrap().is_some());
    b.core.book_turn(true);
    b.settle();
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
