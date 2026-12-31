//! The size of a folder in Browse's Size column, and Calculate Size (task #365). The rules are in [`crate::folder_size`].

use super::*;
use crate::browse::SortBy;
use crate::folder_size::{place_of, work, Added, Adding, By, Reins, Sum};
use crate::readers::Place as Drive;
use std::sync::atomic::Ordering;
use std::sync::mpsc::TryRecvError;

/// How many folders are added up in one go, so that those that have come into view meanwhile are soon next.
const AT_ONCE: usize = 8;
/// So long each folder gets at first, and most need far less. Those that need more are next when all others in view have a size.
const FIRST_TRY: Duration = Duration::from_secs(1);
/// And that's the most, on the computer's own disk and on another one, which may be old and slow.
const HERE: Duration = Duration::from_secs(60);
const ELSEWHERE: Duration = Duration::from_secs(10);
/// Sorting by size needs the sizes of all folders, and not only of those in view. Beyond this many, the rest stay at the end.
const FOR_SORTING: usize = 2_000;
/// When somebody waits this long, Blaze says what it's doing.
const SAYS_SO: Duration = Duration::from_millis(400);

impl AppCore {
    /// How large a row's folder is, if that's known.
    pub(super) fn folder_size(&self, folder: &crate::browse_folder::Folder) -> Option<u64> {
        folder.size.or_else(|| self.browse.sizes.of(folder.at()))
    }

    /// The host says whether its list shows sizes at all: there's a Size column, and room for it.
    pub fn browse_sizes_in_sight(&mut self, are: bool) {
        self.browse.sizes.out_of_sight = !are;
    }

    /// Take in the sizes there are, and add up the folders in view that have none. Whether there's a new one.
    pub(super) fn tick_browse_sizes(&mut self) -> bool {
        let held = self.held_nav().is_some();
        let before = self.browse.sizes.told;
        if let Some(mut adding) = self.browse.sizes.adding.take() {
            adding.rests.store(held, Ordering::Relaxed);
            let elsewhere = adding.by == By::Itself && adding.place != self.browse.place;
            if !elsewhere && self.take_sizes(&mut adding) {
                self.browse.sizes.adding = Some(adding);
            }
        }
        if !held && self.browse.sizes.adding.is_none() {
            self.add_up_folders();
        }
        self.browse.sizes.told != before
    }

    /// Whether some are still to come.
    fn take_sizes(&mut self, adding: &mut Adding) -> bool {
        let now = self.now;
        let done = loop {
            let sizes = &mut self.browse.sizes;
            match adding.answers.try_recv() {
                Ok((at, added, took)) => {
                    adding.about.retain(|(f, _)| *f != at);
                    match added {
                        Added::Up(sum) => {
                            adding.total.bytes = adding.total.bytes.saturating_add(sum.bytes);
                            adding.total.files += sum.files;
                            adding.total.more |= sum.more;
                            sizes.learn(at, adding.when, Some(sum), (now, took));
                        }
                        Added::OutOfTime if !adding.slow => _ = sizes.slow.insert(at),
                        Added::OutOfTime | Added::Unknown => {
                            adding.total.more = true;
                            sizes.learn(at, adding.when, None, (now, took));
                        }
                        Added::CalledOff => {}
                    }
                }
                Err(e) => break e == TryRecvError::Disconnected,
            }
        };
        if adding.by == By::Itself {
            if done {
                // Whatever has no answer now never gets one, and isn't asked for again and again.
                for (left, _) in std::mem::take(&mut adding.about) {
                    let nothing = (now, Duration::ZERO);
                    let sizes = &mut self.browse.sizes;
                    sizes.learn(left, adding.when, None, nothing);
                }
            }
            return !done;
        }
        if done {
            self.browse.sizes.told += 1;
            self.show_toast(&calculated(&adding.asked_for, adding.total));
            return false;
        }
        // The number grows in the list meanwhile.
        let so_far = |(_, r): &(PathBuf, Reins)| r.so_far.load(Ordering::Relaxed);
        let so_far = adding.about.iter().map(so_far).sum::<u64>() + adding.total.bytes;
        if std::mem::replace(&mut self.browse.sizes.so_far, so_far) != so_far {
            self.browse.sizes.told += 1;
        }
        if !adding.said_so && now.saturating_duration_since(adding.began) >= SAYS_SO {
            adding.said_so = true;
            let what = named(&adding.asked_for);
            self.show_toast(&format!("Calculating the size of {what}…"));
        }
        true
    }

