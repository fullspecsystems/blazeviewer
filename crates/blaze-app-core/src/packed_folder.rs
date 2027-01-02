//! The folders of an open archive, for the browser (task #422). An archive only has names such as `Trip/Rome/a.jpg`. Here they become folders that look like those on a disk: each has a
//! made-up path, the archive's own with the folder's after it, and a [`Listing`] of what's directly in it.
//!
//! Nothing is read for that. **A made-up path is for the browser alone.** The files in here have none ([`ItemSource::path`] is `None`), and that's what keeps every command that changes files
//! away from them.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Weak};
use std::time::Instant;

use blaze_source::{ItemSource, Listed, OpenProgress, ScopedSource};

use crate::browse_folder::{Folder, Listing};
use crate::browse_tiles::Facts;
use crate::readers::{Place, Readers};

/// An open archive with all its names.
#[derive(Clone)]
pub(crate) struct Packed {
    /// Where the archive is.
    pub at: PathBuf,
    /// What the viewer has of it, which is what Blaze can show.
    pub whole: Arc<dyn ItemSource>,
    /// The table of contents, for the files that aren't in `whole`. Empty as long as nobody has read it.
    pub contents: Arc<[Listed]>,
    /// The names that the viewer has left aside for now ([`ItemSource::with_those_aside`]). Whoever opens one of them gets it.
    pub aside: Arc<HashSet<String>>,
}

/// The table of contents of the archive that's open, for as long as somebody looks into it. The archive's own item source only has what Blaze can show, so the names of the
/// others are read once more, on a worker: on a slow share that can take a while, and the list doesn't wait for it.
pub(crate) struct Names {
    /// The open archive that they're about.
    of: Weak<dyn ItemSource>,
    pub files: Arc<[Listed]>,
    pub aside: Arc<HashSet<String>>,
    looking: Option<Receiver<Vec<Listed>>>,
    asked: Instant,
    progress: Arc<OpenProgress>,
    off: Arc<AtomicBool>,
}

impl Names {
    /// Begin to read them. An archive without a table of contents, such as a compressed tar, has no more to say than what's shown.
    pub fn read(archive: &Packed, readers: &Readers, now: Instant) -> Names {
        let (tell, answer) = std::sync::mpsc::channel();
        let progress = Arc::new(OpenProgress::new());
        let off = Arc::<AtomicBool>::default();
        let kind = blaze_source::archive_kind(&archive.at).filter(|k| k.has_contents());
        if let Some(kind) = kind {
            let (at, theirs) = (archive.at.clone(), progress.clone());
            let whole = archive.whole.clone();
            readers.run(Place::to_list(&archive.at), off.clone(), move || {
                // Whoever has opened it has seen its names, so there's nothing to say when they can't be read now.
                let shows = &crate::scan::is_supported_archive_entry;
                let files = blaze_source::contents(&at, kind, shows, &theirs).unwrap_or_default();
                // Another program can have put another archive in its place. Then the list would have some of both (Fabio, 2026-12-31).
                let same = {
                    let names: HashSet<&str> = files.iter().map(|f| f.name.as_str()).collect();
                    (0..whole.len()).all(|i| names.contains(whole.name(i)))
                };
                _ = tell.send(if same { files } else { Vec::new() });
            });
        }
        Names {
            aside: Arc::new(left_aside(&archive.whole)),
            of: Arc::downgrade(&archive.whole),
            files: Arc::new([]),
            looking: kind.map(|_| answer),
            asked: now,
            progress,
            off,
        }
    }

    pub fn are_of(&self, archive: &Packed) -> bool {
        std::ptr::addr_eq(self.of.as_ptr(), Arc::as_ptr(&archive.whole))
    }

    /// Take them in. Whether there's something new.
    pub fn poll(&mut self) -> bool {
        let Some(answer) = &self.looking else {
            return false;
        };
        match answer.try_recv() {
            Err(TryRecvError::Empty) => return false,
            files => self.files = files.unwrap_or_default().into(),
        }
        self.looking = None;
        !self.files.is_empty()
    }

    /// Since when somebody has been looking for them, if they are.
    pub fn coming_since(&self) -> Option<Instant> {
        self.looking.as_ref().map(|_| self.asked)
    }
}

impl Drop for Names {
    fn drop(&mut self) {
        self.progress.request_cancel();
        self.off.store(true, Ordering::Relaxed);
    }
}

/// See [`Packed::aside`].
pub(crate) fn left_aside(whole: &Arc<dyn ItemSource>) -> HashSet<String> {
    let Some(all) = whole.with_those_aside() else {
        return HashSet::new();
    };
    let here: HashSet<&str> = (0..whole.len()).map(|i| whole.name(i)).collect();
    let names = (0..all.len()).map(|i| all.name(i));
    names
        .filter(|n| !here.contains(n))
        .map(String::from)
        .collect()
}

