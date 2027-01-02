//! One command for many files (task #259): move, copy or trash everything that's selected, and undo
//! that in one go. The files go through the Quick Sort worker one by one
//! ([`crate::quick_sort::SortQueue`]), so they can't get in each other's way. This keeps the books
//! until the last one is done. The `AppCore` half is `app_core_impl/batch.rs`.

use crate::file_stamp::FileStamp;
use crate::folder_work::{Done, FolderBack, FolderJob, FolderWork, Moved};
use crate::quick_sort::SortMode;
use crate::undo::UndoAction;
use crate::words::number;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Tells which batch a file belongs to. `None` = a command for one photo.
pub type BatchId = Option<u64>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Trash,
    /// For good.
    Delete,
    File {
        to: String,
        mode: SortMode,
        /// The viewer shows them in their new place, if that's in its folder. Not after a Quick Sort: those are dealt with.
        shown: bool,
    },
    /// Another name for one file, or for a folder.
    Rename,
    NewFolder,
    Undo,
}

/// A file that can't go to the Trash, with its Live Photo's movie, as they were when that was found
/// out. The question is about these, and no others that may be there by the time it's answered.
#[derive(Clone)]
pub(crate) struct Refused {
    pub path: PathBuf,
    pub seen: Option<FileStamp>,
    pub movie: Option<(PathBuf, Option<FileStamp>)>,
}

/// A file, and its place in the deck when the command was given. `None`: it's one that Browse lists, and the viewer doesn't
/// have it.
pub(crate) type Placed = (Option<usize>, PathBuf);

/// Which photo the viewer goes to when an undo brings files back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// The first of them: they had been selected in the viewer.
    #[default]
    First,
    /// The one that was on screen, if it was among them. For a command from Browse: whoever deletes other files there and brings
    /// them back still has the photo that they had.
    OnScreen(Option<PathBuf>),
}

pub(crate) struct Batch {
    pub id: u64,
    pub show: Show,
    /// A file gets another name by it.
    pub names: bool,
    /// The photo on screen is deleted, by itself. It stays there until it's done.
    pub photo: bool,
    /// Things that were thrown away before go for good (task #412), and how it went with each.
    pub purged: Option<Vec<crate::app_core_impl::trashed::Purged>>,
    pub what: What,
    pub total: usize,
    pub left: usize,
    /// All of them are pictures.
    pub photos: bool,
    /// The places in the deck that were taken out for this. None for a copy.
    pub taken: Vec<usize>,
    /// The photo that was on screen and was taken out, and the one that came up instead, if any. When it stays after all, the viewer goes back to it, unless somebody
    /// has gone on meanwhile.
    pub left_screen: Option<(PathBuf, Option<PathBuf>)>,
    /// How to take each one back.
    pub undo: Vec<UndoAction>,
    /// For an undo: what failed because its folder wasn't there, and can be tried once more. Not when this was that.
    pub later: Vec<UndoAction>,
    pub again: bool,
    /// For an undo: where files had been sorted to that aren't there any more.
    pub withdrawn: Vec<PathBuf>,
    /// It's the undo of a command for one file, tried once more. That one wasn't selected for it.
    pub one: bool,
    /// A file of each folder it has changed something in.
    pub touched: Vec<PathBuf>,
    /// Files that are in their old place again, after an undo.
    pub returned: Vec<Placed>,
    /// Files that aren't where they were any more. The viewer may have come to their folder since, and read it before that.
    pub gone: Vec<PathBuf>,
    /// The same for folders, and one that's new.
    pub folders: Vec<Moved>,
    pub made: Option<PathBuf>,
    /// Many files have new names (task #369): how to put them back. The thread for that did it, and not one job for each.
    pub renames: Option<UndoAction>,
    /// What [`Batch::says`] has to say is bad news.
    pub trouble: bool,
    /// Folders that are gone, and those that are there again or for the first time.
    pub folders_gone: Vec<PathBuf>,
    pub folders_there: Vec<PathBuf>,
    /// What there is to say, when that isn't about so many files.
    pub says: Option<String>,
    /// Files with another name in the same folder now: the old one, and the new one.
    pub renamed: Vec<(PathBuf, PathBuf)>,
    /// Where files are now, with their new names.
    pub arrived: Vec<PathBuf>,
    /// Those that were checked when the command was given. They are again, if they stay or come back.
    pub checked: HashSet<PathBuf>,
    /// Files that had places of their own in the viewer and went along with another one of the command, and where those were.
    pub rows: std::collections::HashMap<PathBuf, usize>,
    /// Files that went along with another one, or came back with it: where each was before, and where it is now.
    pub along: Vec<(PathBuf, PathBuf)>,
    /// How many files went along that somebody hadn't chosen, such as a photo's edits. Nobody saw them go, so the message says it (#462).
    pub beside: usize,
    /// The ones that stayed, and why.
    pub failed: Vec<(Placed, String)>,
    /// The ones among them that can't go to the Trash, as they were then.
    pub refused: Vec<Refused>,
    /// How many Live Photos went, or came back, without their movie.
    pub movies_left: usize,
    /// For an undo: how many copies were taken away again.
    pub copies_gone: usize,
    /// How many of them are gone for good, because their drive had no Trash after all.
    pub for_good: usize,
    /// Photos that are back from a sort and couldn't be removed where they had been.
    pub copies_left: usize,
    /// Files that belong with a photo, such as its edits, and couldn't go along.
    pub companions_left: usize,
    /// Photos whose copies were taken back: they're selected again.
    pub kept: Vec<Placed>,
    /// Where its undo goes ([`crate::undo::UndoStack::reserve`]).
    pub undo_place: u64,
    /// What may go along with its files. For the second question, when some of them have no Trash.
    pub(crate) takes: crate::quick_sort::Along,
    /// Its files come back from the Trash.
    pub from_trash: bool,
    /// Someone has gone to another folder since.
    pub elsewhere: bool,
    pub since: Instant,
    /// It takes long enough that something was said, and when it was last.
    pub said: Option<Instant>,
    /// Esc was pressed. Taking a half copied folder away again can take some seconds.
    pub stopping: bool,
}

