//! Files that are made to fill the memory or to keep a worker busy, from a review of 2027-01-01. Each test builds its file in memory, and nothing may take longer or need
//! more than [`LONGEST`] and [`MOST`] say. They have to run alone, as all tests together share one count of the memory:
//!
//! `cargo test --release -p blaze-app-core --lib -- attack_ --ignored --nocapture --test-threads=1`

use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use super::epub::{Epub, Zipped};
use super::fb2::Fb2;
use super::kindle::Kindle;
use super::shelf::open_book;
use super::*;
use crate::text_file::rtf;

/// In a release build on a fast Mac that does nothing else. A slow PC needs five times as long.
const LONGEST: Duration = Duration::from_secs(2);
const MOST: usize = 400 << 20;

fn mb(bytes: usize) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

fn measure<T>(what: &str, size: usize, f: impl FnOnce() -> T) -> T {
    let before = crate::test_memory::begins();
    let begun = Instant::now();
    let out = f();
    let took = begun.elapsed();
    let peak = crate::test_memory::peak().saturating_sub(before);
    println!(
        "ATTACK {what}: file {:.3} MB, {took:.2?}, peak {:.0} MB",
        mb(size),
        mb(peak)
    );
    assert!(took < LONGEST, "{what}: {took:?}");
    assert!(peak < MOST, "{what}: {:.0} MB", mb(peak));
    out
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

/// An EPUB whose package file is called `opf`, with this package and these other files.
pub(crate) fn epub(opf: &str, package: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let container =
        format!("<container><rootfiles><rootfile full-path=\"{opf}\"/></rootfiles></container>");
    let mut all: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", container.as_bytes()),
        (opf, package.as_bytes()),
    ];
    all.extend(files);
    zip(&all)
}

pub(crate) fn package(manifest: &str, spine: &str) -> String {
    format!("<package version=\"3.0\"><metadata/><manifest>{manifest}</manifest>{spine}</package>")
}

type Opened = Epub<Zipped<Cursor<Vec<u8>>>>;

fn open(bytes: Vec<u8>) -> Result<Opened, Trouble> {
    Epub::open(Zipped::open(Cursor::new(bytes))?)
}

/// Opens a book of one chapter and reads that.
fn chapter(what: &str, html: &str) -> html::Chapter {
    let file = tests::book_of(&[html.as_bytes()]);
    let size = file.len();
    let what = format!("{what}, {:.1} MB unpacked", mb(html.len()));
    let chapter = measure(&what, size, || {
        let mut book = open(file).unwrap();
        book.chapter(0).unwrap().0
    });
    let blocks: usize = chapter.pages.iter().map(|p| p.blocks.len()).sum();
    println!("       {} pages, {blocks} blocks", chapter.pages.len());
    chapter
}

fn long_folder(size: usize) -> String {
    "d".repeat(size)
}

// ---------------------------------------------------------------------------------------------------------------- EPUB

#[test]
#[ignore]
fn attack_epub_01_items_below_a_long_folder() {
    let folder = long_folder(65_000);
    for n in [1_000, 4_000, 16_000] {
        let items = "<item href=\"a\"/>".repeat(n);
        let package = package(
            &(items + "<item id=\"i\" href=\"a.html\"/>"),
            "<spine><itemref idref=\"i\"/></spine>",
        );
        let chapter = format!("{folder}/a.html");
        let file = epub(
            &format!("{folder}/b.opf"),
            &package,
            &[(&chapter, b"<p>a</p>")],
        );
        measure(
            &format!("{n} files in the list of a package below a folder of 65,000 letters"),
            file.len(),
            || _ = open(file.clone()),
        );
    }
    let folder = "d/".repeat(32_000);
    for n in [1_000, 4_000] {
        let items = "<item href=\"../a\"/>".repeat(n);
        let package = package(
            &(items + "<item id=\"i\" href=\"a.html\"/>"),
            "<spine><itemref idref=\"i\"/></spine>",
        );
        let chapter = format!("{folder}a.html");
        let file = epub(
            &format!("{folder}b.opf"),
            &package,
            &[(&chapter, b"<p>a</p>")],
        );
        measure(
            &format!("{n} files in the list, below 32,000 folders"),
            file.len(),
            || _ = open(file.clone()),
        );
    }
}

#[test]
#[ignore]
fn attack_epub_02_a_spine_of_one_file_with_a_long_name() {
    let name = long_folder(65_000) + ".html";
    for n in [1_000, 5_000, 10_000] {
        let package = package(
            &format!("<item id=\"i\" href=\"{name}\"/>"),
            &format!("<spine>{}</spine>", "<itemref idref=\"i\"/>".repeat(n)),
        );
        let file = epub("b.opf", &package, &[(&name, b"<p>a</p>")]);
        measure(
            &format!("{n} times the same part with a name of 65,000 letters"),
            file.len(),
            || {
                // As `Shelf::read` does for the window.
                _ = open(file.clone()).map(|book| book.book().clone());
            },
        );
    }
}

#[test]
#[ignore]
fn attack_epub_03_pictures_and_links_of_a_chapter_below_a_long_folder() {
    let folder = long_folder(65_000);
    let name = format!("{folder}/c.html");
    for (what, one, counts) in [
        (
            "pictures",
            "<img src=\"a.png\"/>",
            [2_000, 8_000, 20_000].as_slice(),
        ),
        ("links", "<a href=\"a\">", [2_000, 8_000, 32_000].as_slice()),
    ] {
        for &n in counts {
            let html = format!("<p>a</p>{}", one.repeat(n));
            let package = package(
                &format!("<item id=\"i\" href=\"{name}\"/>"),
                "<spine><itemref idref=\"i\"/></spine>",
            );
            let file = epub("b.opf", &package, &[(&name, html.as_bytes())]);
            measure(
                &format!("{n} {what} in a chapter below a folder of 65,000 letters"),
                file.len(),
                || {
                    _ = open(file.clone()).map(|mut book| book.chapter(0));
                },
            );
        }
    }
}

#[test]
#[ignore]
fn attack_epub_04_many_locked_files_and_many_parts() {
    let locked = "<cipherreference URI=\"b\"/>".repeat((1 << 20) / 26 - 10);
    let package = package(
        "<item id=\"i\" href=\"a\"/>",
        &format!("<spine>{}</spine>", "<itemref idref=\"i\"/>".repeat(10_000)),
    );
    let file = epub(
        "b.opf",
        &package,
        &[
            ("META-INF/encryption.xml", locked.as_bytes()),
            ("a", b"<p>a</p>"),
            ("b", b"b"),
        ],
    );
    measure(
        "40,000 locked files that aren't parts, and 10,000 parts",
        file.len(),
        || _ = open(file.clone()).unwrap(),
    );
}

