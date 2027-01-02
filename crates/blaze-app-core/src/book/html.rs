//! A chapter of a book, from HTML to the blocks of a page (`text_file/markdown.rs`), which every host can draw already. There's no web engine and no tree: the tags come
//! one after the other, and a list with a limit knows which ones are open. Nothing in a chapter is run, and nothing is fetched.

use std::collections::HashMap;

use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};

use super::style::Styles;
use super::{MOST_IN_A_NAME, MOST_IN_A_PART};
use crate::text_file::markdown::{Block, Kind, Maker, Page, Run, Words};

/// Open elements. Deeper ones count as their parent.
const DEEPEST: usize = 256;
/// A paragraph that's longer goes on in another one.
const LONGEST: usize = 64 << 10;
/// A page gets no longer than this, in bytes of text and in blocks. The chapter goes on in another one.
const PAGE: usize = 512 << 10;
const BLOCKS: usize = 10_000;
/// A table with more than that is only its words, a line for each row.
const COLUMNS: usize = 64;
const CELLS: usize = 20_000;
const TABLE: usize = 200 << 10;
/// Cells once every row is as wide as the widest, as Markdown has it.
const FILLED: usize = 50_000;
/// What a whole chapter may have: blocks and cells, pieces of text with a look of their own, and names. A file of some kilobytes can ask for millions.
const MOST_PIECES: usize = 250_000;
const MOST_RUNS: usize = 600_000;
const MOST_NAMES: usize = 200_000;
/// Tags that have no words in them are neither pieces nor runs. A long chapter has some thousands.
const MOST_TAGS: usize = 1_500_000;

/// Where something is in a chapter: in which of its pages, and in which block of that.
pub type Place = (usize, usize);

/// A chapter, in one page or several.
#[derive(Debug, Default)]
pub struct Chapter {
    pub pages: Vec<Page>,
    /// Where its names are that a link can lead to.
    pub places: HashMap<String, Place>,
    /// It goes on, and Blaze shows only as much as this.
    pub more: bool,
}

/// What a book says about a link or a picture in this chapter: the word for it that Blaze uses in a page, or nothing if it leads nowhere.
pub trait Links {
    fn link(&self, to: &str) -> String;
    fn picture(&self, from: &str) -> String;
}

/// What an element did when it began, to be taken back when it ends.
#[derive(Clone, Copy, Debug, Default)]
struct Does {
    bold: bool,
    italic: bool,
    struck: bool,
    code: bool,
    hidden: bool,
    link: bool,
    quote: bool,
    raised: bool,
    lowered: bool,
    /// The words below a picture.
    caption: bool,
    /// Said at its end, such as the second quotation mark.
    after: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    /// It stands by itself.
    Block,
    Heading(u8),
    List,
    Item,
    Pre,
    Table,
    Row,
    Cell,
    /// A part of a line.
    Words,
}

struct Open {
    name: Vec<u8>,
    what: What,
    does: Does,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<Words>>,
    cells: usize,
    /// Cells in the row that has the most.
    widest: usize,
    bytes: usize,
    /// It has become too large, and each row is a paragraph now.
    plain: bool,
    /// The row that's open has had something.
    row: bool,
}

struct Reader<'a, L> {
    maker: Maker,
    links: &'a L,
    styles: Styles,
    /// XHTML: an element that ends itself is over, whatever its name is.
    strict: bool,
    open: Vec<Open>,
    /// How many of them go beyond the limit.
    deeper: usize,
    hidden: u32,
    code: u32,
    /// The words of a `<style>`, and of what's shown as it's written.
    style: Option<String>,
    pre: Option<String>,
    script: bool,
    /// Raised and lowered text: x² and H₂O.
    raised: u32,
    lowered: u32,
    captions: u32,
    tables: Vec<Table>,
    chapter: Chapter,
    /// Names that belong to the next block.
    names: Vec<String>,
    /// Nothing has been said yet in this block or cell, so a space in front of it isn't one.
    fresh: bool,
    space: bool,
    /// Bytes in the block that's open, and in this page.
    said: usize,
    paged: usize,
    /// Blocks and cells of the whole chapter, and runs on the pages that are done.
    pieces: usize,
    runs: usize,
    /// Where elements with a name are among the open ones, and those that aren't only words. Looking through all of them for each tag takes long.
    places: HashMap<Vec<u8>, Vec<usize>>,
    solid: Vec<usize>,
}

