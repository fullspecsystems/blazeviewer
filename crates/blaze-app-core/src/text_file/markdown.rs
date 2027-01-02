//! Markdown as somebody reads it: headings, paragraphs, lists, tables and code, one block after the other. A host draws them with its system's own
//! letters. Nothing in a file can do anything by itself: HTML shows as the text it is, no picture is fetched, and a link leads somewhere
//! only when somebody clicks it.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream,
};
use serde::Serialize;

use super::{grammar, paint};

/// A larger file shows its source.
pub const MOST: u64 = 2 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Page {
    pub blocks: Vec<Block>,
}

/// Whether a picture of a page is really in the page's folder, and on the same drive. A link in between, or a drive that's mounted in there, could
/// lead to another computer, and that one would learn that somebody reads this page. Asks the disk, so only on a worker.
pub fn is_inside(folder: &Path, picture: &Path) -> bool {
    let Ok(below) = picture.strip_prefix(folder) else {
        return false;
    };
    let mut at = folder.to_path_buf();
    let Ok(here) = std::fs::metadata(folder) else {
        return false;
    };
    below.components().all(|part| {
        at.push(part);
        let same = |m: std::fs::Metadata| !m.file_type().is_symlink() && on_one_drive(&m, &here);
        matches!(part, Component::Normal(_)) && std::fs::symlink_metadata(&at).is_ok_and(same)
    })
}

#[cfg(unix)]
fn on_one_drive(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev()
}

/// On Windows a drive in a folder is a link there, and that was asked already.
#[cfg(not(unix))]
fn on_one_drive(_: &std::fs::Metadata, _: &std::fs::Metadata) -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Paragraph,
    /// `level` says which.
    Heading,
    /// Every line as it's written.
    Code,
    /// HTML, which shows as what it is.
    Raw,
    Table,
    Rule,
    /// The end of a book's page, with the ways on ([`Ways`]).
    Ways,
}

/// What stands at the end of a book's page: an arrow to each side, the chapter's name, and how far into the book it is. Each host draws it itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Ways {
    /// Empty if the contents have none.
    pub title: String,
    /// From 1 on, and how many there are.
    pub part: usize,
    pub parts: usize,
    pub back: bool,
    pub next: bool,
    /// What each part is called, and nothing for one that the contents leave out. A host that isn't written in Rust asks for the one that it needs.
    #[serde(skip)]
    pub names: std::sync::Arc<Vec<String>>,
}

impl Ways {
    /// What a click on this piece of the line leads to, counted from 0: "5. A Caucus-Race and a Long Tale".
    pub fn says(&self, part: usize) -> String {
        match self.names.get(part).filter(|n| !n.is_empty()) {
            Some(name) => format!("{}. {name}", part + 1),
            None => format!("Part {}", part + 1),
        }
    }

    /// Up to so many parts have a piece of the line each. With more, it's one line with a dot (the owner, 2027-01-01).
    pub const PIECES: usize = 30;

    /// For a host that isn't written in Rust.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Block {
    pub kind: Kind,
    /// Of a heading: 1 to 6.
    pub level: u8,
    /// How many lists it's in.
    pub indent: u8,
    /// How many quotes it's in.
    pub quotes: u8,
    /// What's in front of the first block of a list's item: a dot, its number, or a box.
    pub marker: String,
    pub words: Words,
    /// The cells of a table. The first row is its head.
    pub rows: Vec<Vec<Words>>,
    /// Of each column: -1 left, 0 in the middle, 1 right.
    pub sides: Vec<i8>,
    /// Where a link in the page leads, for a heading.
    pub anchor: String,
    /// In the middle of its column: a book's picture that stands alone, and the words below one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub centered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ways: Option<Ways>,
}

pub type Words = Vec<Run>;

/// Some words that look the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Run {
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub struck: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
    /// It stands for a picture, and that's where it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub picture: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    /// In program code: for a light page and for a dark one, 0xRRGGBBAA.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colours: Option<[u32; 2]>,
}

impl Run {
    fn looks_like(&self, other: &Run) -> bool {
        let of = |r: &Run| (r.bold, r.italic, r.struck, r.code, r.colours);
        let same = of(self) == of(other) && self.link == other.link;
        // Two pictures are two.
        same && self.picture.is_empty() && other.picture.is_empty()
    }
}

/// Where a link leads once somebody clicks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leads {
    /// For the browser or the mail program.
    Out(String),
    /// A heading of this page.
    Here(String),
    /// A block of this page, by its number. Only in a book.
    Block(usize),
    /// A file by its place from this one's folder.
    File(PathBuf),
    Nowhere,
}