fn with_contents(kind: &str, name: &str, contents: &str) -> Vec<u8> {
    let nav = match kind {
        "nav" => "properties=\"nav\"",
        _ => "media-type=\"application/x-dtbncx+xml\"",
    };
    let package = package(
        &format!("<item id=\"i\" href=\"a.html\"/><item id=\"n\" {nav} href=\"{name}\"/>"),
        "<spine toc=\"n\"><itemref idref=\"i\"/></spine>",
    );
    epub(
        "b.opf",
        &package,
        &[("a.html", b"<p>a</p>"), (name, contents.as_bytes())],
    )
}

#[test]
#[ignore]
fn attack_epub_05_the_title_of_the_old_contents_is_read_for_each_line() {
    for (title, lines) in [
        (1_000_000, 100),
        (1_000_000, 400),
        (4_000_000, 400),
        (7_500_000, 400),
    ] {
        let words = "a ".repeat(title / 2);
        let contents = format!(
            "<ncx><navPoint><text>{words}</text>{}</navPoint></ncx>",
            "<content src=\"a.html\"/>".repeat(lines)
        );
        let file = with_contents("ncx", "c.ncx", &contents);
        measure(
            &format!("a title of {title} letters for {lines} lines (20,000 fit)"),
            file.len(),
            || {
                let book = open(file.clone()).unwrap();
                assert_eq!(book.book().contents.len(), lines);
            },
        );
    }
}

#[test]
#[ignore]
fn attack_epub_06_contents_below_a_long_folder() {
    let folder = long_folder(65_000);
    for lines in [2_000, 20_000] {
        let contents = format!(
            "<nav><ol>{}</ol></nav>",
            "<li><a href=\"a\">a</a></li>".repeat(lines)
        );
        let file = with_contents("nav", &format!("{folder}/n.html"), &contents);
        measure(
            &format!("{lines} lines of contents below a folder of 65,000 letters"),
            file.len(),
            || _ = open(file.clone()),
        );
    }
}

#[test]
#[ignore]
fn attack_epub_07_titles_looked_for_in_long_paragraphs() {
    for (what, piece) in [
        ("of dots", ". . . ".to_string()),
        ("of one dot and a look", "<b>.</b>. ".to_string()),
    ] {
        for lines in [500, 2_000, 20_000] {
            if lines == 20_000 && what != "of dots" {
                continue;
            }
            let one = format!(
                "<p>{}</p>",
                piece.repeat(60_000 / if what == "of dots" { 6 } else { 2 })
            );
            let html = one.repeat(4);
            let contents = format!(
                "<nav><ol>{}</ol></nav>",
                "<li><a href=\"a.html\">Chapter</a></li>".repeat(lines)
            );
            let package = package(
                "<item id=\"i\" href=\"a.html\"/><item properties=\"nav\" href=\"n.html\"/>",
                "<spine><itemref idref=\"i\"/></spine>",
            );
            let file = epub(
                "b.opf",
                &package,
                &[("a.html", html.as_bytes()), ("n.html", contents.as_bytes())],
            );
            let mut book = open(file.clone()).unwrap();
            let mut chapter = book.chapter(0).unwrap().0;
            measure(
                &format!("headings from {lines} lines for 4 paragraphs of 60 KB {what}"),
                file.len(),
                || headings::from_contents(&mut chapter, &book.book().contents, 0),
            );
        }
    }
}

#[test]
#[ignore]
fn attack_html_01_paragraphs_in_256_open_elements() {
    let most = 16 << 20;
    for (what, before, one) in [
        ("nothing open, empty paragraphs", 0, "<p>"),
        ("256 open, <p>", 256, "<p>"),
        ("256 open, <p> and words", 256, "<p>x"),
        ("256 open, <li>", 256, "<li>"),
        ("256 open, <td>", 256, "<td>"),
        ("256 open, </i>", 256, "</i>"),
        ("256 open, </em> of something else", 255, "</ex>"),
    ] {
        let size = if what.contains("words") {
            most / 8
        } else {
            most / 4
        };
        let html = "<em>".repeat(before) + &one.repeat(size / one.len());
        chapter(what, &html);
    }
}

#[test]
#[ignore]
fn attack_html_02_many_small_blocks_take_much_memory() {
    for size in [1 << 20, 4 << 20] {
        for (what, one) in [
            ("<p>x", "<p>x"),
            ("<h1>x", "<h1>x"),
            ("<li>x", "<li>x"),
            ("x<b>x</b>", "x<b>x</b>"),
            ("<hr>", "<hr>"),
            ("names", "<b id=\"#\"/>"),
        ] {
            let mut html = String::with_capacity(size + 20);
            let mut n = 0;
            while html.len() < size {
                html.push_str(&one.replace('#', &n.to_string()));
                n += 1;
            }
            chapter(what, &html);
        }
    }
}

#[test]
#[ignore]
fn attack_html_03_tables_with_one_wide_row() {
    let table = format!(
        "<table><tr>{}</tr>{}</table>",
        "<td>a".repeat(64),
        "<tr><td>a".repeat(19_900)
    );
    for tables in [1, 4, 16] {
        let html = table.repeat(tables);
        let chapter = chapter(&format!("{tables} tables of 19,901 rows"), &html);
        let cells: usize = chapter.pages[0]
            .blocks
            .iter()
            .map(|b| b.rows.iter().map(Vec::len).sum::<usize>())
            .max()
            .unwrap();
        println!("       a table of {cells} cells on one page");
        if tables == 1 {
            let page = &chapter.pages[0];
            let json = measure("its page as JSON for the Mac", html.len(), || page.json());
            println!("       {:.1} MB of JSON", mb(json.len()));
            measure("its page cloned on the window's thread", html.len(), || {
                page.clone()
            });
        }
    }
}

#[test]
#[ignore]
fn attack_html_04_one_cell_with_everything_in_it() {
    for size in [1 << 20, 4 << 20] {
        let html = format!("<table><tr><td>{}", "x<p>".repeat(size / 4));
        chapter("one cell with paragraphs", &html);
        let html = format!("<table><tr><td>{}", "x<b>x</b>".repeat(size / 9));
        chapter("one cell with looks", &html);
    }
}