/// `strict`: it's XHTML.
pub fn chapter(html: &str, strict: bool, styles: Styles, links: &impl Links) -> Chapter {
    let mut reader = Reader {
        maker: Maker::default(),
        links,
        styles,
        strict,
        open: Vec::new(),
        deeper: 0,
        hidden: 0,
        code: 0,
        style: None,
        pre: None,
        script: false,
        raised: 0,
        lowered: 0,
        captions: 0,
        tables: Vec::new(),
        chapter: Chapter::default(),
        names: Vec::new(),
        fresh: true,
        space: false,
        said: 0,
        paged: 0,
        pieces: 0,
        runs: 0,
        places: HashMap::new(),
        solid: Vec::new(),
    };
    let all = without_doctype(html);
    let html = &all[..all.floor_char_boundary(MOST_IN_A_PART.min(all.len()))];
    reader.chapter.more = html.len() < all.len();
    let mut emitter = DefaultEmitter::default();
    // `<title/>` and `<script/>` end themselves in a book. By HTML's rules they'd swallow the page.
    emitter.naively_switch_states(false);
    let mut tokens = 0;
    for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
        match token {
            Token::StartTag(tag) => reader.starts(&tag),
            Token::EndTag(tag) => reader.ends(local(&tag.name)),
            Token::String(text) => reader.hears(&String::from_utf8_lossy(&text)),
            _ => {}
        }
        tokens += 1;
        if tokens > MOST_TAGS
            || reader.pieces > MOST_PIECES
            || reader.runs + reader.maker.counts.runs() > MOST_RUNS
        {
            reader.chapter.more = true;
            break;
        }
    }
    while !reader.open.is_empty() {
        reader.pop();
    }
    reader.ends_page();
    let Chapter {
        pages,
        mut places,
        more,
    } = reader.chapter;
    // A name with nothing after it, at the end of a page or of the chapter, leads to the last words before it.
    places.retain(|_, (page, block)| {
        *page = (*page).min(pages.len().saturating_sub(1));
        let blocks = pages.get(*page).map_or(0, |p| p.blocks.len());
        *block = (*block).min(blocks.saturating_sub(1));
        blocks > 0
    });
    Chapter {
        pages,
        places,
        more,
    }
}

/// A DOCTYPE can have a whole list of entities in it. None of them is ever filled in, and the list isn't part of the text.
fn without_doctype(html: &str) -> &str {
    let head = &html[..html.floor_char_boundary(html.len().min(64 << 10))];
    let Some(at) = head.to_ascii_lowercase().find("<!doctype") else {
        return html;
    };
    let rest = &html[at..];
    let end = rest.find('>').unwrap_or(rest.len());
    match rest.find('[').filter(|open| *open < end) {
        None => html,
        Some(_) => {
            let end = rest.find("]>").map(|n| n + 2);
            let end = end.or_else(|| rest.to_ascii_lowercase().find("<html"));
            &rest[end.unwrap_or(rest.len())..]
        }
    }
}

/// The words of a cell, and the room after them.
fn between(mut words: Words) -> Words {
    words.push(Run {
        text: "   ".into(),
        ..Run::default()
    });
    words
}

/// `svg:image` is an `image`.
fn local(name: &[u8]) -> &[u8] {
    name.rsplit(|b| *b == b':').next().unwrap_or(name)
}

fn attribute(tag: &StartTag<()>, name: &str) -> Option<String> {
    let value = tag.attributes.get(name.as_bytes())?;
    Some(String::from_utf8_lossy(value).into_owned())
}

/// A picture that stands alone is in the middle of its column, whatever the book's style sheet says (the owner, 2027-01-02). In a list it stays beside its dot, and in a line
/// with words it stays in the line.
fn is_only_pictures(block: &Block) -> bool {
    let blank = |r: &Run| r.picture.is_empty() && r.text.trim().is_empty();
    let here = || block.words.iter().filter(|r| !blank(r));
    let plain = block.marker.is_empty() && block.indent == 0 && block.rows.is_empty();
    plain && here().next().is_some() && here().all(|r| !r.picture.is_empty())
}

