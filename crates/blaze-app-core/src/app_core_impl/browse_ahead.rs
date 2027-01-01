//! Space and Backspace in Browse's list, with All Files on. They go through the viewer's files, and they stop at a file whose name says nothing if it's a
//! text. One that Blaze can't show they go past, as it would only say so (the owner, 2027-01-01). The arrows and a click stop at every row: there somebody
//! has chosen it, perhaps to give it a name or to move it.
//!
//! So the next ones are looked into before anybody presses Space: once somebody stays at a row, a worker reads the first few kilobytes of the unknown files
//! after it, up to the first text. If Space is faster than the worker, it waits for a moment.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::AppCore;
use crate::action::Action;
use crate::blaze_key::BlazeKey;
use crate::browse::Spot;
use crate::browse_folder::Listing;
use crate::readers::{Place, Readers};
use crate::text_file::proven;
use crate::Nav;

/// So many unknown files in a row are looked into. After that Space goes on to a file that Blaze knows.
const MOST: usize = 32;
/// No more rows than that are gone through for it. A folder can have a hundred thousand files that Blaze doesn't know.
const FARTHEST: isize = 1000;
/// Nobody reads anything for somebody who only goes past.
const STAYS: Duration = Duration::from_millis(120);
/// Space waits no longer than that for a slow drive.
const WAITS: Duration = Duration::from_millis(250);

/// What comes after the row where somebody is, in the direction they go.
pub(crate) struct Ahead {
    /// The rows that this is about, and the one they're at.
    rows: Arc<[usize]>,
    at: usize,
    id: String,
    /// Which rows were selected.
    picks: u64,
    on: bool,
    since: Instant,
    /// The unknown files that follow each other right after it, the nearest first.
    unknown: Vec<PathBuf>,
    /// How many rows further the first file is that Blaze knows, if no folder comes before it.
    known: Option<usize>,
    answer: Option<Receiver<Option<usize>>>,
    /// How many rows further the first text among the unknown ones is.
    told: Option<Option<usize>>,
    /// Somebody has pressed the key and waits.
    wanted: Option<Instant>,
    off: Arc<AtomicBool>,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.off.store(true, Ordering::Relaxed);
    }
}

impl Ahead {
    /// Since when somebody waits for it, or it waits to begin. `None`: there's nothing more to come.
    pub fn waits(&self) -> Option<Instant> {
        self.told.is_none().then_some(self.since)
    }

    fn steps(&self, n: usize) -> isize {
        if self.on {
            n as isize
        } else {
            -(n as isize)
        }
    }

    fn begin(&mut self, readers: &Readers) {
        if self.told.is_some() || self.answer.is_some() {
            return;
        }
        let Some(first) = self.unknown.first() else {
            self.told = Some(None);
            return;
        };
        let (tell, answer) = mpsc::channel();
        let (files, off) = (self.unknown.clone(), Arc::clone(&self.off));
        readers.run(Place::of(first), Arc::clone(&self.off), move || {
            let is_text = |file: &PathBuf| {
                // Nobody waits any more, and nothing else is read.
                if off.load(Ordering::Relaxed) {
                    return false;
                }
                proven::look(file);
                proven::is_a_text(file)
            };
            let _ = tell.send(files.iter().position(is_text).map(|n| n + 1));
        });
        self.answer = Some(answer);
    }

    fn hear(&mut self) {
        let Some(answer) = &self.answer else { return };
        match answer.try_recv() {
            Ok(text) => self.told = Some(text),
            Err(TryRecvError::Disconnected) => self.told = Some(None),
            Err(TryRecvError::Empty) => return,
        }
        self.answer = None;
    }
}

/// A file whose name says nothing, also one that somebody has looked into before. The viewer's deck may not have that one yet.
fn is_unknown(listing: &Listing, entry: usize) -> bool {
    let unnamed = || listing.path(entry).is_some_and(proven::is_an_unnamed_text);
    listing.is_other(entry) || listing.item(entry).is_some() && unnamed()
}