#[test]
#[ignore]
fn attack_html_05_attributes_and_classes() {
    let size = 4 << 20;
    let mut html = String::from("<p ");
    let mut n = 0u32;
    while html.len() < size {
        html.push_str(&format!("{n:x} "));
        n += 1;
    }
    chapter(&format!("one element with {n} attributes"), &(html + ">a"));
    let rules: String = (0..20_000)
        .map(|n| format!(".c{n}{{font-style:italic}}"))
        .collect();
    let classes: String = (0..16).map(|n| format!("{n:x} ")).collect();
    let html = format!("<html><head><style>{rules}</style></head><body>")
        + &format!("<b class=\"{classes}\">").repeat(size / 48);
    chapter("16 classes for each element and 20,000 rules", &html);
    let tag = "t".repeat(1000);
    let html = format!("<html><head><style>{rules}</style></head><body>")
        + &format!("<{tag} class=\"{classes}\">").repeat(size / 1048);
    chapter("16 classes for each element with a long name", &html);
    let html = "<b style=\"font:a;font:b;font:c\">".repeat(size / 32);
    chapter("a style for each element", &html);
    let rules = "a,".repeat(1 << 20);
    let html = format!("<style>{rules}{{font-style:italic}}</style><p>a</p>");
    chapter("a rule for a million elements", &html);
    let rules = "@media{".repeat(290_000);
    let html = format!("<style>{rules}</style><p>a</p>");
    chapter("media in media", &html);
}

#[test]
#[ignore]
fn attack_html_06_long_texts() {
    let size = 16 << 20;
    for (what, one) in [
        ("words", "a b c "),
        ("entities", "&amp;"),
        ("addresses", "http://a "),
        ("brackets", "http://a)"),
        ("breaks", "a<br>"),
        ("less signs", "< "),
        ("comments", "<!-->"),
        ("quotes", "<q>"),
        ("raised", "<sup>1</sup>"),
        ("body", "<body>"),
        ("lists", "<ul><li>"),
        ("tables in tables", "<table><tr><td>"),
        ("links", "<a href=\"http://a\">a</a>"),
        ("rows", "<table>\n<tr>"),
    ] {
        let size = size / 4;
        chapter(what, &one.repeat(size / one.len()));
    }
    let size = 4 << 20;
    let spaces = format!("<pre>{}</pre>", "\n".repeat(size));
    chapter("lines in <pre>", &spaces);
    chapter("letters without a space", &"é".repeat(size / 2));
    chapter(
        "rows without cells",
        &format!("<table>{}", "<tr>".repeat(size / 4)),
    );
}

/// What turning a page costs the window's own thread.
#[test]
#[ignore]
fn attack_html_07_a_page_on_the_windows_thread() {
    for (what, one) in [
        ("looks", "x<b>x</b>"),
        ("blocks", "<p>x"),
        ("words", "word "),
    ] {
        let html = one.repeat((4 << 20) / one.len());
        let chapter = chapter(what, &html);
        let page = chapter.pages.iter().max_by_key(|p| p.blocks.len()).unwrap();
        measure("a clone of the largest page", 0, || page.clone());
        let json = measure("its JSON", 0, || page.json());
        println!("       {:.1} MB of JSON", mb(json.len()));
    }
}

/// A book goes past a part with nothing in it by itself, and its spine can name the same one 10,000 times.
#[test]
#[ignore]
fn attack_epub_08_parts_with_nothing_in_them() {
    for (what, one) in [("<p>", "<p>"), ("names", "<b id=\"a\"/>"), ("x", "<i>")] {
        let html = format!("<html><body>{}", one.repeat((15 << 20) / one.len()));
        let package = package(
            "<item id=\"i\" href=\"a.html\"/>",
            &format!("<spine>{}</spine>", "<itemref idref=\"i\"/>".repeat(10_000)),
        );
        let file = epub("b.opf", &package, &[("a.html", html.as_bytes())]);
        let mut book = open(file.clone()).unwrap();
        let parts = book.book().parts.len();
        let chapter = measure(
            &format!("one of {parts} empty parts, of {what}"),
            file.len(),
            || book.chapter(0).unwrap().0,
        );
        println!(
            "       {} pages: the next part is asked for",
            chapter.pages.len()
        );
    }
}

/// A ZIP by hand: only its directory.
#[test]
#[ignore]
fn attack_zip_01_a_directory_of_many_files() {
    for n in [100_000usize, 400_000] {
        let mut all = Vec::new();
        for i in 0..n {
            let name = format!("{i:x}");
            let mut entry = vec![0u8; 46];
            entry[..4].copy_from_slice(b"PK\x01\x02");
            entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            all.extend(entry);
            all.extend(name.as_bytes());
        }
        let size = all.len() as u64;
        // ZIP64: the end, its locator, and the old end.
        let mut end = b"PK\x06\x06".to_vec();
        end.extend(44u64.to_le_bytes());
        end.extend([45, 0, 45, 0]);
        end.extend([0u8; 8]);
        end.extend((n as u64).to_le_bytes());
        end.extend((n as u64).to_le_bytes());
        end.extend(size.to_le_bytes());
        end.extend(0u64.to_le_bytes());
        end.extend(b"PK\x06\x07");
        end.extend(0u32.to_le_bytes());
        end.extend(size.to_le_bytes());
        end.extend(1u32.to_le_bytes());
        end.extend(b"PK\x05\x06\0\0\0\0");
        end.extend([0xFF; 12]);
        end.extend([0, 0]);
        all.extend(end);
        let file = all;
        measure(&format!("a ZIP of {n} files"), file.len(), || {
            let got = open_book(Box::new(Cursor::new(file.clone()))).err();
            println!("       {got:?}");
        });
    }
    // Ends of a directory in the comment, each of which is tried.
    let mut all = Vec::new();
    for i in 0..60_000usize {
        let name = format!("{i:x}");
        let mut entry = vec![0u8; 46];
        entry[..4].copy_from_slice(b"PK\x01\x02");
        entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        all.extend(entry);
        all.extend(name.as_bytes());
    }
    let size = all.len() as u32;
    all.extend(b"broken");
    for i in 0..2_900u32 {
        all.extend(b"PK\x05\x06\0\0\0\0");
        all.extend([0xFF, 0xFE, 0xFF, 0xFE]);
        all.extend((size - i).to_le_bytes());
        all.extend(0u32.to_le_bytes());
        all.extend([0, 0]);
    }
    measure("a ZIP with 2,900 ends", all.len(), || {
        let got = open_book(Box::new(Cursor::new(all.clone()))).err();
        println!("       {got:?}");
    });
}

// --------------------------------------------------------------------------------------------------------- FictionBook

pub(super) fn fb2(body: &str) -> String {
    format!("<FictionBook><description><title-info><book-title>a</book-title></title-info></description><body>{body}</body></FictionBook>")
}

