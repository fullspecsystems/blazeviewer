//! The colours of program code. The plain text is on the screen first, and these come a moment later.
//!
//! What colour a word has can depend on everything above it, such as a comment that began a hundred lines ago. So lines are read from
//! the file's beginning on, and every so often what's known there is kept, to go on from. A file that's too large for that has no
//! colours, and neither has a line that's too long. Nothing is guessed from the middle of a file.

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
        if self.lost || rows.len() > MOST {
            return Ok(None);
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
