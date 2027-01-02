//! Files whose names say nothing, or the wrong thing, and what a look into them said: a `README` without an ending that nobody listed, a
//! script with only `#!` to tell, an old Mac's picture, and `.ts` and `.mts`, which are TypeScript or a recording. Only somebody who opens such a file, or
//! lands on it, makes Blaze look. It's kept in memory for as long as Blaze runs.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::encoding::{sniff, Known, Sniffed};
use super::names::TextKind;
use crate::readers::{Place, Readers};
use crate::video::{LibraryItemKind, VideoContainer};
use blaze_source::Revision;

/// So many files are remembered at most.
const MOST: usize = 4096;
/// As much of the beginning says it.
const SAMPLE: u64 = 8192;

/// What a look said, and of which version of the file. Another file can get the name at any time, and what was said isn't true of that one: a
/// worker that comes by asks the disk whether it's still the file ([`look_again`]).
#[derive(Clone, Copy)]
struct Said {
    kind: LibraryItemKind,
    /// `None`: whoever said it didn't know, and the next look reads the file.
    was: Option<Revision>,
}

// How often this thread has read a file to look into it.
#[cfg(test)]
thread_local!(static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

static SAID: Mutex<Option<HashMap<PathBuf, Said>>> = Mutex::new(None);
/// Nothing was ever looked into, as for most people: then nobody has to ask.
static ANY: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Option<HashMap<PathBuf, Said>>> {
    SAID.lock().unwrap_or_else(|e| e.into_inner())
}

/// Another file has this name by now, and a look into it says nothing. Its name counts again.
pub fn unsay(path: &Path) {
    if let Some(said) = lock().as_mut() {
        said.remove(path);
    }
}

/// These files have other names now, and they're still what they were. A `README` that's called `Journal` now has a name that says nothing.
///
/// Whatever was said of a file that had one of the new names is about a file that's gone: it's forgotten, whether the file that has the name
/// now brings something of its own or not.
pub fn follow(renamed: &[(PathBuf, PathBuf)]) {
    let by_name = |path: &Path| {
        let name = path.file_name()?.to_str()?;
        let text = super::kind_of(name).filter(|_| !super::names::is_book(name));
        text.map(|text| Said {
            kind: LibraryItemKind::Text(text),
            was: None,
        })
    };
    // Two can have changed places: all the old ones are taken out before a new one goes in.
    let said: Vec<_> = {
        let mut all = lock();
        let mut known = |old: &PathBuf| all.as_mut().and_then(|all| all.remove(old));
        let said = renamed
            .iter()
            .map(|(old, _)| known(old).or_else(|| by_name(old)));
        let said: Vec<_> = said.collect();
        if let Some(all) = all.as_mut() {
            renamed.iter().for_each(|(_, new)| _ = all.remove(new));
        }
        said
    };
    for ((_, new), said) in renamed.iter().zip(said) {
        let Some(said) = said else { continue };
        if is_unclear(new) {
            say_of(new, said.kind, said.was);
        }
    }
}

/// A folder has another name, or another place, and every file in it with it: `to` says where a path is now, if it's one of them. What was said
/// of a file goes along. Without that a text whose name says nothing was a picture again after its folder was renamed, and read whole as one.
///
/// `new_places`: where the folders are now. Whatever was said of a file below one of them, and doesn't come with this move, is about a file
/// that was there once and isn't any more: it's forgotten, or the file that has its name now would be taken for it.
pub fn moved<'a>(
    to: impl Fn(&Path) -> Option<PathBuf>,
    new_places: impl Iterator<Item = &'a Path>,
) {
    if !ANY.load(Ordering::Relaxed) {
        return;
    }
    let new_places: Vec<&Path> = new_places.collect();
    let mut all = lock();
    let Some(all) = all.as_mut() else { return };
    // Those that move are taken out first: two folders can have changed places.
    let gone: Vec<(PathBuf, PathBuf)> = (all.keys())
        .filter_map(|old| Some((old.clone(), to(old)?)))
        .collect();
    let said: Vec<_> = gone.iter().map(|(old, _)| all.remove(old)).collect();
    all.retain(|path, _| !new_places.iter().any(|place| path.starts_with(place)));
    for ((_, new), said) in gone.into_iter().zip(said) {
        if let Some(said) = said {
            all.insert(new, said);
        }
    }
}

