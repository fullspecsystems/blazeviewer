use std::io::{Cursor, Write};
use std::time::Instant;

use super::epub::{Epub, Zipped};
use super::html::Chapter;
use super::*;
use crate::text_file::markdown::{Block, Kind};

type Opened = Epub<Zipped<Cursor<Vec<u8>>>>;

/// One of Rachula's made-up books. What each is for stands in the manifest of her corpus.
fn file(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
    std::fs::read(format!("{folder}{name}.epub")).unwrap()
}

fn open_bytes(bytes: Vec<u8>) -> Result<Opened, Trouble> {
    Epub::open(Zipped::open(Cursor::new(bytes))?)
}

fn open(name: &str) -> Result<Opened, Trouble> {
    open_bytes(file(name))
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let how = zip::write::SimpleFileOptions::default();
        zip.start_file(*name, how).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A book of these chapters, as plain as it can be.
pub(crate) fn book_of(chapters: &[&[u8]]) -> Vec<u8> {
    let names: Vec<String> = (0..chapters.len()).map(|n| format!("{n}.xhtml")).collect();
    let items = names.iter().enumerate();
    let items = items.map(|(n, name)| {
        format!("<item id=\"i{n}\" href=\"{name}\" media-type=\"application/xhtml+xml\"/>")
    });
    let refs = (0..chapters.len()).map(|n| format!("<itemref idref=\"i{n}\"/>"));
    let package = format!(
        "<package version=\"3.0\"><metadata/><manifest>{}</manifest><spine>{}</spine></package>",
        items.collect::<String>(),
        refs.collect::<String>()
    );
    let container =
        br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#;
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", container),
        ("book.opf", package.as_bytes()),
    ];
    files.extend(
        names
            .iter()
            .map(String::as_str)
            .zip(chapters.iter().copied()),
    );
    zip(&files)
}

/// A book with these chapters, and a picture beside them.
fn with_chapters(bodies: &[&str]) -> Vec<u8> {
    let (mut items, mut spine) = (String::new(), String::new());
    let mut pages = Vec::new();
    for (n, body) in bodies.iter().enumerate() {
        items += &format!("<item id='i{n}' href='p{n}.xhtml' media-type='application/xhtml+xml'/>");
        spine += &format!("<itemref idref='i{n}'/>");
        pages.push((
            format!("p{n}.xhtml"),
            format!("<html><body>{body}</body></html>"),
        ));
    }
    let opf = format!("<package version='3.0'><metadata/><manifest>{items}</manifest><spine>{spine}</spine></package>");
    let container = "<container><rootfiles><rootfile full-path='b.opf'/></rootfiles></container>";
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", container.as_bytes()),
        ("b.opf", opf.as_bytes()),
        ("a.png", b"\x89PNG\r\n\x1a\n"),
    ];
    files.extend(pages.iter().map(|(n, p)| (&**n, p.as_bytes())));
    zip(&files)
}

fn said(words: &[crate::text_file::markdown::Run]) -> String {
    words.iter().map(|r| r.text.as_str()).collect()
}

fn blocks(chapter: &Chapter) -> Vec<&Block> {
    chapter.pages.iter().flat_map(|p| &p.blocks).collect()
}

/// All words of a book, a line for each block, and the cells of a table with a bar between them.
fn text(epub: &mut Opened) -> String {
    let mut all = String::new();
    for part in 0..epub.book.parts.len() {
        let Some((chapter, _)) = epub.chapter(part) else {
            all.push_str("(can't be read)\n");
            continue;
        };
        for block in blocks(&chapter) {
            for row in &block.rows {
                let cells: Vec<String> = row.iter().map(|c| said(c)).collect();
                all += &(cells.join(" | ") + "\n");
            }
            if block.rows.is_empty() {
                all += &format!(
                    "{}{}{}\n",
                    block.marker,
                    if block.marker.is_empty() { "" } else { " " },
                    said(&block.words)
                );
            }
        }
    }
    all
}

