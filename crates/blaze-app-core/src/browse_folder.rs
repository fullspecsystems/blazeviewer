//! What Browse lists (task #260): the viewer's deck, or a folder of Browse's own.
//!
//! Looking through folders mustn't touch the viewer, so a folder is read for Browse alone, on a thread that a drive may
//! keep waiting. What's in it goes by the same rules as when the viewer opens it, so the same files are there. Its
//! subfolders are listed, too, and nothing in them is read.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

use blaze_source::{FsSource, ItemSource};

use crate::app_core_impl::compare::{has_id, has_path_id, item_id, path_id};
use crate::browse_tiles::Facts;
use crate::media::{Counts, Media};
use crate::scan::Shown;
use crate::text_file::beside::Here;

/// A folder in the folder that's listed. On a disk, or in the archive that's open: then its path is made up, and only the browser may use it ([`packed_folder`](crate::packed_folder)).
/// That's why nobody gets a path without saying which one they mean.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Folder {
    at: PathBuf,
    pub name: String,
    packed: bool,
    /// How much is in there, for one in an archive: that's known with the names. On a disk somebody has to look ([`browse_counts`](crate::browse_counts)).
    pub count: Option<usize>,
    /// And how large all of that is together. On a disk it has to be added up ([`folder_size`](crate::folder_size)).
    pub size: Option<u64>,
}

impl Folder {
    pub fn on_a_disk(path: PathBuf, name: String) -> Self {
        Folder {
            at: path,
            name,
            packed: false,
            count: None,
            size: None,
        }
    }

    pub(crate) fn in_an_archive(
        made_up: PathBuf,
        name: String,
        count: usize,
        size: Option<u64>,
    ) -> Self {
        Folder {
            at: made_up,
            name,
            packed: true,
            count: Some(count),
            size,
        }
    }

    /// Where it is, for going there in the browser and for knowing it again. **Never for a command that touches files.**
    pub(crate) fn at(&self) -> &Path {
        &self.at
    }

    /// The folder on a disk, for everything that's done with it. `None` for one in an archive.
    pub fn on_disk(&self) -> Option<&Path> {
        (!self.packed).then_some(&self.at)
    }
}

/// The folders and the files there are to show. Its *entries* are numbered through, folders first. In the viewer's deck
/// there are no folders, so there an entry has the number of its item.
#[derive(Clone)]
pub(crate) struct Listing {
    pub files: Arc<dyn ItemSource>,
    pub folders: Arc<[Folder]>,
    /// Sizes and dates of all entries, if the system said them together with the names, or somebody has asked.
    pub facts: Option<Arc<[Facts]>>,
    /// The folder each entry is in, as an entry of this listing, when folders are open in it ([`weave`]). `None` for the
    /// whole of it: there's one level.
    pub above: Option<Arc<[Option<usize>]>>,
    /// There can be files among them that Blaze can't show ([`is_other`](Self::is_other)).
    pub others: bool,
    /// How many files are in there that aren't listed, because Blaze can't show them, or because somebody has hidden songs or archives. What the system hides doesn't
    /// count.
    pub left_out: usize,
    /// How many files of each kind are in there, whether or not they're listed. What the system hides doesn't count.
    pub here: Counts,
    /// It's mostly text, so code and data are listed by themselves.
    pub code_fits: bool,
    /// Whether that's all there is. Not for a folder that couldn't be read: nobody knows what's in there then.
    pub whole: bool,
    /// `files` once more, for a folder in the archive that's open (task #422).
    pub packed: Option<Arc<crate::packed_folder::View>>,
    /// The listed files that are only about the file beside them, such as a photo's caption. Said by whoever read the folder, with all of it in
    /// view: the photo may not be listed, and then nobody could tell from the list. `None`: nobody has said, and whoever asks goes by the names
    /// that are listed.
    pub theirs: Option<Arc<HashSet<PathBuf>>>,
}