/// What goes at the end of a message when `n` files went along that nobody had chosen. `one`: they belong to one file.
pub fn with_theirs(n: usize, one: bool) -> String {
    let whose = if one { "it" } else { "them" };
    match n {
        0 => String::new(),
        1 => format!(", with 1 file that belongs to {whose}"),
        n => format!(", with {} files that belong to {whose}", number(n)),
    }
}

/// "1 photo", "12 photos", or "12 items" when there are others among them.
pub(crate) fn count(n: usize, photos: bool) -> String {
    let word = if photos { "photo" } else { "item" };
    let s = if n == 1 { "" } else { "s" };
    format!("{} {word}{s}", number(n))
}

fn percent(bytes: u64, of: u64) -> String {
    format!("{}%", (bytes.min(of) * 100).checked_div(of).unwrap_or(0))
}

/// The same for one large file, which was sent there with a Quick Sort key.
pub(crate) fn one_is_at(to: &str, mode: SortMode, bytes: u64, of: u64) -> String {
    let doing = match mode {
        SortMode::Move => "Moving",
        SortMode::Copy => "Copying",
    };
    format!("{doing} to {to}: {}. Esc stops.", percent(bytes, of))
}

/// Why an undo couldn't take back a copy that's still where it was put.
pub(crate) const COPY_STAYS: &str = "The copy is still there.";

/// A move whose original is still there, too: a card that can only be read, or a folder that couldn't go to the Trash.
pub(crate) const ORIGINAL_STAYS: &str = "copied, but the original couldn't be removed";
/// Nor may it: something in it, or in the original, has changed. So it may be the only one of its kind.
pub(crate) const COPY_KEPT: &str = "It or its original has changed since.";

const NOT_THERE: &str = "The folder isn't there right now, so Undo will try once more";

/// Undo of a delete, and there's a new file of that name. Nothing is replaced.
fn taken_meanwhile() -> String {
    let more = "and Undo will try once more";
    format!("There's another one of that name. It's still in the {TRASH}, {more}")
}

/// A file or folder that stayed where it was because somebody has stopped the command.
pub(crate) fn is_stop(why: &str) -> bool {
    why.starts_with(crate::copying::STOPPED)
}

/// By its name: whether the words can say "photo".
pub(crate) fn is_picture(path: &Path) -> bool {
    // A document that somebody has pasted here isn't one, nor is a text, or anything else that Blaze doesn't show.
    let kind = crate::video::classify_library_file(path);
    if kind != Some(crate::video::LibraryItemKind::Image) {
        return false;
    }
    // Not the whole path: an Amiga module says what it is at the start of its name.
    let name = crate::fs_tree::display_name(path);
    let ending = path.extension().and_then(|e| e.to_str());
    ending
        .and_then(crate::video::VideoContainer::from_extension)
        .is_none()
        && crate::audio::container_of(&name).is_none()
        && blaze_source::archive_kind(path).is_none()
        && !blaze_source::is_photo_library(path)
        && !blaze_decode::pdf::is_pdf(&name)
}

