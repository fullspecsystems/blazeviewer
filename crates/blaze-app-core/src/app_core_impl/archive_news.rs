//! **Whether the archive that's open is still the one on the disk** (Fabio, 2026-12-31). Its photos are in memory, and they stay. But when another program has put another archive in its
//! place, Browse read the new one's table of contents beside the old one's photos, and listed a mixture of both.
//!
//! The file is looked at when it has been opened, when Blaze's window comes to the front, when somebody goes into it in Browse, and when a photo in it can't be shown: its size and its
//! date, on one of the readers' threads. Then a message says so once, and going into it again, View Folder or Refresh opens it anew.

use super::*;
use crate::file_stamp::FileStamp;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Weak;

/// A program that's writing the file isn't done yet, so it has to look the same twice, this far apart.
const HOLDS_STILL: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct ArchiveNews {
    /// The open archive that this is about.
    of: Option<Weak<dyn ItemSource>>,
    /// What its file was right after it had been opened.
    was: Option<FileStamp>,
    looking: Option<Receiver<Option<FileStamp>>>,
    look: bool,
    /// It was another file, and it's looked at once more then.
    another: Option<(FileStamp, Instant)>,
    changed: bool,
    /// Somebody has pressed Refresh, so they've asked for the new one already and it's opened at once.
    refreshes: bool,
    /// And in the viewer, where nothing is to be seen of it when there's no new one.
    tells: bool,
}

impl ArchiveNews {
    pub(super) fn look_again(&mut self) {
        self.look = !self.changed;
    }

    /// Refresh. Blaze may have been in front all the time, as with a download, and then nobody has looked.
    pub(super) fn refresh(&mut self) {
        self.refreshes = true;
        self.look_again();
    }

    /// The same in the viewer.
    pub(super) fn refresh_and_tell(&mut self) {
        self.refresh();
        self.tells = true;
    }

    #[cfg(test)]
    pub(super) fn is_known(&self) -> bool {
        self.was.is_some()
    }
}

impl AppCore {
    /// The open archive isn't the one on the disk any more.
    pub(super) fn archive_has_changed(&self) -> bool {
        let news = &self.still_there.archive;
        let open = self.archive_scope.as_ref().map(|s| Arc::as_ptr(&s.full));
        let same = |of: &Weak<dyn ItemSource>| {
            open.is_some_and(|open| std::ptr::addr_eq(of.as_ptr(), open))
        };
        news.changed && news.of.as_ref().is_some_and(same)
    }

    /// Open it anew, if it's another one by now. Whether that's so.
    pub(super) fn open_changed_archive(&mut self) -> bool {
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        let Some(archive) = archive.filter(|_| self.archive_has_changed()) else {
            return false;
        };
        self.open_to_look(vec![archive]);
        true
    }

    /// The same for somebody who goes into it from the folder that it's in. The viewer has the same archive afterwards, as far as its path says, and Browse would stay outside.
    pub(super) fn go_into_changed_archive(&mut self) -> bool {
        let opens = self.open_changed_archive();
        if opens {
            self.browse.strayed = false;
            self.browse.viewing = Default::default();
        }
        opens
    }

    /// Look at its file when there's reason to, and take in what a look has found. When to come back.
    pub(super) fn tick_archive_news(&mut self, now: Instant) -> Option<Instant> {
        const SOON: Duration = Duration::from_millis(50);
        let full = self.archive_scope.as_ref().map(|s| Arc::downgrade(&s.full));
        let path = self.archive_on_disk().map(Path::to_path_buf);
        let Some((full, path)) = full.zip(path) else {
            self.still_there.archive = ArchiveNews::default();
            return None;
        };
        let news = &mut self.still_there.archive;
        if !news.of.as_ref().is_some_and(|of| of.ptr_eq(&full)) {
            *news = ArchiveNews {
                of: Some(full),
                look: true,
                ..Default::default()
            };
        }
        if let Some(answer) = &news.looking {
            let stamp = match answer.try_recv() {
                Err(TryRecvError::Empty) => return Some(now + SOON),
                answer => answer.ok().flatten(),
            };
            news.looking = None;
            // Whether it's gone altogether is for `still_there` to say.
            let stamp = stamp?;
            let was = *news.was.get_or_insert(stamp);
            let before = news.another.take();
            if was.looks_like(stamp) {
                news.refreshes = false;
                if std::mem::take(&mut news.tells) {
                    let name = crate::engine::file_name_of(&path.to_string_lossy());
                    let name = crate::browse_picks::short(&name);
                    self.show_toast(&format!("{name} hasn't changed"));
                }
                return None;
            }
            if !before.is_some_and(|(before, _)| before.looks_like(stamp)) {
                news.another = Some((stamp, now + HOLDS_STILL));
                return Some(now + HOLDS_STILL);
            }
            news.changed = true;
            let refreshes = news.refreshes;
            // Its table of contents may have come from the new one already.
            self.browse.names = None;
            if refreshes && self.open_changed_archive() {
                return None;
            }
            let name = crate::engine::file_name_of(&path.to_string_lossy());
            let name = crate::browse_picks::short(&name);
            self.show_toast(&format!(
                "{name} has changed. Open it again to see what's in it now."
            ));
            self.browse_reads_again();
            return None;
        }
        let due = news.another.as_ref().map(|(_, due)| *due);
        if !(news.look || due.is_some_and(|due| now >= due)) || news.changed {
            return due;
        }
        // While photos go by, the drive is theirs. But what it was at first has to be known, or nobody can tell a new one from it.
        if self.held_nav().is_some() && self.still_there.archive.was.is_some() {
            return None;
        }
        let news = &mut self.still_there.archive;
        news.look = false;
        let (tell, answer) = std::sync::mpsc::channel();
        news.looking = Some(answer);
        let place = crate::readers::Place::to_list(&path);
        self.tree_readers.run(place, Default::default(), move || {
            let _ = tell.send(super::file_news::stamp_of(&path));
        });
        Some(now + SOON)
    }
}
