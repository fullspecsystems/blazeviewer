//! New names for many files at once (task #369, `.taskmaster/docs/rename-many-plan.md`): from what somebody typed to one row for each file, as the
//! dialog shows it before anything is renamed. It asks no disk. Whoever calls it knows which names are there already.
//!
//! The same rows are what's done afterwards, so nothing can come out that wasn't shown.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use blaze_pattern::{composed, fit, parse, tidy, Fields, Pattern, Rules, Value};
use regex::{Regex, RegexBuilder};

use crate::text_file::pattern::How;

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
    /// With its ending, and without its folder. [`composed`], as everything else here, since a Mac's older files have an e and its accent apart.
    pub name: String,
    /// What it has, by [`FIELDS`]. One that isn't there is missing.
    pub has: HashMap<&'static str, String>,
    pub is_folder: bool,
    /// Nobody knows what it has, so nothing can be said to be missing.
    pub unread: Option<Unread>,
}

/// Why nobody knows what a file has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// Not yet.
    Reading,
    /// It isn't on this computer, and looking into it would download it.
    Cloud,
    Failed,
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
        /// Capitals count, in both. Off at first, as in Find (the owner, 2027-01-01).
        capitals: bool,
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

/// How the letters of the names are written, whatever else happens to them (the owner agreed, 2026-12-29).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Capitals {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Every word begins with a capital, and the rest of it is small.
    Words,
    /// Only the first word does.
    First,
}

impl Capitals {
    pub const ALL: [Capitals; 5] = [
        Self::Keep,
        Self::Lower,
        Self::Upper,
        Self::Words,
        Self::First,
    ];

    /// For a menu, where each of them shows what it does.
    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Lower => "lowercase",
            Self::Upper => "UPPERCASE",
            Self::Words => "Every Word",
            Self::First => "First word",
        }
    }

    fn write(self, text: &str) -> String {
        if self == Self::Keep {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let (mut begins, mut begun) = (true, false);
        for c in text.chars() {
            let capital = match self {
                Self::Upper => true,
                Self::Words => begins,
                Self::First => begins && !begun,
                Self::Lower | Self::Keep => false,
            };
            match capital {
                true => out.extend(c.to_uppercase()),
                false => out.extend(c.to_lowercase()),
            }
            begun |= c.is_alphabetic();
            // An apostrophe is inside a word, and so is an accent that stands by itself.
            begins =
                !(c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '\u{300}'..='\u{36f}'));
        }
        out
    }
}

/// What happens to the ending ("Does rename allow you to rename the file extension if you want to?", the owner, 2026-12-29).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Endings {
    #[default]
    Keep,
    Lower,
    /// Small letters, and the one spelling that most programs use: .jpg for .jpeg. Only for endings that mean the same.
    Common,
}

impl Endings {
    pub const ALL: [Endings; 3] = [Self::Keep, Self::Lower, Self::Common];

    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Lower => "lowercase",
            Self::Common => "Common form",
        }
    }

    /// `ending` has its dot.
    fn write(self, ending: &str) -> String {
        let small = ending.to_lowercase();
        match self {
            Self::Keep => ending.to_string(),
            Self::Lower => small,
            Self::Common => match small.as_str() {
                ".jpeg" | ".jpe" | ".jfif" => ".jpg".into(),
                ".tiff" => ".tif".into(),
                ".mpeg" | ".mpe" => ".mpg".into(),
                ".aiff" => ".aif".into(),
                _ => small,
            },
        }
    }
}

/// What's the same for all four ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Extras {
    pub duplicates: Duplicates,
    pub capitals: Capitals,
    pub endings: Endings,
}

impl From<Duplicates> for Extras {
    fn from(duplicates: Duplicates) -> Extras {
        Extras {
            duplicates,
            ..Default::default()
        }
    }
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
    Unread(Unread),
    /// Nothing is left for a name.
    Empty,
    /// Another file with its name has the ending already that this one would get.
    Ending(String),
}

impl Mark {
    /// Whether the file keeps its old name because of it.
    pub fn stays(&self) -> bool {
        !matches!(
            self,
            Mark::Shortened | Mark::Duplicate { stays: false } | Mark::Ending(_)
        )
    }