/// For one file whose folder is away with its drive.
pub(crate) fn couldnt_bring_back(name: &str) -> String {
    format!("Couldn't bring back {name}. {NOT_THERE}")
}

/// For a copy that's still there, because another program has it open or the Trash didn't work.
pub(crate) fn couldnt_take_back(name: &str) -> String {
    format!("Couldn't remove the copy of {name}. Undo will try once more")
}

/// What this system calls it.
pub const TRASH: &str = if cfg!(target_os = "windows") {
    "Recycle Bin"
} else {
    "Trash"
};

/// The question when something was to go to the Trash and can't. `what`: a name in the host's quotation marks, or how many.
pub fn not_to_trash(what: &str, many: bool) -> String {
    let it = if many { "them" } else { "it" };
    let how = match cfg!(target_os = "macos") {
        true => "immediately",
        false => "permanently",
    };
    format!("{what} can\u{2019}t be moved to the {TRASH}. Delete {it} {how}?")
}

impl Batch {
    /// One of its folders is done: what the viewer has to know, what there is to say, and how it's undone.
    pub(crate) fn folder_done(&mut self, work: FolderWork, done: Done) {
        let name = |p: &Path| crate::fs_tree::display_name(p);
        let (at, now, expects) = (done.at.clone(), name(&done.at), done.is);
        let place = |p: &Path| p.parent().map(name).unwrap_or_default();
        let (says, back) = match work {
            FolderWork::New { .. } => {
                self.made = Some(at.clone());
                (format!("New folder {now}"), Some(FolderWork::Remove { at }))
            }
            FolderWork::Remove { at } => {
                self.folders_gone.push(at.clone());
                let parent = at.parent().unwrap_or(&at).to_path_buf();
                let back = FolderWork::New {
                    parent,
                    name: now.clone(),
                };
                (format!("Folder {now} is gone again"), Some(back))
            }
            FolderWork::Rename { from, to } => {
                let back = FolderWork::Rename {
                    from: to.clone(),
                    to: from.clone(),
                };
                // Taking a move back is a rename for the disk, and for nobody else.
                let says = match from.parent() != to.parent() {
                    true => format!("{now} is back where it was"),
                    false => format!("Renamed to {now}"),
                };
                self.folders.push(Moved::one(from, to));
                (says, Some(back))
            }
            FolderWork::Move { from, .. } if done.stayed => {
                self.folders_there.push(at.clone());
                let why = ORIGINAL_STAYS.to_string();
                self.failed.push(((None, from), why));
                let says = format!("{now} is copied, and it's still where it was, too");
                (says, Some(FolderWork::Trash { at }))
            }
            FolderWork::Move { from, .. } => {
                self.folders.push(Moved::one(from.clone(), at.clone()));
                let says = format!("{now} moved to {}", place(&at));
                let back = match done.handle {
                    Some(handle) => FolderWork::TakeBack {
                        copy: at,
                        at: from,
                        handle,
                    },
                    // The first one can't be had back from its Trash, so this one goes there again.
                    None if done.copied => FolderWork::Move { from: at, to: from },
                    None => FolderWork::Rename { from: at, to: from },
                };
                (says, Some(back))
            }
            FolderWork::TakeBack { copy, .. } => {
                let says = format!("{now} is back where it was");
                if done.stayed {
                    self.folders_there.push(at);
                    (says + ", and the copy is still there", None)
                } else {
                    self.folders.push(Moved::one(copy, at));
                    (says, None)
                }
            }
            FolderWork::Copy { .. } => {
                self.folders_there.push(at.clone());
                let says = format!("{now} copied to {}", place(&at));
                (says, Some(FolderWork::Trash { at }))
            }
            FolderWork::Trash { .. } => {
                self.folders_gone.push(at.clone());
                let handle = done.handle;
                let back = handle.map(|handle| FolderWork::Restore { at, handle });
                self.for_good += usize::from(done.for_good);
                let says = match done.for_good {
                    true => format!("{now} is deleted. {}", self.no_trash()),
                    false => format!("{now} moved to the {TRASH}"),
                };
                (says, back)
            }
            FolderWork::Restore { .. } => {
                self.folders_there.push(at);
                (format!("Restored {now}"), None)
            }
        };
        if self.total == 1 {
            self.says = Some(says);
        }
        if let Some(back) = back.filter(|_| self.what != What::Undo) {
            self.undo.push(UndoAction::Folder(FolderBack {
                work: back,
                expects,
            }));
        }
    }