/// Whether a look has found a text in this folder itself. Asks no disk.
pub fn knows_texts_in(folder: &Path) -> bool {
    let text = |said: &Said| matches!(said.kind, LibraryItemKind::Text(_));
    let here = |(path, said): (&PathBuf, &Said)| text(said) && path.parent() == Some(folder);
    ANY.load(Ordering::Relaxed) && lock().as_ref().is_some_and(|said| said.iter().any(here))
}

/// A folder is listed, on a worker, and this is one of its files: if somebody has looked into it once, it's asked whether it's still that
/// file. Another program can have put a recording where the code was, and that would be left out as code, or taken for the owner of a text
/// beside it. One question to the disk when it's the same file, and for most people, who never looked into any, nothing at all.
pub fn look_again(path: &Path) {
    if ANY.load(Ordering::Relaxed) && said_of(path).is_some() {
        look(path);
    }
}

fn said_of(path: &Path) -> Option<Said> {
    lock().as_ref()?.get(path).copied()
}

/// TypeScript or a recording.
fn shares_its_ending(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default();
    ["ts", "mts"].iter().any(|e| ending.eq_ignore_ascii_case(e))
}

/// What a look into this file has said, if there was one. Asks no disk.
pub fn known(path: &Path) -> Option<LibraryItemKind> {
    if !ANY.load(Ordering::Relaxed) {
        return None;
    }
    said_of(path).map(|said| said.kind)
}

/// The kind of archive that a look has found it to be. Asks no disk.
fn known_archive(path: &Path) -> Option<blaze_source::ArchiveKind> {
    match known(path)? {
        LibraryItemKind::Archive(kind) => Some(kind),
        _ => None,
    }
}

/// Whether a look has found a text in it. Asks no disk.
pub fn is_a_text(path: &Path) -> bool {
    matches!(known(path), Some(LibraryItemKind::Text(_)))
}

/// Whether only a look has said so, and its name says nothing. Asks no disk.
pub fn is_an_unnamed_text(path: &Path) -> bool {
    let name = || path.file_name().and_then(|n| n.to_str());
    is_a_text(path) && name().and_then(super::kind_of).is_none()
}

/// `.mts` is a camera's recording or TypeScript, and nobody has looked into this one. Asks no disk.
pub fn is_unsure(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mts"))
        && known(path).is_none()
}

/// A file with this name has to be looked into before anybody can say what it is.
fn is_unclear(path: &Path) -> bool {
    if path.file_name().and_then(|n| n.to_str()).is_none() {
        return false;
    }
    let shared = shares_its_ending(path);
    // It can be another file by now than the one that somebody looked into. A picture counts only when a look here found it,
    // which is known by the version of the file that's kept with it: scene art says its own pictures, and those are its to unsay.
    let said = said_of(path).is_some_and(|said| match said.kind {
        LibraryItemKind::Text(_) => true,
        LibraryItemKind::Image | LibraryItemKind::Archive(_) => said.was.is_some(),
        _ => false,
    });
    shared || said || crate::video::classify_library_file(path).is_none()
}

/// Look into a file that somebody opens, if its name doesn't say what it is. Reads a few kilobytes, so only on a worker.
///
/// What it finds is kept with the version of the file it was read from. Of the same file nothing is read a second time, and a file that was
/// changed while it was read has nothing said of it: a worker that was slow with the old one doesn't speak for the new one.
pub fn look(path: &Path) {
    if !super::enabled() || !is_unclear(path) {
        return;
    }
    let now = Revision::at(path).ok();
    let same = |said: Said| said.was.zip(now).is_some_and(|(was, now)| was.holds(&now));
    if said_of(path).is_some_and(same) {
        return;
    }
    let sample = || -> std::io::Result<(Vec<u8>, bool, Revision)> {
        let about = std::fs::metadata(path)?;
        // Nothing is downloaded for it, and nobody waits for a pipe.
        if !about.is_file() || crate::browse_counts::in_the_cloud(&about) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let file = std::fs::File::open(path)?;
        let was = Revision::of(&file)?;
        let mut sample = Vec::new();
        file.take(SAMPLE).read_to_end(&mut sample)?;
        #[cfg(test)]
        READS.with(|reads| reads.set(reads.get() + 1));
        let whole = sample.len() as u64 == about.len();
        Ok((sample, whole, was))
    };
    let Ok((sample, whole, was)) = sample() else {
        // It isn't the file that was looked into, or nobody can tell, and this one can't be read: what was said isn't known to be true
        // of it. A folder, a file that's only in the cloud, one that's locked. Its name counts again.
        unsay(path);
        return;
    };
    let still = Revision::at(path).is_ok_and(|after| !was.is_another(&after));
    let found = match sniff(&sample, whole) {
        // An old Mac's archive (task #423), and its picture (task #457). Most of them have no ending, as the Mac knew a file by its
        // type and not by its name.
        _ if blaze_source::begins_as_stuffit(&sample) => {
            Some(LibraryItemKind::Archive(blaze_source::ArchiveKind::StuffIt))
        }
        _ if blaze_decode::begins_as_pict(&sample) => Some(LibraryItemKind::Image),
        Sniffed::Known(Known::TransportStream) => {
            Some(LibraryItemKind::Video(VideoContainer::Avchd))
        }
        Sniffed::Text(..) => Some(LibraryItemKind::Text(kind(path, &sample))),
        _ => None,
    };
    match found.filter(|_| still) {
        Some(kind) => say_of(path, kind, Some(was)),
        // Somebody else may have looked into the new file meanwhile, and that answer stays.
        None if !still && is_known_as_it_is(path) => {}
        None => unsay(path),
    }
}

