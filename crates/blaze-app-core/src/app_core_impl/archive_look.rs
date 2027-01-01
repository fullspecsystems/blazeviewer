//! **What's in the archive on screen** (task #419): the look at its table of contents, for the card that stands in for it. On a worker, and called off when somebody goes on. What
//! it found is kept in memory only.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError};

use blaze_source::{ArchiveKind, OpenError, OpenProgress};

use super::*;
use crate::archive_card::Inside;
use crate::readers::{Place, Readers};

/// What the card can say about the contents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Contents {
    /// Nothing, so it's the card with only the picture and the name: the archive has no table of contents, or it can't be read.
    #[default]
    Unknown,
    /// Somebody is looking.
    Coming,
    Known(Arc<Inside>),
    /// Even the names are encrypted.
    Encrypted,
    /// Its table of contents can't be made out.
    Damaged,
}

impl Contents {
    /// What the card says in place of the names.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Contents::Encrypted => {
                Some("The names in here are encrypted. Opening it asks for the password.")
            }
            Contents::Damaged => {
                Some("What's in here can't be read. It may be damaged, or still being copied.")
            }
            _ => None,
        }
    }

    /// Whether the card has a padlock: the names or some of the files are encrypted.
    pub fn is_locked(&self) -> bool {
        match self {
            Contents::Encrypted => true,
            Contents::Known(inside) => inside.locked,
            _ => false,
        }
    }

    /// Whether the card has an Open button. An archive with nothing that Blaze can show has nothing to open.
    pub fn can_be_opened(&self) -> bool {
        !matches!(self, Contents::Known(inside) if !inside.opens)
    }
}

/// An archive as it was in the listing: another file with its name has another size, nearly always.
type Which = (PathBuf, Option<u64>);

struct Looking {
    at: Which,
    answer: Receiver<Contents>,
    progress: Arc<OpenProgress>,
    off: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct ArchiveLook {
    known: HashMap<Which, Contents>,
    looking: Option<Looking>,
    readers: Readers,
}

/// Enough for going back and forth among archives.
const KEPT: usize = 64;

impl ArchiveLook {
    /// It's another file now.
    pub(super) fn forget(&mut self, path: &Path) {
        self.known.retain(|(known, _), _| known != path);
        if self.looking.as_ref().is_some_and(|l| l.at.0 == path) {
            self.stop();
        }
    }

    fn stop(&mut self) {
        if let Some(l) = self.looking.take() {
            l.progress.request_cancel();
            l.off.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn begin(&mut self, at: Which, kind: ArchiveKind) {
        let (tell, answer) = std::sync::mpsc::channel();
        let progress = Arc::new(OpenProgress::new());
        let off = Arc::<AtomicBool>::default();
        let (path, theirs) = (at.0.clone(), progress.clone());
        self.readers.run(Place::of(&at.0), off.clone(), move || {
            let _ = tell.send(look(&path, kind, &theirs));
        });
        self.looking = Some(Looking {
            at,
            answer,
            progress,
            off,
        });
    }
}

impl Drop for ArchiveLook {
    fn drop(&mut self) {
        self.stop();
    }
}

fn look(path: &Path, kind: ArchiveKind, progress: &OpenProgress) -> Contents {
    // Reading only the end of it would download all of it.
    if crate::browse_counts::only_in_the_cloud(path) {
        return Contents::Unknown;
    }
    match blaze_source::contents(path, kind, progress) {
        Ok(files) => {
            let mut inside = Inside::of(&files);
            // A ZIP's FILE_ID.DIZ (task #173): one small file more, unless somebody has gone on.
            if !progress.is_cancelled() {
                inside.diz = crate::scene_art::diz_of(path, kind, &files);
            }
            Contents::Known(Arc::new(inside))
        }
        Err(OpenError::PasswordRequired) => Contents::Encrypted,
        Err(OpenError::Corrupt(_)) => Contents::Damaged,
        Err(_) => Contents::Unknown,
    }
}

impl AppCore {
    /// The archive on screen, if it can say what's in it.
    fn archive_to_look_into(&self) -> Option<(Which, ArchiveKind)> {
        let item = self.displayed_item.filter(|_| self.door_presented())?;
        let kind = self.item_archive_kind(item)?;
        let path = self.source.path(item).filter(|_| kind.has_contents())?;
        Some(((path.to_path_buf(), self.source.size_hint(item)), kind))
    }

    /// What its card says about the contents.
    pub(super) fn archive_contents(&self) -> Contents {
        let Some((at, _)) = self.archive_to_look_into() else {
            return Contents::Unknown;
        };
        let known = self.archive_look.known.get(&at).cloned();
        known.unwrap_or(Contents::Coming)
    }

    /// The `FILE_ID.DIZ` of the ZIP on screen (task #173), once somebody has stopped at it and a worker has looked. Its pixels are shared, so asking is cheap,
    /// and the same look gives the same ones.
    pub fn door_diz(&self) -> Option<crate::scene_art::Diz> {
        match self.archive_contents() {
            Contents::Known(inside) => inside.diz.clone(),
            _ => None,
        }
    }

    /// One step of the look, for a host's tests: the core's tick does the same, among everything else.
    #[doc(hidden)]
    pub fn look_into_the_archive_on_screen(&mut self) {
        self.tick_archive_look(self.now);
    }

    /// Look into the archive on screen. While somebody holds a key and archives fly by, nobody looks into any.
    pub(super) fn tick_archive_look(&mut self, now: Instant) -> Option<Instant> {
        let here = self.archive_to_look_into();
        let look = &mut self.archive_look;
        if let Some(l) = &look.looking {
            let news = match l.answer.try_recv() {
                Ok(found) => Some(found),
                Err(TryRecvError::Disconnected) => Some(Contents::Unknown),
                Err(TryRecvError::Empty) => None,
            };
            let ours = here.as_ref().is_some_and(|(at, _)| *at == l.at);
            match news {
                Some(found) => {
                    if look.known.len() >= KEPT {
                        look.known.clear();
                    }
                    let l = look.looking.take().expect("it was there");
                    look.known.insert(l.at, found);
                    if ours {
                        self.emit_panels_changed();
                    }
                }
                None if ours => return Some(now + self.frame_interval),
                None => look.stop(),
            }
        }
        let (at, kind) = here?;
        if self.archive_look.known.contains_key(&at) {
            return None;
        }
        if self.held_nav().is_none() {
            self.archive_look.begin(at, kind);
        }
        Some(now + self.frame_interval)
    }
}

#[cfg(test)]
#[path = "archive_look_tests.rs"]
mod tests;
