//! What the signs in Find and Replace with mean, to colour them while somebody types (task #381, the owner, 2026-12-29: "it'd be cool if we could syntax
//! highlight regex like regexpal does"). A ( ) has the colour of its number, and so have the `$1` that puts it back and the letters that it finds in the list.
//!
//! It goes sign by sign and never fails, because most of the time what's typed isn't finished.

use std::ops::Range;

use crate::rename_many::FIELDS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// `%title%`
    Field,
    /// A folder begins: `/`, or `\`.
    Folder,
    /// `\d`, `\.`: a backslash and what goes with it.
    Escape,
    /// One of several: `[a-z]`, `.`
    OneOf,
    /// How often: `*`, `+`, `?`, `{2,3}`. In plain text a `*` is any text.
    Often,
    /// `^`, `$` and `|`.
    Place,
    /// The so-many-th ( ), or what it found. 0 is one that finds nothing by itself: `(?: )`.
    Group(usize),
    /// `$upper(` and the like, and `[ ]` in a pattern.
    Function,
    /// A ( or ) that has no other one, or a number that Find has no ( ) for.
    Wrong,
}

pub type Signs = Vec<(Range<usize>, Sign)>;

/// Find. As an expression, or plain text.
pub fn find(text: &str, regex: bool) -> Signs {
    let mut signs = Signs::new();
    let mut open: Vec<(usize, usize)> = Vec::new(); // where in `signs`, and which number
    let (mut at, mut groups) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let end = at + c.len_utf8();
        let (to, sign) = match c {
            '%' => match field(rest) {
                Some(len) => (at + len, Some(Sign::Field)),
                None => (end, None),
            },
            '*' if !regex => (end, Some(Sign::Often)),
            _ if !regex => (end, None),
            '\\' => (at + escape(rest), Some(Sign::Escape)),
            '[' => (at + class(rest), Some(Sign::OneOf)),
            '.' => (end, Some(Sign::OneOf)),
            '*' | '+' | '?' => (end, Some(Sign::Often)),
            '{' => match repeat(rest) {
                Some(len) => (at + len, Some(Sign::Often)),
                None => (end, None),
            },
            '^' | '$' | '|' => (end, Some(Sign::Place)),
            '(' => {
                let (len, counts) = opens(rest);
                groups += usize::from(counts);
                let number = if counts { groups } else { 0 };
                open.push((signs.len(), number));
                (at + len, Some(Sign::Wrong)) // until it's closed
            }
            ')' => match open.pop() {
                Some((which, number)) => {
                    signs[which].1 = Sign::Group(number);
                    (end, Some(Sign::Group(number)))
                }
                None => (end, Some(Sign::Wrong)),
            },
            _ => (end, None),
        };
        signs.extend(sign.map(|s| (at..to, s)));
        at = to;
    }
    signs
}

/// How many ( ) Find has whose finds can be put back.
pub fn groups(find_: &str) -> usize {
    let numbers = find(find_, true).into_iter().map(|(_, sign)| match sign {
        Sign::Group(n) => n,
        _ => 0,
    });
    numbers.max().unwrap_or(0)
}

/// Replace with, or a whole pattern. `groups`: how many ( ) there are to put back, and `None` where there's no expression. `stars`: how many `*`.
pub fn with(text: &str, groups: Option<usize>, stars: usize) -> Signs {
    let mut signs = Signs::new();
    let (mut at, mut left) = (0, stars);
    let put_back = |n: usize| match groups {
        Some(has) if n <= has => Sign::Group(n),
        _ => Sign::Wrong,
    };
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let end = at + c.len_utf8();
        let digit = || rest[c.len_utf8()..].chars().next()?.to_digit(10);
        let (to, sign) = match c {
            '\'' => (at + quote(rest), None),
            '%' => match field(rest) {
                Some(len) => (at + len, Some(Sign::Field)),
                None => (end, None),
            },
            '*' if left > 0 => {
                left -= 1;
                (end, Some(Sign::Often))
            }
            '$' => match dollar(rest) {
                Some((len, Some(n))) => (at + len, Some(put_back(n))),
                Some((len, None)) => (at + len, Some(Sign::Function)),
                None => (end, None),
            },
            '\\' => match digit().filter(|n| *n > 0 && groups.is_some()) {
                Some(n) => (end + 1, Some(put_back(n as usize))),
                None => (end, Some(Sign::Folder)),
            },
            '/' => (end, Some(Sign::Folder)),
            '[' | ']' => (end, Some(Sign::Function)),
            _ => (end, None),
        };
        signs.extend(sign.map(|s| (at..to, s)));
        at = to;
    }
    signs
}

