//! Ebooks (task #461): a quick look at a book, in the style of our Markdown pages. The plan is `.taskmaster/docs/ebooks-plan.md`, by Rachula.
//!
//! A book is a file from a stranger. Nothing in it is run or fetched, no name in it becomes a path on the disk, and every number in it is only believed up to a limit. A
//! book that its store has locked is named as locked and never unlocked.

#[cfg(test)]
pub(crate) mod attack_tests;
pub mod comic;
pub mod cover;
pub mod epub;
pub mod fb2;
#[cfg(feature = "fuzz-internals")]
pub mod fuzz;
pub mod headings;
pub mod html;
pub mod kindle;
#[cfg(test)]
mod limits_tests;
pub mod photo;
pub mod shelf;
pub mod style;

/// As much of a text as a title may have, without what's only there for the page's look.
pub(crate) fn as_a_title(words: &str) -> String {
    let mut title = String::new();
    for word in words.split_whitespace() {
        if title.len() >= MOST_IN_A_TITLE {
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(&word[..word.floor_char_boundary(MOST_IN_A_TITLE.min(word.len()))]);
    }
    title.truncate(title.floor_char_boundary(MOST_IN_A_TITLE.min(title.len())));
    title
}

/// What a decoder is told about a picture of a book: only what kind it is. The book's own name for it can be any path, and some decoders look for files beside it or
/// hand the file to another program. One that says nothing goes by its bytes.
pub fn decode_name(name: &str) -> String {
    let path = std::path::Path::new(name);
    let ending = path.extension().and_then(|e| e.to_str());
    match ending.filter(|_| crate::text_file::markdown::is_picture(path)) {
        Some(ending) => format!("picture.{}", ending.to_ascii_lowercase()),
        None => "picture".into(),
    }
}

use std::collections::HashMap;

/// Files of the reading order that are kept.
pub const MOST_PARTS: usize = 10_000;
/// Lines of the contents.
pub const MOST_LINES: usize = 20_000;
/// One file of the reading order, unpacked.
pub const MOST_IN_A_PART: usize = 16 << 20;
/// Letters of a title. A book can have one of a megabyte, and give it to each line of its contents.
pub const MOST_IN_A_TITLE: usize = 500;
/// Bytes in the name of a file, with its folders, and in the name of a place. They're joined and copied for each file, part, picture and link.
pub const MOST_IN_A_NAME: usize = 1000;

/// Why a book doesn't open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// By the store that it came from, or by a library.
    Locked,
    /// Something else with a book's ending.
    NoBook,
    Damaged,
    TooLarge,
    /// It's packed in a way that Blaze doesn't know.
    Unknown,
}

/// What a book is, without its text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    pub title: String,
    pub author: String,
    pub language: String,
    /// "EPUB 3"
    pub format: String,
    /// By its name inside the book.
    pub cover: Option<String>,
    /// Each has the name of its file inside the book, in the order of reading.
    pub parts: Vec<String>,
    /// There are more than are kept.
    pub more: bool,
    pub contents: Vec<Line>,
    /// Its pages are laid out for one size of paper, as in a comic or a children's book.
    pub fixed: bool,
    /// Nearly every page is one picture ([`comic::is_one`]).
    pub comic: bool,
}

/// A line of the contents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// From 0 on.
    pub level: u8,
    pub title: String,
    /// Which part it leads to, and to which name in there, or to its beginning. `None`: it's only a heading for those below it.
    pub part: Option<usize>,
    pub name: String,
}

/// What came out of a book, up to a limit.
#[derive(Debug)]
pub struct Got {
    pub bytes: Vec<u8>,
    /// There was more.
    pub cut: bool,
}

/// The files in a book, whatever it is on the outside: a ZIP, or a folder.
pub trait Container {
    fn names(&self) -> Vec<String>;
    /// `None`: it can't be read. Never more than `most` bytes, whatever the book says about its size.
    fn read(&mut self, name: &str, most: usize) -> Option<Got>;
}