#[test]
#[ignore]
fn attack_fb2_01_a_long_name_for_each_line_of_the_contents() {
    for (name, lines) in [(100_000, 2_000), (100_000, 10_000), (1_000_000, 1_500)] {
        let text = fb2(&format!(
            "<section id=\"{}\">{}</section>",
            "n".repeat(name),
            "<title>x</title>".repeat(lines)
        ));
        measure(
            &format!("{lines} titles in a section with a name of {name} letters (20,000 fit)"),
            text.len(),
            || {
                let book = Fb2::open(&text).unwrap();
                assert_eq!(book.book().contents.len(), lines);
            },
        );
    }
}

#[test]
#[ignore]
fn attack_fb2_02_one_part_of_any_length() {
    for (what, one, size) in [
        ("<p>x", "<p>x", 2 << 20),
        ("<p>x", "<p>x", 8 << 20),
        ("<p/>", "<p/>", 20 << 20),
        ("quotes", "\"", 20 << 20),
    ] {
        let text = fb2(&one.repeat(size / one.len()));
        measure(&format!("one part of {what}"), text.len(), || {
            let mut book = Fb2::open(&text).unwrap();
            _ = book.chapter(0).unwrap();
        });
    }
    // In a ZIP, 64 MB are read.
    let text = fb2(&"<p/>".repeat((60 << 20) / 4));
    let file = zip(&[("a.fb2", text.as_bytes())]);
    drop(text);
    measure("one part of <p/>, 60 MB in a ZIP", file.len(), || {
        let book = open_book(Box::new(Cursor::new(file.clone())));
        _ = book.map(|mut book| book.chapter(0));
    });
}

#[test]
#[ignore]
fn attack_fb2_03_other_lists() {
    let size = 8 << 20;
    let authors = format!("<FictionBook><description><title-info>{}</title-info></description><body><p>a</p></body></FictionBook>", "<author/>".repeat(size / 9));
    measure("authors", authors.len(), || {
        _ = Fb2::open(&authors).unwrap()
    });
    for (what, one) in [
        ("sections", "<section><p>a</p></section>"),
        ("open sections", "<section>"),
        ("titles", "<title><p>a</p></title>"),
        ("a title's lines", "<p>a</p>"),
        ("entities", "&a;"),
    ] {
        let begins = if what == "a title's lines" {
            "<title>"
        } else {
            ""
        };
        let text = fb2(&format!("{begins}{}", one.repeat(size / one.len())));
        measure(what, text.len(), || _ = Fb2::open(&text).unwrap());
    }
    let names: String = (0..400_000).map(|n| format!("<p id=\"{n}\"/>")).collect();
    let text = fb2(&names);
    measure("names", text.len(), || _ = Fb2::open(&text).unwrap());
    let long = format!("<FictionBook><description><title-info><book-title>{}</book-title></title-info></description><body><p>a</p></body></FictionBook>", "title ".repeat(size / 6));
    let book = measure("a long title", long.len(), || Fb2::open(&long).unwrap());
    println!("       the title has {} letters", book.book().title.len());
    let long = fb2(&format!(
        "<section><title>{}</title></section>",
        "title ".repeat(size / 6)
    ));
    let book = Fb2::open(&long).unwrap();
    println!(
        "       a line of the contents has {} letters",
        book.book().contents[0].title.len()
    );
}

/// The cover of a FictionBook is called whatever the book says, and a picture is decoded by its name.
#[cfg(unix)]
#[test]
#[ignore]
fn attack_fb2_04_a_cover_that_is_a_program() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (ran, here) = (dir.path().join("ran.txt"), dir.path().join("somewhere"));
    std::fs::create_dir(&here).unwrap();
    // Stands for the OpenSCAD that somebody has installed.
    let fake = dir.path().join("openscad");
    let script = format!("#!/bin/sh\n(pwd; cat) > '{}'\n", ran.display());
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PB_OPENSCAD", &fake);
    let name = format!("{}/x.scad", here.display());
    // `include <secret.txt> cube(1);`
    let program = "aW5jbHVkZSA8c2VjcmV0LnR4dD4gY3ViZSgxKTs=";
    let book = format!(
        "<FictionBook><description><title-info><coverpage><image href=\"#{name}\"/></coverpage></title-info></description>
         <body><p>a</p></body><binary id=\"{name}\">{program}</binary></FictionBook>"
    );
    let file = dir.path().join("a.fb2");
    std::fs::write(&file, book).unwrap();
    let source = blaze_source::FsSource::new(vec![file]);
    let _on = crate::text_file::force(true);
    let never = std::sync::atomic::AtomicBool::new(false);
    let fit = Some(crate::thumbs::thumb_fit());
    let got = crate::engine::decode_item_for(
        &source,
        0,
        fit,
        true,
        crate::decode_pool::Purpose::Thumb,
        &never,
    );
    println!("ATTACK a cover called .scad: {:?}", got.err());
    println!("       {:?}", std::fs::read_to_string(&ran));
    assert!(!ran.exists(), "a book's small picture ran OpenSCAD");
}

// -------------------------------------------------------------------------------------------------------------- Kindle

/// A Palm database: each record begins at the place that `starts` says, counted from the end of the table, and ends where the next one begins.
pub(super) fn palm(starts: &[usize], body: &[u8]) -> Vec<u8> {
    let mut file = vec![0u8; 78];
    file[60..68].copy_from_slice(b"BOOKMOBI");
    file[76..78].copy_from_slice(&(starts.len() as u16).to_be_bytes());
    let begins = 78 + 8 * starts.len();
    for start in starts {
        file.extend(((begins + start) as u32).to_be_bytes());
        file.extend([0; 4]);
    }
    file.extend(body);
    file
}

