//! From what somebody types to a [`Pattern`], or to where it goes wrong.

use crate::{Node, Pattern};

/// How deep brackets and functions can be in each other. Nobody types that many, and a file with patterns can be from anywhere.
const DEEPEST: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    /// `$num(%track%,2)`: at least so many digits.
    Num,
    Lower,
    Upper,
    /// `$caps(%title%)`: Each Word Begins With A Capital.
    Caps,
    /// `$left(%title%,20)`: the first so many letters.
    Left,
    /// `$replace(%title%,_, )`: one text for another.
    Replace,
    /// `$if(%album%,then,else)`: whether there is one.
    If,
    /// `$if2(%title%,%name%)`: the first, or else the second.
    If2,
}

impl Function {
    /// Its name, and how many things go in its brackets.
    pub const ALL: [(Function, &'static str, usize); 8] = [
        (Function::Num, "num", 2),
        (Function::Lower, "lower", 1),
        (Function::Upper, "upper", 1),
        (Function::Caps, "caps", 1),
        (Function::Left, "left", 2),
        (Function::Replace, "replace", 3),
        (Function::If, "if", 3),
        (Function::If2, "if2", 2),
    ];
}

/// Why a text is no pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    /// Where it begins, in bytes.
    pub at: usize,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// `%title` without its other `%`.
    HalfAField,
    /// `[` without `]`.
    NoEnd,
    /// `]` without `[`.
    NoBeginning,
    /// `$num(` without `)`.
    CallWithoutEnd(String),
    NoSuchFunction(String),
    /// So many go in its brackets.
    WrongCount(&'static str, usize),
    /// `\1`, as some programs write it.
    Backslash(char),
    TooDeep,
}

impl std::fmt::Display for Trouble {
    /// In words for the person.
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.what {
            What::HalfAField => write!(f, "A field needs a % on both sides, like %title%."),
            What::NoEnd => write!(f, "There’s a [ without its ]."),
            What::NoBeginning => write!(f, "There’s a ] without its [."),
            What::CallWithoutEnd(name) => write!(f, "${name}( needs a ) at its end."),
            What::NoSuchFunction(name) => write!(f, "Blaze doesn’t know ${name}."),
            What::WrongCount(name, 1) => write!(f, "${name} takes one thing in its brackets."),
            What::WrongCount(name, n) => write!(
                f,
                "${name} takes {n} things in its brackets, with commas between them."
            ),
            What::Backslash(digit) => write!(f, "Write ${digit} for what the expression found."),
            What::TooDeep => write!(f, "There are too many brackets in each other."),
        }
    }
}

impl std::error::Error for Trouble {}

