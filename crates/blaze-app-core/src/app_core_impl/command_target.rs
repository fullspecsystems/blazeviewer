//! Which files a command is about right now (task #414): the `AppCore` half of [`crate::command_target`], where the rules are.

use super::*;
use crate::batch::Placed;
use crate::command_target::{file_commands, Facts, FileCommands, Rows, NOTHING_CHECKED};

/// The checked files on disk, for as long as the checks stay as they are.
#[derive(Clone)]
pub(crate) struct CheckedOnDisk {
    changes: u64,
    count: usize,
    /// The one, if it's only one, with its place in the deck.
    one: Option<Placed>,
}

impl AppCore {
    /// The File menu's commands that change files, as they are now. A host asks with every frame if it likes: they're only put together when something is different.
    pub fn file_commands(&self) -> std::sync::Arc<FileCommands> {
        let facts = self.command_facts();
        let mut known = self.selection.commands.borrow_mut();
        match known.as_ref().filter(|(at, _)| *at == facts) {
            Some((_, commands)) => commands.clone(),
            None => {
                let commands = std::sync::Arc::new(file_commands(&facts));
                *known = Some((facts, commands.clone()));
                commands
            }
        }
    }

    fn command_facts(&self) -> Facts {
        let library = self.delete_titles().map(|t| (t, self.selection.len()));
        Facts {
            rows: self.list_has_the_keys().then(|| self.rows_picked()),
            file: self.can_modify_file(),
            checked: self.checked_on_disk().count,
            asks: self.trash_checked_asks(),
            // As `deselect_all` does it: all files on a disk when some are in other folders, and otherwise what's checked in what's open.
            unchecks: match self.unchecks_the_disk() {
                true => (self.browse_checked().count, true),
                false => (self.selection.len(), false),
            },
            library,
        }
    }

    /// Whether a key or an ordinary command is about the list. While Tab hides it, nobody means it.
    pub fn list_has_the_keys(&self) -> bool {
        self.browse.has_keys && self.browse_on_screen()
    }

    fn rows_picked(&self) -> Rows {
        let now = (self.browse.version, self.browse.picks.changes);
        let selected = self.browse_view().selected;
        if selected < 2 {
            return Rows {
                selected,
                items: selected,
                folders: false,
            };
        }
        // Thousands of rows can be selected, and this is asked with every frame.
        let known = self.browse.picked_rows.get();
        if let Some((_, rows)) = known.filter(|(at, rows)| *at == now && rows.selected == selected)
        {
            return rows;
        }
        let rows = Rows {
            selected,
            items: self.browse_trash_count(),
            folders: self.browse_picks_folders(),
        };
        self.browse.picked_rows.set(Some((now, rows)));
        rows
    }

    /// Uncheck All by the photo is about every checked file on a disk: some are in other folders, or nothing is checked in what's open, such as an archive.
    pub(super) fn unchecks_the_disk(&self) -> bool {
        let others = self.selection.is_empty() && self.browse_checked().count > 0;
        others || !self.checked_elsewhere().is_empty()
    }

    /// The files that a command for the checked ones is about: all that are on a disk, in whichever folders. What's checked in an archive or a library is only known in there,
    /// so with something checked in the one that's open, it's that, and no file on a disk.
    pub(super) fn checked_files(&self) -> Vec<Placed> {
        let files = self.selected_files();
        match files.is_empty() && self.selection.is_empty() {
            true => self.placed(self.selection.on_disk().map(PathBuf::from).collect()),
            false => files,
        }
    }

    fn checked_on_disk(&self) -> CheckedOnDisk {
        let changes = self.selection.changes();
        let mut known = self.selection.checked_on_disk.borrow_mut();
        if let Some(known) = known.as_ref().filter(|k| k.changes == changes) {
            return known.clone();
        }
        // Counted without making a list, as there can be tens of thousands and somebody checks one after the other.
        let items = self.selection.items();
        let on_disk = |path: &Path| blaze_source::photo_library_of(path).is_none();
        let here = items
            .iter()
            .filter(|&&i| self.source.path(i).is_some_and(on_disk));
        let mut count = here.count() + self.checked_elsewhere().len();
        if count == 0 && self.selection.is_empty() {
            count = self
                .selection
                .on_disk()
                .map(Path::new)
                .filter(|p| on_disk(p))
                .count();
        }
        let one = (count == 1).then(|| self.checked_files().pop()).flatten();
        known
            .insert(CheckedOnDisk {
                changes,
                count,
                one,
            })
            .clone()
    }

    /// For the winit host until it shows [`file_commands`](Self::file_commands): Rename names no checked files any more.
    pub fn checked_to_rename(&self) -> usize {
        0
    }

    /// The checked files, in the list for many (the owner, 2026-12-29), also when it's one. Nothing happens before somebody has seen them all there.
    pub fn rename_checked(&mut self) {
        if self.dialog_open || self.quitting() {
            return;
        }
        self.flush_pending_delete();
        let files: Vec<PathBuf> = self
            .checked_files()
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        if files.is_empty() {
            return self.no_checked_files("Only files can be renamed");
        }
        self.rename_many(files, Vec::new());
    }

    /// Every checked file goes to the Trash: from the menu, the Thumbnails panel, or a key that somebody has given it.
    pub fn trash_selected(&mut self) {
        let files = self.checked_files();
        self.trash_checked(files);
    }

    /// And from the bar below the list, which counts files on a disk, whatever the viewer has open.
    pub fn browse_trash_checked(&mut self) {
        let files = self.placed(self.selection.on_disk().map(PathBuf::from).collect());
        self.trash_checked(files);
    }

    /// It asks about several, and about a single one that isn't in sight. Somebody may not think of that one any more. One in sight goes at once, as Undo brings it back.
    fn trash_checked(&mut self, files: Vec<Placed>) {
        if self.dialog_open || self.quitting() {
            return;
        }
        self.selection.for_rows = false;
        self.flush_pending_delete();
        match &files[..] {
            [] => self.no_checked_files("Only files can be moved or deleted"),
            [one] if self.is_in_sight(one) => self.trash_these(files, None),
            _ => self.ask_about_checked(files),
        }
    }

    /// `others`: what's checked are pages, or photos in an archive or a library.
    fn no_checked_files(&mut self, others: &str) {
        self.show_toast(match self.selection.is_empty() {
            true => NOTHING_CHECKED,
            false => others,
        });
    }

    fn trash_checked_asks(&self) -> bool {
        let checked = self.checked_on_disk();
        match checked.one {
            Some(one) => !self.is_in_sight(&one),
            None => checked.count > 1,
        }
    }

    /// Whether somebody can see that file right now: it's the one on screen, or it has a row in the list. With the list closed it's one of those that the viewer has.
    fn is_in_sight(&self, (index, path): &Placed) -> bool {
        let shown = self.displayed_item.and_then(|item| self.source.path(item));
        if shown == Some(path) {
            return true;
        }
        if !self.browse_on_screen() {
            return index.is_some();
        }
        let listed = self.browse_rows().filter(|_| self.browse.rows_match());
        // It's the only one that's checked, so a checked row is its row. What's open in the viewer can be an archive, with checked pages of its own.
        let its_own = self.browse.place != crate::browse::Place::Deck || index.is_some();
        its_own && listed.is_some_and(|rows| self.checked_in_browse(rows).rows > 0)
    }
}

#[cfg(test)]
#[path = "command_target_tests.rs"]
mod tests;
