//! What somebody has thrown away in Blaze since it was started, and deleting just that for good (task #412): a photographer sorts out for an hour, can undo all
//! of it, and then gets rid of it at one go. What other programs have put in the Trash is left alone, and there's no command for all of it.
//!
//! The list is only ever in memory, and closing Blaze forgets it and deletes nothing. Something is on it only if somebody has asked for exactly that: not the
//! first one of a folder that went to another drive, nor a copy that an Undo has taken back.
//!
//! **Nothing is deleted that isn't surely the same.** Each entry is noted where it lies in the Trash, as soon as it's there: which file it is by the disk's own
//! number, and what's in it if it's a folder. Before the question and once more right before it goes, on a thread, it's looked at again
//! ([`crate::delete::delete_from_trash`]).

use crate::delete::RestoreHandle;
use crate::file_stamp::FileStamp;
use crate::folder_contents::Contents;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

/// Which entry of the Trash that is, for comparing.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Key(pub String);

/// On the Mac the time that the disk has for it. On Linux the entry's info file, and Windows has that in `entry`.
#[cfg(target_os = "macos")]
pub(crate) type CameIn = (i64, i64);
#[cfg(not(target_os = "macos"))]
pub(crate) type CameIn = (FileStamp, Vec<u8>);

/// One file or folder in the Trash, as it was when Blaze had put it there.
#[derive(Clone)]
pub(crate) struct Noted {
    pub handle: RestoreHandle,
    pub stamp: FileStamp,
    /// When it came into the Trash, by its disk. Somebody can have taken it out and put it back in, and then it's their doing.
    #[cfg_attr(windows, allow(dead_code))]
    pub came_in: Option<CameIn>,
    /// Where it lies.
    #[cfg(unix)]
    pub at: PathBuf,
    /// What's in it, for a folder.
    pub holds: Option<Contents>,
    /// The entry in the Recycle Bin by its numbers, with its `$I` and what's in it, checked through the handles that delete it.
    #[cfg(windows)]
    pub entry: crate::bin_entry::Entry,
}

impl Noted {
    pub fn size(&self) -> u64 {
        self.holds
            .as_ref()
            .map_or(self.stamp.size(), Contents::size)
    }
}

/// One thing that somebody has thrown away: a file, a Live Photo with its movie, or a folder.
#[derive(Clone)]
pub(crate) struct Discard {
    pub number: u64,
    /// Where it was, and when somebody has thrown it away.
    pub from: PathBuf,
    pub when: SystemTime,
    /// The photo first. Without a note there's no telling, so it stays in the Trash.
    pub parts: Vec<Noted>,
}

/// One line of the list in the question: what it is, the folder that it was in, when it went, and how large it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub folder: String,
    pub when: SystemTime,
    pub size: String,
}

impl Discard {
    pub fn name(&self) -> String {
        crate::engine::file_name_of(&self.from.to_string_lossy())
    }

    fn line(&self) -> Line {
        let folder = self.from.parent().unwrap_or(Path::new(""));
        Line {
            name: self.name(),
            folder: crate::engine::file_name_of(&folder.to_string_lossy()),
            when: self.when,
            size: crate::words::size(self.size()),
        }
    }

    pub fn size(&self) -> u64 {
        self.parts.iter().map(Noted::size).sum()
    }

    pub fn has(&self, key: &Key) -> bool {
        self.parts.iter().any(|p| p.handle.key() == *key)
    }
}

/// Why one stays in the Trash.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stays {
    /// It's another one by now, or something in it has changed. It's not on the list any longer.
    Another,
    /// It isn't in the Trash any more.
    Gone,
    /// It's locked, or something in it is, or in a folder that nobody may change. Nothing of it was touched.
    Locked,
    /// The system stopped in the middle of a folder. The rest of it is there.
    Partly,
    /// Its drive isn't there.
    Away,
    /// It was that one, and the system didn't let go of it.
    Failed,
    Stopped,
}