/// Only what's known to be harmless leads anywhere. `\\server\share` and `file:` would make Windows sign in to somebody else's computer.
pub fn leads(link: &str) -> Leads {
    if let Some(heading) = link.strip_prefix('#') {
        return Leads::Here(plain(heading).to_lowercase());
    }
    let lower = link.to_ascii_lowercase();
    if ["https://", "http://", "mailto:"]
        .iter()
        .any(|s| lower.starts_with(s))
    {
        return Leads::Out(link.to_string());
    }
    let file = plain(link.split(['#', '?']).next().unwrap_or_default());
    let path = Path::new(&file);
    let step = |c: Component| {
        matches!(
            c,
            Component::Normal(_) | Component::ParentDir | Component::CurDir
        )
    };
    let strange = file.is_empty() || file.contains([':', '\\', '\0']);
    match !strange && path.components().all(step) {
        true => Leads::File(path.to_path_buf()),
        false => Leads::Nowhere,
    }
}

/// Without the `%20` and the like.
pub(crate) fn plain(link: &str) -> String {
    let bytes = link.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        let code = match bytes[at..] {
            [b'%', a, b, ..] => hex(a).zip(hex(b)).map(|(a, b)| (a * 16 + b) as u8),
            _ => None,
        };
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Puts a page together, block by block: from Markdown here, and from a book's HTML in `book/html.rs`.
#[derive(Default)]
pub(crate) struct Maker {
    pub(crate) page: Page,
    /// The block that's being written.
    pub(crate) open: Option<Block>,
    /// The next number of each list around, or none for dots.
    pub(crate) lists: Vec<Option<u64>>,
    pub(crate) quotes: u8,
    pub(crate) marker: String,
    pub(crate) bold: u32,
    pub(crate) italic: u32,
    pub(crate) struck: u32,
    pub(crate) links: Vec<String>,
    picture: Option<(String, String)>,
    /// The language of the code that's being read, and the code.
    code: Option<(String, String)>,
    pub(crate) cell: Option<Words>,
    anchors: HashMap<String, usize>,
    /// How long all links are that the runs have got so far.
    linked: usize,
    pub(crate) counts: Counts,
    /// How long the colours of its code have taken so far.
    colouring: Duration,
}

/// A link's words can be thousands of runs, and each has the whole link. So a small file could fill the memory. Past this, words are only words.
const MOST_LINKED: usize = 8 << 20;
/// More pieces than this, and the whole window would stand still while they're set. Nothing that somebody has written has as many.
const MOST_RUNS: usize = 200_000;

/// What a page may have at most, before only its source is shown. A file of a megabyte can ask for millions of each, and a host lays them out
/// while its window waits. No README comes near any of them (agreed with Armin for all three systems, 2027-01-01).
const MOST_COLUMNS: usize = 100;
const MOST_CELLS: usize = 50_000;
/// A block, a line of code or HTML, a row of a table.
const MOST_PIECES: usize = 50_000;
const MOST_PICTURES: usize = 2_000;
/// In one paragraph or cell.
const MOST_PICTURES_HERE: usize = 100;
/// Bytes of text in one row of a table. A paragraph can be laid out in parts, and a cell can't.
const MOST_IN_A_ROW: usize = 64 << 10;
/// A table is laid out whole.
const MOST_IN_A_TABLE: usize = 256 << 10;
/// Quotes in quotes and lists in lists. Deeper ones look like this one: each takes room from the words, and a host makes a box for each quote.
const DEEPEST: usize = 12;
/// How long a page's code may take to get its colours, all of it together. What's left then has none.
const COLOURS_MAY_TAKE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct Counts {
    columns: usize,
    cells: usize,
    pieces: usize,
    pictures: usize,
    pictures_here: usize,
    in_the_row: usize,
    in_the_table: usize,
    runs: usize,
}

impl Counts {
    fn too_many(&self) -> bool {
        self.runs > MOST_RUNS
            || self.columns > MOST_COLUMNS
            || self.cells > MOST_CELLS
            || self.pieces > MOST_PIECES
            || self.pictures > MOST_PICTURES
            || self.pictures_here > MOST_PICTURES_HERE
            || self.in_the_row > MOST_IN_A_ROW
            || self.in_the_table > MOST_IN_A_TABLE
    }

    /// Time for another page, where there can be several.
    pub(crate) fn half(&self) -> bool {
        self.runs > MOST_RUNS / 2
            || self.cells > MOST_CELLS / 2
            || self.pieces > MOST_PIECES / 2
            || self.pictures > MOST_PICTURES / 2
    }

    /// No room for another picture in this paragraph.
    pub(crate) fn crowded(&self) -> bool {
        self.pictures_here >= MOST_PICTURES_HERE
    }

    pub(crate) fn has_table(&mut self, columns: usize, cells: usize) {
        self.columns = self.columns.max(columns);
        self.cells += cells;
    }

    pub(crate) fn runs(&self) -> usize {
        self.runs
    }

    fn lines(&mut self, text: &str) {
        self.pieces += text.bytes().filter(|b| *b == b'\n').count();
    }
}

impl Page {
    /// For a host that isn't written in Rust.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Whether a link is to a picture as web pages have them. Anything else would be drawn by somebody else's program, such as a `.scad` by OpenSCAD, and
/// nobody has asked for that by looking at a page.
pub fn is_picture(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    [
        "png", "apng", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "ico", "svg", "avif", "heic",
        "heif", "jxl", "tif", "tiff",
    ]
    .iter()
    .any(|e| e.eq_ignore_ascii_case(ending))
}

/// The web addresses in plain words, as GitHub finds them: from `https://` on up to the next space, without what ends the sentence.
pub(crate) fn addresses(text: &str) -> Vec<Range<usize>> {
    let (mut all, mut from) = (Vec::new(), 0);
    while let Some(at) = text[from..].find("http").map(|i| from + i) {
        from = at + 4;
        let rest = &text[at..];
        let scheme = ["https://", "http://"]
            .iter()
            .find(|s| rest.starts_with(**s));
        let before = text[..at].chars().next_back();
        let begins = before.is_none_or(|c| c.is_whitespace() || "*_~(\"'".contains(c));
        let Some(scheme) = scheme.filter(|_| begins) else {
            continue;
        };
        let end = rest.find(|c: char| c.is_whitespace() || c == '<' || c.is_control());
        let end = end.unwrap_or(rest.len());
        // What comes after it has nothing to do with this one, whether it's an address or not.
        from = at + end.max(4);
        let mut link = &rest[..end];
        // How many more brackets close than open. Counted once: a file can have a million of them.
        let count = |sign: char| link.matches(sign).count();
        let mut closing = count(')').saturating_sub(count('('));
        loop {
            link = link.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '\'', '"']);
            match link.strip_suffix(')').filter(|_| closing > 0) {
                Some(shorter) => (link, closing) = (shorter, closing - 1),
                None => break,
            }
        }
        if link.len() > scheme.len() && link[scheme.len()..].starts_with(char::is_alphanumeric) {
            all.push(at..at + link.len());
        }
    }
    all
}

