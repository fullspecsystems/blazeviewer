//! FictionBook 2: a whole book in one XML file, with its pictures as Base64 at the end. Each of its chapters becomes a little HTML that
//! [`super::html`] knows, and no XML is kept. Nothing leads out of the file, as a picture is asked for by a name that's in it.

use std::collections::HashMap;

use quick_xml::events::{BytesStart, Event};

use super::epub::{attribute, local, plain_signs, walk};
use super::html::{self, Chapter, Links};
use super::style::Styles;
use super::{as_a_title, Book, Line, Trouble, Volume, INSIDE, MOST_LINES, MOST_PARTS};
use super::{MOST_IN_A_NAME, MOST_IN_A_TITLE};
use crate::text_file::markdown;

/// A larger file isn't read.
pub const MOST: usize = 64 << 20;
/// A chapter with more letters than this goes on in another part where a section in it begins.
const LONG: usize = 60_000;
/// All parts together as HTML. A `"` is six times as long there, and a section gets a name, so a small file could become a very large one. What comes after that isn't shown.
const MOST_HTML: usize = 32 << 20;
const MOST_NAMES: usize = 200_000;
const MOST_AUTHORS: usize = 50;
const MOST_PICTURES: usize = 20_000;

#[derive(Debug, Default)]
pub struct Fb2 {
    book: Book,
    /// Each part as HTML.
    parts: Vec<String>,
    pictures: HashMap<String, Vec<u8>>,
    /// The part that each name is in.
    names: HashMap<String, usize>,
}

impl Fb2 {
    pub fn open(text: &str) -> Result<Self, Trouble> {
        let mut maker = Maker::default();
        let whole = walk(text, |event| match event {
            Event::Start(tag) => maker.begins(&tag, false),
            Event::Empty(tag) => maker.begins(&tag, true),
            Event::End(tag) => maker.ends(&tag.local_name().as_ref().to_ascii_lowercase()),
            Event::Text(words) => maker.says(&words),
            Event::CData(words) => maker.says(&words),
            Event::GeneralRef(name) => maker.says(&plain_signs(&format!("&{};", &*name))),
            _ => {}
        });
        match (maker.is_one, maker.fb2.parts.is_empty()) {
            (false, _) => Err(Trouble::NoBook),
            (true, true) if whole => Err(Trouble::NoBook),
            (true, true) => Err(Trouble::Damaged),
            // Half of a book is half of a book.
            (true, false) => Ok(maker.done()),
        }
    }
}

impl Volume for Fb2 {
    fn book(&self) -> &Book {
        &self.book
    }

    fn begins(&mut self, part: usize, most: usize) -> Option<(Chapter, bool)> {
        let whole = self.parts.get(part)?;
        let html = &whole[..whole.floor_char_boundary(most.min(whole.len()))];
        let chapter = html::chapter(html, true, Styles::default(), self);
        let more = html.len() < whole.len() || chapter.more;
        Some((chapter, more))
    }

    fn picture(&mut self, word: &str, most: usize) -> Option<Vec<u8>> {
        let bytes = self.pictures.get(word.strip_prefix(INSIDE)?)?;
        (bytes.len() <= most).then(|| bytes.clone())
    }
}

impl Links for Fb2 {
    fn link(&self, to: &str) -> String {
        if let markdown::Leads::Out(to) = markdown::leads(to) {
            return to;
        }
        let name = to.strip_prefix('#').unwrap_or_default();
        let part = self.names.get(name);
        part.map_or(String::new(), |part| format!("{INSIDE}{part}#{name}"))
    }

    fn picture(&self, from: &str) -> String {
        match from.strip_prefix('#') {
            Some(name) => format!("{INSIDE}{name}"),
            None => match markdown::leads(from) {
                markdown::Leads::Out(to) => to,
                _ => String::new(),
            },
        }
    }
}