    pub(crate) fn folder_failed(&mut self, job: FolderJob, why: String) {
        let (work, expects) = (job.work, job.expects.unwrap_or_default());
        let at = work.path();
        let name = crate::fs_tree::display_name(&at);
        // Its place can be there again, and its name free again. That's worth another try, and not more than one.
        let may_pass = [crate::folder_work::AWAY, crate::quick_sort::TAKEN];
        if self.what == What::Undo && !self.again && may_pass.iter().any(|p| why.starts_with(p)) {
            self.later.push(UndoAction::Folder(FolderBack {
                work: work.clone(),
                expects,
            }));
        }
        let restores = matches!(work, FolderWork::Restore { .. });
        let what = match work {
            FolderWork::New { .. } => "Couldn't make a folder here".to_string(),
            // Taking a move back is a rename for the disk, and for nobody else.
            FolderWork::Rename { from, to } if from.parent() != to.parent() => {
                format!("Couldn't move {name} back")
            }
            FolderWork::Rename { .. } => format!("Couldn't rename {name}"),
            FolderWork::Remove { .. } => format!("Couldn't remove {name}"),
            FolderWork::Move { .. } => format!("Couldn't move {name}"),
            FolderWork::Copy { .. } => format!("Couldn't copy {name}"),
            FolderWork::Trash { .. } => format!("Couldn't move {name} to the {TRASH}"),
            FolderWork::Restore { .. } | FolderWork::TakeBack { .. } => {
                format!("Couldn't bring back {name}")
            }
        };
        if self.total == 1 && !is_stop(&why) {
            let taken = restores && why.starts_with(crate::quick_sort::TAKEN);
            let reason = crate::quick_sort::reason(&why).map(str::to_string);
            let reason = reason.map(|why| match taken && !self.again {
                true => taken_meanwhile(),
                false => why,
            });
            self.says = Some(what + &reason.map_or(String::new(), |why| format!(". {why}")));
        }
        self.failed.push(((None, at), why));
    }

    /// What's to be said about those that are gone for good. The drive may have a bin, only too small for a film (Armin, 2026-12-31).
    fn no_trash(&self) -> String {
        match self.for_good {
            0 | 1 => format!("It couldn't go to the {TRASH}, so this can't be undone."),
            _ => format!("They couldn't go to the {TRASH}, so this can't be undone."),
        }
    }

    pub fn done(&self) -> usize {
        self.total - self.failed.len()
    }

    /// The files that stayed, with their places in the deck as it is without the ones that left.
    pub fn stayed(&self) -> Vec<Placed> {
        let stays = |i: &usize| self.failed.iter().any(|((at, _), _)| *at == Some(*i));
        let left: Vec<usize> = self.taken.iter().copied().filter(|i| !stays(i)).collect();
        let place = |i: usize| i - left.iter().filter(|&&l| l < i).count();
        let files = self.failed.iter().map(|(file, _)| file);
        files
            .map(|(i, path)| (i.map(place), path.clone()))
            .collect()
    }

    pub fn touches(&mut self, path: &Path) {
        if !self.touched.iter().any(|t| t.parent() == path.parent()) {
            self.touched.push(path.to_path_buf());
        }
    }

    /// While it takes a moment.
    pub fn working(&self) -> String {
        let n = count(self.total, self.photos);
        match &self.what {
            What::Trash => format!("Moving {n} to the {TRASH}…"),
            What::Delete => format!("Deleting {n}…"),
            What::File { to, mode, .. } => match mode {
                SortMode::Move => format!("Moving {n} to {to}…"),
                SortMode::Copy => format!("Copying {n} to {to}…"),
            },
            What::Rename => "Renaming…".to_string(),
            What::NewFolder => "Making a folder…".to_string(),
            What::Undo => format!("Bringing back {n}…"),
        }
    }

    /// Whether Esc can stop it, and then the message says so. The rest of an Undo would have none, and the others take no time.
    pub fn can_stop(&self) -> bool {
        matches!(self.what, What::Trash | What::Delete | What::File { .. })
    }

    /// How far it is. `now`: the bytes of the file it's at, and how many that has. Without a size it's a folder.
    pub fn how_far(&self, now: Option<(u64, Option<u64>)>) -> String {
        if self.stopping {
            return "Stopping…".into();
        }
        let doing = match &self.what {
            What::Trash => format!("Moving to the {TRASH}"),
            What::Delete => "Deleting".to_string(),
            What::File { to, mode, .. } => match mode {
                SortMode::Move => format!("Moving to {to}"),
                SortMode::Copy => format!("Copying to {to}"),
            },
            _ => return self.working(),
        };
        let done = (self.total > 1).then(|| {
            format!(
                "{} of {}",
                number(self.total - self.left),
                number(self.total)
            )
        });
        let part = now.map(|(bytes, of)| match of {
            Some(of) => percent(bytes, of),
            None => crate::meta::human_bytes(bytes),
        });
        let far = match (done, part) {
            (None, None) => return format!("{} Esc stops.", self.working()),
            (Some(done), Some(part)) => format!("{done}, and {part} of the next"),
            (None, Some(far)) if !far.ends_with('%') => format!("{far} so far"),
            (Some(far), None) | (None, Some(far)) => far,
        };
        format!("{doing}: {far}. Esc stops.")
    }