/// How many cells the tables have, by the look of their lines. The parser makes them all before it says a word, and fills each short row up to the
/// header's width: a small file could ask for gigabytes. This never counts fewer than there are, and hardly ever more.
fn cells_to_come(text: &str) -> usize {
    let (mut cells, mut columns) = (0usize, 0usize);
    for line in text.lines() {
        // A table can be in a quote or a list.
        let line = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
        let line = line.trim_end();
        if line.is_empty() {
            columns = 0;
            continue;
        }
        let rule = line.contains('-')
            && line
                .bytes()
                .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'));
        if rule && line.contains('|') {
            let inside = line.strip_prefix('|').unwrap_or(line);
            let inside = inside.strip_suffix('|').unwrap_or(inside);
            columns = columns.max(1 + inside.bytes().filter(|b| *b == b'|').count());
        }
        cells += columns;
    }
    cells
}

/// `None`: it has more pieces than anybody could look at, and only its source is shown.
pub fn page(text: &str) -> Option<Page> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    if cells_to_come(text) > MOST_CELLS {
        return None;
    }
    let mut maker = Maker::default();
    for event in TextMergeStream::new(Parser::new_ext(text, options)) {
        maker.take(event);
        if maker.counts.too_many() {
            return None;
        }
    }
    maker.close();
    Some(maker.page)
}

impl Maker {
    pub(crate) fn block(&mut self, kind: Kind) -> &mut Block {
        self.close();
        self.counts.pieces += 1;
        self.counts.pictures_here = 0;
        let marker = std::mem::take(&mut self.marker);
        self.open.insert(Block {
            kind,
            indent: self.lists.len().min(DEEPEST) as u8,
            quotes: self.quotes.min(DEEPEST as u8),
            marker,
            ..Block::default()
        })
    }

