//! Whether what's at a path is still what we looked at.
//!
//! A question, an undo or a long copy names a file by its path, and another program can put a
//! different file there meanwhile. Anything that deletes, replaces, moves or edits a file or folder
//! takes its stamp first and checks it again right before acting. [`Asked`] has the stamps from when
//! somebody was asked.

use crate::browse_folder::Listing;
use crate::quick_sort::Along;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

/// What a file or folder was: which one it is, and for a file its size and modified time, which
/// tell an edit. A folder's own time and size change with what's in it, so they don't count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    folder: bool,
    len: u64,
    modified: SystemTime,
    /// `None`: the file system doesn't say, as on some shares.
    which: Option<Which>,
}

/// The disk's own number for a file or folder. It keeps it whatever it's called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Which {
    volume: u64,
    number: u64,
}

impl FileStamp {
    /// `None` when there's no file, or none we can look at.
    pub fn of(path: &Path) -> Option<Self> {
        let (about, which) = look_at(path)?;
        let folder = about.is_dir();
        let date = about.modified();
        Some(Self {
            folder,
            len: if folder { 0 } else { about.len() },
            modified: match folder {
                true => about.created().unwrap_or(SystemTime::UNIX_EPOCH),
                false => date.ok()?,
            },
            which: which.filter(|w| w.number != 0),
        })
    }

    /// Of a file that's open. While it is, no other one on its drive has its number.
    pub fn of_open(file: &std::fs::File) -> Option<Self> {
        let (about, which) = look_at_open(file)?;
        Some(Self {
            folder: about.is_dir(),
            len: about.len(),
            modified: about.modified().ok()?,
            which: which.filter(|w| w.number != 0),
        })
    }

    /// `file` was `self` before it got its name, and is still open. Whether that's what's `there` now, and nobody has edited it. A card can have rounded its time.
    pub fn is_that(self, file: &std::fs::File, there: Self) -> bool {
        let now = Self::of_open(file).and_then(|f| f.which);
        now.is_some() && now == there.which && self.looks_like(there)
    }

    /// As large and as old, whatever its number is.
    pub fn looks_like(self, now: Self) -> bool {
        let time = crate::folder_contents::same_time_of(self.modified, now.modified);
        self.folder == now.folder && self.len == now.len && time
    }

    /// When it was last changed, as its drive says.
    pub fn modified(self) -> SystemTime {
        self.modified
    }

    pub fn number(self) -> Option<u64> {
        self.which.map(|w| w.number)
    }

    /// Whether the drive says which one it is.
    pub fn has_number(self) -> bool {
        self.which.is_some()
    }

    /// Whether the disk's own numbers for it are these.
    #[cfg(windows)]
    pub(crate) fn number_is(self, volume: u64, number: u64) -> bool {
        self.which == Some(Which { volume, number })
    }

    pub fn is_folder(self) -> bool {
        self.folder
    }

    /// In bytes. A folder has none of its own.
    pub fn size(self) -> u64 {
        self.len
    }

    /// Give a file of this size its modified time back. A failure only costs the time.
    pub fn give_time_to(self, path: &Path) {
        let file = std::fs::OpenOptions::new().write(true).open(path);
        if let Some(file) = file
            .ok()
            .filter(|f| f.metadata().is_ok_and(|m| m.len() == self.len))
        {
            let _ = file.set_modified(self.modified);
        }
    }

    /// The same file or folder, whether somebody has edited it or not. A program that saves a file
    /// by putting a new one in its place makes it another one: nobody can tell that from a file that
    /// has nothing to do with the first.
    pub fn is_the_one(self, now: Self) -> bool {
        let as_it_was = self.len == now.len && self.modified == now.modified;
        self.folder == now.folder
            && match (self.which, now.which) {
                (Some(a), Some(b)) if a.volume == b.volume => a.number == b.number,
                // The drive was away meanwhile, and gets another number each time, or none of
                // them says. Then the size and the time have to do.
                _ => as_it_was,
            }
    }

