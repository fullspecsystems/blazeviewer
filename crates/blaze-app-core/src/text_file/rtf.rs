//! RTF as a page (task #448): what WordPad, TextEdit and old versions of Word have written. Its words, bold and italic ones, headings, lists, tables and web links come
//! out as a little HTML, which the reader for books makes into blocks ([`crate::book::html`]). Fonts, colours and sizes stay behind, as in the page of a Markdown file.
//!
//! Nothing that's embedded is opened: a picture is only its place, and an object is the picture or the words that the program has left for it.

use std::collections::HashMap;
use std::rc::Rc;

use encoding_rs::Encoding;

use super::markdown::{self, Page};
use crate::book::html::{self, Links};
use crate::book::style::Styles;
use crate::book::MOST_IN_A_PART;

/// Groups in groups. Deeper ones count as the one around them.
const DEEP: usize = 500;
/// A longer address isn't one. Each piece of text with a look of its own has all of it again.
const LONGEST_LINK: usize = 2_000;
/// Paragraphs and cells. A page with more isn't made, whatever is in them.
const MOST_PIECES: usize = 200_000;

/// `None`: it isn't RTF, or there's too much in it for one page.
pub fn page(text: &str) -> Option<Page> {
    let text = text.trim_start_matches(['\u{feff}', ' ', '\r', '\n']);
    if !text.starts_with("{\\rtf") {
        return None;
    }
    let mut reader = Reader::default();
    reader.read(text);
    if reader.full() {
        return None;
    }
    let html = reader.html();
    let chapter = html::chapter(&html, true, Styles::default(), &Outside);
    // A book's page is half as long as one may be. An empty document is an empty page.
    if chapter.more || chapter.pages.len() > 2 {
        return None;
    }
    let blocks = chapter.pages.into_iter().flat_map(|p| p.blocks).collect();
    Some(Page { blocks })
}

/// Links lead to the web or nowhere.
struct Outside;

impl Links for Outside {
    fn link(&self, to: &str) -> String {
        match markdown::leads(to) {
            markdown::Leads::Out(to) => to,
            _ => String::new(),
        }
    }

    fn picture(&self, _: &str) -> String {
        String::new()
    }
}

/// Where the words of a group go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum To {
    #[default]
    Page,
    /// The dot or the number in front of a list's paragraph.
    Marker,
    Fonts,
    Styles,
    /// What a field is, such as `HYPERLINK "https://…"`.
    Field,
    Nowhere,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
    bold: bool,
    italic: bool,
    struck: bool,
    raised: bool,
    lowered: bool,
    /// Every group in this one has it, too.
    link: Rc<str>,
}

#[derive(Clone, Debug)]
struct Group {
    to: To,
    look: Look,
    hidden: bool,
    /// Its size in half points.
    size: i32,
    font: i32,
    /// So many signs after a `\u` stand for the same letter, for programs that don't know it.
    instead: usize,
}

#[derive(Clone, Debug, Default)]
struct Paragraph {
    html: String,
    marker: String,
    level: usize,
    /// From 1 on, as a style or the outline says.
    heading: usize,
    /// How many letters it has, and the size of the smallest.
    letters: usize,
    size: i32,
}

enum Block {
    Words(Paragraph),
    Row(Vec<String>),
}

struct Reader {
    groups: Vec<Group>,
    /// Groups deeper than [`DEEP`].
    deeper: usize,
    blocks: Vec<Block>,
    now: Paragraph,
    table: bool,
    row: Vec<String>,
    /// Words that look the same and aren't in the paragraph yet.
    words: String,
    look: Look,
    /// Letters in the font's old code, and halves of ones that take two `\u`.
    bytes: Vec<u8>,
    /// The last of them begins a letter that the next sign ends, as in Japanese.
    half: bool,
    halves: Vec<u16>,
    passes: usize,
    usual: &'static Encoding,
    fonts: HashMap<i32, &'static Encoding>,
    /// The font or the style that's being told about.
    told: i32,
    name: String,
    headings: HashMap<i32, usize>,
    field: String,
    /// How much HTML there is by now, and how many paragraphs and cells.
    written: usize,
    pieces: usize,
}

