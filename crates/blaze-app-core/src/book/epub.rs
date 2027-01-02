//! EPUB: a ZIP, or a folder, with XHTML and pictures in it. One file says where the package file is, and that one has the title, the list of files and the order of
//! reading. Only those are read when a book opens, and then one chapter at a time.

use std::collections::HashMap;
use std::io::{Read, Seek};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::html::{self, Chapter, Links};
use super::style::Styles;
use super::{as_a_title, INSIDE, MOST_IN_A_NAME, MOST_IN_A_PART, MOST_LINES, MOST_PARTS};
use super::{decode, resolve, Book, Container, Got, Line, Names, Trouble, Volume};
use crate::text_file::markdown;

/// `container.xml` and `encryption.xml`.
const SMALL: usize = 1 << 20;
/// The package file and the contents.
const LARGE: usize = 8 << 20;
/// Files that a book lists.
const MOST_FILES: usize = 100_000;
/// Two ways of scrambling a font, so that nobody takes it out of the book and uses it. They lock nothing.
const FOR_FONTS: [&str; 2] = [
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

/// A book in a ZIP.
pub struct Zipped<R>(zip::ZipArchive<R>);

impl<R: Read + Seek> Zipped<R> {
    pub fn open(file: R) -> Result<Self, Trouble> {
        let zip = zip::ZipArchive::new(file);
        zip.map(Zipped).map_err(|_| Trouble::Damaged)
    }
}

impl<R: Read + Seek> Container for Zipped<R> {
    fn names(&self) -> Vec<String> {
        let names = self.0.file_names().flatten();
        let names = names.filter(|name| name.len() <= MOST_IN_A_NAME);
        names.map(|name| name.into_owned()).collect()
    }

    fn read(&mut self, name: &str, most: usize) -> Option<Got> {
        let entry = self.0.by_name(name).ok()?;
        let mut bytes = Vec::new();
        // What comes out is counted, and what the ZIP says about it isn't believed.
        let read = entry.take(most as u64 + 1).read_to_end(&mut bytes);
        // One that breaks off in the middle has its beginning.
        if read.is_err() && bytes.is_empty() {
            return None;
        }
        let cut = bytes.len() > most || read.is_err();
        bytes.truncate(most);
        Some(Got { bytes, cut })
    }
}

/// A file that the package file lists.
struct Item {
    id: String,
    name: String,
    kind: String,
    properties: String,
}

/// An EPUB that has been opened.
pub struct Epub<C> {
    files: C,
    names: Names,
    /// Which part each file is, the first time that it's in the order of reading.
    which: HashMap<String, usize>,
    pub book: Book,
}

pub(super) fn local(tag: &BytesStart) -> String {
    tag.local_name().as_ref().to_ascii_lowercase()
}

/// An attribute by its name, without regard to what stands before a colon.
pub(super) fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let mut all = tag.attributes();
    let mut all = all
        .with_checks(false)
        .flatten()
        .filter(|a| a.key.local_name().as_ref() == name);
    Some(plain_signs(&all.next()?.value))
}

/// `&amp;` and the like, and numbers. What a file has made up itself stays as it's written and is never filled in.
pub(super) fn plain_signs(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    quick_xml::escape::unescape_with(text, sign_called)
        .map_or_else(|_| text.to_string(), |t| t.into_owned())
}

/// The names that HTML has for signs. In a package file they're wrong, and common.
fn sign_called(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "eacute" => "é",
        "egrave" => "è",
        "agrave" => "à",
        "ccedil" => "ç",
        "auml" => "ä",
        "ouml" => "ö",
        "uuml" => "ü",
        "szlig" => "ß",
        _ => return None,
    })
}

/// Goes through an XML file. Returns whether it was one to its end.
pub(super) fn walk(text: &str, mut each: impl FnMut(Event)) -> bool {
    let mut xml = Reader::from_str(text);
    let config = xml.config_mut();
    (config.check_end_names, config.allow_unmatched_ends) = (false, true);
    loop {
        match xml.read_event() {
            Ok(Event::Eof) => return true,
            Ok(event) => each(event),
            Err(_) => return false,
        }
    }
}

fn is_chapter(item: &Item) -> bool {
    let ending = item
        .name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    let html = ["html", "xhtml", "htm", "xml"];
    item.kind.contains("html") || ending.is_some_and(|e| html.contains(&&*e))
}