/// What a row was when the listing was read, which is what somebody saw.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    folder: bool,
    facts: Option<Facts>,
}

impl Seen {
    /// Whether that's another one now. An edited file is still the same, but most programs that save one put a new one in its place: then the list is read again, and the
    /// next command is about that. **Asks the drive.**
    ///
    /// Some shares may not say the same number twice. So its size and time have to differ as well.
    pub fn is_another(&self, path: &Path, now: crate::file_stamp::FileStamp) -> bool {
        if self.folder != now.is_folder() {
            return true;
        }
        let Some((facts, was)) = self.facts.and_then(|f| Some((f, f.number?))) else {
            return false;
        };
        now.number().is_some_and(|n| n != was) && {
            let now = Facts::of(path);
            (now.size, now.modified) != (facts.size, facts.modified)
        }
    }
}

/// What's in each folder that has been read, by itself. The one that's listed, and those that are open in it.
pub(crate) type Parts = HashMap<PathBuf, Listing>;

impl Listing {
    fn nothing() -> Self {
        Listing {
            files: Arc::new(FsSource::new(Vec::new())),
            folders: Vec::new().into(),
            facts: Some(Vec::new().into()),
            above: None,
            others: false,
            left_out: 0,
            here: Counts::default(),
            code_fits: false,
            whole: false,
            packed: None,
            theirs: None,
        }
    }

    pub fn of_deck(deck: &Arc<dyn ItemSource>) -> Self {
        Listing {
            files: deck.clone(),
            folders: Vec::new().into(),
            facts: None,
            above: None,
            others: false,
            left_out: 0,
            here: Counts::default(),
            code_fits: false,
            whole: true,
            packed: None,
            theirs: None,
        }
    }

    /// A folder in the archive that's open.
    pub fn of_packed(
        view: crate::packed_folder::View,
        folders: Vec<Folder>,
        facts: Vec<Facts>,
        others: bool,
        left_out: usize,
    ) -> Listing {
        let view = Arc::new(view);
        Listing {
            files: view.clone(),
            folders: folders.into(),
            facts: Some(facts.into()),
            above: None,
            others,
            left_out,
            here: Counts::default(),
            code_fits: false,
            whole: true,
            packed: Some(view),
            theirs: None,
        }
    }

    /// Files from anywhere, as they are here.
    pub fn of_files(files: Vec<std::path::PathBuf>) -> Listing {
        let files: std::sync::Arc<dyn ItemSource> =
            std::sync::Arc::new(blaze_source::FsSource::new(files));
        Listing {
            others: true,
            ..Listing::of_deck(&files)
        }
    }

    /// What these were when the listing was read. Only those that are in it. For a thread: it goes through all of the listing.
    pub fn seen(&self, paths: &[PathBuf]) -> HashMap<PathBuf, Seen> {
        let wanted: std::collections::HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let entries = (0..self.len()).filter_map(|e| {
            let path = self.path_of(e).filter(|p| wanted.contains(p))?;
            let seen = Seen {
                folder: self.folder(e).is_some(),
                facts: self.facts.as_ref().and_then(|f| f.get(e).copied()),
            };
            Some((path.to_path_buf(), seen))
        });
        entries.collect()
    }

    /// Whether it's a file that's only about the one beside it, if whoever read the folder has said ([`Self::theirs`]).
    pub fn is_theirs(&self, entry: usize) -> Option<bool> {
        let theirs = self.theirs.as_ref()?;
        Some(self.path(entry).is_some_and(|path| theirs.contains(path)))
    }

    /// Whether it's a file that Blaze can't show. By its name, as for all others.
    pub fn is_other(&self, entry: usize) -> bool {
        if let Some(view) = &self.packed {
            return self.item(entry).is_some_and(|i| view.is_other(i));
        }
        self.others
            && self.item(entry).is_some_and(|i| {
                let path = self.files.path(i);
                path.is_some_and(|p| crate::video::classify_library_file(p).is_none())
            })
    }