    fn is_as_it_was(self, now: Self) -> bool {
        self.is_the_one(now)
            && self.len == now.len
            && (self.folder || self.modified == now.modified)
    }

    /// Whether `path` now holds a different file from the one stamped `before`, an edited one, or
    /// one that wasn't there then. No file at all is not a different one: acting on it fails by
    /// itself, and says so.
    pub fn changed(path: &Path, before: Option<Self>) -> bool {
        Self::of(path).is_some_and(|now| !before.is_some_and(|b| b.is_as_it_was(now)))
    }

    /// Whether it's there, and as it was.
    pub fn is_still(path: &Path, before: Option<Self>) -> bool {
        let now = Self::of(path);
        now.zip(before).is_some_and(|(now, b)| b.is_as_it_was(now))
    }

    /// Before a file goes for good that nobody was asked about. The drive has to say which one it is, then and now.
    pub fn is_the_very_one(path: &Path, before: Option<Self>) -> bool {
        before.is_some_and(|b| b.which.is_some()) && Self::is_surely(path, before)
    }

    /// Before something is deleted for good. A file whose drive said which one it was has to be
    /// that one for sure. Where a drive never says, the size and the time are all there is, and
    /// without them nobody could delete anything there.
    pub fn is_surely(path: &Path, before: Option<Self>) -> bool {
        let known = |now: Self, b: Self| match (b.which, now.which) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        let now = Self::of(path);
        now.zip(before)
            .is_some_and(|(now, b)| known(now, b) && b.is_as_it_was(now))
    }
}

#[cfg(unix)]
fn look_at(path: &Path) -> Option<(std::fs::Metadata, Option<Which>)> {
    let about = std::fs::metadata(path).ok()?;
    let which = which_of(&about);
    Some((about, Some(which)))
}

#[cfg(unix)]
fn which_of(about: &std::fs::Metadata) -> Which {
    use std::os::unix::fs::MetadataExt;
    let (volume, number) = (about.dev(), about.ino());
    Which { volume, number }
}

#[cfg(unix)]
fn look_at_open(file: &std::fs::File) -> Option<(std::fs::Metadata, Option<Which>)> {
    let about = file.metadata().ok()?;
    let which = which_of(&about);
    Some((about, Some(which)))
}

/// One look for all of it: Windows only says which file it is once that's opened.
#[cfg(windows)]
fn look_at(path: &Path) -> Option<(std::fs::Metadata, Option<Which>)> {
    use std::os::windows::fs::OpenOptionsExt;
    // Also a folder. Only to ask about it, which works while somebody else has it open.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut options = std::fs::OpenOptions::new();
    options.access_mode(0).custom_flags(BACKUP_SEMANTICS);
    let Ok(file) = options.open(path) else {
        return Some((std::fs::metadata(path).ok()?, None));
    };
    look_at_open(&file)
}

#[cfg(windows)]
fn look_at_open(file: &std::fs::File) -> Option<(std::fs::Metadata, Option<Which>)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open until the end of this function, and the structure is of the size that Windows expects.
    let said = unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut about) };
    let which = said.is_ok().then(|| Which {
        volume: u64::from(about.dwVolumeSerialNumber),
        number: u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow),
    });
    Some((file.metadata().ok()?, which))
}

/// The disk's own number for a file. `None`: it has none, as on some shares and memory cards.
#[cfg(windows)]
pub(crate) fn number(path: &Path) -> Option<u64> {
    let which = look_at(path)?.1?;
    (which.number != 0).then_some(which.number)
}

/// What one of them was when somebody was asked about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Was {
    pub seen: Option<FileStamp>,
    /// Its Live Photo's movie.
    pub movie: Option<(PathBuf, Option<FileStamp>)>,
    /// Its drive has no Recycle Bin, as Windows says beforehand: it would be gone for good.
    pub no_bin: bool,
    /// It's in a photo library, perhaps by way of a link, and Blaze changes nothing there.
    pub in_library: bool,
}

