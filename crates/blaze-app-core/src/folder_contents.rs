//! What's in a folder, in few words, to tell later whether it's still that. An Undo of a copied folder takes it to the Trash, and a move to another
//! drive does so with the first one. By then somebody may have put something into it, or edited it, and that's nowhere else.

use std::collections::hash_map::DefaultHasher;
use std::fs::DirEntry;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Everything below the folder. A hundred thousand files take about three megabytes.
#[derive(Clone, Default, Debug)]
pub(crate) struct Contents {
    all: Vec<One>,
    /// Some of it couldn't be looked at, so nobody can say that it's the same.
    unknown: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct One {
    /// Of its path in the folder, and of what it is.
    name: u64,
    len: u64,
    /// Since 1970, in ten-millionths of a second.
    modified: i64,
    /// Which one it is, so that one of the same size and time in its place is noticed, too.
    which: u64,
}

/// The disk's own number for it.
#[cfg(unix)]
fn which(_: &DirEntry, about: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(about)
}

/// The disk's own number for it, and when it was made. Windows only says the number once the file is opened, which is little beside the copying that all of this is about.
/// Neither would do by itself: NTFS gives a new file the time of the one that had its name until 15 seconds ago, and on a memory card the number is its place in the
/// folder's list, which a new one can get as well.
#[cfg(windows)]
fn which(entry: &DirEntry, about: &std::fs::Metadata) -> u64 {
    let made = std::os::windows::fs::MetadataExt::creation_time(about);
    let mut both = DefaultHasher::new();
    (crate::file_stamp::number(&entry.path()), made).hash(&mut both);
    both.finish()
}

/// The drive that a folder is on. Windows has a mounted one behind a junction, and nobody goes through those.
fn drive(about: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::dev(about);
    #[cfg(not(unix))]
    {
        let _ = about;
        0
    }
}

const SECOND: i64 = 10_000_000;

/// Whether that's the time it had. Some shares and memory cards keep whole seconds, or every other one, and say it more exactly for a moment. Then it's another one
/// later, and nobody has edited anything. Any other difference is an edit, however small.
fn same_time(before: i64, now: i64) -> bool {
    let (down, off) = (
        before - before.rem_euclid(SECOND),
        now.saturating_sub(before),
    );
    let rounded = before != down && now.rem_euclid(SECOND) == 0;
    let by_a_card = now.rem_euclid(2 * SECOND) == 0 && off.abs() < 2 * SECOND;
    before == now || rounded && (now == down || by_a_card)
}

/// Since 1970, in ten-millionths of a second.
fn units(time: SystemTime) -> i64 {
    let units = |d: Duration| i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX);
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => units(after),
        Err(e) => -units(e.duration()),
    }
}

pub(crate) fn same_time_of(before: SystemTime, now: SystemTime) -> bool {
    same_time(units(before), units(now))
}

/// What the systems themselves put into a folder when somebody looks into it.
fn is_the_systems(entry: &DirEntry) -> bool {
    const OWN: [&str; 4] = [".DS_Store", "Thumbs.db", "desktop.ini", ".directory"];
    let name = entry.file_name();
    let name = name.to_string_lossy();
    // Where a drive can't keep what a Mac knows about a file, that's in a second one beside it. Somebody's own file can begin like that, too.
    name.starts_with("._") && is_apple_double(&entry.path())
        || OWN.iter().any(|o| name.eq_ignore_ascii_case(o))
}

fn is_apple_double(path: &Path) -> bool {
    use std::io::Read;
    let mut begins = [0; 4];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut begins));
    read.is_ok() && begins == [0, 5, 0x16, 7]
}

