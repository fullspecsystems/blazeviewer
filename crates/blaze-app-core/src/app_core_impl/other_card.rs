//! **A file that Blaze can't show** (task #452): while its row is selected in Browse, a card stands in the viewer and says what it is, with what can be found out about it
//! and a button for its usual program. Before, the photo from earlier stayed there, and the row said one file and the viewer showed another.
//!
//! Only the list leads to such a file, with All Files on: Space goes past it (the owner, 2027-01-02). Selecting one never starts anything. A worker reads the facts
//! ([`crate::file_facts`]), and the words about other programs are those of the double-click ([`crate::elsewhere`]).
//!
//! The photo is still there behind the card, and comes back when the keys are the viewer's again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::SystemTime;

use super::*;
use crate::elsewhere::{card_words, starts_something, Usual};
use crate::file_facts::{kind_by_name, FileFacts, Limits};

/// What a card says.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct OtherCard {
    pub name: String,
    /// "WordPerfect Document".
    pub kind: String,
    /// "84 KB · May 17, 1996". Empty until the disk has answered.
    pub about: String,
    /// "Records", "214".
    pub rows: Vec<(&'static str, String)>,
    /// Empty while nobody knows yet whether it's a text.
    pub note: String,
    /// "Open in LibreOffice". `None`: it isn't opened from here.
    pub open: Option<String>,
}

