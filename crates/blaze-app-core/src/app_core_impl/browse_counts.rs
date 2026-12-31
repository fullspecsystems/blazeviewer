//! The gray number at a folder in Browse: how much somebody would see in there (task #365, the owner, 2026-12-29). The rules are in
//! [`crate::browse_counts`].

use super::*;
use crate::browse_counts::{look, Asking, AT_ONCE};
use crate::readers::Place as Drive;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::TryRecvError;

impl AppCore {
    /// How much is in this row's folder: what the line at the bottom would say in there. `None`: it isn't a folder, or it isn't known.
    pub fn browse_count(&self, row: usize) -> Option<usize> {
        let rows = self.browse_rows()?;
        let (listing, entry) = (rows.listing()?, *rows.entries.get(row)?);
        let folder = listing.folder(entry)?;
        folder.count.or_else(|| self.browse.counts.of(folder.at()))
    }

    /// Take in the numbers there are, and look into the folders in view that have none. Whether there's a new one.
    pub(super) fn tick_browse_counts(&mut self) -> bool {
        // While photos fly by, the drive is theirs.
        if self.held_nav().is_some() {
            self.browse.counts.never_mind();
            return false;
        }
        let b = &mut self.browse;
        let (before, now) = (b.counts.told, b.counts.now(b.tiles.listing));
        if let Some(mut asking) = b.counts.asking.take() {
            let done = loop {
                match asking.answers.try_recv() {
                    Ok((folder, count)) => {
                        asking.about.retain(|f| *f != folder);
                        b.counts.learn(folder, asking.when, count);
                    }
                    Err(e) => break e == TryRecvError::Disconnected,
                }
            };
            if done {
                // Whatever has no answer now never gets one, and isn't asked for again and again.
                let left = std::mem::take(&mut asking.about);
                left.into_iter()
                    .for_each(|f| b.counts.learn(f, asking.when, None));
                b.counts.planned = None;
            } else {
                b.counts.asking = Some(asking);
            }
        }
        self.look_into_folders(now);
        self.browse.counts.told != before
    }

    fn look_into_folders(&mut self, now: (u64, u64)) {
        let Some(rows) = self.browse_rows().cloned() else {
            return;
        };
        let (Some(listing), Some(view)) = (rows.listing(), self.browse.tiles.in_view) else {
            return;
        };
        let version = self.browse.version;
        let b = &mut self.browse;
        let plan = (version, view.first, view.last, now);
        if b.counts.asking.is_some() || b.counts.planned == Some(plan) {
            return;
        }
        b.counts.planned = Some(plan);
        // Where somebody is, or has been a moment ago, it's known already. That also goes for a folder nobody may look into.
        for (folder, part) in b.parts.iter().filter(|(_, part)| part.whole) {
            b.counts.learn(folder.clone(), now, Some(part.len()));
        }
        let end = rows.entries.len().min(view.last.saturating_add(1));
        let in_view = rows.entries.get(view.first..end).unwrap_or_default();
        // For one in an archive nobody asks a drive. Its number comes with it.
        let folders = in_view.iter().filter_map(|&e| listing.folder(e)?.on_disk());
        let old = folders.filter(|f| b.counts.is_old(f, now));
        let above = |path: &Path| path.parent().map(Drive::to_list);
        let mut drive = None;
        let mut ask: Vec<PathBuf> = Vec::new();
        for folder in old {
            let its = above(folder);
            if *drive.get_or_insert_with(|| its.clone()) == its {
                ask.push(folder.to_path_buf());
            }
            if ask.len() == AT_ONCE {
                break;
            }
        }
        let Some(drive) = drive.flatten() else {
            return;
        };
        let (tell, answers) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let (stop, shown) = (off.clone(), self.settings.browse_shown());
        #[cfg(test)]
        let test_read = b.read.clone();
        b.counts.asking = Some(Asking {
            about: ask.clone(),
            when: now,
            off: off.clone(),
            answers,
            asked: self.now,
        });
        self.tree_readers.run(drive, off, move || {
            let count = |folder: &Path| {
                #[cfg(test)]
                if let Some(read) = &test_read {
                    return read(folder, shown, &stop).ok().map(|l| l.len());
                }
                let read = crate::browse_folder::read(folder, shown, &stop);
                read.ok().map(|l| l.len())
            };
            let home = std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos"));
            let home = home.map(PathBuf::from);
            look(ask, home, &stop, count, |c| tell.send(c).is_ok());
        });
    }
}

#[cfg(test)]
#[path = "browse_counts_tests.rs"]
mod tests;