/// Whether everything in `copy` has the bytes of what's in `from` at the same place. Reads all of it.
pub(crate) fn same_bytes(from: &Path, copy: &Path, stop: &AtomicBool) -> bool {
    let Ok(entries) = std::fs::read_dir(copy) else {
        return false;
    };
    let mut entries = entries.map(|e| e.ok().and_then(|e| Some((e.file_type().ok()?, e))));
    entries.all(|entry| {
        let Some((kind, entry)) = entry.filter(|_| !stop.load(Ordering::Relaxed)) else {
            return false;
        };
        let (first, second) = (from.join(entry.file_name()), entry.path());
        if is_the_systems(&entry) {
            true
        } else if kind.is_dir() {
            same_bytes(&first, &second, stop)
        } else if kind.is_symlink() {
            let leads = std::fs::read_link;
            leads(&first).is_ok_and(|to| leads(&second).is_ok_and(|also| to == also))
        } else {
            crate::quick_sort::same_bytes(&first, &second).unwrap_or(false)
        }
    })
}

impl Contents {
    /// Look at all of it, on a worker.
    ///
    /// Another drive that's mounted somewhere in there isn't the folder's, and nobody has thrown it away. Then it isn't known what's in the folder, so Blaze doesn't delete it for good:
    /// that would empty the other drive (a review, 2026-12-31).
    pub fn of(folder: &Path, stop: &AtomicBool) -> Self {
        let mut all = Self::default();
        let drive = std::fs::metadata(folder).ok().map(|about| drive(&about));
        all.look_into(folder, Path::new(""), drive, stop);
        all.sorted()
    }

