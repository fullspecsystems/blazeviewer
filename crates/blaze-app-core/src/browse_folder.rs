//! What Browse lists (task #260): the viewer's deck, or a folder of Browse's own.
//!
//! Looking through folders mustn't touch the viewer, so a folder is read for Browse alone, on a thread that a drive may
//! keep waiting. What's in it goes by the same rules as when the viewer opens it, so the same files are there. Its
//! subfolders are listed, too, and nothing in them is read.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

use blaze_source::{FsSource, ItemSource};

use crate::app_core_impl::compare::{has_id, item_id, path_id};
use crate::browse_tiles::Facts;
use crate::scan::Shown;

/// A folder in the folder that's listed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Folder {
    pub path: PathBuf,
    pub name: String,
}

/// The folders and the files there are to show. Its *entries* are numbered through, folders first. In the viewer's deck
/// there are no folders, so there an entry has the number of its item.
#[derive(Clone)]
pub(crate) struct Listing {
    pub files: Arc<dyn ItemSource>,
    pub folders: Arc<[Folder]>,
    /// Sizes and dates of all entries, if the system said them together with the names, or somebody has asked.
    pub facts: Option<Arc<[Facts]>>,
}

impl Listing {
    pub fn of_deck(deck: &Arc<dyn ItemSource>) -> Self {
        Listing {
            files: deck.clone(),
            folders: Vec::new().into(),
            facts: None,
        }
    }

    pub fn len(&self) -> usize {
        self.folders.len() + self.files.len()
    }

    pub fn folder(&self, entry: usize) -> Option<&Folder> {
        self.folders.get(entry)
    }

    /// The number of a file among the files.
    pub fn item(&self, entry: usize) -> Option<usize> {
        entry.checked_sub(self.folders.len())
    }

    pub fn name(&self, entry: usize) -> &str {
        match self.item(entry) {
            Some(item) => self.files.name(item),
            None => &self.folders[entry].name,
        }
    }

    /// What an entry is found by in another listing. Empty when it isn't known yet.
    pub fn id(&self, entry: usize) -> String {
        match self.item(entry) {
            Some(item) => item_id(self.files.as_ref(), item),
            None => path_id(&self.folders[entry].path),
        }
    }

    pub fn has_id(&self, entry: usize, id: &str) -> bool {
        match self.item(entry) {
            Some(item) => has_id(self.files.as_ref(), item, id),
            None => path_id(&self.folders[entry].path) == id,
        }
    }

    /// The file on disk, or the folder. `None` in an archive or a library.
    pub fn path(&self, entry: usize) -> Option<&Path> {
        match self.item(entry) {
            Some(item) => self.files.path(item),
            None => Some(&self.folders[entry].path),
        }
    }

    pub fn facts_of(&self, entry: usize) -> Option<Facts> {
        self.facts.as_ref()?.get(entry).copied()
    }

    /// Where the file at `path` is, or the folder.
    pub fn entry_of(&self, path: &Path) -> Option<usize> {
        let path = path.as_os_str();
        let mut folders = self.folders.iter();
        if let Some(entry) = folders.position(|f| f.path.as_os_str() == path) {
            return Some(entry);
        }
        let is = |&i: &usize| (self.files.path(i)).is_some_and(|p| p.as_os_str() == path);
        let item = (0..self.files.len()).find(is)?;
        Some(self.folders.len() + item)
    }
}

/// Why there's nothing to show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Trouble {
    Gone,
    NotAllowed,
    Unreadable,
}

impl Trouble {
    pub fn words(self) -> &'static str {
        match self {
            Trouble::Gone => "This folder isn’t there anymore",
            Trouble::NotAllowed => "Blaze isn’t allowed to look in this folder",
            Trouble::Unreadable => "This folder can’t be read",
        }
    }
}

pub(crate) type Read = Result<Listing, Trouble>;

/// What's in `folder`, for as long as nobody says `off`. It asks its drive, so never on the app's own thread.
pub(crate) fn read(folder: &Path, shown: Shown, off: &AtomicBool) -> Read {
    // Just opening a photo library brings up the Mac's question about access to every photo.
    if blaze_source::is_photo_library(folder) {
        return Err(Trouble::Unreadable);
    }
    let entries = crate::folder_list::list(folder, off).map_err(|e| match e.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Trouble::Gone,
        ErrorKind::PermissionDenied => Trouble::NotAllowed,
        _ => Trouble::Unreadable,
    })?;
    let (mut folders, mut files, mut songs) = (Vec::new(), Vec::new(), Vec::new());
    for (entry, facts) in entries {
        if entry.is_folder() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !crate::folder_tree::hidden(&name, entry.path()) {
                let path = entry.into_path();
                folders.push((Folder { path, name }, facts));
            }
        } else if entry.is_item() {
            if crate::scan::admits_library_file(entry.path(), shown) {
                files.push((entry.into_path(), facts));
            } else if crate::scan::admits_library_file(entry.path(), Shown::ALL) {
                songs.push((entry.into_path(), facts));
            }
        }
    }
    if files.is_empty() && !shown.audio {
        // Songs are hidden, unless there's nothing else. An archive that's hidden stays hidden.
        songs.retain(|(p, _)| {
            crate::scan::admits_library_file(
                p,
                Shown {
                    audio: true,
                    ..shown
                },
            )
        });
        files = songs;
    }
    // Each name is looked at some twenty times, so nothing is copied for it.
    fn name(path: &Path) -> &std::ffi::OsStr {
        path.file_name().unwrap_or_default()
    }
    let order = |a: &Path, b: &Path| crate::scan::os_name_cmp(name(a), name(b));
    folders.sort_unstable_by(|a, b| order(&a.0.path, &b.0.path));
    files.sort_unstable_by(|a, b| order(&a.0, &b.0));
    let (paths, facts): (Vec<_>, Vec<_>) = files.into_iter().unzip();
    // The films of Live Photos go. What's left is in the same order, and keeps what's known about it.
    let all = paths.clone();
    let paths = crate::scan::dedup_companions(paths, None);
    let mut left = paths.iter().peekable();
    let stays = |(path, facts)| left.next_if(|p| **p == path).map(|_| facts);
    let of_files: Vec<_> = all.into_iter().zip(facts).filter_map(stays).collect();
    let (folders, of_folders): (Vec<_>, Vec<_>) = folders.into_iter().unzip();
    let facts: Option<Vec<Facts>> = of_folders.into_iter().chain(of_files).collect();
    Ok(Listing {
        files: Arc::new(FsSource::new(paths)),
        folders: folders.into(),
        facts: facts.map(Into::into),
    })
}

/// A folder that's being read. Dropped, nobody waits for it any more.
pub(crate) struct Reading {
    pub off: Arc<AtomicBool>,
    pub answer: Receiver<Read>,
    pub asked: Instant,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}
