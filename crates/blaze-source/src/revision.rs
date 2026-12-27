//! Which version of a file somebody has read (task #312).
//!
//! Another program can put a different file at the same path at any time, even one of the same size. What was read then
//! belongs to the old one. So whoever reads a file for later keeps its [`Revision`], taken from the open file before the
//! first byte, and asks the disk again before using it. A change after that moment is always noticed.

use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// What the system says about a file, apart from its name.
#[derive(Clone, Copy, Debug)]
pub struct Revision {
    len: u64,
    modified: Option<SystemTime>,
    /// When anything about the file was changed, its modified time included. Unlike that one, no program can set it, so
    /// it gives away those that put the old time back. Windows only tells when it was made, which gives away a copy that
    /// took its place, but not one that was written into it.
    touched: (i64, i64),
    /// The file had been left alone for a while. Some disks and shares only count whole seconds, or every other one, so
    /// a file that was written just now can be written again without looking any different.
    settled: bool,
}

/// FAT counts every other second, and that's the coarsest there is.
const COARSEST: Duration = Duration::from_secs(2);

impl Revision {
    /// Of a file that's open. Take it before reading.
    pub fn of(file: &Metadata) -> Self {
        Self::seen(file, SystemTime::now())
    }

    /// Asks the disk, so only on a worker.
    pub fn at(path: &Path) -> io::Result<Self> {
        std::fs::metadata(path).map(|m| Self::of(&m))
    }

    fn seen(file: &Metadata, now: SystemTime) -> Self {
        #[cfg(unix)]
        let touched = {
            use std::os::unix::fs::MetadataExt;
            (file.ctime(), file.ctime_nsec())
        };
        #[cfg(windows)]
        let touched = {
            use std::os::windows::fs::MetadataExt;
            (file.creation_time() as i64, 0)
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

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
    #[cfg(unix)]
    #[test]
    fn nor_one_that_got_the_old_date_back() {
        let (_file, path) = file(b"one");
        let before = Revision::at(&path).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, b"two").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(before.modified.unwrap()).unwrap();
        let now = Revision::at(&path).unwrap();
        assert!(!before.holds(&now) && before.is_another(&now));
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
