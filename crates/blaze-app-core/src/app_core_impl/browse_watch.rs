//! What other programs put into the folder that's listed, or take out of it, shows up by itself (task #362), as in Finder and Explorer. The host watches the
//! folders with whatever its system has for that, because it also has to wake a Blaze that has nothing to do. Here is which folders those are, and when
//! they're read again: a moment after the first change, so that a hundred files are one reading, and then once more until nothing is different any more. A file that's still being
//! copied has another size by then, and its picture can only be made at the end.
//!
//! A drive over the network often says nothing about what others do there. Then it's as before: coming back to Blaze reads the folder.

use super::*;

/// How long changes are gathered.
const GATHER: Duration = Duration::from_millis(200);
/// When to look once more, and at most how much later while something goes on.
const ONCE_MORE: Duration = Duration::from_secs(2);
const LATEST: Duration = Duration::from_secs(16);
/// Each of them costs a host something. Nobody has more folders open in the list than that, and those would still be read on coming back.
const MOST: usize = 32;

#[derive(Default)]
pub(crate) struct Watch {
    /// When the folder is to be read again.
    pub due: Option<Instant>,
    /// How long after that reading there's another one, if it finds something new.
    wait: Duration,
    /// It's being read because of that.
    reads: bool,
}

impl AppCore {
    /// The folders to watch: the one that's listed, and those that are open in the list. Only what could be read, so nobody is asked for permission, and
    /// only while Browse is on screen.
    pub fn browse_watched(&self) -> Vec<PathBuf> {
        let Some(folder) = self.browse.reads() else {
            return Vec::new();
        };
        if !self.browse_on_screen() || !self.browse.parts.contains_key(folder) {
            return Vec::new();
        }
        let open = self.browse.open.iter();
        // Never one in an archive: the system would open the archive to watch a folder in it.
        let on_disk = |l: &crate::browse_folder::Listing| l.packed.is_none();
        let read = |f: &&PathBuf| self.browse.parts.get(*f).is_some_and(on_disk);
        let first = match self.browse.is_nested() {
            true => crate::browse_folder::around(&self.browse.together),
            false => [folder].into(),
        };
        (first.into_iter())
            .chain(open.filter(read).map(PathBuf::as_path))
            .take(MOST)
            .map(Path::to_path_buf)
            .collect()
    }

    /// Something in this folder is another one, as the system says.
    pub fn browse_folder_changed(&mut self, folder: &Path) {
        let listed = self.browse_watched().iter().any(|f| f == folder);
        if listed {
            let watch = &mut self.browse.watch;
            let soon = self.now + GATHER;
            watch.due = Some(watch.due.map_or(soon, |due| due.min(soon)));
            watch.wait = ONCE_MORE;
        }
    }

    /// Read it when it's time. Not in the middle of a command of Blaze's own, which reads it at its end, nor while photos go by. When to look again.
    pub(super) fn tick_browse_watch(&mut self) -> Option<Instant> {
        const LATER: Duration = Duration::from_millis(250);
        let due = self.browse.watch.due?;
        if self.browse_watched().is_empty() {
            self.browse.watch = Watch::default();
            return None;
        }
        if self.now < due {
            return Some(due);
        }
        if self.batch_running() || self.held_nav().is_some() || self.browse.reading.is_some() {
            return Some(self.now + LATER);
        }
        self.browse.watch.due = None;
        self.browse.watch.reads = true;
        self.browse_reads_again();
        None
    }

    /// The folder has been read. `new`: it isn't as it was.
    pub(super) fn browse_was_read(&mut self, new: bool) {
        let watch = &mut self.browse.watch;
        let first = watch.wait == ONCE_MORE;
        if std::mem::take(&mut watch.reads) && (new || first) {
            watch.due = Some(self.now + watch.wait);
            watch.wait = (watch.wait * 2).min(LATEST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::browse::folder_tests::{tree, viewing};
    use super::super::browse::tests::{rows, settle};
    use super::*;

    /// The clock goes on by this much, and whatever is due then happens.
    fn after(core: &mut AppCore, time: Duration) {
        core.now += time;
        let now = core.now;
        core.tick_browse(now);
        while core.browse.reading.is_some() {
            std::thread::sleep(Duration::from_millis(1));
            core.tick_browse(now);
        }
        settle(core);
        core.now = now;
    }

    #[test]
    fn what_others_put_there_shows_up() {
        let (_dir, root) = tree(&["trip/a.jpg", "trip/in/b.jpg"]);
        let mut core = viewing(&root, "trip", 0);
        core.browse_to(root.join("trip"));
        settle(&mut core);
        let trip = root.join("trip");
        assert_eq!(core.browse_watched(), std::slice::from_ref(&trip));
        core.now = Instant::now();
        for name in ["c.jpg", "d.jpg"] {
            std::fs::write(trip.join(name), b"half").unwrap();
            core.browse_folder_changed(&trip);
        }
        let version = core.browse_view().version;
        after(&mut core, Duration::from_millis(50));
        assert_eq!(core.browse_view().version, version, "not at the first one");
        after(&mut core, GATHER);
        assert_eq!(rows(&core), ["in", "a.jpg", "c.jpg", "d.jpg"]);
        // One is still being copied. It's looked at again until nothing is new.
        let due = core.browse.watch.due.expect("once more");
        assert!(due <= core.now + ONCE_MORE);
        std::fs::write(trip.join("d.jpg"), b"all of it").unwrap();
        after(&mut core, ONCE_MORE);
        // Linux doesn't say sizes with the names, so there it ends with this second look.
        let sizes = core.browse.listing.as_ref().unwrap().facts.is_some();
        assert_eq!(core.browse.watch.due.is_some(), sizes, "another size");
        let version = core.browse_view().version;
        after(&mut core, LATEST);
        assert!(core.browse.watch.due.is_none(), "the same as before");
        assert_eq!(
            core.browse_view().version,
            version,
            "nothing is drawn anew for nothing"
        );
        // Gone again, and another folder is nobody's business.
        core.browse_folder_changed(&root.join("trip/in"));
        assert!(core.browse.watch.due.is_none());
        std::fs::remove_file(trip.join("c.jpg")).unwrap();
        core.browse_folder_changed(&trip);
        after(&mut core, GATHER);
        assert_eq!(rows(&core), ["in", "a.jpg", "d.jpg"]);
        std::fs::rename(trip.join("d.jpg"), trip.join("0.jpg")).unwrap();
        core.browse_folder_changed(&trip);
        after(&mut core, GATHER);
        assert_eq!(rows(&core), ["in", "0.jpg", "a.jpg"]);
        core.show_browse(false);
        assert!(core.browse_watched().is_empty());
    }
}