/// What has been read so far, and where the reader is.
#[derive(Default)]
struct Maker {
    fb2: Fb2,
    /// It began as such a file does.
    is_one: bool,
    /// In `<title-info>`, in an author there, and the element whose words come now.
    about: bool,
    author: bool,
    now: String,
    authors: Vec<String>,
    /// In a `<body>`, in one of notes, and how many sections deep.
    body: bool,
    notes: bool,
    depth: usize,
    /// The words of the title that's being read, and the name of the section that it's for.
    title: Option<String>,
    section: String,
    /// The picture that's being read: its name and its letters.
    picture: Option<(String, Vec<u8>)>,
    pictures: usize,
    sections: usize,
    /// How long all parts are together, and whether that's enough.
    written: usize,
    full: bool,
}

/// Written as HTML, up to `most` bytes. `false`: it didn't all go in.
fn escapes(words: &str, to: &mut String, most: usize) -> bool {
    let end = to.len().saturating_add(most);
    let mut done = 0;
    for (at, sign) in words.match_indices(['&', '<', '>', '"']) {
        to.push_str(&words[done..at]);
        to.push_str(match sign {
            "&" => "&amp;",
            "<" => "&lt;",
            ">" => "&gt;",
            _ => "&quot;",
        });
        done = at + 1;
        if to.len() > end {
            return false;
        }
    }
    let left = &words[done..];
    let fits = left.floor_char_boundary(left.len().min(end.saturating_sub(to.len())));
    to.push_str(&left[..fits]);
    fits == left.len()
}

fn escaped(words: &str) -> String {
    let mut to = String::with_capacity(words.len());
    escapes(words, &mut to, MOST_HTML);
    to
}

/// What stands for an element in HTML. `None`: nothing, and its words count.
fn stands_for(name: &str) -> Option<&'static str> {
    Some(match name {
        "emphasis" => "i",
        "strong" => "b",
        "strikethrough" => "s",
        "code" => "code",
        "sub" => "sub",
        "sup" => "sup",
        "p" | "stanza" | "date" => "p",
        "poem" => "div",
        "epigraph" | "cite" | "annotation" => "blockquote",
        "table" => "table",
        "tr" => "tr",
        "th" => "th",
        "td" => "td",
        _ => return None,
    })
}

impl Maker {
    fn html(&mut self) -> &mut String {
        let parts = &mut self.fb2.parts;
        if parts.is_empty() {
            parts.push(String::new());
        }
        let last = parts.len() - 1;
        &mut parts[last]
    }

    /// As HTML, as long as there's room in the book.
    fn writes(&mut self, html: &str) {
        if !self.full {
            self.html().push_str(html);
            self.has_written(html.len());
        }
    }

    fn has_written(&mut self, bytes: usize) {
        self.written += bytes;
        if self.written > MOST_HTML {
            // Half of a book is half of a book.
            (self.full, self.fb2.book.more) = (true, true);
        }
    }

    fn next_part(&mut self) {
        if self.html().is_empty() {
            return;
        }
        if self.fb2.parts.len() < MOST_PARTS {
            self.fb2.parts.push(String::new());
        } else {
            self.fb2.book.more = true;
        }
    }

    /// From 1 on.
    fn heading(&self) -> usize {
        self.depth.clamp(1, 6)
    }

    fn begins(&mut self, tag: &BytesStart, empty: bool) {
        let name = local(tag);
        if self.body {
            return self.begins_in_a_body(&name, tag, empty);
        }
        match &*name {
            "fictionbook" => self.is_one = true,
            "title-info" => self.about = !empty,
            "body" if self.is_one && !empty => {
                (self.body, self.depth) = (true, 0);
                self.notes = attribute(tag, "name").is_some();
                self.section = String::new();
                self.next_part();
            }
            "binary" if !empty => {
                self.picture = attribute(tag, "id").map(|name| (name, Vec::new()));
            }
            "image" if self.about && self.fb2.book.cover.is_none() => {
                let to = attribute(tag, "href").unwrap_or_default();
                self.fb2.book.cover = to.strip_prefix('#').map(str::to_string);
            }
            "author" if self.about => {
                self.author = !empty && self.authors.len() < MOST_AUTHORS;
                if self.author {
                    self.authors.push(String::new());
                }
            }
            _ => {
                // Its names have a space between them.
                if let Some(author) = self.authors.last_mut().filter(|_| self.author) {
                    author.push(' ');
                }
                self.now = if empty { String::new() } else { name };
            }
        }
    }

