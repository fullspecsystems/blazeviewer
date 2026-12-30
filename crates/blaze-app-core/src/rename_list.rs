//! What a renaming leaves on the disk while it's at work (task #369), and never afterwards: the old and new names, in case that Blaze or the computer
//! stops in the middle. The owner, 2026-12-29: "we might have to also keep some kind of data in place so that if a batch name fails, we can easily
//! revert. But at the same time, we don't want to keep track of a bunch of metadata that could be privacy compromising." So it has names and nothing
//! else, it's deleted as soon as the last file is done, and nobody else can read it.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use blaze_pattern::{composed, Step};

use crate::rename_batch::{aside, blocks, moves, new_tag, remove_empty, unit_of, Move, Unit};

const BEGINS: &str = "Blaze is renaming";
const VERSION: u32 = 1;

/// The list of a renaming that's at work. It's locked for as long, so another Blaze that starts meanwhile leaves it alone.
pub struct List {
    path: PathBuf,
    pub(crate) tag: String,
    file: Option<File>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Head {
    what: String,
    version: u32,
    tag: String,
    units: Vec<Unit>,
    /// Which file each of them is, for each unit's files.
    which: Vec<Vec<Option<Which>>>,
    made: Vec<PathBuf>,
    /// It takes a renaming back, so the old names are the ones it goes to.
    #[serde(default)]
    back: bool,
}

/// What a file keeps when it gets another name. Two that have changed places can only be told apart by this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Which {
    /// The disk's own number for it.
    number: u64,
    len: u64,
    /// When it was changed, in seconds since 1970 and the rest in nanoseconds. Photos of older things have times before that.
    secs: i64,
    nanos: u32,
}

impl Which {
    pub(crate) fn of(path: &Path) -> Option<Which> {
        let about = std::fs::symlink_metadata(path).ok()?;
        let (secs, nanos) = match about.modified().ok()?.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => (after.as_secs() as i64, after.subsec_nanos()),
            Err(e) => (
                -(e.duration().as_secs() as i64) - 1,
                e.duration().subsec_nanos(),
            ),
        };
        Some(Which {
            number: number(path, &about)?,
            len: if about.is_dir() { 0 } else { about.len() },
            secs,
            nanos,
        })
    }
}

impl Which {
    /// Without its time, which some shares tell differently a moment later.
    pub(crate) fn is(&self, other: &Which) -> bool {
        (self.number, self.len) == (other.number, other.len)
    }
}

#[cfg(unix)]
fn number(_: &Path, about: &std::fs::Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::ino(about))
}

#[cfg(windows)]
fn number(path: &Path, _: &std::fs::Metadata) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    // Also a folder, and a link itself. Only to ask about it, which works while somebody else has it open.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let mut options = OpenOptions::new();
    options
        .access_mode(0)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT);
    let file = options.open(path).ok()?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open until the end of this function, and the structure is of the size that Windows expects.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut about) }.ok()?;
    Some(u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow))
}

