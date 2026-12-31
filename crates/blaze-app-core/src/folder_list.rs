//! What's in a folder, with sizes and dates wherever they come along for nothing.
//!
//! macOS and Windows can say names, sizes and dates in one go. Asked one after another, a share takes a trip for every
//! file: 1,500 files on one over the local network took 15.7 s that way and 2.0 s in one go, which is what the names alone
//! take (2026-12-28). So nobody asks for sizes and dates afterwards here, and Browse can sort by them at once.
//!
//! Linux has nothing like it. There the facts are left out, and whoever needs them asks.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::browse_tiles::Facts;
use crate::walk::Entry;

/// An entry, and its facts if the system said them.
pub(crate) type Listed = (Entry, Option<Facts>);

/// Everything in `folder`, in no order, or why it can't be read. `off`: nobody wants to know any more.
pub(crate) fn list(folder: &Path, off: &AtomicBool) -> io::Result<Vec<Listed>> {
    #[cfg(target_os = "macos")]
    match bulk::list(folder, off) {
        Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => {}
        done => return done,
    }
    // Windows says each one's number in the same go, so that a command is about the very file somebody saw. A drive that
    // can't be asked that way (some shares) is listed as before, without numbers; any other error is the folder's.
    #[cfg(windows)]
    match numbered::list(folder, off) {
        Err(e) if numbered::not_asked_that_way(&e) => {}
        done => return done,
    }
    one_by_one(folder, off)
}

fn one_by_one(folder: &Path, off: &AtomicBool) -> io::Result<Vec<Listed>> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder)?.flatten() {
        if off.load(Ordering::Relaxed) {
            break;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // On Windows that's what the listing itself has said, and nobody is asked again.
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
            let about = entry.metadata().ok();
            let attributes = about.as_ref().map_or(0, |m| m.file_attributes());
            let hidden = attributes & HIDDEN_OR_SYSTEM != 0;
            // The tag isn't said here: only whether its contents are away.
            let closed = attributes & numbered::AWAY != 0;
            let facts = about.as_ref().map(Facts::from);
            let entry = Entry::new(entry.path(), 1, kind).hide(hidden).close(closed);
            all.push((entry, facts));
        }
        #[cfg(not(windows))]
        all.push((Entry::new(entry.path(), 1, kind), None));
    }
    Ok(all)
}

