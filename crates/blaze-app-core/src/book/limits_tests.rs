//! What a book may ask for, and what it doesn't get. `attack_tests.rs` measures the same with files that are as bad as they can be, and has to be started by hand.

use std::io::Cursor;
use std::time::{Duration, Instant};

use super::attack_tests::{entries, epub, fb2, header, joined, package, palm, table_top};
use super::epub::{Epub, Zipped};
use super::fb2::Fb2;
use super::html::{chapter, Links};
use super::kindle::Kindle;
use super::style::Styles;
use super::*;
use crate::text_file::{markdown, rtf};

struct Nowhere;

impl Links for Nowhere {
    fn link(&self, to: &str) -> String {
        to.into()
    }

    fn picture(&self, _: &str) -> String {
        String::new()
    }
}

fn read(html: &str) -> html::Chapter {
    chapter(html, true, Styles::default(), &Nowhere)
}

fn blocks(chapter: &html::Chapter) -> usize {
    chapter.pages.iter().map(|p| p.blocks.len()).sum()
}

/// In a test build on a busy PC. What these took before was minutes.
fn soon<T>(f: impl FnOnce() -> T) -> T {
    let begun = Instant::now();
    let out = f();
    assert!(
        begun.elapsed() < Duration::from_secs(30),
        "{:?}",
        begun.elapsed()
    );
    out
}

/// A book names its pictures as it likes. Only the kind is the decoder's business: a design for OpenSCAD would start that, in the folder that it names.
#[test]
fn a_decoder_never_hears_a_books_own_name_for_a_picture() {
    for name in [
        "book:/Users/somebody/x.scad",
        "book:x.SCAD",
        "book:\\\\server\\share\\x.scad",
        "book:x.dwg",
        "book:x.step",
        "book:x.pdf",
        "book:x.stl",
        "book:x.lbx",
        "book:x.nef",
        "book:x.pict",
        "book:x.ans",
        "book:x",
        "book:",
    ] {
        assert_eq!(decode_name(name), "picture", "{name}");
    }
    assert_eq!(decode_name("book:/a/b.PNG"), "picture.png");
    assert_eq!(decode_name("//server/share/b.svg"), "picture.svg");
    // Every kind that Blaze knows, those added later too: nothing that a page of the web can't have gets through by its name.
    let signs: Vec<char> = ('a'..='z').chain('0'..='9').collect();
    let mut known = 0;
    for n in 0..36usize.pow(4) {
        let all = [n / 46_656, n / 1296 % 36, n / 36 % 36, n % 36].map(|i| signs[i]);
        for ending in [&all[..], &all[1..]] {
            let ending: String = ending.iter().collect();
            if ending.len() == 3 && n >= 46_656 || !blaze_decode::is_supported_extension(&ending) {
                continue;
            }
            known += 1;
            let plain = [
                "png", "apng", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "ico", "svg",
            ];
            let plain = plain
                .iter()
                .chain(&["avif", "heic", "heif", "jxl", "tif", "tiff"]);
            let name = decode_name(&format!("/a/folder/x.{ending}"));
            let allowed = plain.clone().any(|p| *p == ending);
            assert!(name == "picture" || allowed && name == format!("picture.{ending}"));
        }
    }
    assert!(known > 30, "{known}");
}

#[test]
fn a_chapter_has_an_end() {
    for one in ["<p>x</p>", "<hr/>", "<li>x</li>", "<p>x<b>y</b>z</p>"] {
        let all = soon(|| read(&one.repeat(400_000)));
        assert!(
            all.more && blocks(&all) <= 250_001,
            "{one}: {}",
            blocks(&all)
        );
        assert!(blocks(&all) > 100_000, "{one}: {}", blocks(&all));
    }
    let whole = read(&"<p>x</p>".repeat(100_000));
    assert!(!whole.more && blocks(&whole) == 100_000);
}

/// A row of 64 cells and thousands of one: they'd all be filled up to 64.
#[test]
fn a_table_isnt_filled_up_without_end() {
    let wide = format!("<tr>{}</tr>", "<td>x</td>".repeat(64));
    let table = format!(
        "<table>{wide}{}</table><p>After</p>",
        "<tr><td>x</td></tr>".repeat(19_000)
    );
    let all = soon(|| read(&table));
    let rows = all
        .pages
        .iter()
        .flat_map(|p| &p.blocks)
        .map(|b| b.rows.len() * b.sides.len());
    assert!(rows.max().unwrap() <= 50_000);
    assert!(!all.more && blocks(&all) > 1_000, "each row is a line");
    // A usual one stays one.
    let usual = format!(
        "<table>{}</table>",
        "<tr><td>x</td><td>y</td></tr>".repeat(5_000)
    );
    assert_eq!(blocks(&read(&usual)), 1);
}

#[test]
fn many_open_elements_slow_nothing_down() {
    let deep = "<em>".repeat(256) + &"<p>".repeat(1 << 20);
    assert!(!soon(|| read(&deep)).more);
    // And what's open is still known: each ends the one that it should.
    let html =
        "<div><p>a<ul><li>b<li>c</ul><p>d</div><table><tr><td>e<td>f<tr><td>g</table><p>h</p>";
    let all = read(html);
    let words = all.pages[0].blocks.iter().map(|b| {
        let cells = b.rows.iter().flatten().flatten();
        b.words
            .iter()
            .chain(cells)
            .map(|r| &*r.text)
            .collect::<Vec<_>>()
            .join("")
    });
    assert_eq!(words.collect::<Vec<_>>(), ["a", "b", "c", "d", "efg", "h"]);
}

