//! Looking for a regular expression in a file of any size (task #454), with the same engine and the same signs as Advanced Rename. That engine reads a text once for
//! each thing it looks for and never goes back, so no expression can make it run away.
//!
//! What's found stays within its line. In a very long line it also has an end: an expression sees at least [`FAR`] bytes after where it begins, and never more than
//! twice that. The places where it stops looking are fixed in the file, so it finds the same wherever somebody began to look.

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use blaze_tags::ReadAt;

use super::encoding::Encoding;
use super::find::{lock, Finding, MOST};
use super::rows::{Blocks, Rows};

/// So far does an expression see in a line that has no end.
pub const FAR: usize = 4096;

/// How somebody looks for something. Both are off at first, and stay as they are until Blaze closes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct How {
    /// Large and small letters aren't the same.
    pub capitals: bool,
    /// It's a regular expression.
    pub pattern: bool,
}

/// What's wrong with an expression that somebody is still typing. `None`: it can be looked for.
pub fn whats_wrong(what: &str, how: How) -> Option<&'static str> {
    (how.pattern && of_text(what, how).is_none()).then(|| crate::rename_signs::whats_wrong(what))
}

/// For text that's here already, such as a Markdown page, or a line in an older encoding.
pub fn of_text(what: &str, how: How) -> Option<regex::Regex> {
    let what = match how.pattern {
        true => what.to_string(),
        false => regex::escape(what),
    };
    let made = regex::RegexBuilder::new(&what)
        .case_insensitive(!how.capitals)
        .multi_line(true)
        .crlf(true)
        .build();
    made.ok()
}

/// For a file in UTF-8, in its own bytes.
pub(super) fn of_bytes(what: &str, how: How) -> Option<regex::bytes::Regex> {
    let made = regex::bytes::RegexBuilder::new(what)
        .case_insensitive(!how.capitals)
        .multi_line(true)
        .crlf(true)
        .build();
    made.ok()
}

/// The next place in `part` from `from` on. `part` begins at `at` in the file. `line`: where the line ends that somebody has come to, for the next time. Looked for
/// each time anew, a line of a megabyte with a place in every other letter would take minutes.
pub(super) fn next(
    pattern: &regex::bytes::Regex,
    part: &[u8],
    at: u64,
    mut from: usize,
    line: &mut Option<usize>,
) -> Option<Range<usize>> {
    while from < part.len() {
        let ends = match line.filter(|end| from <= *end) {
            Some(end) => end,
            None => {
                let end = part[from..].iter().position(|b| *b == b'\n');
                end.map_or(part.len(), |n| from + n)
            }
        };
        *line = Some(ends);
        let far = FAR as u64;
        let begins = at + from as u64;
        // The next place where nothing may begin any more that only sees this far.
        let edge = ((begins / far + 1) * far - at) as usize;
        let sees = (edge + FAR).min(ends);
        let found = pattern.find_at(&part[..sees], from);
        match found {
            Some(m) if m.start() >= edge && edge < ends => from = edge, // it may see more than this
            Some(m) if m.is_empty() => from = m.end() + 1,
            Some(m) => return Some(m.range()),
            None if sees < ends => from = edge,
            None => from = ends + 1,
        }
    }
    None
}

/// The places in a text that's here already, and no more than so many.
pub fn places(text: &str, what: &str, how: How, most: usize) -> Vec<Range<usize>> {
    let Some(pattern) = of_text(what, how).filter(|_| !what.is_empty()) else {
        return Vec::new();
    };
    let (mut all, mut line) = (Vec::new(), 0);
    for part in text.split_inclusive('\n') {
        let words = part.trim_end_matches(['\n', '\r']);
        let found = pattern.find_iter(words).filter(|m| !m.is_empty());
        all.extend(
            found
                .map(|m| line + m.start()..line + m.end())
                .take(most - all.len()),
        );
        if all.len() >= most {
            break;
        }
        line += part.len();
    }
    all
}

/// In another encoding than UTF-8: line by line, each as it's shown. Older files are small, and reading them twice takes no time.
pub(super) fn find_in_lines(
    file: &mut impl ReadAt,
    (encoding, pattern): (Encoding, &regex::Regex),
    (first, start): (u64, u64),
    found: &Finding,
    off: &AtomicBool,
) -> io::Result<()> {
    let mut blocks = Blocks::default();
    let Some(mut rows) = Rows::new(file, &mut blocks, encoding.unit(), first) else {
        lock(found).done = true;
        return Ok(());
    };
    for after in [true, false] {
        let mut row = rows.row_at(if after { start } else { first })?;
        while let Some(here) = row.filter(|r| after || r.start < start) {
            if off.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let bytes = rows.text(here)?;
            // The line as it's shown, and for each of its letters where it is in the file.
            let (mut text, mut from) = (String::with_capacity(bytes.len()), Vec::new());
            encoding.each(&bytes, |at, _, sign| {
                from.push((text.len(), at));
                text.push_str(sign);
            });
            from.push((text.len(), bytes.len()));
            let of = |at: usize| {
                let n = from.partition_point(|f| f.0 < at);
                here.start + from[n.min(from.len() - 1)].1 as u64
            };
            let all = pattern.find_iter(&text).filter(|m| !m.is_empty());
            let all = all.map(|m| (of(m.start()), of(m.end())));
            let all: Vec<_> = all.filter(|p| (p.0 >= start) == after).collect();
            let mut found = lock(found);
            match after {
                true => found.after.extend(all),
                false => found.before.extend(all),
            }
            found.covered += here.end - here.start;
            if found.len() > MOST {
                (found.more, found.done) = (true, true);
                return Ok(());
            }
            drop(found);
            row = rows.next(here)?;
        }
    }
    lock(found).done = true;
    Ok(())
}

#[cfg(test)]
#[path = "pattern_tests.rs"]
mod tests;
