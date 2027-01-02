//! The folder tree beside Browse's rows (task #260). It's the same model as in the Folders panel ([`crate::fs_tree`]), and
//! one of its own: it's about the folder that Browse lists, and a click in it never loads anything into the viewer. That's
//! for the host to do with [`AppCore::browse_view_folder`], on a double-click.
//!
//! Folders are read in the background, by the same threads as those of the Folders panel. What Browse lists is read
//! already, so its folders come from there.

use super::*;
use crate::app_core::FsTreeIo;
use crate::browse::Place;
use crate::folder_tree::DiskTarget;
use crate::fs_tree::{FsTree, Row};

pub(crate) struct BrowseTree {
    tree: FsTree,
    io: FsTreeIo,
    /// The archive that the viewer has open. It's the only one in the tree, and a click on it leads back into it.
    archive: Option<PathBuf>,
    /// The folder that somebody is in, once it's known to be there. It keeps its row, even if it's hidden, or was made after the
    /// one above it had been read.
    there: Option<PathBuf>,
}

impl BrowseTree {
    /// Among its siblings, so the way to those is one click.
    fn around(folder: &Path) -> Self {
        let above = folder.parent().filter(|p| !p.as_os_str().is_empty());
        BrowseTree {
            tree: FsTree::new(above.unwrap_or(folder).to_path_buf()),
            io: FsTreeIo::default(),
            archive: None,
            there: None,
        }
    }

    fn keep_in_sight(&mut self) {
        if let Some(folder) = &self.there {
            self.tree.put_folder(folder);
        }
        if let Some(archive) = &self.archive {
            self.tree.put_archive(archive, true);
        }
    }
}

/// Where the photo was when a key began to go through the photos.
#[derive(Default)]
pub(crate) struct Eye {
    from: Option<PathBuf>,
    /// It's somewhere else by now.
    away: bool,
}

impl AppCore {
    /// The rows, the same ones until the tree changes. While an archive or a disc is listed, it's the tree around that. None for
    /// an album, or for files from several folders.
    pub fn browse_tree_rows(&self) -> Arc<Vec<Row>> {
        let tree = self.browse.tree.as_ref();
        tree.map(|t| t.tree.rows()).unwrap_or_default()
    }

    /// The row of the folder or archive that's in the viewer, for the same eye that marks the photo in the list. While that's folded up, it's
    /// the closest one above it that has a row. `None`: it isn't in this tree, or the viewer has files somebody has picked.
    pub fn browse_eye_in_tree(&self) -> Option<Arc<Path>> {
        if self.browse_viewing().is_some() || self.browse.eye.away {
            return None; // that has a row of its own, or it's somewhere else with every frame
        }
        let photo = self.displayed_item.and_then(|i| self.source.path(i));
        let place = self.archive_on_disk().or_else(|| photo?.parent())?;
        let rows = self.browse_tree_rows();
        let above = rows.iter().filter(|r| match r.is_archive {
            true => *r.path == *place,
            false => place.starts_with(&r.path),
        });
        above.max_by_key(|r| r.depth).map(|r| r.path.clone())
    }

    /// While a key is held the list waits, and the eye with it, but the photos may come from other folders by now. Then there's no eye until the key is let go
    /// of, rather than one at the wrong folder (Giz, 2026-12-30). A host hears of it once, and not with every photo.
    pub(super) fn tick_browse_eye(&mut self) {
        let held = self.blaze_repeating() && self.browse_on_screen();
        let photo = self.displayed_item.and_then(|i| self.source.path(i));
        let folder = photo.and_then(Path::parent);
        let eye = &mut self.browse.eye;
        if !held {
            let was = std::mem::take(eye);
            if was.away {
                self.emit_panels_changed();
            }
        } else if eye.from.is_none() {
            eye.from = folder.map(Path::to_path_buf);
        } else if !eye.away && eye.from.as_deref() != folder {
            eye.away = true;
            self.emit_panels_changed();
        }
    }

    /// Another number with every change of the rows. 0: there's no tree.
    pub fn browse_tree_version(&self) -> u64 {
        self.browse.tree.as_ref().map_or(0, |t| t.tree.version())
    }

    /// The folder above the tree, which [`browse_tree_up`](Self::browse_tree_up) leads to.
    pub fn browse_tree_above(&self) -> Option<String> {
        self.browse.tree.as_ref()?.tree.parent_name()
    }

