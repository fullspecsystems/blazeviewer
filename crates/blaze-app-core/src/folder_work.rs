//! What Blaze does with whole folders (task #360): make one, give one another name, move, copy and delete it. The work is done by the
//! Quick Sort worker, in line with the commands for files, so they can't get in each other's way.
//!
//! **Nothing here deletes a folder for good.** One goes to the Trash whole or stays where it is. A copy is made under a name of its own
//! and only gets the real one when all of it is there. A move to another drive is a copy, and then the first one goes to the Trash.
//!
//! [`Moved`] is what follows from another name: every path that begins with the old one begins with the new one now.

use crate::app_core_impl::compare::path_id;
use crate::delete::{not_in_a_photo_library, NotTrashed, RestoreHandle};
use crate::file_stamp::FileStamp;
use crate::folder_contents::Contents;
use crate::quick_sort::{io_text, same_folder, trash_one, Binned, GONE, TAKEN, THERE_ALREADY};
use crate::rename::{rename_no_replace, respelled, twin_name};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub enum FolderWork {
    /// A new one in `parent`, called that, or that with a number if the name is taken.
    New {
        parent: PathBuf,
        name: String,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// The undo of a new one. Only while there's nothing in it.
    Remove {
        at: PathBuf,
    },
    /// Into another folder. If there's one of that name, it gets a number.
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    /// The undo of a move to another drive: the first one comes back from the Trash, and then the copy goes there.
    TakeBack {
        copy: PathBuf,
        at: PathBuf,
        handle: RestoreHandle,
    },
    Copy {
        from: PathBuf,
        to: PathBuf,
    },
    Trash {
        at: PathBuf,
    },
    Restore {
        at: PathBuf,
        handle: RestoreHandle,
    },
}

/// What came of it.
#[derive(Default)]
pub(crate) struct Done {
    /// Where the folder is now, or was.
    pub at: PathBuf,
    /// The one in the Trash, if it can be brought back.
    pub handle: Option<RestoreHandle>,
    /// Which one it is there. Only for one that somebody has thrown away.
    pub noted: Option<Box<crate::trashed::Noted>>,
    /// It was to be moved to another drive, and the first one couldn't go to the Trash. Now there are two.
    pub stayed: bool,
    /// Its drive had no Trash after all, and it's gone.
    pub for_good: bool,
    /// It was moved to another drive, so what's at `at` is a copy.
    pub copied: bool,
    /// What an Undo has to find there.
    pub is: Expects,
}

/// What has to be at the place where something is done with a folder. Otherwise another program has been there, and nothing happens.
#[derive(Clone, Default, Debug)]
pub struct Expects {
    pub(crate) seen: Option<FileStamp>,
    /// It's a copy that's taken back: with everything in it as it was made, and nothing more. It may be somebody's work by now.
    pub(crate) holds: Option<Contents>,
}

impl Expects {
    pub(crate) fn seen(path: &Path) -> Self {
        Self {
            seen: FileStamp::of(path),
            holds: None,
        }
    }

    #[cfg(test)]
    fn a_copy(path: &Path, stop: &AtomicBool) -> Self {
        Self {
            seen: FileStamp::of(path),
            holds: Some(Contents::of(path, stop)),
        }
    }

    /// A copy of `from` that has just got its name. `copied`: which folder that was, and what was in it before that, when nobody else knew of it. Also says whether
    /// that's what is in there now. If somebody has put something into it already, or something else in the place of one of its files, that isn't ours, and an Undo
    /// finds another folder than the one it made.
    fn a_copy_of(path: &Path, from: &Path, copied: &Copied, stop: &AtomicBool) -> (Self, bool) {
        #[cfg(test)]
        if let Some(somebody_does) = AFTER_THE_COPY.take() {
            somebody_does();
        }
        let (seen, there) = (FileStamp::of(path), Contents::of(path, stop));
        let ours = copied.seen.zip(seen).is_some_and(|(a, b)| a.is_the_one(b));
        // Some shares call the files by other numbers when the folder around them gets another name. Then somebody has to read all of it.
        let as_made = ours && copied.made.is_like(&there)
            || copied.made.is_alike(&there)
                && crate::folder_contents::same_bytes(from, path, stop)
                && FileStamp::is_still(path, seen);
        let is = Self {
            seen: if as_made { seen } else { copied.seen },
            holds: Some(match as_made {
                true => there,
                false => copied.made.clone(),
            }),
        };
        (is, as_made)
    }

    /// A folder that has just got this name, on its own drive. `before`: what it was. If there's another one by now, that isn't ours.
    fn named(before: Option<FileStamp>, at: &Path) -> Self {
        let there = FileStamp::of(at);
        let ours = |(a, b): (FileStamp, FileStamp)| a.is_the_one(b) || a.looks_like(b);
        let seen = if before.zip(there).is_some_and(ours) {
            there
        } else {
            before
        };
        Self { seen, holds: None }
    }

    /// Right before something is done with it.
    fn met_by(&self, path: &Path, stop: &AtomicBool) -> Result<(), String> {
        if FileStamp::changed(path, self.seen) {
            return Err(ANOTHER.into());
        }
        let as_made = |holds: &Contents| holds.is_like(&Contents::of(path, stop));
        match self.holds.as_ref().is_none_or(as_made) {
            true => Ok(()),
            false => Err(EDITED.into()),
        }
    }
}

impl Done {
    fn at(at: PathBuf) -> Self {
        Self {
            at,
            handle: None,
            noted: None,
            stayed: false,
            for_good: false,
            copied: false,
            is: Expects::default(),
        }
    }

    /// `before`: what it was, just before it went.
    fn gone(at: PathBuf, binned: Binned, before: Option<FileStamp>) -> Self {
        let for_good = matches!(binned, Binned::ForGood);
        let handle = binned.handle();
        Self {
            noted: handle
                .as_ref()
                .and_then(|h| crate::delete::note(h, before))
                .map(Box::new),
            handle,
            for_good,
            ..Self::at(at)
        }
    }
}

#[derive(Clone)]
pub(crate) struct FolderJob {
    pub work: FolderWork,
    pub batch: u64,
    /// Somebody was asked about it, or typed a name for it.
    pub asked: Option<crate::file_stamp::Asked>,
    /// For an Undo it's known. Otherwise the queue looks when the command is given.
    pub expects: Option<Expects>,
}

impl FolderJob {
    pub fn new(work: FolderWork, batch: u64) -> Self {
        Self {
            work,
            batch,
            asked: None,
            expects: None,
        }
    }

    /// **On the queue's thread.** What the folder is now, or was when somebody was asked.
    pub fn note(&mut self) {
        if self.expects.is_some() {
            return;
        }
        let at = self.work.path();
        self.expects = Some(match &self.asked {
            Some(asked) => Expects {
                seen: asked.was(&at).seen,
                holds: None,
            },
            None => Expects::seen(&at),
        });
    }
}

/// How an Undo takes back what was done with a folder.
#[derive(Clone)]
pub struct FolderBack {
    pub(crate) work: FolderWork,
    pub(crate) expects: Expects,
}

/// The place that a folder should go back to. Undo tries once more when it's there again.
pub(crate) const AWAY: &str = "The place it was in isn't there right now.";
/// No question whether to delete it for good, as for a file.
pub(crate) const STAYS: &str = if cfg!(target_os = "windows") {
    "This drive has no Recycle Bin, so it stays."
} else {
    "This drive has no Trash, so it stays."
};
pub(crate) const ANOTHER: &str = "Another folder is in its place now.";
pub(crate) const EDITED: &str = "Something in it has changed since, so it stays.";
pub(crate) const LIBRARY: &str = "There's a photo library in it.";
pub(crate) const TOO_MUCH: &str =
    "It would take too long to check it for a photo library, so nothing was changed.";
pub(crate) const UNREADABLE: &str =
    "There's a folder in it that Blaze can't look into, so it stays as it is.";
pub(crate) const INTO_ITSELF: &str = "A folder can't be put into itself.";
pub(crate) const NOT_EMPTY: &str = "There's something in that folder now, so it stays.";

/// What this system calls a folder that has no name yet.
pub(crate) const UNTITLED: &str = if cfg!(target_os = "macos") {
    "untitled folder"
} else if cfg!(target_os = "windows") {
    "New folder"
} else {
    "New Folder"
};

/// The next name to try: Finder counts "untitled folder 2", and Explorer "New folder (2)".
fn numbered(name: &str, n: usize) -> String {
    match n {
        1 => name.to_string(),
        n if cfg!(target_os = "macos") => format!("{name} {n}"),
        n => format!("{name} ({n})"),
    }
}

impl FolderWork {
    /// **Runs on the worker.** `stop`: Blaze is quitting, so a long copy ends and leaves nothing behind.
    pub(crate) fn run(&self, stop: &AtomicBool, expects: &Expects) -> Result<Done, String> {
        let done = self.run_with(stop, expects, trash_one, rename_no_replace);
        done.map_err(|e| match self {
            Self::Restore { at, .. } | Self::TakeBack { at, .. }
                if !crate::undo::folder_is_there(at) =>
            {
                format!("{AWAY} {e}")
            }
            // Somebody has made a new one of that name. It can go, and then Undo works, as with a file.
            Self::Restore { at, .. } if at.symlink_metadata().is_ok() => {
                format!("{} {e}", crate::quick_sort::TAKEN)
            }
            // Undo of a move is a rename back. Its drive may have been pulled out, and then it's worth another try, as with a single file.
            Self::Rename { from, to }
                if !(crate::undo::folder_is_there(from) && crate::undo::folder_is_there(to)) =>
            {
                format!("{AWAY} {e}")
            }
            Self::Move { from, .. } if !crate::undo::folder_is_there(from) => {
                format!("{AWAY} {e}")
            }
            _ => e,
        })
    }

    /// For what's there now.
    #[cfg(test)]
    fn run_now(&self, stop: &AtomicBool) -> Result<Done, String> {
        let expects = match self {
            Self::TakeBack { copy, .. } => Expects::a_copy(copy, stop),
            _ => Expects::seen(&self.path()),
        };
        self.run(stop, &expects)
    }

    /// With the Trash and the renaming given, so that a test can have another drive.
    fn run_with(
        &self,
        stop: &AtomicBool,
        expects: &Expects,
        trash: impl Fn(&Path) -> Result<Binned, NotTrashed>,
        rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<Done, String> {
        match self {
            Self::Trash { at } => {
                a_folder(at)?;
                no_library(at, stop)?;
                expects.met_by(at, stop)?;
                let before = FileStamp::of(at);
                let binned = trash(at).map_err(|e| match e {
                    NotTrashed::NoBin(e) | NotTrashed::Stopped(e) => format!("{STAYS} {e}"),
                    NotTrashed::Failed(e) => e,
                })?;
                Ok(Done::gone(at.clone(), binned, before))
            }
            Self::Restore { at, handle } => {
                crate::delete::restore(handle.clone())?;
                Ok(Done::at(at.clone()))
            }
            Self::Copy { from, to } => {
                into_another(from, to, stop)?;
                let beside = from.parent() == to.parent();
                let called = |name: &str, n: usize| match beside {
                    true => twin_name(name, n as u32),
                    false => numbered(name, n),
                };
                expects.met_by(from, stop)?;
                let (at, copied) = first_free_of(to, called, |at| copy_tree(from, at, stop))?;
                let (is, _) = Expects::a_copy_of(&at, from, &copied, stop);
                Ok(Done { is, ..Done::at(at) })
            }
            Self::Move { from, to } => {
                into_another(from, to, stop)?;
                let places = from.parent().zip(to.parent());
                if places.is_some_and(|(a, b)| same_folder(a, b)) {
                    return Err(THERE_ALREADY.into());
                }
                expects.met_by(from, stop)?;
                let moved = first_free(to, |at| match rename(from, at) {
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(TAKEN.into()),
                    Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => Err(TAKEN.into()),
                    Err(e) if e.kind() == ErrorKind::CrossesDevices => Ok(false),
                    other => other.map(|()| true).map_err(|e| e.to_string()),
                });
                let (at, moved) = moved?;
                if moved {
                    // The rights its new folder passes on, to all that's in it, as Explorer gives them (task #429).
                    if let Some(folder) = from.parent() {
                        crate::rights::after_a_move(folder, &at);
                    }
                    return Ok(Done {
                        is: Expects::named(expects.seen, &at),
                        ..Done::at(at)
                    });
                }
                let (at, copied) = first_free(to, |at| copy_tree(from, at, stop))?;
                // All of it is over there, and somebody looks whether it still is. The first one isn't removed, but goes to the Trash of its own drive. If
                // something was put into it or edited meanwhile, that isn't over there, and it stays.
                let (is, all_there) = Expects::a_copy_of(&at, from, &copied, stop);
                let as_copied = all_there
                    && copied.from.is_like(&Contents::of(from, stop))
                    && FileStamp::is_still(from, expects.seen)
                    && FileStamp::is_still(&at, is.seen);
                let trashed = as_copied.then(|| trash(from).ok()).flatten();
                Ok(Done {
                    stayed: trashed.is_none(),
                    for_good: matches!(trashed, Some(Binned::ForGood)),
                    handle: trashed.and_then(Binned::handle),
                    copied: true,
                    is,
                    ..Done::at(at)
                })
            }
            Self::TakeBack { copy, at, handle } => {
                crate::delete::restore(handle.clone())?;
                // Both are there if that fails, or if somebody has worked in the copy, and nothing is lost.
                let stayed = expects.met_by(copy, stop).is_err() || trash(copy).is_err();
                Ok(Done {
                    stayed,
                    ..Done::at(at.clone())
                })
            }
            Self::New { parent, name } => {
                not_in_a_photo_library(&parent.join(name))?;
                for n in 1..10_000 {
                    let at = parent.join(numbered(name, n));
                    match std::fs::create_dir(&at) {
                        Ok(()) => {
                            return Ok(Done {
                                is: Expects::seen(&at),
                                ..Done::at(at)
                            })
                        }
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e.to_string()),
                    }
                }
                Err(TAKEN.into())
            }
            Self::Rename { from, to } => {
                not_in_a_photo_library(from)?;
                not_in_a_photo_library(to)?;
                a_folder(from)?;
                no_library(from, stop)?;
                expects.met_by(from, stop)?;
                let done = match respelled(from, to) {
                    true => std::fs::rename(from, to),
                    false => rename_no_replace(from, to),
                };
                done.map_err(|e| match e.kind() {
                    ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => TAKEN.into(),
                    _ => e.to_string(),
                })?;
                // The undo of a move is a rename, too, and what's back in its old folder has that one's rights again (Armin, task #429).
                if let Some(folder) = from.parent() {
                    crate::rights::after_a_move(folder, to);
                }
                Ok(Done {
                    is: Expects::named(expects.seen, to),
                    ..Done::at(to.clone())
                })
            }
            Self::Remove { at } => {
                expects.met_by(at, stop)?;
                let gone = std::fs::remove_dir(at).map(|()| Done::at(at.clone()));
                gone.map_err(|e| {
                    match std::fs::read_dir(at).is_ok_and(|mut d| d.next().is_some()) {
                        true => NOT_EMPTY.into(),
                        false => e.to_string(),
                    }
                })
            }
        }
    }

    /// Another folder has another name, and these may be in it.
    pub(crate) fn follow(&mut self, m: &Moved) {
        // It gives this folder its old name back, whatever it's called by then. So only where that is can change, and not the name.
        let place = |to: &mut PathBuf| {
            let name = to.file_name().map(|n| n.to_os_string());
            let parent = to.parent().and_then(|p| m.path(p));
            if let (Some(name), Some(parent)) = (name, parent) {
                *to = parent.join(name);
            }
        };
        match self {
            Self::New { parent, .. } => _ = m.follow(parent),
            Self::Remove { at } | Self::Trash { at } => _ = m.follow(at),
            Self::Rename { from, to } | Self::Move { from, to } | Self::Copy { from, to } => {
                m.follow(from);
                place(to);
            }
            Self::Restore { at, handle } => {
                place(at);
                handle.follow(m);
            }
            Self::TakeBack { copy, at, handle } => {
                m.follow(copy);
                place(at);
                handle.follow(m);
            }
        }
    }

    /// For one that waits by itself, because the place it goes back to was away.
    pub(crate) fn undo_label(&self) -> String {
        let name = crate::fs_tree::display_name(&self.path());
        match self {
            Self::Restore { .. } => format!("Undo Delete {name}"),
            Self::TakeBack { .. } => format!("Undo Move {name}"),
            Self::Rename { from, to } if from.parent() != to.parent() => {
                format!("Undo Move {name}")
            }
            Self::Rename { .. } => format!("Undo Rename {name}"),
            _ => "Undo".into(),
        }
    }

    /// The folder it's about, as it's called before that.
    pub(crate) fn path(&self) -> PathBuf {
        match self {
            Self::New { parent, name } => parent.join(name),
            Self::Rename { from, .. } | Self::Move { from, .. } | Self::Copy { from, .. } => {
                from.clone()
            }
            Self::Remove { at } | Self::Trash { at } => at.clone(),
            Self::Restore { at, .. } | Self::TakeBack { at, .. } => at.clone(),
        }
    }
}

/// A folder, and not a link to one, or what has come to its place.
fn a_folder(path: &Path) -> Result<(), String> {
    not_in_a_photo_library(path)?;
    match std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        true => Ok(()),
        false => Err(GONE.into()),
    }
}