    pub(crate) fn close(&mut self) {
        let Some(mut block) = self.open.take() else {
            return;
        };
        if let (Kind::Raw, Some(last)) = (block.kind, block.words.last_mut()) {
            last.text.truncate(last.text.trim_end_matches('\n').len());
        }
        if block.kind == Kind::Heading {
            block.anchor = self.anchor(&block.words);
        }
        self.page.blocks.push(block);
    }

    /// As GitHub names them.
    fn anchor(&mut self, words: &Words) -> String {
        let all: String = words.iter().map(|r| r.text.as_str()).collect();
        let keep = |c: &char| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ');
        let name: String = all.trim().to_lowercase().chars().filter(keep).collect();
        let name = name.replace(' ', "-");
        let seen = self.anchors.entry(name.clone()).or_default();
        *seen += 1;
        match *seen {
            1 => name,
            n => format!("{name}-{}", n - 1),
        }
    }

    pub(crate) fn say(&mut self, text: &str, code: bool) {
        if let Some((_, alt)) = &mut self.picture {
            alt.push_str(text);
            return;
        }
        let found = match code || !self.links.is_empty() {
            true => Vec::new(),
            false => addresses(text),
        };
        let mut from = 0;
        for at in found {
            self.say_all(&text[from..at.start], code);
            self.links.push(text[at.clone()].to_string());
            self.say_all(&text[at.clone()], code);
            self.links.pop();
            from = at.end;
        }
        self.say_all(&text[from..], code);
    }

    pub(crate) fn say_all(&mut self, text: &str, code: bool) {
        if text.is_empty() {
            return;
        }
        let run = Run {
            text: text.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            struck: self.struck > 0,
            code,
            link: self.link().unwrap_or_default(),
            ..Run::default()
        };
        self.add(run);
    }

    /// Where the words lead that come now.
    fn link(&mut self) -> Option<String> {
        let link = self.links.last()?;
        self.linked += link.len();
        (self.linked <= MOST_LINKED).then(|| link.clone())
    }

    pub(crate) fn add(&mut self, run: Run) {
        if self.cell.is_some() {
            self.counts.in_the_row += run.text.len();
            self.counts.in_the_table += run.text.len();
        }
        let words = match &mut self.cell {
            Some(words) => words,
            None => {
                if self.open.is_none() {
                    // An item of a list without space between its lines has no paragraphs.
                    self.block(Kind::Paragraph);
                }
                &mut self.open.get_or_insert_default().words
            }
        };
        match words.last_mut().filter(|last| last.looks_like(&run)) {
            Some(last) => last.text.push_str(&run.text),
            None => {
                self.counts.runs += 1;
                words.push(run);
            }
        }
    }

    /// The next block is an item of the list around it.
    pub(crate) fn marks_item(&mut self) {
        self.close();
        self.marker = match self.lists.last_mut() {
            Some(Some(n)) => {
                *n = n.saturating_add(1);
                format!("{}.", *n - 1)
            }
            _ => "•".into(),
        };
    }