fn put(bytes: &mut [u8], at: usize, value: usize) {
    bytes[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
}

/// The first record: `texts` records of text, packed or not, and the numbers of its tables.
pub(super) fn header(
    version: usize,
    packed: bool,
    texts: usize,
    tables: &[(usize, usize)],
) -> Vec<u8> {
    let mut head = vec![0u8; 300];
    head[1] = 1 + u8::from(packed);
    head[8..10].copy_from_slice(&(texts as u16).to_be_bytes());
    head[16..20].copy_from_slice(b"MOBI");
    put(&mut head, 20, 264);
    put(&mut head, 28, 65001);
    put(&mut head, 36, version);
    for at in [108, 192, 244, 248, 252] {
        put(&mut head, at, 0xFFFF_FFFF);
    }
    for (at, record) in tables {
        put(&mut head, *at, *record);
    }
    head
}

/// The record that a table begins with: `records` follow it, and then `words` records of words.
pub(super) fn table_top(tags: &[[u8; 4]], records: usize, words: usize) -> Vec<u8> {
    let mut top = vec![0u8; 60];
    top[..4].copy_from_slice(b"INDX");
    put(&mut top, 4, 60);
    put(&mut top, 24, records);
    put(&mut top, 52, words);
    top.extend(b"TAGX");
    top.extend((12 + 4 * tags.len() as u32).to_be_bytes());
    top.extend(1u32.to_be_bytes());
    top.extend(tags.iter().flatten());
    top
}

/// A record of entries.
pub(super) fn entries(all: &[Vec<u8>]) -> Vec<u8> {
    let mut record = vec![0u8; 56];
    record[..4].copy_from_slice(b"INDX");
    let mut places = Vec::new();
    for entry in all {
        places.push(record.len() as u16);
        record.extend(entry);
    }
    let at = record.len();
    put(&mut record, 20, at);
    put(&mut record, 24, all.len());
    record.extend(b"IDXT");
    record.extend(places.iter().flat_map(|p| p.to_be_bytes()));
    record
}

pub(super) fn joined(records: &[Vec<u8>]) -> Vec<u8> {
    let (mut starts, mut body) = (Vec::new(), Vec::new());
    for record in records {
        starts.push(body.len());
        body.extend(record);
    }
    palm(&starts, &body)
}

fn varint(mut n: usize) -> Vec<u8> {
    let mut all = vec![(n & 127) as u8 | 128];
    while n > 127 {
        n >>= 7;
        all.insert(0, (n & 127) as u8);
    }
    all
}

fn kindle(what: &str, file: Vec<u8>) -> Option<Kindle> {
    let size = file.len();
    let got = measure(what, size, || Kindle::open(Box::new(Cursor::new(file))));
    println!(
        "       {:?}",
        got.as_ref()
            .map(|k| (k.book().parts.len(), k.book().contents.len()))
    );
    got.ok()
}

#[test]
#[ignore]
fn attack_kindle_01_skeletons_without_fragments() {
    let text = vec![b'a'; 1_000_000];
    for n in [200, 1_000] {
        // Tag 1: no fragments. Tag 6: from 0 on, a million bytes.
        let tags = [[1, 1, 1, 0], [6, 2, 2, 0], [0, 0, 0, 1]];
        let mut entry = vec![0u8, 3];
        entry.extend(varint(0));
        entry.extend(varint(0));
        entry.extend(varint(1_000_000));
        let file = joined(&[
            header(8, false, 1, &[(248, 2), (252, 2)]),
            text.clone(),
            table_top(&tags, 1, 0),
            entries(&vec![entry; n]),
        ]);
        kindle(
            &format!("{n} parts that are the same megabyte (10,000 fit)"),
            file,
        );
    }
}

#[test]
#[ignore]
fn attack_kindle_02_entries_with_256_empty_tags() {
    let tags: Vec<[u8; 4]> = (0..=255).map(|n| [n, 0, 1, 0]).collect();
    for records in [1, 2] {
        let mut all = vec![header(8, false, 1, &[(248, 2), (252, 2)]), b"aaaa".to_vec()];
        all.push(table_top(&tags, records, 0));
        let record = entries(&vec![vec![0u8, 1]; 30_000]);
        all.extend(vec![record; records]);
        kindle(
            &format!(
                "{} entries with 256 tags that say nothing (200,000 fit)",
                records * 30_000
            ),
            joined(&all),
        );
    }
}

#[test]
#[ignore]
fn attack_kindle_03_entries_of_a_megabyte() {
    for records in [4, 19] {
        let mut all = vec![header(8, false, 1, &[(248, 2), (252, 2)]), b"aaaa".to_vec()];
        all.push(table_top(&[[1, 1, 3, 0]], records, 0));
        let mut entry = vec![0u8, 3];
        entry.extend(varint(1_040_000));
        entry.extend(vec![0x80; 1_040_000]);
        all.extend(vec![entries(&[entry]); records]);
        kindle(
            &format!("{records} entries of a million numbers"),
            joined(&all),
        );
    }
}

#[test]
#[ignore]
fn attack_kindle_04_records_of_text_that_say_nothing() {
    let long = (1 << 20) - 2;
    for (what, packed, flags, byte) in [
        (
            "packed, and each looks back before its start",
            true,
            0u16,
            0x80u8,
        ),
        ("plain, and all of it is a trail", false, 1 << 1, 0x7F),
    ] {
        for n in [500, 2_000] {
            let mut head = header(6, packed, 2 * n, &[]);
            head[242..244].copy_from_slice(&flags.to_be_bytes());
            let at = head.len();
            let mut body = head;
            body.extend([byte].repeat(long));
            if packed {
                for b in body[at..].chunks_exact_mut(2) {
                    b[1] = 0;
                }
            }
            let mut starts = vec![0];
            for _ in 0..n {
                starts.extend([at, at + long]);
            }
            starts.extend([at]);
            kindle(
                &format!("{n} times the same megabyte of text, {what} (32,000 fit)"),
                palm(&starts, &body),
            );
        }
    }
}

#[test]
#[ignore]
fn attack_kindle_05_the_same_long_title_for_every_line() {
    let size = 1_000_000;
    for lines in [250, 1_000] {
        let tags = [[1, 1, 1, 0], [3, 1, 2, 0], [0, 0, 0, 1]];
        let entry = [vec![0u8, 3], varint(0), varint(0)].concat();
        let words = [varint(size), b"t ".repeat(size / 2)].concat();
        let file = joined(&[
            header(6, false, 1, &[(244, 2)]),
            b"<p>a</p>".to_vec(),
            table_top(&tags, 1, 1),
            entries(&vec![entry; lines]),
            words,
        ]);
        kindle(
            &format!("{lines} lines with the same title of a megabyte (20,000 fit)"),
            file,
        );
    }
}

/// One long part, as 10,000 page breaks come before it. Its text is the same megabyte again and again.
fn old_book(text: &[u8], times: usize, breaks: usize) -> Vec<u8> {
    let long = 1_000_000;
    let breaks = b"<mbp:pagebreak>".repeat(breaks);
    let pieces: Vec<&[u8]> = text.chunks(long).collect();
    let head = header(6, false, 2 * (1 + pieces.len() * times), &[]);
    let (mut starts, mut body) = (vec![0, head.len()], head);
    body.extend(&breaks);
    starts.push(body.len());
    for _ in 0..times {
        let mut at = head_end(&body, &breaks);
        for piece in &pieces {
            starts.extend([at, at + piece.len()]);
            at += piece.len();
        }
    }
    starts.push(starts[2]);
    body.extend(text);
    palm(&starts, &body)
}

fn head_end(_: &[u8], breaks: &[u8]) -> usize {
    300 + breaks.len()
}

#[test]
#[ignore]
fn attack_kindle_06_one_part_of_sixty_megabytes() {
    for (what, one, times) in [
        ("<p>x", "<p>x", 4),
        ("<p/>", "<p>", 15),
        ("<p/>", "<p>", 60),
    ] {
        let text = one.repeat(1_000_000 / one.len());
        let file = old_book(text.as_bytes(), times, 9_999);
        let size = file.len();
        let Some(mut book) = kindle(&format!("{times} MB of {what}"), file) else {
            continue;
        };
        let last = book.book().parts.len() - 1;
        let chapter = measure(&format!("its last part, {what}"), size, || {
            book.chapter(last).unwrap().0
        });
        println!("       {} pages", chapter.pages.len());
    }
}

#[test]
#[ignore]
fn attack_kindle_07_places_far_from_any_tag() {
    for n in [100_000usize, 400_000, 1_000_000] {
        // First the links, and then as many letters that they lead to.
        let links = 17 * n;
        let begins = 9_999 * 15 + links;
        let mut text = String::with_capacity(18 * n);
        for i in 0..n {
            text.push_str(&format!("filepos={:08} ", begins + i));
        }
        text.extend(std::iter::repeat_n('x', n));
        let file = old_book(text.as_bytes(), 1, 9_999);
        let size = file.len();
        let mut book = kindle(&format!("{n} links"), file).unwrap();
        let last = book.book().parts.len() - 1;
        measure("its last part", size, || _ = book.chapter(last).unwrap());
    }
}

#[test]
#[ignore]
fn attack_kindle_08_fragments_at_the_front() {
    // A megabyte of fragments of one byte, each put at the front of its part: what moves is limited.
    for n in [60_000usize, 190_000] {
        let skeleton = [[1, 1, 1, 0], [6, 2, 2, 0], [0, 0, 0, 1]];
        let one = [vec![0u8, 3], varint(n), varint(0), varint(4)].concat();
        let fragment = [&[1u8, b'0', 2][..], &varint(0), &varint(1)].concat();
        let (mut all, texts) = (Vec::new(), 1);
        let records = n.div_ceil(8_000);
        all.push(header(8, false, texts, &[(248, 2), (252, 3 + records)]));
        all.push(b"abcd".repeat(n / 4 + 2));
        all.push(table_top(&skeleton, records, 0));
        let record = entries(&vec![fragment; 8_000]);
        all.extend(vec![record; records]);
        all.push(table_top(&skeleton, 1, 0));
        all.push(entries(&[one]));
        kindle(
            &format!("{n} fragments at the front of one part"),
            joined(&all),
        );
    }
}

// ----------------------------------------------------------------------------------------------------------------- RTF

const FIELD: &str = "{\\field{\\*\\fldinst{HYPERLINK \"https://a.b/";

#[test]
#[ignore]
fn attack_rtf_01_a_long_link_for_every_look() {
    for (link, looks) in [(10_000, 2_000), (50_000, 5_000), (100_000, 2_000)] {
        let text = format!(
            "{{\\rtf1{FIELD}{}\"}}}}{}",
            "a".repeat(link),
            "\\b a\\b0 a".repeat(looks)
        );
        let page = measure(
            &format!("a link of {link} letters and {looks} looks"),
            text.len(),
            || rtf::page(&text),
        );
        println!("       a page: {}", page.is_some());
    }
}

#[test]
#[ignore]
fn attack_rtf_02_a_long_link_copied_for_every_group() {
    for (link, groups) in [(1_000_000, 10_000), (1_000_000, 50_000), (8_000_000, 1_000)] {
        let text = format!(
            "{{\\rtf1{FIELD}{}\"}}}}{}a",
            "a".repeat(link),
            "{}".repeat(groups)
        );
        measure(
            &format!("a link of {link} letters and {groups} groups"),
            text.len(),
            || _ = rtf::page(&text),
        );
    }
    let text = format!(
        "{{\\rtf1{FIELD}{}\"}}}}{}a",
        "a".repeat(4_000_000),
        "{".repeat(499)
    );
    measure("a link of 4 MB in 500 groups", text.len(), || {
        _ = rtf::page(&text)
    });
}

#[test]
#[ignore]
fn attack_rtf_03_many_fonts() {
    for fonts in [20_000, 80_000, 320_000] {
        let table: String = (1..=fonts).map(|n| format!("\\f{n}\\fcharset0 ")).collect();
        let text = format!(
            "{{\\rtf1{{\\fonttbl{table}}}\\f0 {}",
            "a\\b ".repeat(20_000)
        );
        measure(
            &format!("{fonts} fonts, and 20,000 words"),
            text.len(),
            || _ = rtf::page(&text),
        );
    }
    for styles in [20_000, 80_000] {
        let table: String = (1..=styles).map(|n| format!("\\s{n} title;")).collect();
        let text = format!("{{\\rtf1{{\\stylesheet{table}}}{}a", "\\s0".repeat(100_000));
        measure(
            &format!("{styles} headings in the styles, and 100,000 styles used"),
            text.len(),
            || _ = rtf::page(&text),
        );
    }
}

#[test]
#[ignore]
fn attack_rtf_04_halves_of_letters() {
    for n in [25_000, 50_000, 100_000, 200_000] {
        let text = format!("{{\\rtf1\\ansicpg932 {}", "\\'81a".repeat(n));
        measure(&format!("{n} Japanese letters"), text.len(), || {
            _ = rtf::page(&text)
        });
    }
}

#[test]
#[ignore]
fn attack_rtf_05_many_of_everything() {
    let size = 4 << 20;
    for one in [
        "a\\par ",
        "\\cell ",
        "a\\cell\\row ",
        "\\u-1 ",
        "\\'e9",
        "{\\listtext .}\\ilvl8a\\par ",
        "{\\b a}",
        "{\\pict}",
        "\\*",
        "\\*  ",
        "{",
        "a\\line ",
        "\\bin0 ",
        "\\intbl a\\par ",
        "aaaaaaaa ",
    ] {
        let text = format!("{{\\rtf1 {}", one.repeat(size / one.len()));
        let page = measure(one, text.len(), || rtf::page(&text));
        println!("       a page: {}", page.is_some());
    }
}

// --------------------------------------------------------------------------------------------------------------- Links

#[test]
#[ignore]
fn attack_links_01_addresses_that_arent_any() {
    for size in [16 << 10, 64 << 10, 256 << 10] {
        for one in [
            "(www./",
            "www.",
            "(www.a",
            "http",
            "(http://",
            "(http://)",
            "w",
        ] {
            let text = one.repeat(size / one.len());
            measure(one, text.len(), || _ = crate::web_links::links(&text));
        }
    }
}

// -------------------------------------------------------------------------------------------------- A second look, at full size

#[test]
#[ignore]
fn attack_second_01_sixteen_megabytes_in_256_open_elements() {
    let html = "<em>".repeat(256) + &"<p>".repeat((16 << 20) / 3 - 400);
    chapter("256 open, <p>", &html);
    chapter("open <div>s with a letter", &"<div>x".repeat((8 << 20) / 6));
    // The same megabyte of a Kindle's text, 20 times.
    let text = "<em>".repeat(256) + &"<p>".repeat((1_000_000 - 1024) / 3);
    let file = old_book(text.as_bytes(), 20, 9_999);
    let size = file.len();
    if let Some(mut book) = kindle("20 MB of <p> in 256 open elements", file) {
        let last = book.book().parts.len() - 1;
        measure("its last part", size, || _ = book.chapter(last).unwrap());
    }
    let text = fb2(&("<emphasis>".repeat(256) + &"<p/>".repeat((18 << 20) / 4)));
    measure(
        "a FictionBook of <p/> in 256 open elements",
        text.len(),
        || {
            let mut book = Fb2::open(&text).unwrap();
            _ = book.chapter(0).unwrap();
        },
    );
}

#[test]
#[ignore]
fn attack_second_02_style_sheets_and_old_letters() {
    let css = "a{b:c}".repeat((2 << 20) / 6);
    let links = "<link rel=\"stylesheet\" href=\"a.css\"/>".repeat(32);
    let html = format!("<html><head>{links}</head><body><p>a</p></body></html>");
    let all = package(
        "<item id=\"i\" href=\"a.html\"/>",
        "<spine><itemref idref=\"i\"/></spine>",
    );
    let file = epub(
        "b.opf",
        &all,
        &[("a.html", html.as_bytes()), ("a.css", css.as_bytes())],
    );
    measure("32 style sheets of 2 MB", file.len(), || {
        let mut book = open(file.clone()).unwrap();
        _ = book.chapter(0).unwrap();
    });
    let html = [
        &b"<?xml encoding=\"windows-1252\"?><p>"[..],
        &vec![0x95; (16 << 20) - 100],
    ]
    .concat();
    let file = epub("b.opf", &all, &[("a.html", &html)]);
    measure(
        "16 MB of bullets in Windows' old letters",
        file.len(),
        || {
            let mut book = open(file.clone()).unwrap();
            _ = book.chapter(0).unwrap();
        },
    );
}

#[test]
#[ignore]
fn attack_second_03_a_fictionbook_in_a_zip() {
    let begins = b"<?xml encoding=\"windows-1252\"?><FictionBook><body><p>";
    let text = [&begins[..], &vec![0x95; 60 << 20]].concat();
    for (what, file) in [
        ("20 MB of bullets", text[..20 << 20].to_vec()),
        ("60 MB of bullets in a ZIP", zip(&[("a.fb2", &text)])),
    ] {
        measure(what, file.len(), || {
            let book = open_book(Box::new(Cursor::new(file.clone())));
            _ = book.map(|mut book| book.chapter(0));
        });
    }
    let begins = b"<FictionBook><body><p>a</p></body><binary id=\"a\">";
    let text = [
        &begins[..],
        &vec![b'A'; 60 << 20],
        b"</binary></FictionBook>",
    ]
    .concat();
    let file = zip(&[("a.fb2", &text)]);
    drop(text);
    measure("a picture of 60 MB of letters in a ZIP", file.len(), || {
        _ = open_book(Box::new(Cursor::new(file.clone()))); // read or refused, both are fine
    });
}

/// The real files of a book first, and then the names of many that aren't there.
#[test]
#[ignore]
fn attack_second_04_a_book_with_400_000_files() {
    let container =
        br#"<container><rootfiles><rootfile full-path="b.opf"/></rootfiles></container>"#;
    let all = package(
        "<item id=\"i\" href=\"a.html\"/>",
        "<spine><itemref idref=\"i\"/></spine>",
    );
    let (mut file, mut directory) = (Vec::<u8>::new(), Vec::<u8>::new());
    let n = 380_000usize;
    let here: [(&str, &[u8]); 3] = [
        ("META-INF/container.xml", container),
        ("b.opf", all.as_bytes()),
        ("a.html", b"<p>a</p>"),
    ];
    for i in 0..n {
        let (name, bytes) = match here.get(i) {
            Some((name, bytes)) => (name.to_string(), *bytes),
            None => (format!("{i:x}"), &b""[..]),
        };
        let mut sum = flate2::Crc::new();
        sum.update(bytes);
        let mut entry = vec![0u8; 46];
        entry[..4].copy_from_slice(b"PK\x01\x02");
        entry[16..20].copy_from_slice(&sum.sum().to_le_bytes());
        entry[20..24].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        entry[24..28].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        entry[42..46].copy_from_slice(&(file.len() as u32).to_le_bytes());
        directory.extend(&entry);
        directory.extend(name.as_bytes());
        if i < here.len() {
            let mut front = vec![0u8; 30];
            front[..4].copy_from_slice(b"PK\x03\x04");
            front[14..28].copy_from_slice(&entry[16..30]);
            file.extend(front);
            file.extend(name.as_bytes());
            file.extend(bytes);
        }
    }
    let (begins, size) = (file.len() as u64, directory.len() as u64);
    file.extend(directory);
    let end = file.len() as u64;
    file.extend(b"PK\x06\x06");
    file.extend(44u64.to_le_bytes());
    file.extend([45, 0, 45, 0]);
    file.extend([0u8; 8]);
    file.extend((n as u64).to_le_bytes());
    file.extend((n as u64).to_le_bytes());
    file.extend(size.to_le_bytes());
    file.extend(begins.to_le_bytes());
    file.extend(b"PK\x06\x07");
    file.extend(0u32.to_le_bytes());
    file.extend(end.to_le_bytes());
    file.extend(1u32.to_le_bytes());
    file.extend(b"PK\x05\x06\0\0\0\0");
    file.extend([0xFF; 12]);
    file.extend([0, 0]);
    measure(&format!("a book with {n} files"), file.len(), || {
        let got = open_book(Box::new(Cursor::new(file.clone())));
        println!("       {:?}", got.map(|b| b.book().parts.len()));
    });
}

/// Browse and the Thumbnails panel ask for a book's cover, and without one its first part is read for a picture.
#[test]
#[ignore]
fn attack_second_05_the_small_picture_of_a_book_without_a_cover() {
    let dir = tempfile::tempdir().unwrap();
    let html = "<em>".repeat(256) + &"<p>".repeat((16 << 20) / 3 - 400);
    let file = tests::book_of(&[html.as_bytes()]);
    let path = dir.path().join("a.epub");
    std::fs::write(&path, &file).unwrap();
    let source = blaze_source::FsSource::new(vec![path]);
    let _on = crate::text_file::force(true);
    let never = std::sync::atomic::AtomicBool::new(false);
    let got = measure(
        "the small picture of a book without a cover",
        file.len(),
        || cover::small(&source, 0, Some(crate::thumbs::thumb_fit()), &never),
    );
    println!("       {:?}", got.err());
}

// ------------------------------------------------------------------------------------------------------ The second review, 2027-01-02

/// In a ZIP that's large enough to let 64 MB out of it.
fn packed_fictionbook(text: &str) -> Vec<u8> {
    let mut seed = 0x1234_5678_9ABC_DEF1u64;
    let mut sign = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    };
    let junk: Vec<u8> = (0..1_400_000).map(|_| sign()).collect();
    zip(&[("a.fb2", text.as_bytes()), ("junk", &junk)])
}