/// All of them, the oldest first. In memory only.
#[derive(Default)]
pub struct Trashed {
    list: Vec<Discard>,
    next: u64,
    /// Thrown away as well, but nobody can say for sure which one it is there, as on a memory card (exFAT). Those stay in the Trash.
    unsure: Vec<Key>,
    /// Folders, while somebody notes what's in them.
    pub(crate) noting: Vec<Noting>,
    /// Somebody looks at them, before the question.
    pub(crate) looking: Option<Looking>,
    /// The ones that the question on screen is about. Whatever is thrown away after it came up isn't.
    pub(crate) asked: Option<Vec<Discard>>,
}

/// A folder, while somebody notes what's in it.
pub(crate) struct Noting {
    pub from: PathBuf,
    pub when: SystemTime,
    pub key: Option<Key>,
    pub answer: std::sync::mpsc::Receiver<Vec<Noted>>,
}

pub(crate) struct Looking {
    pub answer: std::sync::mpsc::Receiver<Looked>,
    pub stop: std::sync::Arc<AtomicBool>,
    pub since: std::time::Instant,
    pub told: bool,
}

/// What a look has found.
#[derive(Default)]
pub(crate) struct Looked {
    pub there: Vec<Discard>,
    /// They aren't what they were, or aren't there, so they leave the list.
    pub leave: Vec<u64>,
    /// Why each of the others stays, or isn't there.
    pub stay: Vec<Stays>,
}

impl Trashed {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub(crate) fn all(&self) -> Vec<Discard> {
        self.list.clone()
    }

    /// What the question on screen is about, line by line, and what went first is at the top: with Blaze open for days somebody may have forgotten about that (the
    /// owner, 2026-12-30). Empty for a single one, which the question names.
    pub fn lines(&self) -> Vec<Line> {
        let asked = self.asked.as_deref().unwrap_or_default();
        let mut all: Vec<&Discard> = asked.iter().filter(|_| asked.len() > 1).collect();
        all.sort_by_key(|d| d.when);
        all.into_iter().map(Discard::line).collect()
    }

    pub(crate) fn add(&mut self, from: PathBuf, when: SystemTime, parts: Vec<Noted>) {
        if parts.is_empty() {
            return;
        }
        self.next += 1;
        self.list.push(Discard {
            number: self.next,
            from,
            when,
            parts,
        });
    }

    /// It has been brought back, or it's gone for good.
    pub(crate) fn forget(&mut self, key: &Key) {
        self.list.retain(|d| !d.has(key));
        self.unsure.retain(|k| k != key);
    }

    pub(crate) fn add_unsure(&mut self, key: Key) {
        self.unsure.push(key);
    }

    pub(crate) fn unsure(&self) -> usize {
        self.unsure.len()
    }

    pub(crate) fn drop_numbers(&mut self, numbers: &[u64]) {
        self.list.retain(|d| !numbers.contains(&d.number));
    }

    /// `File > Permanently Delete 37 Trashed Items…`, or `None` when there's nothing.
    pub fn menu_words(&self) -> Option<String> {
        match self.len() {
            0 => None,
            1 => Some("Permanently Delete 1 Trashed Item…".into()),
            n => Some(format!(
                "Permanently Delete {} Trashed Items…",
                crate::words::number(n)
            )),
        }
    }
}

/// Look at all of them where they lie. **On a thread**: it asks their drives, and goes through the folders among them.
pub(crate) fn look(all: Vec<Discard>, stop: &AtomicBool) -> Looked {
    let mut looked = Looked::default();
    for one in all {
        // Both parts of a Live Photo, or it isn't what somebody has thrown away.
        let stays = one
            .parts
            .iter()
            .find_map(|p| crate::delete::still_in_trash(p, stop).err());
        match stays {
            None => looked.there.push(one),
            Some(why) => {
                if matches!(why, Stays::Another | Stays::Gone) {
                    looked.leave.push(one.number);
                }
                looked.stay.push(why);
            }
        }
    }
    looked
}

pub(crate) const TRASH: &str = if cfg!(target_os = "windows") {
    "Recycle Bin"
} else {
    "Trash"
};