    /// When some of it worked.
    pub fn finished(&self) -> String {
        let said = self.finished_with_them();
        match &self.what {
            What::File { .. } => said + &with_theirs(self.beside, self.done() == 1),
            _ => said,
        }
    }

    fn finished_with_them(&self) -> String {
        let n = count(self.done(), self.photos);
        match &self.what {
            What::Trash if self.for_good >= self.done() => {
                format!("{n} deleted. {}", self.no_trash())
            }
            What::Trash if self.for_good > 0 => {
                let gone = number(self.for_good);
                format!("{n} deleted, {gone} of them for good, as they couldn't go to the {TRASH}")
            }
            What::Trash => format!("{n} moved to the {TRASH}"),
            What::Delete => format!("{n} deleted"),
            What::File { to, mode, .. } => match mode {
                SortMode::Move => format!("{n} moved to {to}"),
                SortMode::Copy => format!("{n} copied to {to}"),
            },
            What::Rename => "Renamed".to_string(),
            What::NewFolder => "Folder made".to_string(),
            // The photos never left, so nothing is back.
            What::Undo if self.copies_gone > 0 && self.copies_gone == self.done() => {
                match self.copies_gone {
                    1 => "1 copy removed".to_string(),
                    n => format!("{} copies removed", number(n)),
                }
            }
            What::Undo => {
                let was = match self.done() {
                    1 => "it was",
                    _ => "they were",
                };
                format!("{n} back where {was}")
            }
        }
    }

    /// The undo that's left for later, in one piece. What it's called goes by what it takes back.
    pub fn take_later(&mut self) -> Option<UndoAction> {
        let mut entries = std::mem::take(&mut self.later);
        let n = count(entries.len(), self.photos);
        let n = n.replace("photo", "Photo").replace("item", "Item");
        let what = match entries.first()? {
            UndoAction::Sorted {
                mode: SortMode::Move,
                ..
            } => "Move",
            UndoAction::Sorted {
                mode: SortMode::Copy,
                ..
            } => "Copy",
            _ => "Delete",
        };
        let undo = match entries.len() {
            // With places in the viewer to go back to, it stays what it is.
            1 if self.rows.is_empty() => entries.remove(0),
            _ => UndoAction::Batch {
                title: format!("{what} {n}"),
                photos: self.photos,
                checked: self.checked.clone(),
                show: self.show.clone(),
                rows: self.rows.clone(),
                entries,
            },
        };
        Some(UndoAction::Again(Box::new(undo)))
    }

    /// What didn't. `None` when everything did.
    pub fn problem(&self) -> Option<String> {
        if self.failed.iter().any(|(_, why)| is_stop(why)) {
            return Some(self.stopped());
        }
        let one = self.later.first().filter(|_| self.total == 1);
        let one = one.map(|_| crate::engine::file_name_of(&self.failed[0].0 .1.to_string_lossy()));
        let taken = self.taken();
        let first = one
            .map(|name| match self.copies_stay() {
                true => couldnt_take_back(&name),
                false if taken => format!("Couldn't bring back {name}. {}", taken_meanwhile()),
                false => couldnt_bring_back(&name),
            })
            .or_else(|| self.failures());
        let mut parts: Vec<String> = first.into_iter().collect();
        let undoing = self.what == What::Undo;
        parts.extend(match self.movies_left {
            0 => None,
            1 if undoing => Some(format!("1 Live Photo video is still in the {TRASH}")),
            n if undoing => Some(format!(
                "{} Live Photo videos are still in the {TRASH}",
                number(n)
            )),
            1 => Some("1 Live Photo video couldn't be deleted".to_string()),
            n => Some(format!(
                "{} Live Photo videos couldn't be deleted",
                number(n)
            )),
        });
        parts.extend(match self.copies_left {
            0 => None,
            1 => Some("1 sorted copy couldn't be removed".to_string()),
            n => Some(format!("{} sorted copies couldn't be removed", number(n))),
        });
        parts.extend(match self.companions_left {
            0 => None,
            1 if self.done() == 1 => Some("1 file that belongs with it stayed behind".into()),
            1 => Some("1 file that belongs with them stayed behind".to_string()),
            n => Some(format!(
                "{} files that belong with them stayed behind",
                number(n)
            )),
        });
        if parts.is_empty() {
            return None;
        }
        // Without a photo that failed, the good news goes first.
        if self.failed.is_empty() {
            parts.insert(0, self.finished());
        }
        Some(parts.join(". "))
    }