impl List {
    /// Write it down before the first file is touched. `Err`: then nothing is renamed either.
    /// `undoes`: it takes a renaming back, which had made these folders.
    pub fn begin(folder: &Path, units: &[Unit], undoes: Option<&[PathBuf]>) -> io::Result<List> {
        std::fs::create_dir_all(folder)?;
        let tag = new_tag();
        let head = Head {
            what: BEGINS.into(),
            version: VERSION,
            tag: tag.clone(),
            units: units.to_vec(),
            which: units
                .iter()
                .map(|u| u.files.iter().map(|m| Which::of(&m.from)).collect())
                .collect(),
            made: undoes.map_or_else(|| new_folders(units), <[PathBuf]>::to_vec),
            back: undoes.is_some(),
        };
        let mut text = serde_json::to_vec(&head)?;
        text.push(b'\n');
        for n in 0..1000 {
            let path = folder.join(format!("renaming-{}-{n}.list", std::process::id()));
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = match options.open(&path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                file => file?,
            };
            let mut list = List {
                path,
                tag,
                file: Some(file),
            };
            let written = list.file.as_mut().map(|file| {
                // Another Blaze that looks for lists may have it for a moment. Some network folders have no locks.
                let _ = file.lock();
                file.write_all(&text)?;
                // Against a power failure, which no test can tell. Thousands of them hold up every other test on that disk.
                if cfg!(test) {
                    return Ok(());
                }
                file.sync_all()
            });
            if let Some(Err(e)) = written {
                list.end();
                return Err(e);
            }
            return Ok(list);
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// This block is done. When Blaze ends the disk still gets it, and when the power goes, [`Left::read`] looks for itself.
    pub(crate) fn done(&mut self, block: usize) {
        self.note(&format!("+{block}\n"));
    }

    pub(crate) fn skipped(&mut self, block: usize) {
        self.note(&format!("-{block}\n"));
    }

    /// So many renames of this block are done. Fewer than before: it's being put back, because the next one couldn't be done.
    pub(crate) fn within(&mut self, block: usize, renames: usize) {
        self.note(&format!(">{block}.{renames}\n"));
    }

    /// All of a line at once, so that none ends in the middle.
    fn note(&mut self, line: &str) {
        if let Some(file) = &mut self.file {
            let _ = file.write_all(line.as_bytes());
        }
    }

    /// Every file is where it should be, so nobody needs it any more.
    pub fn end(mut self) {
        self.file = None; // Windows deletes no open file
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Folders that aren't there yet, the outer ones first.
fn new_folders(units: &[Unit]) -> Vec<PathBuf> {
    let mut known = HashSet::new();
    let mut new = Vec::new();
    for to in units
        .iter()
        .flat_map(|u| &u.files)
        .filter_map(|m| m.to.parent())
    {
        let mut missing = Vec::new();
        for at in to.ancestors() {
            if !known.insert(at.to_path_buf()) || std::fs::symlink_metadata(at).is_ok() {
                break;
            }
            missing.push(at.to_path_buf());
        }
        new.extend(missing.into_iter().rev());
    }
    new
}

/// What a renaming has left that never came to its end.
pub struct Left {
    path: PathBuf,
    file: File,
    /// These have their new names. Going back is a renaming like any other.
    pub renamed: Vec<Unit>,
    /// These still have their old ones.
    pub waiting: Vec<Unit>,
    /// Folders that were made for it, or would have been.
    pub made: Vec<PathBuf>,
}

impl Left {
    /// The ones in this folder whose Blaze isn't there any more, the newest first: after a second crash it's about the names that the older one
    /// left. On a worker: it asks the disks that the files are on.
    pub fn find(folder: &Path) -> Vec<Left> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let named = |path: &PathBuf| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            name.starts_with("renaming-") && name.ends_with(".list")
        };
        let mut paths: Vec<PathBuf> = entries.map(|e| e.path()).filter(named).collect();
        paths.sort();
        paths.sort_by_key(|p| {
            std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok())
        });
        paths
            .iter()
            .filter_map(|p| Left::read(p).ok().flatten())
            .collect()
    }

    /// `None`: somebody is still at work on it, or it never began. The latter is deleted, but not before it's a minute old: another Blaze may
    /// be about to write it.
    fn read(path: &Path) -> io::Result<Option<Left>> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        if matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
            return Ok(None);
        }
        let mut text = String::new();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_string(&mut text)?;
        let mut lines = text.split_inclusive('\n');
        let head = lines.next().filter(|l| l.ends_with('\n'));
        let head = head.and_then(|l| serde_json::from_str::<Head>(l).ok());
        let Some(head) = head.filter(|h| h.what == BEGINS && h.version == VERSION) else {
            // The first file is touched only after all of the list is on the disk.
            let age = file.metadata()?.modified()?.elapsed();
            if !text.contains('\n') && age.is_ok_and(|a| a.as_secs() >= 60) {
                drop(file);
                std::fs::remove_file(path)?;
            }
            return Ok(None);
        };
        let units = head.units;
        let blocks = blocks(&units);
        // How far it was, as far as that was written down: so many blocks, and so many renames of the next one.
        let (mut at, mut skipped) = ((0, 0), HashSet::new());
        for line in lines.filter(|l| l.ends_with('\n')) {
            let (sign, n) = line.trim_end().split_at_checked(1).unwrap_or_default();
            let (block, renames) = n.split_once('.').unwrap_or((n, "0"));
            let (Ok(block), Ok(renames)) = (block.parse::<usize>(), renames.parse::<usize>())
            else {
                continue;
            };
            if sign == "-" {
                skipped.insert(block);
            }
            at = if sign == ">" {
                (block, renames)
            } else {
                (block + 1, 0)
            };
        }
        // Every rename in its order, and whose it is.
        let mut all: Vec<(usize, usize, Move)> = Vec::new();
        let mut noted = 0;
        for (b, block) in blocks
            .iter()
            .enumerate()
            .filter(|(b, _)| !skipped.contains(b))
        {
            let begins = all.len();
            for step in block {
                let one = moves(&units, step, &head.tag).into_iter().enumerate();
                all.extend(one.map(|(i, m)| (unit_of(step), i, m)));
            }
            if b < at.0 {
                noted = all.len();
            } else if b == at.0 {
                noted = begins + at.1.min(all.len() - begins);
            }
        }
        let (reached, sure) = how_far(&units, &all, noted);
        let mut now: Vec<Vec<PathBuf>> = units
            .iter()
            .map(|u| u.files.iter().map(|m| m.from.clone()).collect())
            .collect();
        for (n, i, one) in &all[..reached] {
            now[*n][*i] = one.to.clone();
        }
        let mut listed = Listed::default();
        for (n, unit) in units.iter().enumerate() {
            for (i, m) in unit.files.iter().enumerate() {
                if id(&m.from) == id(&m.to) {
                    // Only its letters' case changes, and the disk may take both for the same. Its folder knows how it's written.
                    let written = [&m.to, &m.from].into_iter().find(|p| listed.has(p));
                    now[n][i] = written.unwrap_or(&now[n][i]).clone();
                } else if !sure {
                    // The names leave it open, as after two files have changed places. So look which file it is.
                    let which = head.which.get(n).and_then(|w| *w.get(i)?);
                    let between = aside(&m.from, &head.tag, i);
                    let found = [&m.from, &m.to, &between]
                        .into_iter()
                        .find(|p| which.is_some() && Which::of(p) == which);
                    if let Some(at) = found {
                        now[n][i] = at.clone();
                    }
                }
            }
        }
        let (mut renamed, mut waiting) = (Vec::new(), Vec::new());
        for step in blocks
            .iter()
            .flatten()
            .filter(|s| !matches!(s, Step::Aside(_)))
        {
            let n = unit_of(step);
            // From where it was to where it is, and from there to where it should be. All of one is nothing of the other, but for one that
            // was in the middle of it.
            let (mut there, mut rest) = (units[n].clone(), units[n].clone());
            for ((there, rest), now) in there.files.iter_mut().zip(&mut rest.files).zip(&now[n]) {
                there.to = now.clone();
                rest.from = now.clone();
            }
            there.files.retain(|m| m.from != m.to);
            rest.files.retain(|m| m.from != m.to);
            if !there.files.is_empty() && !rest.files.is_empty() {
                there.counts = 0;
                // While one of them still has the old name, nobody else can have it.
                let old = |m: &Move| units[n].files.iter().any(|f| f.from == m.from);
                if !rest.files.iter().any(old) {
                    rest.leaves += " in between";
                }
            }
            renamed.extend(Some(there).filter(|u| !u.files.is_empty()));
            waiting.extend(Some(rest).filter(|u| !u.files.is_empty()));
        }
        if head.back {
            // Those that wait still have the names that the renaming gave them.
            let turned = |units: Vec<Unit>| units.iter().map(Unit::back).collect();
            (renamed, waiting) = (turned(waiting), turned(renamed));
        }
        Ok(Some(Left {
            path: path.to_path_buf(),
            file,
            renamed,
            waiting,
            made: head.made,
        }))
    }

    /// The newest one that somebody has to choose about, and whether there are older ones, which may be about the same files. Those that came to
    /// nothing or to their end go without a question, with the folders that were made for nothing.
    pub fn to_ask_about(folder: &Path) -> (Option<Left>, bool) {
        let mut left = Left::find(folder).into_iter();
        while let Some(one) = left.next() {
            if one.is_half_done() {
                return (Some(one), left.next().is_some());
            }
            remove_empty(&one.made);
            one.end();
        }
        (None, false)
    }

    /// Some are done and some aren't. Otherwise nobody has to choose anything.
    fn is_half_done(&self) -> bool {
        !self.renamed.is_empty() && !self.waiting.is_empty()
    }

    /// Somebody has chosen what to do about it.
    pub fn end(self) {
        drop(self.file);
        let _ = std::fs::remove_file(self.path);
    }
}

