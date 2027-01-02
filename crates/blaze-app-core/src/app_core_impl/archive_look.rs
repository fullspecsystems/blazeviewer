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

/// What a look found, and in which version of the file. Another file can be put under the same name at any time, even one of the same size, and
/// then this is about the old one: a card that says what the old one had in it leads somebody to move or delete the new one (the review of
/// 2027-01-01). So it's only shown as confirmed once a worker has asked the disk whether the file is still that one.
struct Known {
    contents: Contents,
    /// The file as it was before it was read. `None`: the disk didn't say, or the file was changed while it was read. Then it's looked into
    /// again the next time.
    was: Option<blaze_source::Revision>,
}

/// What a worker says about the archive on screen.
enum Answer {
    /// It's still the file that was looked into before.
    Same,
    Found(Contents, Option<blaze_source::Revision>),
}

struct Looking {
    at: Which,
    /// The deck it was asked for. An answer confirms the card of that one only.
    deck: u64,
    answer: Receiver<Answer>,
    progress: Arc<OpenProgress>,
    off: Arc<AtomicBool>,
    /// When it began, or last got on with its reading, and how far it had got then.
    since: Instant,
    done: u64,
}

/// So long may a worker say nothing and get nowhere before the card stops waiting for it ([`ArchiveLook::gave_up`]). One question to a
/// drive that's there takes a moment, and a long table of contents on a slow share counts up as it's read.
const QUIET: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct ArchiveLook {
    known: HashMap<Which, Known>,
    looking: Option<Looking>,
    /// The archive on screen, once a worker has said that what's known is about the file that's there now: for as long as it stays on screen in
    /// this deck. Whoever comes back to it asks again.
    confirmed: Option<(Which, u64)>,
    /// The archive on screen whose drive didn't answer in time: for as long as it stays on screen in this deck, its card says that nobody
    /// knows what's in it, and nobody asks again. A silence is never taken for "it's the same file": what was remembered is forgotten.
    gave_up: Option<(Which, u64)>,
    readers: Readers,
}

/// Enough for going back and forth among archives.
const KEPT: usize = 64;

