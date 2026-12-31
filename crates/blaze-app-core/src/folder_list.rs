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
            let hidden = |m: &std::fs::Metadata| m.file_attributes() & HIDDEN_OR_SYSTEM != 0;
            let hidden = about.as_ref().is_some_and(hidden);
            let facts = about.as_ref().map(Facts::from);
            all.push((Entry::new(entry.path(), 1, kind).hide(hidden), facts));
        }
        #[cfg(not(windows))]
        all.push((Entry::new(entry.path(), 1, kind), None));
    }
    Ok(all)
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
