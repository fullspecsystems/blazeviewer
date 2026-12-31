//! Give many files their new names (task #369), on a worker. Nothing is ever replaced, and whatever happens in between, every file has its old
//! name or its new one. The plan is made elsewhere ([`crate::rename_many`]). This does it, asks when something goes wrong, and tells what was done,
//! so that Undo can do the same the other way round.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use blaze_pattern::{order, Step};

use crate::file_stamp::{Asked, FileStamp};
use crate::rename_list::{List, Which};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

impl Move {
    fn back(&self) -> Move {
        Move {
            from: self.to.clone(),
            to: self.from.clone(),
        }
    }
}

/// What belongs together: a photo, its film and its settings. All of them get their new names, or none does.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Unit {
    /// The names it leaves and takes, as a disk compares them and without endings.
    pub leaves: String,
    pub takes: String,
    /// The one that a message is about comes first.
    pub files: Vec<Move>,
    /// How many of them somebody has selected. None: it's what was left neither here nor there, and some of it may have its old name after all.
    pub counts: usize,
}

impl Unit {
    /// The same the other way round, for Undo.
    pub fn back(&self) -> Unit {
        Unit {
            leaves: self.takes.clone(),
            takes: self.leaves.clone(),
            files: self.files.iter().map(Move::back).collect(),
            counts: self.counts,
        }
    }

    /// Its names end with a slash, as [`crate::rename_many`] makes them.
    pub fn is_folder(&self) -> bool {
        self.leaves.ends_with('/')
    }

    fn name(&self) -> String {
        let name = self.files.first().and_then(|m| m.from.file_name());
        name.unwrap_or_default().to_string_lossy().into_owned()
    }
}

/// Something went wrong with one file, and somebody has to say what now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub name: String,
    pub why: String,
    /// How many files have their new names.
    pub done: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Skip,
    /// This one, and every other one with the same problem.
    SkipAlike,
    Again,
    Stop,
}

/// What came of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub renamed: Vec<Unit>,
    /// New folders, the outer ones first.
    pub made: Vec<PathBuf>,
    /// These keep their old names, and why.
    pub skipped: Vec<(String, String)>,
    /// What those with their new names are now, by these names, for the Undo.
    pub(crate) are: Asked,
    /// Somebody has stopped it, so there may be some that nobody has come to.
    pub stopped: bool,
}

impl Outcome {
    pub fn count(&self) -> usize {
        self.renamed.iter().map(|u| u.counts).sum()
    }
}

/// How it speaks to whoever has started it.
pub struct Talk<'a> {
    /// What the files were when their new names were on screen, or for an Undo when they got them.
    pub(crate) asked: Option<&'a Asked>,
    pub stop: &'a AtomicBool,
    /// How many files have their new names.
    pub progress: &'a mut dyn FnMut(usize),
    pub ask: &'a mut dyn FnMut(Question) -> Answer,
}

const STILL_THERE: &str = "Another file still has that name.";
/// As when a drive is pulled out. Then it's the same with all the others.
const FOLDER_GONE: &str = "Its folder isn't there anymore.";
const ANOTHER: &str = "Something else has its old name now.";
const LOCKED: &str = "It's locked in Finder.";

/// Why something couldn't be done, in words for the person.
fn words(e: &io::Error) -> String {
    let in_use = cfg!(windows) && e.raw_os_error() == Some(32);
    match e.kind() {
        _ if in_use => "Another program is using it.".into(),
        io::ErrorKind::AlreadyExists => "Something with that name is there already.".into(),
        io::ErrorKind::NotFound => "It isn't there anymore.".into(),
        io::ErrorKind::PermissionDenied => "You don't have permission to change it.".into(),
        io::ErrorKind::ReadOnlyFilesystem => "The disk can't be written to.".into(),
        io::ErrorKind::StorageFull => "The disk is full.".into(),
        io::ErrorKind::InvalidFilename => "The disk doesn't take the new name.".into(),
        io::ErrorKind::CrossesDevices => "The new folder is on another disk.".into(),
        io::ErrorKind::NotADirectory => "A file is where its new folder should be.".into(),
        io::ErrorKind::Other if e.get_ref().is_some() => e.to_string(),
        _ => format!("The disk said: {e}"),
    }
}