    pub fn word(&self) -> String {
        match self {
            // Not "Duplicate", which is a copy of the same picture in a program for photos (the owner, 2026-12-29).
            Mark::Duplicate { stays: false } => "Numbered".into(),
            Mark::Duplicate { stays: true } => "Skipped".into(),
            Mark::Shortened => "Shortened".into(),
            Mark::Missing(field) => format!("No {field}"),
            Mark::Unread(Unread::Reading) => "Reading".into(),
            Mark::Unread(Unread::Cloud) => "In the cloud".into(),
            Mark::Unread(Unread::Failed) => "Can't be read".into(),
            Mark::Empty => "Empty".into(),
            Mark::Ending(ending) => format!("Still {ending}"),
        }
    }

    pub fn sentence(&self) -> String {
        match self {
            Mark::Duplicate { stays: false } => {
                "Another file would get the same name, so this one gets a number.".into()
            }
            Mark::Duplicate { stays: true } => {
                "Another file would get the same name, so this one stays as it is.".into()
            }
            Mark::Shortened => "The disk doesn't take a longer name.".into(),
            Mark::Missing(field) => format!("This file has no {field}, so it stays as it is."),
            Mark::Unread(Unread::Reading) => "Blaze is still reading this file.".into(),
            Mark::Unread(Unread::Cloud) => {
                "This file hasn't been downloaded, so it stays as it is.".into()
            }
            Mark::Unread(Unread::Failed) => "This file can't be read, so it stays as it is.".into(),
            Mark::Empty => "Nothing is left for a name, so this file stays as it is.".into(),
            Mark::Ending(ending) => {
                format!("Another file with this name would be the same with the other ending, so this one is still {ending}.")
            }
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
    /// What Find has found in the old name, and where that is in the new one.
    pub found: Vec<Spot>,
    pub placed: Vec<Spot>,
}

/// A part of a name to colour: all that was found, or put in for it (0), or what the so-many-th ( ) has found. Later ones lie over earlier ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub at: Range<usize>,
    pub group: usize,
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

impl File {
    /// Its name without the ending.
    pub fn stem(&self) -> &str {
        self.split(&self.name).0
    }

    /// A `name` for it without its ending, and the ending with its dot. A folder has none.
    fn split<'a>(&self, name: &'a str) -> (&'a str, &'a str) {
        match self.is_folder {
            true => (name, ""),
            false => split(name),
        }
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
    has: &'a HashMap<&'static str, String>,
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
            _ => match self.has.get(id) {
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

/// Fields that need nobody to look into the file.
pub const KNOWN: [&str; 4] = ["name", "folder", "counter", "ending"];

impl Way {
    /// The fields it asks for, each once.
    pub fn fields(&self) -> Vec<String> {
        let (pattern, find) = match self {
            Way::Pattern(text) => (text.as_str(), ""),
            Way::Replace { find, with, .. } => (with.as_str(), find.as_str()),
            Way::Add { .. } | Way::Number { .. } => return Vec::new(),
        };
        let parsed = parse(pattern).ok();
        let mut all: Vec<String> = parsed
            .iter()
            .flat_map(Pattern::fields)
            .map(String::from)
            .collect();
        let looked_for = find.split('%').map(|t| t.trim().to_lowercase());
        for id in looked_for.filter(|id| FIELDS.contains(&id.as_str())) {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        all
    }
}

/// What to do with every name, once it's clear that what was typed makes sense.
enum Doing {
    Pattern(Pattern),
    Replace {
        find: String,
        how: How,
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
fn expression(
    find: &str,
    how: How,
    file: &Filling,
    last: &mut Option<(String, Regex)>,
) -> Result<Option<Regex>, regex::Error> {
    let mut text = String::new();
    let mut rest = find;
    let own = |t: &str| match how.pattern {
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
    if let Some(start) = text.strip_suffix(ANY).filter(|_| !how.pattern) {
        text = format!("{start}(.*)");
    }
    // Without a field in it, it's the same for all of them.
    if let Some((_, re)) = last.as_ref().filter(|(of, _)| *of == text) {
        return Ok(Some(re.clone()));
    }
    let mut builder = RegexBuilder::new(&text);
    let re = builder
        .case_insensitive(!how.capitals)
        .size_limit(1 << 20)
        .build()?;
    *last = Some((text, re.clone()));
    Ok(Some(re))
}

/// New names for all of them, in the same order. `there`: what others have than these files, where they are and in the folders they may go to. `Err`:
/// what was typed doesn't make sense yet, in words.
pub fn new_names(
    files: &[File],
    way: &Way,
    extras: impl Into<Extras>,
    rules: Rules,
    there: &Taken,
) -> Result<Vec<Row>, String> {
    let extras = extras.into();
    let read = |text: &str| parse(&composed(text)).map_err(|e| e.to_string());
    let doing = match way {
        Way::Pattern(text) if text.trim().is_empty() => Doing::Same,
        Way::Pattern(text) => Doing::Pattern(read(text)?),
        Way::Add { text, .. } if text.is_empty() => Doing::Same,
        Way::Add { text, after: true } => Doing::Pattern(read(&format!("%name%{}", plain(text)))?),
        Way::Add { text, after: false } => Doing::Pattern(read(&format!("{}%name%", plain(text)))?),
        Way::Number { name, digits, .. } => {
            // Nothing between them that nobody typed (the owner, 2026-12-29).
            Doing::Pattern(read(&format!("{}$num(%counter%,{digits})", plain(name)))?)
        }
        Way::Replace { find, .. } if find.is_empty() => Doing::Same,
        Way::Replace {
            find,
            with,
            regex,
            capitals,
        } => Doing::Replace {
            find: composed(find),
            how: How {
                capitals: *capitals,
                pattern: *regex,
            },
            with: match regex {
                true => read(&found_by_backslash(with, find)?)?,
                false => read(&put_back(with, find))?,
            },
        },
    };
    let start = match way {
        Way::Number { start, .. } => *start,
        _ => 1,
    };
    let together = together(files);
    let looks = way.fields().iter().any(|id| !KNOWN.contains(&id.as_str()));
    let mut rows = vec![Row::default(); files.len()];
    let mut last = None;
    for (count, group) in together.iter().enumerate() {
        let has = in_common(files, group);
        let unread = group
            .iter()
            .find_map(|&n| files[n].unread)
            .filter(|_| looks);
        let longest = longest_ending(files, group);
        for &n in group {
            let file = &files[n];
            let (stem, ending) = file.split(&file.name);
            if let Some(why) = unread {
                rows[n] = Row::stays(file, Some(Mark::Unread(why)));
                continue;
            }
            let filling = Filling {
                has: &has,
                stem,
                counter: (start + count as u64).to_string(),
                found: Vec::new(),
                named: Vec::new(),
            };
            let row = |filled: blaze_pattern::Filled| match filled.unknown.first() {
                Some(field) => Err(format!("Blaze doesn't know %{field}%.")),
                None => Ok(row(file, filled, ending, longest, extras.capitals, rules)),
            };
            let same = || Row {
                name: extras.capitals.write(stem) + ending,
                ..Row::default()
            };
            rows[n] = match &doing {
                Doing::Same => same(),
                Doing::Pattern(pattern) => row(pattern.fill(&filling))?,
                Doing::Replace { find, how, with } => {
                    let wrong = |_| crate::rename_signs::whats_wrong(find).to_string();
                    match expression(find, *how, &filling, &mut last).map_err(wrong)? {
                        Some(re) if re.is_match(stem) => {
                            let (filled, found) = replace(&re, with, &filling);
                            let row = row(filled)?;
                            Row { found, ..row }
                        }
                        _ => same(),
                    }
                }
            };
        }
        new_endings(files, group, &mut rows, extras.endings);
    }
    // Whoever stays keeps their name, and then somebody who was to have that needs another one, or stays as well. So it's decided anew until nobody
    // is left out any more. Each time there are fewer files to decide about.
    // Files that belong together go together, also when only one of them gets another ending: a RAW photo isn't in the way of its own JPEG.
    let mut stays = vec![true; files.len()];
    for group in together
        .iter()
        .filter(|g| g.iter().any(|&n| rows[n].changes(&files[n])))
    {
        for &n in group {
            stays[n] = rows[n].mark.as_ref().is_some_and(Mark::stays);
        }
    }
    loop {
        let left_out = match give(
            files,
            &together,
            &rows,
            &stays,
            extras.duplicates,
            rules,
            there,
        ) {
            Ok(names) => {
                for (n, name, number) in names {
                    if number.is_some() {
                        rows[n].mark = Some(Mark::Duplicate { stays: false });
                        let end = name.len();
                        rows[n].placed.retain(|s| s.at.end <= end); // it may have been cut for the number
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

/// The name that a file leaves and the one it takes, without endings, as a disk compares them.
pub(crate) fn stem_ids(file: &File, row: &Row) -> (String, String) {
    let of = |below: &[String], name: &str| {
        let slash = if file.is_folder { "/" } else { "" };
        id(&file.folder, below, file.split(name).0) + slash
    };
    (of(&[], &file.name), of(&row.folders, &row.name))
}

/// What has one name now keeps one: a photo with its film, RAW with JPEG. They count as one, too.
pub(crate) fn together(files: &[File]) -> Vec<Vec<usize>> {
    let mut together: Vec<Vec<usize>> = Vec::new();
    let mut whose: HashMap<String, usize> = HashMap::new();
    for (n, file) in files.iter().enumerate() {
        let mut stem = id(&file.folder, &[], file.split(&file.name).0);
        if file.is_folder {
            stem.push('/');
        }
        let at = *whose.entry(stem).or_insert(together.len());
        if at == together.len() {
            together.push(Vec::new());
        }
        together[at].push(n);
    }
    together
}

/// What these files have for each field: what the first one says that has it. The film of a Live Photo doesn't know when that was taken, and
/// would stay behind without it.
fn in_common<'a>(files: &'a [File], group: &[usize]) -> Cow<'a, HashMap<&'static str, String>> {
    let (&first, others) = group.split_first().expect("nobody makes an empty one");
    let mut has = Cow::Borrowed(&files[first].has);
    for &n in others {
        for (id, text) in &files[n].has {
            if !has.contains_key(id) {
                has.to_mut().insert(id, text.clone());
            }
        }
    }
    has
}

/// Names are cut for the longest one, so that they're still the same afterwards.
fn longest_ending<'a>(files: &'a [File], group: &[usize]) -> &'a str {
    let endings = group.iter().map(|&n| files[n].split(&files[n].name).1);
    endings.max_by_key(|e| e.len()).unwrap_or_default()
}

/// A name with `added` and without its ending, that has room for the `longest` one.
fn fit_together(stem: &str, added: &str, longest: &str, rules: Rules) -> Option<(String, bool)> {
    let (mut name, short) = fit(stem, &format!("{added}{longest}"), rules)?;
    name.truncate(name.len() - longest.len());
    Some((name, short))
}

/// Names that somebody has. Two files that don't belong together never come to differ in their ending alone: a photo and another one's film would
/// look like a Live Photo then. A folder is in nobody's way but that of its own whole name.
#[derive(Clone, Debug, Default)]
pub struct Taken {
    whole: HashSet<String>,
    /// Those of files, without their endings.
    stems: HashSet<String>,
}

impl Taken {
    /// `folder` as in [`File::folder`], and for one below that with a slash and its name behind it.
    pub fn add(&mut self, folder: &str, name: &str, is_folder: bool) {
        self.insert(folder, &[], name, is_folder);
    }

    fn insert(&mut self, folder: &str, below: &[String], name: &str, is_folder: bool) {
        if !is_folder {
            self.stems.insert(id(folder, below, split(name).0));
        }
        self.whole.insert(id(folder, below, name));
    }

    fn has(&self, folder: &str, below: &[String], name: &str, is_folder: bool) -> bool {
        self.whole.contains(&id(folder, below, name))
            || !is_folder && self.stems.contains(&id(folder, below, split(name).0))
    }
}

/// What the disk takes for one and the same name: where it is, in small letters.
fn id(folder: &str, below: &[String], name: &str) -> String {
    let mut all = composed(folder).to_lowercase();
    for part in below.iter().map(String::as_str).chain([name]) {
        all.push('/');
        all += &composed(part).to_lowercase();
    }
    all
}

/// A file, its new name, and where in that a number was added.
type Given = (usize, String, Option<Range<usize>>);

/// A name for everybody who gets one, each only once. `Err`: these can't have theirs, so they stay as they are.
fn give(
    files: &[File],
    together: &[Vec<usize>],
    rows: &[Row],
    stays: &[bool],
    duplicates: Duplicates,
    rules: Rules,
    there: &Taken,
) -> Result<Vec<Given>, Vec<usize>> {
    // Whoever gets another name leaves theirs to the others.
    let mut taken = Taken::default();
    for file in files
        .iter()
        .zip(stays)
        .filter_map(|(f, stays)| stays.then_some(f))
    {
        taken.add(&file.folder, &file.name, file.is_folder);
    }
    // For a thousand files that all want one name: the number to go on with.
    let mut next: HashMap<String, usize> = HashMap::new();
    let (mut given, mut left_out) = (Vec::with_capacity(files.len()), Vec::new());
    let going = |group: &Vec<usize>| -> Vec<usize> {
        group.iter().copied().filter(|&n| !stays[n]).collect()
    };
    for group in together.iter().map(going).filter(|g| !g.is_empty()) {
        let longest = longest_ending(files, &group);
        let named = |n: usize, number: usize| -> Option<Given> {
            let (stem, ending) = files[n].split(&rows[n].name);
            if number < 2 {
                return Some((n, rows[n].name.clone(), None));
            }
            let added = format!(" {number}");
            let (stem, _) = fit_together(stem, &added, longest, rules)?;
            let number = stem.len() - added.len()..stem.len();
            Some((n, stem + ending, Some(number)))
        };
        let is_free = |(n, name, _): &Given| {
            let (file, below) = (&files[*n], &rows[*n].folders);
            let is_in = |taken: &Taken| taken.has(&file.folder, below, name, file.is_folder);
            !is_in(&taken) && !is_in(there)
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
                for (n, name, _) in &names {
                    let file = &files[*n];
                    taken.insert(&file.folder, &rows[*n].folders, name, file.is_folder);
                }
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

/// `\1` is what the first ( ) found, too, as in Directory Opus and in most editors. A backslash also makes a folder, so it's only that when Find has as many
/// ( ), and otherwise it says how to write a folder that begins with a digit.
fn found_by_backslash(with: &str, find: &str) -> Result<String, String> {
    if !with.contains('\\') {
        return Ok(with.to_string());
    }
    // What's wrong with Find comes first: without it nobody knows how many ( ) there are.
    let has = match Regex::new(find) {
        Ok(re) => re.captures_len() - 1,
        Err(_) if find.contains('%') => crate::rename_signs::groups(find), // a field in it isn't filled in yet
        Err(_) => return Err(crate::rename_signs::whats_wrong(find).into()),
    };
    let (mut out, mut quoted) = (String::with_capacity(with.len()), false);
    let mut signs = with.chars().peekable();
    while let Some(c) = signs.next() {
        quoted ^= c == '\'';
        let digit = signs.peek().filter(|_| c == '\\' && !quoted);
        match digit.and_then(|d| d.to_digit(10)).filter(|n| *n > 0) {
            Some(n) if n as usize <= has => {
                signs.next();
                out += &format!("${{{n}}}");
            }
            Some(n) => {
                let there = match has {
                    0 => "Find has no ( )".to_string(),
                    1 => "Find has only one ( )".to_string(),
                    has => format!("Find has only {has} pairs of ( )"),
                };
                return Err(format!(
                    "{there}, so there's no \\{n}. For a folder, write a / before the {n}."
                ));
            }
            None => out.push(c),
        }
    }
    Ok(out)
}

/// Endings for files that belong together, which mustn't come out the same: a photo as .jpeg and one as .jpg.
fn new_endings(files: &[File], group: &[usize], rows: &mut [Row], endings: Endings) {
    if endings == Endings::Keep {
        return;
    }
    let goes =
        |n: &&usize| !files[**n].is_folder && !rows[**n].mark.as_ref().is_some_and(Mark::stays);
    let going: Vec<usize> = group.iter().filter(goes).copied().collect();
    let of = |n: usize| split(&files[n].name).1;
    // Those that have the right one, but for its capitals, keep it, whatever the others want.
    let right = |n: &&usize| endings.write(of(**n)) == of(**n).to_lowercase();
    let mut taken: HashSet<String> = (group.iter().filter(right))
        .map(|&n| of(n).to_lowercase())
        .collect();
    for n in going {
        let (old, new) = (of(n), endings.write(of(n)));
        if old == new {
            continue;
        }
        // Only other letters: that's its own.
        let own = old.to_lowercase() == new;
        if !own && !taken.insert(new.clone()) {
            rows[n].mark = Some(Mark::Ending(old.to_string()));
            continue;
        }
        let name = rows[n]
            .name
            .strip_suffix(old)
            .map(|stem| stem.to_string() + &new);
        rows[n].name = name.unwrap_or_else(|| rows[n].name.clone());
    }
}

/// Every place where it's found, with what the pattern makes of it. The text around it stays. And what was found where, in the old name.
fn replace(re: &Regex, with: &Pattern, file: &Filling) -> (blaze_pattern::Filled, Vec<Spot>) {
    let mut spots = Vec::new();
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
            has: file.has,
            stem: file.stem,
            counter: file.counter.clone(),
            found: found.iter().map(|m| m.map(|m| m.as_str())).collect(),
            named: re
                .capture_names()
                .flatten()
                .map(|n| (n.to_lowercase(), found.name(n).map(|m| m.as_str())))
                .collect(),
        };
        let groups = found.iter().enumerate();
        spots.extend(groups.filter_map(|(group, m)| {
            let at = m?.range();
            (!at.is_empty()).then_some(Spot { at, group })
        }));
        let mut filled = with.fill(&one);
        let new = filled.parts.last().map_or(0, String::len);
        let mut parts = std::mem::take(&mut filled.parts).into_iter();
        push(&mut all, &parts.next().unwrap_or_default());
        let more = parts.len() > 0;
        all.parts.extend(parts);
        // What came before is in a folder then.
        if more {
            all.found.clear();
        }
        let name = all.parts.last().map_or(0, String::len);
        all.found.push((name - new..name, 0));
        all.found.extend(
            filled
                .found
                .into_iter()
                .map(|(at, n)| (at.start + name - new..at.end + name - new, n)),
        );
        all.missing.extend(filled.missing);
        all.unknown.extend(filled.unknown);
    }
    push(&mut all, &file.stem[at..]);
    (all, spots)
}

/// A row for what a pattern made of a file, before anybody has looked whether the name is taken.
fn row(
    file: &File,
    mut filled: blaze_pattern::Filled,
    ending: &str,
    longest: &str,
    capitals: Capitals,
    rules: Rules,
) -> Row {
    if let Some(field) = filled.missing.first() {
        return Row::stays(file, Some(Mark::Missing(field.clone())));
    }
    let raw = capitals.write(&filled.parts.pop().unwrap_or_default());
    let name = tidy(&raw, rules);
    // What's coloured is still where it was if only something at the ends went away. Letters that got longer or shorter move it, and then nothing is coloured.
    let moved = name.as_ref().and_then(|n| raw.find(n.as_str()));
    let Some((name, short)) = name.and_then(|n| fit_together(&n, "", longest, rules)) else {
        return Row::stays(file, Some(Mark::Empty));
    };
    let folders = filled.parts.iter();
    let folders = folders.filter_map(|f| tidy(&capitals.write(f), rules));
    let folders = folders.filter_map(|f| Some(fit(&f, "", rules)?.0));
    Row {
        folders: folders.collect(),
        placed: placed(filled.found, moved, &name),
        name: name + ending,
        number: None,
        mark: short.then_some(Mark::Shortened),
        found: Vec::new(),
    }
}

/// The coloured parts in a name of which so many bytes at the beginning went away.
fn placed(found: Vec<(Range<usize>, usize)>, moved: Option<usize>, name: &str) -> Vec<Spot> {
    let Some(moved) = moved else {
        return Vec::new();
    };
    let spot = |(at, group): (Range<usize>, usize)| {
        let at = at.start.saturating_sub(moved)..at.end.saturating_sub(moved).min(name.len());
        let whole =
            at.start < at.end && name.is_char_boundary(at.start) && name.is_char_boundary(at.end);
        whole.then_some(Spot { at, group })
    };
    found.into_iter().filter_map(spot).collect()
}

#[cfg(test)]
#[path = "rename_many_tests.rs"]
mod tests;
