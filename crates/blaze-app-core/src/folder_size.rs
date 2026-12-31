//! How large a folder is: everything in it, added up (task #365, JD, 2026-12-31). No system says that by itself. Finder, File Explorer and `du` add it up as well, and so does this, with
//! the listing that has names and sizes in one go ([`folder_list`](crate::folder_list)).
//!
//! **What counts:** every file, hidden ones too, with the size that the list shows for it. A link counts nothing and isn't followed, so nobody goes round in circles. Another drive or a
//! share that's mounted inside isn't part of the folder. Nothing is ever downloaded: a file in the cloud says how large it is, and a folder that's only there says nothing.
//!
//! **Without being asked** ([`By::Itself`]) it's only done where it costs little and bothers nobody: on a disk of this computer, never where the Mac would ask for permission, and it gives
//! up after a while. What can't be added up completely has no size then, because a number that's too small is worse than none. **When somebody asks** ([`By::Somebody`]) all of that is
//! theirs to decide, and what couldn't be read is said. RAM only.

use crate::browse_counts::{
    home_that_asks, in_the_cloud, is_a_library, mac_would_ask, stays_closed,
};
use crate::readers::{Place, Readers};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum By {
    Itself,
    Somebody,
}

/// How it's done.
#[derive(Clone, Copy, Debug)]
pub(crate) struct How {
    pub by: By,
    /// So long it may work on one folder, without the rests.
    pub limit: Option<Duration>,
    /// The Mac would ask for permission before Blaze can look into a photo library and the like.
    pub mac_asks: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Sum {
    pub bytes: u64,
    pub files: u64,
    /// Some of it couldn't be read, so it's larger than this.
    pub more: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Added {
    Up(Sum),
    OutOfTime,
    Unknown,
    CalledOff,
}

/// What whoever asked has in their hands while it goes on.
#[derive(Clone, Default)]
pub(crate) struct Reins {
    pub off: Arc<AtomicBool>,
    /// Photos fly by, and the drive is theirs.
    pub rests: Arc<AtomicBool>,
    pub so_far: Arc<AtomicU64>,
}

impl Reins {
    /// Waits while it rests. `false`: nobody wants to know any more.
    fn go_on(&self) -> bool {
        while self.rests.load(Ordering::Relaxed) && !self.off.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
        !self.off.load(Ordering::Relaxed)
    }
}

/// Which drive something is on. Windows mounts a drive in a folder with a link, and those aren't followed.
#[cfg(unix)]
fn drive(about: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(about)
}

#[cfg(not(unix))]
fn drive(_: &std::fs::Metadata) -> u64 {
    0
}

/// Everything in `folder`, on a worker.
pub(crate) fn add_up(folder: &Path, how: How, reins: &Reins) -> Added {
    let Ok(own) = std::fs::symlink_metadata(folder) else {
        return Added::Unknown;
    };
    let mut sum = Sum::default();
    let mut left = vec![folder.to_path_buf()];
    let mut worked = Duration::ZERO;
    while let Some(at) = left.pop() {
        if !reins.go_on() {
            return Added::CalledOff;
        }
        if how.limit.is_some_and(|most| worked > most) {
            return Added::OutOfTime;
        }
        let began = Instant::now();
        let first = at == folder;
        if !add_one(&at, first, drive(&own), how, reins, &mut sum, &mut left) {
            match how.by {
                By::Itself => return Added::Unknown,
                By::Somebody => sum.more = true,
            }
        }
        worked += began.elapsed();
        reins.so_far.store(sum.bytes, Ordering::Relaxed);
    }
    // The listing of the last one may have been broken off.
    match reins.off.load(Ordering::Relaxed) {
        true => Added::CalledOff,
        false => Added::Up(sum),
    }
}

/// The files right in `at`, and its folders for later. `false`: not all of that could be looked at. `first`: it's the
/// folder that was asked about, which no listing has said anything of yet.
#[allow(clippy::too_many_arguments)]
fn add_one(
    at: &Path,
    first: bool,
    own: u64,
    how: How,
    reins: &Reins,
    sum: &mut Sum,
    left: &mut Vec<PathBuf>,
) -> bool {
    // On Windows the listing has said what each folder in it is (`Entry::is_closed`), so only the first is asked.
    if first || !cfg!(windows) {
        let Ok(about) = std::fs::symlink_metadata(at) else {
            return false;
        };
        if !about.is_dir() || drive(&about) != own {
            return true;
        }
        if in_the_cloud(&about) {
            return false;
        }
    }
    let Ok(all) = crate::folder_list::list(at, &reins.off) else {
        return false;
    };
    let mut complete = true;
    for (entry, facts) in all {
        if entry.is_file() {
            let size = facts.and_then(|f| f.size);
            // Linux doesn't say it with the names.
            let asked = || Some(std::fs::symlink_metadata(entry.path()).ok()?.len());
            match size.or_else(asked) {
                Some(size) => sum.bytes = sum.bytes.saturating_add(size),
                None => complete = false,
            }
            sum.files += 1;
        } else if entry.is_closed() {
            // Its contents aren't here, or aren't the drive's to say: it isn't gone into, so it's more than this.
            complete = false;
        } else if entry.is_folder() || entry.is_item() {
            let asks = how.by == By::Itself && how.mac_asks;
            if asks && is_a_library(&entry.file_name().to_string_lossy()) {
                return false;
            }
            left.push(entry.into_path());
        }
    }
    complete
}

/// Whether nobody minds that Blaze adds up `folder` without being asked. It asks the drive, so on a worker.
fn may_add_up(home: Option<&Path>, folder: &Path) -> bool {
    let Some((listed, name)) = folder.parent().zip(folder.file_name()) else {
        return false;
    };
    let Ok(listed) = listed.canonicalize() else {
        return false;
    };
    let real = listed.join(name);
    let asks = |home: &Path| mac_would_ask(home, &listed, &real);
    if home.is_some_and(asks) || Place::of(&real) != Place::of(&listed) || stays_closed(folder) {
        return false;
    }
    let on = |path: &Path| std::fs::symlink_metadata(path).ok().map(|m| drive(&m));
    on(&listed) == on(&real) && crate::waveform::is_local(&real) && !is_on_a_disc(&real)
}

/// A CD, DVD or Blu-ray, which would be heard for minutes.
fn is_on_a_disc(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `path` ends in a zero, and `info` is read only when the call has filled it.
        let info = unsafe {
            if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
                return false;
            }
            info.assume_init()
        };
        #[cfg(target_os = "macos")]
        {
            let name = info.f_fstypename.iter().take_while(|&&c| c != 0);
            let name: Vec<u8> = name.map(|&c| c.cast_unsigned()).collect();
            [&b"cd9660"[..], b"udf", b"cddafs"].contains(&&name[..])
        }
        #[cfg(not(target_os = "macos"))]
        [0x9660, 0x1501_3346].contains(&(info.f_type as u32))
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        use windows::core::PCWSTR;
        const DISC: u32 = 5; // DRIVE_CDROM
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return false;
        };
        let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
        // SAFETY: a nul-terminated text that outlives the call.
        unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) == DISC }
    }
}

