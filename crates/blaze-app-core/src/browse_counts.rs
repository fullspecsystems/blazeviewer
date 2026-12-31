//! How much is in the folders that Browse lists (task #365), as many as somebody would see after opening one.
//!
//! Nobody has asked for that, so it has to be cheap and it must never make itself felt. Only folders in view are looked into, by one
//! thread that a click never waits for. The Mac asks people whether an app may look into some folders, and a drive or a share can be
//! asleep. So a folder is only looked into if it's in the same place as the one it's listed in, where somebody has already gone
//! themselves ([`may_look`]). RAM only.

use crate::readers::Place;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// The most folders in one go, so that those that have come into view meanwhile are soon next.
pub(crate) const AT_ONCE: usize = 16;
/// Whoever goes through more folders than this begins anew.
const MOST: usize = 20_000;

/// One answer: the folder, and how much is in it. `None`: nobody may look, or it can't be read.
pub(crate) type Counted = (PathBuf, Option<usize>);

/// Folders that are being looked into. Dropped, nobody waits for them any more.
pub(crate) struct Asking {
    pub about: Vec<PathBuf>,
    pub when: (u64, u64),
    pub off: Arc<AtomicBool>,
    pub answers: Receiver<Counted>,
    pub asked: std::time::Instant,
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

/// What the last look was for: the rows, the first and last one in view, and the listing.
pub(crate) type Planned = (u64, usize, usize, (u64, u64));

#[derive(Default)]
pub(crate) struct FolderCounts {
    /// When it was asked, by listing and by [`look_again`](Self::look_again), and the answer.
    known: HashMap<PathBuf, ((u64, u64), Option<usize>)>,
    pub asking: Option<Asking>,
    pub planned: Option<Planned>,
    again: u64,
    /// Another number whenever a count is another one.
    pub told: u64,
}

impl FolderCounts {
    pub fn of(&self, folder: &Path) -> Option<usize> {
        self.known.get(folder)?.1
    }

    /// Now, as [`learn`](Self::learn) and [`is_old`](Self::is_old) want it.
    pub fn now(&self, listing: u64) -> (u64, u64) {
        (listing, self.again)
    }

    pub fn is_old(&self, folder: &Path, now: (u64, u64)) -> bool {
        self.known.get(folder).is_none_or(|(when, _)| *when != now)
    }

    /// `None` leaves a number that's there: somebody has been in that folder, and nobody may look without them.
    pub fn learn(&mut self, folder: PathBuf, now: (u64, u64), count: Option<usize>) {
        if self.known.len() >= MOST {
            self.known.clear();
        }
        let known = self.known.entry(folder).or_insert((now, None));
        known.0 = now;
        if count.is_some() && known.1 != count {
            known.1 = count;
            self.told += 1;
        }
    }

    /// Files have come or gone somewhere. What's known stays until there's an answer.
    pub fn look_again(&mut self) {
        self.again += 1;
        self.planned = None;
    }