/// Windows: everything in a folder with one handle, some hundred entries a call (`FileIdBothDirectoryInfo`): names, sizes,
/// dates, attributes and each one's file number, which `read_dir` doesn't say. The number is `None` where the drive has
/// none (0, or -1 on ReFS and FAT).
#[cfg(windows)]
pub(crate) mod numbered {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, GetFileInformationByHandleEx,
        FILE_ID_BOTH_DIR_INFO,
    };

    use super::*;

    /// Bytes for some hundred entries at a time, kept aligned for the entries' 64-bit fields.
    const ROOM: usize = 64 << 10;
    const FILE_LIST_DIRECTORY: u32 = 0x1;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    const NO_MORE_FILES: i32 = 18;
    /// A tag that stands for another place (IsReparseTagNameSurrogate): a link, a junction, a drive mounted in a folder,
    /// WSL's links, and whatever comes. Never followed.
    const NAME_SURROGATE: u32 = 0x2000_0000;
    /// Its contents aren't on this computer (OFFLINE, RECALL_ON_OPEN): a OneDrive folder that's only in the cloud, whose
    /// listing would be fetched if anybody went in.
    pub(super) const AWAY: u32 = 0x1000 | 0x4_0000;

    /// Tags of what's a plain file or folder here, only stored another way: Windows' compression (WOF), deduplication,
    /// an app's alias, OneDrive and its kin (CLOUD, any of its 16 kinds), ProjFS, Azure File Sync, HSM, a socket.
    fn plain(tag: u32) -> bool {
        const CLOUD: u32 = 0x9000_001A;
        matches!(
            tag,
            0x8000_0017
                | 0x8000_0013
                | 0x8000_001B
                | 0x9000_001C
                | 0x8000_001E
                | 0xC000_0004
                | 0x8000_0006
                | 0x8000_0023
        ) || tag & !0xF000 == CLOUD
    }

    /// What the listing says it is, from its attributes and, for a reparse point, its tag (which comes in EaSize):
    /// `(file, folder, closed)`. A link is neither, and a folder is closed when its contents are away or behind a tag
    /// nobody knows (Rowan, task #365).
    pub(super) fn kind_of(attributes: u32, tag: u32) -> (bool, bool, bool) {
        let reparse = attributes & ATTRIBUTE_REPARSE_POINT != 0;
        if reparse && tag & NAME_SURROGATE != 0 {
            return (false, false, false);
        }
        let folder = attributes & ATTRIBUTE_DIRECTORY != 0;
        let closed = folder && (attributes & AWAY != 0 || (reparse && !plain(tag)));
        (!folder, folder, closed)
    }

    /// The drive doesn't list a folder this way: `ERROR_INVALID_FUNCTION`, `ERROR_NOT_SUPPORTED`, `ERROR_INVALID_PARAMETER`.
    pub(super) fn not_asked_that_way(e: &io::Error) -> bool {
        let code = e
            .get_ref()
            .and_then(|e| e.downcast_ref::<windows::core::Error>())
            .map(|e| e.code().0 as u32 & 0xFFFF);
        matches!(
            code.or(e.raw_os_error().map(|c| c as u32)),
            Some(1 | 50 | 87)
        )
    }

    pub(crate) fn list(folder: &Path, off: &AtomicBool) -> io::Result<Vec<Listed>> {
        let dir = std::fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | SYNCHRONIZE)
            .share_mode(0x1 | 0x2 | 0x4)
            .custom_flags(BACKUP_SEMANTICS)
            .open(folder)?;
        let mut room = vec![0u64; ROOM / 8];
        let mut all = Vec::new();
        let mut class = FileIdBothDirectoryRestartInfo;
        while !off.load(Ordering::Relaxed) {
            // SAFETY: an open folder, and a buffer of `ROOM` bytes that the system fills.
            let read = unsafe {
                GetFileInformationByHandleEx(
                    HANDLE(dir.as_raw_handle()),
                    class,
                    room.as_mut_ptr().cast(),
                    ROOM as u32,
                )
            };
            if let Err(e) = read {
                if e.code() == windows::core::HRESULT::from_win32(NO_MORE_FILES as u32) {
                    break;
                }
                return Err(io::Error::other(e));
            }
            class = FileIdBothDirectoryInfo;
            let bytes = room.as_ptr().cast::<u8>();
            let mut at = 0usize;
            loop {
                if at + std::mem::size_of::<FILE_ID_BOTH_DIR_INFO>() > ROOM {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                // SAFETY: inside the buffer, as the bounds above say; read unaligned, as the system packs them.
                let info = unsafe {
                    bytes
                        .add(at)
                        .cast::<FILE_ID_BOTH_DIR_INFO>()
                        .read_unaligned()
                };
                let name_at = at + std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
                let units = info.FileNameLength as usize / 2;
                if name_at + units * 2 > ROOM {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                // SAFETY: the name's units lie inside the buffer, as checked.
                let name: Vec<u16> = (0..units)
                    .map(|i| unsafe { bytes.add(name_at + i * 2).cast::<u16>().read_unaligned() })
                    .collect();
                all.extend(entry(folder, &info, &name));
                match info.NextEntryOffset {
                    0 => break,
                    next => at += next as usize,
                }
            }
        }
        Ok(all)
    }

    fn time(ticks: i64) -> Option<SystemTime> {
        const SINCE_1601: i64 = 116_444_736_000_000_000;
        let since = u64::try_from(ticks - SINCE_1601).ok()?;
        Some(UNIX_EPOCH + Duration::from_nanos(since.checked_mul(100)?))
    }

    fn entry(folder: &Path, info: &FILE_ID_BOTH_DIR_INFO, name: &[u16]) -> Option<Listed> {
        if name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16] {
            return None;
        }
        let path = folder.join(std::ffi::OsString::from_wide(name));
        let attributes = info.FileAttributes;
        let folder_too = attributes & ATTRIBUTE_DIRECTORY != 0;
        let (is_file, is_folder, closed) = kind_of(attributes, info.EaSize);
        let entry = Entry::of(path, 1, is_file, is_folder)
            .hide(attributes & HIDDEN_OR_SYSTEM != 0)
            .close(closed);
        let facts = Facts {
            size: (!folder_too).then_some(info.EndOfFile as u64),
            more: false,
            modified: time(info.LastWriteTime),
            number: Some(info.FileId as u64).filter(|n| *n != 0 && *n != u64::MAX),
        };
        Some((entry, Some(facts)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        static GO: AtomicBool = AtomicBool::new(false);

        /// Links of every kind are neither file nor folder; compressed, deduplicated and OneDrive folders are plain;
        /// one whose contents are away, or behind a tag nobody knows, is a closed folder (task #365).
        #[test]
        fn what_a_reparse_point_is() {
            const DIR: u32 = 0x10;
            const RP: u32 = 0x400;
            const RECALL_ON_OPEN: u32 = 0x4_0000;
            for link in [0xA000_000C, 0xA000_0003, 0xA000_001D, 0xA000_0FFF] {
                assert_eq!(kind_of(DIR | RP, link), (false, false, false), "{link:#x}");
                assert_eq!(kind_of(RP, link), (false, false, false), "{link:#x}");
            }
            for tag in [
                0x8000_0017,
                0x8000_0013,
                0x9000_001A,
                0x9000_301A,
                0x9000_001C,
            ] {
                assert_eq!(kind_of(DIR | RP, tag), (false, true, false), "{tag:#x}");
                assert_eq!(kind_of(RP, tag), (true, false, false), "{tag:#x}");
            }
            assert_eq!(
                kind_of(DIR | RP | RECALL_ON_OPEN, 0x9000_001A),
                (false, true, true),
                "in the cloud"
            );
            assert_eq!(
                kind_of(DIR | RP, 0x8000_0999),
                (false, true, true),
                "a tag nobody knows"
            );
            assert_eq!(
                kind_of(RP, 0x8000_0999),
                (true, false, false),
                "a file is counted as it's listed"
            );
            assert_eq!(
                kind_of(DIR, 0x1234),
                (false, true, false),
                "EaSize is no tag without the attribute"
            );
            assert_eq!(kind_of(0x20, 0), (true, false, false));
        }

        /// The same entries as one by one, with the same facts, and each one's number as the file itself says it.
        #[test]
        fn a_folder_is_listed_as_read_dir_lists_it_with_numbers() {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join("sub")).unwrap();
            std::fs::write(dir.path().join("a.jpg"), b"12345").unwrap();
            std::fs::write(dir.path().join("b c.txt"), b"x").unwrap();
            let mut ours = list(dir.path(), &GO).unwrap();
            let mut theirs = super::super::one_by_one(dir.path(), &GO).unwrap();
            ours.sort_by(|a, b| a.0.path().cmp(b.0.path()));
            theirs.sort_by(|a, b| a.0.path().cmp(b.0.path()));
            assert_eq!(ours.len(), 3);
            for ((entry, facts), (their_entry, their_facts)) in ours.iter().zip(&theirs) {
                assert_eq!(entry, their_entry);
                let (facts, theirs) = (facts.unwrap(), their_facts.unwrap());
                let (when, size) = ((facts.size, facts.modified), (theirs.size, theirs.modified));
                assert_eq!(when, size, "{:?}", entry.path());
                assert_eq!(
                    facts.number,
                    crate::file_stamp::number(entry.path()),
                    "{:?}",
                    entry.path()
                );
            }
        }

        /// Ten thousand files, listed both ways, when somebody asks for it with `BLAZE_LIST_BENCH=<folder>`.
        #[test]
        #[ignore]
        fn listing_with_numbers_costs_no_more() {
            let folder = std::env::var_os("BLAZE_LIST_BENCH").map(std::path::PathBuf::from);
            let made = tempfile::tempdir().unwrap();
            let folder = folder.unwrap_or_else(|| {
                for n in 0..10_000 {
                    std::fs::write(made.path().join(format!("{n:05}.jpg")), b"x").unwrap();
                }
                made.path().to_path_buf()
            });
            let time = |f: &dyn Fn() -> usize| {
                let mut best = Duration::MAX;
                let mut count = 0;
                for _ in 0..5 {
                    let began = std::time::Instant::now();
                    count = f();
                    best = best.min(began.elapsed());
                }
                (best, count)
            };
            let (read_dir, n) = time(&|| super::super::one_by_one(&folder, &GO).unwrap().len());
            let (numbered, m) = time(&|| list(&folder, &GO).unwrap().len());
            eprintln!(
                "LIST {n} entries: read_dir {read_dir:?}, with numbers {numbered:?} ({m} entries)"
            );
            assert_eq!(n, m);
        }
    }
}