    /// Whether it's the same as this one: the same names in the same folders, and as large and as old as they were. `None`: the names are, and nobody knows
    /// about the rest. Linux doesn't say it together with the names.
    pub fn is_like(&self, other: &Listing) -> Option<bool> {
        let names = || (0..self.len()).all(|e| self.path_of(e) == other.path_of(e));
        fn counts(l: &Listing) -> impl Iterator<Item = Option<usize>> + '_ {
            l.folders.iter().map(|f| f.count)
        }
        let same = self.len() == other.len()
            && self.folders.len() == other.folders.len()
            && self.whole == other.whole
            && self.left_out == other.left_out
            && self.above == other.above
            && names()
            && counts(self).eq(counts(other));
        match (same, &self.facts, &other.facts) {
            (false, ..) => Some(false),
            (true, Some(a), Some(b)) => Some(a == b),
            _ => None,
        }
    }

    fn path_of(&self, entry: usize) -> Option<&Path> {
        self.folder(entry)
            .map(Folder::at)
            .or_else(|| self.path(entry))
    }

    /// The open folder that an entry is in. `None` when it's in the one that's listed.
    pub fn above(&self, entry: usize) -> Option<usize> {
        *self.above.as_ref()?.get(entry)?
    }

    /// Whether an entry is in this open folder, or in one that's open in there.
    pub fn is_in(&self, entry: usize, folder: usize) -> bool {
        std::iter::successors(self.above(entry), |&e| self.above(e)).any(|e| e == folder)
    }

    /// How many open folders an entry is in.
    pub fn depth(&self, entry: usize) -> usize {
        std::iter::successors(self.above(entry), |&e| self.above(e)).count()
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

    /// What somebody reads in its row: its file's name without the folders, or which page it is.
    pub fn shown_name(&self, entry: usize) -> Cow<'_, str> {
        let page = self
            .item(entry)
            .and_then(|i| crate::pdf::page_name(self.files.as_ref(), i));
        page.map_or_else(
            || crate::browse::file_name(self.name(entry)).into(),
            Cow::Owned,
        )
    }

    /// These are the pages of one document. They have its size, and no order but their own.
    pub fn has_pages(&self) -> bool {
        self.files.page(0).is_some()
    }

    /// What an entry is found by in another listing. Empty when it isn't known yet.
    pub fn id(&self, entry: usize) -> String {
        match self.item(entry) {
            Some(item) => item_id(self.files.as_ref(), item),
            None => path_id(&self.folders[entry].at),
        }
    }

    /// Whether it's a file that others are packed in. Goes by the name alone.
    pub fn is_archive(&self, entry: usize) -> bool {
        use crate::video::{file_kind, LibraryItemKind};
        let kind = self.item(entry).map(|i| file_kind(self.files.as_ref(), i));
        matches!(kind, Some(LibraryItemKind::Archive(_)))
    }

    /// Whether there can be a small picture of it ([`crate::video::has_small_picture`]).
    pub fn has_picture(&self, entry: usize) -> bool {
        let has = |i| crate::video::has_small_picture(self.files.as_ref(), i);
        self.item(entry).is_some_and(has) && !self.is_other(entry)
    }

    /// Whether one should be made. For a ZIP that nobody has looked into, making it is how it turns out to be a karaoke song (task #418). Any other keeps its icon.
    pub fn may_have_picture(&self, entry: usize) -> bool {
        let name = self.item(entry).map_or("", |i| self.files.name(i));
        self.has_picture(entry) || self.is_archive(entry) && crate::karaoke::may_be_packed(name)
    }

    /// The same for its small picture, which is kept from one listing to the next. What's in an archive is only called by
    /// its name there, and every scanned comic has a `001.jpg`.
    pub fn tile_id(&self, entry: usize) -> String {
        let id = self.id(entry);
        let on_disk = self
            .item(entry)
            .is_none_or(|i| self.files.path(i).is_some());
        match self
            .files
            .container()
            .filter(|_| !on_disk && !id.is_empty())
        {
            Some(archive) => format!("{}\0{id}", archive.display()),
            None => id,
        }
    }

    pub fn has_id(&self, entry: usize, id: &str) -> bool {
        match self.item(entry) {
            Some(item) => has_id(self.files.as_ref(), item, id),
            None => has_path_id(&self.folders[entry].at, id),
        }
    }

    /// The file on disk, or the folder. `None` in an archive or a library, for its folders as well.
    pub fn path(&self, entry: usize) -> Option<&Path> {
        match self.item(entry) {
            Some(item) => self.files.path(item),
            None => self.folders[entry].on_disk(),
        }
    }

    pub fn facts_of(&self, entry: usize) -> Option<Facts> {
        self.facts.as_ref()?.get(entry).copied()
    }

    /// The same for a file that's probably near this entry, as the next photo is. With a hundred thousand files in a folder,
    /// going through all of them for each photo would be felt.
    pub fn entry_near(&self, path: &Path, near: usize) -> Option<usize> {
        const REACH: usize = 32;
        let is = |&entry: &usize| self.item(entry).is_some() && self.path(entry) == Some(path);
        let (from, to) = (near.saturating_sub(REACH), (near + REACH).min(self.len()));
        let beside = (near.min(to)..to)
            .chain((from..near.min(to)).rev())
            .find(is);
        beside.or_else(|| self.entry_of(path))
    }

    /// The same for a file in the open archive, by its name in there.
    pub fn packed_entry_near(&self, name: &str, near: usize) -> Option<usize> {
        const REACH: usize = 32;
        let first = self.folders.len();
        let is = |&item: &usize| self.files.name(item) == name;
        let near = near.saturating_sub(first).min(self.files.len());
        let (from, to) = (
            near.saturating_sub(REACH),
            (near + REACH).min(self.files.len()),
        );
        let item = (near..to).chain((from..near).rev()).find(is);
        let item = item.or_else(|| (0..self.files.len()).find(is))?;
        Some(first + item)
    }

    /// Where the file at `path` is, or the folder.
    pub fn entry_of(&self, path: &Path) -> Option<usize> {
        let path = path.as_os_str();
        let mut folders = self.folders.iter();
        if let Some(entry) = folders.position(|f| f.at.as_os_str() == path) {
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
    /// A card reader without a card, or a disc drive without a disc. Windows gives those a letter all the time.
    NoDisk,
    /// The server that it's on has refused, and somebody can sign in there (task #432). Only Windows opens such a path by itself.
    NotLetIn,
}

impl Trouble {
    pub fn words(self) -> &'static str {
        match self {
            Trouble::Gone => "This folder isn’t there anymore",
            Trouble::NotAllowed => "Blaze isn’t allowed to look in this folder",
            Trouble::Unreadable => "This folder can’t be read",
            Trouble::NoDisk => "There’s no card or disk in this drive",
            Trouble::NotLetIn => "The server didn’t let you in",
        }
    }
}