    fn add_up_folders(&mut self) {
        let Some(rows) = self.browse_rows().cloned() else {
            return;
        };
        let (Some(listing), Some(view)) = (rows.listing(), self.browse.tiles.in_view) else {
            return;
        };
        let (version, clock) = (self.browse.version, self.now);
        let b = &mut self.browse;
        let sizes = &mut b.sizes;
        let now = sizes.now(b.tiles.listing);
        let all = b.sort.by == SortBy::Size;
        if sizes.out_of_sight && !all {
            return;
        }
        let plan = (version, view.first, view.last, now, all);
        if sizes.planned == Some(plan) && sizes.due.is_none_or(|due| clock < due) {
            return;
        }
        sizes.due = None;
        let end = rows.entries.len().min(view.last.saturating_add(1));
        let in_view = rows.entries.get(view.first..end).unwrap_or_default();
        let more = rows.entries.iter().take(if all { FOR_SORTING } else { 0 });
        let (mut quick, mut slow) = (Vec::new(), None);
        for &entry in in_view.iter().chain(more) {
            let Some(folder) = listing.folder(entry).and_then(|f| f.on_disk()) else {
                continue;
            };
            if quick.iter().any(|f| f == folder) || !sizes.is_old(folder, now, clock) {
                continue;
            }
            if sizes.slow.contains(folder) {
                slow.get_or_insert_with(|| folder.to_path_buf());
            } else {
                quick.push(folder.to_path_buf());
            }
            if quick.len() == AT_ONCE {
                break;
            }
        }
        if quick.is_empty() {
            if slow.is_none() {
                sizes.planned = Some(plan);
            }
            // The rows move when there's something to go by, and not with every single size.
            if all && std::mem::replace(&mut sizes.sorted, sizes.told) != sizes.told {
                self.ask_browse();
            }
        }
        let (ask, is_slow) = match (quick.is_empty(), slow) {
            (false, _) => (quick, false),
            (true, Some(slow)) => (vec![slow], true),
            (true, None) => return,
        };
        let limit = match (is_slow, place_of(&ask[0])) {
            (false, _) => FIRST_TRY,
            (true, Drive::Here) => HERE,
            (true, _) => ELSEWHERE,
        };
        self.add_these_up(ask, By::Itself, Some(limit), is_slow);
    }

    fn add_these_up(&mut self, ask: Vec<PathBuf>, by: By, limit: Option<Duration>, slow: bool) {
        let (off, rests) = (Arc::default(), Arc::default());
        let reins = |_: &PathBuf| Reins {
            off: Arc::clone(&off),
            rests: Arc::clone(&rests),
            so_far: Arc::default(),
        };
        let about: Vec<_> = ask.iter().map(|f| (f.clone(), reins(f))).collect();
        let place = place_of(&ask[0]);
        let (tell, answers) = std::sync::mpsc::channel();
        let b = &mut self.browse;
        let work_on = about.clone();
        b.sizes.adding = Some(Adding {
            by,
            about,
            off: off.clone(),
            rests,
            answers,
            when: b.sizes.now(b.tiles.listing),
            place: b.place.clone(),
            began: self.now,
            slow,
            total: Sum::default(),
            asked_for: ask,
            said_so: false,
        });
        b.sizes.readers.run(place, off, move || {
            work(work_on, by, limit, |answer| tell.send(answer).is_ok());
        });
    }

    /// Calculate Size: of everything that's selected, wherever it is and however long it takes. The numbers are in the list, and a message says them, too.
    pub fn browse_calculate_sizes(&mut self) {
        if !self.browse.rows_match() {
            return; // nobody has seen yet what's selected now
        }
        let picked = self.browse_picked();
        if picked.is_empty() {
            let some = self.browse_view().selected > 0;
            return self.show_toast(match some {
                true => "The sizes in here are in the list already",
                false => crate::command_target::NOTHING_SELECTED,
            });
        }
        self.browse.sizes.adding = None;
        self.add_these_up(picked, By::Somebody, None, false);
    }
}

/// “Trip”, or 12 items.
fn named(all: &[PathBuf]) -> String {
    match all {
        [one] => {
            let name = crate::browse_picks::short(&crate::fs_tree::display_name(one));
            format!("“{name}”")
        }
        all => crate::batch::count(all.len(), false),
    }
}

/// The message with the result.
fn calculated(all: &[PathBuf], sum: Sum) -> String {
    let what = named(all);
    if sum == Sum::default() {
        return format!("{what}: no files");
    }
    let files = usize::try_from(sum.files).unwrap_or(usize::MAX);
    let files = match files {
        1 => "1 file".to_string(),
        n => format!("{} files", crate::words::number(n)),
    };
    let size = crate::words::size(sum.bytes);
    if sum.more && sum.bytes == 0 {
        return format!(
            "{what}: the size isn't known. It couldn't be read, or it's only in the cloud."
        );
    }
    match sum.more {
        true => format!("{what}: at least {size} in {files}. Some of it couldn't be read."),
        false => format!("{what}: {size} in {files}"),
    }
}

#[cfg(test)]
#[path = "browse_sizes_tests.rs"]
mod tests;
