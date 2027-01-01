//! Files that a program has squeezed into a few endless lines, put in order for reading: XML, SVG and CSS. JSON has [`super::json`].
//!
//! Only line breaks and the spaces around them are added. What stands in a file stands in the formatted text as well, in the same order, and
//! whatever could change its meaning stays as it is: words between tags, quoted values, comments, scripts.

use super::json::{Broken, Trouble, MOST};

/// A tag that's longer gets a line for each attribute.
const WIDE: usize = 100;

fn broken(at: usize) -> Trouble {
    Trouble::Broken(Broken(at))
}

/// The text that's being made.
struct Paper(String);

impl Paper {
    /// Begin another line, so deep. A file of a few kilobytes that's nested without end would take all memory.
    fn line(&mut self, depth: usize) -> Result<(), Trouble> {
        if self.0.len() + 2 * depth > MOST {
            return Err(Trouble::TooLarge);
        }
        if !self.0.is_empty() {
            self.0.push('\n');
        }
        self.0.extend(std::iter::repeat_n("  ", depth));
        Ok(())
    }

    fn add(&mut self, text: &str) {
        self.0.push_str(text);
    }
}

/// As much of a file's beginning says whether it's squeezed.
pub const BEGINNING: usize = 64 << 10;

/// How a file is written down that has a formatted form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Json,
    Markup,
    Css,
}

/// Whether a program has squeezed this file, going by its beginning: what begins a line in a tidy file stands one beside the other here. One
/// long line alone doesn't say it, as a drawing that somebody wrote by hand can have a path of thousands of points.
pub fn is_squeezed(kind: Kind, beginning: &str) -> bool {
    let text = beginning.trim();
    let lines = text.bytes().filter(|b| *b == b'\n').count() + 1;
    // Outside of quotes, where they mean something.
    let count = |signs: &[u8]| {
        let (mut quoted, mut all) = (false, 0);
        let mut bytes = text.bytes();
        while let Some(b) = bytes.next() {
            match b {
                b'"' => quoted = !quoted,
                b'\\' if quoted => _ = bytes.next(),
                b => all += usize::from(!quoted && signs.contains(&b)),
            }
        }
        all
    };
    let long = text.len() / lines > 200;
    match kind {
        Kind::Json => long && count(b",{[") > 8 * lines,
        Kind::Css => long && count(b"{;") > 4 * lines,
        Kind::Markup => {
            let (mut beside, mut below) = (0, 0);
            let mut rest = text;
            while let Some(end) = rest.find('>') {
                rest = &rest[end + 1..];
                let next = rest.trim_start();
                // What ends here begins no line in a tidy file either.
                if next.starts_with('<') && !next.starts_with("</") {
                    match rest[..rest.len() - next.len()].contains('\n') {
                        true => below += 1,
                        false => beside += 1,
                    }
                }
            }
            beside > 2 * below
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Open,
    Close,
    /// `<a/>`, and comments, instructions and declarations.
    Alone,
    Words,
}

/// A piece of the file, from and to.
struct Piece {
    what: What,
    from: u32,
    to: u32,
    /// For a tag that opens: the piece that closes it.
    end: u32,
    /// It has words of its own, which aren't to be moved.
    wordy: bool,
}

/// The name of a tag, without its sign.
fn name_of(tag: &str) -> &str {
    let tag = tag.trim_start_matches(['<', '/']);
    let end = tag.find(|c: char| c.is_whitespace() || "/>".contains(c));
    &tag[..end.unwrap_or(tag.len())]
}

/// Where a tag or a declaration ends, after its `>`. One inside quotes doesn't count, and neither does one inside `[ ]` of a DOCTYPE.
fn end_of_tag(text: &str, from: usize, brackets: bool) -> Option<usize> {
    let (mut quote, mut deep) = (None, 0usize);
    for (i, b) in text.as_bytes()[from..].iter().enumerate() {
        match (quote, b) {
            (Some(q), b) if q == *b => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'[') if brackets => deep += 1,
            (None, b']') if brackets => deep = deep.saturating_sub(1),
            (None, b'>') if deep == 0 => return Some(from + i + 1),
            _ => {}
        }
    }
    None
}

/// The file in pieces, each tag with the one that closes it. Anything that isn't well formed stays as it is: nobody knows what it means.
fn pieces(text: &str) -> Result<Vec<Piece>, Trouble> {
    let mut all: Vec<Piece> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let until = |sign: &str| rest.find(sign).map(|i| at + i + sign.len());
        let (what, to) = if !rest.starts_with('<') {
            (
                What::Words,
                Some(rest.find('<').map_or(text.len(), |i| at + i)),
            )
        } else if rest.starts_with("<!--") {
            (What::Alone, until("-->"))
        } else if rest.starts_with("<![CDATA[") {
            (What::Words, until("]]>"))
        } else if rest.starts_with("<?") {
            (What::Alone, until("?>"))
        } else if rest.starts_with("<!") {
            (What::Alone, end_of_tag(text, at, true))
        } else {
            let to = end_of_tag(text, at, false);
            let tag = to.map_or("", |to| &text[at..to]);
            let what = match (tag.starts_with("</"), tag.ends_with("/>")) {
                (true, _) => What::Close,
                (_, true) => What::Alone,
                _ => What::Open,
            };
            (what, to.filter(|_| !name_of(tag).is_empty()))
        };
        let to = to.ok_or(broken(at))?;
        let piece = &text[at..to];
        let n = all.len();
        match what {
            What::Open => open.push(n),
            What::Close => {
                let begin = open.pop().ok_or(broken(at))?;
                let begun = &text[all[begin].from as usize..all[begin].to as usize];
                if name_of(begun) != name_of(piece) {
                    return Err(broken(at));
                }
                all[begin].end = n as u32;
            }
            What::Words
                if !piece
                    .trim_matches(['\u{FEFF}', ' ', '\t', '\r', '\n'])
                    .is_empty() =>
            {
                let around = open.last().ok_or(broken(at))?;
                all[*around].wordy = true;
            }
            _ => {}
        }
        let (from, to) = (at as u32, to as u32);
        all.push(Piece {
            what,
            from,
            to,
            end: 0,
            wordy: false,
        });
        at = to as usize;
    }
    match open.last() {
        Some(begin) => Err(broken(all[*begin].from as usize)),
        None if all.iter().all(|p| p.what == What::Words) => Err(broken(0)),
        None => Ok(all),
    }
}

