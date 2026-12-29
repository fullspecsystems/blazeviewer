//! New names for many files at once (task #369, `.taskmaster/docs/rename-many-plan.md`): from what somebody typed to one row for each file, as the
//! dialog shows it before anything is renamed. It asks no disk. Whoever calls it knows which names are there already.
//!
//! The same rows are what's done afterwards, so nothing can come out that wasn't shown.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use blaze_pattern::{fit, parse, tidy, Fields, Pattern, Rules, Value};
use regex::{Regex, RegexBuilder};

/// Fields a pattern can have, and whether a file could have them. `%name%` and `%counter%` are everybody's.
pub const FIELDS: [&str; 34] = [
    "title",
    "artist",
    "album artist",
    "album",
    "track",
    "tracks",
    "disc",
    "discs",
    "year",
    "genre",
    "composer",
    "format",
    "bitrate",
    "length",
    "date",
    "time",
    "month",
    "month name",
    "day",
    "city",
    "country",
    "camera",
    "lens",
    "iso",
    "aperture",
    "exposure",
    "focal length",
    "width",
    "height",
    "name",
    "folder",
    "counter",
    "date modified",
    "ending",
];

/// One of the files, before.
#[derive(Clone, Debug, Default)]
pub struct File {
    /// The folder it's in. Any text that's the same for files in one folder, such as the folder's path.
    pub folder: String,
    /// With its ending, and without its folder.
    pub name: String,
    /// What it has, by [`FIELDS`]. One that isn't there is missing.
    pub has: HashMap<&'static str, String>,
}

/// The four ways of the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    Replace {
        find: String,
        with: String,
        /// `find` is a regular expression. Otherwise it's plain text, in which `*` is any text, and each `*` in `with` puts back what the one
        /// at its place found (the owner, 2026-12-29: for everybody who doesn't know expressions).
        regex: bool,
    },
    Add {
        text: String,
        after: bool,
    },
    Number {
        name: String,
        start: u64,
        digits: usize,
    },
    Pattern(String),
}

/// What happens to a name that's taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Duplicates {
    #[default]
    Number,
    Skip,
}

/// What's special about a file. One word in the list, and a sentence for the tooltip and VoiceOver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// It gets a number, or stays as it is.
    Duplicate {
        stays: bool,
    },
    Shortened,
    /// It doesn't have this field, so it stays as it is.
    Missing(String),
    NoField(String),
    /// Nothing is left for a name.
    Empty,
}

impl Mark {
    /// Whether the file keeps its old name because of it.
    pub fn stays(&self) -> bool {
        !matches!(self, Mark::Shortened | Mark::Duplicate { stays: false })
    }

    pub fn word(&self) -> String {
        match self {
            Mark::Duplicate { .. } => "Duplicate".into(),
            Mark::Shortened => "Shortened".into(),
            Mark::Missing(field) => format!("No {field}"),
            Mark::NoField(_) => "No such field".into(),
            Mark::Empty => "Empty".into(),
        }
    }

    pub fn sentence(&self) -> String {
        match self {
            Mark::Duplicate { stays: false } => {
                "Another file has that name, so this one gets a number.".into()
            }
            Mark::Duplicate { stays: true } => {
                "Another file has that name, so this one stays as it is.".into()
            }
            Mark::Shortened => "The disk doesn't take a longer name.".into(),
            Mark::Missing(field) => format!("This file has no {field}, so it stays as it is."),
            Mark::NoField(field) => {
                format!("There's no field %{field}%, so this file stays as it is.")
            }
            Mark::Empty => "Nothing is left for a name, so this file stays as it is.".into(),
        }
    }
}

/// One of the files, after.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Row {
    /// The folders to put it in, below the one it's in now.
    pub folders: Vec<String>,
    /// With its ending. The old one if it stays as it is.
    pub name: String,
    /// Where in `name` the number is that was added, to have it stand out.
    pub number: Option<Range<usize>>,
    pub mark: Option<Mark>,
}

impl Row {
    fn stays(file: &File, mark: Option<Mark>) -> Row {
        Row {
            name: file.name.clone(),
            mark,
            ..Row::default()
        }
    }

    /// Whether anything happens to `file`.
    pub fn changes(&self, file: &File) -> bool {
        !self.folders.is_empty() || self.name != file.name
    }
}

