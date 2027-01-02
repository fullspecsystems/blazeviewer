//! The files of the RAW photos that somebody is at, in memory (task #459). A RAW photo has two pictures, and the file is read once for both: 50 MB from a network drive took
//! four seconds, with every switch between the two (the owner, 2027-01-02). The next photos of a folder are kept as well, as far as there's room, and all of it goes with
//! the last of them. Never on a disk.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::Mutex;

use blaze_source::{ItemSource, Revision};

/// All that's kept. The one that was used longest ago goes first.
const MOST: usize = 200 << 20;

pub type Read = (Arc<Vec<u8>>, Option<Revision>);

struct File {
    id: String,
    bytes: Arc<Vec<u8>>,
    revision: Option<Revision>,
}

#[derive(Default)]
struct Kept {
    files: VecDeque<File>,
    /// The photo on the screen, or the next one. Its file stays, whatever else is read.
    at: Option<String>,
}

#[cfg(not(test))]
fn kept<T>(what: impl FnOnce(&mut Kept) -> T) -> T {
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    what(all.get_or_insert_with(Kept::default))
}

/// Tests run beside each other, and one that leaves its photos must not take away another one's files. So each thread has its own.
#[cfg(test)]
fn kept<T>(what: impl FnOnce(&mut Kept) -> T) -> T {
    thread_local!(static KEPT: std::cell::RefCell<Kept> = std::cell::RefCell::default());
    KEPT.with_borrow_mut(what)
}

/// Which file it is, in which folder or archive.
fn id_of(source: &dyn ItemSource, item: usize) -> String {
    let file = |path: &std::path::Path| path.to_string_lossy().into_owned();
    match source.path(item) {
        Some(path) => file(path),
        None => format!(
            "{}\0{}",
            source.container().map(file).unwrap_or_default(),
            source.name(item)
        ),
    }
}

/// Somebody is at this photo, or on the way to it.
pub fn at(source: &dyn ItemSource, item: usize) {
    let id = Some(id_of(source, item));
    kept(|all| {
        if all.at != id {
            all.at = id;
        }
    });
}

/// From memory, if it's still the same file there. Asking that costs one look at the file, and not its bytes. `passing`: for a small picture, or for a photo that somebody goes
/// past. Those would push out the ones that are needed again.
pub fn read(source: &dyn ItemSource, item: usize, passing: bool) -> io::Result<Read> {
    let id = id_of(source, item);
    let (here, stays) = kept(|all| {
        let at = all.files.iter().position(|f| f.id == id);
        let stays = !passing || all.at.as_deref() == Some(&*id);
        (at.and_then(|at| all.files.remove(at)), stays)
    });
    if let Some(file) = here {
        let now = source.bytes_and_revision(item, Some(1))?.1;
        let same = match (&now, &file.revision) {
            (Some(now), Some(was)) => !was.differs(now),
            // In an archive, which stays as it is while it's open.
            (now, was) => now.is_none() && was.is_none(),
        };
        if same {
            let read = (Arc::clone(&file.bytes), file.revision);
            keep(file);
            return Ok(read);
        }
    }
    let (bytes, revision) = source.bytes_and_revision(item, None)?;
    let bytes = Arc::new(bytes);
    if stays {
        keep(File {
            id,
            bytes: Arc::clone(&bytes),
            revision,
        });
    }
    Ok((bytes, revision))
}

fn keep(file: File) {
    if file.bytes.len() > MOST {
        return;
    }
    kept(|all| {
        all.files.retain(|f| f.id != file.id);
        all.files.push_back(file);
        while all.files.iter().map(|f| f.bytes.len()).sum::<usize>() > MOST {
            // The oldest, but not the one that somebody is at.
            let at = all.at.as_deref();
            let goes = all.files.iter().position(|f| Some(&*f.id) != at);
            all.files.remove(goes.unwrap_or(0));
        }
    });
}

/// Nobody is at a RAW photo any more.
pub fn forget() {
    kept(|all| *all = Kept::default());
}
