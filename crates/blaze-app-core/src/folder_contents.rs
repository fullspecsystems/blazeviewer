//! What's in a folder, in few words, to tell later whether it's still that. An Undo of a copied folder takes it to the Trash, and a move to another
//! drive does so with the first one. By then somebody may have put something into it, or edited it, and that's nowhere else.

use std::collections::hash_map::DefaultHasher;
use std::fs::DirEntry;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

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
    /// In seconds since 1970.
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

/// Some shares and memory cards keep times to two seconds, and say them more exactly for a moment.
const ROUGHLY: u64 = 2;

/// What the systems themselves put into a folder when somebody looks into it.
fn is_the_systems(name: &str) -> bool {
    const OWN: [&str; 4] = [".DS_Store", "Thumbs.db", "desktop.ini", ".directory"];
    name.starts_with("._") || OWN.iter().any(|o| name.eq_ignore_ascii_case(o))
}

impl Contents {
    /// Look at all of it, on a worker.
    pub fn of(folder: &Path, stop: &AtomicBool) -> Self {
        let mut all = Self::default();
        all.look_into(folder, Path::new(""), stop);
        all.sorted()
    }

    fn look_into(&mut self, folder: &Path, within: &Path, stop: &AtomicBool) {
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
                self.look_into(&entry.path(), &within, stop);
            }
        }
    }

    /// `within`: its path in the folder.
    pub fn add(&mut self, within: &Path, entry: &DirEntry) {
        if is_the_systems(&entry.file_name().to_string_lossy()) {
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
        let modified = modified.map_or(0, |m| match m.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        });
        self.all.push(One {
            name: name.finish(),
            len: if file { about.len() } else { 0 },
            modified,
            which: if file { which(entry, &about) } else { 0 },
        });
    }

    pub fn sorted(mut self) -> Self {
        self.all.sort_unstable();
        self.all.shrink_to_fit();
        self
    }

    /// Nothing more, nothing less, and nothing edited.
    pub fn is_like(&self, other: &Self) -> bool {
        let same = |(a, b): (&One, &One)| {
            (a.name, a.len, a.which) == (b.name, b.len, b.which)
                && a.modified.abs_diff(b.modified) <= ROUGHLY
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
        let changes: [Change; 7] = [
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
