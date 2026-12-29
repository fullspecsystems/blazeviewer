//! A pattern as the pieces that a dialog shows: fields as capsules, and the text between them. Whatever has no capsule of its own stays one piece of
//! text, so joined again it's the same pattern, letter for letter.

use crate::parse;

/// What to do about a file that doesn't have this field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Missing {
    /// `[%year% - ]`: it's left out, with the text up to the next piece.
    #[default]
    WithText,
    /// `[%city%]`: only the field itself.
    LeaveOut,
    /// `%title%`: the file keeps its name.
    Stay,
    /// `$if2(%title%,%name%)`: the name it has now, in its place.
    Name,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Field {
        id: String,
        /// `$num(%track%,2)` for 2 and more, and 0 for the number as it is.
        digits: u8,
        missing: Missing,
    },
    /// Something that only the text can say, such as `$upper(%city%)`.
    Raw(String),
}

/// The pattern that these make.
pub fn join(pieces: &[Piece]) -> String {
    let mut all = String::new();
    let mut open = false;
    for (n, piece) in pieces.iter().enumerate() {
        let is_text = matches!(piece, Piece::Text(_));
        if open && !is_text {
            all.push(']');
            open = false;
        }
        match piece {
            Piece::Text(text) | Piece::Raw(text) => all += text,
            Piece::Field {
                id,
                digits,
                missing,
            } => {
                let field = match digits {
                    0 | 1 => format!("%{id}%"),
                    n => format!("$num(%{id}%,{n})"),
                };
                match missing {
                    Missing::Stay => all += &field,
                    Missing::Name => all += &format!("$if2({field},%name%)"),
                    Missing::LeaveOut => all += &format!("[{field}]"),
                    Missing::WithText => {
                        all.push('[');
                        all += &field;
                        open = true;
                    }
                }
            }
        }
        if open && is_text && !matches!(pieces.get(n + 1), Some(Piece::Text(_))) {
            all.push(']');
            open = false;
        }
    }
    if open {
        all.push(']');
    }
    all
}

/// The pieces of what somebody has typed. What's no pattern yet is one piece of text.
pub fn pieces(text: &str) -> Vec<Piece> {
    if text.is_empty() {
        return Vec::new();
    }
    if parse(text).is_err() {
        return vec![Piece::Text(text.into())];
    }
    let parts = parts(text);
    let mut all: Vec<Piece> = Vec::new();
    for (n, part) in parts.iter().enumerate() {
        let before_text = parts
            .get(n + 1)
            .is_some_and(|p| !p.starts_with(['%', '$', '[']));
        match capsule(part) {
            // `[%year% ]x`: the x stays without a year, and as capsules nobody could see that.
            Some(own) if own.len() > 1 && before_text => all.push(Piece::Raw(part.to_string())),
            Some(own) => all.extend(own),
            None if part.starts_with(['%', '$', '[']) => all.push(Piece::Raw(part.to_string())),
            None => all.push(Piece::Text(part.to_string())),
        }
    }
    match join(&all) == text {
        true => all,
        false => vec![Piece::Raw(text.into())],
    }
}

/// The parts next to each other: a field, a function with its brackets, something in `[ ]`, or the text between those. For text that's a pattern.
fn parts(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut all, mut from, mut at) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        let end = match bytes[at] {
            b'\'' => {
                at = quote_ends(bytes, at);
                continue;
            }
            b'%' => field_ends(bytes, at),
            b'[' => ends(bytes, at + 1, b'[', b']'),
            b'$' => call_ends(bytes, at),
            _ => {
                at += 1;
                continue;
            }
        };
        if from < at {
            all.push(&text[from..at]);
        }
        all.push(&text[at..end]);
        (from, at) = (end, end);
    }
    if from < bytes.len() {
        all.push(&text[from..]);
    }
    all
}

/// After `'%'`, or after a `'` that's only itself.
fn quote_ends(bytes: &[u8], at: usize) -> usize {
    let mut to = at + 1;
    // One sign, of any number of bytes.
    if to < bytes.len() {
        to += 1;
        while to < bytes.len() && bytes[to] & 0xc0 == 0x80 {
            to += 1;
        }
    }
    match bytes.get(to) {
        Some(b'\'') => to + 1,
        _ => at + 1,
    }
}

fn field_ends(bytes: &[u8], at: usize) -> usize {
    let end = bytes[at + 1..].iter().position(|&b| b == b'%');
    end.map_or(bytes.len(), |n| at + n + 2)
}

/// After the bracket that belongs to the one before `at`.
fn ends(bytes: &[u8], mut at: usize, open: u8, close: u8) -> usize {
    let mut deep = 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\'' => {
                at = quote_ends(bytes, at);
                continue;
            }
            b'%' => {
                at = field_ends(bytes, at);
                continue;
            }
            b if b == close => deep -= 1,
            b if b == open => deep += 1,
            _ => {}
        }
        at += 1;
        if deep == 0 {
            break;
        }
    }
    at
}