impl<C: Container> Epub<C> {
    pub fn open(mut files: C) -> Result<Self, Trouble> {
        let names = Names::of(files.names());
        let package = Self::package(&mut files, &names)?;
        let text = files.read(&package, LARGE).ok_or(Trouble::Damaged)?;
        let mut epub = Epub {
            files,
            names,
            which: HashMap::new(),
            book: Book::default(),
        };
        if text.cut {
            return Err(Trouble::Damaged);
        }
        let locked = epub.locked();
        // A package file that's locked can't be read at all.
        if locked.contains(&package) {
            return Err(Trouble::Locked);
        }
        let (items, toc) = epub.read_package(&package, &decode(&text.bytes))?;
        if epub.book.parts.iter().any(|part| locked.contains(part)) {
            return Err(Trouble::Locked);
        }
        for (n, part) in epub.book.parts.iter().enumerate() {
            epub.which.entry(part.clone()).or_insert(n);
        }
        epub.book.contents = epub.contents(&items, &toc);
        Ok(epub)
    }

    /// Where the package file is.
    fn package(files: &mut C, names: &Names) -> Result<String, Trouble> {
        let container = names.find("META-INF/container.xml").map(str::to_string);
        let mut found = None;
        if let Some(got) = container.as_ref().and_then(|name| files.read(name, SMALL)) {
            walk(&decode(&got.bytes), |event| {
                if let Event::Start(tag) | Event::Empty(tag) = event {
                    if local(&tag) == "rootfile" && found.is_none() {
                        found = attribute(&tag, "full-path");
                    }
                }
            });
        }
        let named = found.as_deref().and_then(|name| names.find(name));
        // Without that file, or with a wrong name in it, there may be one all the same.
        let any = || {
            names
                .iter()
                .find(|name| name.to_ascii_lowercase().ends_with(".opf"))
        };
        match named.or_else(any) {
            Some(name) => Ok(name.to_string()),
            None if container.is_some() => Err(Trouble::Damaged),
            None => Err(Trouble::NoBook),
        }
    }

    /// The files that somebody has locked. Scrambled fonts aren't among them.
    fn locked(&mut self) -> Vec<String> {
        let name = self
            .names
            .find("META-INF/encryption.xml")
            .map(str::to_string);
        let Some(got) = name.and_then(|name| self.files.read(&name, SMALL)) else {
            return Vec::new();
        };
        let (mut locked, mut way) = (Vec::new(), String::new());
        walk(&decode(&got.bytes), |event| {
            let (Event::Start(tag) | Event::Empty(tag)) = event else {
                return;
            };
            match &*local(&tag) {
                "encrypteddata" => way.clear(),
                // The first one in there is the file's. The one of its key comes after that, or inside another element.
                "encryptionmethod" if way.is_empty() => {
                    way = attribute(&tag, "Algorithm").unwrap_or_default();
                }
                "cipherreference" if !FOR_FONTS.contains(&&*way) => {
                    let to = attribute(&tag, "URI").unwrap_or_default();
                    let to = resolve("", &to).map(|(name, _)| name);
                    let to = to.and_then(|name| self.names.find(&name).map(str::to_string));
                    locked.extend(to);
                }
                _ => {}
            }
        });
        locked
    }