    /// Nobody waits any more, and what's in view is asked for anew when it's time.
    pub fn never_mind(&mut self) {
        if self.asking.take().is_some() {
            self.planned = None;
        }
    }
}

/// Whether to look into `folder`, which is in `listed`, without anybody having asked for it. Both as the system writes them,
/// with no links in them. `home` is the Mac's, which guards some folders in there. It asks no drive.
pub(crate) fn may_look(home: Option<&Path>, listed: &Path, folder: &Path) -> bool {
    // Another drive or share may be asleep, or gone.
    if Place::of(folder) != Place::of(listed) {
        return false;
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    if is_a_library(&name) {
        return false;
    }
    let Some(home) = home else {
        return true;
    };
    // The Mac has everything of its own disk under this name, too.
    let plain = |path: &Path| match path.strip_prefix("/System/Volumes/Data") {
        Ok(rest) => Path::new("/").join(rest),
        Err(_) => path.to_path_buf(),
    };
    let (home, listed, folder) = (&plain(home), &plain(listed), &plain(folder));
    // Desktop, Documents, Downloads, Music, Movies and the cloud drives are places of their own.
    let theirs = |path: &Path| crate::readers::guarded(home, path);
    let own = theirs(folder);
    if own != theirs(listed) {
        return false;
    }
    // The other programs' own data. The Mac asks about that, too.
    let inside = folder.strip_prefix(home).is_ok_and(|rest| {
        let mut parts = rest.components();
        let library = parts.next().is_some_and(|p| p.as_os_str() == "Library");
        library && parts.next().is_some()
    });
    own.is_some() || !inside
}

/// Whether the Mac would ask for permission before Blaze can look through all of `folder`, for somebody who's in a folder beside it, in `listed`: another drive,
/// Desktop, Documents, Downloads, Music, Movies, a cloud drive, or Library with other programs' data. The home folder has all of them.
pub(crate) fn mac_would_ask(home: &Path, listed: &Path, folder: &Path) -> bool {
    let library = home.join("Library");
    !may_look(Some(home), listed, folder)
        || home.starts_with(folder)
        || folder.starts_with(&library) && !listed.starts_with(&library)
}

/// The home folder, for as long as the Mac would ask people whether Blaze may look into some folders in it. `None` on other systems, and for somebody who has given Blaze Full Disk Access:
/// then the Mac asks about nothing. On a worker.
pub(crate) fn home_that_asks() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos"));
    home.filter(|_| !has_full_disk_access()).map(PathBuf::from)
}

/// Told by a settings file of the system that everybody may read by its rights, and that the Mac opens only with this access. It's opened and nothing in it is read. The Mac doesn't ask
/// anybody about it, and a change counts from the next start, as macOS itself says when somebody makes it.
fn has_full_disk_access() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let opens = || std::fs::File::open("/Library/Preferences/com.apple.TimeMachine.plist");
        *HAS.get_or_init(|| opens().is_ok())
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    false
}

/// The files right in a folder with this name count as being only in the cloud, for tests on a computer without one.
#[cfg(test)]
pub(crate) const TEST_CLOUD: &str = "only in the cloud";

/// Folders that belong to a program of Apple's: `Photos Library.photoslibrary`, `Music Library.musiclibrary` and the like.
pub(crate) fn is_a_library(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|e| e.ends_with("library")) || name == "photo booth library"
}

/// Whether the folder itself says that looking into it means something else: it's a link to anywhere, or it's in the cloud and
/// would be downloaded.
pub(crate) fn stays_closed(folder: &Path) -> bool {
    let Ok(about) = std::fs::symlink_metadata(folder) else {
        return true;
    };
    !about.is_dir() || in_the_cloud(&about)
}

/// Whether this file is only in the cloud, so that reading it would download it (OneDrive's "online-only", iCloud's
/// evicted files). Its attributes say so without anything being read. It asks the drive, so never on the app's thread.
pub(crate) fn only_in_the_cloud(path: &Path) -> bool {
    #[cfg(test)]
    if path
        .parent()
        .is_some_and(|folder| folder.ends_with(TEST_CLOUD))
    {
        return true;
    }
    std::fs::metadata(path).is_ok_and(|about| in_the_cloud(&about))
}

#[cfg(target_os = "macos")]
pub(crate) fn in_the_cloud(about: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    about.st_flags() & SF_DATALESS != 0
}