impl Default for Reader {
    fn default() -> Self {
        Reader {
            groups: vec![Group {
                to: To::Page,
                look: Look::default(),
                hidden: false,
                size: 24,
                font: 0,
                instead: 1,
            }],
            deeper: 0,
            blocks: Vec::new(),
            now: Paragraph::default(),
            table: false,
            row: Vec::new(),
            words: String::new(),
            look: Look::default(),
            bytes: Vec::new(),
            half: false,
            halves: Vec::new(),
            passes: 0,
            usual: encoding_rs::WINDOWS_1252,
            fonts: HashMap::new(),
            told: 0,
            name: String::new(),
            headings: HashMap::new(),
            field: String::new(),
            written: 0,
            pieces: 0,
        }
    }
}

/// An encoding by Windows' number for it. The ones of DOS aren't among these.
pub(crate) fn code_page(number: i32) -> Option<&'static Encoding> {
    use encoding_rs::*;
    Some(match number {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1252 => WINDOWS_1252,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        10000 => MACINTOSH,
        65001 => UTF_8,
        _ => return None,
    })
}

/// The code page of a font's `\fcharset`.
fn of_charset(number: i32) -> Option<&'static Encoding> {
    code_page(match number {
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

/// The letter of a word that stands for one.
fn stands_for(word: &str) -> Option<&'static str> {
    Some(match word {
        "tab" => "\t",
        "emdash" => "—",
        "endash" => "–",
        "emspace" | "enspace" | "qmspace" => " ",
        "bullet" => "•",
        "lquote" => "‘",
        "rquote" => "’",
        "ldblquote" => "“",
        "rdblquote" => "”",
        _ => return None,
    })
}

/// Groups whose words aren't the document's.
fn is_aside(word: &str) -> bool {
    matches!(
        word,
        "colortbl"
            | "info"
            | "header"
            | "headerl"
            | "headerr"
            | "headerf"
            | "footer"
            | "footerl"
            | "footerr"
            | "footerf"
            | "objdata"
            | "objclass"
            | "nonshppict"
            | "private"
            | "xe"
            | "tc"
            | "pntxta"
            | "pntxtb"
            | "listtable"
            | "listoverridetable"
            | "revtbl"
            | "filetbl"
            | "ftnsep"
            | "ftnsepc"
            | "aftnsep"
            | "template"
    )
}

fn escaped(words: &str, to: &mut String) {
    for c in words.chars() {
        match c {
            '&' => to.push_str("&amp;"),
            '<' => to.push_str("&lt;"),
            '>' => to.push_str("&gt;"),
            '"' => to.push_str("&quot;"),
            '\0' => {}
            c => to.push(c),
        }
    }
}

impl Reader {
    /// There's always one: the last is never taken away.
    fn group(&mut self) -> &mut Group {
        let last = self.groups.len() - 1;
        &mut self.groups[last]
    }

    /// More than a page has room for. A small file can ask for gigabytes.
    fn full(&self) -> bool {
        self.written > MOST_IN_A_PART || self.pieces > MOST_PIECES
    }

    fn read(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut at = 0;
        while at < bytes.len() && !self.full() {
            match bytes[at] {
                b'{' => {
                    self.passes = 0;
                    self.letters();
                    if self.groups.len() < DEEP {
                        let same = self.group().clone();
                        self.groups.push(same);
                    } else {
                        self.deeper += 1;
                    }
                    at += 1;
                }
                b'}' => {
                    self.passes = 0;
                    self.ends_a_group();
                    at += 1;
                }
                b'\\' => at = self.control(text, at + 1),
                b'\r' | b'\n' => at += 1,
                _ => {
                    let end = text[at..].find(['{', '}', '\\', '\r', '\n']);
                    let end = end.map_or(text.len(), |n| at + n);
                    self.says(&text[at..end]);
                    at = end;
                }
            }
        }
        self.ends_a_paragraph(false);
    }

    /// What comes after a backslash. Returns where it ends.
    fn control(&mut self, text: &str, at: usize) -> usize {
        let rest = &text[at..];
        let Some(first) = rest.chars().next() else {
            return text.len();
        };
        if !first.is_ascii_alphabetic() {
            let end = at + first.len_utf8();
            match first {
                '\'' => {
                    let end = (end + 2).min(text.len());
                    let digits = text.get(at + 1..end);
                    let Some(digits) = digits else {
                        return at + 1;
                    };
                    if let Ok(byte) = u8::from_str_radix(digits, 16) {
                        self.byte(byte);
                    }
                    return end;
                }
                '~' => self.says("\u{a0}"),
                '_' => self.says("\u{2011}"),
                '{' | '}' | '\\' => self.says(&rest[..1]),
                '\r' | '\n' => self.word("par", None),
                '*' => {
                    // A group that somebody who doesn't know its next word has to leave out.
                    let next = rest[1..]
                        .trim_start()
                        .strip_prefix('\\')
                        .unwrap_or_default();
                    let end = next.find(|c: char| !c.is_ascii_alphabetic());
                    let next = &next[..end.unwrap_or(next.len())];
                    if !matches!(next, "fldinst" | "pntext") && self.deeper == 0 {
                        self.letters();
                        self.group().to = To::Nowhere;
                    }
                }
                _ => {}
            }
            return end;
        }
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let word = &rest[..end];
        let digits = rest[end..].char_indices();
        let digits = digits
            .take_while(|(n, c)| c.is_ascii_digit() || *n == 0 && *c == '-')
            .count();
        let number = rest[end..end + digits].parse().ok();
        let mut next = end + digits;
        if rest[next..].starts_with(' ') {
            next += 1;
        }
        // What's in there isn't text, and it can have any sign.
        if word == "bin" {
            let mut to = (next + number.unwrap_or(0).max(0) as usize).min(rest.len());
            while !rest.is_char_boundary(to) {
                to += 1;
            }
            return at + to;
        }
        self.word(word, number);
        at + next
    }

    fn word(&mut self, word: &str, number: Option<i32>) {
        if self.passes > 0 && word != "u" {
            self.passes -= 1;
            return;
        }
        if word == "u" {
            let value = number.unwrap_or(0) as u16;
            self.passes = 0;
            self.old_letters();
            self.halves.push(value);
            self.passes = self.group().instead;
            return;
        }
        self.letters();
        let on = number != Some(0);
        if let Some(letter) = stands_for(word) {
            return self.says(letter);
        }
        if is_aside(word) {
            self.group().to = To::Nowhere;
            return;
        }
        let to = self.group().to;
        match word {
            "ansicpg" => self.usual = number.and_then(code_page).unwrap_or(self.usual),
            "mac" => self.usual = encoding_rs::MACINTOSH,
            "fonttbl" => self.goes(To::Fonts),
            "stylesheet" => self.goes(To::Styles),
            "fldinst" => {
                self.field.clear();
                self.goes(To::Field);
            }
            "listtext" | "pntext" => self.goes(To::Marker),
            "pict" => {
                if to == To::Page {
                    self.flush();
                    self.now.html.push_str("<img src=\"#\" alt=\"Picture\"/>");
                    self.now.letters += 1;
                }
                self.goes(To::Nowhere);
            }
            "fcharset" if to == To::Fonts => {
                let encoding = number.and_then(of_charset).unwrap_or(self.usual);
                self.fonts.entry(self.told).or_insert(encoding);
            }
            "f" => match to {
                To::Fonts => self.told = number.unwrap_or(0),
                _ => self.group().font = number.unwrap_or(0),
            },
            "s" => match to {
                To::Styles => self.told = number.unwrap_or(0),
                _ => {
                    let style = number.and_then(|n| self.headings.get(&n));
                    self.now.heading = style.copied().unwrap_or(self.now.heading);
                }
            },
            "outlinelevel" if to == To::Page => {
                let level = number.filter(|n| (0..6).contains(n));
                self.now.heading = level.map_or(0, |n| n as usize + 1);
            }
            "uc" => self.group().instead = number.unwrap_or(1).clamp(0, 20) as usize,
            "b" => self.group().look.bold = on,
            "i" => self.group().look.italic = on,
            "strike" | "striked" => self.group().look.struck = on,
            "super" => self.group().look.raised = on,
            "sub" => self.group().look.lowered = on,
            "nosupersub" => {
                let look = &mut self.group().look;
                (look.raised, look.lowered) = (false, false);
            }
            "v" => self.group().hidden = on,
            "fs" => self.group().size = number.unwrap_or(24),
            "plain" => {
                let group = self.group();
                let link = std::mem::take(&mut group.look.link);
                group.look = Look {
                    link,
                    ..Look::default()
                };
                (group.hidden, group.size) = (false, 24);
            }
            _ if to != To::Page => {}
            "par" | "sect" | "page" => self.ends_a_paragraph(true),
            "line" => self.says("\n"),
            "pard" => {
                self.table = false;
                (self.now.heading, self.now.level) = (0, 0);
            }
            "intbl" => self.table = true,
            "ilvl" => self.now.level = number.unwrap_or(0).clamp(0, 8) as usize,
            "cell" | "nestcell" => {
                self.flush();
                let cell = std::mem::take(&mut self.now).html;
                self.row.push(cell);
                self.pieces += 1;
            }
            "row" | "nestrow" => {
                let row = std::mem::take(&mut self.row);
                if !row.is_empty() {
                    self.pieces += 1;
                    self.blocks.push(Block::Row(row));
                }
            }
            _ => {}
        }
    }

    /// Within a group that leads nowhere, nothing leads anywhere else.
    fn goes(&mut self, to: To) {
        let group = self.group();
        if group.to != To::Nowhere {
            group.to = to;
        }
    }

    fn ends_a_group(&mut self) {
        self.letters();
        if self.deeper > 0 {
            self.deeper -= 1;
            return;
        }
        if self.groups.len() < 2 {
            return;
        }
        let was = self.groups.pop().map_or(To::Page, |g| g.to);
        if was == To::Field && self.group().to != To::Field {
            let field = std::mem::take(&mut self.field);
            self.group().look.link = address(&field).into();
        }
        // A font or a style without the sign that ends its name.
        if matches!(was, To::Fonts | To::Styles) {
            self.ends_a_name();
        }
    }

    fn ends_a_name(&mut self) {
        let name = std::mem::take(&mut self.name).trim().to_ascii_lowercase();
        if self.group().to == To::Fonts {
            return;
        }
        let level = name.strip_prefix("heading ").and_then(|n| n.parse().ok());
        let level = level.or((name == "title").then_some(1));
        if let Some(level) = level.filter(|n| (1..=6).contains(n)) {
            self.headings.entry(self.told).or_insert(level);
        }
    }

    fn encoding(&mut self) -> &'static Encoding {
        let font = self.group().font;
        self.fonts.get(&font).copied().unwrap_or(self.usual)
    }

    fn byte(&mut self, byte: u8) {
        if self.passes > 0 {
            self.passes -= 1;
            return;
        }
        self.new_letters();
        self.half = !self.half && self.begins_a_letter(byte);
        self.bytes.push(byte);
        // Nobody writes megabytes of these in one piece, and this is a good place to go on from.
        if self.bytes.len() > 4096 && byte < 128 {
            self.old_letters();
        }
    }

    /// Whether another byte has to come before this one is a letter.
    fn begins_a_letter(&mut self, byte: u8) -> bool {
        use encoding_rs::{BIG5, EUC_KR, GBK, SHIFT_JIS};
        let encoding = self.encoding();
        if ![BIG5, EUC_KR, GBK, SHIFT_JIS].contains(&encoding) {
            return false;
        }
        byte >= 0x81 && !(encoding == SHIFT_JIS && (0xA1..=0xDF).contains(&byte))
    }

    fn old_letters(&mut self) {
        if !self.bytes.is_empty() {
            self.half = false;
            let bytes = std::mem::take(&mut self.bytes);
            let words = self.encoding().decode_without_bom_handling(&bytes).0;
            self.put(&words);
        }
    }

    fn new_letters(&mut self) {
        if !self.halves.is_empty() {
            let halves = std::mem::take(&mut self.halves);
            self.put(&String::from_utf16_lossy(&halves));
        }
    }

    fn letters(&mut self) {
        self.old_letters();
        self.new_letters();
    }

    fn says(&mut self, mut words: &str) {
        while self.passes > 0 && !words.is_empty() {
            let first = words.chars().next().map_or(1, char::len_utf8);
            words = &words[first..];
            self.passes -= 1;
        }
        if let Some(byte) = words.bytes().next().filter(u8::is_ascii) {
            if self.half {
                self.half = false;
                self.bytes.push(byte);
                words = &words[1..];
            }
        }
        if !words.is_empty() {
            self.letters();
            self.put(words);
        }
    }

    fn put(&mut self, words: &str) {
        let group = self.group().clone();
        let (to, hidden, size) = (group.to, group.hidden, group.size);
        match to {
            To::Nowhere => {}
            To::Field => self.field.push_str(words),
            To::Marker => self.now.marker.push_str(words),
            To::Fonts | To::Styles => {
                self.name.push_str(words);
                if words.ends_with(';') {
                    self.name.pop();
                    self.ends_a_name();
                }
            }
            To::Page if hidden => {}
            To::Page => {
                if group.look != self.look {
                    self.flush();
                    self.look = group.look;
                }
                self.words.push_str(words);
                let letters = words.chars().filter(|c| !c.is_whitespace()).count();
                if letters > 0 {
                    let now = &mut self.now;
                    now.size = if now.letters == 0 {
                        size
                    } else {
                        now.size.min(size)
                    };
                    now.letters += letters;
                }
            }
        }
    }

    /// The words into the paragraph, with what they look like.
    fn flush(&mut self) {
        let words = std::mem::take(&mut self.words);
        if words.is_empty() {
            return;
        }
        let (look, before) = (&self.look, self.now.html.len());
        let tags = [
            (look.bold, "b"),
            (look.italic, "i"),
            (look.struck, "s"),
            (look.raised, "sup"),
            (look.lowered, "sub"),
        ];
        let html = &mut self.now.html;
        if !look.link.is_empty() {
            html.push_str("<a href=\"");
            escaped(&look.link, html);
            html.push_str("\">");
        }
        let on = || tags.iter().filter(|t| t.0);
        on().for_each(|(_, tag)| html.extend(["<", tag, ">"]));
        for (n, line) in words.split('\n').enumerate() {
            if n > 0 {
                html.push_str("<br/>");
            }
            escaped(line, html);
        }
        on().rev()
            .for_each(|(_, tag)| html.extend(["</", tag, ">"]));
        if !look.link.is_empty() {
            html.push_str("</a>");
        }
        self.written += html.len() - before;
    }

    /// What its style says goes on for the next one, until `\pard` ends that.
    fn ends_a_paragraph(&mut self, goes_on: bool) {
        self.flush();
        let (heading, level) = (self.now.heading, self.now.level);
        let now = std::mem::take(&mut self.now);
        if goes_on && self.table {
            // A cell can have several.
            self.now.html = now.html;
            self.now.html.push_str("<br/>");
        } else if now.letters > 0 {
            self.pieces += 1;
            self.blocks.push(Block::Words(now));
        }
        (self.now.heading, self.now.level) = (heading, level);
    }

    /// The size that most letters have.
    fn usual_size(&self) -> i32 {
        let mut sizes = std::collections::HashMap::<i32, usize>::new();
        for block in &self.blocks {
            if let Block::Words(p) = block {
                *sizes.entry(p.size).or_default() += p.letters;
            }
        }
        let most = sizes.into_iter().max_by_key(|(size, n)| (*n, -size));
        most.map_or(24, |(size, _)| size).max(1)
    }

    fn html(&self) -> String {
        let usual = self.usual_size();
        let (mut html, mut in_a_table) = (String::new(), false);
        for block in &self.blocks {
            let is_row = matches!(block, Block::Row(_));
            if is_row != in_a_table {
                html.push_str(if is_row { "<table>" } else { "</table>" });
                in_a_table = is_row;
            }
            match block {
                Block::Row(cells) => {
                    html.push_str("<tr>");
                    for cell in cells {
                        let cell = cell.strip_suffix("<br/>").unwrap_or(cell);
                        html.extend(["<td>", cell, "</td>"]);
                    }
                    html.push_str("</tr>");
                }
                Block::Words(p) => words(p, usual, &mut html),
            }
        }
        if in_a_table {
            html.push_str("</table>");
        }
        html
    }
}