    /// A picture, and the words that stand for it.
    pub(crate) fn shows(&mut self, link: String, alt: String) {
        self.counts.pictures += 1;
        self.counts.pictures_here += 1;
        self.picture = Some((link, alt));
        self.end(TagEnd::Image);
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => {
                    self.counts.lines(&text);
                    code.push_str(&text);
                }
                None => self.say(&text, false),
            },
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.say(&text, true);
            }
            Event::Html(text) => {
                if self.open.as_ref().is_none_or(|b| b.kind != Kind::Raw) {
                    self.block(Kind::Raw);
                }
                self.counts.lines(&text);
                self.say(&text, false);
            }
            Event::InlineHtml(text) => self.say(&text, true),
            Event::SoftBreak => self.say(" ", false),
            Event::HardBreak => self.say("\n", false),
            Event::Rule => {
                self.block(Kind::Rule);
                self.close();
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "☑" } else { "☐" };
                match &mut self.open {
                    Some(block) if block.words.is_empty() => block.marker = mark.into(),
                    _ => self.marker = mark.into(),
                }
            }
            Event::FootnoteReference(name) => self.say(&format!("[{name}]"), false),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => _ = self.block(Kind::Paragraph),
            Tag::Heading { level, .. } => self.block(Kind::Heading).level = level as u8,
            Tag::BlockQuote(_) => {
                self.close();
                self.quotes = self.quotes.saturating_add(1);
            }
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(name) => name
                        .split([' ', ',', '{'])
                        .next()
                        .unwrap_or_default()
                        .to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::MetadataBlock(_) => self.code = Some(("yaml".into(), String::new())),
            Tag::HtmlBlock => _ = self.block(Kind::Raw),
            Tag::List(first) => {
                self.close();
                self.lists.push(first);
            }
            Tag::Item => self.marks_item(),
            Tag::FootnoteDefinition(name) => {
                self.close();
                self.marker = format!("[{name}]");
            }
            Tag::Table(sides) => {
                let side = |a: &Alignment| match a {
                    Alignment::Center => 0,
                    Alignment::Right => 1,
                    Alignment::None | Alignment::Left => -1,
                };
                self.counts.columns = self.counts.columns.max(sides.len());
                self.counts.in_the_table = 0;
                self.block(Kind::Table).sides = sides.iter().map(side).collect();
            }
            Tag::TableHead | Tag::TableRow => {
                self.counts.pieces += 1;
                self.counts.in_the_row = 0;
                if let Some(block) = &mut self.open {
                    block.rows.push(Vec::new());
                }
            }
            Tag::TableCell => {
                self.counts.cells += 1;
                self.counts.pictures_here = 0;
                self.cell = Some(Vec::new());
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.struck += 1,
            // One that leads nowhere is only words.
            Tag::Link { dest_url, .. } => self.links.push(match leads(&dest_url) {
                Leads::Nowhere => String::new(),
                _ => dest_url.to_string(),
            }),
            Tag::Image { dest_url, .. } => {
                self.counts.pictures += 1;
                self.counts.pictures_here += 1;
                self.picture = Some((dest_url.to_string(), String::new()))
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Table | TagEnd::HtmlBlock => {
                self.close()
            }
            TagEnd::BlockQuote(_) => {
                self.close();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                let Some((language, code)) = self.code.take() else {
                    return;
                };
                let language = match self.colouring < COLOURS_MAY_TAKE {
                    true => &language[..],
                    false => "",
                };
                let begun = Instant::now();
                let words = colourful(language, code.trim_end_matches('\n'));
                self.colouring += begun.elapsed();
                self.counts.runs += words.len();
                self.block(Kind::Code).words = words;
                self.close();
            }
            TagEnd::List(_) => {
                self.close();
                self.lists.pop();
                self.marker.clear();
            }
            TagEnd::Item | TagEnd::FootnoteDefinition => {
                // One with nothing in it has its dot all the same.
                if !self.marker.is_empty() {
                    self.block(Kind::Paragraph);
                }
                self.close();
            }
            TagEnd::TableCell => {
                let cell = self.cell.take().unwrap_or_default();
                if let Some(row) = self.open.as_mut().and_then(|b| b.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.struck = self.struck.saturating_sub(1),
            TagEnd::Link => _ = self.links.pop(),
            TagEnd::Image => {
                let Some((link, alt)) = self.picture.take() else {
                    return;
                };
                let name = || link.rsplit('/').next().unwrap_or_default().to_string();
                let text = if alt.trim().is_empty() { name() } else { alt };
                // A badge is a picture in a link, and that's where a click leads.
                let own = match leads(&link) {
                    Leads::Out(link) => link,
                    _ => String::new(),
                };
                let to = match self.links.is_empty() {
                    true => own,
                    // Never the picture itself instead: that could be on another server.
                    false => self.link().unwrap_or_default(),
                };
                self.add(Run {
                    text,
                    picture: link,
                    link: to,
                    ..Run::default()
                });
            }
            _ => {}
        }
    }
}

fn colourful(language: &str, code: &str) -> Words {
    let plain = |text: &str| Run {
        text: text.to_string(),
        ..Run::default()
    };
    let grammar = grammar::all()
        .find_syntax_by_token(language)
        .filter(|_| !language.is_empty());
    let painted = grammar.and_then(|g| paint::snippet(g, code));
    let Some(painted) = painted else {
        return vec![plain(code)];
    };
    let mut words: Words = Vec::new();
    for (text, colours, bold, italic) in painted {
        let run = Run {
            colours: Some(colours),
            bold,
            italic,
            ..plain(text)
        };
        match words.last_mut().filter(|last| last.looks_like(&run)) {
            Some(last) => last.text.push_str(text),
            None => words.push(run),
        }
    }
    words
}

#[cfg(test)]
#[path = "markdown_tests.rs"]
mod tests;