/// One file of a [`View`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum File {
    /// The number it has in the open archive.
    Shown(usize),
    /// Its number in the table of contents. Blaze can't show it.
    Other(usize),
}

/// Some of an archive's files, from one folder or from several, in the order of the list.
pub(crate) struct View {
    of: Packed,
    files: Vec<File>,
    /// The same without the others, which can answer for them. `Err`: it's one of the others.
    inner: ScopedSource,
    place: Vec<Result<usize, usize>>,
}

impl View {
    fn new(of: Packed, files: Vec<File>) -> Self {
        let mut index = Vec::new();
        let place = files.iter().map(|f| match f {
            File::Shown(i) => {
                index.push(*i);
                Ok(index.len() - 1)
            }
            File::Other(i) => Err(*i),
        });
        let place = place.collect();
        View {
            inner: ScopedSource::of(of.whole.clone(), index),
            of,
            files,
            place,
        }
    }

    /// Those of several folders after each other.
    pub fn woven<'a>(views: impl Iterator<Item = &'a View>) -> Option<View> {
        let mut views = views.peekable();
        let of = views.peek()?.of.clone();
        let files = views.flat_map(|v| v.files.iter().cloned()).collect();
        Some(View::new(of, files))
    }

    /// Whether Blaze can't show it.
    pub fn is_other(&self, item: usize) -> bool {
        let Some(&Err(number)) = self.place.get(item) else {
            return false;
        };
        let name = self.of.contents.get(number).map(|f| f.name.as_str());
        !name.is_some_and(|n| self.of.aside.contains(n))
    }

    /// The number a file has in `deck`, which is the open archive or a folder of it.
    pub fn number_in(&self, deck: &Arc<dyn ItemSource>, item: usize) -> Option<usize> {
        let &File::Shown(number) = self.files.get(item)? else {
            return None;
        };
        if Arc::ptr_eq(deck, &self.of.whole) {
            return Some(number);
        }
        let name = self.of.whole.name(number);
        (0..deck.len()).find(|&i| deck.name(i) == name)
    }

    fn shown(&self, item: usize) -> io::Result<usize> {
        match self.place.get(item) {
            Some(Ok(i)) => Ok(*i),
            Some(Err(_)) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a file in an archive that Blaze can't show",
            )),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

/// Only what small pictures and rows ask for. It isn't a deck, and nobody plays from it.
impl ItemSource for View {
    fn len(&self) -> usize {
        self.files.len()
    }

    fn name(&self, i: usize) -> &str {
        match self.place.get(i) {
            Some(Ok(i)) => self.inner.name(*i),
            Some(Err(i)) => self.of.contents[*i].name.as_str(),
            None => "",
        }
    }

    fn container(&self) -> Option<&Path> {
        self.of.whole.container()
    }

    fn document_passwords(
        &self,
    ) -> Option<&std::sync::OnceLock<Arc<dyn blaze_source::DocumentPasswords>>> {
        self.inner.document_passwords()
    }

    fn decode_name(&self, i: usize) -> Option<String> {
        self.inner.decode_name(self.shown(i).ok()?)
    }

    fn size_hint(&self, i: usize) -> Option<u64> {
        match self.place.get(i)? {
            Ok(i) => self.inner.size_hint(*i),
            Err(i) => Some(self.of.contents[*i].size),
        }
    }

    fn in_ram(&self, i: usize) -> bool {
        self.shown(i).is_ok_and(|i| self.inner.in_ram(i))
    }

    fn random_access(&self) -> bool {
        self.inner.random_access()
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.inner.bytes(self.shown(i)?)
    }

    fn bytes_prefix(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        self.inner.bytes_prefix(self.shown(i)?, max)
    }

    fn shared_bytes(&self, i: usize) -> io::Result<Arc<Vec<u8>>> {
        self.inner.shared_bytes(self.shown(i)?)
    }

    fn sibling_names(&self, i: usize) -> Vec<String> {
        let shown = self.shown(i);
        shown.map_or(Vec::new(), |i| self.inner.sibling_names(i))
    }

    fn sibling_bytes(&self, i: usize, name: &str, most: u64) -> io::Result<Vec<u8>> {
        self.inner.sibling_bytes(self.shown(i)?, name, most)
    }

    fn sibling_start(&self, i: usize, name: &str, first: usize, most: u64) -> io::Result<Vec<u8>> {
        let i = self.shown(i)?;
        self.inner.sibling_start(i, name, first, most)
    }
}

/// The folders and the file that a name in an archive goes through. Without `.` and `..`, which a name can have as well: `a/./b.jpg` would be a folder that's in itself, and a
/// property test went round in it without end. Such a file is listed where the rest of its name says.
fn parts(name: &str) -> impl Iterator<Item = &str> {
    name.split('/').filter(|p| !matches!(*p, "" | "." | ".."))
}