    fn begins_in_a_body(&mut self, name: &str, tag: &BytesStart, empty: bool) {
        if self.full {
            return;
        }
        // Each line of the contents has the name of its section, and a file can have one of a megabyte.
        let short = |id: &String| id.len() <= MOST_IN_A_NAME;
        let mut id = attribute(tag, "id").filter(short).unwrap_or_default();
        if name == "section" {
            self.depth += usize::from(!empty);
            // Notes are short, and there can be thousands.
            if self.depth == 1 && !self.notes || self.html().len() > LONG {
                self.next_part();
            }
            if id.is_empty() && self.fb2.names.len() < MOST_NAMES {
                self.sections += 1;
                id = format!("\u{b6}{}", self.sections); // for the contents
            }
            self.section = id.clone();
        }
        let place = match id.is_empty() {
            true => String::new(),
            false => {
                self.html(); // there's a part
                let part = self.fb2.parts.len() - 1;
                if self.fb2.names.len() < MOST_NAMES {
                    self.fb2.names.entry(id.clone()).or_insert(part);
                }
                format!(" id=\"{}\"", escaped(&id))
            }
        };
        let opens = match name {
            "section" => format!("<div{place}>"),
            "title" => {
                self.title = Some(String::new());
                format!("<h{}>", self.heading())
            }
            // A title can have several lines.
            "p" if self.title.is_some() => match self.title.as_mut().filter(|t| !t.is_empty()) {
                Some(title) => {
                    title.push(' ');
                    "<br/>".into()
                }
                None => String::new(),
            },
            "text-author" => format!("<p{place}><i>"),
            "subtitle" => format!("<p{place}><b>"),
            "a" => {
                let to = attribute(tag, "href").unwrap_or_default();
                let note = attribute(tag, "type").is_some_and(|t| t == "note");
                let what = if note { " role=\"doc-noteref\"" } else { "" };
                format!("<a{place}{what} href=\"{}\">", escaped(&to))
            }
            "image" => {
                let from = attribute(tag, "href").unwrap_or_default();
                let words = attribute(tag, "alt").unwrap_or_default();
                let (from, words) = (escaped(&from), escaped(&words));
                format!("<img{place} src=\"{from}\" alt=\"{words}\"/>")
            }
            name => stands_for(name).map_or(String::new(), |n| format!("<{n}{place}>")),
        };
        self.writes(&opens);
        if empty && name != "image" {
            self.ends(name);
        }
    }

    fn ends(&mut self, name: &str) {
        if !self.body {
            match name {
                "title-info" => self.about = false,
                "author" => self.author = false,
                "binary" => self.keeps_picture(),
                _ => self.now.clear(),
            }
            return;
        }
        if self.full && name != "body" {
            return;
        }
        let closes = match name {
            "body" => {
                self.body = false;
                return;
            }
            "section" => {
                self.depth = self.depth.saturating_sub(1);
                "</div>".into()
            }
            "title" => {
                self.keeps_title();
                format!("</h{}>", self.heading())
            }
            "p" if self.title.is_some() => String::new(),
            "v" => "<br/>".into(),
            "text-author" => "</i></p>".into(),
            "subtitle" => "</b></p>".into(),
            "a" => "</a>".into(),
            name => stands_for(name).map_or(String::new(), |n| format!("</{n}>")),
        };
        self.writes(&closes);
    }