    /// Open a folder in the tree or fold it up. What's listed stays.
    pub fn browse_tree_toggle(&mut self, folder: &Path) {
        if let Some(t) = &mut self.browse.tree {
            t.tree.toggle(folder);
            self.emit_panels_changed();
        }
    }

    /// Begin the tree one folder further up. What's listed stays.
    pub fn browse_tree_up(&mut self) {
        let tree = self.browse.tree.as_mut();
        if tree.is_some_and(|t| t.tree.extend_root_up()) {
            self.emit_panels_changed();
        }
    }

    /// Whether the tree and the places are beside the list. Only a host draws them, and it's remembered.
    pub fn browse_sidebar(&self) -> bool {
        self.settings.browse_sidebar
    }

    /// View > Show Sidebar and Hide Sidebar.
    pub fn browse_set_sidebar(&mut self, on: bool) {
        if std::mem::replace(&mut self.settings.browse_sidebar, on) == on {
            return;
        }
        if self.persist_prefs {
            self.settings.save();
        }
        self.emit_panels_changed();
    }

    /// Keep how wide somebody dragged Browse (`pane`) or its sidebar, in points, once the drag has ended (Windows and
    /// Linux). `None` leaves that one as it is. Whole points, so that a drag back to the same place writes nothing.
    pub fn browse_keep_widths(&mut self, pane: Option<f32>, sidebar: Option<f32>) {
        let whole = |w: f32| w.round().max(1.0);
        let s = &mut self.settings;
        let before = (s.browse_width, s.browse_sidebar_width);
        if let Some(w) = pane.filter(|w| w.is_finite()) {
            s.browse_width = Some(whole(w));
        }
        if let Some(w) = sidebar.filter(|w| w.is_finite()) {
            s.browse_sidebar_width = Some(whole(w));
        }
        if (s.browse_width, s.browse_sidebar_width) != before && self.persist_prefs {
            self.settings.save();
        }
    }

    /// Keep which columns the list shows beside the name, in their order (Windows).
    pub fn browse_keep_columns(&mut self, columns: Vec<String>) {
        if self.settings.browse_columns.as_ref() == Some(&columns) {
            return;
        }
        self.settings.browse_columns = Some(columns);
        if self.persist_prefs {
            self.settings.save();
        }
    }

    /// With every tick while Browse is open. Whether there's something new to draw.
    pub(super) fn drive_browse_tree(&mut self) -> bool {
        let before = self.browse_tree_version();
        self.place_browse_tree();
        let show_archives = false; // they're among the files
        if let Some(t) = &mut self.browse.tree {
            let mut news = false;
            for (folder, inside) in t.io.rx.try_iter() {
                t.io.pending.remove(&folder);
                t.tree.set_sorted_children(&folder, inside);
                news = true;
            }
            if news {
                t.keep_in_sight();
            }
            // Nobody sees it while the sidebar is hidden, so no drive is asked for it.
            if self.settings.browse_sidebar {
                let BrowseTree { tree, io, .. } = t;
                let (readers, now) = (&self.tree_readers, self.now);
                super::tree::read_open_folders(tree, io, readers, now, show_archives);
            }
        }
        self.browse_tree_version() != before
    }