pub(crate) type Read = Result<Listing, Trouble>;

/// What a drive's answer means. The numbers are Windows': "not ready" and "no media in drive".
pub(crate) fn why(e: &std::io::Error, windows: bool) -> Trouble {
    match (e.raw_os_error(), e.kind()) {
        (Some(21 | 1112), _) if windows => Trouble::NoDisk,
        (_, ErrorKind::NotFound | ErrorKind::NotADirectory) => Trouble::Gone,
        (_, ErrorKind::PermissionDenied) => Trouble::NotAllowed,
        _ => Trouble::Unreadable,
    }
}

/// Whether it's the server that has refused, and not only this folder: `\\attic\photos\private` isn't for everybody whom the server lets in. `lists`: whether a
/// folder can be listed. It's asked for the share itself, and only after the refusal.
pub(crate) fn server_refused(
    folder: &Path,
    e: &std::io::Error,
    lists: impl Fn(&Path) -> bool,
) -> bool {
    use crate::network_place::{Place, Refused};
    /// Somebody is signed in, or the server lets everybody in, and this one thing isn't theirs.
    const ACCESS_DENIED: i32 = 5;
    let Some(code) = e.raw_os_error() else {
        return false;
    };
    let refused = u32::try_from(code).ok().and_then(Refused::of_windows);
    if refused != Some(Refused::NotLetIn) {
        return false;
    }
    let Some(place) = Place::of_windows_path(&folder.to_string_lossy()) else {
        return false;
    };
    let share = Path::new(&place.share_for_windows()).to_path_buf();
    code != ACCESS_DENIED || place.inside().is_empty() || !lists(&share)
}