fn call_ends(bytes: &[u8], at: usize) -> usize {
    let mut to = at + 1;
    if bytes.get(to) == Some(&b'{') {
        let end = bytes[to..].iter().position(|&b| b == b'}');
        return end.map_or(bytes.len(), |n| to + n + 1);
    }
    while bytes.get(to).is_some_and(u8::is_ascii_alphanumeric) {
        to += 1;
    }
    match bytes.get(to) {
        Some(b'(') => ends(bytes, to + 1, b'(', b')'),
        _ => to,
    }
}

/// `%track%` or `$num(%track%,2)`: the id and the digits.
fn field(text: &str) -> Option<(String, u8)> {
    let id = |t: &str| {
        let id = t.strip_prefix('%')?.strip_suffix('%')?;
        (!id.is_empty() && !id.contains('%')).then(|| id.to_string())
    };
    if let Some(id) = id(text) {
        return Some((id, 0));
    }
    let (field, digits) = text
        .strip_prefix("$num(")?
        .strip_suffix(')')?
        .rsplit_once(',')?;
    let digits = digits.parse().ok().filter(|n| (2..=9).contains(n))?;
    Some((id(field)?, digits))
}

/// A part that's a capsule, with the text that goes with it.
fn capsule(part: &str) -> Option<Vec<Piece>> {
    let one = |(id, digits), missing| Piece::Field {
        id,
        digits,
        missing,
    };
    if let Some(field) = field(part) {
        return Some(vec![one(field, Missing::Stay)]);
    }
    if let Some(inside) = part
        .strip_prefix("$if2(")
        .and_then(|p| p.strip_suffix(",%name%)"))
    {
        return Some(vec![one(field(inside)?, Missing::Name)]);
    }
    let inside = part.strip_prefix('[')?.strip_suffix(']')?;
    match parts(inside)[..] {
        [own] => Some(vec![one(field(own)?, Missing::LeaveOut)]),
        [own, text] if !text.starts_with(['%', '$', '[']) => Some(vec![
            one(field(own)?, Missing::WithText),
            Piece::Text(text.into()),
        ]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn show(text: &str) -> String {
        let one = |p: &Piece| match p {
            Piece::Text(t) => format!("\"{t}\""),
            Piece::Raw(t) => format!("<{t}>"),
            Piece::Field {
                id,
                digits,
                missing,
            } => {
                let digits = if *digits > 0 {
                    digits.to_string()
                } else {
                    String::new()
                };
                let sign = match missing {
                    Missing::WithText => "?",
                    Missing::LeaveOut => "??",
                    Missing::Stay => "",
                    Missing::Name => "|name",
                };
                format!("{id}{digits}{sign}")
            }
        };
        pieces(text).iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_pattern_is_shown_as_capsules() {
        for (text, is) in [
            (
                "%artist%/[%year% - ][%album%/][%disc%-][$num(%track%,2) ]%title%",
                "artist \"/\" year? \" - \" album? \"/\" disc? \"-\" track2? \" \" title",
            ),
            (
                "[$num(%track%,2) ]$if2(%title%,%name%)",
                "track2? \" \" title|name",
            ),
            ("$if2($num(%track%,3),%name%)[%year%]", "track3|name year??"),
            (
                "%year%/$upper(%month name%)[ %city%]/x",
                "year \"/\" <$upper(%month name%)> <[ %city%]> \"/x\"",
            ),
            // The x is there without a year.
            ("[%year% ]x", "<[%year% ]> \"x\""),
            ("[%year%]%title%", "year?? title"),
            ("a [%city%]/x", "\"a \" city?? \"/x\""),
            ("100'%' '['%a%']'", "\"100'%' '['\" a \"']'\""),
            (
                "$1-${12}$replace(%title%,'(', )",
                "<$1> \"-\" <${12}> <$replace(%title%,'(', )>",
            ),
            ("[%a%[%b%]]", "<[%a%[%b%]]>"),
            ("a [%title", "\"a [%title\""),
            ("it's %title%'s", "\"it's \" title \"'s\""),
            ("", ""),
        ] {
            assert_eq!(show(text), is, "{text}");
            assert_eq!(join(&pieces(text)), text);
        }
    }

    /// As somebody puts them together.
    #[test]
    fn capsules_make_a_pattern() {
        let field = |id: &str, digits, missing| Piece::Field {
            id: id.into(),
            digits,
            missing,
        };
        let text = |t: &str| Piece::Text(t.into());
        let all = [
            field("year", 0, Missing::WithText),
            text(" - "),
            field("album", 0, Missing::LeaveOut),
            text("/"),
            field("track", 2, Missing::WithText),
            text(" "),
            text("x"),
            field("title", 0, Missing::Name),
            // Nothing has been typed after it yet.
            field("disc", 0, Missing::WithText),
        ];
        assert_eq!(
            join(&all),
            "[%year% - ][%album%]/[$num(%track%,2) x]$if2(%title%,%name%)[%disc%]"
        );
    }

    proptest! {
        /// Whatever is typed: the same comes back.
        #[test]
        fn nothing_is_lost(text in r#"(%(title|year|a b)%|\[|\]|/|'|'%'|\$num\(%track%,2\)|\$if2\(%title%,%name%\)|\$(upper|left)\(|[(),$1{} .:a-c2é山]|%){0,16}"#) {
            prop_assert_eq!(join(&pieces(&text)), text);
        }
    }
}
