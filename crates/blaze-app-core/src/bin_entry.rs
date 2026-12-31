//! One entry of the Windows Recycle Bin, deleted for good only if it's the very one Blaze put there (task #412).
//!
//! The shell names the entry it made (`PostDeleteItem`): `<volume>\$Recycle.Bin\<SID>\$Rxxxxxx.ext`, with what Explorer
//! shows about it in `$Ixxxxxx.ext` beside it. Going to the bin is a rename on the same volume, so the `$R` file keeps
//! the file's own number. That number, and the volume's, are noted at once ([`note`]), with the `$I` file's number and
//! bytes, and for a folder everything in it.
//!
//! Before anything is deleted, each of them is opened, and its numbers are read through the handle that will delete
//! it: nothing can be put in its place between the look and the delete. A name, a size or a date is never taken for
//! the file. A link is opened as the link, never followed. A folder is checked whole first, and only when all of it is
//! as it was does the deleting begin, innermost first. A folder that has gained something since can't be deleted, as
//! it isn't empty: then it stops there and says so.
//!
//! Only NTFS and ReFS give a file a number that's its own for good; other drives aren't offered.

use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileDispositionInfo, FileDispositionInfoEx, FileIdInfo, GetFileInformationByHandleEx,
    GetVolumeInformationByHandleW, SetFileInformationByHandle, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const DELETE: u32 = 0x0001_0000;
const FILE_READ_DATA: u32 = 0x0001;
const FILE_READ_ATTRIBUTES: u32 = 0x0080;
const SYNCHRONIZE: u32 = 0x0010_0000;

/// A file's own number and its volume's: the same for as long as the file is there, whatever it's called.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    pub volume: u64,
    pub file: [u8; 16],
}

/// Something inside a folder in the bin, by its path below the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inside {
    pub below: PathBuf,
    pub identity: Identity,
    pub folder: bool,
    /// For a file, its size and when it was last written, as for the entry itself: an edit in place keeps the number
    /// (Flint, on 6cfc8fb4).
    pub written: Option<(u64, i64)>,
}

/// The `$I` file beside the entry: its number and what it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub path: PathBuf,
    pub identity: Identity,
    pub bytes: Vec<u8>,
}

/// An entry as it was when it went to the bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub identity: Identity,
    /// The volume's short number and the file's 64-bit one, as `GetFileInformationByHandle` says them: what
    /// [`FileStamp`](crate::file_stamp::FileStamp) compares. Read through the same handle as `identity`.
    pub short: (u64, u64),
    /// For a file, its size and when it was last written: an edit in the bin makes it another. Not its change time, which the
    /// indexer or a virus scanner can move by itself (Rowan, on the Mac's real Trash). Somebody who put it back and deleted it
    /// again is told by the `$I`, which every delete makes anew, under another random name. (A restore leaves the old one there, Blaze's and Explorer's
    /// alike: Armin, 2026-12-31.)
    pub written: Option<(u64, i64)>,
    pub folder: bool,
    /// For a folder, everything in it, at any depth.
    pub contents: Vec<Inside>,
    pub info: Option<Info>,
}

/// Why an entry wasn't deleted, or not all of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It isn't in the bin any more: put back, emptied, or deleted by somebody.
    Gone,
    /// What's there now isn't what Blaze put there, or something in the folder changed. Nothing was deleted.
    Changed,
    /// The drive gives files no lasting number (FAT, exFAT, a share).
    NotThisDrive,
    /// Deleting began and stopped part of the way: something was added meanwhile, or the system refused.
    Partly(String),
    /// The system refused before anything was deleted.
    Failed(String),
    /// Somebody stopped it before anything was deleted.
    Stopped,
    /// Found before anything was deleted: it, or something in it, is held open by another program, or may not be deleted.
    Locked,
}

/// A read-only file opens for deleting, and then can't be deleted: found before anything goes (Flint, on 6cfc8fb4).
fn read_only(file: &File) -> bool {
    file.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().readonly())
}

/// Another program holds it, or nobody may delete it.
fn locked(e: &std::io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    matches!(
        e.raw_os_error(),
        Some(ACCESS_DENIED | SHARING_VIOLATION | LOCK_VIOLATION)
    )
}