/// Each sign becomes six times as long, each section gets a name, and nobody counted either.
#[test]
#[ignore = "takes long in a debug build"]
fn attack_fictionbooks_that_grow() {
    const WHOLE: usize = (64 << 20) - 200;
    let body = "<FictionBook><body><section>x";
    let many = |begins: &str, piece: &str| [begins, &piece.repeat(WHOLE / piece.len())].concat();
    let mut pictures = String::from("<FictionBook><body><p>x</p></body>");
    for n in 0.. {
        if pictures.len() > WHOLE - 60 {
            break;
        }
        pictures += &format!("<binary id=\"{n:x}\"></binary>");
    }
    for (what, text) in [
        ("quotes", many(body, "\"")),
        ("sections", many(body, "<section>")),
        ("empty sections", many(body, "<section/>")),
        ("titles", many(body, "<title/>")),
        ("lines of a poem", many(body, "<v/>")),
        ("authors", many("<FictionBook><title-info>", "<author/>")),
        ("pictures", pictures),
    ] {
        let file = packed_fictionbook(&text);
        drop(text);
        let size = file.len();
        measure(&format!("64 MB of {what}"), size, || {
            let book = open_book(Box::new(Cursor::new(file)));
            _ = book.map(|mut book| book.chapter(0));
        });
    }
}