#[cfg(target_os = "macos")]
mod bulk {
    use std::ffi::OsStr;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    /// This one entry can't be told about. The `libc` crate doesn't have it.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    /// From `sys/vnode.h`.
    const FILE: u32 = 1;
    const FOLDER: u32 = 2;

    /// Bytes for some hundred entries at a time.
    const ROOM: usize = 128 << 10;

    pub(super) fn list(folder: &Path, off: &AtomicBool) -> io::Result<Vec<Listed>> {
        let dir = std::fs::File::open(folder)?;
        if !dir.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let mut wanted = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: libc::ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_ERROR
                | libc::ATTR_CMN_NAME
                | libc::ATTR_CMN_OBJTYPE
                | libc::ATTR_CMN_MODTIME
                | libc::ATTR_CMN_FILEID,
            volattr: 0,
            dirattr: 0,
            fileattr: libc::ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        let mut all = Vec::new();
        let mut room = vec![0u8; ROOM];
        while !off.load(Ordering::Relaxed) {
            // SAFETY: the descriptor is open, `wanted` is a whole `attrlist`, and the system writes at most `ROOM` bytes
            // into a buffer that has as many.
            let count = unsafe {
                libc::getattrlistbulk(
                    dir.as_raw_fd(),
                    std::ptr::from_mut(&mut wanted).cast(),
                    room.as_mut_ptr().cast(),
                    ROOM,
                    0,
                )
            };
            match count {
                0 => break,
                1.. => {}
                _ => return Err(io::Error::last_os_error()),
            }
            let mut left = &room[..];
            for _ in 0..count {
                let Some((entry, rest)) = first(left) else {
                    return Err(io::ErrorKind::InvalidData.into());
                };
                all.extend(read(entry, folder));
                left = rest;
            }
        }
        Ok(all)
    }