/// The `$I` file that goes with a `$R` entry.
pub fn info_path(entry: &Path) -> Option<PathBuf> {
    let name = entry.file_name()?.to_str()?;
    // The tests' own bin keeps its `$I` files in a folder beside it, so that its list holds only what was thrown away.
    #[cfg(test)]
    if entry.parent()?.ends_with(".test-trash") {
        return Some(
            entry
                .parent()?
                .with_file_name(".test-trash-info")
                .join(name),
        );
    }
    let rest = name.strip_prefix("$R")?;
    Some(entry.with_file_name(format!("$I{rest}")))
}

fn open(path: &Path, access: u32, share: u32) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .access_mode(access | SYNCHRONIZE)
        .share_mode(share)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

/// Opened only to be looked at: others may go on using it.
fn open_to_look(path: &Path) -> std::io::Result<File> {
    open(
        path,
        FILE_READ_ATTRIBUTES,
        (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
    )
}

/// Opened to be deleted: nobody else may write to it, rename it or delete it while it's held.
fn open_to_delete(path: &Path, read: bool) -> std::io::Result<File> {
    let access = DELETE | FILE_READ_ATTRIBUTES | if read { FILE_READ_DATA } else { 0 };
    open(path, access, FILE_SHARE_READ.0)
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

/// The numbers of the open file.
fn identity(file: &File) -> std::io::Result<Identity> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: a handle of ours, and a struct of the size given.
    unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(std::io::Error::other)?;
    Ok(Identity {
        volume: info.VolumeSerialNumber,
        file: info.FileId.Identifier,
    })
}

/// The open file's size and when it was last written; `None` for a folder, which its manifest speaks for.
fn written(file: &File) -> std::io::Result<Option<(u64, i64)>> {
    if is_folder(file)? {
        return Ok(None);
    }
    use windows::Win32::Storage::FileSystem::{FileBasicInfo, FILE_BASIC_INFO};
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: a handle of ours, and a struct of the size given.
    unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileBasicInfo,
            (&mut info as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .map_err(std::io::Error::other)?;
    Ok(Some((file.metadata()?.len(), info.LastWriteTime)))
}

/// Whether the open file is the one noted: its numbers, and for a file, not written to since.
fn is_it(file: &File, entry: &Entry) -> bool {
    identity(file).ok() == Some(entry.identity) && written(file).ok() == Some(entry.written)
}

/// The volume's short number and the file's 64-bit one.
fn short(file: &File) -> std::io::Result<(u64, u64)> {
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a handle of ours, and the struct Windows expects.
    unsafe { GetFileInformationByHandle(handle(file), &mut about) }
        .map_err(std::io::Error::other)?;
    Ok((
        u64::from(about.dwVolumeSerialNumber),
        u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow),
    ))
}

/// Whether the open file is on a drive whose files keep their numbers: NTFS or ReFS.
fn lasting_numbers(file: &File) -> bool {
    let mut name = [0u16; 32];
    // SAFETY: a handle of ours, and a buffer for the file system's name.
    let read = unsafe {
        GetVolumeInformationByHandleW(handle(file), None, None, None, None, Some(&mut name))
    };
    let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..n]);
    read.is_ok() && (name.eq_ignore_ascii_case("NTFS") || name.eq_ignore_ascii_case("ReFS"))
}