#[test]
#[ignore = "prints what every made-up book has, to look at"]
fn show_them_all() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books");
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|f| f.file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        let begun = Instant::now();
        match open(name.trim_end_matches(".epub")) {
            Err(why) => println!("=== {name}: {why:?}"),
            Ok(mut epub) => {
                let b = &epub.book;
                println!(
                    "=== {name}: {:?} by {:?}, {}, {}, cover {:?}, {} parts, more {}, {} lines",
                    b.title,
                    b.author,
                    b.language,
                    b.format,
                    b.cover,
                    b.parts.len(),
                    b.more,
                    b.contents.len()
                );
                for line in b.contents.iter().take(6) {
                    println!(
                        "    {}{} -> {:?}#{}",
                        "  ".repeat(line.level as usize),
                        line.title,
                        line.part,
                        line.name
                    );
                }
                let all = match epub.book.parts.len() > 50 {
                    true => String::new(),
                    false => text(&mut epub),
                };
                let short: String = all.chars().take(1500).collect();
                println!("{short}({} bytes, {:?})", all.len(), begun.elapsed());
            }
        }
    }
}

/// Each does what Rachula's manifest says, as far as it's about the words.
#[test]
fn the_made_up_books_open_as_they_should() {
    for (name, trouble) in [
        ("adobe", Trouble::Locked),
        ("lcp", Trouble::Locked),
        ("no-package", Trouble::Damaged),
        ("package-is-not-xml", Trouble::Damaged),
        ("cut-off", Trouble::Damaged),
        ("empty", Trouble::Damaged),
        ("just-a-zip", Trouble::NoBook),
    ] {
        assert_eq!(open(name).err(), Some(trouble), "{name}");
    }
    let two =
        "The first chapter\nIt begins on a quiet morning.\nThe second chapter\nAnd here it ends.\n";
    let first = "The first chapter\nIt begins on a quiet morning.\n";
    for (name, words) in [
        ("mimetype-last", two),
        ("no-mimetype", two),
        ("only-the-font-is-scrambled", two),
        ("entry-names-lead-out", two),
        ("no-container", first),
        ("no-spine", first),
        ("empty-spine", first),
        ("spine-names-what-is-missing", first),
        ("encodings", "Café “quoted” — done\nCafé “quoted” — done\n"),
        (
            "html-entities",
            "One\u{a0}two — three… é AT&T &nosuchthing;\n",
        ),
        ("entities-from-outside", "[&x;][&y;]\n"),
        (
            "names",
            "Spaces.\nAn umlaut.\nThe name has other capitals than the list says.\n",
        ),
    ] {
        let mut epub = open(name).unwrap_or_else(|why| panic!("{name}: {why:?}"));
        assert_eq!(text(&mut epub), words, "{name}");
    }
}