#[cfg(windows)]
pub(crate) fn in_the_cloud(about: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    about.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn in_the_cloud(_: &std::fs::Metadata) -> bool {
    false
}

/// Look into these, one after the other, and tell each number at once. On a worker.
pub(crate) fn look(
    folders: Vec<PathBuf>,
    home: Option<PathBuf>,
    off: &AtomicBool,
    count: impl Fn(&Path) -> Option<usize>,
    tell: impl Fn(Counted) -> bool,
) {
    let real = |path: &Path| path.canonicalize().ok();
    let home = home.and_then(|h| real(&h));
    // Most of them are in the same folder.
    let mut above: Option<(PathBuf, Option<PathBuf>)> = None;
    for folder in folders {
        if off.load(Ordering::Relaxed) {
            return;
        }
        let Some(listed) = folder.parent().map(Path::to_path_buf) else {
            continue;
        };
        if above.as_ref().is_none_or(|(l, _)| *l != listed) {
            let is = real(&listed);
            above = Some((listed, is));
        }
        let listed = above.as_ref().and_then(|(_, real)| real.as_deref());
        let may = listed
            .zip(folder.file_name())
            .is_some_and(|(listed, name)| {
                may_look(home.as_deref(), listed, &listed.join(name)) && !stays_closed(&folder)
            });
        let much = may.then(|| count(&folder)).flatten();
        // It was called off in the middle of one: that isn't all of it.
        if off.load(Ordering::Relaxed) || !tell((folder, much)) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up file marked offline, as OneDrive marks one that's only in the cloud, is known as such from its attributes;
    /// one that's here isn't. (FILE_ATTRIBUTE_OFFLINE can be set on any file; the recall ones only a cloud filter sets.)
    #[cfg(windows)]
    #[test]
    fn a_file_only_in_the_cloud_is_told_apart() {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE};
        let dir = tempfile::tempdir().unwrap();
        let (here, away) = (dir.path().join("here.jpg"), dir.path().join("away.jpg"));
        std::fs::write(&here, b"made up").unwrap();
        std::fs::write(&away, b"made up").unwrap();
        let wide: Vec<u16> = away.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a nul-terminated path to a file of our own.
        unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_OFFLINE).unwrap() };
        assert!(!only_in_the_cloud(&here));
        assert!(only_in_the_cloud(&away));
        assert!(
            !only_in_the_cloud(&dir.path().join("none.jpg")),
            "not there: nothing to download"
        );
    }

    /// Nobody is asked for permission because of a number that they didn't ask for.
    #[test]
    fn nobody_is_asked_for_a_number() {
        let home = Path::new("/Users/me");
        let may = |listed: &str, name: &str| {
            let listed = Path::new(listed);
            may_look(Some(home), listed, &listed.join(name))
        };
        for name in ["Desktop", "Documents", "Downloads", "Music", "Movies"] {
            assert!(!may("/Users/me", name), "{name}");
        }
        for name in ["Pictures", "code", "Library"] {
            assert!(may("/Users/me", name), "{name}");
        }
        // Whoever is in there has been asked.
        assert!(may("/Users/me/Documents", "2025"));
        assert!(may("/Users/me/Desktop/a", "b"));
        assert!(may("/Users/me/Music/Album", "CD 1"));
        assert!(may(
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs",
            "a"
        ));
        assert!(may("/Users/me/Library/CloudStorage/Box", "a"));
        // Another cloud drive, and what belongs to other programs.
        assert!(!may("/Users/me/Library/CloudStorage", "Box"));
        assert!(!may("/Users/me/Library", "Containers"));
        assert!(!may("/Users/me/Library", "Mobile Documents"));
        assert!(!may("/Users/me/Library/Containers", "com.example"));
        assert!(may("/Users/me/code", "Library"));
        assert!(
            !may("/System/Volumes/Data/Users/me", "Desktop"),
            "its other name"
        );
        assert!(may("/System/Volumes/Data/Users/me", "code"));
    }

    #[test]
    fn a_drive_isnt_woken_for_a_number() {
        let drive = crate::readers::elsewhere("");
        let above = drive.parent().unwrap_or(&drive);
        if above != drive {
            assert!(!may_look(None, above, &drive));
        }
        assert!(may_look(None, &drive, &drive.join("trip")), "it's awake");
    }

    #[test]
    fn a_library_of_the_macs_stays_closed() {
        for name in [
            "Photos Library.photoslibrary",
            "Photo Booth Library",
            "Music Library.musiclibrary",
        ] {
            assert!(is_a_library(name), "{name}");
        }
        for name in ["Library", "Design Library", "a.b", "library"] {
            assert!(!is_a_library(name), "{name}");
        }
    }

    /// A link can lead to one of those, or to a drive that's asleep.
    #[cfg(unix)]
    #[test]
    fn a_link_stays_closed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&folder, dir.path().join("link")).unwrap();
        let told = std::cell::RefCell::new(Vec::new());
        let both = vec![folder.clone(), dir.path().join("link")];
        look(
            both.clone(),
            None,
            &AtomicBool::new(false),
            |_| Some(3),
            |c| {
                told.borrow_mut().push(c);
                true
            },
        );
        assert_eq!(
            told.into_inner(),
            [(both[0].clone(), Some(3)), (both[1].clone(), None)]
        );
    }

    /// Half a number is none.
    #[test]
    fn what_was_called_off_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (off, told) = (AtomicBool::new(false), std::cell::Cell::new(0));
        let folders: Vec<_> = ["a", "b"].iter().map(|n| dir.path().join(n)).collect();
        folders.iter().for_each(|f| std::fs::create_dir(f).unwrap());
        let count = |_: &Path| {
            off.store(true, Ordering::Relaxed);
            Some(1)
        };
        look(folders, None, &off, count, |_| {
            told.set(told.get() + 1);
            true
        });
        assert_eq!(told.get(), 0);
    }
}