/// So long somebody looks for a photo library. This computer's own drive has a hundred thousand folders looked into by then, and a share may not.
const LOOKS: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether the folder has a photo library in it, however deep, as Pictures mostly does. Blaze changes nothing in one, and a folder takes along what's in it. All of it is
/// looked into, or nothing happens.
fn no_library(folder: &Path, stop: &AtomicBool) -> Result<(), String> {
    no_library_for(LOOKS, folder, stop)
}

#[cfg(test)]
thread_local! {
    static FLINT_DENIED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn no_library_for(
    long: std::time::Duration,
    folder: &Path,
    stop: &AtomicBool,
) -> Result<(), String> {
    let since = std::time::Instant::now();
    let mut next = std::collections::VecDeque::from([folder.to_path_buf()]);
    while let Some(folder) = next.pop_front() {
        go_on(stop)?;
        if since.elapsed() > long {
            return Err(TOO_MUCH.into());
        }
        #[cfg(not(test))]
        let listing = std::fs::read_dir(&folder);
        #[cfg(test)]
        let listing = if FLINT_DENIED.with(|v| v.borrow().as_ref() == Some(&folder)) {
            Err(std::io::Error::from(ErrorKind::PermissionDenied))
        } else {
            std::fs::read_dir(&folder)
        };
        // Nobody knows what's in one that can't be read, and the photo library that somebody else has locked is just that (Flint, 2026-12-30). One that has gone
        // meanwhile has nothing in it.
        let inside = match listing {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Err(UNREADABLE.into()),
            Ok(inside) => inside,
        };
        for entry in inside {
            let entry = entry.map_err(|_| UNREADABLE)?;
            if !entry.file_type().map_err(|_| UNREADABLE)?.is_dir() {
                continue;
            }
            let path = entry.path();
            if blaze_source::is_photo_library(&path) {
                return Err(LIBRARY.into());
            }
            next.push_back(path);
        }
    }
    Ok(())
}

/// Whether nobody has stopped it, and Blaze isn't quitting.
fn go_on(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        return Err("Blaze was quitting.".into());
    }
    match crate::copying::is_stopped() {
        true => Err(crate::copying::STOPPED.into()),
        false => Ok(()),
    }
}