/// What a disk may take for one and the same name.
fn id(path: &Path) -> String {
    composed(&path.to_string_lossy()).to_lowercase()
}

/// How many of these renames are done, by which names there are. `noted`: how many were written down, and the truth is close to that unless the
/// power has gone. `true`: the names allow no other answer. They do when a circle is complete, as everybody has somebody's name then.
fn how_far(units: &[Unit], all: &[(usize, usize, Move)], noted: usize) -> (usize, bool) {
    // For every name, how many should have it, and whether it's there.
    let mut names: HashMap<String, (i32, bool)> = HashMap::new();
    let mut add = |path: &Path, holds: i32| {
        let name = names.entry(id(path)).or_default();
        name.0 += holds;
        name.1 = name.1 || std::fs::symlink_metadata(path).is_ok();
    };
    for m in units.iter().flat_map(|u| &u.files) {
        add(&m.from, 1);
    }
    for (_, _, m) in all {
        add(&m.from, 0);
        add(&m.to, 0);
    }
    let is_wrong = |name: &(i32, bool)| (name.0 > 0) != name.1;
    let mut wrong = names.values().filter(|n| is_wrong(n)).count();
    let (mut best, mut reached, mut others) = (wrong, 0, 0);
    for (n, (_, _, m)) in all.iter().enumerate() {
        for (path, holds) in [(&m.from, -1), (&m.to, 1)] {
            if let Some(name) = names.get_mut(&id(path)) {
                wrong -= usize::from(is_wrong(name));
                name.0 += holds;
                wrong += usize::from(is_wrong(name));
            }
        }
        let n = n + 1;
        if wrong == best {
            others += 1;
        }
        if wrong < best {
            (best, others) = (wrong, 0);
            reached = n;
        } else if wrong == best && n.abs_diff(noted) < reached.abs_diff(noted) {
            reached = n;
        }
    }
    (reached, best == 0 && others == 0)
}

/// What's in some folders, written as it is there.
#[derive(Default)]
struct Listed(HashMap<PathBuf, HashSet<String>>);

impl Listed {
    fn has(&mut self, path: &Path) -> bool {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let text = |name: &std::ffi::OsStr| composed(&name.to_string_lossy());
        let read = |folder: &PathBuf| {
            let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
            entries.map(|e| text(&e.file_name())).collect()
        };
        let names = self.0.entry(folder.to_path_buf()).or_insert_with_key(read);
        names.contains(&text(name))
    }
}
