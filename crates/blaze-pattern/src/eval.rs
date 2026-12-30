//! A pattern filled in for one file.

use std::borrow::Cow;
use std::ops::Range;

use crate::{Function, Node, Pattern};

/// No name is anywhere near this long. A pattern from somebody else could make one text out of thousands otherwise.
const LONGEST: usize = 4096;
/// A folder that was typed, among text that has no control characters.
const FOLDER: char = '\0';

/// What a file has for a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    Has(Cow<'a, str>),
    /// Others have one, this one doesn't.
    Missing,
    /// There's no such field.
    Unknown,
}

pub trait Fields {
    /// `id` is in small letters.
    fn field(&self, id: &str) -> Value<'_>;

    /// What the so-many-th ( ) of a regular expression found. 0 is all of it.
    fn found(&self, _: usize) -> Option<&str> {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Filled {
    /// The folders that were typed, and the name at the end. Any of them can be empty, and none is tidied yet
    /// ([`tidy`](crate::tidy)). A slash in a value is a hyphen here.
    pub parts: Vec<String>,
    /// Where in the name, the last part, is what the so-many-th ( ) found, for a dialog to colour it.
    pub found: Vec<(Range<usize>, usize)>,
    /// Fields outside of `[ ]` that this file doesn't have. Then there's no name for it.
    pub missing: Vec<String>,
    pub unknown: Vec<String>,
}

impl Pattern {
    pub fn fill(&self, file: &dyn Fields) -> Filled {
        let mut done = Part::default();
        done.nodes(&self.nodes, file);
        let name = done
            .text
            .rfind(FOLDER)
            .map_or(0, |at| at + FOLDER.len_utf8());
        let found = done.found.into_iter().filter(|(at, _)| at.start >= name);
        Filled {
            found: found
                .map(|(at, n)| (at.start - name..at.end - name, n))
                .collect(),
            parts: done.text.split(FOLDER).map(str::to_string).collect(),
            missing: done.missing,
            unknown: done.unknown,
        }
    }
}

#[derive(Default)]
struct Part {
    text: String,
    found: Vec<(Range<usize>, usize)>,
    /// A ( ) that found nothing. That's no reason to have no name, but `[ ]` and `$if` go by it.
    nothing: bool,
    missing: Vec<String>,
    unknown: Vec<String>,
}

fn note(list: &mut Vec<String>, id: &str) {
    if !list.iter().any(|known| known == id) {
        list.push(id.to_string());
    }
}

/// Text that isn't the pattern's own: no slash in it makes a folder, and a line break is a space.
fn plain(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter_map(|c| match c {
        '/' | '\\' => Some('-'),
        '\n' | '\t' => Some(' '),
        c if c.is_control() => None,
        c => Some(c),
    })
}

impl Part {
    fn of(nodes: &[Node], file: &dyn Fields) -> Part {
        let mut part = Part::default();
        part.nodes(nodes, file);
        part
    }

    fn push(&mut self, text: impl Iterator<Item = char>) {
        let room = LONGEST.saturating_sub(self.text.len());
        self.text.extend(text.take(room));
    }

    /// Another part's text, and what it lacks.
    fn take(&mut self, other: Part) {
        self.add(&other);
        self.lack(&other);
    }

    fn add(&mut self, other: &Part) {
        let from = self.text.len();
        self.push(other.text.chars());
        let there = other
            .found
            .iter()
            .filter(|(at, _)| from + at.end <= self.text.len());
        let there = there.map(|(at, n)| (from + at.start..from + at.end, *n));
        self.found.extend(there);
    }

    /// What's added is what the so-many-th ( ) found.
    fn push_found(&mut self, n: usize, push: impl FnOnce(&mut Self)) {
        let from = self.text.len();
        push(self);
        if self.text.len() > from {
            self.found.push((from..self.text.len(), n));
        }
    }

    fn is_whole(&self) -> bool {
        self.missing.is_empty() && !self.nothing
    }

    fn lack(&mut self, other: &Part) {
        self.nothing |= other.nothing;
        other
            .missing
            .iter()
            .for_each(|m| note(&mut self.missing, m));
        other
            .unknown
            .iter()
            .for_each(|u| note(&mut self.unknown, u));
    }

    fn nodes(&mut self, nodes: &[Node], file: &dyn Fields) {
        for node in nodes {
            match node {
                // What's typed can have a slash of its own, in quotes. That's not a folder, either.
                Node::Text(text) => self.push(plain(text)),
                Node::Folder => self.push(std::iter::once(FOLDER)),
                Node::Field(id) => match file.field(id) {
                    Value::Has(value) if !value.trim().is_empty() => self.push(plain(value.trim())),
                    Value::Has(_) | Value::Missing => note(&mut self.missing, id),
                    Value::Unknown => note(&mut self.unknown, id),
                },
                Node::Found(n) => match file.found(*n).filter(|text| !text.is_empty()) {
                    Some(text) => self.push_found(*n, |part| part.push(plain(text))),
                    None => self.nothing = true,
                },
                Node::Optional(inside) => {
                    let part = Part::of(inside, file);
                    // A field that doesn't exist is a slip of the pen, and leaving it out would hide that.
                    part.unknown.iter().for_each(|u| note(&mut self.unknown, u));
                    if part.is_whole() {
                        self.add(&part);
                    }
                }
                // `$upper($1)` is still what was found.
                Node::Call(function, args) => match args.first().map(Vec::as_slice) {
                    Some([Node::Found(n)]) if !matches!(function, Function::If | Function::If2) => {
                        self.push_found(*n, |part| part.call(*function, args, file))
                    }
                    _ => self.call(*function, args, file),
                },
            }
        }
    }

    fn call(&mut self, function: Function, args: &[Vec<Node>], file: &dyn Fields) {
        let arg = |n: usize| {
            args.get(n)
                .map_or_else(Part::default, |a| Part::of(a, file))
        };
        let first = arg(0);
        // These two are about whether something is missing, so it isn't missing here.
        match function {
            Function::If => {
                first
                    .unknown
                    .iter()
                    .for_each(|u| note(&mut self.unknown, u));
                return self.take(arg(if first.is_whole() { 1 } else { 2 }));
            }
            Function::If2 => {
                first
                    .unknown
                    .iter()
                    .for_each(|u| note(&mut self.unknown, u));
                let has = first.is_whole();
                return self.take(if has { first } else { arg(1) });
            }
            _ => {}
        }
        let (second, third) = (arg(1), arg(2));
        [&first, &second, &third].iter().for_each(|p| self.lack(p));
        let text = first.text;
        let number = second.text.trim().parse::<usize>().ok();
        match function {
            Function::Num => {
                let digits =
                    !text.trim().is_empty() && text.trim().bytes().all(|b| b.is_ascii_digit());
                let width = number.filter(|_| digits).unwrap_or(0).min(20);
                let zeros = width.saturating_sub(text.trim().len());
                self.push(std::iter::repeat_n('0', zeros));
                self.push(text.trim().chars());
            }
            Function::Lower => self.push(text.chars().flat_map(char::to_lowercase)),
            Function::Upper => self.push(text.chars().flat_map(char::to_uppercase)),
            Function::Caps => {
                let mut begins = true;
                for c in text.chars() {
                    match begins {
                        true => self.push(c.to_uppercase()),
                        false => self.push(c.to_lowercase()),
                    }
                    // An apostrophe is inside a word: "Don't", and not "Don'T".
                    begins = !(c.is_alphanumeric() || c == '\'' || c == '’');
                }
            }
            Function::Left => self.push(text.chars().take(number.unwrap_or(LONGEST))),
            Function::Replace if second.text.is_empty() => self.push(text.chars()),
            Function::Replace => {
                let mut pieces = text.split(second.text.as_str());
                self.push(pieces.next().unwrap_or_default().chars());
                for piece in pieces {
                    self.push(third.text.chars());
                    self.push(piece.chars());
                }
            }
            Function::If | Function::If2 => unreachable!("they're done"),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::parse;

    /// Made-up fields. One without a value is missing, and any other doesn't exist.
    pub struct File(pub Vec<(&'static str, String)>, pub Vec<String>);

    impl Fields for File {
        fn field(&self, id: &str) -> Value<'_> {
            match self.0.iter().find(|(name, _)| *name == id) {
                Some((_, value)) => Value::Has(value.as_str().into()),
                None if ["disc", "year", "genre"].contains(&id) => Value::Missing,
                None => Value::Unknown,
            }
        }

        fn found(&self, n: usize) -> Option<&str> {
            self.1.get(n).map(String::as_str)
        }
    }

    fn song() -> File {
        let fields = [
            ("artist", "AC/DC"),
            ("album", "harbour LIGHTS"),
            ("title", " Don't\nstop\u{7} "),
            ("track", "3"),
            ("name", "03_dont_stop"),
        ];
        let found = ["03_dont", "03", "dont"].map(String::from).to_vec();
        File(fields.map(|(n, v)| (n, v.to_string())).to_vec(), found)
    }

    fn fill(text: &str) -> String {
        let filled = parse(text).unwrap().fill(&song());
        assert_eq!(filled.unknown, [""; 0], "{text}");
        match filled.missing.is_empty() {
            true => filled.parts.join(" > "),
            false => format!("no {}", filled.missing.join(", ")),
        }
    }

    #[test]
    fn a_pattern_is_filled_in() {
        for (text, is) in [
            ("%artist%/%title%", "AC-DC > Don't stop"),
            (r"%Artist%\%title%", "AC-DC > Don't stop"),
            ("[%year% - ]%album%[ (%genre%)]", "harbour LIGHTS"),
            ("[%track%. ]%title%", "3. Don't stop"),
            ("[%track%-%disc% ]x", "x"),
            ("%year% x", "no year"),
            ("%year% %disc%%year%", "no year, disc"),
            ("$num(%track%,2) $num(%track%,1) $num(a3,4)", "03 3 a3"),
            ("$num(%track%,99999999999999999999999)", "3"),
            (
                "$lower(%album%) $upper(%album%) $caps(%album%)",
                "harbour lights HARBOUR LIGHTS Harbour Lights",
            ),
            ("$caps(don't STOP the)", "Don't Stop The"),
            ("$left(%album%,4)|$left(ab,x)", "harb|ab"),
            ("$replace(%name%,_, )", "03 dont stop"),
            ("$replace(%name%,,x)", "03_dont_stop"),
            ("$if(%disc%,a,b) $if(%track%,a,b)", "b a"),
            ("$if2(%year%,%name%) $if2(%track%,%year%)", "03_dont_stop 3"),
            ("$if2(%year%,%disc%)", "no disc"),
            (
                "$if(%album%,%album%/,)%title%",
                "harbour LIGHTS > Don't stop",
            ),
            ("$num($1,3) $2${1} $7.", "003 dont03 ."),
            ("[$7-]$if($7,a,b)$if2($7,c)$if2($1,c)", "bc03"),
            ("a'/'b 100'%'", "a-b 100%"),
            ("/a//", " > a >  > "),
        ] {
            assert_eq!(fill(text), is, "{text}");
        }
    }

    /// Also in brackets, where it would only look as if this file had none.
    #[test]
    fn a_field_that_doesnt_exist_is_said() {
        for text in [
            "%titel%",
            "[%titel%]",
            "$if(%titel%,a,b)",
            "$if2(%titel%,b)",
            "$lower(%titel%)",
        ] {
            assert_eq!(
                parse(text).unwrap().fill(&song()).unknown,
                ["titel"],
                "{text}"
            );
        }
    }

    /// A small pattern can't fill the computer.
    #[test]
    fn it_doesnt_grow_without_end() {
        let mut text = "aaaaaaaaaa".to_string();
        for _ in 0..25 {
            text = format!("$replace({text},a,aaaaaaaaaa)");
        }
        let filled = parse(&text).unwrap().fill(&song());
        assert!(filled.parts[0].len() <= LONGEST);
    }
}
