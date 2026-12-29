//! Whether what's in the viewer is still in its folder (the owner, 2026-12-29). Nobody watches a folder, but whoever comes back to Blaze may
//! have deleted or moved the file with another program. The picture stays, because they're looking at it, and a message says so once. An
//! archive that's gone has no row in Browse's tree any more, either.
//!
//! The drive is asked on one of the readers' threads. One that never answers costs nothing but that.

use super::*;
use std::io::ErrorKind;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub struct StillThere {
    asking: Option<(PathBuf, Receiver<bool>)>,
    /// What has been said to be gone, so that it isn't said again each time.
    told: Option<PathBuf>,
}

/// Whether another program has deleted or moved the file. A drive that's away has no folder, either, and that's something else.
/// **Asks the drive.**
pub(super) fn is_gone(path: &Path) -> bool {
    let gone = std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    gone && path.parent().is_some_and(Path::is_dir)
}

impl AppCore {
    /// Blaze's window is in front again. Browse reads its folder anew, and what's in the viewer may be gone.
    pub fn came_to_front(&mut self) {
        if self.browse_on_screen() {
            self.browse_refresh();
        }
        let Some(path) = self.viewed_on_disk() else {
            return;
        };
        if matches!(&self.still_there.asking, Some((asked, _)) if *asked == path) {
            return; // that drive hasn't answered yet
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let place = path.parent().map(crate::readers::Place::to_list);
        let place = place.unwrap_or(crate::readers::Place::Here);
        self.still_there.asking = Some((path.clone(), answer));
        self.tree_readers.run(place, Default::default(), move || {
            let _ = tell.send(is_gone(&path));
        });
    }

    /// The file on screen, or the archive that it's in.
    fn viewed_on_disk(&self) -> Option<PathBuf> {
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        archive.or_else(|| Some(self.source.path(self.displayed_item?)?.to_path_buf()))
    }

    /// Take in the answer. When to look again, if there's none yet.
    pub(super) fn tick_still_there(&mut self, now: Instant) -> Option<Instant> {
        const AGAIN: Duration = Duration::from_millis(100);
        let (_, answer) = self.still_there.asking.as_ref()?;
        let gone = match answer.try_recv() {
            Err(TryRecvError::Empty) => return Some(now + AGAIN),
            Err(TryRecvError::Disconnected) => None,
            Ok(gone) => Some(gone),
        };
        let (path, _) = self.still_there.asking.take()?;
        // Somebody has gone on meanwhile, or Blaze itself is doing something with files.
        let same = self.viewed_on_disk().as_ref() == Some(&path);
        let gone =
            gone.filter(|_| same && !self.batch_running() && self.pending_delete.is_none())?;
        let known = self.browse.lost_archive.as_ref() == Some(&path);
        if !gone {
            self.still_there.told.take_if(|told| *told == path);
            if known {
                self.browse.lost_archive = None;
                self.emit_panels_changed();
            }
            return None;
        }
        if self.archive_on_disk() == Some(path.as_path()) && !known {
            self.browse.lost_archive = Some(path.clone());
            self.emit_panels_changed();
        }
        // Somebody who has deleted the archive in Browse knows that.
        if !known && self.still_there.told.as_ref() != Some(&path) {
            let name = crate::engine::file_name_of(&path.to_string_lossy());
            let name = crate::browse_picks::short(&name);
            self.show_toast(&format!("{name} isn't in its folder anymore"));
        }
        self.still_there.told = Some(path);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::{test_core, FakeArchive};

    fn look(core: &mut AppCore) -> Option<String> {
        core.toast_native = None;
        core.came_to_front();
        let end = Instant::now() + Duration::from_secs(10);
        while core.tick_still_there(core.now).is_some() {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        core.toast_native.as_ref().map(|t| t.message.clone())
    }

    fn viewing(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>, AppCore) {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = names
            .iter()
            .map(|n| dir.path().join("trip").join(n))
            .collect();
        std::fs::create_dir(dir.path().join("trip")).unwrap();
        for p in &paths {
            std::fs::write(p, "x").unwrap();
        }
        let mut core = test_core();
        core.native_toast = true;
        let trip = dir.path().join("trip");
        core.rebuild_playlist(
            Arc::new(FsSource::new(paths.clone())),
            trip.clone(),
            Some(trip),
            false,
            0,
        );
        core.displayed_item = Some(0);
        (dir, paths, core)
    }

    #[test]
    fn a_photo_thats_gone_is_told_once_and_stays() {
        let (_dir, paths, mut core) = viewing(&["a.jpg", "b.jpg"]);
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert_eq!(
            look(&mut core).as_deref(),
            Some("a.jpg isn't in its folder anymore")
        );
        assert_eq!(
            (core.source.len(), core.displayed_item),
            (2, Some(0)),
            "the picture stays"
        );
        assert_eq!(look(&mut core), None, "once");
        // It's put back, and gone again.
        std::fs::write(&paths[0], "x").unwrap();
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert!(look(&mut core).is_some());
        // Another photo is on screen by the time the drive answers.
        core.came_to_front();
        core.displayed_item = Some(1);
        core.toast_native = None;
        while core.tick_still_there(core.now).is_some() {
            std::thread::yield_now();
        }
        assert!(core.toast_native.is_none());
    }

    /// A drive that has been unplugged says nothing about the file.
    #[test]
    fn a_drive_thats_away_is_no_deleted_photo() {
        let (dir, paths, mut core) = viewing(&["a.jpg"]);
        std::fs::remove_dir_all(dir.path().join("trip")).unwrap();
        assert!(!is_gone(&paths[0]));
        assert_eq!(look(&mut core), None);
    }

    #[test]
    fn an_archive_thats_gone_leaves_the_tree_and_comes_back() {
        let (_dir, paths, mut core) = viewing(&["all.zip"]);
        let deck = FakeArchive {
            names: vec!["1.jpg".into()],
            container: paths[0].clone(),
        };
        core.rebuild_playlist(Arc::new(deck), paths[0].clone(), None, false, 0);
        core.displayed_item = Some(0);
        assert_eq!(look(&mut core), None);
        std::fs::remove_file(&paths[0]).unwrap();
        assert_eq!(
            look(&mut core).as_deref(),
            Some("all.zip isn't in its folder anymore")
        );
        assert_eq!(core.browse.lost_archive.as_ref(), Some(&paths[0]));
        std::fs::write(&paths[0], "x").unwrap();
        assert_eq!(look(&mut core), None);
        assert_eq!(core.browse.lost_archive, None);
        // Deleted in Browse: they know.
        std::fs::remove_file(&paths[0]).unwrap();
        core.browse.lost_archive = Some(paths[0].clone());
        assert_eq!(look(&mut core), None);
        assert_eq!(core.browse.lost_archive.as_ref(), Some(&paths[0]));
    }
}
