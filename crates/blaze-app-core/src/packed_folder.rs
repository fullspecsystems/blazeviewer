//! The folders of an open archive, for the browser (task #422). An archive only has names such as `Trip/Rome/a.jpg`. Here they become folders that look like those on a disk: each has a
//! made-up path, the archive's own with the folder's after it, and a [`Listing`] of what's directly in it.
//!
//! Nothing is read for that. **A made-up path is for the browser alone.** The files in here have none ([`ItemSource::path`] is `None`), and that's what keeps every command that changes files
//! away from them.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blaze_source::{ItemSource, Listed, ScopedSource};

use crate::browse_folder::{Folder, Listing};
use crate::browse_tiles::Facts;

/// An open archive with all its names.
#[derive(Clone)]
pub(crate) struct Packed {
    /// Where the archive is.
    pub at: PathBuf,
    /// What the viewer has of it, which is what Blaze can show.
    pub whole: Arc<dyn ItemSource>,
    /// The table of contents, for the files that aren't in `whole`. Empty as long as nobody has read it.
    pub contents: Arc<[Listed]>,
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
        matches!(self.place.get(item), Some(Err(_)))
    }

    /// The number a file has in the open archive.
    #[cfg(test)]
    fn number(&self, item: usize) -> Option<usize> {
        match self.files.get(item)? {
            File::Shown(i) => Some(*i),
            File::Other(_) => None,
        }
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

impl Packed {
    /// The folders in the archive that a made-up path stands for. None of them for the archive itself, and `None` for a path that isn't in it.
    fn inside<'a>(&self, folder: &'a Path) -> Option<Vec<&'a str>> {
        let inside = folder.strip_prefix(&self.at).ok()?.components();
        inside.map(|part| part.as_os_str().to_str()).collect()
    }

    /// The made-up path of a file or a folder that has this name in the archive.
    pub fn path_of(&self, name: &str) -> PathBuf {
        let mut path = self.at.clone();
        path.extend(parts(name));
        path
    }

    /// What's directly in `folder`, folders first and by name, as in a folder on a disk. `others`: with the files that Blaze can't show. `None` when the archive has no such folder.
    pub fn list(&self, folder: &Path, others: bool) -> Option<Listing> {
        let inside = self.inside(folder)?;
        let mut folders: BTreeMap<&str, ()> = BTreeMap::new();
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
            if !inside.iter().all(|&folder| parts.next() == Some(folder)) {
                continue;
            }
            let Some(name) = parts.next() else {
                continue;
            };
            there = true;
            let hidden = !others && matches!(file, File::Other(_));
            match parts.next() {
                // A folder with nothing to show in it is there all the same, as on a disk.
                Some(_) => _ = folders.insert(name, ()),
                None if hidden => left_out += 1,
                None => files.push((name, file)),
            }
        }
        if !there {
            return None;
        }
        let mut folders: Vec<&str> = folders.into_keys().collect();
        folders.sort_by(|a, b| blaze_source::order::name_cmp(a, b));
        files.sort_by(|a, b| blaze_source::order::name_cmp(a.0, b.0));
        let folders: Vec<Folder> = folders
            .into_iter()
            .map(|name| Folder {
                path: folder.join(name),
                name: name.into(),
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
