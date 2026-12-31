//! A karaoke song in a ZIP of its own (task #418). That's how people who run karaoke nights keep them, and nearly every
//! karaoke program plays such a ZIP as if it were the song. So it stays one item of its folder, and this is what's in it.
//!
//! Finding out reads the ZIP's table of contents and nothing else. The answer is kept in memory, since the kind of an item is
//! asked for all the time and by those who mustn't touch a disk. No file is kept open: a folder can have ten thousand of
//! them, and on Windows an open file can't be deleted or renamed.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use zip::ZipArchive;

use crate::{Revision, MAX_ENTRY_BYTES};

/// A file as a ZIP's table of contents has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub size: u64,
    pub encrypted: bool,
}

/// The files in a ZIP, without folders and without what macOS leaves in one (`__MACOSX/`, `._…`). `None` for one with more than
/// `most` entries, which is found out before its table of contents is read, and for one that can't be read.
pub fn zip_list(path: &Path, most: u64) -> Option<Vec<Listed>> {
    /// Far more than the longest names need.
    const EACH: u64 = 4096;
    let mut file = BufReader::new(File::open(path).ok()?);
    let size = crate::zip_directory(&mut file)?;
    if size.entries > most || size.bytes > most * EACH {
        return None;
    }
    let table = ZipArchive::new(file).ok()?.metadata();
    let mut files = Vec::with_capacity(table.len());
    for i in 0..table.len() {
        // From the table that has been read already. Asking for the entry itself would read a bit of the file for each.
        let entry = table.entry(i).ok()?;
        let Ok(name) = entry.name() else {
            continue;
        };
        if entry.is_dir() || !crate::archive_item(&name, &|_| true) {
            continue;
        }
        files.push(Listed {
            name: name.into_owned(),
            size: entry.size(),
            encrypted: entry.encrypted(),
        });
    }
    Some(files)
}

/// The song in such a ZIP, as a source with one item. The other files of its folder in there are beside it.
#[derive(Debug, PartialEq)]
pub struct PackedSong {
    path: PathBuf,
    name: String,
    size: u64,
    beside: Vec<String>,
}

/// What's known of a ZIP: when it was looked at, and the song, if it is one.
type Known = HashMap<PathBuf, (Option<Revision>, Option<Arc<PackedSong>>)>;

/// In memory only, never written anywhere.
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
/// More than any folder holds. Past it they start over rather than grow.
const KNOWN_MAX: usize = 1 << 16;

/// More entries than this, and it's a collection that somebody wants to go into.
const FEW: u64 = 64;

impl PackedSong {
    /// The song in the ZIP at `path`, if somebody has looked already. Touches no disk.
    pub fn known(path: &Path) -> Option<Arc<Self>> {
        Self::answer(path).flatten()
    }

    /// The same, and `None` only when nobody has looked. `Some(None)`: it isn't a song.
    pub(crate) fn answer(path: &Path) -> Option<Option<Arc<Self>>> {
        let known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        Some(known.get(path)?.1.clone())
    }

    /// Look into the ZIP, unless that's been done and it hasn't changed since. `choose` picks the song from the files in there. For a
    /// worker, as it reads the disk.
    pub fn look(path: &Path, choose: impl Fn(&[Listed]) -> Option<usize>) -> Option<Arc<Self>> {
        let now = Revision::at(path).ok();
        let lock = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((Some(then), song)) = lock().get(path) {
            if now.is_some_and(|now| then.holds(&now)) {
                return song.clone();
            }
        }
        let song = zip_list(path, FEW).and_then(|files| {
            let song = files.get(choose(&files)?)?;
            let dir = crate::zip_dir_of(&song.name);
            let beside = files.iter().map(|f| &f.name);
            let beside = beside.filter(|n| crate::zip_dir_of(n) == dir);
            Some(Arc::new(PackedSong {
                path: path.to_path_buf(),
                name: song.name.clone(),
                size: song.size,
                beside: beside.cloned().collect(),
            }))
        });
        let mut known = lock();
        // The same song as before stays the same one, for those who compare them.
        let before = known.get(path).and_then(|k| k.1.clone());
        let song = match before.filter(|b| Some(&**b) == song.as_deref()) {
            Some(before) => Some(before),
            None => song,
        };
        if known.len() >= KNOWN_MAX {
            known.clear();
        }
        known.insert(path.to_path_buf(), (now, song.clone()));
        song
    }