impl OtherCard {
    /// For a host that isn't written in Rust.
    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The file whose card is in the viewer.
#[derive(Default)]
pub struct Other {
    at: Option<At>,
    /// Another number whenever the card says something else, or there is none any more.
    seq: u64,
}

struct At {
    path: PathBuf,
    before: crate::text_file::proven::Before,
    found: Option<Found>,
    answer: Option<Receiver<Found>>,
    off: Arc<AtomicBool>,
}

impl Drop for At {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Found {
    size: u64,
    /// By this computer's clock, in seconds.
    changed: Option<i64>,
    facts: FileFacts,
    picture: Option<Arc<blaze_decode::DecodedImage>>,
}

fn look(path: &Path, off: &AtomicBool) -> Option<Found> {
    let mut file = std::fs::File::open(path).ok()?;
    let seen = file.metadata().ok().filter(|m| m.is_file())?;
    let since = |t: SystemTime| match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => after.as_secs() as i64,
        Err(before) => -(before.duration().as_secs() as i64),
    };
    let changed = seen.modified().ok().map(since);
    let name = crate::engine::file_name_of(&path.to_string_lossy());
    let mut facts = crate::file_facts::read(&name, seen.len(), &mut file, &Limits::default(), off);
    Some(Found {
        size: seen.len(),
        changed: changed.map(|at| at + crate::dates::local_offset(at)),
        picture: facts.picture.take().and_then(|bytes| small(&bytes)),
        facts,
    })
}

/// A card is 300 points wide, with two or three pixels to each.
const PICTURE: FitBox = FitBox {
    max_width: 720,
    max_height: 600,
};

/// Decoded as the cover of a song is: only what covers are, and nothing that's too large by its own word.
fn small(bytes: &[u8]) -> Option<Arc<blaze_decode::DecodedImage>> {
    let picture = blaze_decode::decode_cover(bytes, Some(PICTURE)).ok()?;
    let plain = picture.format == blaze_decode::PixelFormat::Rgba8;
    plain.then(|| Arc::new(picture))
}

/// "QZX File", for an ending that nobody has a name for.
fn by_ending(name: &str) -> String {
    let ending = Path::new(name).extension().and_then(|e| e.to_str());
    match ending.filter(|e| e.chars().count() <= 8) {
        Some(ending) => format!("{} File", ending.to_uppercase()),
        None => "Unknown File".into(),
    }
}

impl AppCore {
    /// Somebody has stopped at this file, and it's no text either.
    pub(super) fn show_other_card(&mut self, path: PathBuf) {
        let known = |at: &At| at.path == path && (at.found.is_some() || at.answer.is_some());
        if self.other.at.as_ref().is_some_and(known) {
            return;
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let (file, off) = (path.clone(), Arc::<AtomicBool>::default());
        let stop = Arc::clone(&off);
        let place = crate::readers::Place::of(&path);
        self.tree_readers.run(place, Arc::clone(&off), move || {
            if let Some(found) = look(&file, &stop) {
                let _ = tell.send(found);
            }
        });
        self.put_up_a_card(path, Some(answer), off);
    }

    /// From one such file to the next, the card goes along at once with the name, and the photo doesn't flash up between the two. Nothing is read for it: whoever stays gets
    /// the rest, or the text if it is one.
    pub(super) fn other_card_goes_along(&mut self, path: &Path) {
        let Some(at) = &self.other.at else { return };
        if at.path != path {
            self.put_up_a_card(path.to_path_buf(), None, Default::default());
        }
    }

    fn put_up_a_card(
        &mut self,
        path: PathBuf,
        answer: Option<Receiver<Found>>,
        off: Arc<AtomicBool>,
    ) {
        // The window is called what it shows.
        let name = crate::engine::file_name_of(&path.to_string_lossy());
        self.effects.push(contract::CoreEffect::SetTitle(name));
        self.other.at = Some(At {
            path,
            before: self.what_is_looked_at(),
            found: None,
            answer,
            off,
        });
        self.other_says_something_else();
    }

    fn other_says_something_else(&mut self) {
        self.other.seq += 1;
        self.emit_panels_changed();
    }

    /// The photo is what's in the viewer again.
    pub(super) fn leave_other_card(&mut self) {
        if self.other.at.take().is_some() {
            let title = self.displayed_item.map(|item| self.window_title(item));
            let title = title.unwrap_or_else(|| crate::APP_NAME.into());
            self.effects.push(contract::CoreEffect::SetTitle(title));
            self.other_says_something_else();
        }
    }

    /// Each tick of Browse.
    pub(super) fn tick_other_card(&mut self) {
        let Some(at) = &self.other.at else { return };
        let stays = self.browse.visible
            && self.browse.has_keys
            && at.before == self.what_is_looked_at()
            && self.is_at_the_row_of(&at.path);
        if !stays {
            return self.leave_other_card();
        }
        let Some(at) = &mut self.other.at else { return };
        match at.answer.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => {
                (at.found, at.answer) = (Some(found), None);
                self.other_says_something_else();
            }
            Some(Err(TryRecvError::Disconnected)) => at.answer = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
    }

    /// The facts are on their way.
    pub(super) fn other_card_waits(&self) -> bool {
        self.other.at.as_ref().is_some_and(|at| at.answer.is_some())
    }

    pub fn other_card_seq(&self) -> u64 {
        self.other.seq
    }

    /// The file whose card is in the viewer. A host asks its system for the usual program of such a name, and then for the card.
    pub fn other_card_path(&self) -> Option<&Path> {
        self.other.at.as_ref().map(|at| &*at.path)
    }

    pub fn other_card(&self, usual: Usual) -> Option<OtherCard> {
        let at = self.other.at.as_ref()?;
        let name = crate::engine::file_name_of(&at.path.to_string_lossy());
        let found = at.found.as_ref();
        let kind = found.and_then(|f| f.facts.kind).or(kind_by_name(&name));
        let size = found.map(|f| crate::meta::human_bytes(f.size));
        let day = found.and_then(|f| f.changed).map(crate::dates::day);
        let about: Vec<String> = size.into_iter().chain(day).collect();
        let rows = found.into_iter().flat_map(|f| &f.facts.rows);
        // Nobody has looked into it yet, and its name says nothing: it can be a text, which opens in a moment.
        let unsure = kind.is_none() && found.is_none() && at.answer.is_none();
        let (note, open) = match unsure {
            true => Default::default(),
            false => card_words(&name, usual),
        };
        let kind = match (kind, unsure) {
            (Some(kind), _) => kind.to_string(),
            (None, true) => "File".into(),
            (None, false) => by_ending(&name),
        };
        Some(OtherCard {
            kind,
            about: about.join(" · "),
            rows: rows.map(|r| (r.label, r.value.clone())).collect(),
            note,
            open,
            name,
        })
    }

    /// The small picture that its program has put into it, in 8 bits for each of four channels.
    pub fn other_card_picture(&self) -> Option<Arc<blaze_decode::DecodedImage>> {
        self.other.at.as_ref()?.found.as_ref()?.picture.clone()
    }

    /// The card's button. It has said which program it is and that it may remember the file, so nothing more is asked.
    pub fn other_card_open(&mut self, usual: Usual) {
        let Some(path) = self.other_card_path().map(Path::to_path_buf) else {
            return;
        };
        let name = crate::engine::file_name_of(&path.to_string_lossy());
        if usual.program.is_some() && !usual.starts && !starts_something(&name) {
            self.effects.push(contract::CoreEffect::OpenElsewhere(path));
        }
    }

    /// A command from a button or a menu, while a card covers the photo that it's about. The photo comes back. One that does something to the file waits for another
    /// press: nobody has seen which one it would have been. `true`: that's all for this press.
    pub(super) fn is_behind_the_card(&mut self, action: Action) -> bool {
        if self.other.at.is_none() || crate::browse_keys::leaves_the_photo_alone(action) {
            return false;
        }
        self.leave_other_card();
        self.browse_take_keys(false);
        let waits = crate::browse_keys::changes_the_file(action);
        if let (true, Some(item)) = (waits, self.displayed_item) {
            let name = crate::browse_picks::short(self.source.name(item));
            self.show_toast(&format!("“{name}” is in the viewer again"));
        }
        waits
    }
}

#[cfg(test)]
#[path = "other_card_tests.rs"]
mod tests;
