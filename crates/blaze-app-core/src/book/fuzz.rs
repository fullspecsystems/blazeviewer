//! For `fuzz/fuzz_targets/book_open.rs`: books made of any bytes, read from the first page to the last.

use std::io::Cursor;

use super::epub::Epub;
use super::shelf::open_book;
use super::{html, Container, Got, Volume, INSIDE};

/// Nobody reads more parts of a made-up one.
const PARTS: usize = 40;

/// A book as a whole: a ZIP, a Palm database or a FictionBook.
pub fn whole(bytes: &[u8]) {
    if let Ok(mut book) = open_book(Box::new(Cursor::new(bytes.to_vec()))) {
        read(&mut *book);
    }
}

/// An EPUB without its ZIP, whose check sums would keep nearly everything out. The files in it are divided by two bytes that no text has.
pub fn unpacked(bytes: &[u8]) {
    let mut files = vec![Vec::new()];
    for piece in bytes.split(|b| *b == 0xFF) {
        match piece {
            [] => files.push(Vec::new()),
            _ => files.last_mut().unwrap().extend_from_slice(piece),
        }
    }
    if let Ok(mut book) = Epub::open(Loose(files)) {
        read(&mut book);
    }
}

fn read(book: &mut dyn Volume) {
    let parts = book.book().parts.len();
    let lines = &book.book().contents;
    assert!(lines.iter().all(|l| l.part.is_none_or(|p| p < parts)));
    let contents = lines.clone();
    for part in 0..parts.min(PARTS) {
        let Some((mut chapter, _)) = book.chapter(part) else {
            continue;
        };
        super::headings::from_contents(&mut chapter, &contents, part);
        for (page, block) in chapter.places.values() {
            assert!(
                chapter.pages[*page].blocks.len() > *block,
                "a place that isn't there"
            );
        }
        for word in pictures(&chapter) {
            let most = 1 << 20;
            assert!(book.picture(&word, most).is_none_or(|p| p.len() <= most));
        }
    }
}

fn pictures(chapter: &html::Chapter) -> Vec<String> {
    let blocks = chapter.pages.iter().flat_map(|p| &p.blocks);
    let cells = blocks.flat_map(|b| b.rows.iter().flatten().chain([&b.words]));
    let words = cells.flatten().map(|run| run.picture.clone());
    words.filter(|p| p.starts_with(INSIDE)).take(10).collect()
}

/// What a package calls its files is up to the bytes, so that links meet something.
struct Loose(Vec<Vec<u8>>);

const NAMES: &[&str] = &[
    "a.opf", "b.xhtml", "c.xhtml", "d.ncx", "e.css", "f.png", "g.xhtml",
];

impl Container for Loose {
    fn names(&self) -> Vec<String> {
        let here = NAMES.iter().zip(&self.0).map(|(name, _)| name.to_string());
        here.chain(["META-INF/container.xml".into()]).collect()
    }

    fn read(&mut self, name: &str, most: usize) -> Option<Got> {
        let all: &[u8] = match name {
            "META-INF/container.xml" => {
                br#"<container><rootfiles><rootfile full-path="a.opf"/></rootfiles></container>"#
            }
            _ => self.0.get(NAMES.iter().position(|n| *n == name)?)?,
        };
        let cut = all.len() > most;
        let bytes = all[..all.len().min(most)].to_vec();
        Some(Got { bytes, cut })
    }
}