/// A name without its ending, and the ending with its dot.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// One file for a pattern: its own fields, its place among the others, and what was found in its name.
struct Filling<'a> {
    file: &'a File,
    stem: &'a str,
    counter: String,
    found: Vec<Option<&'a str>>,
    /// The groups of the expression that have a name are fields, too.
    named: Vec<(String, Option<&'a str>)>,
}

impl Fields for Filling<'_> {
    fn field(&self, id: &str) -> Value<'_> {
        if let Some((_, text)) = self.named.iter().find(|(name, _)| name == id) {
            return text.map_or(Value::Missing, |t| Value::Has(t.into()));
        }
        match id {
            "name" => Value::Has(self.stem.into()),
            "counter" => Value::Has(Cow::Borrowed(&self.counter)),
            _ => match self.file.has.get(id) {
                Some(text) => Value::Has(text.into()),
                None if FIELDS.contains(&id) => Value::Missing,
                None => Value::Unknown,
            },
        }
    }

    fn found(&self, n: usize) -> Option<&str> {
        self.found.get(n).copied().flatten()
    }
}

/// What to do with every name, once it's clear that what was typed makes sense.
enum Doing {
    Pattern(Pattern),
    Replace {
        find: String,
        regex: bool,
        with: Pattern,
    },
    Same,
}

/// A pattern of plain text. What somebody types as a name or adds to one has no fields.
fn plain(text: &str) -> String {
    let own = |c: char| "%[]$/\\(),".contains(c);
    text.chars().fold(String::new(), |mut all, c| {
        match own(c) {
            true => all.extend(['\'', c, '\'']),
            false => all.push(c),
        }
        all
    })
}

const ANY: &str = "(.*?)";

/// Plain text as an expression, with `*` for any text.
fn any_text(text: &str) -> String {
    let parts: Vec<String> = text.split('*').map(regex::escape).collect();
    parts.join(ANY)
}

/// What to put in for plain text: each `*` is what the one at its place found. One that has none there is a sign like any other.
fn put_back(with: &str, find: &str) -> String {
    let mut left = 1..=find.matches('*').count();
    let mut all = String::with_capacity(with.len());
    for c in with.chars() {
        match (c == '*').then(|| left.next()).flatten() {
            Some(n) => all += &format!("${{{n}}}"),
            None => all.push(c),
        }
    }
    all
}

/// The expression for this file. A field in it stands for what the file has. `None`: it doesn't have that, so there's nothing to find.
fn expression(find: &str, regex: bool, file: &Filling) -> Result<Option<Regex>, regex::Error> {
    let mut text = String::new();
    let mut rest = find;
    let own = |t: &str| match regex {
        true => t.to_string(),
        false => any_text(t),
    };
    while let Some((before, after)) = rest.split_once('%') {
        let field = after.split_once('%');
        let known = field.filter(|(id, _)| FIELDS.contains(&id.trim().to_lowercase().as_str()));
        text += &own(before);
        match known {
            Some((id, after)) => {
                match file.field(&id.trim().to_lowercase()) {
                    Value::Has(value) => text += &regex::escape(&value),
                    _ => return Ok(None),
                }
                rest = after;
            }
            None => {
                text += "%";
                rest = after;
            }
        }
    }
    text += &own(rest);
    // The last star goes to the end of the name, and every other one to what comes after it.
    if let Some(start) = text.strip_suffix(ANY).filter(|_| !regex) {
        text = format!("{start}(.*)");
    }
    let mut builder = RegexBuilder::new(&text);
    builder
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .map(Some)
}