    /// Everything that didn't come back has a new one in its place.
    fn taken(&self) -> bool {
        let taken = |why: &str| why.starts_with(crate::quick_sort::TAKEN);
        !self.failed.is_empty() && self.failed.iter().all(|(_, why)| taken(why))
    }

    /// An undo couldn't remove copies, and every one of them is still there with its folder.
    fn copies_stay(&self) -> bool {
        !self.failed.is_empty() && self.failed.iter().all(|(_, why)| why == COPY_STAYS)
    }

    /// Somebody has stopped it. The others are where they were.
    fn stopped(&self) -> String {
        let done = self.done();
        let what = self.was();
        match done {
            0 => format!("Stopped. Nothing was {what}"),
            _ => {
                let was = if done == 1 { "was" } else { "were" };
                let of = count(self.total, self.photos);
                format!("Stopped. {} of {of} {was} {what}", number(done))
            }
        }
    }

    fn was(&self) -> String {
        match &self.what {
            What::Trash => format!("moved to the {TRASH}"),
            What::Delete => "deleted".into(),
            What::File { to, mode, .. } => match mode {
                SortMode::Move => format!("moved to {to}"),
                SortMode::Copy => format!("copied to {to}"),
            },
            What::Rename => "renamed".into(),
            What::NewFolder => "made".into(),
            What::Undo => "brought back".into(),
        }
    }

    fn failures(&self) -> Option<String> {
        let (_, first) = self.failed.first()?;
        let of = count(self.total, self.photos);
        let n = match self.failed.len() {
            all if all == self.total => of,
            some => format!("{} of {of}", number(some)),
        };
        let what = self.was();
        if self.failed.iter().all(|(_, why)| why == COPY_KEPT) {
            let all = self.failed.len();
            let (it, or) = match all {
                1 => ("copy stays", "It or its original has changed since"),
                _ => ("copies stay", "They or their originals have changed since"),
            };
            return Some(format!("{} {it}. {or}", number(all)));
        }
        // They are over there, and nothing is lost. Said as a failure, somebody would do it again and have two of each.
        if let (What::File { to, .. }, true) = (
            &self.what,
            self.failed.iter().all(|(_, why)| why == ORIGINAL_STAYS),
        ) {
            let originals = match self.failed.len() {
                1 => "original",
                _ => "originals",
            };
            return Some(format!(
                "{n} copied to {to}, but the {originals} couldn't be removed"
            ));
        }
        if self.copies_stay() {
            let copies = if self.total == 1 { "copy" } else { "copies" };
            let n = match self.failed.len() {
                all if all == self.total => number(all),
                some => format!("{} of {}", number(some), number(self.total)),
            };
            let more = match self.later.is_empty() {
                true => "",
                false => ". Undo will try once more",
            };
            return Some(format!("{n} {copies} couldn't be removed{more}"));
        }
        if !self.later.is_empty() && !self.taken() {
            return Some(format!("{n} couldn't be {what}. {NOT_THERE}"));
        }
        // One reason for all of them is worth saying. When a drive goes, the first file may fail before its folder is known to be gone.
        let same = self.failed.iter().all(|(_, why)| why == first);
        use crate::quick_sort::{reason, DRIVE_GONE, NO_FOLDER, SOURCE_GONE};
        let known = self.failed.iter().filter_map(|(_, why)| reason(why));
        let known: std::collections::HashSet<_> = known.filter(|r| *r != NO_FOLDER).collect();
        let gone = [DRIVE_GONE, SOURCE_GONE]
            .into_iter()
            .find(|&r| known.len() == 1 && known.contains(r));
        let why = gone.or_else(|| reason(first).filter(|_| same));
        let why = why.map_or(String::new(), |why| format!(". {why}"));
        Some(format!("{n} couldn't be {what}{why}"))
    }

