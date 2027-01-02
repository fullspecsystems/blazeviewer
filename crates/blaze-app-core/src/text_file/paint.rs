//! The colours of program code. The plain text is on the screen first, and these come a moment later.
//!
//! What colour a word has can depend on everything above it, such as a comment that began a hundred lines ago. So lines are read from
//! the file's beginning on, and every so often what's known there is kept, to go on from. A file that's too large for that has no
//! colours, and neither has a line that's too long. Nothing is guessed from the middle of a file.
//!
//! JSON is another matter: nothing in it goes on to the next line, and a line says by itself what it's in. So each can be painted without the others, and a file of any
//! size has its colours (the owner and Giz, 2027-01-01).

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use blaze_tags::ReadAt;
use syntect::highlighting::{Color, FontStyle, HighlightIterator, HighlightState, Highlighter};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference};

use super::encoding::Encoding;
use super::grammar;
use super::rows::Rows;
use super::shown::drawn_along;
use super::theme;

/// A larger file stays as it is. Reading this much takes a few seconds.
pub const MOST: u64 = 4 << 20;
/// So does a longer line. In programs that somebody wrote there are none.
const LONGEST: u64 = 4096;
/// From one place where everything is kept to the next.
const LINES: usize = 64;
/// A grammar that takes longer for a single line gets lost in it. Then there are no colours, rather than a fan that goes on and on. The
/// first line takes the longest, as a language's patterns are made ready only then: on a busy computer that was more than 200 ms.
const LINE_MAY_TAKE: Duration = Duration::from_secs(2);

/// Part of a row with a colour of its own, as bytes of its shown text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from: u32,
    pub to: u32,
    /// 0xRRGGBBAA
    pub colour: u32,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
}

/// A row by its place in the file, and its colours. No colours: all of it has the page's own.
pub type Painted = (u64, Vec<Span>);

/// All that's known at a line's beginning. It doesn't depend on the theme.
#[derive(Clone)]
struct Mark {
    at: u64,
    parse: ParseState,
    scopes: ScopeStack,
}

pub struct Painter {
    marks: Vec<Mark>,
    /// The grammar got lost in this file.
    lost: bool,
    /// For JSON: a line is painted by itself, if the file is too large to be read from its beginning.
    by_line: Option<ParseState>,
}

/// Whether the lines of a file with this grammar can be painted one by one.
pub fn goes_by_line(grammar: &SyntaxReference) -> bool {
    grammar.name == "JSON"
}

/// Something that a line of JSON could stand after, all in one line. Which brackets are open there is in the line: those that it closes, and whether it has keys. What
/// it doesn't say makes no difference for a colour.
fn before_json(line: &str) -> String {
    // From the innermost bracket that was open before the line. `None`: nobody knows yet whether it's one with keys.
    let (mut open, mut depth) = (vec![None], 0);
    let mut signs = line.char_indices();
    while let Some((at, sign)) = signs.next() {
        match sign {
            '"' => {
                let mut end = at;
                while let Some((at, sign)) = signs.next() {
                    end = at;
                    match sign {
                        '\\' => _ = signs.next(),
                        '"' => break,
                        _ => {}
                    }
                }
                let key = line[end..]
                    .trim_start_matches('"')
                    .trim_start()
                    .starts_with(':');
                if key && depth == 0 {
                    open.last_mut().unwrap().get_or_insert('{');
                }
            }
            '{' | '[' => depth += 1,
            '}' | ']' if depth > 0 => depth -= 1,
            '}' | ']' => {
                *open.last_mut().unwrap() = Some(if sign == '}' { '{' } else { '[' });
                open.push(None);
            }
            _ => {}
        }
    }
    let mut before = String::new();
    for (n, sign) in open.iter().enumerate().rev() {
        let sign = sign.unwrap_or('[');
        before.push(sign);
        if sign == '{' && n > 0 {
            before.push_str("\"\":");
        }
    }
    before
}

fn rgba(c: Color) -> u32 {
    u32::from_be_bytes([c.r, c.g, c.b, c.a])
}