    /// The first `first` bytes of a file in there, or all of it. Nothing with more than `most`.
    fn read(&self, name: &str, first: u64, most: u64) -> io::Result<Vec<u8>> {
        let file = BufReader::new(File::open(&self.path)?);
        let mut archive = ZipArchive::new(file).map_err(crate::zip_to_io)?;
        let entry = archive.by_name(name).map_err(crate::zip_to_io)?;
        let size = entry.size();
        if size > most.min(MAX_ENTRY_BYTES) {
            return Err(crate::sidecar_too_large());
        }
        let wanted = size.min(first);
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(wanted as usize)
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        entry.take(wanted).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn sibling(&self, name: &str) -> io::Result<&str> {
        let found = self.beside.iter().find(|n| *n == name);
        found
            .map(String::as_str)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

impl crate::ItemSource for PackedSong {
    fn len(&self) -> usize {
        1
    }

    fn name(&self, _: usize) -> &str {
        &self.name
    }

    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn size_hint(&self, _: usize) -> Option<u64> {
        Some(self.size)
    }

    fn bytes(&self, _: usize) -> io::Result<Vec<u8>> {
        self.read(&self.name, u64::MAX, u64::MAX)
    }

    fn bytes_prefix(&self, _: usize, max: usize) -> io::Result<Vec<u8>> {
        self.read(&self.name, max as u64, u64::MAX)
    }

    fn sibling_names(&self, _: usize) -> Vec<String> {
        self.beside.clone()
    }

    fn sibling_bytes(&self, _: usize, name: &str, most: u64) -> io::Result<Vec<u8>> {
        self.read(self.sibling(name)?, u64::MAX, most)
    }

    fn sibling_start(&self, _: usize, name: &str, first: usize, most: u64) -> io::Result<Vec<u8>> {
        self.read(self.sibling(name)?, first as u64, most)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FsSource, ItemSource};
    use std::io::Write;

    fn zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in files {
            let how = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, how).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn first_mp3(files: &[Listed]) -> Option<usize> {
        files.iter().position(|f| f.name.ends_with(".mp3"))
    }

    /// The item stays the ZIP, for everything that's done with files. What's in it is there once somebody has looked.
    #[test]
    fn a_folder_knows_the_song_in_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let (one, plain) = (dir.path().join("One.zip"), dir.path().join("a.jpg"));
        zip(
            &one,
            &[
                ("__MACOSX/._One.mp3", b"no"),
                ("._One.mp3", b"no"),
                ("One.mp3", b"the song"),
                ("One.cdg", b"its graphics"),
                ("more/Two.cdg", b"others"),
            ],
        );
        std::fs::write(&plain, b"photo").unwrap();
        let folder = FsSource::new(vec![plain, one.clone()]);
        assert!(folder.song_inside(1).is_none(), "nobody has looked");
        let names = zip_list(&one, 9).unwrap();
        let names: Vec<&str> = names.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["One.mp3", "One.cdg", "more/Two.cdg"]);
        assert!(PackedSong::look(&one, first_mp3).is_some());
        assert!(folder.song_inside(0).is_none());
        assert_eq!(folder.path(1), Some(&*one));
        let song = folder.song_inside(1).unwrap();
        assert_eq!((song.len(), song.name(0)), (1, "One.mp3"));
        assert_eq!(song.path(0), None);
        assert_eq!(song.bytes(0).unwrap(), b"the song");
        assert_eq!(song.bytes_prefix(0, 3).unwrap(), b"the");
        assert_eq!(song.sibling_names(0), ["One.mp3", "One.cdg"]);
        assert_eq!(
            song.sibling_bytes(0, "One.cdg", 99).unwrap(),
            b"its graphics"
        );
        assert_eq!(song.sibling_start(0, "One.cdg", 3, 99).unwrap(), b"its");
        assert!(song.sibling_bytes(0, "One.cdg", 5).is_err(), "too much");
        assert!(song.sibling_bytes(0, "more/Two.cdg", 99).is_err());
        // The next listing of the same folder knows it at once.
        assert!(FsSource::new(vec![one]).song_inside(0).is_some());
    }

    /// Another file of the same name is looked at again, and a collection isn't read at all.
    #[test]
    fn a_changed_zip_is_looked_at_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        zip(&path, &[("a.txt", b"nothing")]);
        assert!(PackedSong::look(&path, first_mp3).is_none());
        zip(&path, &[("a.mp3", b"a song this time")]);
        assert!(PackedSong::look(&path, first_mp3).is_some());
        let many: Vec<String> = (0..70).map(|i| format!("{i}.mp3")).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        zip(&path, &many);
        assert!(PackedSong::look(&path, first_mp3).is_none());
        std::fs::write(&path, b"not a zip").unwrap();
        assert!(PackedSong::look(&path, first_mp3).is_none());
        assert_eq!(zip_list(&path, 9), None);
    }

    /// The folder that's open hears of it as well. It kept the song that it had been told of first, until Blaze was closed (Armin, 2026-12-31).
    #[test]
    fn an_open_folder_hears_of_another_zip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        let folder = FsSource::new(vec![path.clone()]);
        zip(&path, &[("one.mp3", b"1")]);
        PackedSong::look(&path, first_mp3);
        let one = folder.song_inside(0).unwrap();
        zip(&path, &[("a.txt", b"nothing"), ("b.txt", b"to hear")]);
        PackedSong::look(&path, first_mp3);
        assert!(folder.song_inside(0).is_none());
        zip(&path, &[("another.mp3", b"22")]);
        PackedSong::look(&path, first_mp3);
        assert_eq!(folder.song_inside(0).unwrap().name(0), "another.mp3");
        // Whoever holds the first one still can.
        assert_eq!(one.name(0), "one.mp3");
    }
}