    fn says(&mut self, words: &str) {
        if let Some((_, letters)) = &mut self.picture {
            letters.extend(words.bytes().filter(|b| !b.is_ascii_whitespace()));
        } else if self.body {
            if let Some(title) = self
                .title
                .as_mut()
                .filter(|t| t.len() < 4 * MOST_IN_A_TITLE)
            {
                title.push_str(
                    &words[..words.floor_char_boundary(4 * MOST_IN_A_TITLE.min(words.len()))],
                );
            }
            if !self.full {
                let most = MOST_HTML.saturating_sub(self.written) + 1;
                let html = self.html();
                let before = html.len();
                let whole = escapes(words, html, most);
                let bytes = html.len() - before;
                self.has_written(bytes + usize::from(!whole) * MOST_HTML);
            }
        } else if self.about {
            let book = &mut self.fb2.book;
            match &*self.now {
                "book-title" => book.title.push_str(words),
                "lang" => book.language.push_str(words),
                "first-name" | "middle-name" | "last-name" | "nickname" if self.author => {
                    if let Some(author) = self.authors.last_mut() {
                        author.push_str(words);
                    }
                }
                _ => {}
            }
        }
    }

    fn keeps_title(&mut self) {
        let Some(title) = self.title.take() else {
            return;
        };
        let title = as_a_title(&title);
        // Each note has its number as a title, and the contents don't name those.
        let counts = !self.notes || self.depth == 0;
        let lines = &mut self.fb2.book.contents;
        if counts && !title.is_empty() && lines.len() < MOST_LINES {
            lines.push(Line {
                level: self.depth.saturating_sub(1).min(255) as u8,
                title,
                part: Some(self.fb2.parts.len().saturating_sub(1)),
                name: self.section.clone(),
            });
        }
    }

    fn keeps_picture(&mut self) {
        let Some((name, letters)) = self.picture.take() else {
            return;
        };
        if let Some(bytes) = from_base64(&letters) {
            self.pictures += bytes.len();
            let some = self.fb2.pictures.len() < MOST_PICTURES;
            if some && self.pictures <= MOST && name.len() <= MOST_IN_A_NAME {
                self.fb2.pictures.entry(name).or_insert(bytes);
            }
        }
    }

    fn done(mut self) -> Fb2 {
        let fb2 = &mut self.fb2;
        let book = &mut fb2.book;
        let tidy = |s: &str| as_a_title(s);
        (book.title, book.language) = (tidy(&book.title), tidy(&book.language));
        let authors = self.authors.iter().map(|a| tidy(a));
        let authors: Vec<_> = authors.filter(|a| !a.is_empty()).take(50).collect();
        book.author = as_a_title(&authors.join(", "));
        book.format = "FictionBook 2".into();
        // Its cover isn't in the text, so it comes before that.
        book.cover = (book.cover.take()).filter(|c| fb2.pictures.contains_key(c));
        if let Some(cover) = &book.cover {
            let cover = format!("<p><img src=\"#{}\"/></p>", escaped(cover));
            fb2.parts.insert(0, cover);
            fb2.names.values_mut().for_each(|part| *part += 1);
            let parts = book.contents.iter_mut().filter_map(|l| l.part.as_mut());
            parts.for_each(|part| *part += 1);
        }
        book.parts = (1..=fb2.parts.len()).map(|n| n.to_string()).collect();
        self.fb2
    }
}