/// Code in a page, with its colours for a light page and for a dark one, and whether it's bold or italic.
pub type Snippet<'c> = Vec<(&'c str, [u32; 2], bool, bool)>;

/// The colours of a few lines of code. `None` if there are more than a few, or the grammar gets lost.
pub fn snippet<'c>(grammar: &SyntaxReference, code: &'c str) -> Option<Snippet<'c>> {
    const SHORT: usize = 64 << 10;
    if code.len() > SHORT || code.lines().any(|l| l.len() as u64 > LONGEST) {
        return None;
    }
    let lighters = [false, true].map(|dark| Highlighter::new(theme::of(dark)));
    let mut states = [0, 1].map(|n| HighlightState::new(&lighters[n], ScopeStack::new()));
    let (mut parse, mut painted) = (ParseState::new(grammar), Vec::new());
    let began = Instant::now();
    for line in code.split_inclusive('\n') {
        if began.elapsed() > LINE_MAY_TAKE {
            return None;
        }
        // The grammars want to see the end of a line.
        let whole = format!("{}\n", line.trim_end_matches('\n'));
        let signs = parse.parse_line(&whole, grammar::all()).ok()?;
        let [light, dark] = &mut states;
        let light = HighlightIterator::new(light, &signs, &whole, &lighters[0]);
        let dark = HighlightIterator::new(dark, &signs, &whole, &lighters[1]);
        let mut at = 0;
        for ((a, text), (b, _)) in light.zip(dark) {
            let to = (at + text.len()).min(line.len());
            let style = a.font_style;
            let bold = style.contains(FontStyle::BOLD);
            let italic = style.contains(FontStyle::ITALIC);
            if at < to {
                painted.push((
                    &line[at..to],
                    [rgba(a.foreground), rgba(b.foreground)],
                    bold,
                    italic,
                ));
            }
            at = to;
        }
    }
    Some(painted)
}

impl Painter {
    pub fn new(grammar: &SyntaxReference, first: u64) -> Self {
        let start = Mark {
            at: first,
            parse: ParseState::new(grammar),
            scopes: ScopeStack::new(),
        };
        Painter {
            by_line: goes_by_line(grammar).then(|| start.parse.clone()),
            marks: vec![start],
            lost: false,
        }
    }

    /// The colours of the rows from `from` to `to`. An interrupted job keeps what it has found out on the way. `None`: this file has none.
    pub fn paint(
        &mut self,
        rows: &mut Rows<'_, impl ReadAt>,
        encoding: Encoding,
        (from, to): (u64, u64),
        dark: bool,
        off: &AtomicBool,
    ) -> io::Result<Option<Vec<Painted>>> {
        let mut painted = Vec::new();
        if self.lost {
            return Ok(None);
        }
        if rows.len() > MOST {
            let Some(json) = self.by_line.clone() else {
                return Ok(None);
            };
            return self.paint_by_line(&json, rows, encoding, (from, to), dark, off);
        }
        let highlighter = Highlighter::new(theme::of(dark));
        let near = self.marks.partition_point(|m| m.at <= from).max(1) - 1;
        let Mark {
            at,
            mut parse,
            scopes,
        } = self.marks[near].clone();
        let mut state = HighlightState::new(&highlighter, scopes);
        let Some(mut row) = rows.row_at(at)? else {
            return Ok(Some(painted));
        };
        let mut lines = 0;
        while row.start < to {
            if off.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let last = self.marks[self.marks.len() - 1].at;
            if lines == LINES {
                lines = 0;
                if row.start > last {
                    let (parse, scopes) = (parse.clone(), state.path.clone());
                    self.marks.push(Mark {
                        at: row.start,
                        parse,
                        scopes,
                    });
                }
            }
            lines += 1;
            let whole = row.begins && row.ends && row.text_end - row.start <= LONGEST;
            if whole {
                let bytes = rows.text(row)?;
                let mut text = encoding.decode(&bytes);
                let long = text.len();
                text.push('\n');
                let begun = Instant::now();
                let ops = parse.parse_line(&text, grammar::all());
                let Some(ops) = ops.ok().filter(|_| begun.elapsed() < LINE_MAY_TAKE) else {
                    self.lost = true;
                    return Ok(None);
                };
                let parts = HighlightIterator::new(&mut state, &ops, &text, &highlighter);
                if row.start >= from {
                    let mut at = 0;
                    let parts = parts.map(|(style, part)| {
                        at += part.len();
                        (at.min(long), style)
                    });
                    painted.push((row.start, spans(encoding, &bytes, parts.collect(), dark)));
                } else {
                    parts.for_each(drop);
                }
            } else if row.start >= from {
                painted.push((row.start, Vec::new()));
            }
            let Some(next) = rows.next(row)? else { break };
            row = next;
        }
        Ok(Some(painted))
    }