/// An open book, whatever it's written in. Each of these can take long and runs on a worker.
pub trait Volume: Send {
    fn book(&self) -> &Book;
    /// One part as pages, from its first `most` bytes. `None`: it can't be read. The flag says that it was too long and is cut.
    fn begins(&mut self, part: usize, most: usize) -> Option<(html::Chapter, bool)>;
    fn chapter(&mut self, part: usize) -> Option<(html::Chapter, bool)> {
        self.begins(part, MOST_IN_A_PART)
    }
    /// A picture of the book, by the word that a page has for it. `None` also for one with more than `most` bytes.
    fn picture(&mut self, word: &str, most: usize) -> Option<Vec<u8>>;
}

/// A word in a page that leads to another place in the book, or is a picture of it. No web address begins like that, and no host opens it by itself.
pub const INSIDE: &str = "book:";

/// Finds a file by the name that somebody has written: as it is first, and then without regard to capitals.
#[derive(Debug, Default)]
pub struct Names {
    exact: HashMap<String, usize>,
    loose: HashMap<String, usize>,
    all: Vec<String>,
}

impl Names {
    pub fn of(all: Vec<String>) -> Names {
        let (mut exact, mut loose) = (HashMap::new(), HashMap::new());
        for (n, name) in all.iter().enumerate() {
            exact.entry(name.clone()).or_insert(n);
            loose.entry(name.to_lowercase()).or_insert(n);
        }
        Names { exact, loose, all }
    }

    pub fn find(&self, name: &str) -> Option<&str> {
        let found = self.exact.get(name);
        let found = found.or_else(|| self.loose.get(&name.to_lowercase()))?;
        Some(&self.all[*found])
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.all.iter().map(String::as_str)
    }
}

/// Where a link leads that's written in the file `from`: the name of a file in the book, and the name of a place in there. `None`: out of the book.
pub fn resolve(from: &str, link: &str) -> Option<(String, String)> {
    let (file, place) = link.split_once('#').unwrap_or((link, ""));
    let file = file.split('?').next().unwrap_or_default();
    if from.len() + file.len() > 4 * MOST_IN_A_NAME || place.len() > 4 * MOST_IN_A_NAME {
        return None;
    }
    let place = crate::text_file::markdown::plain(place);
    if file.is_empty() {
        return Some((from.to_string(), place));
    }
    let file = crate::text_file::markdown::plain(file);
    // A scheme, another computer, a drive, or something that no file in a book is called.
    if file.contains([':', '\\', '\0']) || file.starts_with('/') {
        return None;
    }
    let mut steps: Vec<&str> = from.split('/').collect();
    steps.pop();
    for step in file.split('/') {
        match step {
            "" | "." => {}
            ".." => _ = steps.pop()?,
            step => steps.push(step),
        }
    }
    let file = steps.join("/");
    (file.len() <= MOST_IN_A_NAME && place.len() <= MOST_IN_A_NAME).then_some((file, place))
}

/// The text of a file: by its byte order mark, by what it says of itself, or as UTF-8. One that says UTF-8 and isn't is an old Windows text most of the time.
pub fn decode(bytes: &[u8]) -> String {
    use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};
    if let Some((encoding, mark)) = Encoding::for_bom(bytes) {
        return encoding
            .decode_without_bom_handling(&bytes[mark..])
            .0
            .into_owned();
    }
    // Without a mark, `<?` in two bytes each says it as well.
    match bytes {
        [b'<', 0, ..] => return UTF_16LE.decode_without_bom_handling(bytes).0.into_owned(),
        [0, b'<', ..] => return UTF_16BE.decode_without_bom_handling(bytes).0.into_owned(),
        _ => {}
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let after = |word: &str| {
        let rest = &head[head.find(word)? + word.len()..];
        let rest = rest.trim_start_matches([' ', '=', '"', '\'']);
        let end = rest
            .find(['"', '\'', ' ', '?', '>', ';', '/'])
            .unwrap_or(rest.len());
        Encoding::for_label(&rest.as_bytes()[..end])
    };
    let says = after("encoding")
        .or_else(|| after("charset"))
        .unwrap_or(UTF_8);
    // Nobody can read this in two bytes, as it was read in one until here.
    let says = if says == UTF_16LE || says == UTF_16BE {
        UTF_8
    } else {
        says
    };
    let (text, wrong) = says.decode_without_bom_handling(bytes);
    match wrong && says == UTF_8 {
        true => WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
        false => text.into_owned(),
    }
}

#[cfg(test)]
mod damage_tests;
#[cfg(test)]
pub(crate) mod tests;