/// How many rows `folder` would have, for the number beside it in the list of the folder above. Nobody has opened it, so it's listed and
/// no file in it is opened or asked about: what a name doesn't say counts as what's known of the file, and as nothing if nothing is. A real
/// listing looks into every `.bin` and `.adf`, and a folder can have thousands.
pub(crate) fn count(folder: &Path, shown: Shown, off: &AtomicBool) -> Option<usize> {
    read_as(folder, shown, off, false)
        .ok()
        .map(|listing| listing.len())
}

/// What's in `folder`, for as long as nobody says `off`. It asks its drive, so never on the app's own thread.
pub(crate) fn read(folder: &Path, shown: Shown, off: &AtomicBool) -> Read {
    read_as(folder, shown, off, true)
}

/// `looks`: files whose names don't say what they are are looked into. Without, only the folder itself is read.
fn read_as(folder: &Path, shown: Shown, off: &AtomicBool, looks: bool) -> Read {
    // Just opening a photo library brings up the Mac's question about access to every photo.
    if blaze_source::is_photo_library(folder) {
        return Err(Trouble::Unreadable);
    }
    // The Recycle Bin is Windows' to show, even when somebody types its path: it lists as empty (JD, 2026-12-31).
    let entries = match crate::folder_tree::is_recycle_bin(folder) {
        true => Vec::new(),
        false => crate::folder_list::list(folder, off).map_err(|e| {
            let lists = |share: &Path| std::fs::read_dir(share).is_ok();
            match cfg!(windows) && server_refused(folder, &e, lists) {
                true => Trouble::NotLetIn,
                false => why(&e, cfg!(windows)),
            }
        })?,
    };
    let mut entries = entries;
    if looks {
        let off = || off.load(std::sync::atomic::Ordering::Relaxed);
        crate::walk::look_again(&mut entries, |(entry, _)| entry, &off);
    }
    crate::walk::place_texts(&mut entries, |(entry, _)| entry);
    let lets_in = match looks {
        true => crate::scan::lets_in_here,
        false => crate::scan::lets_in_as_known,
    };
    let (mut folders, mut files, mut songs) = (Vec::new(), Vec::new(), Vec::new());
    let mut theirs = HashSet::new();
    let mut left_out = 0;
    let (mut here, mut code_fits) = (Counts::default(), false);
    // A Live Photo's film is its photo's and has no row of its own, so it isn't one of the videos that the menu of kinds counts: whoever
    // picks Videos gets as many rows. Said by everything in the folder, before anything is left out: the film isn't a video either while
    // videos aren't listed, and the photo is its photo while photos aren't.
    let film = crate::video::is_companion_candidate;
    let films = !shown.others && entries.iter().any(|(e, _)| e.is_item() && film(e.path()));
    let photos: HashSet<(PathBuf, String)> = match films {
        true => {
            let photos = entries.iter().map(|(e, _)| e.path());
            let photos = photos.filter(|p| crate::video::is_photo(p));
            photos.filter_map(crate::video::companion_key).collect()
        }
        false => HashSet::new(),
    };
    let is_its_photos = |path: &Path| {
        let key = crate::video::companion_key(path).filter(|_| films && film(path));
        key.is_some_and(|key| photos.contains(&key))
    };
    for (entry, facts) in entries {
        if entry.is_folder() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !crate::folder_tree::hidden(&name, entry.path()) {
                let path = entry.into_path();
                folders.push((Folder::on_a_disk(path, name), facts));
            }
        } else if entry.is_item() {
            if !entry.is_hidden() && !is_its_photos(entry.path()) {
                here[crate::scan::media_here(&entry) as usize] += 1;
            }
            code_fits |= entry.here() == Here::Fits;
            if lets_in(&entry, shown) {
                files.push((entry.into_path(), facts));
            } else if entry.here() != Here::Sidecar
                && crate::scan::admits_library_file(entry.path(), Shown::ALL)
            {
                left_out += usize::from(!entry.is_hidden());
                songs.push((entry.into_path(), facts));
            } else if entry.is_file() && !entry.is_hidden() {
                let its = entry.here() == Here::Sidecar;
                match shown.others {
                    true => {
                        let path = entry.into_path();
                        if its {
                            theirs.insert(path.clone());
                        }
                        files.push((path, facts));
                    }
                    false => left_out += 1,
                }
            }
        }
    }
    if files.is_empty() && !shown.has(Media::Audio) {
        // Songs are hidden, unless there's nothing else. An archive that's hidden stays hidden.
        songs.retain(|(p, _)| crate::scan::is_audio(p));
        left_out = left_out.saturating_sub(songs.len());
        files = songs;
    }
    // Each name is looked at some twenty times, so nothing is copied for it.
    fn name(path: &Path) -> &std::ffi::OsStr {
        path.file_name().unwrap_or_default()
    }
    let order = |a: &Path, b: &Path| crate::scan::os_name_cmp(name(a), name(b));
    folders.sort_unstable_by(|a, b| order(&a.0.at, &b.0.at));
    files.sort_unstable_by(|a, b| order(&a.0, &b.0));
    let (paths, facts): (Vec<_>, Vec<_>) = files.into_iter().unzip();
    // The films of Live Photos go, unless somebody wants all files. What's left is in the same order, and keeps what's known about it.
    let all = paths.clone();
    let paths = match shown.others {
        true => paths,
        false => crate::scan::dedup_companions(paths, None),
    };
    let mut left = paths.iter().peekable();
    let stays = |(path, facts)| left.next_if(|p| **p == path).map(|_| facts);
    let of_files: Vec<_> = all.into_iter().zip(facts).filter_map(stays).collect();
    let (folders, of_folders): (Vec<_>, Vec<_>) = folders.into_iter().unzip();
    let facts: Option<Vec<Facts>> = of_folders.into_iter().chain(of_files).collect();
    Ok(Listing {
        files: Arc::new(FsSource::new(paths)),
        folders: folders.into(),
        facts: facts.map(Into::into),
        above: None,
        others: shown.others,
        left_out,
        here,
        code_fits,
        whole: true,
        packed: None,
        theirs: Some(Arc::new(theirs)),
    })
}