/// The disk. Tests have one that fails when they want.
pub(crate) trait Disk {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
}

pub(crate) struct Real;

impl Disk for Real {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        for path in [from, to] {
            crate::delete::not_in_a_photo_library(path).map_err(io::Error::other)?;
        }
        match crate::rename::respelled(from, to) {
            // It would only be in its own way.
            true => std::fs::rename(from, to),
            false => crate::rename::rename_no_replace(from, to),
        }?;
        // A name with a folder in it, into one that's there already and may be open to others (task #429).
        if let Some(folder) = from.parent() {
            crate::rights::after_a_move(folder, to);
        }
        Ok(())
    }
}

/// Do it. `list`: where it's written down for the case that Blaze ends in the middle.
pub fn run(units: &[Unit], talk: &mut Talk, list: Option<&mut List>) -> Outcome {
    run_on(&mut Real, units, talk, list)
}

/// The steps in their order. What has to be done in one go is together: a circle, or a single unit.
pub(crate) fn blocks(units: &[Unit]) -> Vec<Vec<Step>> {
    let names: Vec<(&str, &str)> = units
        .iter()
        .map(|u| (u.leaves.as_str(), u.takes.as_str()))
        .collect();
    let mut blocks: Vec<Vec<Step>> = Vec::new();
    let mut circle = false;
    for step in order(&names) {
        let begins = matches!(step, Step::Aside(_));
        let ends = matches!(step, Step::Back(_));
        match blocks.last_mut().filter(|_| circle) {
            Some(block) => block.push(step),
            None => blocks.push(vec![step]),
        }
        circle = begins || circle && !ends;
    }
    blocks
}

/// Something random for the names in between, so that they're nobody else's, not even those that an earlier crash has left.
pub(crate) fn new_tag() -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = std::hash::RandomState::new().build_hasher().finish();
    format!("{:08x}", random as u32)
}

/// A name in between, beside the old one.
pub(crate) fn aside(from: &Path, tag: &str, n: usize) -> PathBuf {
    let ending = from
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    from.with_file_name(format!(
        "Blaze is renaming this {tag}-{n}{}",
        ending.unwrap_or_default()
    ))
}

/// The single renames of a step.
pub(crate) fn moves(units: &[Unit], step: &Step, tag: &str) -> Vec<Move> {
    let (Step::Rename(n) | Step::Aside(n) | Step::Back(n)) = *step;
    let one = |(i, m): (usize, &Move)| match step {
        Step::Rename(_) => m.clone(),
        Step::Aside(_) => Move {
            from: m.from.clone(),
            to: aside(&m.from, tag, i),
        },
        Step::Back(_) => Move {
            from: aside(&m.from, tag, i),
            to: m.to.clone(),
        },
    };
    units[n].files.iter().enumerate().map(one).collect()
}

pub(crate) fn unit_of(step: &Step) -> usize {
    let (Step::Rename(n) | Step::Aside(n) | Step::Back(n)) = *step;
    n
}