pub fn parse(text: &str) -> Result<Pattern, Trouble> {
    let mut p = Parser { text, at: 0 };
    let nodes = p.nodes(&[], 0)?;
    Ok(Pattern { nodes })
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Until one of `ends`, which stays, or the text's own end.
    fn nodes(&mut self, ends: &[char], deep: usize) -> Result<Vec<Node>, Trouble> {
        let trouble = |at, what| Err(Trouble { at, what });
        if deep > DEEPEST {
            return trouble(self.at, What::TooDeep);
        }
        let (mut nodes, mut plain) = (Vec::new(), String::new());
        while let Some(c) = self.peek() {
            if ends.contains(&c) {
                break;
            }
            let from = self.at;
            let node = match c {
                '%' => Some(self.field()?),
                '/' => self.one(Node::Folder),
                '\\' => {
                    let next = self.rest()[1..].chars().next();
                    if let Some(digit) = next.filter(char::is_ascii_digit) {
                        return trouble(from, What::Backslash(digit));
                    }
                    self.one(Node::Folder)
                }
                '[' => {
                    self.at += 1;
                    let inside = self.nodes(&[']'], deep + 1)?;
                    if self.peek() != Some(']') {
                        return trouble(from, What::NoEnd);
                    }
                    self.at += 1;
                    Some(Node::Optional(inside))
                }
                ']' => return trouble(from, What::NoBeginning),
                '$' => self.dollar(deep)?,
                _ => None,
            };
            match node {
                Some(node) => {
                    if !plain.is_empty() {
                        nodes.push(Node::Text(std::mem::take(&mut plain)));
                    }
                    nodes.push(node);
                }
                None => plain.push(self.sign(c)),
            }
        }
        if !plain.is_empty() {
            nodes.push(Node::Text(plain));
        }
        Ok(nodes)
    }

    fn one(&mut self, node: Node) -> Option<Node> {
        self.at += 1;
        Some(node)
    }

    /// A plain sign, or one of the pattern's own in quotes: `'%'`. An apostrophe elsewhere is one.
    fn sign(&mut self, c: char) -> char {
        let mut quoted = self.rest().chars();
        if let (Some('\''), Some(sign), Some('\'')) = (quoted.next(), quoted.next(), quoted.next())
        {
            if "%[]$/\\(),".contains(sign) {
                self.at += 3;
                return sign;
            }
        }
        self.at += c.len_utf8();
        c
    }

    fn field(&mut self) -> Result<Node, Trouble> {
        let inside = &self.rest()[1..];
        let Some(end) = inside.find('%') else {
            return Err(Trouble {
                at: self.at,
                what: What::HalfAField,
            });
        };
        self.at += end + 2;
        Ok(Node::Field(inside[..end].trim().to_lowercase()))
    }

    /// `$1`, `${12}`, or a function. Anything else is a dollar sign.
    fn dollar(&mut self, deep: usize) -> Result<Option<Node>, Trouble> {
        let from = self.at;
        let rest = &self.rest()[1..];
        if let Some(digit) = rest.chars().next().and_then(|c| c.to_digit(10)) {
            self.at += 2;
            return Ok(Some(Node::Found(digit as usize)));
        }
        if let Some((number, _)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
            let digits = !number.is_empty() && number.len() < 4;
            if digits && number.bytes().all(|b| b.is_ascii_digit()) {
                self.at += number.len() + 3;
                return Ok(number.parse().ok().map(Node::Found));
            }
        }
        let name = rest.split(|c: char| !c.is_ascii_alphanumeric()).next();
        let name = name.unwrap_or_default();
        if name.is_empty() || !rest[name.len()..].starts_with('(') {
            return Ok(None);
        }
        let small = name.to_ascii_lowercase();
        let known = Function::ALL.into_iter().find(|(_, n, _)| *n == small);
        let trouble = |what| Trouble { at: from, what };
        let Some((function, name, count)) = known else {
            return Err(trouble(What::NoSuchFunction(name.to_string())));
        };
        self.at += name.len() + 2;
        let mut args = Vec::new();
        loop {
            args.push(self.nodes(&[',', ')'], deep + 1)?);
            match self.peek() {
                Some(',') => self.at += 1,
                Some(_) => break,
                None => return Err(trouble(What::CallWithoutEnd(name.to_string()))),
            }
        }
        self.at += 1;
        match args.len() == count {
            true => Ok(Some(Node::Call(function, args))),
            false => Err(trouble(What::WrongCount(name, count))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrong(text: &str) -> (usize, String) {
        let trouble = parse(text).unwrap_err();
        (trouble.at, trouble.to_string())
    }

    #[test]
    fn it_says_what_is_wrong_and_where() {
        for (text, at, says) in [
            (
                "a %title",
                2,
                "A field needs a % on both sides, like %title%.",
            ),
            ("x[%disc%-", 1, "There’s a [ without its ]."),
            ("%disc%] ", 6, "There’s a ] without its [."),
            ("é$num(%track%,2", 2, "$num( needs a ) at its end."),
            ("$nmu(%track%,2)", 0, "Blaze doesn’t know $nmu."),
            ("$lower(a,b)", 0, "$lower takes one thing in its brackets."),
            (
                "$Num(%track%)",
                0,
                "$num takes 2 things in its brackets, with commas between them.",
            ),
            (r"\1 b", 0, "Write $1 for what the expression found."),
        ] {
            assert_eq!(wrong(text), (at, says.to_string()), "{text}");
        }
        let deep = "[".repeat(5000) + &"]".repeat(5000);
        assert_eq!(parse(&deep).unwrap_err().what, What::TooDeep);
    }

    /// What isn't the pattern's is only text.
    #[test]
    fn plain_text_stays_text() {
        for text in [
            "Don't stop",
            "$",
            "US$ (live)",
            "5 $ a",
            "a, b (c)",
            "${x}",
            "''",
            "é'à'",
        ] {
            let nodes = parse(text).unwrap().nodes;
            assert_eq!(nodes, [Node::Text(text.into())], "{text}");
        }
        let quoted = parse("100'%' '['x']' '$'1 '/'").unwrap().nodes;
        assert_eq!(quoted, [Node::Text("100% [x] $1 /".into())]);
        assert!(parse("").unwrap().nodes.is_empty());
    }

    #[test]
    fn it_knows_its_fields() {
        let p = parse("%Artist%/[%year% - ]$if2($num(%Track%,2),%name%) %artist%").unwrap();
        assert_eq!(p.fields(), ["artist", "year", "track", "name"]);
    }
}