/// New names for all of them, in the same order. `there`: whether something has that name already, one of these files or
/// another: [`File::folder`], new folders and name, with slashes between them and in small letters. `Err`: what was typed doesn't make sense yet, in words.
pub fn new_names(
    files: &[File],
    way: &Way,
    duplicates: Duplicates,
    rules: Rules,
    there: &dyn Fn(&str) -> bool,
) -> Result<Vec<Row>, String> {
    let read = |text: &str| parse(text).map_err(|e| e.to_string());
    let doing = match way {
        Way::Pattern(text) if text.trim().is_empty() => Doing::Same,
        Way::Pattern(text) => Doing::Pattern(read(text)?),
        Way::Add { text, .. } if text.is_empty() => Doing::Same,
        Way::Add { text, after: true } => Doing::Pattern(read(&format!("%name%{}", plain(text)))?),
        Way::Add { text, after: false } => Doing::Pattern(read(&format!("{}%name%", plain(text)))?),
        Way::Number { name, digits, .. } => {
            let gap = if name.trim().is_empty() { "" } else { " " };
            Doing::Pattern(read(&format!(
                "{}{gap}$num(%counter%,{digits})",
                plain(name)
            ))?)
        }
        Way::Replace { find, .. } if find.is_empty() => Doing::Same,
        Way::Replace { find, with, regex } => Doing::Replace {
            find: find.clone(),
            regex: *regex,
            with: match regex {
                true => read(with)?,
                false => read(&put_back(with, find))?,
            },
        },
    };
    let start = match way {
        Way::Number { start, .. } => *start,
        _ => 1,
    };
    let mut rows = Vec::with_capacity(files.len());
    for (n, file) in files.iter().enumerate() {
        let (stem, ending) = split(&file.name);
        let filling = Filling {
            file,
            stem,
            counter: (start + n as u64).to_string(),
            found: Vec::new(),
            named: Vec::new(),
        };
        rows.push(match &doing {
            Doing::Same => Row::stays(file, None),
            Doing::Pattern(pattern) => row(file, pattern.fill(&filling), ending, rules),
            Doing::Replace { find, regex, with } => {
                let wrong = |_| "That isn't a regular expression yet.".to_string();
                match expression(find, *regex, &filling).map_err(wrong)? {
                    Some(re) if re.is_match(stem) => {
                        row(file, replace(&re, with, &filling), ending, rules)
                    }
                    _ => Row::stays(file, None),
                }
            }
        });
    }
    // Whoever stays keeps their name, and then somebody who was to have that needs another one, or stays as well. So it's decided anew until nobody
    // is left out any more. Each time there are fewer files to decide about.
    let mut stays: Vec<bool> = rows.iter().zip(files).map(|(r, f)| !r.changes(f)).collect();
    loop {
        let left_out = match give(files, &rows, &stays, duplicates, rules, there) {
            Ok(names) => {
                for (n, name, number) in names {
                    if number.is_some() {
                        rows[n].mark = Some(Mark::Duplicate { stays: false });
                    }
                    (rows[n].name, rows[n].number) = (name, number);
                }
                return Ok(rows);
            }
            Err(left_out) => left_out,
        };
        for n in left_out {
            rows[n] = Row::stays(&files[n], Some(Mark::Duplicate { stays: true }));
            stays[n] = true;
        }
    }
}

/// What the disk takes for one and the same name: where it is, in small letters.
fn id(folder: &str, below: &[String], name: &str) -> String {
    let mut all = folder.to_lowercase();
    for part in below.iter().map(String::as_str).chain([name]) {
        all.push('/');
        all += &part.to_lowercase();
    }
    all
}

/// A file, its new name, and where in that a number was added.
type Given = (usize, String, Option<Range<usize>>);