/// What a colon and a backslash are in a made-up path. **An archive can have a folder called `C:`**, and Windows joins that to a path by starting anew from the drive: the
/// browser stood in a real folder there, and New Folder made a real one (Armin, 2026-12-31). These are the signs that Windows itself uses for them on drives that allow such names.
const STAND_INS: [(char, char); 2] = [(':', '\u{F03A}'), ('\\', '\u{F05C}')];
/// A folder can also really have one of these signs in its name: Linux in Windows writes them there. This one goes before such a sign, so that no two names are the same path.
const ITSELF: char = '\u{F07F}';

fn is_a_sign(c: char) -> bool {
    c == ITSELF || STAND_INS.iter().any(|s| s.1 == c)
}

/// A folder's name as one plain part of a path, on every system.
fn as_part(name: &str) -> String {
    let mut part = String::with_capacity(name.len());
    for c in name.chars() {
        if is_a_sign(c) {
            part.push(ITSELF);
        }
        part.push(STAND_INS.iter().find(|s| s.0 == c).map_or(c, |s| s.1));
    }
    part
}

/// And back again: what the folder is called.
fn as_name(part: &str) -> String {
    let mut name = String::with_capacity(part.len());
    let mut signs = part.chars();
    while let Some(c) = signs.next() {
        name.push(match c {
            ITSELF => signs.next().unwrap_or(c),
            c => STAND_INS.iter().find(|s| s.1 == c).map_or(c, |s| s.0),
        });
    }
    name
}

/// What to call the folder with this made-up path, for a title or a step of the address bar.
pub(crate) fn shown_name(folder: &Path) -> String {
    as_name(&crate::fs_tree::display_name(folder))
}

/// A path as somebody reads it: with the real names of an archive's folders. A folder on a disk that has one of the stand-ins in its own name keeps it.
pub fn shown_path(path: &Path) -> String {
    let text = path.display().to_string();
    if !text.contains(is_a_sign) {
        return text;
    }
    let is_archive = |p: &&Path| blaze_source::archive_kind(p).is_some();
    let archive = path.ancestors().filter(is_archive).last();
    let own = archive.map_or(text.len(), |a| a.display().to_string().len());
    let (own, inside) = text.split_at_checked(own).unwrap_or((&text, ""));
    own.to_string() + &as_name(inside)
}

/// What a folder in an archive has in it.
#[derive(Default)]
struct Inside<'a> {
    /// Right in it, and as many as would be listed.
    files: usize,
    folders: HashSet<&'a str>,
    /// Of everything in there, however deep, and listed or not.
    bytes: u64,
    /// A compressed tar doesn't say it.
    some_unknown: bool,
}

impl Packed {
    /// The folders in the archive that a made-up path stands for. None of them for the archive itself, and `None` for a path that isn't in it.
    fn inside(&self, folder: &Path) -> Option<Vec<String>> {
        let inside = folder.strip_prefix(&self.at).ok()?.components();
        inside
            .map(|part| Some(as_name(part.as_os_str().to_str()?)))
            .collect()
    }

    /// The name in the archive that a folder with this made-up path has, as [`ArchiveScope`](crate::ArchiveScope) wants it. Empty for the whole archive.
    pub fn name_of(&self, folder: &Path) -> Option<String> {
        Some(self.inside(folder)?.join("/"))
    }

    /// The made-up path of a file or a folder that has this name in the archive.
    pub fn path_of(&self, name: &str) -> PathBuf {
        let mut path = self.at.clone();
        path.extend(parts(name).map(as_part));
        path
    }

    /// The path of a folder in here as somebody reads and types it, with the real names.
    pub fn text_of(&self, folder: &Path) -> Option<String> {
        let mut text = self.at.display().to_string();
        for name in self.inside(folder)? {
            text.push(std::path::MAIN_SEPARATOR);
            text.push_str(&name);
        }
        Some(text)
    }

    /// The folder that a typed text means, if it begins with the path of this archive. **The rest are names, and no path is made of them first:** Windows would begin anew at a `C:`,
    /// and somebody who typed that stood on the real drive (Armin, 2026-12-31). Whether there is such a folder is another question ([`list`](Self::list)).
    pub fn typed(&self, text: &str) -> Option<PathBuf> {
        let text = text.trim().trim_matches('"');
        let is_slash = std::path::is_separator;
        let same = |a: char, b: char| {
            let folded = || cfg!(windows) && a.to_lowercase().eq(b.to_lowercase());
            a == b || is_slash(a) && is_slash(b) || folded()
        };
        let mut rest = text.chars();
        let own = self.at.to_str()?.chars();
        if !own
            .into_iter()
            .all(|c| rest.next().is_some_and(|r| same(c, r)))
        {
            return None;
        }
        let rest = rest.as_str();
        if !(rest.is_empty() || rest.starts_with(is_slash)) {
            return None; // another file, whose name only begins like that
        }
        let mut names: Vec<&str> = Vec::new();
        for name in rest.split(is_slash) {
            match name {
                "" | "." => {}
                // Out of the archive is no place in it.
                ".." => _ = names.pop()?,
                name => names.push(name),
            }
        }
        // In other capitals it's the same folder, as on most disks, unless there are two of them.
        let folder = |at: PathBuf, name: &str| {
            let there = self.folders_in(&at);
            let wanted = name.to_lowercase();
            let exact = there.iter().any(|n| n == name);
            let other = there.iter().find(|n| !exact && n.to_lowercase() == wanted);
            self.child(&at, other.map_or(name, String::as_str))
        };
        Some(names.into_iter().fold(self.at.clone(), folder))
    }