/// Those of them that aren't in another one of them.
pub(crate) fn first_level(together: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    let all: HashSet<&Path> = together.iter().map(PathBuf::as_path).collect();
    let inside = move |p: &&PathBuf| p.ancestors().skip(1).any(|a| all.contains(a));
    together.iter().filter(move |p| !inside(p))
}

/// The folders that are open when somebody comes to these: all of them, and for one that's in another one also those in between, or it would have no row.
pub(crate) fn all_open(together: &[PathBuf]) -> BTreeSet<PathBuf> {
    let first: HashSet<&Path> = first_level(together).map(PathBuf::as_path).collect();
    let mut open: BTreeSet<PathBuf> = together.iter().cloned().collect();
    for path in together.iter().filter(|p| !first.contains(p.as_path())) {
        let between = path.ancestors().skip(1);
        open.extend(
            between
                .take_while(|a| !first.contains(a))
                .map(Path::to_path_buf),
        );
    }
    open
}

/// The folders that these are in, each once. Whether one of these goes or comes back is known there.
pub(crate) fn around(together: &[PathBuf]) -> BTreeSet<&Path> {
    let parents = first_level(together).filter_map(|p| p.parent());
    parents.filter(|p| !p.as_os_str().is_empty()).collect()
}

/// Folders, and files among them, that somebody views together: the rows on the first level. One that's gone has none, and one that's in another one has its row in
/// there. **Asks their drives.**
pub(crate) fn read_together(together: &[PathBuf]) -> Read {
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for path in first_level(together) {
        match std::fs::metadata(path) {
            Ok(about) if about.is_dir() => {
                let name = crate::fs_tree::display_name(path);
                folders.push(Folder::on_a_disk(path.clone(), name));
            }
            Ok(_) => files.push(path.clone()),
            Err(_) => {}
        }
    }
    if folders.is_empty() && files.is_empty() {
        return Err(Trouble::Gone);
    }
    let paths = folders.iter().map(|f| &f.at).chain(&files);
    let facts: Vec<Facts> = paths.map(|p| Facts::of(p)).collect();
    Ok(Listing {
        files: Arc::new(FsSource::new(files)),
        folders: folders.into(),
        facts: Some(facts.into()),
        above: None,
        others: false,
        left_out: 0,
        here: Counts::default(),
        code_fits: false,
        whole: true,
        packed: None,
        theirs: None,
    })
}