    fn paint_by_line(
        &mut self,
        json: &ParseState,
        rows: &mut Rows<'_, impl ReadAt>,
        encoding: Encoding,
        (from, to): (u64, u64),
        dark: bool,
        off: &AtomicBool,
    ) -> io::Result<Option<Vec<Painted>>> {
        let highlighter = Highlighter::new(theme::of(dark));
        let (mut painted, mut next) = (Vec::new(), rows.row_at(from)?);
        while let Some(row) = next.filter(|row| row.start < to) {
            if off.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let whole = row.begins && row.ends && row.text_end - row.start <= LONGEST;
            let mut colours = Vec::new();
            if whole {
                let bytes = rows.text(row)?;
                let text = encoding.decode(&bytes);
                let (mut parse, begun) = (json.clone(), Instant::now());
                let mut state = HighlightState::new(&highlighter, ScopeStack::new());
                let mut parts = Vec::new();
                for line in [before_json(&text) + "\n", format!("{text}\n")] {
                    let ops = parse.parse_line(&line, grammar::all());
                    let Some(ops) = ops.ok().filter(|_| begun.elapsed() < LINE_MAY_TAKE) else {
                        self.lost = true;
                        return Ok(None);
                    };
                    let mut at = 0;
                    let each = HighlightIterator::new(&mut state, &ops, &line, &highlighter);
                    let each = each.map(|(style, part)| {
                        at += part.len();
                        (at.min(text.len()), style)
                    });
                    parts = each.collect(); // those of the second are the line's
                }
                colours = spans(encoding, &bytes, parts, dark);
            }
            if row.start >= from {
                painted.push((row.start, colours));
            }
            next = rows.next(row)?;
        }
        Ok(Some(painted))
    }
}

/// `parts`: where each part of the plain text ends, and how it looks.
fn spans(
    encoding: Encoding,
    bytes: &[u8],
    parts: Vec<(usize, syntect::highlighting::Style)>,
    dark: bool,
) -> Vec<Span> {
    let ends: Vec<usize> = parts.iter().map(|(end, _)| *end).collect();
    let drawn = drawn_along(encoding, bytes, &ends);
    let own = theme::page(dark).foreground;
    let mut spans: Vec<Span> = Vec::new();
    let mut from = 0;
    for ((_, style), to) in parts.iter().zip(drawn) {
        let c = style.foreground;
        let span = Span {
            from,
            to,
            colour: rgba(c),
            bold: style.font_style.contains(FontStyle::BOLD),
            italic: style.font_style.contains(FontStyle::ITALIC),
            underlined: style.font_style.contains(FontStyle::UNDERLINE),
        };
        from = to;
        let plain = span.colour == own && !(span.bold || span.italic || span.underlined);
        if span.to == span.from || plain {
            continue;
        }
        let same = |a: &Span| {
            a.to == span.from
                && (a.colour, a.bold, a.italic, a.underlined)
                    == (span.colour, span.bold, span.italic, span.underlined)
        };
        match spans.last_mut() {
            Some(before) if same(before) => before.to = span.to,
            _ => spans.push(span),
        }
    }
    spans
}

#[cfg(test)]
#[path = "paint_tests.rs"]
mod tests;
