//! What a renaming leaves on the disk while it's at work (task #369), and never afterwards: the old and new names, in case that Blaze or the computer
//! stops in the middle. The owner, 2026-12-29: "we might have to also keep some kind of data in place so that if a batch name fails, we can easily
//! revert. But at the same time, we don't want to keep track of a bunch of metadata that could be privacy compromising." So it has names and nothing
//! else, it's deleted as soon as the last file is done, and nobody else can read it.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use blaze_pattern::Step;

use crate::rename_batch::{blocks, moves, new_tag, unit_of, Move, Unit};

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
}

/// What a file keeps when it gets another name. Two that have changed places can only be told apart by this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Which {
    /// The disk's own number for it.
    number: u64,
    len: u64,
    nanos: u64,
}

impl Which {
    fn of(path: &Path) -> Option<Which> {
        let about = std::fs::symlink_metadata(path).ok()?;
        let since = about.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
        Some(Which {
            number: number(path, &about)?,
            len: if about.is_dir() { 0 } else { about.len() },
            nanos: since.ok()?.as_nanos() as u64,
        })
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
    pub fn begin(folder: &Path, units: &[Unit]) -> io::Result<List> {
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
            made: new_folders(units),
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
                let _ = file.try_lock(); // some network folders have no locks
                file.write_all(&text)?;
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
        self.note('+', block);
    }

    pub(crate) fn skipped(&mut self, block: usize) {
        self.note('-', block);
    }

    fn note(&mut self, sign: char, block: usize) {
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{sign}{block}");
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
    let mut known = std::collections::HashSet::new();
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
    /// The ones in this folder whose Blaze isn't there any more. On a worker: it asks the disks that the files are on.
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
        paths
            .iter()
            .filter_map(|p| Left::read(p).ok().flatten())
            .collect()
    }

    /// `None`: somebody is still at work on it, or it never began. The latter is deleted.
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
            if !text.contains('\n') {
                drop(file);
                std::fs::remove_file(path)?;
            }
            return Ok(None);
        };
        let units = head.units;
        let blocks = blocks(&units);
        // What happened to each block, as far as it was written down.
        let mut known: Vec<Option<bool>> = vec![None; blocks.len()];
        for line in lines.filter(|l| l.ends_with('\n')) {
            let (sign, n) = line.trim_end().split_at_checked(1).unwrap_or_default();
            if let Some(block) = n.parse().ok().and_then(|n: usize| known.get_mut(n)) {
                *block = Some(sign == "+");
            }
        }
        // Where every file is now, by what was written down.
        let mut now: Vec<Vec<PathBuf>> = units
            .iter()
            .map(|u| u.files.iter().map(|m| m.from.clone()).collect())
            .collect();
        let is_there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        let mut goes_on = true;
        for (block, known) in blocks.iter().zip(known) {
            for step in block {
                let (Step::Rename(n) | Step::Aside(n) | Step::Back(n)) = *step;
                for (now, one) in now[n].iter_mut().zip(moves(&units, step, &head.tag)) {
                    // The one it was at, or the last lines are lost. A new name was free until its turn came.
                    goes_on = goes_on
                        && (known.is_some()
                            || is_there(&one.to) && !is_there_as(&one.from, &one.to));
                    if known.unwrap_or(goes_on) {
                        *now = one.to;
                    }
                }
            }
        }
        // And by looking which file it is, which is certain. Not on every disk, though: some give a file another number with its new name.
        for (n, block) in blocks.iter().flatten().map(|step| (unit_of(step), step)) {
            for (i, one) in moves(&units, block, &head.tag).into_iter().enumerate() {
                let which = head.which.get(n).and_then(|w| *w.get(i)?);
                let places = [
                    &units[n].files[i].from,
                    &units[n].files[i].to,
                    &one.from,
                    &one.to,
                ];
                let found = places
                    .into_iter()
                    .find(|p| which.is_some() && Which::of(p) == which);
                if let Some(at) = found {
                    now[n][i] = at.clone();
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
        Ok(Some(Left {
            path: path.to_path_buf(),
            file,
            renamed,
            waiting,
            made: head.made,
        }))
    }

    /// Somebody has chosen what to do about it.
    pub fn end(self) {
        drop(self.file);
        let _ = std::fs::remove_file(self.path);
    }
}

/// Both are there. For a name that only changed its letters' case that's always so, and then they're one file.
fn is_there_as(from: &Path, to: &Path) -> bool {
    std::fs::symlink_metadata(from).is_ok() && !crate::rename::respelled(from, to)
}
