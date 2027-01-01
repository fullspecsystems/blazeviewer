//! Which version of a file somebody has read (task #312).
//!
//! Another program can put a different file at the same path at any time, even one of the same size. What was read then
//! belongs to the old one. So whoever reads a file for later keeps its [`Revision`], taken from the open file before the
//! first byte, and asks the disk again before using it. A change after that moment is always noticed.

use std::fs::{File, Metadata};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// What the system says about a file, apart from its name.
#[derive(Clone, Copy, Debug)]
pub struct Revision {
    len: u64,
    modified: Option<SystemTime>,
    /// When anything about the file was changed, its modified time included. Programs that put the old time back mostly
    /// leave this one alone. Some disks and shares don't have it, and then it's always the same.
    touched: (i64, i64),
    /// The file had been left alone for a while. Some disks and shares only count whole seconds, or every other one, so
    /// a file that was written just now can be written again without looking any different.
    settled: bool,
}

/// FAT counts every other second, and that's the coarsest there is.
const COARSEST: Duration = Duration::from_secs(2);

impl Revision {
    /// It was changed for certain, or something about it was. `false` doesn't mean that it's the same: see [`holds`](Self::holds).
    pub fn differs(&self, now: &Revision) -> bool {
        (self.len, self.modified, self.touched) != (now.len, now.modified, now.touched)
    }

    /// Of a file that's open. Take it before reading.
    pub fn of(file: &File) -> io::Result<Self> {
        let seen = file.metadata()?;
        Ok(Self::seen(
            &seen,
            touched(&seen, Some(file)),
            SystemTime::now(),
        ))
    }

    /// Asks the disk, so only on a worker.
    pub fn at(path: &Path) -> io::Result<Self> {
        // Windows only says it all about an open file. Nothing in it is read for that.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const READ_ATTRIBUTES: u32 = 0x80;
            const A_FOLDER_TOO: u32 = 0x0200_0000;
            let mut how = File::options();
            how.access_mode(READ_ATTRIBUTES).custom_flags(A_FOLDER_TOO);
            if let Ok(file) = how.open(path) {
                return Self::of(&file);
            }
        }
        let seen = std::fs::metadata(path)?;
        Ok(Self::seen(&seen, touched(&seen, None), SystemTime::now()))
    }

    fn seen(file: &Metadata, touched: (i64, i64), now: SystemTime) -> Self {
        let modified = file.modified().ok();
        // One from the future was written by a computer with another clock.
        let age = modified.and_then(|m| now.duration_since(m).ok());
        Revision {
            len: file.len(),
            modified,
            touched,
            settled: age.is_some_and(|a| a > COARSEST),
        }
    }

    /// How large the file was.
    pub fn size(&self) -> u64 {
        self.len
    }

    /// When it was last written.
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// Whether what was read from this one still holds, now that the file looks like `now`. When that can't be told, it
    /// doesn't.
    pub fn holds(&self, now: &Revision) -> bool {
        self.settled && !self.is_another(now)
    }

    /// Whether these may be two different contents. Mostly they are. A file that only got a tag, or another name, counts as
    /// another one, too, since nothing tells that from one that was replaced and given its old date.
    pub fn is_another(&self, other: &Revision) -> bool {
        self.len != other.len || self.modified != other.modified || self.touched != other.touched
    }

    /// Whether the file had been left alone for a while. One that's still being written changes again and again.
    pub fn settled(&self) -> bool {
        self.settled
    }
}

#[cfg(unix)]
fn touched(file: &Metadata, _open: Option<&File>) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (file.ctime(), file.ctime_nsec())
}

/// When it was made, and when anything about it was last changed. The first alone isn't enough: a file that takes the
/// place of another within 15 seconds gets that one's.
#[cfg(windows)]
fn touched(file: &Metadata, open: Option<&File>) -> (i64, i64) {
    use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct FileBasicInfo {
        created: i64,
        accessed: i64,
        written: i64,
        changed: i64,
        attributes: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut std::ffi::c_void,
            class: i32,
            info: *mut FileBasicInfo,
            size: u32,
        ) -> i32;
    }
    let mut info = FileBasicInfo::default();
    let changed = open.filter(|file| {
        let size = std::mem::size_of::<FileBasicInfo>() as u32;
        // SAFETY: the file is open, and class 0 fills in a `FILE_BASIC_INFO` of this size.
        unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), 0, &mut info, size) != 0 }
    });
    (
        file.creation_time() as i64,
        changed.map_or(0, |_| info.changed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Gone(std::path::PathBuf);

    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A file written a while ago, as nearly all are.
    fn file(bytes: &[u8]) -> (Gone, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("blaze_rev_{}_{n}.jpg", std::process::id()));
        write(&path, bytes, 60);
        (Gone(path.clone()), path)
    }

    fn write(path: &Path, bytes: &[u8], ago: u64) {
        std::fs::write(path, bytes).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(ago))
            .unwrap();
    }

    #[test]
    fn a_file_thats_left_alone_holds() {
        let (_file, path) = file(b"one");
        let before = Revision::at(&path).unwrap();
        let _ = std::fs::read(&path).unwrap();
        let now = Revision::at(&path).unwrap();
        assert!(before.holds(&now) && !before.is_another(&now));
        assert_eq!(before.size(), 3);
    }

    #[test]
    fn another_file_of_the_same_size_doesnt() {
        let (_file, path) = file(b"one");
        let before = Revision::at(&path).unwrap();
        std::fs::write(&path, b"two").unwrap();
        let now = Revision::at(&path).unwrap();
        assert!(!before.holds(&now) && before.is_another(&now));
    }

    /// `exiftool -P` and a copy that keeps the date do that.
    #[test]
    fn nor_one_that_got_the_old_date_back() {
        let (_file, path) = file(b"one");
        let before = Revision::at(&path).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, b"two").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(before.modified.unwrap()).unwrap();
        drop(file);
        let now = Revision::at(&path).unwrap();
        assert!(before.size() == now.size() && before.modified == now.modified);
        assert!(!before.holds(&now) && before.is_another(&now));
    }

    /// Most programs write another file and let it take the place of the old one.
    #[test]
    fn nor_one_that_took_its_place_with_the_old_date() {
        let ((_file, path), (_other, new)) = (file(b"one"), file(b"two"));
        let before = Revision::at(&path).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let other = File::options().write(true).open(&new).unwrap();
        other.set_modified(before.modified.unwrap()).unwrap();
        drop(other);
        std::fs::rename(&new, &path).unwrap();
        let now = Revision::at(&path).unwrap();
        assert!(before.size() == now.size() && before.modified == now.modified);
        assert!(!before.holds(&now) && before.is_another(&now));
    }

    /// Whoever has the file open and whoever asks by its path get the same answer.
    #[test]
    fn an_open_file_says_the_same() {
        let (_file, path) = file(b"one");
        let open = Revision::of(&File::open(&path).unwrap()).unwrap();
        assert!(open.holds(&Revision::at(&path).unwrap()));
    }

    /// On a disk that counts whole seconds, a second write right after the first can't be seen.
    #[test]
    fn a_file_written_just_now_is_never_certain() {
        let (_file, path) = file(b"one");
        write(&path, b"one", 0);
        let new = Revision::at(&path).unwrap();
        assert!(!new.holds(&new) && !new.is_another(&new));
        // Nor one from tomorrow.
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(86_400))
            .unwrap();
        let odd = Revision::at(&path).unwrap();
        assert!(!odd.holds(&odd));
    }
}