/// Before a folder is moved or copied: both ends are what they should be, and it doesn't go into itself, also by way of a link.
fn into_another(from: &Path, to: &Path, stop: &AtomicBool) -> Result<(), String> {
    a_folder(from)?;
    no_library(from, stop)?;
    not_in_a_photo_library(to)?;
    let parent = to.parent().ok_or(GONE)?;
    let real = |p: &Path| p.canonicalize().map_err(|e| e.to_string());
    match real(parent)?.starts_with(real(from)?) {
        true => Err(INTO_ITSELF.into()),
        false => Ok(()),
    }
}

/// Do it with that name, or with the next one that's free. `Err(TAKEN)` asks for the next.
fn first_free<T>(
    to: &Path,
    work: impl FnMut(&Path) -> Result<T, String>,
) -> Result<(PathBuf, T), String> {
    first_free_of(to, numbered, work)
}

fn first_free_of<T>(
    to: &Path,
    called: impl Fn(&str, usize) -> String,
    mut work: impl FnMut(&Path) -> Result<T, String>,
) -> Result<(PathBuf, T), String> {
    let name = crate::fs_tree::display_name(to);
    for n in 1..10_000 {
        let at = to.with_file_name(called(&name, n));
        if std::fs::symlink_metadata(&at).is_ok() {
            continue;
        }
        match work(&at) {
            Err(e) if e.starts_with(TAKEN) => {} // somebody was quicker
            Err(e) => return Err(e),
            Ok(t) => return Ok((at, t)),
        }
    }
    Err(TAKEN.into())
}

#[cfg(test)]
thread_local! {
    /// What another program does as soon as the copy of a folder has its name.
    static AFTER_THE_COPY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// What was in a folder right before each of it was copied, and what's in the copy, from before anybody else could know of it.
#[derive(Debug)]
struct Copied {
    from: Contents,
    made: Contents,
    /// Which folder the copy is.
    seen: Option<FileStamp>,
}

/// Copy a folder with everything in it to `to`, which only appears when all of it is there. If that can't be, nothing of it stays.
fn copy_tree(from: &Path, to: &Path, stop: &AtomicBool) -> Result<Copied, String> {
    let temp = crate::export_worker::temp_path(to, "copy");
    // It mustn't be there yet, so what's removed below is only ever this.
    std::fs::create_dir(&temp).map_err(|e| e.to_string())?;
    crate::copying::a_folder();
    let mut copied = Contents::default();
    let within = Path::new("");
    let done = copy_into(from, &temp, within, &mut copied, stop).and_then(|()| {
        let (made, seen) = (Contents::of(&temp, stop), FileStamp::of(&temp));
        let named = rename_no_replace(&temp, to).map(|()| Copied {
            from: std::mem::take(&mut copied).sorted(),
            made,
            seen,
        });
        named.map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => TAKEN.into(),
            _ => e.to_string(),
        })
    });
    done.inspect_err(|_| crate::copying::take_away(&temp))
}