    /// Title, files and order. Returns the files, and which one of them is the old kind of contents.
    fn read_package(&mut self, package: &str, text: &str) -> Result<(Vec<Item>, String), Trouble> {
        let mut items: Vec<Item> = Vec::new();
        let (mut spine, mut toc, mut cover) = (Vec::new(), String::new(), String::new());
        let (mut version, mut seen) = (String::new(), false);
        let mut words: Option<(String, String)> = None;
        let (mut title, mut author, mut language) = (String::new(), String::new(), String::new());
        let (mut fixed, mut more) = (false, false);
        let whole = walk(text, |event| match event {
            Event::Start(tag) | Event::Empty(tag) => match &*local(&tag) {
                "package" => {
                    seen = true;
                    version = attribute(&tag, "version").unwrap_or_default();
                }
                "item" if items.len() < MOST_FILES => {
                    let to = attribute(&tag, "href").unwrap_or_default();
                    let Some((name, _)) = resolve(package, &to) else {
                        return;
                    };
                    items.push(Item {
                        id: attribute(&tag, "id").unwrap_or_default(),
                        name,
                        kind: attribute(&tag, "media-type").unwrap_or_default(),
                        properties: attribute(&tag, "properties").unwrap_or_default(),
                    });
                }
                "spine" => toc = attribute(&tag, "toc").unwrap_or_default(),
                "itemref" => match spine.len() < MOST_PARTS {
                    true => spine.extend(attribute(&tag, "idref")),
                    false => more = true,
                },
                "meta" => {
                    let of = attribute(&tag, "name").unwrap_or_default();
                    if of.eq_ignore_ascii_case("cover") {
                        cover = attribute(&tag, "content").unwrap_or_default();
                    }
                    if of == "fixed-layout" {
                        fixed |= attribute(&tag, "content").is_some_and(|c| c == "true");
                    }
                    let property = attribute(&tag, "property").unwrap_or_default();
                    words = (property == "rendition:layout")
                        .then(|| ("layout".to_string(), String::new()));
                }
                name @ ("title" | "creator" | "language") => {
                    words = Some((name.to_string(), String::new()));
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, all)) = &mut words {
                    all.push_str(&text);
                }
            }
            Event::CData(text) => {
                if let Some((_, all)) = &mut words {
                    all.push_str(&text);
                }
            }
            Event::GeneralRef(name) => {
                if let Some((_, all)) = &mut words {
                    all.push_str(&plain_signs(&format!("&{};", &*name)));
                }
            }
            Event::End(_) => {
                let Some((of, all)) = words.take() else {
                    return;
                };
                let all = all.split_whitespace().collect::<Vec<_>>().join(" ");
                let short = all[..all.floor_char_boundary(1000.min(all.len()))].to_string();
                match &*of {
                    "title" if title.is_empty() => title = short,
                    "creator" if author.is_empty() => author = short,
                    "creator" if author.len() < 1000 => author = format!("{author}, {short}"),
                    "language" if language.is_empty() => language = short,
                    "layout" => fixed |= short == "pre-paginated",
                    _ => {}
                }
            }
            _ => {}
        });
        if !seen || (!whole && items.is_empty()) {
            return Err(Trouble::Damaged);
        }
        // By its number in the list, once: a spine can name the same file a hundred thousand times.
        let mut by_id = HashMap::new();
        for (n, item) in items.iter().enumerate() {
            by_id.entry(&*item.id).or_insert(n);
        }
        let find = |item: &Item| self.names.find(&item.name).map(str::to_string);
        let order = spine.iter().filter_map(|id| by_id.get(&**id));
        let mut parts: Vec<String> = order.filter_map(|n| find(&items[*n])).collect();
        if parts.is_empty() {
            // No order of reading: the one of the list is better than an empty page.
            let chapters = items
                .iter()
                .filter(|i| is_chapter(i) && !i.properties.contains("nav"));
            parts = chapters.filter_map(find).take(MOST_PARTS).collect();
        }
        if parts.is_empty() {
            return Err(Trouble::Damaged);
        }
        let named = items
            .iter()
            .find(|i| i.properties.split(' ').any(|p| p == "cover-image"));
        let by_id = || by_id.get(&*cover).map(|n| &items[*n]);
        // Some books have the name of the file there.
        let by_name = || {
            let (name, _) = resolve(package, &cover).filter(|_| !cover.is_empty())?;
            items.iter().find(|i| i.name == name)
        };
        let cover = named.or_else(by_id).or_else(by_name);
        let cover = cover.and_then(find).filter(|name| is_picture(name));
        self.book = Book {
            title,
            author,
            language,
            format: match version.split('.').next().unwrap_or_default() {
                "" => "EPUB".into(),
                version => format!(
                    "EPUB {}",
                    &version[..version.floor_char_boundary(4.min(version.len()))]
                ),
            },
            cover,
            parts,
            more,
            contents: Vec::new(),
            fixed,
            comic: false,
        };
        Ok((items, toc))
    }

    /// The contents: as EPUB 3 has them, or EPUB 2, or else the parts by their numbers.
    fn contents(&mut self, items: &[Item], toc: &str) -> Vec<Line> {
        let nav = items
            .iter()
            .find(|i| i.properties.split(' ').any(|p| p == "nav"));
        let ncx = items.iter().find(|i| i.id == toc && !toc.is_empty());
        let ncx = ncx.or_else(|| items.iter().find(|i| i.kind.contains("ncx")));
        for (item, old) in [(nav, false), (ncx, true)] {
            let name = item.and_then(|i| self.names.find(&i.name).map(str::to_string));
            let Some(name) = name else { continue };
            let Some(got) = self.files.read(&name, LARGE) else {
                continue;
            };
            let text = decode(&got.bytes);
            let lines = match old {
                true => self.ncx(&name, &text),
                false => self.nav(&name, &text),
            };
            if !lines.is_empty() {
                return lines;
            }
        }
        let parts = self.book.parts.iter().enumerate();
        parts
            .take(MOST_LINES)
            .map(|(n, _)| Line {
                title: format!("Part {}", n + 1),
                part: Some(n),
                ..Line::default()
            })
            .collect()
    }

    fn line(&self, from: &str, title: &str, link: Option<&str>, level: usize) -> Line {
        let to = link.and_then(|link| resolve(from, link));
        let part = to.as_ref().and_then(|(name, _)| self.part_of(name));
        Line {
            level: level.min(20) as u8,
            title: as_a_title(title),
            part,
            name: to.map(|(_, name)| name).unwrap_or_default(),
        }
    }

    fn part_of(&self, name: &str) -> Option<usize> {
        self.which.get(self.names.find(name)?).copied()
    }

    /// Lists in lists, with a link in each item.
    fn nav(&self, from: &str, text: &str) -> Vec<Line> {
        use html5gum::{Token, Tokenizer};
        let (mut lines, mut level, mut inside) = (Vec::new(), 0usize, false);
        // The words of an item, and where its link leads.
        let mut item: Option<(String, Option<String>)> = None;
        let mut put = |item: &mut Option<(String, Option<String>)>, level: usize| {
            if let Some((title, link)) = item.take().filter(|(t, _)| !t.trim().is_empty()) {
                lines.push(self.line(from, &title, link.as_deref(), level));
            }
            lines.len() < MOST_LINES
        };
        for token in Tokenizer::new(text).flatten() {
            match token {
                Token::StartTag(tag) if &*tag.name == b"nav" => {
                    let of = tag.attributes.get("epub:type".as_bytes());
                    let other = of.is_some_and(|of| !of.split(|b| *b == b' ').any(|w| w == b"toc"));
                    inside = !other;
                }
                Token::StartTag(tag) if inside => match &tag.name[..] {
                    b"ol" | b"ul" => {
                        if !put(&mut item, level.saturating_sub(1)) {
                            break;
                        }
                        level += 1;
                    }
                    b"li" => item = Some(Default::default()),
                    b"a" => {
                        let to = tag.attributes.get("href".as_bytes());
                        let to = to.map(|to| String::from_utf8_lossy(to).into_owned());
                        if let Some((_, link)) = item.as_mut().filter(|i| i.1.is_none()) {
                            *link = to;
                        }
                    }
                    _ => {}
                },
                Token::String(text) => {
                    if let Some((title, _)) = item.as_mut().filter(|i| i.0.len() < 2000) {
                        title.push_str(&String::from_utf8_lossy(&text[..text.len().min(4000)]));
                    }
                }
                Token::EndTag(tag) if inside => match &tag.name[..] {
                    b"nav" => break,
                    b"li" => {
                        if !put(&mut item, level.saturating_sub(1)) {
                            break;
                        }
                    }
                    b"ol" | b"ul" => level = level.saturating_sub(1),
                    _ => {}
                },
                _ => {}
            }
        }
        lines
    }

    fn ncx(&self, from: &str, text: &str) -> Vec<Line> {
        let (mut lines, mut level) = (Vec::<Line>::new(), 0usize);
        let (mut title, mut words) = (String::new(), false);
        walk(text, |event| match event {
            Event::Start(tag) | Event::Empty(tag) => match &*local(&tag) {
                "navpoint" => {
                    level += 1;
                    title.clear();
                }
                "text" => words = level > 0,
                "content" if level > 0 && lines.len() < MOST_LINES => {
                    let to = attribute(&tag, "src");
                    lines.push(self.line(from, &title, to.as_deref(), level - 1));
                }
                _ => {}
            },
            // One of some megabytes would be tidied again for each line that has it.
            Event::Text(text) if words && title.len() < 2000 => {
                title.push_str(&text[..text.floor_char_boundary(4000.min(text.len()))]);
            }
            Event::GeneralRef(name) if words && title.len() < 2000 => {
                title.push_str(&plain_signs(&format!("&{};", &*name)));
            }
            Event::End(tag) => match &*tag.local_name().as_ref().to_ascii_lowercase() {
                "navpoint" => level = level.saturating_sub(1),
                "text" => words = false,
                _ => {}
            },
            _ => {}
        });
        lines
    }

    /// Where a link of a page leads, by the word that the page has for it: a part, and the name of a place in there.
    pub fn place(&self, word: &str) -> Option<(usize, String)> {
        let (part, name) = word.strip_prefix(INSIDE)?.split_once('#')?;
        let part = part.parse().ok().filter(|n| *n < self.book.parts.len())?;
        Some((part, name.to_string()))
    }
}

