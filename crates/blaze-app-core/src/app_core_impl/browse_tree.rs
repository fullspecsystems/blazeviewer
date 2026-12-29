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
}

impl BrowseTree {
    /// Among its siblings, so the way to those is one click.
    fn around(folder: &Path) -> Self {
        let above = folder.parent().filter(|p| !p.as_os_str().is_empty());
        BrowseTree {
            tree: FsTree::new(above.unwrap_or(folder).to_path_buf()),
            io: FsTreeIo::default(),
        }
    }
}

impl AppCore {
    /// The rows, the same ones until the tree changes. None for what isn't a folder on disk: an archive, an album, or files
    /// from several folders.
    pub fn browse_tree_rows(&self) -> Arc<Vec<Row>> {
        let tree = self.browse.tree.as_ref();
        tree.map(|t| t.tree.rows()).unwrap_or_default()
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

    /// With every tick while Browse is open. Whether there's something new to draw.
    pub(super) fn drive_browse_tree(&mut self) -> bool {
        let before = self.browse_tree_version();
        self.place_browse_tree();
        let show_archives = false; // they're among the files
        if let Some(BrowseTree { tree, io }) = &mut self.browse.tree {
            for (folder, inside) in io.rx.try_iter() {
                io.pending.remove(&folder);
                tree.set_sorted_children(&folder, inside);
            }
            super::tree::read_open_folders(tree, io, &self.tree_readers, self.now, show_archives);
        }
        self.browse_tree_version() != before
    }

    /// Let it have the folder that's listed, and say that this is the one.
    fn place_browse_tree(&mut self) {
        let Place::Folder(folder) = &self.browse.place else {
            self.browse.tree = None;
            return;
        };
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
        let Some(BrowseTree { tree, .. }) = &mut self.browse.tree else {
            return;
        };
        if tree.current() != Some(folder) {
            tree.set_current(folder.clone());
        }
    }

    /// Browse has read its folder, so the tree needn't.
    pub(super) fn browse_tree_learns(&mut self) {
        self.place_browse_tree();
        let (Some(t), Some(listing)) = (&mut self.browse.tree, &self.browse.listing) else {
            return;
        };
        if let Place::Folder(folder) = &self.browse.place {
            let inside = listing.folders.iter().map(|f| f.path.clone());
            let inside = inside.map(DiskTarget::Directory).collect();
            t.tree.set_sorted_children(folder, inside);
        }
    }

    /// Whether folders are still being read for it, and since when.
    pub(super) fn browse_tree_waits(&self) -> Option<Instant> {
        let io = &self.browse.tree.as_ref()?.io;
        let waits = !io.pending.is_empty() || !io.waiting.is_empty();
        io.asked.filter(|_| waits)
    }
}

#[cfg(test)]
#[path = "browse_tree_tests.rs"]
mod tests;