fn copy_into(
    from: &Path,
    to: &Path,
    within: &Path,
    copied: &mut Contents,
    stop: &AtomicBool,
) -> Result<(), String> {
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        go_on(stop)?;
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let (one, copy) = (entry.path(), to.join(entry.file_name()));
        let within = within.join(entry.file_name());
        copied.add(&within, &entry);
        // Nothing is in the copy that this hasn't put there. So if the name is taken, the drive takes two names for one, `IMG_1.JPG` and `IMG_1.jpg`: the second would replace the
        // first without a word, and after a move the first would only be in the Trash. The second half of a file, `._a.jpg`, comes along with its first by itself on some drives.
        let half = entry.file_name().as_encoded_bytes().starts_with(b"._");
        if !half && std::fs::symlink_metadata(&copy).is_ok() {
            let name = entry.file_name().to_string_lossy().into_owned();
            return Err(format!(
                "Two things in it would have the same name there: {name}"
            ));
        }
        if kind.is_dir() {
            std::fs::create_dir(&copy).map_err(|e| e.to_string())?;
            copy_into(&one, &copy, &within, copied, stop)?;
        } else if kind.is_symlink() {
            copy_link(&one, &copy).map_err(|e| e.to_string())?;
        } else if kind.is_file() {
            copy_file(&one, &copy)?;
        } else {
            return Err("There's something in it that can't be copied.".into());
        }
    }
    crate::copying::like_the_folder(from, to);
    // Last, because what's written into it changes its date, and it may not be writable at all.
    if let Ok(about) = std::fs::metadata(from) {
        if let (Ok(date), Ok(dir)) = (about.modified(), open_for_its_date(to)) {
            let _ = dir.set_modified(date);
        }
        let _ = std::fs::set_permissions(to, about.permissions());
    }
    Ok(())
}

pub(crate) fn open_for_its_date(folder: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const WRITE_ATTRIBUTES: u32 = 0x0100;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000; // or it's no folder that can be opened
        let mut how = std::fs::File::options();
        let how = how.access_mode(WRITE_ATTRIBUTES);
        how.custom_flags(BACKUP_SEMANTICS).open(folder)
    }
    #[cfg(not(windows))]
    std::fs::File::open(folder)
}

/// The first one stays, at least in the Trash, so nobody waits for the disk to have written each of them.
fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    let about = std::fs::metadata(from).map_err(|e| e.to_string())?;
    let written = crate::copying::copy(from, to).map_err(io_text)?;
    if written != about.len() {
        let all = about.len();
        return Err(format!("only {written} of {all} bytes arrived"));
    }
    // Linux doesn't carry the date over. A failure only costs the date.
    if let (Ok(date), Ok(file)) = (
        about.modified(),
        std::fs::File::options().write(true).open(to),
    ) {
        let _ = file.set_modified(date);
    }
    crate::copying::made_when(&about, to);
    Ok(())
}

/// The link itself, not what it leads to.
fn copy_link(from: &Path, to: &Path) -> std::io::Result<()> {
    let leads_to = std::fs::read_link(from)?;
    #[cfg(unix)]
    return std::os::unix::fs::symlink(leads_to, to);
    #[cfg(windows)]
    match std::fs::metadata(from).is_ok_and(|m| m.is_dir()) {
        true => std::os::windows::fs::symlink_dir(leads_to, to),
        false => std::os::windows::fs::symlink_file(leads_to, to),
    }
}

/// Folders that somebody's account or the system can't do without: a drive, the folders at its top, the home folder and what's above it, and
/// those that every account has in there. By the path alone, no drive is asked.
pub(crate) fn is_needed(folder: &Path) -> bool {
    static KNOWN: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let known = KNOWN.get_or_init(known_folders);
    needed(folder, home.as_deref().map(Path::new), known)
}

/// The folders that the system itself says it needs, or that somebody's account has, wherever they are. Documents may be on another drive or in OneDrive.
#[cfg(windows)]
fn known_folders() -> Vec<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::*;
    let all = [
        &FOLDERID_Windows,
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX86,
        &FOLDERID_ProgramData,
        &FOLDERID_UserProfiles,
        &FOLDERID_Public,
        &FOLDERID_Profile,
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Music,
        &FOLDERID_Videos,
        &FOLDERID_SkyDrive,
        &FOLDERID_LocalAppData,
        &FOLDERID_RoamingAppData,
    ];
    let path = |id: &windows::core::GUID| {
        // SAFETY: a string of the shell's, which is ours to free. No drive is asked.
        unsafe {
            let said = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let path = said.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(said.as_ptr().cast()));
            path
        }
    };
    all.into_iter().filter_map(path).collect()
}

#[cfg(not(windows))]
fn known_folders() -> Vec<PathBuf> {
    Vec::new()
}

/// One way to write a path: Windows takes `\\?\C:\users` for `C:\Users`, and on the Mac all of the disk can be reached by way of `/System/Volumes/Data` as well.
/// Most disks of both take capitals for small letters, and a folder too many that can't be deleted does no harm.
fn plainly(path: &Path) -> PathBuf {
    if cfg!(target_os = "linux") {
        return path.to_path_buf();
    }
    let text = path.to_string_lossy();
    let text = match cfg!(windows) {
        true => match text.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
        },
        false => match text.strip_prefix("/System/Volumes/Data/") {
            Some(rest) => format!("/{rest}"),
            None => text.to_string(),
        },
    };
    PathBuf::from(text.to_lowercase())
}

fn needed(folder: &Path, home: Option<&Path>, known: &[PathBuf]) -> bool {
    const OWN: [&str; 17] = [
        "Desktop",
        "Documents",
        "Downloads",
        "Movies",
        "Music",
        "Pictures",
        "Videos",
        "Library",
        "Public",
        "Applications",
        "AppData",
        "OneDrive",
        "Contacts",
        "Favorites",
        "Links",
        "Saved Games",
        "Templates",
    ];
    if folder.file_name().is_none() || !crate::fs_tree::crumb_opens(folder) {
        return true;
    }
    let folder = plainly(folder);
    let folder = folder.as_path();
    // Also one that has such a folder in it.
    if known.iter().any(|k| plainly(k).starts_with(folder)) {
        return true;
    }
    let Some(home) = home.filter(|h| h.parent().is_some()).map(plainly) else {
        return false;
    };
    let home = home.as_path();
    let name = crate::fs_tree::display_name(folder);
    let own = || name.starts_with('.') || OWN.iter().any(|o| name.eq_ignore_ascii_case(o));
    home.starts_with(folder) || folder.parent() == Some(home) && own()
}

/// Without what's in another one of them: that goes along with it.
pub(crate) fn outermost(files: &mut Vec<PathBuf>, folders: &mut Vec<PathBuf>) {
    let all: std::collections::HashSet<PathBuf> = folders.iter().cloned().collect();
    let alone = |p: &PathBuf| !p.ancestors().skip(1).any(|a| all.contains(a));
    files.retain(alone);
    folders.retain(alone);
}

/// A folder has another name, or is in another place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Others that went in the same go. **They're followed together and never one after the other:** when two folders change names, the second step would take what's in the first one
    /// back to where it was, and Blaze would have both for one.
    also: Vec<(PathBuf, PathBuf)>,
}

impl Moved {
    pub fn one(from: PathBuf, to: PathBuf) -> Self {
        let also = Vec::new();
        Moved { from, to, also }
    }

    /// All of these as one.
    pub fn together(all: &[Moved]) -> Option<Self> {
        let mut pairs = all.iter().flat_map(Moved::pairs);
        let own = |(from, to): (&Path, &Path)| (from.to_path_buf(), to.to_path_buf());
        let (from, to) = pairs.next().map(own)?;
        let also = pairs.map(own).collect();
        Some(Moved { from, to, also })
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&Path, &Path)> {
        let also = self.also.iter().map(|(from, to)| (&**from, &**to));
        std::iter::once((&*self.from, &*self.to)).chain(also)
    }