#[test]
fn a_chapter_has_everything_that_a_novel_has() {
    let mut epub = open("everything").unwrap();
    assert_eq!(epub.book.cover.as_deref(), Some("OEBPS/pictures/red.png"));
    assert_eq!(
        (&*epub.book.title, &*epub.book.format),
        ("A made-up book", "EPUB 3")
    );
    let all = text(&mut epub);
    for line in [
        "x², H₂O, a span and a\nnew line.",
        "• One\n• Two\n3. Three\n4. Four",
        "def f():\n    return   \"three spaces\"",
        "Left | Right\n1 | 2",
        "漢(kan)字(ji)",
        "A note¹, the next chapter",
    ] {
        assert!(all.contains(line), "{line}, in {all}");
    }
    assert!(!all.contains("idden"), "{all}");
    let (chapter, cut) = epub.chapter(0).unwrap();
    assert!(!cut);
    let all = blocks(&chapter);
    let runs = || all.iter().flat_map(|b| &b.words);
    let look = |text: &str| {
        runs()
            .find(|r| r.text == text)
            .unwrap_or_else(|| panic!("{text}"))
    };
    assert!(
        look("bold").bold && look("italic").italic && look("struck").struck && look("code").code
    );
    let quotes: Vec<u8> = all
        .iter()
        .filter(|b| said(&b.words).starts_with("A quote"))
        .map(|b| b.quotes)
        .collect();
    assert_eq!(quotes, [1, 2]);
    // Pictures and links stay in the book, and lead to a place in it.
    let pictures: Vec<&str> = runs()
        .filter(|r| !r.picture.is_empty())
        .map(|r| &*r.picture)
        .collect();
    assert!(
        !pictures.is_empty()
            && pictures
                .iter()
                .all(|p| p.starts_with("book:OEBPS/pictures/")),
        "{pictures:?}"
    );
    assert!(epub
        .picture(pictures[0], 1 << 20)
        .unwrap()
        .starts_with(b"\x89PNG"));
    let links: Vec<&str> = runs()
        .filter(|r| !r.link.is_empty())
        .map(|r| &*r.link)
        .collect();
    let inside: Vec<_> = links.iter().filter_map(|l| epub.place(l)).collect();
    assert!(inside.iter().any(|(part, _)| *part == 1), "{links:?}");
    for (part, name) in inside.into_iter().filter(|(_, name)| !name.is_empty()) {
        let (chapter, _) = epub.chapter(part).unwrap();
        let (page, block) = chapter.places[&name];
        assert!(chapter.pages[page].blocks.len() > block, "{name}");
    }
}

/// The covers of Project Gutenberg are an SVG with the picture in it, and other pictures stand between two paragraphs.
#[test]
fn a_picture_that_stands_alone_is_in_the_middle() {
    let body = "<p>Some words.</p><div><img src='a.png' alt='A cat'/></div>\
        <p>A <img src='a.png' alt='sign'/> in a line.</p><ul><li><img src='a.png'/></li></ul>\
        <figure><img src='a.png'/><figcaption>A cat in a tree</figcaption></figure><p>The end.</p>";
    let cover = "<div><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 800 1200'>\
        <image width='800' height='1200' xlink:href='a.png'/></svg></div>";
    let mut epub = open_bytes(with_chapters(&[cover, body])).unwrap();
    let (first, _) = epub.chapter(0).unwrap();
    assert!(
        super::photo::only_picture(&first).is_some(),
        "the cover is a photo"
    );
    let (second, _) = epub.chapter(1).unwrap();
    assert!(super::photo::only_picture(&second).is_none());
    let all: Vec<(bool, bool)> = blocks(&second)
        .iter()
        .map(|b| (b.words.iter().any(|r| !r.picture.is_empty()), b.centered))
        .collect();
    let (words, line, alone, caption) =
        ((false, false), (true, false), (true, true), (false, true));
    assert_eq!(all, [words, alone, line, line, alone, caption, words]);
}

/// Thirteen ways out of a book. Only a web address leads anywhere, and only with a click.
#[test]
fn nothing_leads_out_of_a_book() {
    for name in ["links-lead-out", "things-that-run"] {
        let mut epub = open(name).unwrap();
        let (chapter, _) = epub.chapter(0).unwrap();
        for run in blocks(&chapter).iter().flat_map(|b| &b.words) {
            for word in [&run.link, &run.picture] {
                let web = word.starts_with("https://")
                    || word.starts_with("http://")
                    || word.starts_with("mailto:");
                let inside = word.starts_with(INSIDE) && !word.contains("..");
                assert!(word.is_empty() || web || inside, "{word}");
            }
        }
    }
    for (link, to) in [
        ("b.xhtml#x", Some(("text/b.xhtml", "x"))),
        ("../a%20b.png", Some(("a b.png", ""))),
        ("#x", Some(("text/a.xhtml", "x"))),
        ("../../a", None),
        ("/etc/passwd", None),
        ("//server/a", None),
        ("file:///etc/passwd", None),
        ("..\\a", None),
        ("%2e%2e/%2e%2e/a", None),
        ("C:/a", None),
        ("a%00b", None),
    ] {
        let found = resolve("text/a.xhtml", link);
        let found = found.as_ref().map(|(a, b)| (&**a, &**b));
        assert_eq!(found, to, "{link}");
    }
}