pub(crate) fn run_on(
    disk: &mut dyn Disk,
    units: &[Unit],
    talk: &mut Talk,
    mut list: Option<&mut List>,
) -> Outcome {
    let mut out = Outcome::default();
    let tag = list.as_ref().map_or_else(new_tag, |l| l.tag.clone());
    // Whoever keeps their name, and so is in the way of whoever wanted it.
    let mut kept: HashSet<&str> = HashSet::new();
    let mut skip_alike: HashSet<String> = HashSet::new();
    let mut done = 0;
    for (n, block) in blocks(units).iter().enumerate() {
        let mut inside: Vec<usize> = block.iter().map(unit_of).collect();
        inside.sort_unstable();
        inside.dedup();
        let why = loop {
            if talk.stop.load(Ordering::Relaxed) {
                out.stopped = true;
                break None;
            }
            // In a circle everybody waits for one of the others.
            if block.len() == 1 && kept.contains(units[inside[0]].takes.as_str()) {
                break Some((inside[0], STILL_THERE.to_string()));
            }
            // One rename needs no notes of its own: it's done, or it isn't.
            let several = block.len() > 1 || units[inside[0]].files.len() > 1;
            let mut note = |renames| {
                if let Some(list) = list.as_mut().filter(|_| several) {
                    list.within(n, renames);
                }
            };
            let went = one_go(
                disk,
                units,
                block,
                &tag,
                &mut out.made,
                talk.asked,
                &mut note,
            );
            let Err((who, e, stuck)) = went else {
                for &i in &inside {
                    done += units[i].counts;
                    out.renamed.push(units[i].clone());
                }
                if let Some(list) = &mut list {
                    list.done(n);
                }
                (talk.progress)(done);
                break None;
            };
            let mut why = words(&e);
            // The system says no more than that somebody mayn't, and everywhere else Blaze knows better (Fabio, 2026-12-31).
            let mut from = units[who].files.iter().map(|m| m.from.as_path());
            if e.kind() == io::ErrorKind::PermissionDenied && from.any(crate::delete::is_locked) {
                why = LOCKED.into();
            }
            if !stuck.is_empty() {
                // It couldn't even be put back, as when a drive is pulled out. Undo knows where these are.
                let odd = Unit {
                    leaves: units[who].leaves.clone(),
                    takes: units[who].takes.clone(),
                    files: stuck,
                    counts: 0,
                };
                out.renamed.push(odd);
                out.skipped.push((units[who].name(), why));
                out.stopped = true;
                return out;
            }
            if skip_alike.contains(&why) {
                break Some((who, why));
            }
            let question = Question {
                name: units[who].name(),
                why: why.clone(),
                done,
            };
            match (talk.ask)(question) {
                Answer::Again => {}
                Answer::Skip if why != FOLDER_GONE => break Some((who, why)),
                Answer::Skip | Answer::SkipAlike => {
                    skip_alike.insert(why.clone());
                    break Some((who, why));
                }
                Answer::Stop => {
                    out.stopped = true;
                    break None;
                }
            }
        };
        if out.stopped {
            break;
        }
        if let Some((who, why)) = why {
            for &i in &inside {
                kept.insert(&units[i].leaves);
                let why = if i == who {
                    why.clone()
                } else {
                    STILL_THERE.into()
                };
                out.skipped.push((units[i].name(), why));
            }
            if let Some(list) = &mut list {
                list.skipped(n);
            }
        }
    }
    // Folders for files that didn't come after all.
    let used = |folder: &PathBuf| {
        out.renamed
            .iter()
            .flat_map(|u| &u.files)
            .any(|m| m.to.starts_with(folder))
    };
    let (made, unused): (Vec<PathBuf>, Vec<PathBuf>) =
        std::mem::take(&mut out.made).into_iter().partition(used);
    remove_empty(&unused);
    out.made = made;
    out
}

/// Which unit it was, why, and what's now neither here nor there because it couldn't be put back.
type Failed = (usize, io::Error, Vec<Move>);