impl<C: Container + Send> Volume for Epub<C> {
    fn book(&self) -> &Book {
        &self.book
    }

    fn chapter(&mut self, part: usize) -> Option<(Chapter, bool)> {
        let name = self.book.parts.get(part)?.clone();
        let got = self.files.read(&name, MOST_IN_A_PART)?;
        let text = decode(&got.bytes);
        let mut styles = Styles::default();
        for sheet in style_sheets(&text) {
            let sheet = resolve(&name, &sheet).map(|(name, _)| name);
            let sheet = sheet.and_then(|name| self.names.find(&name).map(str::to_string));
            if let Some(got) = sheet.and_then(|name| self.files.read(&name, super::style::MOST)) {
                styles.read(&decode(&got.bytes));
            }
        }
        let head = &text[..text.floor_char_boundary(text.len().min(1024))];
        let strict = head.trim_start().starts_with("<?xml") || head.contains("xhtml");
        let strict = strict || name.to_ascii_lowercase().ends_with(".xhtml");
        let here = Here {
            epub: self,
            name: &name,
        };
        let chapter = html::chapter(&text, strict, styles, &here);
        let more = got.cut || chapter.more;
        Some((chapter, more))
    }

    fn picture(&mut self, word: &str, most: usize) -> Option<Vec<u8>> {
        let name = self.names.find(word.strip_prefix(INSIDE)?)?.to_string();
        let got = self.files.read(&name, most).filter(|got| !got.cut)?;
        Some(got.bytes)
    }
}