impl AppCore {
    /// What comes after the row where the list is now.
    fn whats_ahead(&self, on: bool) -> Option<Ahead> {
        let rows = self.browse_rows()?;
        let listing = rows.listing()?;
        let focus = self.browse.focus.as_ref()?;
        let at = rows.row_of(focus.entry)?;
        // A text that the viewer has by now comes when it's its turn there.
        let is_the_viewers = |entry: usize| {
            let id = || listing.path(entry).map(super::compare::path_id);
            let spot = id().map(|id| Spot { entry, id });
            spot.is_some_and(|spot| self.browse_item(&spot).is_some())
        };
        let (mut unknown, mut known) = (Vec::new(), None);
        for n in 1..=FARTHEST {
            let next = at.checked_add_signed(if on { n } else { -n });
            let Some(&entry) = next.and_then(|n| rows.entries.get(n)) else {
                break;
            };
            if listing.item(entry).is_none() {
                break; // a folder
            }
            if !is_unknown(listing, entry) || !listing.is_other(entry) && is_the_viewers(entry) {
                known = Some(n.unsigned_abs());
                break;
            }
            if unknown.len() < MOST {
                unknown.extend(listing.path(entry).map(PathBuf::from));
            }
        }
        Some(Ahead {
            rows: Arc::clone(&rows.entries),
            at,
            id: focus.id.clone(),
            picks: self.browse.picks.changes,
            on,
            since: self.now,
            unknown,
            known,
            answer: None,
            told: None,
            wanted: None,
            off: Arc::default(),
        })
    }

    /// Whether it's still about the row where the list is, and about the same rows.
    fn is_ahead_of_here(&self, ahead: &Ahead) -> bool {
        let focus = self.browse.focus.as_ref();
        let here = self.browse_rows().zip(focus).is_some_and(|(rows, focus)| {
            Arc::ptr_eq(&rows.entries, &ahead.rows) && rows.row_of(focus.entry) == Some(ahead.at)
        });
        here && self.browse.rows_match() && self.browse.picks.changes == ahead.picks
    }

    /// Whether Space goes by what's in the list at all: it lists everything, and nothing plays.
    fn space_looks_ahead(&self) -> bool {
        self.list_has_the_keys()
            && crate::text_file::enabled()
            && self.sees_all_files()
            && !self.space_toggles_video()
            && self.browse.rows_match()
    }

    /// Whether the row where the list is has the file on the screen, or one that the viewer doesn't have. `None`: neither of them.
    fn is_at_the_viewers(&self) -> Option<bool> {
        let row = self.browse_view().focus.and_then(|r| self.browse_row(r))?;
        if row.here {
            return Some(true);
        }
        let (rows, at) = self.browse_rows().zip(self.browse.focus.as_ref())?;
        is_unknown(rows.listing()?, at.entry).then_some(false)
    }

    /// Space only adds stops to the viewer's own way. So what it comes to next in the list has to be what the viewer comes to next as well: it goes another way when
    /// the list is sorted differently, or when it goes through the checked files only. Without that, Space went back and forth between two files.
    fn goes_the_viewers_way(&self, ahead: &Ahead) -> bool {
        let Some(n) = ahead.known else {
            return true; // nothing else comes in the list
        };
        let next = match self.among_selected() {
            true => (self.playlist.current()).and_then(|at| self.selection.step(at, !ahead.on)),
            false => self.playlist.beside(!ahead.on),
        };
        let row = ahead.at.checked_add_signed(ahead.steps(n));
        let in_list = || {
            let rows = self.browse_rows()?;
            rows.listing()?.path(*rows.entries.get(row?)?)
        };
        next.and_then(|i| self.source.path(i)) == in_list()
    }