    /// Let it have the folder that's listed, and say that this is the one.
    fn place_browse_tree(&mut self) {
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        let archive = archive.filter(|a| self.browse.lost_archive.as_ref() != Some(a));
        // Inside an archive, that's what somebody is at, and the tree is about the folder that it's in.
        let place = match &self.browse.place {
            Place::Folder(folder) => Some((folder.clone(), folder.clone())),
            Place::Deck | Place::Packed(_) => {
                let disc = self
                    .scan_root
                    .clone()
                    .filter(|_| self.disc_title_count() > 0);
                let at = archive.clone().or(disc);
                at.and_then(|at| Some((at.parent()?.to_path_buf(), at)))
            }
            Place::Checked => None,
        };
        // Files that are viewed together aren't in one folder of the tree. It stays as it was, and none of it is where somebody is.
        let together = self.browse.place == Place::Checked || self.browse_viewing().is_some();
        if place.is_none() && together {
            if self.browse.tree.is_none() {
                let folder = self.source.path(0).and_then(Path::parent);
                self.browse.tree = folder.map(BrowseTree::around);
            }
            if let Some(t) = &mut self.browse.tree {
                t.tree.nobody_is_here();
            }
            return;
        }
        let Some((folder, at)) = place.filter(|(f, _)| !f.as_os_str().is_empty()) else {
            self.browse.tree = None;
            return;
        };
        let folder = &folder;
        let has = |t: &BrowseTree| folder.starts_with(t.tree.root());
        // Further up, it grows, and what's open stays open.
        let tree = self.browse.tree.as_mut();
        if let Some(t) = tree.filter(|t| t.tree.root().starts_with(folder)) {
            while !has(t) {
                let was = t.tree.root().to_path_buf();
                if !t.tree.extend_root_up() {
                    break;
                }
                t.tree.keep_open(&was);
            }
        }
        if !self.browse.tree.as_ref().is_some_and(has) {
            self.browse.tree = Some(BrowseTree::around(folder));
        }
        let Some(t) = &mut self.browse.tree else {
            return;
        };
        // The folder of an open archive is there. About another one, that's known when it has been read.
        let was = t.there.take();
        let known = at != *folder || was.as_ref() == Some(folder);
        t.there = known.then(|| folder.clone());
        if t.there != was {
            t.keep_in_sight();
        }
        if t.archive != archive {
            if let Some(last) = &t.archive {
                t.tree.put_archive(last, false);
            }
            t.archive = archive;
            t.keep_in_sight();
        }
        if t.tree.current() != Some(&at) {
            match t.archive.as_ref() == Some(&at) {
                true => t.tree.set_current_archive(at),
                false => t.tree.set_current(at),
            }
        }
    }

    /// The archive that the viewer has open, or the PDF whose pages it shows, as a file on disk.
    pub(super) fn archive_on_disk(&self) -> Option<&Path> {
        self.disk_container().filter(|p| p.is_absolute())
    }

    /// Browse has read its folder, so the tree needn't.
    pub(super) fn browse_tree_learns(&mut self) {
        self.place_browse_tree();
        let Some(t) = &mut self.browse.tree else {
            return;
        };
        for (folder, listing) in &self.browse.parts {
            // The tree is about disks. An archive's own folders aren't in it.
            if listing.packed.is_some() {
                continue;
            }
            let inside = listing.folders.iter().filter_map(|f| f.on_disk());
            let inside = inside.map(|f| DiskTarget::Directory(f.to_path_buf()));
            let inside = inside.collect();
            t.tree.set_sorted_children(folder, inside);
        }
        if let Place::Folder(folder) = &self.browse.place {
            let read = self.browse.parts.iter().any(|(f, _)| f == folder);
            t.there = read.then(|| folder.clone());
        }
        t.keep_in_sight();
    }

    /// A folder is gone, in both trees.
    pub(super) fn trees_lose(&mut self, folder: &Path) {
        if let Some(t) = &mut self.browse.tree {
            t.tree.lose(folder);
        }
        if let Some(tree) = &mut self.fs_tree {
            tree.lose(folder);
        }
    }

    /// A folder has come, in both trees, where they have the one that it's in.
    pub(super) fn trees_gain(&mut self, folder: &Path) {
        if let Some(t) = &mut self.browse.tree {
            t.tree.put_folder(folder);
            t.tree.nobody_is_here(); // the one that's listed opens again with the next tick
        }
        if let Some(tree) = &mut self.fs_tree {
            tree.put_folder(folder);
        }
    }

    /// A folder has another name, in both trees: this one, and the one in the Folders panel.
    pub(super) fn trees_follow(&mut self, m: &crate::folder_work::Moved) {
        if let Some(t) = &mut self.browse.tree {
            t.tree.follow(m);
            t.archive.iter_mut().for_each(|a| _ = m.follow(a));
            t.there.iter_mut().for_each(|f| _ = m.follow(f));
            t.io = FsTreeIo::default(); // what's still being read has the old paths
        }
        if let Some(tree) = &mut self.fs_tree {
            tree.follow(m);
            self.tree_io = None;
        }
    }

    /// Whether folders are still to be read for it, and when a drive was last asked. `None`: nobody could ask yet.
    pub(super) fn browse_tree_waits(&self) -> (bool, Option<Instant>) {
        let Some(tree) = &self.browse.tree else {
            return (false, None);
        };
        let waits = !tree.io.pending.is_empty() || !tree.io.waiting.is_empty();
        (waits, tree.io.asked.filter(|_| waits))
    }
}

#[cfg(test)]
#[path = "browse_tree_tests.rs"]
mod tests;