    /// The folder with this name in another one.
    pub fn child(&self, folder: &Path, name: &str) -> PathBuf {
        folder.join(as_part(name))
    }

    /// What the folders in there are called. It's asked with every letter that somebody types, so it makes no list of the files.
    pub fn folders_in(&self, folder: &Path) -> Vec<String> {
        let Some(inside) = self.inside(folder) else {
            return Vec::new();
        };
        let shown = (0..self.whole.len()).map(|i| self.whole.name(i));
        let all = shown.chain(self.contents.iter().map(|f| f.name.as_str()));
        let mut found = std::collections::BTreeSet::new();
        for name in all {
            let mut parts = parts(name);
            if inside.iter().all(|folder| parts.next() == Some(folder)) {
                if let (Some(folder), Some(_)) = (parts.next(), parts.next()) {
                    found.insert(folder);
                }
            }
        }
        found.into_iter().map(str::to_string).collect()
    }

    /// What's directly in `folder`, folders first and by name, as in a folder on a disk. `others`: with the files that Blaze can't show. `None` when the archive has no such folder.
    pub fn list(&self, folder: &Path, others: bool) -> Option<Listing> {
        let inside = self.inside(folder)?;
        let mut folders: BTreeMap<&str, Inside> = BTreeMap::new();
        let mut files: Vec<(&str, File)> = Vec::new();
        let mut left_out = 0;
        let mut there = inside.is_empty();
        let names = (0..self.whole.len()).map(|i| (self.whole.name(i), File::Shown(i)));
        let shown: HashSet<&str> = (0..self.whole.len()).map(|i| self.whole.name(i)).collect();
        let rest = self.contents.iter().enumerate();
        let rest = rest.filter(|(_, f)| !shown.contains(f.name.as_str()));
        let rest = rest.map(|(i, f)| (f.name.as_str(), File::Other(i)));
        for (name, file) in names.chain(rest) {
            let mut parts = parts(name);
            if !inside.iter().all(|folder| parts.next() == Some(folder)) {
                continue;
            }
            let Some(name) = parts.next() else {
                continue;
            };
            there = true;
            let hidden = !others && matches!(file, File::Other(_));
            match parts.next() {
                // A folder with nothing to show in it is there all the same, as on a disk.
                Some(second) => {
                    let folder = folders.entry(name).or_default();
                    let size = match file {
                        File::Shown(i) => self.whole.size_hint(i),
                        File::Other(i) => Some(self.contents[i].size),
                    };
                    match size {
                        Some(size) => folder.bytes = folder.bytes.saturating_add(size),
                        None => folder.some_unknown = true,
                    }
                    match parts.next() {
                        Some(_) => _ = folder.folders.insert(second),
                        None => folder.files += usize::from(!hidden),
                    }
                }
                None if hidden => left_out += 1,
                None => files.push((name, file)),
            }
        }
        if !there {
            return None;
        }
        let mut folders: Vec<(&str, Inside)> = folders.into_iter().collect();
        folders.sort_by(|a, b| blaze_source::order::name_cmp(a.0, b.0));
        files.sort_by(|a, b| blaze_source::order::name_cmp(a.0, b.0));
        let folders: Vec<Folder> = folders
            .into_iter()
            .map(|(name, inside)| {
                let count = inside.files + inside.folders.len();
                let size = (!inside.some_unknown).then_some(inside.bytes);
                Folder::in_an_archive(folder.join(as_part(name)), name.into(), count, size)
            })
            .collect();
        let view = View::new(self.clone(), files.into_iter().map(|f| f.1).collect());
        let sizes = (0..view.len()).map(|i| Facts {
            size: view.size_hint(i),
            ..Default::default()
        });
        let facts: Vec<Facts> = std::iter::repeat_n(Facts::default(), folders.len())
            .chain(sizes)
            .collect();
        Some(Listing::of_packed(view, folders, facts, others, left_out))
    }
}

#[cfg(test)]
#[path = "packed_folder_tests.rs"]
mod tests;