    /// Where that path is now. `None`: it isn't the folder, nor anything in it.
    pub fn path(&self, path: &Path) -> Option<PathBuf> {
        let mut now: Option<PathBuf> = None;
        let mut last: Option<&Path> = None;
        // The folder that it's in, and then the one that this folder is in, if that has another name, too.
        loop {
            let at = now.as_deref().unwrap_or(path);
            let above = |from: &Path| last.is_none_or(|l| l != from && l.starts_with(from));
            let pairs = self.pairs().filter(|(from, _)| above(from));
            let its = pairs.filter(|(from, _)| at.starts_with(from));
            let Some((from, to)) = its.max_by_key(|(from, _)| from.as_os_str().len()) else {
                return now;
            };
            let rest = at.strip_prefix(from).ok()?;
            now = Some(match rest.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(rest),
            });
            last = Some(from);
        }
    }

    pub fn follow(&self, path: &mut PathBuf) -> bool {
        let new = self.path(path);
        let moved = new.is_some();
        if let Some(new) = new {
            *path = new;
        }
        moved
    }

    /// The same for what a file is known by ([`crate::browse`], the selection). A page has the number of the page after a zero.
    pub fn id(&self, id: &str) -> Option<String> {
        let (path, page) = id
            .split_once('\0')
            .map_or((id, None), |(p, n)| (p, Some(n)));
        let new = self.path(Path::new(path))?;
        let new = path_id(&new);
        Some(match page {
            Some(n) => format!("{new}\0{n}"),
            None => new,
        })
    }

    pub fn follow_id(&self, id: &mut String) {
        if let Some(new) = self.id(id) {
            *id = new;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 03-04 and 04-03 change places, as when a day and a month do. Followed one after the other, what was in the first one ended where it had begun.
    #[test]
    fn folders_that_change_places_are_followed_together() {
        let moved = |all: &[(&str, &str)]| {
            let all: Vec<Moved> = all
                .iter()
                .map(|(a, b)| Moved::one(a.into(), b.into()))
                .collect();
            Moved::together(&all).unwrap()
        };
        let is = |m: &Moved, path: &str| {
            m.path(Path::new(path))
                .map(|p| p.display().to_string().replace('\\', "/"))
        };
        let swap = moved(&[("/t/03-04", "/t/04-03"), ("/t/04-03", "/t/03-04")]);
        assert_eq!(is(&swap, "/t/03-04/x.jpg").unwrap(), "/t/04-03/x.jpg");
        assert_eq!(is(&swap, "/t/04-03/x.jpg").unwrap(), "/t/03-04/x.jpg");
        assert_eq!(is(&swap, "/t/03-04").unwrap(), "/t/04-03");
        assert_eq!(is(&swap, "/t/03-045/x.jpg"), None);
        // Each goes to the next one's place.
        let chain = moved(&[("/t/1", "/t/2"), ("/t/2", "/t/3"), ("/t/3", "/t/4")]);
        for (from, to) in [
            ("/t/1/a", "/t/2/a"),
            ("/t/2/a", "/t/3/a"),
            ("/t/3/a", "/t/4/a"),
        ] {
            assert_eq!(is(&chain, from).unwrap(), to);
        }
        // A folder in another one, and both have a new name.
        for all in [
            [("/t/a/x", "/t/a/y"), ("/t/a", "/t/b")],
            [("/t/a", "/t/b"), ("/t/a/x", "/t/a/y")],
        ] {
            let both = moved(&all);
            assert_eq!(is(&both, "/t/a/x/f.jpg").unwrap(), "/t/b/y/f.jpg");
            assert_eq!(is(&both, "/t/a/z.jpg").unwrap(), "/t/b/z.jpg");
        }
        assert!(Moved::together(&[]).is_none());
    }

    /// The same with a real drive that tells them apart: nothing of the copy stays, and the first folder is as it was, also after a move.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_with_two_names_for_one_stays_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let (card, image) = (dir.path().join("card"), dir.path().join("card.dmg"));
        std::fs::create_dir(&card).unwrap();
        let run = |args: &[&str]| {
            let done = std::process::Command::new("hdiutil")
                .args(args)
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "{}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        let (image, at) = (image.to_str().unwrap(), card.to_str().unwrap());
        let fs = "Case-sensitive APFS";
        run(&[
            "create", "-quiet", "-size", "32m", "-fs", fs, "-volname", "CARD", image,
        ]);
        run(&["attach", "-quiet", "-nobrowse", "-mountpoint", at, image]);
        let tried = std::panic::catch_unwind(|| {
            let go = AtomicBool::new(false);
            let from = card.join("Trip");
            std::fs::create_dir(&from).unwrap();
            std::fs::write(from.join("IMG_1.JPG"), "the camera's").unwrap();
            std::fs::write(from.join("IMG_1.jpg"), "edited").unwrap();
            let there = dir.path().join("there");
            std::fs::create_dir(&there).unwrap();
            let (first, to) = (from.clone(), there.join("Trip"));
            let copy = FolderWork::Copy {
                from: first.clone(),
                to: to.clone(),
            };
            for work in [copy, FolderWork::Move { from: first, to }] {
                let why = work.run_now(&go).map(|done| done.at).unwrap_err();
                assert!(why.contains("same name"), "{why}");
                assert_eq!(std::fs::read_dir(&there).unwrap().count(), 0);
                let text = |name: &str| std::fs::read_to_string(from.join(name)).unwrap();
                assert_eq!(
                    (&*text("IMG_1.JPG"), &*text("IMG_1.jpg")),
                    ("the camera's", "edited")
                );
            }
        });
        run(&["detach", "-quiet", "-force", at]);
        tried.unwrap();
    }

    /// `IMG_1.JPG` and `IMG_1.jpg` from a drive that tells them apart, on one that doesn't: the second replaced the first, and after a move the first was only in the Trash. No drive in a test
    /// is like that, so the first one is there already.
    #[test]
    fn a_copy_never_replaces_its_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        std::fs::write(from.join("IMG_1.jpg"), "edited").unwrap();
        std::fs::write(to.join("IMG_1.jpg"), "the camera's").unwrap();
        let go = AtomicBool::new(false);
        let copy = || copy_into(&from, &to, Path::new(""), &mut Contents::default(), &go);
        let why = copy().unwrap_err();
        assert!(
            why.contains("same name") && why.contains("IMG_1.jpg"),
            "{why}"
        );
        let there = std::fs::read_to_string(to.join("IMG_1.jpg")).unwrap();
        assert_eq!(there, "the camera's");
        // The half that a Mac writes beside a file on some drives comes twice, and that's fine.
        std::fs::remove_file(to.join("IMG_1.jpg")).unwrap();
        std::fs::write(from.join("._IMG_1.jpg"), "half").unwrap();
        std::fs::write(to.join("._IMG_1.jpg"), "half").unwrap();
        copy().unwrap();
    }

    /// Move a folder, in the tests' own way with the Trash, and take it to the Trash again as an Undo of a copy does.
    #[cfg(target_os = "macos")]
    pub(crate) fn moves(from: &Path, to: &Path) -> Expects {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        let done = FolderWork::Move { from, to }.run_now(&GO).unwrap();
        assert!(done.copied && !done.stayed);
        done.is
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn undoes(at: &Path, is: &Expects) {
        let at = at.to_path_buf();
        FolderWork::Trash { at }.run(&GO, is).unwrap();
    }

    #[test]
    fn only_what_is_in_the_folder_follows() {
        let m = Moved::one("/trips/Rome".into(), "/trips/Roma".into());
        let to = |p: &str| m.path(Path::new(p));
        let inside = to("/trips/Rome/in/a.jpg").unwrap();
        assert_eq!(inside, Path::new("/trips/Roma/in/a.jpg"));
        let itself = to("/trips/Rome").unwrap();
        assert!(
            !itself.to_str().unwrap().ends_with(['/', '\\']),
            "{itself:?}"
        );
        assert_eq!(itself, Path::new("/trips/Roma"));
        for other in [
            "/trips/Rome 2/a.jpg",
            "/trips",
            "/other/Rome/a.jpg",
            "trips/Rome",
        ] {
            assert_eq!(to(other), None, "{other}");
        }
        let page = |p: &str| format!("{}\u{0}5", path_id(Path::new(p)));
        let new = m.id(&page("/trips/Rome/b.pdf")).unwrap();
        assert_eq!(new, page("/trips/Roma/b.pdf"));
        assert_eq!(m.id("cloud-photo-17"), None);
    }

    /// A folder with everything that can be in one, and what it looks like, dates and all.
    fn a_trip(root: &Path) -> PathBuf {
        let trip = root.join("Trip");
        std::fs::create_dir_all(trip.join("in/deep")).unwrap();
        std::fs::create_dir(trip.join("empty")).unwrap();
        for (file, text) in [
            ("a.jpg", "a"),
            (".hidden", "h"),
            ("in/b.jpg", "bb"),
            ("in/deep/c.xmp", ""),
        ] {
            std::fs::write(trip.join(file), text).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("in/b.jpg", trip.join("link.jpg")).unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        for p in ["a.jpg", "in"] {
            let file = std::fs::File::open(trip.join(p));
            file.map(|f| _ = f.set_modified(old)).ok();
        }
        trip
    }

    fn looks(folder: &Path) -> Vec<String> {
        fn go(root: &Path, folder: &Path, all: &mut Vec<String>) {
            for e in std::fs::read_dir(folder).unwrap().map(|e| e.unwrap()) {
                let path = e.path();
                let name = path.strip_prefix(root).unwrap().display().to_string();
                // Not the entry's own: Windows brings a folder's date there up to date some time later.
                let about = std::fs::symlink_metadata(&path).unwrap();
                let kind = about.file_type();
                let date = about.modified().unwrap();
                if kind.is_dir() {
                    all.push(format!("{name}/ {date:?}"));
                    go(root, &path, all);
                } else if kind.is_symlink() {
                    all.push(format!(
                        "{name} -> {:?}",
                        std::fs::read_link(&path).unwrap()
                    ));
                } else {
                    all.push(format!(
                        "{name} {:?} {date:?}",
                        std::fs::read(&path).unwrap()
                    ));
                }
            }
        }
        let mut all = Vec::new();
        go(folder, folder, &mut all);
        all.sort();
        all
    }

    fn names(folder: &Path) -> Vec<String> {
        let there = std::fs::read_dir(folder).unwrap();
        let mut names: Vec<String> = there
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    static GO: AtomicBool = AtomicBool::new(false);

    /// A folder moved into one that others may read: all in it is readable for them, but a file whose inheritance is
    /// switched off is left as it is (Rowan, task #429).
    #[cfg(windows)]
    #[test]
    fn a_moved_folder_takes_the_rights_of_its_new_folder() {
        use crate::rights::tests::{icacls, readable, two_folders};
        let dir = tempfile::tempdir().unwrap();
        let (shared, private) = two_folders(dir.path());
        let trip = private.join("trip");
        let day = trip.join("day one");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("photo.jpg"), b"x").unwrap();
        std::fs::write(day.join("protected.jpg"), b"x").unwrap();
        let me = std::env::var("USERNAME").unwrap();
        icacls(
            &day.join("protected.jpg"),
            &["/inheritance:r", "/grant", &format!("{me}:F")],
        );
        let to = shared.join("trip");
        let done = FolderWork::Move {
            from: trip,
            to: to.clone(),
        }
        .run_now(&GO)
        .unwrap();
        assert!(!done.copied);
        assert!(readable(&to.join("day one").join("photo.jpg")));
        assert!(
            !readable(&to.join("day one").join("protected.jpg")),
            "inheritance switched off stays so"
        );
        // And the way back, as Undo takes it.
        let back = private.join("trip");
        FolderWork::Rename {
            from: to,
            to: back.clone(),
        }
        .run_now(&GO)
        .unwrap();
        for at in [
            back.clone(),
            back.join("day one"),
            back.join("day one/photo.jpg"),
        ] {
            assert!(!readable(&at), "{}", at.display());
        }
    }

    #[test]
    fn a_copy_is_the_same_down_to_the_dates() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let to = dir.path().join("else/Trip");
        std::fs::create_dir(dir.path().join("else")).unwrap();
        let before = looks(&trip);
        let copy = || {
            FolderWork::Copy {
                from: trip.clone(),
                to: to.clone(),
            }
            .run_now(&GO)
            .map(|d| d.at)
        };
        assert_eq!(copy().unwrap(), to);
        assert_eq!((looks(&to), looks(&trip)), (before.clone(), before.clone()));
        // The next one stands beside it. Nothing is ever merged or replaced.
        std::fs::write(to.join("a.jpg"), "mine").unwrap();
        let second = copy().unwrap();
        assert_ne!(second, to);
        assert_eq!(looks(&second), before);
        assert_eq!(std::fs::read(to.join("a.jpg")).unwrap(), b"mine");
        assert_eq!(
            names(to.parent().unwrap()).len(),
            2,
            "nothing else is left there"
        );
    }

    /// Something in it can't be copied, or Blaze is quitting: then there's no copy, not even half of one.
    #[test]
    #[cfg(unix)]
    fn half_a_copy_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let there = dir.path().join("else");
        std::fs::create_dir(&there).unwrap();
        let copy = |stop: &AtomicBool| {
            let (from, to) = (trip.clone(), there.join("Trip"));
            FolderWork::Copy { from, to }.run_now(stop).map(|d| d.at)
        };
        assert!(copy(&AtomicBool::new(true)).is_err());
        assert_eq!(names(&there), [""; 0]);
        use std::os::unix::fs::PermissionsExt;
        let locked = trip.join("in/deep/c.xmp");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Whoever runs the tests as root may read everything.
        if std::fs::read(&locked).is_err() {
            assert!(copy(&GO).is_err());
            assert_eq!(names(&there), [""; 0]);
        }
        assert!(trip.join("a.jpg").is_file());
    }

    #[test]
    fn no_folder_goes_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let before = looks(&trip);
        #[allow(unused_mut)]
        let mut places = vec![trip.join("in/Trip"), trip.join("Trip")];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(trip.join("in"), dir.path().join("way")).unwrap();
            places.push(dir.path().join("way/Trip"));
        }
        for to in places {
            let from = trip.clone();
            let copy = FolderWork::Copy {
                from: from.clone(),
                to: to.clone(),
            }
            .run_now(&GO);
            assert_eq!(copy.err().unwrap(), INTO_ITSELF, "{to:?}");
            let moved = FolderWork::Move {
                from,
                to: to.clone(),
            }
            .run_now(&GO);
            assert_eq!(moved.err().unwrap(), INTO_ITSELF, "{to:?}");
        }
        assert_eq!(looks(&trip), before);
    }

    /// On the way to another drive somebody puts a file into the folder, or edits one. That isn't over there, so the first folder has to stay.
    #[test]
    fn what_comes_in_during_a_copy_is_noticed() {
        for change in ["new.txt", "a.jpg"] {
            let dir = tempfile::tempdir().unwrap();
            let trip = a_trip(dir.path());
            std::fs::write(trip.join("a.jpg"), "one").unwrap();
            let copied = copy_tree(&trip, &dir.path().join("there"), &GO).unwrap();
            assert!(copied.from.is_like(&Contents::of(&trip, &GO)));
            std::fs::write(trip.join(change), "somebody's work").unwrap();
            assert!(!copied.from.is_like(&Contents::of(&trip, &GO)), "{change}");
        }
    }

    /// An Undo of a copy is about the copy as it was made.
    #[test]
    fn a_copy_that_somebody_works_in_stays() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let there = dir.path().join("there");
        std::fs::create_dir(&there).unwrap();
        let copy = FolderWork::Copy {
            from: trip.clone(),
            to: there.join("Trip"),
        };
        let done = copy.run_now(&GO).unwrap();
        let back = FolderWork::Trash {
            at: done.at.clone(),
        };
        let new = done.at.join("new-work.txt");
        std::fs::write(&new, "only here").unwrap();
        assert_eq!(back.run(&GO, &done.is).err().as_deref(), Some(EDITED));
        assert!(new.is_file());
        std::fs::remove_file(&new).unwrap();
        std::fs::write(done.at.join(".DS_Store"), "Finder was here").unwrap();
        back.run(&GO, &done.is).unwrap();
        assert!(!done.at.exists());
    }

    /// To another drive: all of it is over there before the first one goes to the Trash. If it can't, there are two, and nothing is lost.
    #[test]
    fn a_move_to_another_drive_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let there = dir.path().join("stick");
        std::fs::create_dir(&there).unwrap();
        let before = looks(&trip);
        let work = FolderWork::Move {
            from: trip.clone(),
            to: there.join("Trip"),
        };
        let far = |_: &Path, _: &Path| Err(ErrorKind::CrossesDevices.into());
        let done = work
            .run_with(
                &GO,
                &Expects::seen(&trip),
                |_| Err(NotTrashed::NoBin("no Trash here".into())),
                far,
            )
            .unwrap();
        assert!(done.stayed && done.copied && done.handle.is_none());
        assert_eq!(
            (looks(&trip), looks(&done.at)),
            (before.clone(), before.clone())
        );
        std::fs::remove_dir_all(&done.at).unwrap();
        let checked = |p: &Path| {
            assert_eq!(looks(&there.join("Trip")), before, "it's all there by now");
            trash_one(p)
        };
        let done = work
            .run_with(&GO, &Expects::seen(&trip), checked, far)
            .unwrap();
        assert!(!done.stayed && !trip.exists());
        assert_eq!(looks(&done.at), before);
        #[cfg(target_os = "macos")]
        {
            let (copy, handle) = (done.at.clone(), done.handle.unwrap());
            let back = FolderWork::TakeBack {
                copy: copy.clone(),
                at: trip.clone(),
                handle,
            };
            assert!(!back.run_now(&GO).unwrap().stayed);
            assert_eq!(looks(&trip), before);
            assert!(!copy.exists());
        }
    }

    #[test]
    fn a_folder_with_a_photo_library_in_it_stays() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        std::fs::create_dir(trip.join("in/Old.photoslibrary")).unwrap();
        let to = dir.path().join("else");
        for work in [
            FolderWork::Trash { at: trip.clone() },
            FolderWork::Move {
                from: trip.clone(),
                to: to.clone(),
            },
            FolderWork::Copy {
                from: trip.clone(),
                to,
            },
        ] {
            assert_eq!(work.run_now(&GO).err().unwrap(), LIBRARY);
        }
        assert!(trip.is_dir());
    }

    #[test]
    #[cfg(unix)]
    fn some_folders_are_needed() {
        let home = Path::new("/Users/ada");
        for f in [
            "/",
            "/Users",
            "/Users/ada",
            "/Users/ada/Documents",
            "/Users/ada/pictures",
            "/Users/ada/.ssh",
            "/Volumes/Stick",
            "/Applications",
        ] {
            assert!(needed(Path::new(f), Some(home), &[]), "{f}");
        }
        #[cfg(target_os = "macos")]
        for f in ["/users/ADA/Documents", "/System/Volumes/Data/Users/ada"] {
            assert!(needed(Path::new(f), Some(home), &[]), "{f}");
        }
        for f in [
            "/Users/ada/Trip",
            "/Users/ada/Documents/Trip",
            "/Users/ada/Trip/Documents",
            "/Volumes/Stick/Pictures",
            "/Users/ada/Pictures/2026",
        ] {
            assert!(!needed(Path::new(f), Some(home), &[]), "{f}");
        }
        let elsewhere = ["/Volumes/Work/Ada/Documents".into()];
        for (f, is) in [
            ("/Volumes/Work/Ada", true),
            ("/Volumes/Work/Ada/Documents", true),
            ("/Volumes/Work/Ada/Documents/Trip", false),
            ("/Volumes/Work/Bob", false),
        ] {
            assert_eq!(needed(Path::new(f), Some(home), &elsewhere), is, "{f}");
        }
    }

    /// However somebody has come to them: another program writes them its own way.
    #[test]
    #[cfg(windows)]
    fn some_folders_are_needed_in_any_spelling() {
        let home = Path::new(r"C:\Users\Ada");
        let known = [
            PathBuf::from(r"C:\Windows"),
            PathBuf::from(r"D:\OneDrive\Dokumente"),
        ];
        for (f, is) in [
            (r"C:\", true),
            (r"C:\Users", true),
            (r"C:\Users\Ada\Documents", true),
            (r"C:\users\ada\documents", true),
            (r"\\?\C:\Users\Ada", true),
            (r"\\?\C:\Users\Ada\Documents", true),
            (r"c:\WINDOWS", true),
            (r"\\?\D:\OneDrive\Dokumente", true),
            (r"D:\OneDrive", true),
            (r"C:\Users\Ada\Documents\Trip", false),
            (r"\\?\C:\Users\Ada\Trip", false),
            (r"D:\Trip", false),
        ] {
            assert_eq!(needed(Path::new(f), Some(home), &known), is, "{f}");
        }
    }

    #[test]
    fn what_goes_along_isnt_named_twice() {
        let paths = |all: &[&str]| all.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut files = paths(&["/t/a.jpg", "/t/in/b.jpg", "/t/in 2/c.jpg"]);
        let mut folders = paths(&["/t/in", "/t/in/deep", "/t/out"]);
        outermost(&mut files, &mut folders);
        assert_eq!(
            (files, folders),
            (
                paths(&["/t/a.jpg", "/t/in 2/c.jpg"]),
                paths(&["/t/in", "/t/out"])
            )
        );
    }

    #[test]
    fn a_new_folder_takes_the_next_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().to_path_buf();
        let new = || {
            FolderWork::New {
                parent: parent.clone(),
                name: "Trip".into(),
            }
            .run_now(&AtomicBool::default())
            .unwrap()
            .at
        };
        let names = [new(), new(), new()].map(|p| crate::fs_tree::display_name(&p));
        let mac = cfg!(target_os = "macos");
        assert_eq!(
            names,
            if mac {
                ["Trip", "Trip 2", "Trip 3"]
            } else {
                ["Trip", "Trip (2)", "Trip (3)"]
            }
        );
        // One with something in it stays.
        std::fs::write(parent.join("Trip/a.jpg"), "a").unwrap();
        let remove = |name: &str| {
            FolderWork::Remove {
                at: parent.join(name),
            }
            .run_now(&AtomicBool::default())
            .map(|done| done.at)
        };
        assert_eq!(remove("Trip").unwrap_err(), NOT_EMPTY);
        assert!(parent.join("Trip/a.jpg").is_file());
        assert!(remove(&names[1]).is_ok() && !parent.join(&names[1]).exists());
        // No folder is ever replaced, not even an empty one, which a plain rename does.
        let rename = |to: &str| {
            FolderWork::Rename {
                from: parent.join("Trip"),
                to: parent.join(to),
            }
            .run_now(&AtomicBool::default())
            .map(|done| done.at)
        };
        assert_eq!(rename(&names[2]).unwrap_err(), TAKEN);
        assert!(parent.join(&names[2]).is_dir());
        rename("TRIP").unwrap();
        let there: Vec<_> = std::fs::read_dir(&parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(there.contains(&"TRIP".into()), "{there:?}");
    }

    /// Another program is quicker than Blaze's look at its own copy. What it put in there isn't Blaze's, so an Undo leaves the folder alone (Flint, 2026-12-30).
    #[test]
    fn an_undo_only_takes_what_the_copy_made() {
        let dir = tempfile::tempdir().unwrap();
        let trip = a_trip(dir.path());
        let there = dir.path().join("other").join("trip");
        std::fs::create_dir(dir.path().join("other")).unwrap();
        let late = there.join("late.txt");
        let work = FolderWork::Copy {
            from: trip,
            to: there.clone(),
        };
        let new = late.clone();
        AFTER_THE_COPY.set(Some(Box::new(move || {
            std::fs::write(new, "somebody else's").unwrap()
        })));
        let done = work.run_now(&GO).unwrap();
        let back = FolderWork::Trash { at: there };
        assert_eq!(back.run(&GO, &done.is).err(), Some(EDITED.into()));
        assert!(late.is_file());
        std::fs::remove_file(late).unwrap();
        back.run(&GO, &done.is).unwrap();
    }

    /// Moved to another drive. An edit of the same length a second later isn't over there, and if the copy isn't whole any more the first one is all there is.
    #[test]
    fn the_first_one_stays_when_it_or_its_copy_has_changed() {
        fn edited(from: &Path, _: &Path) {
            let a = from.join("a.txt");
            let date = std::fs::metadata(&a).unwrap().modified().unwrap();
            std::fs::write(&a, "new").unwrap();
            let file = std::fs::File::options().write(true).open(&a).unwrap();
            let later = date + std::time::Duration::from_secs(1);
            file.set_modified(later).unwrap();
        }
        type Change = (&'static str, bool, fn(&Path, &Path));
        // Just as large and as old (Flint, 2026-12-30).
        fn another_one(at: &Path) {
            let was = FileStamp::of(at).unwrap();
            std::fs::rename(at, at.with_file_name("away.txt")).unwrap();
            std::fs::write(at, "dlo").unwrap();
            was.give_time_to(at);
            std::fs::rename(
                at.with_file_name("away.txt"),
                at.ancestors().nth(3).unwrap().join("away.txt"),
            )
            .unwrap();
        }
        let changes: [Change; 5] = [
            ("nothing", false, |_, _| {}),
            ("another file in the copy", true, |_, to| {
                another_one(&to.join("a.txt"))
            }),
            ("an edit in the first one", true, edited),
            ("the copy isn't there any more", true, |_, to| {
                std::fs::remove_dir_all(to).unwrap()
            }),
            ("a file of the copy isn't", true, |_, to| {
                std::fs::remove_file(to.join("a.txt")).unwrap()
            }),
        ];
        for (what, stays, change) in changes {
            let dir = tempfile::tempdir().unwrap();
            let (from, there) = (dir.path().join("trip"), dir.path().join("stick"));
            std::fs::create_dir(&from).unwrap();
            std::fs::create_dir(&there).unwrap();
            std::fs::write(from.join("a.txt"), "old").unwrap();
            let to = there.join("trip");
            let work = FolderWork::Move {
                from: from.clone(),
                to: to.clone(),
            };
            let (a, b) = (from.clone(), to.clone());
            AFTER_THE_COPY.set(Some(Box::new(move || change(&a, &b))));
            let far = |_: &Path, _: &Path| Err(ErrorKind::CrossesDevices.into());
            let done = work.run_with(&GO, &Expects::seen(&from), trash_one, far);
            let done = done.unwrap();
            assert_eq!((done.stayed, from.exists()), (stays, stays), "{what}");
        }
    }

    /// Blaze made an empty folder, and by now there's another one with its name.
    #[test]
    fn undoing_a_new_folder_leaves_another_one_alone() {
        let dir = tempfile::tempdir().unwrap();
        let work = FolderWork::New {
            parent: dir.path().to_path_buf(),
            name: "new".into(),
        };
        let done = work.run_now(&GO).unwrap();
        let back = FolderWork::Remove {
            at: done.at.clone(),
        };
        std::fs::rename(&done.at, dir.path().join("kept")).unwrap();
        std::fs::create_dir(&done.at).unwrap();
        assert_eq!(back.run(&GO, &done.is).err(), Some(ANOTHER.into()));
        assert!(done.at.is_dir());
        std::fs::remove_dir(&done.at).unwrap();
        std::fs::rename(dir.path().join("kept"), &done.at).unwrap();
        back.run(&GO, &done.is).unwrap();
        assert!(!done.at.exists());
    }

    /// The look for a photo library goes all the way down, or nothing happens.
    #[test]
    fn a_library_behind_thousands_of_folders_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let trip = dir.path().join("trip");
        std::fs::create_dir(&trip).unwrap();
        for i in 0..5_100 {
            std::fs::create_dir(trip.join(i.to_string())).unwrap();
        }
        let none = std::time::Duration::ZERO;
        assert_eq!(no_library_for(none, &trip, &GO), Err(TOO_MUCH.into()));
        assert_eq!(no_library(&trip, &GO), Ok(()));
        let library = trip.join("0/deep/Family.photoslibrary");
        std::fs::create_dir_all(&library).unwrap();
        let work = FolderWork::Trash { at: trip };
        assert_eq!(work.run_now(&GO).err(), Some(LIBRARY.into()));
        assert!(library.is_dir());
    }

    fn flint3_substitution(moving: bool) {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("trip");
        let to = d.path().join("other/trip");
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(to.parent().unwrap()).unwrap();
        std::fs::write(from.join("a.txt"), b"one").unwrap();
        let a = to.join("a.txt");
        AFTER_THE_COPY.set(Some(Box::new(move || {
            let was = FileStamp::of(&a).unwrap();
            let other = a.with_file_name("incoming.tmp");
            std::fs::write(&other, b"two").unwrap();
            was.give_time_to(&other);
            std::fs::rename(other, &a).unwrap();
            assert!(!FileStamp::is_still(&a, Some(was)));
        })));
        if moving {
            let work = FolderWork::Move {
                from: from.clone(),
                to: to.clone(),
            };
            let result = work.run_with(&GO, &Expects::seen(&from), trash_one, |_, _| {
                Err(ErrorKind::CrossesDevices.into())
            });
            assert_eq!(std::fs::read(to.join("a.txt")).unwrap(), b"two");
            assert!(
                from.join("a.txt").is_file(),
                "moved source into test Trash, ok={}",
                result.is_ok()
            );
        } else {
            let done = FolderWork::Copy {
                from,
                to: to.clone(),
            }
            .run_now(&GO)
            .unwrap();
            let back = FolderWork::Trash { at: to.clone() };
            let result = back.run(&GO, &done.is);
            assert!(
                to.join("a.txt").exists(),
                "Undo took a different file, ok={}",
                result.is_ok()
            );
        }
    }

    #[test]
    fn flint3_copy_must_not_adopt_equal_stamp_substitution() {
        flint3_substitution(false);
    }

    #[test]
    fn flint3_move_must_not_retire_source_after_substitution() {
        flint3_substitution(true);
    }

    #[test]
    fn flint3_a_list_error_is_not_a_clear_library_scan() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("trip");
        let blocked = from.join("sub");
        let doc = blocked.join("Family.photoslibrary/document.txt");
        std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
        std::fs::write(&doc, b"readable").unwrap();
        assert_eq!(no_library(&from, &GO).err().as_deref(), Some(LIBRARY));
        // Only the enumeration of this child fails. Parent operations remain available.
        FLINT_DENIED.with(|v| *v.borrow_mut() = Some(blocked));
        let to = d.path().join("renamed");
        let result = FolderWork::Rename {
            from: from.clone(),
            to: to.clone(),
        }
        .run_now(&GO);
        FLINT_DENIED.with(|v| *v.borrow_mut() = None);
        assert!(
            result.is_err() && doc.exists(),
            "permission error ignored, rename_ok={}, library travelled={}",
            result.is_ok(),
            to.join("sub/Family.photoslibrary/document.txt").exists()
        );
    }

    #[test]
    fn a_library_deep_down_stays_and_so_does_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("annual");
        let library = from.join("a/b/c/d/Family.photoslibrary");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::create_dir(dir.path().join("there")).unwrap();
        let to = dir.path().join("there/annual");
        let renamed = dir.path().join("yearly");
        for work in [
            FolderWork::Move {
                from: from.clone(),
                to: to.clone(),
            },
            FolderWork::Copy {
                from: from.clone(),
                to,
            },
            FolderWork::Rename {
                from: from.clone(),
                to: renamed,
            },
            FolderWork::Trash { at: from.clone() },
        ] {
            let done = work.run_now(&AtomicBool::new(false));
            assert_eq!(done.err().as_deref(), Some(LIBRARY));
            assert!(library.exists());
        }
    }
}
