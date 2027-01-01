//! The folder walk behind every scan: depth-first, one sorted folder at a time.
//!
//! It never opens a photo library ([`blaze_source::is_photo_library`]). The library comes back
//! as one item, like a file. That is why this isn't `walkdir`, which opens every folder it comes
//! to, even one the caller then skips: on a Mac, opening a Photos library is enough to bring up
//! the question about access to every photo.

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::text_file::beside::{Beside, Here};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Folder,
    File,
    Library,
    /// A link, which is never followed, or a device.
    Other,
}

/// A file that somebody once looked into may be another one by now, and what it is decides what's beside it. So it's asked before
/// [`place_texts`], for the files of the folder that's being listed, and not for every remembered file before the first folder is read.
/// It asks the disk, which whoever only counts a folder doesn't.
///
/// `off`: nobody wants the listing any more. Asked before each file, as a folder can have many that somebody once looked into, and each
/// is a question to a drive that may be slow.
pub(crate) fn look_again<T>(
    all: &mut [T],
    entry: impl Fn(&mut T) -> &mut Entry + Copy,
    off: &dyn Fn() -> bool,
) {
    if !crate::text_file::enabled() {
        return;
    }
    for file in all.iter_mut().map(entry).filter(|e| e.is_file()) {
        if off() {
            return;
        }
        crate::text_file::proven::look_again(file.path());
    }
}

/// Say of each text file what it is among the others in its folder.
pub(crate) fn place_texts<T>(all: &mut [T], entry: impl Fn(&mut T) -> &mut Entry + Copy) {
    if !crate::text_file::enabled() {
        return;
    }
    // Most folders have none, and then nothing is set aside for it.
    let mut files = all.iter_mut().map(entry).filter(|e| e.is_file());
    let some = files.any(|e| {
        let name = e.file_name().to_str();
        name.and_then(crate::text_file::kind_of).is_some()
            || crate::text_file::proven::known(e.path()).is_some()
    });
    if !some {
        return;
    }
    let names: Vec<OsString> = (all.iter_mut().map(entry))
        .filter(|e| e.is_file())
        .map(|e| e.file_name().to_owned())
        .collect();
    // They're all from one folder.
    let folder = (all.iter_mut().map(entry)).find(|e| e.is_file());
    let folder = folder.and_then(|e| e.path().parent().map(Path::to_path_buf));
    let names = names.iter().map(OsString::as_os_str);
    let Some(beside) = Beside::of(folder.as_deref(), names) else {
        return;
    };
    for entry in all.iter_mut().map(entry).filter(|e| e.is_file()) {
        entry.here = beside.is(entry.file_name());
    }
}

/// Something found in a folder, or the folder the walk started from (depth 0).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    path: PathBuf,
    depth: usize,
    kind: Kind,
    hidden: bool,
    /// A folder that's there, but whose contents aren't, or aren't the drive's to say: a OneDrive folder that isn't on
    /// this computer, or one behind a filter nobody knows. Listed as a folder; a walk doesn't go into it.
    closed: bool,
    /// What a text file is in its folder (task #173).
    here: Here,
}

impl Entry {
    pub(crate) fn new(path: PathBuf, depth: usize, file_type: std::fs::FileType) -> Self {
        Entry::of(path, depth, file_type.is_file(), file_type.is_dir())
    }

    pub(crate) fn of(path: PathBuf, depth: usize, is_file: bool, is_folder: bool) -> Self {
        let kind = if is_file {
            Kind::File
        } else if !is_folder {
            Kind::Other
        } else if blaze_source::is_photo_library(&path) {
            Kind::Library
        } else {
            Kind::Folder
        };
        let name = path.file_name().unwrap_or_default().as_encoded_bytes();
        let hidden = name.starts_with(b".") || name == b"Icon\r";
        Entry {
            path,
            depth,
            kind,
            hidden,
            closed: false,
            here: Here::default(),
        }
    }

    /// The listing says its contents aren't on this computer, or aren't the drive's to say (task #365).
    #[cfg(windows)]
    pub(crate) fn close(mut self, closed: bool) -> Self {
        self.closed = closed && self.kind == Kind::Folder;
        self
    }

    /// A folder whose contents aren't here: going into it could fetch them from the cloud.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The system calls it hidden, or says that it's its own.
    #[cfg(windows)]
    pub(crate) fn hide(mut self, hidden: bool) -> Self {
        self.hidden |= hidden;
        self
    }