    /// For the Edit menu, after "Undo".
    pub fn title(&self) -> String {
        let n = titled(self.done(), self.photos);
        match &self.what {
            What::Trash | What::Delete => format!("Delete {n}"),
            What::File { mode, .. } => match mode {
                // The first ones couldn't go away, as a folder on a share can't, so what there is to undo are copies (Armin, 2026-12-31: "Undo Move 0 Items").
                SortMode::Move if self.done() == 0 && !self.undo.is_empty() => {
                    format!("Copy {}", titled(self.undo.len(), self.photos))
                }
                SortMode::Move => format!("Move {n}"),
                SortMode::Copy => format!("Copy {n}"),
            },
            What::Rename => "Rename".into(),
            What::NewFolder => "New Folder".into(),
            What::Undo => n,
        }
    }
}

/// "3 Photos", in a menu's title.
pub(crate) fn titled(n: usize, photos: bool) -> String {
    let n = count(n, photos);
    n.replace("photo", "Photo").replace("item", "Item")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(what: What, total: usize, failed: &[&str]) -> Batch {
        Batch {
            rows: Default::default(),
            along: Vec::new(),
            beside: 0,
            id: 1,
            show: Show::First,
            names: false,
            photo: false,
            purged: None,
            what,
            total,
            left: 0,
            photos: true,
            taken: Vec::new(),
            left_screen: None,
            undo: Vec::new(),
            later: Vec::new(),
            again: false,
            withdrawn: Vec::new(),
            one: false,
            touched: Vec::new(),
            returned: Vec::new(),
            gone: Vec::new(),
            renamed: Vec::new(),
            folders: Vec::new(),
            made: None,
            renames: None,
            trouble: false,
            folders_gone: Vec::new(),
            folders_there: Vec::new(),
            says: None,
            arrived: Vec::new(),
            checked: HashSet::new(),
            refused: Vec::new(),
            movies_left: 0,
            copies_gone: 0,
            for_good: 0,
            copies_left: 0,
            companions_left: 0,
            kept: Vec::new(),
            undo_place: 0,
            takes: Default::default(),
            from_trash: false,
            failed: failed
                .iter()
                .map(|w| ((Some(0), PathBuf::new()), w.to_string()))
                .collect(),
            elsewhere: false,
            since: Instant::now(),
            said: None,
            stopping: false,
        }
    }

    /// A folder that was to be moved from a share, which has no Trash for the first one. Both are there now, and Undo takes the copy away.
    #[test]
    fn what_could_only_be_copied_is_undone_as_a_copy() {
        let what = What::File {
            to: "there".into(),
            mode: SortMode::Move,
            shown: true,
        };
        let mut b = batch(what, 1, &[]);
        b.photos = false;
        b.folder_done(
            FolderWork::Move {
                from: "/a/box".into(),
                to: "/b/box".into(),
            },
            Done {
                at: "/b/box".into(),
                stayed: true,
                ..Default::default()
            },
        );
        assert_eq!(b.title(), "Copy 1 Item");
    }

    #[test]
    fn it_says_how_far_it_is() {
        let to = |total, left, what| {
            let mut b = batch(what, total, &[]);
            b.left = left;
            b
        };
        let copy = || What::File {
            to: "Trip".into(),
            mode: SortMode::Copy,
            shown: true,
        };
        let b = to(1_240, 183, copy());
        assert_eq!(
            b.how_far(None),
            "Copying to Trip: 1,057 of 1,240. Esc stops."
        );
        let film = Some((3_400, Some(10_000)));
        assert_eq!(
            to(3, 2, copy()).how_far(film),
            "Copying to Trip: 1 of 3, and 34% of the next. Esc stops."
        );
        assert_eq!(
            to(1, 1, copy()).how_far(film),
            "Copying to Trip: 34%. Esc stops."
        );
        let folder = Some((4_200_000_000, None));
        assert_eq!(
            to(1, 1, copy()).how_far(folder),
            "Copying to Trip: 4.2 GB so far. Esc stops."
        );
        assert_eq!(
            to(1, 1, copy()).how_far(None),
            "Copying 1 photo to Trip… Esc stops."
        );
        assert!(!to(5, 2, What::Undo).how_far(None).contains("Esc"));
    }

    /// From a card that can only be read, a move ends as a copy. "Couldn't be moved" made somebody do it again, and there were two of each.
    #[test]
    fn a_move_that_left_the_originals_says_so() {
        let to = || What::File {
            to: "keep".into(),
            mode: SortMode::Move,
            shown: false,
        };
        let b = batch(to(), 2, &[ORIGINAL_STAYS, ORIGINAL_STAYS]);
        let said = "2 photos copied to keep, but the originals couldn't be removed";
        assert_eq!(b.problem().unwrap(), said);
        let b = batch(to(), 3, &[ORIGINAL_STAYS]);
        let said = "1 of 3 photos copied to keep, but the original couldn't be removed";
        assert_eq!(b.problem().unwrap(), said);
        let b = batch(to(), 3, &[ORIGINAL_STAYS, "Something else."]);
        assert!(b.problem().unwrap().contains("couldn't be moved"));
    }

    /// A card with 10,000 files said "Bringing back 10000 photos…" where the dialog had said "Rename 10,000 Files"
    /// (the test Mac, 2026-12-29).
    #[test]
    fn large_counts_have_commas() {
        assert_eq!(count(999, true), "999 photos");
        assert_eq!(count(10_000, true), "10,000 photos");
        assert_eq!(count(1_234_567, false), "1,234,567 items");
        let b = batch(What::Undo, 10_000, &[]);
        assert_eq!(b.working(), "Bringing back 10,000 photos…");
        assert_eq!(b.finished(), "10,000 photos back where they were");
        let b = batch(What::Trash, 10_000, &[]);
        assert_eq!(b.working(), format!("Moving 10,000 photos to the {TRASH}…"));
        assert_eq!(b.title(), "Delete 10,000 Photos");
        let mut b = batch(What::Delete, 5_000, &[]);
        (b.movies_left, b.copies_left, b.companions_left) = (1_200, 1_300, 1_400);
        assert_eq!(
            b.problem().unwrap(),
            "5,000 photos deleted. 1,200 Live Photo videos couldn't be deleted. \
             1,300 sorted copies couldn't be removed. 1,400 files that belong with them stayed behind"
        );
        let b = batch(What::Delete, 5_000, &["x"; 1_500]);
        assert_eq!(
            b.problem().unwrap(),
            "1,500 of 5,000 photos couldn't be deleted"
        );
    }

    /// Files that nobody saw go along are in the message (#462).
    #[test]
    fn it_says_what_went_along() {
        let keepers = |mode| What::File {
            to: "Keepers".into(),
            mode,
            shown: false,
        };
        let mut b = batch(keepers(SortMode::Move), 2, &[]);
        b.beside = 3;
        let said = "2 photos moved to Keepers, with 3 files that belong to them";
        assert_eq!(b.finished(), said);
        let mut b = batch(keepers(SortMode::Copy), 1, &[]);
        b.beside = 1;
        let said = "1 photo copied to Keepers, with 1 file that belongs to it";
        assert_eq!(b.finished(), said);
    }

    #[test]
    fn it_says_how_many_and_what() {
        let keepers = |mode| What::File {
            to: "Keepers".into(),
            mode,
            shown: false,
        };
        let b = batch(keepers(SortMode::Move), 12, &[]);
        assert_eq!(b.working(), "Moving 12 photos to Keepers…");
        assert_eq!(b.finished(), "12 photos moved to Keepers");
        assert_eq!(b.title(), "Move 12 Photos");
        assert_eq!(b.problem(), None);
        let b = batch(keepers(SortMode::Copy), 3, &["x", "y"]);
        assert_eq!(b.finished(), "1 photo copied to Keepers");
        assert_eq!(
            b.problem().unwrap(),
            "2 of 3 photos couldn't be copied to Keepers"
        );
        // A drive goes in the middle: the first file may fail in another way than the rest.
        use crate::quick_sort::{DRIVE_GONE, NO_FOLDER, SOURCE_GONE};
        for (first, gone) in [
            ("x", DRIVE_GONE),
            (NO_FOLDER, DRIVE_GONE),
            ("x", SOURCE_GONE),
        ] {
            let b = batch(keepers(SortMode::Move), 3, &[first, gone, gone]);
            let said = format!("3 photos couldn't be moved to Keepers. {gone}");
            assert_eq!(b.problem(), Some(said));
        }
        let mut b = batch(What::Trash, 2, &["x", "x"]);
        b.photos = false;
        assert_eq!(
            b.problem().unwrap(),
            format!("2 items couldn't be moved to the {TRASH}")
        );
        let mut b = batch(What::Trash, 3, &[]);
        b.movies_left = 1;
        assert_eq!(
            b.problem().unwrap(),
            format!("3 photos moved to the {TRASH}. 1 Live Photo video couldn't be deleted")
        );
        let mut b = batch(What::Undo, 3, &[]);
        (b.movies_left, b.copies_left) = (2, 1);
        assert_eq!(
            b.problem().unwrap(),
            format!(
                "3 photos back where they were. 2 Live Photo videos are still in the {TRASH}. \
                 1 sorted copy couldn't be removed"
            )
        );
        assert_eq!(
            batch(What::Undo, 1, &[]).finished(),
            "1 photo back where it was"
        );
        assert_eq!(
            batch(What::Undo, 2, &[]).finished(),
            "2 photos back where they were"
        );
    }
}