/// A tag without words was none of what's counted, and eight parts were read whole to see whether it's a comic.
#[test]
#[ignore = "takes long in a debug build"]
fn attack_an_epub_of_empty_tags() {
    for piece in ["<b/>", "<b></b>", "<a href='x'></a>", "</b>"] {
        let begins = "<html><body><img src='a.png'/>";
        let count = (MOST_IN_A_PART - 100) / piece.len();
        let part = [begins, &piece.repeat(count), "</body></html>"].concat();
        let file = tests::book_of(&[part.as_bytes(); 9]);
        let what = format!("nine parts of {piece}");
        measure(&what, file.len(), || {
            let mut book = open_book(Box::new(Cursor::new(file))).ok().unwrap();
            let never = std::sync::atomic::AtomicBool::new(false);
            _ = comic::is_one(book.as_mut(), &never);
            _ = book.chapter(0);
        });
    }
}

/// Packed records of the same byte again and again: ten of them in each two bytes.
fn packed_run(byte: u8, size: usize) -> Vec<Vec<u8>> {
    let record = |size: usize| [vec![1, byte], [0x80, 0x0F].repeat(size / 10)].concat();
    let whole = vec![record(5_000_000); size / 5_000_000];
    whole
        .into_iter()
        .chain([record(size % 5_000_000)])
        .collect()
}