    /// Whether nobody expects to see it: its name begins with a dot, or the system says so. The Mac keeps a folder's own icon in a file.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// A file, whatever is in it.
    pub fn is_file(&self) -> bool {
        self.kind == Kind::File
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn into_path(self) -> PathBuf {
        self.path
    }

    pub fn file_name(&self) -> &OsStr {
        self.path.file_name().unwrap_or(self.path.as_os_str())
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    /// A folder to look inside. A photo library isn't one.
    pub(crate) fn here(&self) -> Here {
        self.here
    }

    pub fn is_folder(&self) -> bool {
        self.kind == Kind::Folder
    }

    /// Something that can be an item: a file, or a photo library.
    pub fn is_item(&self) -> bool {
        matches!(self.kind, Kind::File | Kind::Library)
    }
}

/// The order of two entries of the same folder.
type Order = Box<dyn Fn(&Entry, &Entry) -> Ordering>;

/// See the module notes. It doesn't recurse, so a tree thousands of levels deep can't overflow
/// the stack, and links aren't followed, so it can't go round in circles. The folder it starts
/// from may be a link. A folder that can't be read is passed over.
pub struct Walk {
    /// What's left of each folder on the way down, next entry last.
    open: Vec<Vec<Entry>>,
    /// The folder just returned, to go into next.
    enter: Option<(PathBuf, usize)>,
    max_depth: usize,
    order: Order,
    /// Whoever walks has called it off ([`Walk::until`]).
    off: Option<Box<dyn Fn() -> bool + Send>>,
}

impl Walk {
    /// Says when nobody wants the walk any more: what it does for each file of a folder stops then, in the middle of a folder too.
    pub fn until(mut self, off: impl Fn() -> bool + Send + 'static) -> Self {
        self.off = Some(Box::new(off));
        self
    }

    pub fn new(root: &Path, recursive: bool, order: Order) -> Self {
        let root = std::fs::metadata(root)
            .map(|m| Entry::new(root.to_owned(), 0, m.file_type()))
            .ok();
        Walk {
            open: vec![root.into_iter().collect()],
            enter: None,
            max_depth: if recursive { usize::MAX } else { 1 },
            order,
            off: None,
        }
    }

    /// Don't go into the folder just returned.
    pub fn skip_folder(&mut self) {
        self.enter = None;
    }

    fn read(&self, folder: &Path, depth: usize) -> Vec<Entry> {
        let mut entries = self.names(folder, depth);
        look_again(&mut entries, |e| e, &|| {
            self.off.as_ref().is_some_and(|off| off())
        });
        place_texts(&mut entries, |e| e);
        entries
    }

    fn names(&self, folder: &Path, depth: usize) -> Vec<Entry> {
        #[cfg(test)]
        OPENED.with(|o| o.borrow_mut().push(folder.to_owned()));
        let Ok(dir) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut entries: Vec<Entry> = dir
            .flatten()
            .filter_map(|e| Some(Entry::new(e.path(), depth, e.file_type().ok()?)))
            .collect();
        entries.sort_by(|a, b| (self.order)(b, a));
        entries
    }
}

#[cfg(test)]
thread_local!(pub(crate) static OPENED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) });

impl Iterator for Walk {
    type Item = Entry;