/// What somebody looks for beside which file it is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Also {
    Nothing,
    Movies,
    /// Whether there's a Recycle Bin, and the movies of those without one.
    Bins,
    /// Its movie, and whether it's in a photo library.
    All,
}

/// What files and folders were when somebody was asked about them, or began to type a name for them.
/// Their drive may be slow, so a thread of its own looks, and whoever does the work waits for it.
#[derive(Clone, Debug, Default)]
pub struct Asked(
    Arc<OnceLock<HashMap<PathBuf, Was>>>,
    /// How many of them somebody has looked at so far.
    Arc<AtomicUsize>,
    /// And how many there are to look at.
    usize,
    /// What goes along that belongs to one of them. That's decided when the command is given, and stays, whatever the list shows by the time the work begins (task #414).
    Along,
);

/// Two outcomes or plans that are the same otherwise are the same, whenever somebody has looked at their files.
impl PartialEq for Asked {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Asked {}

impl Asked {
    /// Look at them now. `movies`: also which Live Photo's movie each of them has. `listed`: the list that somebody saw them in. The look can come late, on a slow
    /// drive, and what isn't the one from the list by then was never seen by anybody.
    pub(crate) fn about(paths: Vec<PathBuf>, movies: bool, listed: Option<Listing>) -> Self {
        let also = if movies { Also::Movies } else { Also::Nothing };
        Self::look(paths, also, None, listed)
    }

    /// The photo on screen, before somebody is asked whether it may go for good.
    pub(crate) fn about_photo(path: PathBuf, listed: Option<Listing>) -> Self {
        Self::look(vec![path], Also::All, None, listed)
    }

    /// Before they go to the Recycle Bin. `first`: somebody has said yes to it already, and then they're what they were at that question.
    pub(crate) fn about_bins(
        paths: Vec<PathBuf>,
        first: Option<Asked>,
        listed: Option<Listing>,
    ) -> Self {
        Self::look(paths, Also::Bins, first, listed)
    }

    fn look(
        paths: Vec<PathBuf>,
        also: Also,
        first: Option<Asked>,
        listed: Option<Listing>,
    ) -> Self {
        let along = first.as_ref().map(|f| f.3.clone()).unwrap_or_default();
        let asked = Self(Default::default(), Default::default(), paths.len(), along);
        let (cell, looked) = (asked.0.clone(), asked.1.clone());
        let look = move || {
            // All files of a folder are on one drive, and asking thousands of times about that takes a while.
            let mut known: HashMap<PathBuf, bool> = HashMap::new();
            let mut no_bin = |path: &Path| {
                let ask = || !crate::delete::will_recycle(path);
                match path.parent().filter(|_| !cfg!(test)) {
                    Some(folder) => *known.entry(folder.to_path_buf()).or_insert_with(ask),
                    None => ask(),
                }
            };
            let listed = listed.filter(|_| first.is_none());
            let listed = listed.map(|l| l.seen(&paths)).unwrap_or_default();
            let mut was = |path: &PathBuf| {
                let seen = match &first {
                    Some(first) => first.was(path).seen,
                    None => FileStamp::of(path).filter(|now| {
                        let listed = listed.get(path);
                        !listed.is_some_and(|l| l.is_another(path, *now))
                    }),
                };
                let no_bin = also == Also::Bins && no_bin(path);
                let movies = no_bin || matches!(also, Also::Movies | Also::All);
                let movie = movies.then(|| crate::live_pair::other_half(path));
                Was {
                    seen,
                    movie: movie.flatten(),
                    no_bin,
                    in_library: also == Also::All && crate::delete::in_a_photo_library(path),
                }
            };
            let all = paths.iter().map(|p| {
                let was = was(p);
                looked.fetch_add(1, Ordering::Relaxed);
                (p.clone(), was)
            });
            let _ = cell.set(all.collect());
        };
        // A test changes files right after the question, or before anybody has looked.
        #[cfg(test)]
        late::look(Box::new(look));
        #[cfg(not(test))]
        let asked = Self::on_a_thread(asked, look);
        asked
    }