/// One answer: the folder or file, what came of it, and how long that took.
pub(crate) type Answer = (PathBuf, Added, Duration);

/// Add these up, one after the other, and tell each at once. On a worker.
pub(crate) fn work(
    folders: Vec<(PathBuf, Reins)>,
    by: By,
    limit: Option<Duration>,
    tell: impl Fn(Answer) -> bool,
) {
    let home = home_that_asks().and_then(|h| h.canonicalize().ok());
    let how = How {
        by,
        limit,
        mac_asks: home.is_some(),
    };
    for (at, reins) in folders {
        let began = Instant::now();
        let added = match by {
            By::Itself if !may_add_up(home.as_deref(), &at) => Added::Unknown,
            By::Itself => add_up(&at, how, &reins),
            // Somebody can also have chosen a file, or a link to a folder.
            By::Somebody => match std::fs::metadata(&at) {
                Ok(about) if about.is_file() => Added::Up(Sum {
                    bytes: about.len(),
                    files: 1,
                    more: false,
                }),
                Ok(_) => add_up(&at.canonicalize().unwrap_or(at.clone()), how, &reins),
                Err(_) => Added::Unknown,
            },
        };
        if added == Added::CalledOff || !tell((at, added, began.elapsed())) {
            return;
        }
    }
}

/// Folders that are being added up. Dropped, nobody waits for them any more.
pub(crate) struct Adding {
    pub by: By,
    pub about: Vec<(PathBuf, Reins)>,
    pub off: Arc<AtomicBool>,
    pub rests: Arc<AtomicBool>,
    pub answers: Receiver<Answer>,
    pub when: (u64, u64),
    /// Where somebody was then. Whoever has gone somewhere else doesn't want to know any more.
    pub place: crate::browse::Place,
    pub began: Instant,
    /// They have taken longer than the others get.
    pub slow: bool,
    /// Of those that somebody asked for: all of them so far, and how many there are.
    pub total: Sum,
    pub asked_for: Vec<PathBuf>,
    pub said_so: bool,
}

