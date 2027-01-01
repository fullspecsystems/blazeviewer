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
use crate::browse_folder::Listing;
use crate::readers::{Place, Readers};
use crate::text_file::proven;
use crate::Nav;

/// So many unknown files in a row are looked into. After that Space goes on to a file that Blaze knows.
const MOST: usize = 32;
/// Nobody reads anything for somebody who only goes past.
const STAYS: Duration = Duration::from_millis(120);
/// Space waits no longer than that for a slow drive.
const WAITS: Duration = Duration::from_millis(250);

/// What comes after the row where somebody is, in the direction they go.
pub(crate) struct Ahead {
    /// The rows that this is about, and the one they're at.
    rows: Arc<[usize]>,
    at: usize,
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
        let at = rows.row_of(self.browse.focus.as_ref()?.entry)?;
        let (mut unknown, mut known) = (Vec::new(), None);
        for n in 1.. {
            let next = at.checked_add_signed(if on { n } else { -n });
            let Some(&entry) = next.and_then(|n| rows.entries.get(n)) else {
                break;
            };
            if listing.item(entry).is_none() {
                break; // a folder
            }
            if !is_unknown(listing, entry) {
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

    /// Whether it's still about the row where the list is.
    fn is_ahead_of_here(&self, ahead: &Ahead) -> bool {
        let focus = self.browse.focus.as_ref();
        let here = self.browse_rows().zip(focus).is_some_and(|(rows, focus)| {
            Arc::ptr_eq(&rows.entries, &ahead.rows) && rows.row_of(focus.entry) == Some(ahead.at)
        });
        here && self.browse.rows_match()
    }

    /// Whether Space goes by what's in the list at all: it lists everything, and nothing plays.
    fn space_looks_ahead(&self) -> bool {
        self.list_has_the_keys()
            && crate::text_file::enabled()
            && self.sees_all_files()
            && !self.space_toggles_video()
            && self.browse.rows_match()
    }

    /// Space or Backspace. `false`: it's the viewer's, which goes its own way through its deck, also from photo to photo while the key is held.
    pub(super) fn browse_steps_to_an_unknown_file(&mut self, on: bool) -> bool {
        // Pressed again before the answer to the last one was there: that one goes on without it.
        if self
            .browse
            .ahead
            .as_ref()
            .is_some_and(|a| a.wanted.is_some())
        {
            self.go_ahead(None);
        }
        self.browse.goes_back = !on;
        if !self.space_looks_ahead() {
            return false;
        }
        let row = self.browse_view().focus;
        let here = row
            .and_then(|row| self.browse_row(row))
            .is_some_and(|r| r.here);
        let unknown = || {
            let (rows, at) = self.browse_rows().zip(self.browse.focus.as_ref())?;
            Some(is_unknown(rows.listing()?, at.entry))
        };
        if !here && unknown() != Some(true) {
            return false; // a file of the viewer's that isn't on the screen
        }
        let fits = |a: &Ahead| a.on == on && self.is_ahead_of_here(a);
        if !self.browse.ahead.as_ref().is_some_and(fits) {
            self.browse.ahead = self.whats_ahead(on);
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
        let Some(ahead) = self.browse.ahead.take() else {
            return false;
        };
        let from_unknown = (self.browse_rows())
            .and_then(|rows| Some(is_unknown(rows.listing()?, *rows.entries.get(ahead.at)?)))
            .unwrap_or(false);
        let Some(n) = text.or(ahead.known.filter(|_| from_unknown)) else {
            return false;
        };
        self.browse_move_focus(if ahead.on { n as isize } else { -(n as isize) });
        self.browse_look();
        if text.is_some() {
            // Somebody has looked into it already, so it shows at once.
            if let Some((_, since)) = &mut self.browse.lands {
                *since = since.checked_sub(STAYS).unwrap_or(*since);
            }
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

    /// The key is held now, or somebody does something else: nobody waits for an answer any more.
    pub(super) fn browse_wants_no_step(&mut self) {
        if let Some(ahead) = &mut self.browse.ahead {
            ahead.wanted = None;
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
            self.browse.ahead = self.whats_ahead(on);
        }
        let now = self.now;
        let Some(ahead) = &mut self.browse.ahead else {
            return;
        };
        if ahead.unknown.is_empty() {
            ahead.told = Some(None);
        }
        if now.saturating_duration_since(ahead.since) >= STAYS {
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