/// Delete the open file or empty folder through its handle: it goes at once (POSIX), or where the drive can't do
/// that, when the handle is closed. Either way it's this file, whatever has been done to its name.
fn delete_by_handle(file: &File) -> std::io::Result<()> {
    let now = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
        ),
    };
    // SAFETY: a handle of ours with DELETE access, and a struct of the size given.
    let at_once = unsafe {
        SetFileInformationByHandle(
            handle(file),
            FileDispositionInfoEx,
            (&now as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if at_once.is_ok() {
        return Ok(());
    }
    let on_close = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: as above.
    unsafe {
        SetFileInformationByHandle(
            handle(file),
            FileDispositionInfo,
            (&on_close as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(std::io::Error::other)
}

fn is_folder(file: &File) -> std::io::Result<bool> {
    let about = file.metadata()?;
    // A link to a folder is a link: never gone into.
    Ok(about.is_dir() && !about.file_type().is_symlink() && !is_reparse(&about))
}

fn is_reparse(about: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    about.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Everything in a folder at any depth, innermost last, without following links. `None` when stopped.
fn walk(folder: &Path, stop: &AtomicBool) -> std::io::Result<Option<Vec<Inside>>> {
    let mut found = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(below) = todo.pop() {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        for item in std::fs::read_dir(folder.join(&below))? {
            let item = item?;
            let below = below.join(item.file_name());
            let file = open_to_look(&folder.join(&below))?;
            let inside = Inside {
                identity: identity(&file)?,
                folder: is_folder(&file)?,
                written: written(&file)?,
                below,
            };
            if inside.folder {
                todo.push(inside.below.clone());
            }
            found.push(inside);
        }
    }
    found.sort_by(|a, b| a.below.cmp(&b.below));
    Ok(Some(found))
}

/// What's in the folder now, compared with what was noted.
/// The folder's contents as noted, and besides them only what Explorer or Finder leave in a folder somebody has looked into
/// (plain files called `desktop.ini`, `Thumbs.db` or `.DS_Store`): those go with it, and are returned.
fn as_it_was(entry: &Entry, stop: &AtomicBool) -> Result<Vec<Inside>, Refused> {
    let now = match walk(&entry.path, stop) {
        Ok(Some(now)) => now,
        Ok(None) => return Err(Refused::Stopped),
        Err(_) => return Err(Refused::Changed),
    };
    let noted = |i: &Inside| entry.contents.iter().any(|c| c.below == i.below);
    let (left, now): (Vec<Inside>, Vec<Inside>) = now
        .into_iter()
        .partition(|i| !noted(i) && left_by_a_browser(i));
    match now == entry.contents {
        true => Ok(left),
        false => Err(Refused::Changed),
    }
}

/// What Explorer or Finder leave in a folder that somebody has looked into.
fn left_by_a_browser(inside: &Inside) -> bool {
    const LEFT: [&str; 3] = ["desktop.ini", "Thumbs.db", ".DS_Store"];
    let name = inside
        .below
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    !inside.folder && LEFT.iter().any(|l| l.eq_ignore_ascii_case(name))
}

/// Whether the `$I` file is the one noted, with the same bytes. Every delete makes a new one.
fn info_is_it(file: &mut File, info: &Info) -> bool {
    let mut bytes = Vec::new();
    identity(file).ok() == Some(info.identity)
        && file.read_to_end(&mut bytes).is_ok()
        && bytes == info.bytes
}

/// Note the entry the shell just made in the bin, without what's in it ([`note_contents`]). `Err(NotThisDrive)` on a
/// drive without lasting numbers.
pub fn note(entry: &Path) -> Result<Entry, Refused> {
    let failed = |e: std::io::Error| Refused::Failed(e.to_string());
    let file = open_to_look(entry).map_err(failed)?;
    if !lasting_numbers(&file) {
        return Err(Refused::NotThisDrive);
    }
    let folder = is_folder(&file).map_err(failed)?;
    let info = match info_path(entry) {
        Some(path) => {
            let mut file = open(
                &path,
                FILE_READ_ATTRIBUTES | FILE_READ_DATA,
                (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
            )
            .map_err(failed)?;
            let identity = identity(&file).map_err(failed)?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(failed)?;
            Some(Info {
                path,
                identity,
                bytes,
            })
        }
        None => None,
    };
    Ok(Entry {
        path: entry.to_path_buf(),
        identity: identity(&file).map_err(failed)?,
        short: short(&file).map_err(failed)?,
        written: written(&file).map_err(failed)?,
        contents: Vec::new(),
        folder,
        info,
    })
}

/// For a folder, everything in it.
pub fn note_contents(entry: &mut Entry, stop: &AtomicBool) -> Result<(), Refused> {
    if entry.folder {
        entry.contents = walk(&entry.path, stop)
            .map_err(|e| Refused::Failed(e.to_string()))?
            .ok_or(Refused::Stopped)?;
    }
    Ok(())
}

/// Whether the entry is still in the bin as it was, for the question before it's deleted. Looks only.
pub fn still_there(entry: &Entry, stop: &AtomicBool) -> Result<(), Refused> {
    let file = match open_to_look(&entry.path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Refused::Gone),
        Err(e) => return Err(Refused::Failed(e.to_string())),
    };
    if !is_it(&file, entry) {
        return Err(Refused::Changed);
    }
    if let Some(info) = &entry.info {
        let read = FILE_READ_ATTRIBUTES | FILE_READ_DATA;
        let mut file = match open(
            &info.path,
            read,
            (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
        ) {
            Ok(file) => file,
            // Without its `$I` the entry has been put back, or the bin emptied.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Refused::Gone),
            Err(e) => return Err(Refused::Failed(e.to_string())),
        };
        if !info_is_it(&mut file, info) {
            return Err(Refused::Changed);
        }
    }
    match entry.folder {
        true => as_it_was(entry, stop).map(drop),
        false => Ok(()),
    }
}

/// Delete the entry for good, if it's the very one that was noted; then its `$I`. All of it is checked first, through
/// the handles that delete it.
pub fn delete(entry: &Entry, stop: &AtomicBool) -> Result<(), Refused> {
    let top = match open_to_delete(&entry.path, false) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Refused::Gone),
        Err(e) if locked(&e) => return Err(Refused::Locked),
        Err(e) => return Err(Refused::Failed(e.to_string())),
    };
    if !is_it(&top, entry) || is_folder(&top).ok() != Some(entry.folder) {
        return Err(Refused::Changed);
    }
    if read_only(&top) {
        return Err(Refused::Locked);
    }
    // What's in a folder, each held and checked before anything goes.
    let mut held = Vec::with_capacity(entry.contents.len());
    if entry.folder {
        let left = as_it_was(entry, stop)?;
        for inside in entry.contents.iter().chain(&left) {
            let file =
                open_to_delete(&entry.path.join(&inside.below), false).map_err(
                    |e| match locked(&e) {
                        true => Refused::Locked,
                        false => Refused::Changed,
                    },
                )?;
            if identity(&file).ok() != Some(inside.identity)
                || is_folder(&file).ok() != Some(inside.folder)
                || written(&file).ok() != Some(inside.written)
            {
                return Err(Refused::Changed);
            }
            if read_only(&file) {
                return Err(Refused::Locked);
            }
            held.push((inside.clone(), file));
        }
    }
    if stop.load(Ordering::Relaxed) {
        return Err(Refused::Stopped);
    }
    let info = match &entry.info {
        Some(info) => {
            let mut file = match open_to_delete(&info.path, true) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Refused::Gone),
                Err(e) if locked(&e) => return Err(Refused::Locked),
                Err(_) => return Err(Refused::Changed),
            };
            if !info_is_it(&mut file, info) {
                return Err(Refused::Changed);
            }
            Some(file)
        }
        None => None,
    };
    // All of it is as it was. Innermost first, so that each folder is empty when its turn comes.
    held.sort_by_key(|(inside, _)| std::cmp::Reverse(inside.below.components().count()));
    for (inside, file) in held {
        delete_by_handle(&file)
            .map_err(|e| Refused::Partly(format!("{}: {e}", inside.below.display())))?;
        drop(file);
    }
    let deleted = delete_by_handle(&top);
    drop(top);
    if let Err(e) = deleted {
        return Err(match entry.folder {
            true => Refused::Partly(e.to_string()),
            false => Refused::Failed(e.to_string()),
        });
    }
    // The entry has gone. If its `$I` stays, Explorer shows nothing it can put back: the entry counts as deleted.
    if let Some(file) = info {
        let _ = delete_by_handle(&file);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pretend bin in a folder of its own: a `$R` entry and its `$I`, as the shell would leave them.
    fn binned(bin: &Path, name: &str, folder: bool) -> PathBuf {
        let entry = bin.join(format!("$R{name}"));
        match folder {
            true => {
                std::fs::create_dir_all(entry.join("inner")).unwrap();
                std::fs::write(entry.join("a.jpg"), b"a").unwrap();
                std::fs::write(entry.join("inner").join("b.jpg"), b"b").unwrap();
            }
            false => std::fs::write(&entry, b"photo").unwrap(),
        }
        std::fs::write(info_path(&entry).unwrap(), b"\x02\0\0\0\0\0\0\0original").unwrap();
        entry
    }

    static GO: AtomicBool = AtomicBool::new(false);

    fn noted(entry: &Path) -> Entry {
        let mut noted = note(entry).unwrap();
        note_contents(&mut noted, &GO).unwrap();
        noted
    }

    fn bin() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn flint3_bin_changed_child_keeps_entire_folder() {
        let d = bin();
        let p = binned(d.path(), "C09001", true);
        let n = noted(&p);
        let a = p.join("inner/b.jpg");
        std::fs::write(&a, b"new work inside the same file").unwrap();
        let before = still_there(&n, &GO);
        let result = delete(&n, &GO);
        assert!(
            before.is_err() && result.is_err() && a.exists() && p.join("a.jpg").exists(),
            "changed child: precheck={before:?}, delete={result:?}, exists={}",
            a.exists()
        );
    }

    #[test]
    fn flint3_bin_read_only_child_keeps_entire_folder() {
        let d = bin();
        let p = binned(d.path(), "C09002", true);
        let a = p.join("a.jpg");
        let old = std::fs::metadata(&a).unwrap().permissions();
        let mut ro = old.clone();
        ro.set_readonly(true);
        std::fs::set_permissions(&a, ro).unwrap();
        let n = noted(&p);
        let result = delete(&n, &GO);
        if a.exists() {
            std::fs::set_permissions(&a, old).unwrap();
        }
        assert!(
            p.join("inner/b.jpg").exists() && a.exists(),
            "read-only sibling failed after a child was deleted: {result:?}, a={}, b={}",
            a.exists(),
            p.join("inner/b.jpg").exists()
        );
    }

    #[test]
    fn the_entry_and_its_info_go() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        assert_eq!(still_there(&noted, &GO), Ok(()));
        assert_eq!(delete(&noted, &GO), Ok(()));
        assert!(!entry.exists());
        assert!(!info_path(&entry).unwrap().exists());
    }

    #[test]
    fn another_file_of_the_same_name_size_and_date_stays() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        let when = std::fs::metadata(&entry).unwrap().modified().unwrap();
        std::fs::remove_file(&entry).unwrap();
        std::fs::write(&entry, b"photo").unwrap();
        File::options()
            .write(true)
            .open(&entry)
            .unwrap()
            .set_modified(when)
            .unwrap();
        assert_eq!(still_there(&noted, &GO), Err(Refused::Changed));
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert_eq!(std::fs::read(&entry).unwrap(), b"photo");
        assert!(info_path(&entry).unwrap().exists(), "nothing was deleted");
    }

    #[test]
    fn an_entry_that_was_put_back_is_gone_and_its_file_stays() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        let home = bin.path().join("photo.jpg");
        std::fs::rename(&entry, &home).unwrap();
        assert_eq!(still_there(&noted, &GO), Err(Refused::Gone));
        assert_eq!(delete(&noted, &GO), Err(Refused::Gone));
        // Deleted again, it's another entry: the same file under another name, which this record never deletes.
        let again = bin.path().join("$RXYZ789.jpg");
        std::fs::rename(&home, &again).unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Gone));
        assert!(again.exists());
    }

    #[test]
    fn a_folder_that_gained_a_file_is_left_whole() {
        let bin = bin();
        let entry = binned(bin.path(), "F00001", true);
        let noted = noted(&entry);
        assert_eq!(noted.contents.len(), 3);
        std::fs::write(entry.join("inner").join("new.jpg"), b"n").unwrap();
        assert_eq!(still_there(&noted, &GO), Err(Refused::Changed));
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.join("a.jpg").exists() && entry.join("inner").join("b.jpg").exists());
    }

    #[test]
    fn a_folder_with_a_file_swapped_is_left_whole() {
        let bin = bin();
        let entry = binned(bin.path(), "F00002", true);
        let noted = noted(&entry);
        std::fs::remove_file(entry.join("a.jpg")).unwrap();
        std::fs::write(entry.join("a.jpg"), b"a").unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.join("inner").join("b.jpg").exists());
    }

    /// What Explorer leaves in a folder somebody looked into goes with it; a folder of that name doesn't count as that.
    #[test]
    fn what_explorer_leaves_goes_with_the_folder() {
        let bin = bin();
        let entry = binned(bin.path(), "F00005", true);
        let mine = noted(&entry);
        std::fs::write(
            entry.join("inner").join("desktop.ini"),
            b"[.ShellClassInfo]",
        )
        .unwrap();
        assert_eq!(still_there(&mine, &GO), Ok(()));
        assert_eq!(delete(&mine, &GO), Ok(()));
        assert!(!entry.exists());
        let other = binned(bin.path(), "F00006", true);
        let theirs = noted(&other);
        std::fs::create_dir(other.join("Thumbs.db")).unwrap();
        assert_eq!(delete(&theirs, &GO), Err(Refused::Changed));
        assert!(other.join("a.jpg").exists());
    }

    /// A file inside, edited in place: the same number, and still another file now (Flint, on 6cfc8fb4).
    #[test]
    fn a_folder_with_a_file_edited_in_place_is_left_whole() {
        let bin = bin();
        let entry = binned(bin.path(), "F00008", true);
        let noted = noted(&entry);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(entry.join("inner").join("b.jpg"), b"B").unwrap();
        assert_eq!(still_there(&noted, &GO), Err(Refused::Changed));
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.join("a.jpg").exists() && entry.join("inner").join("b.jpg").exists());
    }

    #[test]
    fn a_folder_as_it_was_goes_whole() {
        let bin = bin();
        let entry = binned(bin.path(), "F00003", true);
        let noted = noted(&entry);
        assert_eq!(delete(&noted, &GO), Ok(()));
        assert!(!entry.exists());
        assert!(!info_path(&entry).unwrap().exists());
    }

    #[test]
    fn another_name_of_the_same_file_stays() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let elsewhere = bin.path().join("elsewhere.jpg");
        std::fs::hard_link(&entry, &elsewhere).unwrap();
        let noted = noted(&entry);
        assert_eq!(delete(&noted, &GO), Ok(()));
        assert!(!entry.exists());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"photo");
    }

    #[test]
    fn a_link_put_in_its_place_is_not_followed() {
        let bin = bin();
        let entry = binned(bin.path(), "F00004", true);
        let noted = noted(&entry);
        // A junction where the folder was, to a folder of the same contents: needs no rights to make.
        let target = bin.path().join("target");
        std::fs::rename(&entry, &target).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&entry)
            .arg(&target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(target.join("a.jpg").exists() && target.join("inner").join("b.jpg").exists());
    }

    /// Put back and deleted again, to the very same place, once somebody has cleaned up the old `$I`: the new one is another file.
    #[test]
    fn an_entry_put_back_and_binned_again_in_its_place_is_another() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        let info = info_path(&entry).unwrap();
        let (home, bytes) = (bin.path().join("photo.jpg"), std::fs::read(&info).unwrap());
        std::fs::rename(&entry, &home).unwrap();
        std::fs::remove_file(&info).unwrap();
        std::fs::rename(&home, &entry).unwrap();
        std::fs::write(&info, bytes).unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.exists());
    }

    #[test]
    fn a_file_written_to_in_the_bin_is_another() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&entry, b"PHOTO").unwrap();
        assert_eq!(still_there(&noted, &GO), Err(Refused::Changed));
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.exists());
    }

    /// The file system's change time moves by itself (an indexer, a virus scanner, an attribute): that's no other file.
    #[test]
    fn a_moved_change_time_alone_is_the_same_file() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        for readonly in [true, false] {
            let mut rights = std::fs::metadata(&entry).unwrap().permissions();
            rights.set_readonly(readonly);
            std::fs::set_permissions(&entry, rights).unwrap();
        }
        assert_eq!(delete(&noted, &GO), Ok(()));
        assert!(!entry.exists());
    }

    #[test]
    fn a_changed_info_leaves_the_entry() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        std::fs::write(info_path(&entry).unwrap(), b"\x02\0\0\0\0\0\0\0elsewhere").unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Changed));
        assert!(entry.exists());
    }

    /// One file in the folder that another program holds open: found before anything goes, and all of it stays.
    #[test]
    fn a_folder_with_a_file_held_open_is_left_whole() {
        let bin = bin();
        let entry = binned(bin.path(), "F00007", true);
        let noted = noted(&entry);
        let _held = File::options()
            .write(true)
            .open(entry.join("inner").join("b.jpg"))
            .unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Locked));
        assert!(entry.join("a.jpg").exists() && info_path(&entry).unwrap().exists());
    }

    #[test]
    fn a_file_held_open_for_writing_is_left() {
        let bin = bin();
        let entry = binned(bin.path(), "ABC123.jpg", false);
        let noted = noted(&entry);
        let _writer = File::options().write(true).open(&entry).unwrap();
        assert_eq!(delete(&noted, &GO), Err(Refused::Locked));
        assert!(entry.exists());
    }
}