    fn next(&mut self) -> Option<Entry> {
        if let Some((folder, depth)) = self.enter.take() {
            let entries = self.read(&folder, depth);
            self.open.push(entries);
        }
        loop {
            match self.open.last_mut()?.pop() {
                Some(entry) => {
                    if entry.is_folder() && entry.depth < self.max_depth {
                        self.enter = Some((entry.path.clone(), entry.depth + 1));
                    }
                    return Some(entry);
                }
                None => {
                    self.open.pop();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A walk that's called off stops asking the disk about the files it has listed, in the middle of a folder too: a folder can
    /// have many that somebody once looked into, on a drive that's slow (the third look at the repairs, 2027-01-01).
    #[test]
    fn a_walk_thats_called_off_asks_about_no_more_files() {
        use crate::text_file::proven;
        use crate::video::LibraryItemKind;
        let _on = crate::text_file::force(true);
        let root = tree("off", &["a/Journal", "a/Notes"]);
        let text = LibraryItemKind::Text(crate::text_file::names::TextKind::Document);
        // Both were texts once, by somebody's look, and are something else by now.
        for name in ["a/Journal", "a/Notes"] {
            std::fs::write(root.join(name), [0u8, 1, 2, 3, 0, 0, 255, 7].repeat(99)).unwrap();
            proven::say(&root.join(name), text);
        }
        let known = |name: &str| proven::known(&root.join(name));
        let off = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let stop = off.clone();
        let order: Order = Box::new(|a, b| a.path().cmp(b.path()));
        let walk = Walk::new(&root, true, order);
        let walk = walk.until(move || stop.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(walk.count(), 4, "the folders and files are still listed");
        assert_eq!(
            (known("a/Journal"), known("a/Notes")),
            (Some(text), Some(text))
        );
        // One that goes on finds out.
        let order: Order = Box::new(|a, b| a.path().cmp(b.path()));
        assert_eq!(Walk::new(&root, true, order).count(), 4);
        assert_eq!((known("a/Journal"), known("a/Notes")), (None, None));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn tree(tag: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("blaze_walk_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in files {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        root
    }

    fn walk(root: &Path, recursive: bool) -> Walk {
        Walk::new(
            root,
            recursive,
            Box::new(|a, b| a.file_name().cmp(b.file_name())),
        )
    }

    fn names(walk: impl Iterator<Item = Entry>, root: &Path) -> Vec<String> {
        walk.map(|e| {
            let p = e.path().strip_prefix(root).unwrap();
            p.to_string_lossy().replace('\\', "/")
        })
        .collect()
    }

    #[test]
    fn a_photo_library_is_one_item_and_is_never_opened() {
        let root = tree(
            "library",
            &[
                "a.jpg",
                "Photos Library.photoslibrary/originals/3/3F2A.jpeg",
                "Photos Library.photoslibrary/VIDEO_TS/VIDEO_TS.IFO",
                "z/b.jpg",
            ],
        );
        let library = root.join("Photos Library.photoslibrary");
        for recursive in [true, false] {
            OPENED.with(|o| o.borrow_mut().clear());
            let found: Vec<Entry> = walk(&root, recursive).collect();
            let entry = found.iter().find(|e| e.path() == library).unwrap();
            assert!(entry.is_item() && !entry.is_folder());
            assert!(!found
                .iter()
                .any(|e| e.path().starts_with(library.join("originals"))));
            let opened = OPENED.with(|o| o.borrow().clone());
            assert!(!opened.contains(&library), "{opened:?}");
            assert_eq!(opened.contains(&root.join("z")), recursive, "{opened:?}");
        }
        // Starting from the library is the same: one item.
        OPENED.with(|o| o.borrow_mut().clear());
        assert_eq!(
            names(walk(&library, true), &root),
            ["Photos Library.photoslibrary"]
        );
        assert!(OPENED.with(|o| o.borrow().is_empty()));
        // A folder inside one can still be looked at.
        assert_eq!(
            names(walk(&library.join("originals"), true), &library),
            ["originals", "originals/3", "originals/3/3F2A.jpeg"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn it_goes_depth_first_in_order_and_can_skip_a_folder() {
        let root = tree("order", &["b/2.jpg", "b/c/3.jpg", "a.jpg", "d/4.jpg"]);
        assert_eq!(
            names(walk(&root, true), &root),
            [
                "",
                "a.jpg",
                "b",
                "b/2.jpg",
                "b/c",
                "b/c/3.jpg",
                "d",
                "d/4.jpg"
            ]
        );
        assert_eq!(names(walk(&root, false), &root), ["", "a.jpg", "b", "d"]);
        let mut w = walk(&root, true);
        let mut seen = Vec::new();
        while let Some(e) = w.next() {
            if e.file_name() == "b" {
                w.skip_folder();
            }
            seen.push(e);
        }
        assert_eq!(
            names(seen.into_iter(), &root),
            ["", "a.jpg", "b", "d", "d/4.jpg"]
        );
        assert_eq!(walk(&root.join("missing"), true).count(), 0);
        assert_eq!(walk(&root.join("a.jpg"), true).count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed_but_the_start_may_be_one() {
        let root = tree("links", &["real/a.jpg"]);
        std::os::unix::fs::symlink(&root, root.join("real/loop")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("way in")).unwrap();
        let found: Vec<Entry> = walk(&root.join("way in"), true).collect();
        assert_eq!(
            names(found.iter().cloned(), &root),
            ["way in", "way in/a.jpg", "way in/loop"]
        );
        assert!(!found[2].is_folder() && !found[2].is_item());
        let _ = std::fs::remove_dir_all(&root);
    }
}