#[test]
fn long_names_arent_kept() {
    let long = "d".repeat(5_000);
    assert_eq!(resolve(&format!("{long}/a.html"), "b.html"), None);
    assert_eq!(resolve("a.html", &format!("{long}.html")), None);
    assert_eq!(resolve("a.html", &format!("b.html#{long}")), None);
    assert!(resolve("a/b.html", &format!("{}.html", "d".repeat(900))).is_some());
    let all = read(&format!("<p id=\"{long}\">x</p><p id=\"b\">y</p>"));
    assert_eq!(all.places.into_keys().collect::<Vec<_>>(), ["b"]);
    // A section's name is in each line of the contents.
    let text = fb2(&format!(
        "<section id=\"{long}\"><title><p>A title</p></title></section>"
    ));
    let fb2 = Fb2::open(&text).unwrap();
    assert!(fb2.book().contents.iter().all(|l| l.name.len() < 100));
}

#[test]
fn long_titles_are_cut() {
    let long = "a title ".repeat(200_000);
    let ncx = format!(
        "<ncx><navMap><navPoint><text>{long}</text>{}</navPoint></navMap></ncx>",
        "<content src=\"a.html\"/>".repeat(300)
    );
    let list = "<item id=\"i\" href=\"a.html\"/><item id=\"n\" href=\"n.ncx\" media-type=\"application/x-dtbncx+xml\"/>";
    let all = package(list, "<spine toc=\"n\"><itemref idref=\"i\"/></spine>");
    let file = epub(
        "b.opf",
        &all,
        &[("a.html", b"<p>a</p>"), ("n.ncx", ncx.as_bytes())],
    );
    let book = soon(|| Epub::open(Zipped::open(Cursor::new(file)).unwrap()).unwrap());
    assert_eq!(book.book().contents.len(), 300);
    assert!(book
        .book()
        .contents
        .iter()
        .all(|l| (400..=500).contains(&l.title.len())));
    let text = format!("<section><title><p>{long}</p></title><p>a</p></section>");
    let book = Fb2::open(&fb2(&text)).unwrap();
    assert!(book.book().contents.iter().all(|l| l.title.len() <= 500));
    assert!(as_a_title(&"ü".repeat(2_000)).len() <= 500);
    assert_eq!(as_a_title("  two \n words "), "two words");
}

/// Ten thousand records that are all the same megabyte of the file.
#[test]
fn a_kindle_book_has_each_piece_once() {
    let text = vec![b'a'; 100_000];
    let head = header(6, false, 2_000, &[]);
    let mut starts = vec![0];
    starts.extend(std::iter::repeat_n(head.len(), 2_001));
    let mut file = palm(&starts, &[head, text].concat());
    // The last one is where the text ends.
    let end = file.len() as u32 - 1;
    let last = 78 + 8 * 2_001;
    file[last..last + 4].copy_from_slice(&end.to_be_bytes());
    let got = Kindle::open(Box::new(Cursor::new(file)));
    assert!(got.is_err() || got.unwrap().book().parts.len() < 10);
}

#[test]
fn what_a_table_of_a_kindle_book_says_for_nobody_isnt_kept() {
    let tags: Vec<[u8; 4]> = (0..250).map(|n| [n as u8 + 1, 0, 1, 0]).collect();
    let all: Vec<Vec<u8>> = (0..1_000).map(|_| vec![0, 1]).collect();
    let file = joined(&[table_top(&tags, 1, 0), entries(&all)]);
    assert!(kindle::entries_that_say_something(Box::new(Cursor::new(file))) == Some((1_000, 0)));
}

#[test]
fn an_rtf_has_an_end() {
    let long = "a".repeat(100_000);
    let link = format!("{{\\field{{\\*\\fldinst HYPERLINK \"https://{long}\"}}{{\\fldrslt ");
    let text = format!("{{\\rtf1 {link}{}}}}}}}", "\\b a\\b0 a".repeat(2_000));
    let page = soon(|| rtf::page(&text)).unwrap();
    assert!(page.blocks[0].words.iter().all(|r| r.link.is_empty()));
    let text = format!("{{\\rtf1 {}}}", "a\\par ".repeat(300_000));
    assert!(soon(|| rtf::page(&text)).is_none(), "more than one page");
    // Halves of Japanese letters, one after the other.
    let text = format!("{{\\rtf1\\ansicpg932 {}}}", "\\'81a".repeat(200_000));
    assert!(soon(|| rtf::page(&text)).is_some());
    let text = "{\\rtf1\\ansicpg932 \\'83A\\'83\\'89a\\'b1}";
    let page = rtf::page(text).unwrap();
    assert_eq!(page.blocks[0].words[0].text, "アラaｱ");
}

#[test]
fn addresses_that_arent_any_are_read_once() {
    for one in ["(www./", "(www.a", "www.", "(http://", "www"] {
        assert!(
            soon(|| crate::web_links::links(&one.repeat(50_000))).len() <= 1,
            "{one}"
        );
        assert!(
            soon(|| markdown::addresses(&one.repeat(50_000))).len() <= 1,
            "{one}"
        );
    }
}