/// `&` is five letters in HTML, and a byte that's no letter becomes three.
#[test]
#[ignore = "takes long in a debug build"]
fn attack_kindle_books_that_grow() {
    let ampersands = packed_run(b'&', 49_000_000);
    let mut head = vec![0u8; 16];
    head[1] = 2;
    head[8..10].copy_from_slice(&(ampersands.len() as u16).to_be_bytes());
    let mut plain = joined(&[vec![head], ampersands].concat());
    plain[60..68].copy_from_slice(b"TEXtREAd");

    let no_letters = packed_run(0x80, 48_000_000);
    let after = no_letters.len() + 1;
    let long: usize = no_letters.iter().map(|r| (r.len() - 2) / 2 * 10 + 1).sum();
    let tags = [[1, 1, 1, 0], [6, 2, 2, 0], [0, 0, 0, 1]];
    let entry = [vec![0u8, 3], varint(0), varint(0), varint(long)].concat();
    let tables = [table_top(&tags, 1, 0), entries(&[entry])];
    let head = header(8, true, no_letters.len(), &[(248, after), (252, after)]);
    let new = joined(&[vec![head], no_letters, tables.to_vec()].concat());

    for (what, file) in [("49 MB of &", plain), ("48 MB of no letters", new)] {
        let size = file.len();
        measure(what, size, || {
            let mut book = Kindle::open(Box::new(Cursor::new(file))).unwrap();
            assert!(!book.chapter(0).unwrap().0.pages.is_empty(), "{what}");
        });
    }
}

/// Whoever has gone on doesn't wait for the parts that are still to come.
#[test]
fn a_book_thats_left_is_no_comic_and_reads_nothing() {
    struct Counts(Book, usize);
    impl Volume for Counts {
        fn book(&self) -> &Book {
            &self.0
        }
        fn begins(&mut self, _: usize, most: usize) -> Option<(html::Chapter, bool)> {
            assert!(most < MOST_IN_A_PART, "only how a part begins");
            self.1 += 1;
            None
        }
        fn picture(&mut self, _: &str, _: usize) -> Option<Vec<u8>> {
            None
        }
    }
    let book = Book {
        parts: vec![String::new(); 20],
        ..Book::default()
    };
    let mut volume = Counts(book, 0);
    let left = std::sync::atomic::AtomicBool::new(true);
    assert!(!comic::is_one(&mut volume, &left) && volume.1 == 0);
    assert!(!comic::is_one(&mut volume, &false.into()) && volume.1 > 0);
}

/// What doesn't fit ends at a whole letter, and the book says that there was more.
#[test]
fn a_fictionbook_ends_where_its_full() {
    let words = "ü\"".repeat(6 << 20);
    let text = format!(
        "<FictionBook><body><section><p>{words}</p><p>later</p></section></body></FictionBook>"
    );
    let fb2 = Fb2::open(&text).unwrap();
    assert!(fb2.book().more);
    let whole = "<FictionBook><body><section><p>a \"b\" &amp; c</p></section></body></FictionBook>";
    assert!(!Fb2::open(whole).unwrap().book().more);
}