/// Raised or lowered numbers have signs of their own. Words don't, and stay as they are.
fn small(words: &str, signs: &str) -> Option<String> {
    const PLAIN: &str = "0123456789+-=()n";
    let sign = |c: char| {
        let c = if matches!(c, '−' | '–') { '-' } else { c };
        signs.chars().nth(PLAIN.chars().position(|p| p == c)?)
    };
    (words.len() < 64).then(|| words.chars().map(sign).collect())?
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

impl<L: Links> Reader<'_, L> {
    fn starts(&mut self, tag: &StartTag<()>) {
        let name = local(&tag.name);
        if self.script || self.style.is_some() {
            return;
        }
        let ended = tag.self_closing && self.strict;
        match name {
            b"script" => return self.script = !ended,
            b"style" => return self.style = (!ended).then(String::new),
            b"body" => {
                // The head is over, whether or not it says so.
                while !self.open.is_empty() {
                    self.pop();
                }
            }
            _ => {}
        }
        let classes = attribute(tag, "class").unwrap_or_default();
        let own = attribute(tag, "style").unwrap_or_default();
        let looks = self
            .styles
            .of(&String::from_utf8_lossy(name), &classes, &own);
        let gone = matches!(name, b"head" | b"template" | b"title" | b"rp" | b"metadata")
            || tag.attributes.contains_key("hidden".as_bytes());
        let mut does = Does {
            bold: looks.bold,
            italic: looks.italic,
            struck: looks.struck,
            code: looks.code,
            hidden: looks.hidden || gone,
            raised: looks.raised,
            lowered: looks.lowered,
            ..Does::default()
        };
        let empty = matches!(
            name,
            b"br"
                | b"hr"
                | b"img"
                | b"image"
                | b"col"
                | b"wbr"
                | b"input"
                | b"meta"
                | b"link"
                | b"param"
                | b"source"
                | b"track"
                | b"area"
                | b"base"
                | b"embed"
                | b"pagebreak"
        );
        let what = match name {
            b"p" | b"div" | b"section" | b"article" | b"aside" | b"header" | b"footer"
            | b"main" | b"figure" | b"figcaption" | b"address" | b"center" | b"body" | b"html"
            | b"dl" | b"dt" | b"dd" | b"form" | b"fieldset" | b"details" | b"summary" | b"nav"
            | b"hgroup" | b"caption" | b"legend" | b"option" | b"blockquote" | b"iframe"
            | b"audio" | b"video" => What::Block,
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => What::Heading(name[1] - b'0'),
            b"ul" | b"ol" | b"menu" | b"dir" => What::List,
            b"li" => What::Item,
            b"pre" | b"listing" | b"xmp" => What::Pre,
            b"table" => What::Table,
            b"tr" => What::Row,
            b"td" | b"th" => What::Cell,
            _ => What::Words,
        };
        if !empty {
            self.closes_for(name, what);
        }
        let shown = self.hidden == 0 && !does.hidden;
        if shown {
            if what != What::Words {
                self.breaks();
            }
            for name in ["id", "name"] {
                if let Some(id) = attribute(tag, name).filter(|id| !id.is_empty()) {
                    self.is_here(id);
                }
            }
            match name {
                b"br" => self.line(),
                b"hr" => {
                    self.breaks();
                    self.begins(Kind::Rule);
                    self.breaks();
                }
                b"img" | b"image" => self.picture(tag),
                b"b" | b"strong" => does.bold = true,
                b"i" | b"em" | b"cite" | b"dfn" | b"var" => does.italic = true,
                b"s" | b"strike" | b"del" => does.struck = true,
                b"code" | b"kbd" | b"samp" | b"tt" => does.code = true,
                b"sup" => does.raised = true,
                b"sub" => does.lowered = true,
                b"figcaption" => does.caption = true,
                b"q" => {
                    self.hears("“");
                    does.after = "”";
                }
                // How a word is read stands in brackets after it.
                b"rt" => {
                    self.hears("(");
                    does.after = ")";
                }
                b"a" => {
                    // The number of a note, whether or not the book says what that looks like.
                    let is = |name: &str, what: &str| {
                        let says = attribute(tag, name).unwrap_or_default();
                        says.split_whitespace().any(|w| w == what)
                    };
                    does.raised |= is("epub:type", "noteref") || is("role", "doc-noteref");
                    if let Some(to) = attribute(tag, "href") {
                        self.maker.links.push(self.links.link(to.trim()));
                        does.link = true;
                    }
                }
                b"blockquote" => {
                    self.maker.quotes = self.maker.quotes.saturating_add(1);
                    does.quote = true;
                }
                b"math" => {
                    if let Some(text) = attribute(tag, "alttext").filter(|t| !t.trim().is_empty()) {
                        self.hears(&text);
                        does.hidden = true;
                    }
                }
                _ => {}
            }
            match what {
                What::List => {
                    let first = attribute(tag, "start").and_then(|n| n.trim().parse().ok());
                    let counts = name == b"ol";
                    self.maker.lists.push(counts.then(|| first.unwrap_or(1)));
                }
                What::Item => self.maker.marks_item(),
                What::Pre => self.pre = Some(String::new()),
                What::Table => self.tables.push(Table::default()),
                What::Row => self.row(),
                What::Cell => self.cell(),
                _ => {}
            }
        }
        if empty {
            return;
        }
        if self.open.len() >= DEEPEST {
            // It's as good as over: only its words count.
            self.deeper += usize::from(!ended);
            self.undo(what, does, shown);
            return;
        }
        self.maker.bold += u32::from(does.bold);
        self.maker.italic += u32::from(does.italic);
        self.maker.struck += u32::from(does.struck);
        self.code += u32::from(does.code);
        self.hidden += u32::from(does.hidden);
        self.raised += u32::from(does.raised);
        self.lowered += u32::from(does.lowered);
        self.captions += u32::from(does.caption);
        let (at, what) = (self.open.len(), if shown { what } else { What::Words });
        self.places.entry(name.to_vec()).or_default().push(at);
        if what != What::Words {
            self.solid.push(at);
        }
        self.open.push(Open {
            name: name.to_vec(),
            what,
            does,
        });
        if ended {
            self.pop();
        }
    }

    /// Takes back what an element has begun that isn't on the list of open ones.
    fn undo(&mut self, what: What, does: Does, shown: bool) {
        if !shown {
            return;
        }
        if does.link {
            self.maker.links.pop();
        }
        if does.quote {
            self.maker.quotes = self.maker.quotes.saturating_sub(1);
        }
        match what {
            What::List => _ = self.maker.lists.pop(),
            What::Pre => self.pre = None,
            What::Table => _ = self.tables.pop(),
            _ => {}
        }
    }

    /// HTML leaves many ends out: a paragraph ends where the next one begins, and a row with the next row.
    fn closes_for(&mut self, name: &[u8], what: What) {
        let (ends, stops): (&[&[u8]], &[&[u8]]) = match name {
            b"li" => (&[b"li"], &[b"ul", b"ol", b"menu", b"dir"]),
            b"dt" | b"dd" => (&[b"dt", b"dd"], &[b"dl"]),
            b"tr" => (&[b"tr"], &[b"table"]),
            b"td" | b"th" => (&[b"td", b"th"], &[b"tr", b"table"]),
            b"option" => (&[b"option"], &[b"select"]),
            b"rt" | b"rp" => (&[b"rt", b"rp"], &[b"ruby"]),
            _ if what != What::Words => (&[b"p"], &[b"td", b"th", b"li", b"blockquote", b"table"]),
            _ => return,
        };
        let last = |names: &[&[u8]]| names.iter().filter_map(|name| self.last(name)).max();
        let stop = last(stops);
        if let Some(n) = last(ends).filter(|n| stop.is_none_or(|stop| *n > stop)) {
            while self.open.len() > n {
                self.pop();
            }
        }
    }

    /// Where the last open element with this name is.
    fn last(&self, name: &[u8]) -> Option<usize> {
        self.places.get(name)?.last().copied()
    }

    fn ends(&mut self, name: &[u8]) {
        if self.script {
            return self.script = name != b"script";
        }
        if let Some(css) = self.style.take_if(|_| name == b"style") {
            return self.styles.read(&css);
        }
        if self.style.is_some() {
            return;
        }
        // One that was never open is no end. `</p>` and `</br>` by themselves happen.
        let Some(n) = self.last(name) else {
            self.deeper = self.deeper.saturating_sub(1);
            return;
        };
        if self.deeper > 0 {
            self.deeper -= 1;
            return;
        }
        // The end of a word's look doesn't end the paragraph that it's in.
        let has_blocks = self.solid.last().is_some_and(|solid| *solid > n);
        if self.open[n].what == What::Words && has_blocks {
            return;
        }
        while self.open.len() > n {
            self.pop();
        }
    }

    fn pop(&mut self) {
        let Some(Open { what, does, name }) = self.open.pop() else {
            return;
        };
        if let Some(places) = self.places.get_mut(&name) {
            places.pop();
            if places.is_empty() {
                self.places.remove(&name);
            }
        }
        if what != What::Words {
            self.solid.pop();
        }
        if !does.after.is_empty() && self.hidden == 0 {
            self.hears(does.after);
        }
        if what != What::Words && what != What::Pre {
            self.breaks();
        }
        self.maker.bold -= u32::from(does.bold);
        self.maker.italic -= u32::from(does.italic);
        self.maker.struck -= u32::from(does.struck);
        self.code -= u32::from(does.code);
        self.hidden -= u32::from(does.hidden);
        self.raised -= u32::from(does.raised);
        self.lowered -= u32::from(does.lowered);
        self.captions -= u32::from(does.caption);
        if does.link {
            self.maker.links.pop();
        }
        if does.quote {
            self.maker.quotes = self.maker.quotes.saturating_sub(1);
        }
        match what {
            What::List => {
                self.maker.lists.pop();
                self.maker.marker.clear();
            }
            What::Item => {
                // One with nothing in it has its dot all the same.
                if !self.maker.marker.is_empty() {
                    self.begins(Kind::Paragraph);
                    self.breaks();
                }
            }
            What::Pre => self.as_written(),
            What::Cell => self.cell_ends(),
            What::Row => self.row_ends(),
            What::Table => self.table_ends(),
            _ => {}
        }
    }

    /// A link can lead here.
    fn is_here(&mut self, name: String) {
        let names = self.names.len() + self.chapter.places.len();
        if name.len() > MOST_IN_A_NAME || names >= MOST_NAMES {
            return;
        }
        if self.maker.open.is_some() {
            let here = (self.chapter.pages.len(), self.maker.page.blocks.len());
            self.chapter.places.entry(name).or_insert(here);
        } else {
            self.names.push(name);
        }
    }

    fn begins(&mut self, kind: Kind) {
        self.breaks();
        let full = self.maker.page.blocks.len() >= BLOCKS || self.maker.counts.half();
        if self.paged > PAGE || full {
            // The names that wait belong to what begins now, on the next page.
            let names = std::mem::take(&mut self.names);
            self.ends_page();
            self.names = names;
        }
        self.maker.block(kind);
        if let Some(block) = self.maker.open.as_mut().filter(|_| self.captions > 0) {
            block.centered = true;
        }
        self.pieces += 1;
        let here = (self.chapter.pages.len(), self.maker.page.blocks.len());
        for name in std::mem::take(&mut self.names) {
            self.chapter.places.entry(name).or_insert(here);
        }
        (self.fresh, self.space, self.said) = (true, false, 0);
    }

    /// The paragraph ends here, if there is one.
    fn breaks(&mut self) {
        if let Some(words) = &mut self.maker.cell {
            // In a cell it's a new line.
            if !self.fresh && !words.is_empty() {
                words.push(Run {
                    text: "\n".into(),
                    ..Run::default()
                });
            }
            (self.fresh, self.space) = (true, false);
            return;
        }
        if let Some(block) = &mut self.maker.open {
            // A line break right before the end is none.
            while let Some(last) = block.words.last_mut().filter(|r| r.picture.is_empty()) {
                let long = last.text.trim_end_matches(['\n', ' ']).len();
                last.text.truncate(long);
                if long > 0 {
                    break;
                }
                block.words.pop();
            }
        }
        self.maker.close();
        (self.fresh, self.space, self.said) = (true, false, 0);
    }

    fn ends_page(&mut self) {
        self.breaks();
        let mut page = std::mem::take(&mut self.maker.page);
        for block in &mut page.blocks {
            block.centered |= is_only_pictures(block);
        }
        if !self.names.is_empty() {
            // Names after the last words.
            let last = page.blocks.len().saturating_sub(1);
            let here = match page.blocks.is_empty() {
                true => (self.chapter.pages.len().saturating_sub(1), 0),
                false => (self.chapter.pages.len(), last),
            };
            for name in std::mem::take(&mut self.names) {
                self.chapter.places.entry(name).or_insert(here);
            }
        }
        self.runs += self.maker.counts.runs();
        self.maker.counts = Default::default();
        self.paged = 0;
        if !page.blocks.is_empty() {
            self.chapter.pages.push(page);
        }
    }

    fn hears(&mut self, text: &str) {
        if self.script {
            return;
        }
        if let Some(css) = &mut self.style {
            if css.len() < super::style::MOST {
                css.push_str(text);
            }
            return;
        }
        if self.hidden > 0 {
            return;
        }
        if let Some(pre) = &mut self.pre {
            pre.push_str(text);
            return;
        }
        // Between the rows and cells of a table there's only space that somebody has typed for themselves.
        let in_row = self.tables.last().is_some_and(|t| t.row) && self.maker.cell.is_none();
        if in_row && text.chars().all(is_space) {
            return;
        }
        let mut rest = text;
        while !rest.is_empty() {
            let words = rest.trim_start_matches(is_space);
            self.space |= words.len() < rest.len();
            let end = words.find(is_space).unwrap_or(words.len());
            if end == 0 {
                break;
            }
            // As many words as have one plain space between them.
            let mut end = end;
            while words[end..].starts_with(' ') && end < LONGEST / 2 {
                let next = &words[end + 1..];
                let long = next.find(is_space).unwrap_or(next.len());
                if long == 0 {
                    break;
                }
                end += 1 + long;
            }
            let mut now = &words[..end];
            rest = &words[end..];
            // Without any space for this long, it's cut anywhere.
            while !now.is_empty() {
                let cut = now.floor_char_boundary(LONGEST / 2).max(1).min(now.len());
                let cut = if cut == 0 { now.len() } else { cut };
                self.says(&now[..cut]);
                now = &now[cut..];
            }
        }
    }

    fn says(&mut self, words: &str) {
        if self.maker.cell.is_none() {
            if self.maker.open.is_none() {
                let level = self.open.iter().rev().find_map(|o| match o.what {
                    What::Heading(n) => Some(n),
                    _ => None,
                });
                match level {
                    Some(level) => {
                        self.begins(Kind::Heading);
                        if let Some(block) = &mut self.maker.open {
                            block.level = level;
                        }
                    }
                    None => self.begins(Kind::Paragraph),
                }
            } else if self.said + words.len() > LONGEST {
                self.begins(Kind::Paragraph);
            }
        }
        let small = match (self.raised > 0, self.lowered > 0) {
            (true, _) => small(words, "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿ"),
            (_, true) => small(words, "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₙ"),
            _ => None,
        };
        let words = small.as_deref().unwrap_or(words);
        let code = self.code > 0;
        if self.space && !self.fresh {
            self.puts_space();
        }
        self.maker.say(words, code);
        (self.fresh, self.space) = (false, false);
        self.said += words.len() + 1;
        self.paged += words.len() + 1;
    }

    /// The space between two words belongs to neither: a link isn't underlined before it begins.
    fn puts_space(&mut self) {
        let open = self.maker.open.as_mut().map(|b| &mut b.words);
        let words = self.maker.cell.as_mut().or(open);
        let last = words.and_then(|w| w.last_mut());
        match last.filter(|r| r.link.is_empty() && r.picture.is_empty() && !r.code && !r.struck) {
            Some(last) => last.text.push(' '),
            None => self.maker.add(Run {
                text: " ".into(),
                ..Run::default()
            }),
        }
    }

    fn line(&mut self) {
        if let Some(pre) = &mut self.pre {
            pre.push('\n');
        } else if !self.fresh {
            self.maker.say_all("\n", false);
            // What follows begins the line, so the space in front of it is none.
            (self.fresh, self.space) = (true, false);
        }
    }

    fn picture(&mut self, tag: &StartTag<()>) {
        let from = ["src", "href", "xlink:href"].iter();
        let from = from
            .filter_map(|a| attribute(tag, a))
            .next()
            .unwrap_or_default();
        let picture = self.links.picture(from.trim());
        let alt = attribute(tag, "alt").unwrap_or_default();
        let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
        if picture.is_empty() {
            return match alt.is_empty() {
                true => {}
                false => self.hears(&alt),
            };
        }
        let crowded = self.maker.counts.crowded();
        if self.maker.cell.is_none() && (self.maker.open.is_none() || crowded) {
            self.begins(Kind::Paragraph);
        }
        if self.space && !self.fresh {
            self.puts_space();
        }
        self.maker.shows(picture, alt);
        (self.fresh, self.space) = (false, false);
    }

    fn as_written(&mut self) {
        let Some(text) = self.pre.take() else {
            return;
        };
        let text = text.strip_prefix('\n').unwrap_or(&text).trim_end();
        let mut rest = text;
        while !rest.is_empty() {
            // A long one goes on in another block, at the end of a line if it has any.
            let most = rest.floor_char_boundary(LONGEST.min(rest.len()));
            let cut = match most < rest.len() {
                true => rest[..most].rfind('\n').map_or(most, |n| n + 1),
                false => most,
            };
            self.begins(Kind::Code);
            let run = Run {
                text: rest[..cut].trim_end_matches('\n').to_string(),
                ..Run::default()
            };
            self.paged += cut;
            if let Some(block) = &mut self.maker.open {
                block.words.push(run);
            }
            rest = &rest[cut..];
        }
        self.breaks();
    }

    // A table. Its cells are kept until it ends, as only then is it known how wide it is.

    fn row(&mut self) {
        if self.tables.len() == 1 {
            self.breaks();
            self.tables[0].row = true;
            self.tables[0].rows.push(Vec::new());
        }
    }

    fn cell(&mut self) {
        match self.tables.len() {
            1 => {
                if !self.tables[0].row {
                    self.row();
                }
                self.maker.cell = Some(Vec::new());
                (self.fresh, self.space) = (true, false);
            }
            // A table in a table is its words.
            0 => {}
            _ => self.space = true,
        }
    }

    fn cell_ends(&mut self) {
        let [table] = &mut self.tables[..] else {
            return;
        };
        let Some(mut words) = self.maker.cell.take() else {
            return;
        };
        if let Some(last) = words.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        let bytes: usize = words.iter().map(|r| r.text.len()).sum();
        table.cells += 1;
        table.bytes += bytes;
        // Once it's plain, each is a block, and those are counted.
        self.pieces += usize::from(!table.plain);
        if let Some(row) = table.rows.last_mut() {
            row.push(words);
            table.widest = table.widest.max(row.len());
        }
        // Each row gets as many cells as the widest one has.
        let wide = table.widest > COLUMNS || table.widest * table.rows.len() > FILLED;
        if wide || table.cells > CELLS || table.bytes > TABLE || table.plain {
            table.plain = true;
            self.plain_rows();
        }
    }

    fn row_ends(&mut self) {
        if let [table] = &mut self.tables[..] {
            table.row = false;
            if table.plain {
                self.plain_rows();
                self.breaks();
            }
        }
    }

    /// The cells so far as words, a paragraph for each row.
    fn plain_rows(&mut self) {
        let Some(table) = self.tables.first_mut() else {
            return;
        };
        let rows = std::mem::take(&mut table.rows);
        let rows = rows.into_iter().filter(|row| !row.is_empty());
        for (n, row) in rows.enumerate() {
            if n > 0 {
                self.breaks();
            }
            for run in row.into_iter().filter(|w| !w.is_empty()).flat_map(between) {
                let long = run.text.len();
                if self.maker.open.is_none() || self.said + long > LONGEST {
                    self.begins(Kind::Paragraph);
                }
                (self.said, self.paged) = (self.said + long, self.paged + long);
                self.maker.add(run);
            }
        }
        // The row that's open goes on.
        if let Some(table) = self.tables.first_mut() {
            table.rows.push(Vec::new());
        }
    }

    fn table_ends(&mut self) {
        if self.maker.cell.is_some() {
            self.cell_ends();
        }
        let Some(table) = self.tables.pop().filter(|_| self.tables.is_empty()) else {
            return;
        };
        let mut rows = table.rows;
        rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
        if table.plain || rows.is_empty() {
            return self.breaks();
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        // One cell is a frame that somebody has drawn around something.
        self.begins(Kind::Table);
        self.maker.counts.has_table(columns, table.cells);
        self.paged += table.bytes;
        self.pieces += columns * rows.len();
        for row in &mut rows {
            row.resize(columns, Words::new());
        }
        if let Some(block) = &mut self.maker.open {
            (block.sides, block.rows) = (vec![-1; columns], rows);
        }
        self.maker.close();
        (self.fresh, self.space) = (true, false);
    }
}