    #[cfg(not(test))]
    fn on_a_thread(asked: Self, look: impl FnOnce() + Send + 'static) -> Self {
        let thread = std::thread::Builder::new().name("blaze-asked".into());
        if thread.spawn(look).is_err() {
            let _ = asked.0.set(HashMap::new()); // nothing is known, so nothing happens to them
        }
        asked
    }

    /// The files at these paths as they are now. On a worker.
    pub(crate) fn now(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self::known(paths.into_iter().map(|path| {
            let seen = FileStamp::of(&path);
            let was = Was {
                seen,
                ..Default::default()
            };
            (path, was)
        }))
    }

    /// These are known already.
    pub(crate) fn known(all: impl IntoIterator<Item = (PathBuf, Was)>) -> Self {
        let all = all.into_iter().collect::<HashMap<_, _>>();
        let count = all.len();
        Self(
            Arc::new(OnceLock::from(all)),
            Arc::new(AtomicUsize::new(count)),
            count,
            Along::default(),
        )
    }

    /// See the field.
    pub(crate) fn with(self, along: Along) -> Self {
        Self(self.0, self.1, self.2, along)
    }

    pub(crate) fn along(&self) -> &Along {
        &self.3
    }

    /// Whether somebody has looked. No question comes up before that: a Yes to it would be about whatever is there by then.
    pub(crate) fn is_known(&self) -> bool {
        self.0.get().is_some()
    }

    pub(crate) fn how_many(&self) -> usize {
        self.2
    }

    /// How many of them somebody has looked at so far.
    pub(crate) fn looked_at(&self) -> usize {
        self.1.load(Ordering::Relaxed)
    }

    /// One more, for a test.
    #[cfg(test)]
    pub(crate) fn one_more(&self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }

    /// What it was. **Waits** until somebody has looked, so never on the thread of the window. Nothing: nobody was asked about that one.
    pub(crate) fn was(&self, path: &Path) -> Was {
        self.0.wait().get(path).cloned().unwrap_or_default()
    }

    /// The same, or `None` if nobody was asked about that one.
    pub(crate) fn if_asked(&self, path: &Path) -> Option<Was> {
        self.0.wait().get(path).cloned()
    }

    /// The folder of some of them has another name.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        let Some(all) = self.0.get() else {
            return;
        };
        if all.keys().any(|p| m.path(p).is_some()) {
            let now = |(p, was): (&PathBuf, &Was)| (m.path(p).unwrap_or(p.clone()), was.clone());
            *self = Self::known(all.iter().map(now).collect::<Vec<_>>());
        }
    }

    /// Blaze itself has put another file in place of this one, or has brought the old one back.
    pub(crate) fn restamp(&mut self, path: &Path, was: Option<FileStamp>, now: Option<FileStamp>) {
        let Some(all) = self.0.get() else {
            return;
        };
        if all.get(path).is_some_and(|w| w.seen == was) {
            let mut all = all.clone();
            if let Some(w) = all.get_mut(path) {
                w.seen = now;
            }
            *self = Self::known(all);
        }
    }
}

#[cfg(test)]
impl FileStamp {
    pub(crate) fn on_another_drive(mut self) -> Self {
        self.which.as_mut().unwrap().volume ^= 1;
        self
    }

    pub(crate) fn without_a_number(mut self) -> Self {
        self.which = None;
        self
    }
}

/// In a test somebody looks at once, or only when the test says so, as on a busy computer or a slow drive.
#[cfg(test)]
pub(crate) mod late {
    use std::cell::RefCell;