/// All of a block, or nothing of it. `note` hears how many of its renames are done.
fn one_go(
    disk: &mut dyn Disk,
    units: &[Unit],
    block: &[Step],
    tag: &str,
    made: &mut Vec<PathBuf>,
    asked: Option<&Asked>,
    note: &mut dyn FnMut(usize),
) -> Result<(), Failed> {
    let mut done: Vec<Move> = Vec::new();
    for step in block {
        for one in moves(units, step, tag) {
            let folder = one.to.parent().unwrap_or(Path::new(""));
            // The disk had gone when these were renamed, and couldn't say whether they were.
            let is_there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
            let odd = units[unit_of(step)].counts == 0;
            if odd && !is_there(&one.from) && is_there(&one.to) {
                continue;
            }
            // Before a folder is made: where a drive was, there mustn't be one of ours.
            // One that has a name in between is ours already.
            let first = !matches!(step, Step::Back(_));
            let still = || match asked.filter(|_| first) {
                Some(asked) => is_the_one(asked, &one.from),
                None => Ok(()),
            };
            let result = match look_for(&one.from)
                .and_then(|()| still())
                .and_then(|()| make_folder(folder, made))
            {
                Ok(()) => rename_and_look(disk, &one),
                Err(e) => Err((e, false)),
            };
            let Err((e, unsure)) = result else {
                done.push(one);
                note(done.len());
                continue;
            };
            let mut stuck: Vec<Move> = unsure.then(|| one.clone()).into_iter().collect();
            for (n, one) in done.iter().enumerate().rev() {
                if rename_and_look(disk, &one.back()).is_err() {
                    stuck.push(one.clone());
                } else if stuck.is_empty() {
                    note(n);
                }
            }
            return Err((unit_of(step), e, stuck));
        }
    }
    Ok(())
}

/// Whether the file is the one that somebody has seen with its new name. Edited or not, but not another one in its place: that keeps its name.
fn is_the_one(asked: &Asked, file: &Path) -> io::Result<()> {
    let was = asked.was(file).seen;
    let another = |was: FileStamp| FileStamp::of(file).is_some_and(|now| !was.is_the_one(now));
    match was.is_some_and(another) {
        true => Err(io::Error::other(ANOTHER)),
        false => Ok(()),
    }
}

/// A disk that goes away can say that it couldn't, and it did (a memory card that was pulled out, Fabio, 2026-12-29). So look. `true`: nobody can
/// say which of the two names it has.
fn rename_and_look(disk: &mut dyn Disk, one: &Move) -> Result<(), (io::Error, bool)> {
    let was = Which::of(&one.from);
    let Err(e) = disk.rename(&one.from, &one.to) else {
        return Ok(());
    };
    let Some(was) = was.filter(|_| std::fs::symlink_metadata(&one.from).is_err()) else {
        return Err((e, false));
    };
    if Which::of(&one.to).is_some_and(|now| now.is(&was)) {
        return Ok(());
    }
    // Somebody has deleted it at this very moment, and its folder is there.
    let gone = e.kind() == io::ErrorKind::NotFound && is_folder_there(&one.from);
    Err((e, !gone))
}

fn is_folder_there(file: &Path) -> bool {
    std::fs::metadata(file.parent().unwrap_or(Path::new(""))).is_ok()
}

/// Whether it's there at all, and if it isn't, whether anything of it is.
fn look_for(file: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(file) {
        Ok(_) => Ok(()),
        Err(e) if is_folder_there(file) => Err(e),
        Err(_) => Err(io::Error::other(FOLDER_GONE)),
    }
}

fn make_folder(folder: &Path, made: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut missing: Vec<&Path> = Vec::new();
    for at in folder.ancestors() {
        match std::fs::metadata(at) {
            Ok(about) if about.is_dir() => break,
            Ok(_) => return Err(io::ErrorKind::NotADirectory.into()),
            // A link to nowhere is in the way, too.
            Err(_) if std::fs::symlink_metadata(at).is_ok() => {
                return Err(io::ErrorKind::NotADirectory.into())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(at),
            Err(e) => return Err(e),
        }
    }
    for at in missing.into_iter().rev() {
        match std::fs::create_dir(at) {
            Ok(()) => made.push(at.to_path_buf()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && at.is_dir() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Folders that were made for this, once they're empty again. One with anything in it stays, whatever that is.
pub fn remove_empty(made: &[PathBuf]) {
    for folder in made.iter().rev() {
        let _ = std::fs::remove_dir(folder);
    }
}

#[cfg(test)]
#[path = "rename_batch_tests.rs"]
mod tests;