impl Drop for Adding {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

struct Known {
    when: (u64, u64),
    size: Option<u64>,
    /// Some of it couldn't be read, or is only in the cloud, so it's larger than that.
    more: bool,
    at: Instant,
    took: Duration,
    /// Somebody has pressed Refresh since, and doesn't wait for the time below.
    asked_again: bool,
}

impl Known {
    /// A folder in which something changes all the time isn't added up all the time: 20 times as long as that takes, nobody does it again.
    fn rests_until(&self) -> Instant {
        match self.asked_again {
            true => self.at,
            false => self.at + (self.took * 20).max(Duration::from_secs(1)),
        }
    }
}

/// Which rows were looked at last: the version, the first and the last one, which listing it was, and whether it was about all rows.
pub(crate) type Plan = (u64, usize, usize, (u64, u64), bool);

/// Whoever goes through more folders than this begins anew.
const MOST: usize = 20_000;

#[derive(Default)]
pub(crate) struct FolderSizes {
    known: HashMap<PathBuf, Known>,
    /// Those that take longer than the first try has. They're next when all others in view have a size.
    pub slow: HashSet<PathBuf>,
    pub adding: Option<Adding>,
    pub planned: Option<Plan>,
    /// When one of them can be added up again.
    pub due: Option<Instant>,
    again: u64,
    came_back: u64,
    /// Another number whenever a size is another one.
    pub told: u64,
    /// What `told` was when the rows were last put in the order of their sizes.
    pub sorted: u64,
    pub so_far: u64,
    /// The list has no room for its Size column, or shows only pictures. Then nobody sees a size, and none is added up.
    pub out_of_sight: bool,
    /// Threads of their own, as a click never waits for these.
    pub readers: Readers,
}

impl FolderSizes {
    /// The folder's size, or what there is of it while somebody waits for it.
    pub fn of(&self, folder: &Path) -> Option<u64> {
        let waits = self.adding.as_ref().filter(|a| a.by == By::Somebody);
        let running = waits.and_then(|a| a.about.iter().find(|(f, _)| f == folder));
        let running = running.map(|(_, r)| r.so_far.load(Ordering::Relaxed));
        running
            .filter(|&bytes| bytes > 0)
            .or_else(|| self.known.get(folder)?.size)
    }

    /// Whether it's more than that.
    pub fn is_more(&self, folder: &Path) -> bool {
        let running = self.adding.as_ref().filter(|a| a.by == By::Somebody);
        let running = running.is_some_and(|a| a.about.iter().any(|(f, _)| f == folder));
        !running && self.known.get(folder).is_some_and(|k| k.more)
    }

    /// All that are known, for sorting.
    pub fn all(&self) -> HashMap<PathBuf, u64> {
        let known = self.known.iter();
        known
            .filter_map(|(f, k)| Some((f.clone(), k.size?)))
            .collect()
    }

    pub fn now(&self, listing: u64) -> (u64, u64) {
        // Coming back to Blaze is as good as another listing.
        (listing.wrapping_add(self.came_back << 32), self.again)
    }

    /// Blaze is in front again, and another program may have written something deep in a folder, which nobody hears of. What somebody had calculated on a share stays.
    pub fn came_back(&mut self) {
        self.came_back += 1;
        self.planned = None;
    }

    /// Whether this one should be added up. If only later, that's noted.
    pub fn is_old(&mut self, folder: &Path, now: (u64, u64), clock: Instant) -> bool {
        let Some(known) = self.known.get(folder) else {
            return true;
        };
        if known.when == now {
            return false;
        }
        let until = known.rests_until();
        if clock < until {
            self.due = Some(self.due.map_or(until, |due| due.min(until)));
        }
        clock >= until
    }

    /// `None`: nobody could add it up. What somebody had calculated stays then, until Blaze itself changes something.
    pub fn learn(
        &mut self,
        folder: PathBuf,
        now: (u64, u64),
        sum: Option<Sum>,
        (at, took): (Instant, Duration),
    ) {
        if self.known.len() >= MOST {
            self.known.clear();
        }
        self.slow.remove(&folder);
        let before = self.known.get(&folder);
        let is = |k: &Known| (k.size, k.more);
        let stays = before.filter(|k| k.when.1 == now.1).map(is);
        // Nothing of it could be read: that's no size at all, and "0 KB" would be an empty folder's.
        let sum = sum.filter(|sum| sum.bytes > 0 || !sum.more);
        let sum = sum.map(|sum| (Some(sum.bytes), sum.more));
        let (size, more) = sum.or(stays).unwrap_or_default();
        self.told += u64::from(before.map(is).unwrap_or_default() != (size, more));
        let known = Known {
            when: now,
            size,
            more,
            at,
            took,
            asked_again: false,
        };
        self.known.insert(folder, known);
    }

    /// Files have come or gone somewhere. What's known stays until there's an answer.
    pub fn look_again(&mut self) {
        self.again += 1;
        self.planned = None;
    }

    /// Somebody wants to see what's there now.
    pub fn refresh(&mut self) {
        let known = self.known.values_mut();
        known.for_each(|k| k.asked_again = true);
        self.look_again();
    }
}

/// Where the folder is, for its thread.
pub(crate) fn place_of(folder: &Path) -> Place {
    Place::of(folder)
}

#[cfg(test)]
#[path = "folder_size_tests.rs"]
mod tests;