impl ArchiveLook {
    /// It's another file now.
    pub(super) fn forget(&mut self, path: &Path) {
        self.known.retain(|(known, _), _| known != path);
        if self.confirmed.as_ref().is_some_and(|(at, _)| at.0 == path) {
            self.confirmed = None;
        }
        if self.gave_up.as_ref().is_some_and(|(at, _)| at.0 == path) {
            self.gave_up = None;
        }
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

    /// `was`: the file that what's in memory is about. If it's still that one, nothing is read.
    fn begin(
        &mut self,
        (at, deck): (Which, u64),
        kind: ArchiveKind,
        was: Option<blaze_source::Revision>,
        now: Instant,
    ) {
        let (tell, answer) = std::sync::mpsc::channel();
        let progress = Arc::new(OpenProgress::new());
        let off = Arc::<AtomicBool>::default();
        let (path, theirs) = (at.0.clone(), progress.clone());
        self.readers.run(Place::of(&at.0), off.clone(), move || {
            let _ = tell.send(confirm_or_look(&path, kind, &theirs, was));
        });
        self.looking = Some(Looking {
            at,
            deck,
            answer,
            progress,
            off,
            since: now,
            done: 0,
        });
    }
}

impl Drop for ArchiveLook {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Asks the disk whether the archive is still the file `was`, and looks into it if it isn't, or if that can't be told. What's found is kept
/// with the file as it was before the first byte was read. If it's another one after the last, the names and the `FILE_ID.DIZ` may be two
/// files', and nothing of them is kept.
fn confirm_or_look(
    path: &Path,
    kind: ArchiveKind,
    progress: &OpenProgress,
    was: Option<blaze_source::Revision>,
) -> Answer {
    use blaze_source::Revision;
    let before = Revision::at(path).ok();
    if was.zip(before).is_some_and(|(was, now)| was.holds(&now)) {
        return Answer::Same;
    }
    let found = look(path, kind, progress);
    let after = Revision::at(path).ok();
    match before
        .zip(after)
        .is_some_and(|(before, after)| !before.is_another(&after))
    {
        true => Answer::Found(found, before),
        false => Answer::Found(Contents::Unknown, None),
    }
}

fn look(path: &Path, kind: ArchiveKind, progress: &OpenProgress) -> Contents {
    // Reading only the end of it would download all of it.
    if crate::browse_counts::only_in_the_cloud(path) {
        return Contents::Unknown;
    }
    match blaze_source::contents(
        path,
        kind,
        &crate::scan::is_supported_archive_entry,
        progress,
    ) {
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
        let look = &self.archive_look;
        if look.gave_up.as_ref() == Some(&(at.clone(), self.content_gen)) {
            return Contents::Unknown;
        }
        let known = look.known.get(&at);
        known.map_or(Contents::Coming, |known| known.contents.clone())
    }

    /// The `FILE_ID.DIZ` of the ZIP on screen (task #173), once somebody has stopped at it and a worker has looked. Its pixels are shared, so asking is cheap,
    /// and the same look gives the same ones.
    pub fn door_diz(&self) -> Option<crate::scene_art::Diz> {
        match self.archive_contents() {
            Contents::Known(inside) => inside.diz.clone(),
            _ => None,
        }
    }

    /// Whether the card on screen is from memory and nobody has asked the disk yet whether the archive is still the
    /// one it was about. Nothing is done with the file until then.
    pub fn archive_card_is_unconfirmed(&self) -> bool {
        let Some((at, _)) = self.archive_to_look_into() else {
            return false;
        };
        let look = &self.archive_look;
        // For this deck: what was confirmed for the one before says nothing about this stay.
        let confirmed =
            (look.confirmed.as_ref()).is_some_and(|c| *c == (at.clone(), self.content_gen));
        look.known.contains_key(&at) && !confirmed
    }

    /// The same, asked by a file's path: whether the card on screen is this archive's and isn't confirmed. Every command that takes files
    /// otherwise than as "the one on screen" asks here about each of its files: the checked ones, a row's, and the archive that P goes into.
    pub(super) fn card_is_unconfirmed_for(&self, path: &Path) -> bool {
        let here = self.archive_to_look_into();
        here.is_some_and(|((at, _), _)| at == path) && self.archive_card_is_unconfirmed()
    }

    /// One step of the look, for a host's tests: the core's tick does the same, among everything else.
    #[doc(hidden)]
    pub fn look_into_the_archive_on_screen(&mut self) {
        self.tick_archive_look(self.now);
    }

    /// Look into the archive on screen. While somebody holds a key and archives fly by, nobody looks into any.
    pub(super) fn tick_archive_look(&mut self, now: Instant) -> Option<Instant> {
        let here = self.archive_to_look_into();
        let deck = self.content_gen;
        let look = &mut self.archive_look;
        // Another archive is on screen, or none, or another deck: what was confirmed was about the stay before.
        let stays =
            |(at, of): &(Which, u64)| here.as_ref().is_some_and(|(it, _)| it == at) && *of == deck;
        if !look.confirmed.as_ref().is_some_and(stays) {
            look.confirmed = None;
        }
        if !look.gave_up.as_ref().is_some_and(stays) {
            look.gave_up = None;
        }
        if let Some(l) = &mut look.looking {
            let news = match l.answer.try_recv() {
                Ok(found) => Some(found),
                Err(TryRecvError::Disconnected) => Some(Answer::Found(Contents::Unknown, None)),
                Err(TryRecvError::Empty) => None,
            };
            // It's about the archive on screen, and it was asked for this deck: only then does it confirm the card.
            let here_too = here.as_ref().is_some_and(|(at, _)| *at == l.at);
            let ours = here_too && l.deck == deck;
            match news {
                Some(answer) => {
                    let l = look.looking.take().expect("it was there");
                    // Whether the card has something else to say now. The same file, or the same contents again, changes nothing on it.
                    let (news, holds) = match answer {
                        Answer::Same => (false, look.known.contains_key(&l.at)),
                        Answer::Found(contents, was) => {
                            if look.known.len() >= KEPT {
                                look.known.clear();
                            }
                            let new = Known { contents, was };
                            let same = |old: &Known| old.contents == new.contents;
                            let news = !look.known.get(&l.at).is_some_and(same);
                            look.known.insert(l.at.clone(), new);
                            (news, true)
                        }
                    };
                    if ours && holds {
                        look.confirmed = Some((l.at, deck));
                    }
                    if here_too && news {
                        self.emit_panels_changed();
                    }
                }
                None if ours => {
                    // It's getting on with a long table of contents: that's no silence.
                    let done = l.progress.done();
                    if done != l.done {
                        (l.done, l.since) = (done, now);
                    }
                    if now.saturating_duration_since(l.since) < QUIET {
                        return Some(now + self.frame_interval);
                    }
                    // The drive says nothing. The card stops saying what it remembers, which nobody can vouch for, and says what's true:
                    // that nobody knows what's in there. The worker is left to itself, and whatever it says later isn't taken.
                    let at = l.at.clone();
                    look.stop();
                    look.known.remove(&at);
                    look.gave_up = Some((at, deck));
                    self.emit_panels_changed();
                    return None;
                }
                None => look.stop(),
            }
        }
        let (at, kind) = here?;
        let look = &self.archive_look;
        let same = |stay: &Option<(Which, u64)>| stay.as_ref().is_some_and(|(it, _)| *it == at);
        if same(&look.confirmed) || same(&look.gave_up) {
            return None;
        }
        if self.held_nav().is_none() {
            let was = look.known.get(&at).and_then(|known| known.was);
            self.archive_look.begin((at, deck), kind, was, now);
        }
        Some(now + self.frame_interval)
    }
}

#[cfg(test)]
#[path = "archive_look_tests.rs"]
mod tests;