/// "Is that supposed to be superscript?" (the owner, 2027-01-01). Many books say only what it is, or only how it looks.
#[test]
fn the_number_of_a_note_is_raised() {
    let html = b"<html><head><style>.up { vertical-align: super; font-size: 70% } .down { vertical-align:sub }</style></head><body>\
        <p>One<a epub:type=\"noteref\" href=\"#n\">12</a>, two<a role=\"doc-noteref\" href=\"#n\">3</a>, \
        three<span class=\"up\"><a href=\"#n\">4</a></span>, x<span class=\"down\">5</span>, \
        four<a epub:type=\"noteref\" href=\"#n\">*</a>, <a href=\"#n\">6</a><span class=\"up\">th</span></p><p id=\"n\">A note.</p></body></html>";
    let mut epub = open_bytes(book_of(&[html])).unwrap();
    let (chapter, _) = epub.chapter(0).unwrap();
    let words = said(&blocks(&chapter)[0].words);
    assert_eq!(
        words,
        "One\u{b9}\u{b2}, two\u{b3}, three\u{2074}, x\u{2085}, four*, 6th"
    );
}

/// What a book says about its size isn't believed, and neither is a chapter that never ends.
#[test]
fn a_book_takes_no_more_room_than_it_may() {
    let begun = Instant::now();
    // A chapter of spaces that comes out of the ZIP as 100 MB.
    let mut spaces = b"<html><body><p>Before</p>".to_vec();
    spaces.resize(100 << 20, b' ');
    let bytes = book_of(&[&spaces, b"<html><body><p>The second</p></body></html>"]);
    assert!(bytes.len() < 1 << 20);
    let mut epub = open_bytes(bytes).unwrap();
    let (chapter, cut) = epub.chapter(0).unwrap();
    assert!(cut && said(&blocks(&chapter)[0].words) == "Before");
    let (chapter, cut) = epub.chapter(1).unwrap();
    assert!(!cut && said(&blocks(&chapter)[0].words) == "The second");
    // 150,000 paragraphs, and a paragraph of 12 MB: in pages that a window can lay out.
    let long = "<p>Some words of a story.</p>".repeat(150_000);
    let endless = format!("<p>{}</p>", "word ".repeat(2_400_000));
    let glued = format!("<p>{}</p>", "x".repeat(3 << 20));
    let wide = format!(
        "<table><tr>{}</tr></table><p>After</p>",
        "<td>x</td>".repeat(200_000)
    );
    let deep = "<div>".repeat(100_000) + "At the bottom" + &"</div>".repeat(100_000);
    let all = [long, endless, glued, wide, deep];
    let bytes: Vec<&[u8]> = all.iter().map(|t| t.as_bytes()).collect();
    let mut epub = open_bytes(book_of(&bytes)).unwrap();
    for (part, letters) in [
        (0, 22 * 150_000),
        (1, 5 * 2_400_000),
        (2, 3 << 20),
        (3, 200_000),
        (4, 13),
    ] {
        let (chapter, _) = epub.chapter(part).unwrap();
        let mut all = 0;
        for page in &chapter.pages {
            assert!(page.blocks.len() <= 10_001, "{part}");
            let long: usize = page.blocks.iter().map(|b| said(&b.words).len()).sum();
            assert!(long < 1 << 20, "{part}: {long}");
            assert!(page.blocks.iter().all(|b| said(&b.words).len() <= 65 << 10));
            all += long;
        }
        assert!(
            all.abs_diff(letters) * 20 < letters || part >= 3 && all >= letters,
            "{part}: {all}"
        );
    }
    assert!(begun.elapsed().as_secs() < 60, "{:?}", begun.elapsed());
}