/// Read `folder` and those of the `open` ones that can be seen in it, apart from what's in `parts` already. What nobody
/// needs any more leaves `parts`. An open folder that can't be read is empty.
pub(crate) fn read_with(
    folder: &Path,
    open: &BTreeSet<PathBuf>,
    parts: &mut Parts,
    read: impl Fn(&Path) -> Read,
) -> Read {
    let mut had = std::mem::take(parts);
    let top = match had.remove(folder) {
        Some(top) => top,
        None => read(folder)?,
    };
    // A folder that's open in a folder that's closed waits until that's opened.
    let mut seen = vec![folder.to_path_buf()];
    parts.insert(folder.to_path_buf(), top.clone());
    let mut at = 0;
    while let Some(part) = seen.get(at).and_then(|f| parts.get(f)) {
        let inside: Vec<PathBuf> = part.folders.iter().map(|f| f.at.clone()).collect();
        for path in inside.into_iter().filter(|p| open.contains(p)) {
            let part = had.remove(&path).or_else(|| read(&path).ok());
            parts.insert(path.clone(), part.unwrap_or_else(Listing::nothing));
            seen.push(path);
        }
        at += 1;
    }
    Ok(match seen.len() {
        1 => top,
        _ => weave(&seen, parts),
    })
}

/// One listing of several folders: `order` begins with the one that's listed, and every other one comes after the one it's
/// in. The rows bring them into the order people see.
fn weave(order: &[PathBuf], parts: &Parts) -> Listing {
    let parts: Vec<&Listing> = order.iter().filter_map(|f| parts.get(f)).collect();
    let folders: Vec<Folder> = parts
        .iter()
        .flat_map(|p| p.folders.iter().cloned())
        .collect();
    let number: HashMap<&Path, usize> = (folders.iter().enumerate())
        .map(|(i, f)| (f.at(), i))
        .collect();
    let of = |folder: &PathBuf| number.get(folder.as_path()).copied();
    let (mut above, mut files) = (Vec::new(), Vec::new());
    for (folder, part) in order.iter().zip(&parts) {
        above.extend(std::iter::repeat_n(of(folder), part.folders.len()));
    }
    for (folder, part) in order.iter().zip(&parts) {
        let all = (0..part.files.len()).filter_map(|i| part.files.path(i));
        files.extend(all.map(Path::to_path_buf));
        above.extend(std::iter::repeat_n(of(folder), part.files.len()));
    }
    // All of them are in the same archive, or none is.
    let views = parts.iter().filter_map(|p| p.packed.as_deref());
    let packed = crate::packed_folder::View::woven(views).map(Arc::new);
    let facts: Option<Vec<&[Facts]>> = parts.iter().map(|p| p.facts.as_deref()).collect();
    let facts = facts.map(|facts| {
        let split = || {
            facts
                .iter()
                .zip(&parts)
                .map(|(f, p)| f.split_at(p.folders.len()))
        };
        let of_folders = split().flat_map(|(folders, _)| folders);
        of_folders
            .chain(split().flat_map(|(_, files)| files))
            .copied()
            .collect()
    });
    // Every folder that's open in the list was read by itself, and said it for its own files.
    let said: Vec<_> = parts.iter().filter_map(|p| p.theirs.as_ref()).collect();
    let theirs = (said.len() == parts.len() && !said.is_empty()).then(|| {
        let all = said.iter().flat_map(|theirs| theirs.iter().cloned());
        Arc::new(all.collect::<HashSet<PathBuf>>())
    });
    Listing {
        files: match &packed {
            Some(view) => view.clone(),
            None => Arc::new(FsSource::new(files)),
        },
        folders: folders.into(),
        facts,
        above: Some(above.into()),
        others: parts.iter().any(|p| p.others),
        left_out: parts.first().map_or(0, |p| p.left_out),
        // Each open folder has its own, and the menu is about the one that's listed.
        here: parts.first().map_or_else(Default::default, |p| p.here),
        code_fits: parts.first().is_some_and(|p| p.code_fits),
        whole: true,
        packed,
        theirs,
    }
}