fn is_picture(name: &str) -> bool {
    markdown::is_picture(std::path::Path::new(name))
}

/// The style sheets that a chapter names in its head.
pub(super) fn style_sheets(html: &str) -> Vec<String> {
    use html5gum::{Token, Tokenizer};
    let head = html.find("<body").unwrap_or(html.len().min(64 << 10));
    let head = &html[..html.floor_char_boundary(head)];
    let mut sheets = Vec::new();
    for token in Tokenizer::new(head).flatten() {
        let Token::StartTag(tag) = token else {
            continue;
        };
        let of = |name: &str| tag.attributes.get(name.as_bytes());
        let style = of("rel").is_some_and(|r| r.to_ascii_lowercase().starts_with(b"stylesheet"));
        if &*tag.name == b"link" && style && sheets.len() < 32 {
            sheets.extend(of("href").map(|to| String::from_utf8_lossy(to).into_owned()));
        }
    }
    sheets
}

/// The links of one chapter.
struct Here<'a, C> {
    epub: &'a Epub<C>,
    name: &'a str,
}

impl<C: Container> Links for Here<'_, C> {
    fn link(&self, to: &str) -> String {
        if let markdown::Leads::Out(to) = markdown::leads(to) {
            return to;
        }
        let Some((file, name)) = resolve(self.name, to) else {
            return String::new();
        };
        match self.epub.part_of(&file) {
            Some(part) => format!("{INSIDE}{part}#{name}"),
            None => String::new(),
        }
    }

    fn picture(&self, from: &str) -> String {
        if let markdown::Leads::Out(to) = markdown::leads(from) {
            return to;
        }
        let name = resolve(self.name, from).map(|(name, _)| name);
        let name = name.filter(|name| is_picture(name));
        // One that isn't in the book has a place all the same, with its name.
        name.map_or(String::new(), |name| {
            let name = self.epub.names.find(&name).unwrap_or(&name);
            format!("{INSIDE}{name}")
        })
    }
}