/// Most of a book's italics can be in its style sheet.
#[test]
fn a_little_of_the_style_sheet_counts() {
    let chapter: &[u8] = b"<html><head><style>.i{font-style:italic} .gone{display:none}</style></head>
        <body><p>A <span class='i'>whisper</span>, <span class=\"gone\">nothing</span>and <em>more</em>.</p></body></html>";
    let mut epub = open_bytes(book_of(&[chapter])).unwrap();
    let (chapter, _) = epub.chapter(0).unwrap();
    let words = &blocks(&chapter)[0].words;
    assert_eq!(said(words), "A whisper, and more.");
    let italic: String = words
        .iter()
        .filter(|r| r.italic)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(italic, "whispermore");
}

/// `BOOKS=folder`: every book in there, with numbers only. No title and no word of any is printed.
#[test]
#[ignore = "a measurement, for books that aren't in the repository"]
fn count_the_books_of_a_folder() {
    let folder = std::env::var("BOOKS").expect("BOOKS=folder");
    let all = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|f| f.path());
    for (n, path) in all
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(crate::text_file::names::is_book)
                && p.is_file()
        })
        .enumerate()
    {
        let begun = Instant::now();
        let mut epub = match shelf::open_book(Box::new(std::fs::File::open(&path).unwrap())) {
            Ok(epub) => epub,
            Err(why) => {
                println!("book {n}: {why:?}");
                continue;
            }
        };
        let opened = begun.elapsed();
        let (mut slowest, mut longest, mut pages, mut blocks, mut words) =
            (Default::default(), 0, 0, 0, 0);
        let (mut unread, mut dead, mut links, mut pictures, mut lost) = (0, 0, 0, 0, 0);
        let (mut italic, mut own, mut all_titles) = (0, 0, 0);
        for part in 0..epub.book().parts.len() {
            let begun = Instant::now();
            let Some((mut chapter, _)) = epub.chapter(part) else {
                unread += 1;
                continue;
            };
            let titles = |c: &Chapter| {
                let blocks = c.pages.iter().flat_map(|p| &p.blocks);
                blocks.filter(|b| b.kind == Kind::Heading).count()
            };
            own += titles(&chapter);
            headings::from_contents(&mut chapter, &epub.book().contents, part);
            all_titles += titles(&chapter);
            slowest = begun.elapsed().max(slowest);
            pages += chapter.pages.len();
            for page in &chapter.pages {
                blocks += page.blocks.len();
                longest = longest.max(page.blocks.len());
                for run in page
                    .blocks
                    .iter()
                    .flat_map(|b| b.words.iter().chain(b.rows.iter().flatten().flatten()))
                {
                    words += run.text.split_whitespace().count();
                    italic += usize::from(run.italic);
                    links += usize::from(!run.link.is_empty());
                    if let Some((to, name)) = run
                        .link
                        .strip_prefix(INSIDE)
                        .and_then(|l| l.split_once('#'))
                    {
                        let here = to == part.to_string() && !name.is_empty();
                        dead += usize::from(here && !chapter.places.contains_key(name));
                    }
                    if run.picture.starts_with(INSIDE) {
                        pictures += 1;
                        lost += usize::from(epub.picture(&run.picture, 64 << 20).is_none());
                    }
                }
            }
        }
        let b = epub.book();
        let (parts, lines) = (b.parts.len(), b.contents.len());
        let leads = b.contents.iter().filter(|l| l.part.is_some()).count();
        println!(
            "book {n} ({}): opened in {opened:.1?}, {parts} parts, {lines} lines of contents ({leads} lead somewhere), {pages} pages, {blocks} blocks (most {longest}), {words} words, {italic} italic, {own} headings of its own and {all_titles} in all, {links} links ({dead} dead), {pictures} pictures ({lost} lost), {unread} unread, slowest {slowest:.1?}, cover {}, fixed {}",
            b.format,
            b.cover.is_some(),
            b.fixed
        );
    }
}