fn words(p: &Paragraph, usual: i32, html: &mut String) {
    let marker = p.marker.trim();
    if !marker.is_empty() {
        // A letter from a font of signs is a dot here.
        let dot = !marker.chars().any(char::is_alphanumeric);
        let lists = p.level + 1;
        if dot {
            html.extend(std::iter::repeat_n("<ul>", lists));
            html.extend(["<li>", &p.html, "</li>"]);
            html.extend(std::iter::repeat_n("</ul>", lists));
        } else {
            html.push_str("<p>");
            escaped(marker, html);
            html.extend([" ", &p.html, "</p>"]);
        }
        return;
    }
    // Without a style, a short paragraph in large letters is a heading.
    let large = match p.size * 10 / usual {
        _ if p.letters > 120 => 0,
        18.. => 1,
        15..18 => 2,
        13..15 => 3,
        _ => 0,
    };
    match if p.heading > 0 { p.heading } else { large } {
        0 => html.extend(["<p>", &p.html, "</p>"]),
        n => html.push_str(&format!("<h{n}>{}</h{n}>", p.html)),
    }
}

/// The address in `HYPERLINK "https://…"`. Nothing else that a field can be leads anywhere.
fn address(field: &str) -> String {
    let field = field.trim();
    let link = field
        .get(..9)
        .filter(|w| w.eq_ignore_ascii_case("hyperlink"));
    let rest = link.map_or("", |_| field[9..].trim_start());
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let end = rest.find(['"', ' ']).unwrap_or(rest.len());
    let link = &rest[..end];
    match link.len() > LONGEST_LINK {
        true => String::new(),
        false => link.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_file::markdown::Kind;

    /// Each block: what it is, its marker and its words.
    fn blocks(text: &str) -> Vec<(Kind, String, String)> {
        let page = page(text).expect("a page");
        let all = page.blocks.iter().map(|b| {
            let rows = b.rows.iter().flatten().map(|cell| {
                let words: String = cell.iter().map(|r| &*r.text).collect();
                words + "|"
            });
            let words = b.words.iter().map(|r| r.text.clone()).chain(rows);
            (b.kind, b.marker.clone(), words.collect())
        });
        all.collect()
    }

    fn words(text: &str) -> Vec<String> {
        blocks(text).into_iter().map(|b| b.2).collect()
    }

    #[test]
    fn what_wordpad_writes() {
        let text = r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil\fcharset204 Arial;}}
{\colortbl ;\red255\green0\blue0;}{\*\generator Riched20;}\viewkind4\uc1
\pard\sa200\b\f0\fs44 A letter\b0\fs22\par
Dear \i J.\i0 , this is \b bold\b0  and \ul under\ulnone lined\par
caf\'e9 \u8364? 5 \ldblquote so\rdblquote\line and on\par
\f1\'cf\'f0\'e8\'e2\'e5\'f2\f0\par}";
        let all = blocks(text);
        let said: Vec<_> = all.iter().map(|b| &*b.2).collect();
        let want = [
            "A letter",
            "Dear J., this is bold and underlined",
            "café € 5 “so”\nand on",
            "Привет",
        ];
        assert_eq!(said, want);
        assert_eq!((all[0].0, all[1].0), (Kind::Heading, Kind::Paragraph));
        let page = page(text).unwrap();
        let run = |w: &str| {
            page.blocks[1]
                .words
                .iter()
                .find(|r| r.text.trim() == w)
                .unwrap()
        };
        assert!(run("bold").bold && run("J.").italic && !run("J.").bold);
    }

    #[test]
    fn styles_lists_links_and_tables() {
        let text = r#"{\rtf1{\stylesheet{\s0 Normal;}{\s3\b heading 2;}{\*\cs10 Default;}}
\pard\s3 Part\par\pard\plain words\par
{\listtext\'b7\tab}\pard one\par{\listtext 2.\tab}two\par
See {\field{\*\fldinst{HYPERLINK "https://example.com/a?b=1&c"}}{\fldrslt{\ul the page}}} now\par
{\field{\*\fldinst{HYPERLINK "file:///c:/x.exe"}}{\fldrslt a file}}\par
\trowd\pard\intbl a\cell b\par more\cell\row\trowd\intbl c\cell\cell\row\pard after\par}"#;
        let all = blocks(text);
        let said: Vec<_> = all.iter().map(|b| (b.0, &*b.1, &*b.2)).collect();
        assert_eq!(said[0], (Kind::Heading, "", "Part"));
        assert_eq!(said[1], (Kind::Paragraph, "", "words"));
        assert_eq!((said[2].2, said[3].2), ("one", "2. two"));
        assert!(!said[2].1.is_empty(), "a dot");
        assert_eq!(said[6], (Kind::Table, "", "a|b\nmore|c||"));
        assert_eq!(said[7].2, "after");
        let page = page(text).unwrap();
        let links = page
            .blocks
            .iter()
            .flat_map(|b| &b.words)
            .filter(|r| !r.link.is_empty());
        let links: Vec<_> = links.map(|r| (&*r.text, &*r.link)).collect();
        assert_eq!(links, [("the page", "https://example.com/a?b=1&c")]);
    }

    #[test]
    fn what_isnt_text_stays_away() {
        let text = r"{\rtf1{\info{\title Secret}{\author Me}}{\header top}{\*\unknown{\b x}y}a{\v hidden}b
{\pict\pngblip 89504e47}{\*\shppict{\pict 00}}{\object\objemb{\*\objdata 0102}{\result{words}}}\par}";
        let all = words(text);
        assert_eq!(all.len(), 1);
        assert!(
            all[0].starts_with("ab") && all[0].ends_with("words"),
            "{all:?}"
        );
        assert!(!all[0].contains("8950") && !all[0].contains("Secret"));
    }

    #[test]
    fn letters_of_all_kinds() {
        // Japanese, where a letter's second half can be a plain sign, one outside the first 65,536, and no letter instead of it.
        let text = r"{\rtf1\ansi{\fonttbl{\f0\fcharset128 MS Gothic;}}\f0 \'83A\'82\'a0 \uc0\u-10179\u-8704 \uc2\u233 ab.\par}";
        assert_eq!(words(text), ["アあ 😀é."]);
        assert_eq!(
            words("{\\rtf1 a\\\nb\\~c\\{\\}\\\\\\par}"),
            ["a", "b\u{a0}c{}\\"]
        );
    }

    /// `RTF=list OUT=folder`: the words of each file named in the list, one on a line, for a comparison with another reader.
    #[test]
    #[ignore = "a comparison, with files that aren't in the repository"]
    fn words_of_real_files() {
        let (list, out) = (std::env::var("RTF").unwrap(), std::env::var("OUT").unwrap());
        for (n, file) in std::fs::read_to_string(list).unwrap().lines().enumerate() {
            let text = String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
            let begun = std::time::Instant::now();
            let Some(page) = page(&text) else {
                println!("file {n}: no page");
                continue;
            };
            let took = begun.elapsed();
            let mut all = String::new();
            for b in &page.blocks {
                let cells = b.rows.iter().flatten().flat_map(|c| c.iter().chain(None));
                all.extend([&*b.marker, " "]);
                b.words
                    .iter()
                    .chain(cells)
                    .for_each(|r| all.push_str(&r.text));
                all.push('\n');
            }
            println!("file {n}: {} blocks in {took:.1?}", page.blocks.len());
            std::fs::write(format!("{out}/{n}.txt"), all).unwrap();
        }
    }

    #[test]
    fn broken_files_end_somewhere() {
        assert!(page("no rtf").is_none() && page("").is_none());
        assert!(page("{\\rtf1\\ansi}").is_some_and(|p| p.blocks.is_empty()));
        let deep = "{\\rtf1 ".to_string() + &"{\\b a".repeat(50_000);
        assert!(page(&deep).is_some());
        for text in [
            "{\\rtf1",
            "{\\rtf1 a",
            "{\\rtf1 \\",
            "{\\rtf1 \\'",
            "{\\rtf1 \\'e",
            "{\\rtf1 \\'é",
            "{\\rtf1 \\u",
            "{\\rtf1\\bin99999999 a",
            "{\\rtf1\\bin-5 é}",
            "{\\rtf1 }}}}} a",
            "{\\rtf1 \\cell\\row\\row}",
            "{\\rtf1\\u99999999999 a",
            "{\\rtf1\\*",
            "{\\rtf1 é\\'82é}",
        ] {
            _ = page(text);
        }
    }
}