    type Look = Box<dyn FnOnce() + Send>;
    thread_local!(static ON_A_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    /// From here on they look on a thread of their own, as in the app.
    pub(crate) fn as_in_the_app() {
        ON_A_THREAD.set(true);
    }

    thread_local!(static WAITING: RefCell<Option<Vec<Look>>> = const { RefCell::new(None) });

    pub(super) fn look(look: Look) {
        if ON_A_THREAD.get() {
            std::thread::spawn(look);
            return;
        }
        let now = WAITING.with(|w| match w.borrow_mut().as_mut() {
            Some(waiting) => {
                waiting.push(look);
                None
            }
            None => Some(look),
        });
        if let Some(look) = now {
            look();
        }
    }

    /// From here on nobody looks.
    pub(crate) fn hold() {
        WAITING.with(|w| *w.borrow_mut() = Some(Vec::new()));
    }

    /// They do now.
    pub(crate) fn let_go() {
        let waiting = WAITING.with(|w| w.borrow_mut().take());
        waiting.into_iter().flatten().for_each(|look| look());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(path: &Path, text: &str, as_old_as: FileStamp) {
        std::fs::write(path, text).unwrap();
        as_old_as.give_time_to(path);
    }

    /// Another file at the same path, just as large and just as old. Only the disk knows.
    #[test]
    fn a_file_with_the_same_size_and_time_is_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let (a, kept) = (dir.path().join("a.jpg"), dir.path().join("kept.jpg"));
        std::fs::write(&a, "first").unwrap();
        let before = FileStamp::of(&a);
        assert!(!FileStamp::changed(&a, before) && FileStamp::is_surely(&a, before));
        std::fs::rename(&a, &kept).unwrap();
        assert!(!FileStamp::changed(&a, before), "nothing isn't another one");
        assert!(!FileStamp::is_still(&a, before) && !FileStamp::is_surely(&a, before));
        again(&a, "other", before.unwrap());
        let now = FileStamp::of(&a).unwrap();
        assert_eq!((now.len, now.modified), (5, before.unwrap().modified));
        assert!(FileStamp::changed(&a, before) && !FileStamp::is_surely(&a, before));
        // The first one is the same under its other name, and still after an edit.
        assert!(FileStamp::is_surely(&kept, before));
        std::fs::write(&kept, "edited here").unwrap();
        let edited = FileStamp::of(&kept).unwrap();
        assert!(before.unwrap().is_the_one(edited) && FileStamp::changed(&kept, before));
    }

    /// What's put into a folder doesn't make it another one, and one with the same name does.
    #[test]
    fn a_folder_is_the_same_with_other_things_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let (trip, kept) = (dir.path().join("trip"), dir.path().join("kept"));
        std::fs::create_dir(&trip).unwrap();
        let before = FileStamp::of(&trip);
        std::fs::write(trip.join("a.jpg"), "new").unwrap();
        assert!(FileStamp::is_still(&trip, before));
        std::fs::rename(&trip, &kept).unwrap();
        std::fs::create_dir(&trip).unwrap();
        assert!(FileStamp::changed(&trip, before) && FileStamp::is_still(&kept, before));
        // Nor is a file that has a folder's name.
        std::fs::remove_dir(&trip).unwrap();
        std::fs::write(&trip, "").unwrap();
        assert!(FileStamp::changed(&trip, before));
    }

    /// A drive that was away has another number when it's back. For good nothing goes by the size and the time alone, if it could say more.
    #[test]
    fn a_drive_that_came_back_is_enough_for_the_trash_but_not_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.jpg");
        std::fs::write(&a, "first").unwrap();
        let mut before = FileStamp::of(&a).unwrap();
        before.which.as_mut().unwrap().volume += 1;
        assert!(!FileStamp::changed(&a, Some(before)));
        assert!(!FileStamp::is_surely(&a, Some(before)));
        before.which = None;
        assert!(!FileStamp::changed(&a, Some(before)));
        assert!(!FileStamp::is_surely(&a, Some(before)));
    }
}