    /// The first entry's bytes, and what comes after them. Each begins with its length.
    fn first(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
        let length = Reader(bytes).u32()? as usize;
        (length >= 4).then_some(())?;
        bytes.split_at_checked(length)
    }

    /// Takes one thing after another, and never reads past the end.
    struct Reader<'a>(&'a [u8]);

    impl<'a> Reader<'a> {
        fn take(&mut self, count: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(count)?;
            self.0 = rest;
            Some(head)
        }

        fn u32(&mut self) -> Option<u32> {
            Some(u32::from_ne_bytes(self.take(4)?.try_into().ok()?))
        }

        fn i64(&mut self) -> Option<i64> {
            Some(i64::from_ne_bytes(self.take(8)?.try_into().ok()?))
        }
    }

    /// One entry, as `getattrlistbulk(2)` lays it out: its length, which attributes there are, and those in a fixed order.
    fn read(entry: &[u8], folder: &Path) -> Option<Listed> {
        let mut r = Reader(entry);
        r.u32()?; // its length
        let common = r.u32()?;
        r.take(8)?; // of volumes and folders, which nobody asked for
        let file = r.u32()?;
        r.take(4)?;
        if common & ATTR_CMN_ERROR != 0 && r.u32()? != 0 {
            return None;
        }
        // The name is somewhere behind all this, counted from where that is said.
        let at = entry.len() - r.0.len();
        let (offset, length) = (r.u32()? as i32, r.u32()? as usize);
        let from = at.checked_add_signed(offset as isize)?;
        let name = entry.get(from..from.checked_add(length)?)?;
        let name = name.split(|&b| b == 0).next()?;
        if common & libc::ATTR_CMN_NAME == 0 || name.is_empty() {
            return None;
        }
        let kind = r.u32()?;
        let modified = (common & libc::ATTR_CMN_MODTIME != 0).then(|| Some((r.i64()?, r.i64()?)));
        let modified = modified.flatten().and_then(|(seconds, nanos)| {
            let seconds = Duration::from_secs(u64::try_from(seconds).ok()?);
            UNIX_EPOCH.checked_add(seconds + Duration::from_nanos(u64::try_from(nanos).ok()?))
        });
        let number = (common & libc::ATTR_CMN_FILEID != 0)
            .then(|| r.i64())
            .flatten();
        let number = number.map(i64::cast_unsigned).filter(|&n| n != 0);
        let size = (file & libc::ATTR_FILE_DATALENGTH != 0)
            .then(|| r.i64())
            .flatten();
        let size = size
            .and_then(|s| u64::try_from(s).ok())
            .filter(|_| kind == FILE);
        let path = folder.join(OsStr::from_bytes(name));
        let entry = Entry::of(path, 1, kind == FILE, kind == FOLDER);
        let facts = Facts {
            size,
            more: false,
            modified,
            number,
        };
        Some((entry, Some(facts)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything is listed as it's found one by one, with the sizes and dates that a file says about itself.
    #[test]
    fn a_folder_is_listed_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // So many, and with names so long, that they come in several goes.
        // On another kind of disk or a share: TMPDIR there, and fewer files if it's slow.
        let count = std::env::var("BLAZE_LIST_FILES")
            .ok()
            .and_then(|n| n.parse().ok());
        for i in 0..count.unwrap_or(3_000) {
            let name = format!("{i:04} {}.jpg", "a long name ".repeat(i % 15));
            std::fs::write(root.join(name), vec![0; i % 7]).unwrap();
        }
        let odd = [
            "é.jpg",
            "e\u{301}2.jpg",
            "写真.heic",
            " leading.png",
            ".hidden",
            "no extension",
            "a:b",
        ];
        for name in odd.iter().filter(|n| !(cfg!(windows) && n.contains(':'))) {
            std::fs::write(root.join(name), b"xyz").unwrap();
        }
        std::fs::create_dir(root.join("folder.jpg")).unwrap();
        std::fs::create_dir(root.join("Photos Library.photoslibrary")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("é.jpg"), root.join("link.jpg")).unwrap();
        let no = AtomicBool::new(false);
        let sorted = |mut all: Vec<Listed>| {
            // On a stick for a camera, macOS is still writing its own file beside each one.
            all.retain(|(e, _)| !e.file_name().as_encoded_bytes().starts_with(b"._"));
            all.sort_by(|a, b| a.0.path().cmp(b.0.path()));
            all
        };
        let (listed, slow) = (
            sorted(list(&root, &no).unwrap()),
            sorted(one_by_one(&root, &no).unwrap()),
        );
        assert_eq!(listed.len(), slow.len());
        for ((entry, facts), (other, _)) in listed.iter().zip(&slow) {
            assert_eq!(entry, other);
            let link = entry.path().is_symlink();
            let Some(facts) = facts.filter(|_| !link) else {
                assert!(link || cfg!(target_os = "linux"), "{entry:?}");
                continue;
            };
            assert_eq!(facts, Facts::of(entry.path()), "{entry:?}");
        }
    }

    #[test]
    fn what_cant_be_listed_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let no = AtomicBool::new(false);
        let kind = |p: &Path| list(p, &no).map(|l| l.len()).map_err(|e| e.kind());
        assert_eq!(kind(dir.path()), Ok(0));
        assert_eq!(kind(&dir.path().join("none")), Err(io::ErrorKind::NotFound));
        let file = dir.path().join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        assert!(kind(&file).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = dir.path().join("locked");
            std::fs::create_dir(&locked).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            // Whoever is root may look anywhere.
            if std::fs::read_dir(&locked).is_err() {
                assert_eq!(kind(&locked), Err(io::ErrorKind::PermissionDenied));
            }
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        // Called off, it's over soon.
        assert_eq!(list(dir.path(), &AtomicBool::new(true)).unwrap().len(), 0);
    }
}