    /// Space or Backspace. `false`: it's the viewer's, which goes its own way through its deck, also from photo to photo while the key is held.
    pub(super) fn browse_steps_to_an_unknown_file(&mut self, on: bool) -> bool {
        // One press is still waiting. As in the viewer, the next one counts when that has arrived.
        if let Some(waits) = self.browse.ahead.as_mut().filter(|a| a.wanted.is_some()) {
            if waits.on != on {
                waits.wanted = None;
            }
            return true;
        }
        self.browse.goes_back = !on;
        if !self.space_looks_ahead() {
            return false;
        }
        let Some(viewers) = self.is_at_the_viewers() else {
            return false; // a file of the viewer's that isn't on the screen
        };
        let fits = |a: &Ahead| a.on == on && self.is_ahead_of_here(a);
        if !self.browse.ahead.as_ref().is_some_and(fits) {
            self.browse.ahead = self.whats_ahead(on);
        }
        let Some(ahead) = &self.browse.ahead else {
            return false;
        };
        if viewers && !self.goes_the_viewers_way(ahead) {
            return false;
        }
        let Some(ahead) = &mut self.browse.ahead else {
            return false;
        };
        ahead.begin(&self.tree_readers);
        ahead.hear();
        if let Some(text) = ahead.told {
            return self.goes_to(text);
        }
        ahead.wanted = Some(self.now);
        true
    }

    /// To the text that's so many rows further, or to the next file that Blaze knows. `false`: that's the viewer's to do.
    fn goes_to(&mut self, text: Option<usize>) -> bool {
        let viewers = self.is_at_the_viewers();
        let Some(ahead) = self.browse.ahead.take() else {
            return false;
        };
        let known = ahead.known.filter(|_| viewers == Some(false));
        let Some(n) = text.or(known) else {
            return false;
        };
        self.browse_move_focus(ahead.steps(n));
        match text.and_then(|n| ahead.unknown.get(n - 1)) {
            // A worker has looked into it already, so it shows at once.
            Some(file) => self.look_into_at_once(file.clone()),
            None => self.browse_look(),
        }
        self.emit_panels_changed();
        true
    }

    /// The answer to a key that somebody has pressed before.
    fn go_ahead(&mut self, text: Option<usize>) {
        let on = self.browse.ahead.as_ref().is_some_and(|a| a.on);
        if !self.goes_to(text) {
            self.advance(if on { Nav::Forward } else { Nav::Backward });
        }
    }

    /// The system repeats a key whose press was taken here, so somebody holds it. From now on it's the viewer's: photo after photo, as if it had had the press.
    pub(super) fn browse_key_is_held(&mut self, key: BlazeKey, action: Action) {
        if self.browse.step_key.take() != Some(key) {
            return;
        }
        if let Some(ahead) = &mut self.browse.ahead {
            ahead.wanted = None;
        }
        if !self.folder_plays() {
            self.held.insert(key, action);
            self.hold_start = Some(
                (self.now)
                    .checked_sub(self.initial_delay)
                    .unwrap_or(self.now),
            );
        }
    }

    /// With every look at Browse. Costs nothing while photos go by.
    pub(super) fn tick_browse_ahead(&mut self) {
        let asks = self.browse.has_keys && self.held_nav().is_none();
        if !asks || !self.space_looks_ahead() {
            self.browse.ahead = None;
            return;
        }
        let on = !self.browse.goes_back;
        let fits = |a: &Ahead| self.is_ahead_of_here(a);
        if !self.browse.ahead.as_ref().is_some_and(fits) {
            let old = self.browse.ahead.take();
            self.browse.ahead = self.whats_ahead(on);
            // The list was read again, and it's the same file: the key still counts.
            if let Some((old, new)) = old.as_ref().zip(self.browse.ahead.as_mut()) {
                let same = old.id == new.id && old.on == new.on && old.picks == new.picks;
                new.wanted = old.wanted.filter(|_| same);
            }
        }
        let now = self.now;
        let Some(ahead) = &mut self.browse.ahead else {
            return;
        };
        if ahead.unknown.is_empty() {
            ahead.told = Some(None);
        }
        if ahead.wanted.is_some() || now.saturating_duration_since(ahead.since) >= STAYS {
            ahead.begin(&self.tree_readers);
        }
        ahead.hear();
        let Some(pressed) = ahead.wanted else { return };
        let late = now.saturating_duration_since(pressed) >= WAITS;
        if let Some(text) = ahead.told.or(late.then_some(None)) {
            self.go_ahead(text);
        }
    }
}