/// A name for everybody who gets one, each only once. `Err`: these can't have theirs, so they stay as they are.
fn give(
    files: &[File],
    rows: &[Row],
    stays: &[bool],
    duplicates: Duplicates,
    rules: Rules,
    there: &dyn Fn(&str) -> bool,
) -> Result<Vec<Given>, Vec<usize>> {
    let own = |n: usize| id(&files[n].folder, &[], &files[n].name);
    let (kept, leaving): (Vec<usize>, Vec<usize>) = (0..files.len()).partition(|&n| stays[n]);
    let mut taken: HashSet<String> = kept.into_iter().map(own).collect();
    // What has one name now keeps one: a photo with its film, RAW with JPEG. They get the same number.
    let mut together: Vec<Vec<usize>> = Vec::new();
    let mut whose: HashMap<String, usize> = HashMap::new();
    for &n in &leaving {
        let stem = id(&files[n].folder, &[], split(&files[n].name).0);
        let at = *whose.entry(stem).or_insert(together.len());
        if at == together.len() {
            together.push(Vec::new());
        }
        together[at].push(n);
    }
    // A name that one of these has now will be free.
    let free_soon: HashSet<String> = leaving.into_iter().map(own).collect();
    // For a thousand files that all want one name: the number to go on with.
    let mut next: HashMap<String, usize> = HashMap::new();
    let (mut given, mut left_out) = (Vec::with_capacity(files.len()), Vec::new());
    for group in together {
        let named = |n: usize, number: usize| -> Option<Given> {
            let (stem, ending) = split(&rows[n].name);
            if number < 2 {
                return Some((n, rows[n].name.clone(), None));
            }
            let added = format!(" {number}");
            let (name, _) = fit(stem, &format!("{added}{ending}"), rules)?;
            let end = name.len() - ending.len();
            Some((n, name, Some(end - added.len()..end)))
        };
        let is_free = |(n, name, _): &Given| {
            let id = id(&files[*n].folder, &rows[*n].folders, name);
            !taken.contains(&id) && (free_soon.contains(&id) || !there(&id))
        };
        let try_it = |number: usize| -> Option<Vec<Given>> {
            let names: Option<Vec<Given>> = group.iter().map(|&n| named(n, number)).collect();
            names.filter(|names| names.iter().all(is_free))
        };
        let first = id(
            &files[group[0]].folder,
            &rows[group[0]].folders,
            &rows[group[0]].name,
        );
        let from = next.get(&first).copied().unwrap_or(1);
        let last = match duplicates {
            Duplicates::Skip => 1,
            Duplicates::Number => from + files.len() + 10_000,
        };
        match (from..=last).find_map(|number| Some((number, try_it(number)?))) {
            Some((number, names)) => {
                next.insert(first, number + 1);
                let ids = names
                    .iter()
                    .map(|(n, name, _)| id(&files[*n].folder, &rows[*n].folders, name));
                taken.extend(ids);
                given.extend(names);
            }
            None => left_out.extend(group),
        }
    }
    match left_out.is_empty() {
        true => Ok(given),
        false => Err(left_out),
    }
}

/// Every place where it's found, with what the pattern makes of it. The text around it stays.
fn replace(re: &Regex, with: &Pattern, file: &Filling) -> blaze_pattern::Filled {
    let mut all = blaze_pattern::Filled {
        parts: vec![String::new()],
        ..Default::default()
    };
    let mut at = 0;
    let push = |all: &mut blaze_pattern::Filled, text: &str| {
        all.parts
            .last_mut()
            .expect("there's always one")
            .push_str(text);
    };
    for found in re.captures_iter(file.stem) {
        let whole = found.get(0).expect("that's all of it");
        // `.*` finds nothing at all once more at the end.
        if whole.is_empty() && at == file.stem.len() && at > 0 {
            continue;
        }
        push(&mut all, &file.stem[at..whole.start()]);
        at = whole.end();
        let one = Filling {
            file: file.file,
            stem: file.stem,
            counter: file.counter.clone(),
            found: found.iter().map(|m| m.map(|m| m.as_str())).collect(),
            named: re
                .capture_names()
                .flatten()
                .map(|n| (n.to_lowercase(), found.name(n).map(|m| m.as_str())))
                .collect(),
        };
        let mut filled = with.fill(&one);
        let mut parts = std::mem::take(&mut filled.parts).into_iter();
        push(&mut all, &parts.next().unwrap_or_default());
        all.parts.extend(parts);
        all.missing.extend(filled.missing);
        all.unknown.extend(filled.unknown);
    }
    push(&mut all, &file.stem[at..]);
    all
}

/// A row for what a pattern made of a file, before anybody has looked whether the name is taken.
fn row(file: &File, mut filled: blaze_pattern::Filled, ending: &str, rules: Rules) -> Row {
    if let Some(field) = filled.unknown.first() {
        return Row::stays(file, Some(Mark::NoField(field.clone())));
    }
    if let Some(field) = filled.missing.first() {
        return Row::stays(file, Some(Mark::Missing(field.clone())));
    }
    let name = filled.parts.pop().and_then(|n| tidy(&n, rules));
    let Some((name, short)) = name.and_then(|n| fit(&n, ending, rules)) else {
        return Row::stays(file, Some(Mark::Empty));
    };
    let folders = filled.parts.iter().filter_map(|f| tidy(f, rules));
    let folders = folders.filter_map(|f| Some(fit(&f, "", rules)?.0));
    Row {
        folders: folders.collect(),
        name,
        number: None,
        mark: short.then_some(Mark::Shortened),
    }
}

#[cfg(test)]
#[path = "rename_many_tests.rs"]
mod tests;