/// `None`: there's something else in it. Some writers leave the signs at the end away.
fn from_base64(letters: &[u8]) -> Option<Vec<u8>> {
    let end = letters
        .iter()
        .rposition(|b| *b != b'=')
        .map_or(0, |n| n + 1);
    let mut bytes = Vec::with_capacity(end / 4 * 3 + 3);
    let (mut bits, mut count) = (0u32, 0);
    for letter in &letters[..end] {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        (bits, count) = (bits << 6 | u32::from(value), count + 6);
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::decode;

    fn book(name: &str) -> Result<Fb2, Trouble> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
        Fb2::open(&decode(
            &std::fs::read(format!("{folder}{name}.fb2")).unwrap(),
        ))
    }

    fn words(fb2: &mut Fb2, part: usize) -> Vec<String> {
        let (chapter, _) = fb2.chapter(part).unwrap();
        let blocks = chapter.pages.into_iter().flat_map(|p| p.blocks);
        let words = blocks.map(|b| b.words.iter().map(|r| &*r.text).collect::<String>());
        words.filter(|w| !w.trim().is_empty()).collect()
    }

    #[test]
    fn a_whole_book_in_one_file() {
        let mut fb2 = book("everything").unwrap();
        let about = fb2.book().clone();
        assert_eq!(
            (&*about.title, &*about.author),
            ("A made-up book", "Nobody Inparticular")
        );
        assert_eq!(
            (&*about.language, about.cover.as_deref()),
            ("en", Some("red.png"))
        );
        // The cover, the title, two chapters and the notes.
        assert_eq!(about.parts.len(), 5);
        let lines: Vec<_> = about
            .contents
            .iter()
            .map(|l| (l.level, &*l.title, l.part))
            .collect();
        let all = [
            (0, "Chapter", Some(1)),
            (0, "Chapter 1", Some(2)),
            (1, "Chapter 1.1", Some(2)),
            (0, "Chapter 2", Some(3)),
        ];
        assert_eq!(lines, all);
        let first = words(&mut fb2, 2);
        assert_eq!(first[0], "Chapter 1");
        assert!(first.contains(&"* * *".to_string()), "{first:?}");
        assert!(
            first.contains(&"Some words.\nSome words.".to_string()),
            "a poem: {first:?}"
        );
        // A note's number leads to the note.
        let (chapter, _) = fb2.chapter(2).unwrap();
        let mut runs = chapter.pages[0].blocks.iter().flat_map(|b| &b.words);
        let note = runs.find(|r| r.text == "[1]").unwrap();
        assert_eq!(note.link, "book:4#n1");
        assert!(fb2.chapter(4).unwrap().0.places.contains_key("n1"));
        assert!(runs.any(|r| r.picture == "book:red.png"));
        let bytes = Volume::picture(&mut fb2, "book:red.png", 1 << 20).unwrap();
        assert!(bytes.starts_with(b"\x89PNG") && bytes.ends_with(b"\xaeB`\x82"));
        assert!(Volume::picture(&mut fb2, "book:red.png", 10).is_none());
        assert!(Volume::picture(&mut fb2, "book:other", 1 << 20).is_none());
    }

    #[test]
    fn old_encodings_and_broken_files() {
        assert_eq!(
            book("windows-1251").unwrap().book().title,
            "Выдуманная книга"
        );
        let mut half = book("cut-off").unwrap();
        assert!(!words(&mut half, 0).is_empty());
        // Its words are there, without the picture.
        let mut bad = book("bad-picture").unwrap();
        let parts = bad.book().parts.len();
        assert!((0..parts).any(|n| !words(&mut bad, n).is_empty()));
        let bomb = book("bomb-entities").map(|b| b.parts.iter().map(String::len).sum::<usize>());
        assert!(bomb.is_ok_and(|n| n < 10_000), "nothing is filled in");
        for not in [
            "",
            "<html><p>A page</p></html>",
            "FictionBook",
            "<FictionBook/>",
        ] {
            assert!(Fb2::open(not).is_err(), "{not}");
        }
    }

    #[test]
    fn sections_without_an_end_take_no_stack() {
        let deep = "<FictionBook><body>".to_string() + &"<section><p>a</p>".repeat(100_000);
        let fb2 = Fb2::open(&deep).unwrap();
        assert!(fb2.parts.len() > 1 && fb2.parts.len() < MOST_PARTS);
    }

    #[test]
    fn letters_become_bytes() {
        for (letters, bytes) in [("", ""), ("TQ==", "M"), ("TWE", "Ma"), ("TWFu", "Man")] {
            assert_eq!(from_base64(letters.as_bytes()).unwrap(), bytes.as_bytes());
        }
        assert_eq!(from_base64(b"TW!u"), None);
    }
}