fn field(rest: &str) -> Option<usize> {
    let inside = rest[1..].split_once('%')?.0;
    let known = FIELDS.contains(&inside.trim().to_lowercase().as_str());
    known.then_some(inside.len() + 2)
}

/// `\d`, `\p{Greek}`, `\x{e9}`.
fn escape(rest: &str) -> usize {
    let Some(next) = rest[1..].chars().next() else {
        return 1;
    };
    let len = 1 + next.len_utf8();
    let more = matches!(next, 'p' | 'P' | 'x' | 'u' | 'U') && rest[len..].starts_with('{');
    match more.then(|| rest[len..].find('}')).flatten() {
        Some(end) => len + end + 1,
        None => len,
    }
}

/// `[^a-z\]]`, or as far as there is of it.
fn class(rest: &str) -> usize {
    let mut signs = rest.char_indices().skip(1).peekable();
    signs.next_if(|(_, c)| *c == '^');
    signs.next_if(|(_, c)| *c == ']'); // right at the beginning it's a sign like any other
    let mut deep = 1;
    while let Some((at, c)) = signs.next() {
        match c {
            '\\' => _ = signs.next(),
            '[' => deep += 1, // [[:alpha:]]
            ']' => {
                deep -= 1;
                if deep == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    rest.len()
}

fn repeat(rest: &str) -> Option<usize> {
    let inside = rest[1..].split_once('}')?.0;
    let fine = !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit() || c == ',');
    fine.then_some(inside.len() + 2)
}

/// `(`, `(?:`, `(?<name>`, or `(?i)`, which has its own end. And whether what it finds counts.
fn opens(rest: &str) -> (usize, bool) {
    let Some(more) = rest.strip_prefix("(?") else {
        return (1, true);
    };
    let name = more.strip_prefix("P<").or_else(|| more.strip_prefix('<'));
    if let Some((name_, _)) = name.and_then(|n| n.split_once('>')) {
        let begins = rest.len() - name.unwrap_or_default().len();
        return (begins + name_.len() + 1, true);
    }
    let flags = more
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || *c == '-');
    let len = 2 + flags.count();
    (len + usize::from(rest[len..].starts_with(':')), false)
}

/// `'%'` is that sign itself.
fn quote(rest: &str) -> usize {
    match rest[1..].find('\'') {
        Some(end) => end + 2,
        None => 1,
    }
}

/// `$1`, `${12}`, or `$upper(`, with its number.
fn dollar(rest: &str) -> Option<(usize, Option<usize>)> {
    let more = &rest[1..];
    if let Some(digit) = more.chars().next()?.to_digit(10) {
        return Some((2, Some(digit as usize)));
    }
    if let Some((number, _)) = more.strip_prefix('{').and_then(|m| m.split_once('}')) {
        return Some((number.len() + 3, Some(number.parse().ok()?)));
    }
    let name = more.chars().take_while(char::is_ascii_alphanumeric).count();
    (name > 0 && more[name..].starts_with('(')).then_some((name + 2, None))
}

/// The signs that most people need, for the "?" beside Find: what to put in, and what it means. Nobody should have to look for them elsewhere (the owner:
/// "required me to do a google search every time I used it").
pub const COMMON: [(&str, &str); 14] = [
    (".", "Any one character"),
    (".*", "Any text, or none"),
    (r"\d", "A digit"),
    (r"\d+", "A number, however long"),
    (r"\w", "A letter, a digit, or _"),
    (r"\s", "A space"),
    (r"\.", r"The dot itself. The same with \( and other signs"),
    ("[abc]", "One of these. [a-z] is one of a to z"),
    ("[^abc]", "Any one but these"),
    ("a?", "An a, or none"),
    ("^", "The beginning of the name"),
    ("$", "The end of the name"),
    ("a|b", "This or that"),
    (
        "( )",
        "Keeps what's found: $1 in Replace with puts it back, $2 the second one",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn shown<'a>(text: &'a str, signs: &Signs) -> Vec<(&'a str, Sign)> {
        signs
            .iter()
            .map(|(at, s)| (&text[at.clone()], *s))
            .collect()
    }

    #[test]
    fn an_expression_has_its_colours() {
        use Sign::*;
        let text = r"(\w*).*?(?:-|_)(?<n>\d{2,})[^\]a-z]+$";
        assert_eq!(
            shown(text, &find(text, true)),
            [
                ("(", Group(1)),
                (r"\w", Escape),
                ("*", Often),
                (")", Group(1)),
                (".", OneOf),
                ("*", Often),
                ("?", Often),
                ("(?:", Group(0)),
                ("|", Place),
                (")", Group(0)),
                ("(?<n>", Group(2)),
                (r"\d", Escape),
                ("{2,}", Often),
                (")", Group(2)),
                (r"[^\]a-z]", OneOf),
                ("+", Often),
                ("$", Place),
            ]
        );
        assert_eq!(groups(text), 2);
        // In the middle of typing it.
        assert_eq!(shown("(a", &find("(a", true)), [("(", Wrong)]);
        assert_eq!(shown("a)", &find("a)", true)), [(")", Wrong)]);
        assert_eq!(shown(r"é\", &find(r"é\", true)), [(r"\", Escape)]);
        assert_eq!(shown("[a", &find("[a", true)), [("[a", OneOf)]);
        // Plain text has only its star and its fields.
        let text = "IMG_*(.) %Artist% 5%";
        assert_eq!(
            shown(text, &find(text, false)),
            [("*", Often), ("%Artist%", Field)]
        );
    }

    #[test]
    fn what_goes_in_has_the_same_colours() {
        use Sign::*;
        let text = r"folder/$1-${2}\1\x$3 $upper(%title%)['%'%x%]";
        assert_eq!(
            shown(text, &with(text, Some(2), 0)),
            [
                ("/", Folder),
                ("$1", Group(1)),
                ("${2}", Group(2)),
                (r"\1", Group(1)),
                (r"\", Folder),
                ("$3", Wrong),
                ("$upper(", Function),
                ("%title%", Field),
                ("[", Function),
                ("]", Function),
            ]
        );
        assert_eq!(shown(r"\2026", &with(r"\2026", None, 0)), [(r"\", Folder)]);
        assert_eq!(shown("**", &with("**", None, 1)), [("*", Often)]);
    }

    /// Each sign for the "?" is a whole expression, and has a colour.
    #[test]
    fn the_common_ones_work() {
        for (sign, meaning) in COMMON {
            assert!(regex::Regex::new(sign).is_ok(), "{sign}");
            assert!(!find(sign, true).is_empty() || sign == "a|b", "{sign}");
            assert!(
                !meaning.ends_with('.') && !meaning.contains('—'),
                "{meaning}"
            );
        }
    }

    proptest! {
        #[test]
        fn anything_can_be_typed(text in "[(){}\\[\\]\\\\$%'?*+.|^:<>P0-9a-cé/ -]{0,24}") {
            for signs in [find(&text, true), find(&text, false), with(&text, Some(1), 1), with(&text, None, 0)] {
                let mut end = 0;
                for (at, _) in signs {
                    prop_assert!(at.start >= end && at.end > at.start && text.get(at.clone()).is_some(), "{:?}", at);
                    end = at.end;
                }
            }
            // As many groups as the expression really has, whenever it is one.
            if let Ok(re) = regex::Regex::new(&text) {
                prop_assert_eq!(groups(&text), re.captures_len() - 1, "{}", text);
            }
        }
    }
}