/// The question: its first line, and what's below it. `stay`: why each of the others isn't in it, and `unsure` are where Blaze can't tell them apart.
pub(crate) fn question(there: &[Discard], stay: &[Stays], unsure: usize) -> (String, String) {
    let app = crate::APP_NAME;
    let number = crate::words::number;
    let size = crate::words::size(there.iter().map(Discard::size).sum());
    let (title, what) = match there {
        [one] => (
            format!("Permanently delete “{}”?", one.name()),
            format!("You moved it to the {TRASH} in {app} during this session. Its size is {size}."),
        ),
        all => (
            format!("Permanently delete {} items?", number(all.len())),
            format!("You moved these items to the {TRASH} in {app} during this session. They total {size}."),
        ),
    };
    let count = |why: Stays| stay.iter().filter(|s| **s == why).count();
    let also = [
        (
            count(Stays::Another),
            "has changed since then, so it stays",
            "have changed since then, so they stay",
        ),
        (
            count(Stays::Gone),
            "isn’t in the {TRASH} anymore",
            "aren’t in the {TRASH} anymore",
        ),
        (
            count(Stays::Locked),
            "is locked, or has something locked in it, so it stays",
            "are locked, or have something locked in them, so they stay",
        ),
        (
            count(Stays::Away),
            "is on a drive that isn’t connected, so it stays",
            "are on a drive that isn’t connected, so they stay",
        ),
        (
            unsure,
            "is on a drive where Blaze can’t do this safely, so it stays",
            "are on a drive where Blaze can’t do this safely, so they stay",
        ),
    ];
    let also = also.into_iter().map(|(n, one, many)| match n {
        0 => String::new(),
        1 => format!(" One more {one}."),
        n => format!(" {} more {many}.", number(n)),
    });
    let also = also.collect::<String>().replace("{TRASH}", TRASH);
    let text = format!(
        "{what}{also} Other items in the {TRASH} will be left alone. You can’t undo this action."
    );
    (title, text)
}

/// What's said when it's done: so many are gone, and why the others aren't.
pub(crate) fn done(gone: usize, stay: &[Stays]) -> String {
    let number = crate::words::number;
    let count = |why: Stays| stay.iter().filter(|s| **s == why).count();
    let items = |n: usize| match n {
        1 => "1 item".to_string(),
        n => format!("{} items", number(n)),
    };
    let mut all = match gone {
        // Some of it is gone.
        0 if stay.contains(&Stays::Partly) => String::new(),
        0 => "Nothing was deleted".to_string(),
        n => format!("{} permanently deleted", items(n)),
    };
    let left = [
        (
            Stays::Another,
            "changed since, so it was left alone",
            "changed since, so they were left alone",
        ),
        (
            Stays::Gone,
            "isn’t in the Trash anymore",
            "aren’t in the Trash anymore",
        ),
        (
            Stays::Locked,
            "is locked, or has something locked in it",
            "are locked, or have something locked in them",
        ),
        (
            Stays::Away,
            "is on a drive that isn’t there",
            "are on a drive that isn’t there",
        ),
        (
            Stays::Partly,
            "couldn’t be deleted completely",
            "couldn’t be deleted completely",
        ),
        (Stays::Failed, "couldn’t be deleted", "couldn’t be deleted"),
        (
            Stays::Stopped,
            "is still in the Trash",
            "are still in the Trash",
        ),
    ];
    for (why, one, many) in left {
        match count(why) {
            0 => {}
            1 => all += &format!(". 1 {one}"),
            n => all += &format!(". {} {many}", number(n)),
        }
    }
    let all = all.trim_start_matches(". ");
    all.replace("the Trash", &format!("the {TRASH}"))
}

/// Nothing is on the list. The menu's command is gray then, but a key may be given to it. `unsure`: something was thrown away, on a drive that doesn't tell its files
/// apart.
pub(crate) fn nothing(unsure: usize) -> String {
    let place = crate::elsewhere::SHOW.trim_start_matches("Show in ");
    match unsure {
        0 => format!("Nothing from this session is in the {TRASH}"),
        _ => format!("Blaze can’t safely delete from that drive’s {TRASH}. {place} can"),
    }
}

pub(crate) fn checking() -> String {
    format!("Checking what’s in the {TRASH}…")
}