/// A folder that's being read. Dropped, nobody waits for it any more.
pub(crate) struct Reading {
    pub off: Arc<AtomicBool>,
    pub answer: Receiver<(Read, Parts)>,
    pub asked: Instant,
    /// A folder was opened or closed in the list, so its row is another one, also when there's nothing in it.
    pub unfolds: bool,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu of kinds says how many of each are in the folder, and whoever picks one gets as many rows. A Live Photo's film
    /// has no row of its own: it's its photo's. It was counted all the same, before it was taken out, so the menu offered
    /// "Videos 1" and showing only videos showed none (the second look at the repairs, 2027-01-01).
    #[test]
    fn a_live_photos_film_isnt_counted_as_a_video() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["p.jpg", "p.mov", "film.mov", "q.jpg"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        let off = AtomicBool::new(false);
        let listing = read(dir.path(), Shown::ALL, &off).ok().unwrap();
        let names: Vec<&str> = (0..listing.len()).map(|e| listing.name(e)).collect();
        assert_eq!(names, ["film.mov", "p.jpg", "q.jpg"]);
        assert_eq!(listing.here[Media::Video as usize], 1);
        assert_eq!(listing.here[Media::Photo as usize], 2);
        // The same while videos aren't listed: the menu says how many there'd be, and that's one.
        let without_videos = Shown {
            kinds: crate::media::Types::ALL.with(Media::Video, false),
            ..Shown::ALL
        };
        let hidden = read(dir.path(), without_videos, &off).ok().unwrap();
        assert_eq!(hidden.len(), 2);
        assert_eq!(hidden.here[Media::Video as usize], 1);
        // With all files listed, the film has a row, and is one of them.
        let with_others = Shown {
            others: true,
            ..Shown::ALL
        };
        let all = read(dir.path(), with_others, &off).ok().unwrap();
        assert_eq!(all.len(), 4);
        assert_eq!(all.here[Media::Video as usize], 2);
    }
}
