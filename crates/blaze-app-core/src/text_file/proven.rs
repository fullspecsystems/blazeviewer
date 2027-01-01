//! Files whose names say nothing, or the wrong thing, and what a look into them said: a `README` without an ending that nobody listed, a
//! script with only `#!` to tell, and `.ts` and `.mts`, which are TypeScript or a recording. Only somebody who opens such a file, or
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

/// So many files are remembered at most.
const MOST: usize = 4096;
/// As much of the beginning says it.
const SAMPLE: u64 = 8192;

static SAID: Mutex<Option<HashMap<PathBuf, LibraryItemKind>>> = Mutex::new(None);
/// Nothing was ever looked into, as for most people: then nobody has to ask.
static ANY: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Option<HashMap<PathBuf, LibraryItemKind>>> {
    SAID.lock().unwrap_or_else(|e| e.into_inner())
}

/// Another file has this name by now, and a look into it says nothing. Its name counts again.
pub fn unsay(path: &Path) {
    if let Some(said) = lock().as_mut() {
        said.remove(path);
    }
}

/// What a look into this file has said, if there was one. Asks no disk.
pub fn known(path: &Path) -> Option<LibraryItemKind> {
    if !ANY.load(Ordering::Relaxed) {
        return None;
    }
    lock().as_ref()?.get(path).copied()
}

/// `.mts` is a camera's recording or TypeScript, and nobody has looked into this one. Asks no disk.
pub fn is_unsure(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mts"))
        && known(path).is_none()
}

/// A file with this name has to be looked into before anybody can say what it is.
fn is_unclear(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    let shared = ["ts", "mts"].iter().any(|e| e.eq_ignore_ascii_case(ending));
    // It can be another file by now than the one that somebody looked into.
    let said = matches!(known(path), Some(LibraryItemKind::Text(_)));
    shared || said || crate::video::classify_library_file(path).is_none()
}

/// Look into a file that somebody opens, if its name doesn't say what it is. Reads a few kilobytes, so only on a worker.
pub fn look(path: &Path) {
    if !super::enabled() || !is_unclear(path) {
        return;
    }
    let sample = || -> std::io::Result<(Vec<u8>, bool)> {
        let about = std::fs::metadata(path)?;
        // Nothing is downloaded for it, and nobody waits for a pipe.
        if !about.is_file() || crate::browse_counts::in_the_cloud(&about) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let file = std::fs::File::open(path)?;
        let mut sample = Vec::new();
        file.take(SAMPLE).read_to_end(&mut sample)?;
        let whole = sample.len() as u64 == about.len();
        Ok((sample, whole))
    };
    let Ok((sample, whole)) = sample() else {
        return;
    };
    match sniff(&sample, whole) {
        Sniffed::Known(Known::TransportStream) => {
            say(path, LibraryItemKind::Video(VideoContainer::Avchd))
        }
        Sniffed::Text(..) => say(path, LibraryItemKind::Text(kind(path, &sample))),
        _ => unsay(path),
    }
}

/// A file that's being looked into, because somebody has opened it in Browse.
pub(crate) struct Looking {
    pub path: PathBuf,
    /// What was on the screen and what Browse listed. If that's something else when the answer comes, nobody wants it any more.
    pub before: Before,
    off: Arc<AtomicBool>,
    answer: Receiver<()>,
    until: Instant,
}

/// The deck, its item on the screen, the one that's on its way there, and the place in Browse.
type Before = (u64, Option<usize>, Option<usize>, crate::browse::Place);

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
            off,
            answer,
            until,
        }
    }

    /// `None`: it isn't known yet.
    pub fn is_text(&self, now: Instant) -> Option<bool> {
        let waits = matches!(self.answer.try_recv(), Err(TryRecvError::Empty));
        (!waits || now >= self.until).then(|| known(&self.path).is_some())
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
    let mut said = lock();
    let said = said.get_or_insert_default();
    if said.len() >= MOST {
        said.clear();
    }
    said.insert(path.to_path_buf(), kind);
    ANY.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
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