/// What's said of it was read from the file that's there now.
fn is_known_as_it_is(path: &Path) -> bool {
    let was = said_of(path).and_then(|said| said.was);
    let now = Revision::at(path).ok();
    was.zip(now).is_some_and(|(was, now)| was.holds(&now))
}

/// A file that's being looked into, because somebody has opened it in Browse, or has come to its row.
pub(crate) struct Looking {
    pub path: PathBuf,
    /// What was on the screen and what Browse listed. If that's something else when the answer comes, nobody wants it any more.
    pub before: Before,
    /// If it's no text, another program gets it. Not for somebody who only goes through the list.
    pub opens: bool,
    off: Arc<AtomicBool>,
    answer: Receiver<()>,
    until: Instant,
}

/// The deck, its item on the screen, the one that's on its way there, and the place in Browse.
pub(crate) type Before = (u64, Option<usize>, Option<usize>, crate::browse::Place);

impl Drop for Looking {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

impl Looking {
    /// Long enough for a slow share. After that it's a file like any that Blaze doesn't know.
    const LONGEST: Duration = Duration::from_secs(4);

    pub fn at(path: PathBuf, readers: &Readers, now: Instant, before: Before) -> Self {
        let (tell, answer) = mpsc::channel();
        let (file, off) = (path.clone(), Arc::<AtomicBool>::default());
        readers.run(Place::of(&path), Arc::clone(&off), move || {
            look(&file);
            let _ = tell.send(());
        });
        let until = now + Self::LONGEST;
        Looking {
            path,
            before,
            opens: true,
            off,
            answer,
            until,
        }
    }