    fn look_into(&mut self, folder: &Path, within: &Path, of: Option<u64>, stop: &AtomicBool) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            self.unknown = true;
            return;
        };
        for entry in entries {
            let Some(entry) = entry.ok().filter(|_| !stop.load(Ordering::Relaxed)) else {
                self.unknown = true;
                return;
            };
            let within = within.join(entry.file_name());
            self.add(&within, &entry);
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                if entry.metadata().ok().map(|about| drive(&about)) != of {
                    self.unknown = true;
                    return;
                }
                self.look_into(&entry.path(), &within, of, stop);
            }
        }
    }

    /// `within`: its path in the folder.
    pub fn add(&mut self, within: &Path, entry: &DirEntry) {
        if is_the_systems(entry) {
            return;
        }
        let Ok(about) = entry.metadata() else {
            self.unknown = true;
            return;
        };
        let (folder, link) = (about.is_dir(), about.is_symlink());
        let mut name = DefaultHasher::new();
        // Each name by itself, so that a slash in one is never the same as a folder.
        within.iter().for_each(|n| n.hash(&mut name));
        (folder, link).hash(&mut name);
        let file = !folder && !link;
        let modified = about.modified().ok().filter(|_| file);
        let modified = modified.map_or(0, units);
        self.all.push(One {
            name: name.finish(),
            len: if file { about.len() } else { 0 },
            modified,
            which: if file { which(entry, &about) } else { 0 },
        });
    }

    pub fn size(&self) -> u64 {
        self.all.iter().map(|one| one.len).sum()
    }

    /// All of it could be looked at.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn is_known(&self) -> bool {
        !self.unknown
    }

    pub fn sorted(mut self) -> Self {
        self.all.sort_unstable();
        self.all.shrink_to_fit();
        self
    }

    /// Nothing more, nothing less, and nothing edited. `other` is from later.
    pub fn is_like(&self, other: &Self) -> bool {
        self.is_alike(other)
            && self
                .all
                .iter()
                .zip(&other.all)
                .all(|(a, b)| a.which == b.which)
    }

    /// The same, but the drive may call the files by other numbers now, as some shares do when the folder around them gets another name.
    pub fn is_alike(&self, other: &Self) -> bool {
        let same = |(a, b): (&One, &One)| {
            (a.name, a.len) == (b.name, b.len) && same_time(a.modified, b.modified)
        };
        !self.unknown
            && !other.unknown
            && self.all.len() == other.all.len()
            && self.all.iter().zip(&other.all).all(same)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, SystemTime};

    /// An edit of the same length a second later is an edit (Flint, 2026-12-30). What a card makes of a time isn't.
    #[test]
    fn a_time_is_the_same_or_rounded() {
        let (s, exact) = (SECOND, 1_000 * SECOND + 3_456_789);
        for now in [exact, 1_000 * s, 1_002 * s] {
            assert!(same_time(exact, now), "{now}");
        }
        for now in [
            exact + 1,
            exact + s,
            exact - s,
            1_001 * s,
            998 * s,
            1_004 * s,
        ] {
            assert!(!same_time(exact, now), "{now}");
        }
        // A whole second has nothing left to round.
        assert!(same_time(1_000 * s, 1_000 * s));
        for now in [1_001 * s, 1_002 * s, 999 * s, 1_000 * s + 1] {
            assert!(!same_time(1_000 * s, now), "{now}");
        }
    }

    #[test]
    fn it_notices_what_somebody_did_in_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("trip");
        fs::create_dir_all(root.join("in/empty")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(1000);
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            fs::write(&path, text).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(old).unwrap();
        };
        write("a.jpg", "one");
        write("in/b.jpg", "two");
        let go = AtomicBool::new(false);
        let now = || Contents::of(&root, &go);
        let before = now();
        assert!(before.is_like(&now()));
        // What the systems leave in there isn't anybody's work.
        write(".DS_Store", "x");
        write("in/Thumbs.db", "x");
        assert!(before.is_like(&now()));

        type Change<'a> = (&'a str, &'a dyn Fn(), &'a dyn Fn());
        // The very same file has to come back, so it only steps aside.
        let kept = dir.path().join("kept.jpg");
        let away = || fs::rename(root.join("a.jpg"), &kept).unwrap();
        let back = || fs::rename(&kept, root.join("a.jpg")).unwrap();
        let replace = || {
            away();
            write("a.jpg", "two");
        };
        let changes: [Change; 9] = [
            ("another one, just as large and as old", &replace, &back),
            ("a new file", &|| write("in/new.txt", "x"), &|| {
                fs::remove_file(root.join("in/new.txt")).unwrap()
            }),
            (
                "a new folder",
                &|| fs::create_dir(root.join("n")).unwrap(),
                &|| fs::remove_dir(root.join("n")).unwrap(),
            ),
            ("one that's gone", &away, &back),
            (
                "an edit of the same length",
                &|| fs::write(root.join("a.jpg"), "eno").unwrap(),
                &|| write("a.jpg", "one"),
            ),
            (
                "an edit of the same length, a second later",
                &|| {
                    let file = fs::File::options().write(true).open(root.join("a.jpg"));
                    file.unwrap()
                        .set_modified(old + Duration::from_secs(1))
                        .unwrap();
                },
                &|| write("a.jpg", "one"),
            ),
            (
                "a document whose name begins like the Mac's own",
                &|| write("._draft.txt", "ordinary text"),
                &|| fs::remove_file(root.join("._draft.txt")).unwrap(),
            ),
            (
                "another name",
                &|| fs::rename(root.join("a.jpg"), root.join("c.jpg")).unwrap(),
                &|| fs::rename(root.join("c.jpg"), root.join("a.jpg")).unwrap(),
            ),
            (
                "another folder",
                &|| fs::rename(root.join("a.jpg"), root.join("in/a.jpg")).unwrap(),
                &|| fs::rename(root.join("in/a.jpg"), root.join("a.jpg")).unwrap(),
            ),
        ];
        for (what, change, undo) in changes {
            change();
            assert!(!before.is_like(&now()), "{what}");
            undo();
            assert!(before.is_like(&now()), "{what}, and back");
        }
        // What couldn't be looked at is never the same.
        assert!(!before.is_like(&Contents::of(&root, &AtomicBool::new(true))));
        assert!(!before.is_like(&Contents::of(&dir.path().join("gone"), &go)));
    }
}