/// A tag's name and its attributes, each as it's written.
fn parts(tag: &str) -> Vec<&str> {
    let (mut all, mut from, mut quote) = (Vec::new(), None, None);
    for (i, b) in tag.bytes().enumerate() {
        let space = quote.is_none() && b.is_ascii_whitespace();
        match (from, space) {
            (None, false) => from = Some(i),
            (Some(f), true) => {
                all.push(&tag[f..i]);
                from = None;
            }
            _ => {}
        }
        match quote {
            Some(q) if q == b => quote = None,
            None if matches!(b, b'"' | b'\'') => quote = Some(b),
            _ => {}
        }
    }
    all.extend(from.map(|f| &tag[f..]));
    all
}

fn add_tag(made: &mut Paper, tag: &str, depth: usize) -> Result<(), Trouble> {
    made.line(depth)?;
    // Comments and declarations are written as somebody wanted them.
    if tag.starts_with("<!") || tag.starts_with("<?") {
        made.add(tag);
        return Ok(());
    }
    let parts = parts(tag);
    let wide = parts.iter().map(|p| p.len() + 1).sum::<usize>() > WIDE && parts.len() > 2;
    for (n, part) in parts.iter().enumerate() {
        let closes = matches!(*part, ">" | "/>");
        if n > 0 && wide && !closes {
            made.line(depth + 1)?;
        } else if n > 0 && *part != ">" {
            made.add(" ");
        }
        made.add(part);
    }
    Ok(())
}

/// XML with a line for each tag. An element with words in it stays as it is, as spaces are part of them.
pub fn markup(text: &str) -> Result<String, Trouble> {
    let pieces = pieces(text)?;
    let mut made = Paper(String::with_capacity(text.len() + text.len() / 4));
    let (mut n, mut depth) = (0, 0usize);
    while let Some(piece) = pieces.get(n) {
        let written = &text[piece.from as usize..piece.to as usize];
        n += 1;
        match piece.what {
            What::Words => {}
            What::Alone => add_tag(&mut made, written, depth)?,
            What::Close => {
                depth = depth.saturating_sub(1);
                add_tag(&mut made, written, depth)?;
            }
            What::Open => {
                let end = piece.end as usize;
                let close = &pieces[end];
                let inside = &text[piece.to as usize..close.from as usize];
                let keeps = written.contains("xml:space") && written.contains("preserve");
                let rules = (piece.wordy && name_of(written) == "style" && !keeps)
                    .then(|| style(inside))
                    .flatten();
                if let Some(rules) = rules {
                    add_tag(&mut made, written, depth)?;
                    for rule in rules.lines() {
                        made.line(if rule.is_empty() { 0 } else { depth + 1 })?;
                        made.add(rule);
                    }
                    made.line(depth)?;
                } else if piece.wordy || keeps || inside.trim().is_empty() || sets(written) {
                    add_tag(&mut made, written, depth)?;
                    // A single space can be all that's in there, such as what somebody separates with. A new line is only how it was written.
                    let blank = inside.trim().is_empty() && inside.contains('\n') && !keeps;
                    made.add(if blank { "" } else { inside });
                } else {
                    add_tag(&mut made, written, depth)?;
                    depth += 1;
                    continue;
                }
                made.add(&text[close.from as usize..close.to as usize]);
                n = end + 1;
            }
        }
    }
    made.add("\n");
    Ok(made.0)
}

/// The spaces between an SVG's words are words, also where there are only tags around them.
fn sets(tag: &str) -> bool {
    matches!(name_of(tag), "text" | "tspan" | "textPath")
}