    /// `None`: it isn't known yet.
    pub fn is_text(&self, now: Instant) -> Option<bool> {
        let waits = matches!(self.answer.try_recv(), Err(TryRecvError::Empty));
        // A photo's caption is a text by its name, and was listed as one of the other files.
        let by_name = self.path.file_name().and_then(|n| n.to_str());
        let text = || known(&self.path).is_some() || by_name.and_then(super::kind_of).is_some();
        (!waits || now >= self.until).then(text)
    }
}

/// One that's run by a program, or has an ending that programs share, is code. Anything else was written for a person, for all
/// anybody knows.
fn kind(path: &Path, sample: &[u8]) -> TextKind {
    let by_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(super::names::kind_of);
    let code = sample.starts_with(b"#!")
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mts"));
    by_name.unwrap_or(if code {
        TextKind::Code
    } else {
        TextKind::Document
    })
}

/// This file is that, whatever its name says.
pub fn say(path: &Path, kind: LibraryItemKind) {
    say_of(path, kind, None);
}

/// [`say`], of this version of the file.
fn say_of(path: &Path, kind: LibraryItemKind, was: Option<Revision>) {
    // Whoever opens an archive asks by its path what kind it is, and a name that says nothing sends them here.
    blaze_source::archives_known_by_a_look(known_archive);
    let mut said = lock();
    let said = said.get_or_insert_default();
    if said.len() >= MOST {
        said.clear();
    }
    said.insert(path.to_path_buf(), Said { kind, was });
    ANY.store(true, Ordering::Relaxed);
}

/// A made-up PICT as an old Mac wrote it: the 512 bytes before it, its header, and a bitmap of 16 by 2.
#[cfg(test)]
pub(crate) fn old_mac_picture() -> Vec<u8> {
    let mut file = vec![0u8; 512];
    file.extend([
        0, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0x00, 0x11, 0x02, 0xFF, 0x0C, 0x00,
    ]);
    file.extend([0xFF; 4]);
    file.extend([0u8; 20]);
    file.extend([0x00, 0x90, 0, 2]);
    for _ in 0..3 {
        file.extend([0, 0, 0, 0, 0, 2, 0, 16]);
    }
    file.extend([0, 0, 0xFF, 0x00, 0x00, 0xFF, 0x00, 0xFF]);
    file
}

#[cfg(test)]
mod tests {
    /// An old Mac's picture has no ending more often than it has one. A look finds it by how it begins, and it's a picture from
    /// then on. Bytes that only have a PICT's two version bytes in the right place aren't one. And it's looked into again like
    /// any file under a name that says nothing: when it's a text by then, it's a text.
    #[test]
    fn an_old_macs_picture_is_found_under_a_name_that_says_nothing() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("Old Picture"), old_mac_picture()).unwrap();
        let mut only_the_version = vec![0u8; 522];
        only_the_version.extend([0x11, 0x01, 0x47, 0x11, 0x99, 0x03]);
        std::fs::write(at("Old Data"), only_the_version).unwrap();
        look(&at("Old Picture"));
        look(&at("Old Data"));
        assert_eq!(known(&at("Old Picture")), Some(LibraryItemKind::Image));
        assert_eq!(known(&at("Old Data")), None);
        // The decoder knows it under that name as well.
        let picture = blaze_decode::decode_image_file(&at("Old Picture"), None, false).unwrap();
        assert_eq!(
            (picture.codec, picture.width, picture.height),
            ("PICT", 16, 2)
        );
        // Another file has the name by now.
        std::fs::write(at("Old Picture"), "It was a picture once.").unwrap();
        look_again(&at("Old Picture"));
        assert!(matches!(
            known(&at("Old Picture")),
            Some(LibraryItemKind::Text(_))
        ));
        // What somebody else has said is a picture, such as scene art under a text's name, is theirs: no look here undoes it.
        std::fs::write(at("RELEASE.NFO"), "plain words").unwrap();
        say(&at("RELEASE.NFO"), LibraryItemKind::Image);
        look(&at("RELEASE.NFO"));
        look_again(&at("RELEASE.NFO"));
        assert_eq!(known(&at("RELEASE.NFO")), Some(LibraryItemKind::Image));
    }

    /// A name that says nothing goes on being what a look has said, under another name as well. Without that it was read whole, as a picture.
    #[test]
    fn a_new_name_is_still_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::write(at("Shopping"), "milk").unwrap();
        look(&at("Shopping"));
        let text = Some(LibraryItemKind::Text(TextKind::Document));
        assert_eq!(known(&at("Shopping")), text);
        let to = |old: &str, new: &str| (at(old), at(new));
        follow(&[
            to("README", "Journal"),
            to("Shopping", "List"),
            to("a.jpg", "Photo"),
            to("b.txt", "c.txt"),
        ]);
        assert_eq!((known(&at("Journal")), known(&at("List"))), (text, text));
        for other in ["README", "Shopping", "Photo", "c.txt"] {
            assert_eq!(known(&at(other)), None, "{other}");
        }
    }

    /// A file gets the name that another one had, which somebody had looked into and which is gone. What was said of that
    /// one isn't true of this one: a name that nobody knows anything about has nothing said of it (the second look at the
    /// repairs, 2027-01-01: the file under the new name was still taken for a text).
    #[test]
    fn a_new_name_takes_nothing_over_from_a_file_that_was_there() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let text = LibraryItemKind::Text(TextKind::Document);
        say(&at("Journal"), text);
        say(&at("Notes"), text);
        // `data.xyz` is nothing Blaze knows, and nobody has looked into it. `Notes` and `Journal` change places with others.
        follow(&[
            (at("data.xyz"), at("Journal")),
            (at("Notes"), at("List")),
            (at("other.xyz"), at("Notes")),
        ]);
        assert_eq!(known(&at("Journal")), None);
        assert_eq!(known(&at("Notes")), None);
        assert_eq!(known(&at("List")), Some(text));
    }

    /// Whoever lists a folder, Browse as well as the viewer, finds what's there now: a recording where the code was is
    /// a recording, although somebody had looked into the code (the second look at the repairs: Browse went by what it
    /// remembered, and Rename took a `clip.json` along with a `clip.mts` that was TypeScript by then).
    #[test]
    fn whoever_lists_a_folder_finds_what_is_there_now() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mts");
        let mut packets = vec![0u8; 188 * 20];
        packets.iter_mut().step_by(188).for_each(|b| *b = 0x47);
        std::fs::write(&clip, packets).unwrap();
        look(&clip);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Video(_))));
        std::fs::write(&clip, "export const a = 1;").unwrap();
        std::fs::write(dir.path().join("clip.json"), "{}").unwrap();
        let off = AtomicBool::new(false);
        let listed = crate::browse_folder::read(dir.path(), crate::scan::Shown::ALL, &off);
        assert!(listed.is_ok());
        assert!(matches!(known(&clip), Some(LibraryItemKind::Text(_))));
    }

    /// Files that somebody opens together, by themselves: no folder is listed for those, so nobody asked whether a file that
    /// was looked into once is still that one, and a `clip.mts` that had been a recording stayed one (the third look at the
    /// repairs, 2027-01-01). One that was looked into is asked again. One that never was isn't looked into for being in a
    /// list, and stays what its name says.
    #[test]
    fn files_chosen_by_themselves_are_what_they_are_now() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mts");
        let mut packets = vec![0u8; 188 * 20];
        packets.iter_mut().step_by(188).for_each(|b| *b = 0x47);
        std::fs::write(&clip, packets).unwrap();
        look(&clip);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Video(_))));
        std::fs::write(&clip, "export const a = 1;").unwrap();
        let photo = dir.path().join("photo.jpg");
        std::fs::write(&photo, "a photo").unwrap();
        let notes = dir.path().join("Notes");
        std::fs::write(&notes, "Remember the milk.").unwrap();
        let chosen = blaze_core::open::Source::Explicit(vec![clip.clone(), photo, notes.clone()]);
        let first = blaze_core::open::Cursor::First;
        let deck = crate::scan::resolve_scan(&chosen, &first, crate::scan::Shown::ALL, None);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Text(_))));
        assert_eq!(known(&notes), None);
        let names: Vec<&str> = (0..deck.source.len())
            .map(|i| deck.source.name(i))
            .collect();
        assert_eq!(names, ["clip.mts", "photo.jpg"]);
    }

    /// Somebody replaces a TypeScript file with a recording of that name, and opens the folder again.
    #[test]
    fn a_folder_is_read_with_what_is_there_now() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mts");
        std::fs::write(&clip, "export const a = 1;").unwrap();
        look(&clip);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Text(_))));
        let mut packets = vec![0u8; 188 * 20];
        packets.iter_mut().step_by(188).for_each(|b| *b = 0x47);
        std::fs::write(&clip, packets).unwrap();
        // Nobody has looked into this one: a listing that comes by doesn't either.
        let other = dir.path().join("other.mts");
        std::fs::write(&other, "export const b = 2;").unwrap();
        look_again(&other);
        assert_eq!(known(&other), None);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Text(_))));
        look_again(&clip);
        assert!(matches!(known(&clip), Some(LibraryItemKind::Video(_))));
    }

    /// The file is another one and can't be read: then nobody knows what it is, and what was said of the one before
    /// doesn't stand (the third look at the repairs, 2027-01-01: it stood).
    #[test]
    fn another_file_that_cant_be_read_has_nothing_said_of_it() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minutes");
        std::fs::write(&path, "We met at nine.").unwrap();
        look(&path);
        assert!(matches!(known(&path), Some(LibraryItemKind::Text(_))));
        // A folder has the name now.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        look_again(&path);
        assert_eq!(known(&path), None);
    }

    /// What was said of a file where a folder is now is about a file that was there once. The folder that has taken the
    /// place has a file of that name which nobody has looked into: it isn't taken for the old one (the third look).
    #[test]
    fn a_renamed_folder_doesnt_inherit_what_was_said_at_its_new_place() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("2026"), dir.path().join("Last year"));
        let text = LibraryItemKind::Text(TextKind::Document);
        say(&new.join("Journal"), text);
        say(&new.join("May/Notes"), text);
        say(&old.join("List"), text);
        let to = |path: &Path| Some(new.join(path.strip_prefix(&old).ok()?));
        moved(to, [new.as_path()].into_iter());
        assert_eq!(known(&new.join("Journal")), None);
        assert_eq!(known(&new.join("May/Notes")), None);
        assert_eq!(known(&new.join("List")), Some(text));
        // Two folders that change places keep what was said of their own files.
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        say(&a.join("One"), text);
        say(&b.join("Two"), text);
        let swap = |path: &Path| {
            let in_a = path.strip_prefix(&a).ok().map(|rest| b.join(rest));
            in_a.or_else(|| path.strip_prefix(&b).ok().map(|rest| a.join(rest)))
        };
        moved(swap, [a.as_path(), b.as_path()].into_iter());
        assert_eq!(known(&b.join("One")), Some(text));
        assert_eq!(known(&a.join("Two")), Some(text));
        assert_eq!((known(&a.join("One")), known(&b.join("Two"))), (None, None));
    }

    /// A folder with another name takes along what was said of its files, and of those in the folders in it.
    #[test]
    fn what_was_said_goes_along_with_a_renamed_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("2026"), dir.path().join("Last year"));
        let text = LibraryItemKind::Text(TextKind::Document);
        say(&old.join("Journal"), text);
        say(&old.join("May/Notes"), text);
        say(&dir.path().join("Elsewhere"), text);
        let to = |path: &Path| Some(new.join(path.strip_prefix(&old).ok()?));
        moved(to, [new.as_path()].into_iter());
        assert_eq!(known(&new.join("Journal")), Some(text));
        assert_eq!(known(&new.join("May/Notes")), Some(text));
        assert_eq!(known(&old.join("Journal")), None);
        assert_eq!(known(&dir.path().join("Elsewhere")), Some(text));
    }

    /// The same file isn't read a second time: a listing that comes by asks the disk once whether it's still that one.
    #[test]
    fn the_same_file_is_read_once() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("module.mts");
        // One that was only just written may be written again without looking any different, so it's read again. This one has been there.
        let write = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let then = std::time::SystemTime::now() - Duration::from_secs(60);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(then).unwrap();
        };
        write("export const a = 1;");
        let reads = || READS.with(std::cell::Cell::get);
        let before = reads();
        look(&path);
        assert_eq!(reads(), before + 1);
        for _ in 0..3 {
            look_again(&path);
            look(&path);
        }
        assert_eq!(reads(), before + 1);
        // Another file of that name is read.
        write("export const longer = 22;");
        look_again(&path);
        assert_eq!(reads(), before + 2);
    }

    use super::*;
    use crate::video::classify_library_file;

    /// Another file takes the place of one that somebody has looked into.
    #[test]
    fn what_was_said_holds_only_as_long_as_its_true() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minutes");
        std::fs::write(&path, "We met at nine.").unwrap();
        look(&path);
        assert!(matches!(known(&path), Some(LibraryItemKind::Text(_))));
        std::fs::write(&path, [0u8, 1, 2, 3, 0, 0, 255, 7].repeat(99)).unwrap();
        look(&path);
        assert_eq!(known(&path), None);
        assert_eq!(classify_library_file(&path), None);
    }

    #[test]
    fn a_look_says_what_a_name_doesnt() {
        let _on = crate::text_file::force(true);
        let dir = tempfile::tempdir().unwrap();
        let packets = || {
            (0..188 * 50)
                .map(|i| if i % 188 == 0 { 0x47 } else { (i % 251) as u8 })
                .collect::<Vec<u8>>()
        };
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            look(&path);
            classify_library_file(&path)
        };
        use LibraryItemKind::{Text, Video};
        let recording = Some(Video(VideoContainer::Avchd));
        assert_eq!(
            file("no-extension", b"#!/usr/bin/env python3\nprint(1)\n"),
            Some(Text(TextKind::Code))
        );
        assert_eq!(
            file("minutes of today", b"We met at nine.\n"),
            Some(Text(TextKind::Document))
        );
        assert_eq!(
            file("app.ts", b"const a: number = 1;\n"),
            Some(Text(TextKind::Code))
        );
        assert_eq!(file("news.ts", &packets()), recording);
        assert_eq!(file("camera.mts", &packets()), recording);
        assert_eq!(
            file("module.mts", b"export const a = 1;\n"),
            Some(Text(TextKind::Code))
        );
        assert_eq!(file("firmware.xyz", b"\0\x01\x02\0\0"), None);
        // One whose name says it is believed, and not opened.
        assert_eq!(
            file("photo.jpg", b"not a photo"),
            Some(LibraryItemKind::Image)
        );
        assert_eq!(known(&dir.path().join("photo.jpg")), None);
    }
}