/// The rules in a `<style>`, if that's all there is in it.
fn style(inside: &str) -> Option<String> {
    let plain = !inside.contains('<') && !inside.contains('&');
    plain.then(|| css(inside).ok()).flatten()
}

/// Where something ends that begins at `at` and whose signs mean nothing: a comment, a string, or an address without quotes.
fn past(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let until = |from: usize, end: u8| {
        let mut i = from;
        while i < bytes.len() && bytes[i] != end {
            i += 1 + usize::from(bytes[i] == b'\\');
        }
        (i + 1).min(bytes.len())
    };
    match bytes[at] {
        b'/' if bytes.get(at + 1) == Some(&b'*') => {
            let end = text[at + 2..].find("*/");
            Some(end.map_or(text.len(), |i| at + i + 4))
        }
        quote @ (b'"' | b'\'') => Some(until(at + 1, quote)),
        b'\\' => Some((at + 2).min(bytes.len())),
        b'u' | b'U' if bytes[at..].len() > 4 && bytes[at..at + 4].eq_ignore_ascii_case(b"url(") => {
            let first = bytes[at + 4..].iter().find(|b| !b.is_ascii_whitespace());
            (!matches!(first, Some(b'"' | b'\''))).then(|| until(at + 4, b')'))
        }
        _ => None,
    }
}

/// CSS with a line for each rule and each of its values.
pub fn css(text: &str) -> Result<String, Trouble> {
    let mut made = Paper(String::with_capacity(text.len() + text.len() / 4));
    let (mut from, mut at, mut depth, mut round) = (0, 0, 0usize, 0usize);
    let bytes = text.as_bytes();
    // Only whole signs are stepped over, as each of these is one byte.
    while at < bytes.len() {
        if let Some(end) = past(text, at) {
            let end = (end..=text.len())
                .find(|i| text.is_char_boundary(*i))
                .unwrap_or(text.len());
            // The room before something is passed over once, and not again with each comment.
            from = at - text[from..at].trim_start().len();
            // A comment between two rules has a line of its own. One inside stays where it is.
            if bytes[at] == b'/' && from == at {
                made.line(depth)?;
                made.add(&text[at..end]);
                from = end;
            }
            at = end;
            continue;
        }
        let sign = bytes[at];
        match sign {
            b'(' | b'[' => round += 1,
            b')' | b']' => round = round.saturating_sub(1),
            b'{' => {
                let before = text[from..at].trim();
                made.line(depth)?;
                selectors(&mut made, before, depth)?;
                made.add(if before.is_empty() { "{" } else { " {" });
                (depth, from, round) = (depth + 1, at + 1, 0);
            }
            b';' if round == 0 => {
                declaration(&mut made, text[from..at].trim(), ";", depth)?;
                from = at + 1;
            }
            b'}' => {
                let last = text[from..at].trim();
                if !last.is_empty() {
                    declaration(&mut made, last, "", depth)?;
                }
                depth = depth.saturating_sub(1);
                if made.0.ends_with('{') {
                    made.add("}");
                } else {
                    made.line(depth)?;
                    made.add("}");
                }
                (from, round) = (at + 1, 0);
                if depth == 0 && !text[from..].trim_start().is_empty() {
                    made.add("\n");
                }
            }
            _ => {}
        }
        at += 1;
    }
    let rest = text[from.min(text.len())..].trim();
    if !rest.is_empty() {
        made.line(depth)?;
        made.add(rest);
    }
    made.add("\n");
    Ok(made.0)
}

/// One line for each of them. `@media` and its like stay in one.
fn selectors(made: &mut Paper, text: &str, depth: usize) -> Result<(), Trouble> {
    if text.starts_with('@') {
        made.add(text);
        return Ok(());
    }
    let (mut from, mut at, mut round) = (0, 0, 0usize);
    while at < text.len() {
        if let Some(end) = past(text, at) {
            at = end;
            continue;
        }
        match text.as_bytes()[at] {
            b'(' | b'[' => round += 1,
            b')' | b']' => round = round.saturating_sub(1),
            b',' if round == 0 => {
                made.add(text[from..=at].trim());
                made.line(depth)?;
                from = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    made.add(text[from..].trim());
    Ok(())
}

fn declaration(made: &mut Paper, text: &str, end: &str, depth: usize) -> Result<(), Trouble> {
    if text.is_empty() {
        return Ok(()); // two semicolons
    }
    made.line(depth)?;
    match text.split_once(':').filter(|_| !text.starts_with('@')) {
        Some((name, value)) if !name.contains(['"', '\'', '(', '/']) => {
            made.add(name.trim_end());
            made.add(":");
            if !value.trim().is_empty() {
                made.add(" ");
                made.add(value.trim_start());
            }
        }
        _ => made.add(text),
    }
    made.add(end);
    Ok(())
}

#[cfg(test)]
#[path = "pretty_tests.rs"]
mod tests;
