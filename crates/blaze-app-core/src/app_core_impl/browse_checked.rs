//! The checked files as a place in Browse of its own (the owner, 2026-12-29: "maybe we should show that in the browser instead now"). The sidebar has an
//! entry for them below Favorites that's always there, with how many they are, and Shift-V leads to them from anywhere. All of them are listed, from
//! whichever folders, so the blue rows can be all of them, too: that's how checked files become selected ones.
//!
//! What's viewed together ([`browse_viewing`](super::browse_viewing)) is the viewer's. This is what somebody gathers while looking. Like all checks it's gone
//! when Blaze quits, and nothing about it is written to the disk. Photos in an archive or in a library aren't files of their own, so they aren't here.

use super::*;
use crate::browse::Place;
use crate::browse_folder::Listing;
use crate::undo::UndoAction;
use crate::words::number;

/// The entry in the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CheckedFiles {
    pub count: usize,
    /// Browse is in it.
    pub here: bool,
    /// From how many folders they are, while they're listed. With one, a column that names it says nothing.
    pub folders: usize,
}

/// The bar at the foot of the list, with what can be done with the checked files (the owner, 2026-12-30: "The button bar is actually quite nice. I like it.").
/// It's there while something is checked, wherever that is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CheckedBar {
    /// "3 checked"
    pub says: String,
    /// Browse lists a folder, so there's a "here" for Move Here and Copy Here. Among the checked files themselves there's none, and then the two aren't there.
    pub here: bool,
    /// What the two do, for their tooltips: "Move 3 Checked Files to “Rome”". `None`: all of them are in here already, and both are grey.
    pub put: Option<[String; 2]>,
    /// "Move 3 Checked Files to Trash"
    pub trash: String,
}

/// For both buttons, when there's nothing for them to do.
pub const ALL_IN_HERE: &str = "They're all in this folder already";

impl AppCore {
    /// `None`: nothing is checked, and there's no bar. The host asks as often as it likes.
    pub fn browse_checked_bar(&self) -> Option<CheckedBar> {
        let folder = self.checked_go_here();
        let now = (self.selection.changes(), folder.clone());
        let mut known = self.selection.bar.borrow_mut();
        if let Some((_, bar)) = known.as_ref().filter(|(at, _)| *at == now) {
            return bar.clone();
        }
        let count = self.browse_checked().count;
        let files = if count == 1 { "File" } else { "Files" };
        let bar = (count > 0).then(|| CheckedBar {
            says: format!("{} checked", number(count)),
            here: folder.is_some(),
            put: folder.and_then(|f| self.browse_put_checked_titles(Some(&f))),
            trash: format!(
                "Move {} Checked {files} to {}",
                number(count),
                crate::batch::TRASH
            ),
        });
        *known = Some((now, bar.clone()));
        bar
    }

    /// The folder that's listed, whatever is selected in it: that's what "here" says on a button.
    fn checked_go_here(&self) -> Option<PathBuf> {
        match &self.browse.place {
            Place::Folder(folder) if self.browse.visible && self.browse.trouble.is_none() => {
                Some(folder.clone())
            }
            _ => None,
        }
    }

    /// Move Here and Copy Here.
    pub fn browse_put_checked_here(&mut self, moving: bool) -> bool {
        let folder = self.checked_go_here();
        folder.is_some_and(|f| self.browse_put_checked(Some(&f), moving))
    }

    /// The bar's trash button. As for rows of the list, it asks when it's more than one, and says from how many folders they are.
    pub fn browse_trash_checked(&mut self) {
        let mut files: Vec<PathBuf> = self.selection.on_disk().map(PathBuf::from).collect();
        files.sort();
        self.trash_checked(files);
    }

    pub fn browse_checked(&self) -> CheckedFiles {
        let now = self.selection.changes();
        let known = self.selection.on_disk_count.get();
        let count = match known.filter(|(at, _)| *at == now) {
            Some((_, count)) => count,
            None => {
                let count = self.selection.on_disk().count();
                self.selection.on_disk_count.set(Some((now, count)));
                count
            }
        };
        let here = self.browse.place == Place::Checked;
        CheckedFiles {
            count,
            here,
            folders: if here { self.browse.checked_folders } else { 0 },
        }
    }

    /// The entry in the sidebar was clicked. Back leads to where somebody was.
    pub fn browse_to_checked(&mut self) {
        if self.browse.place != Place::Checked {
            self.browse.leave_a_trail();
            self.step_in_browse(crate::browse::Stop {
                place: Place::Checked,
                ..Default::default()
            });
        }
    }

    /// Shift-V. A second one leads back, and closes Browse if the first one has opened it. In an archive or a library it's about what's checked in there,
    /// which only the Thumbnails panel can show.
    pub fn show_checked(&mut self) {
        let packed = self.source.path(0).is_none() && !self.source.is_empty();
        if packed && (!self.selection.is_empty() || self.browse_checked().count == 0) {
            return self.show_selected_cmd();
        }
        let on_screen = self.browse_on_screen();
        if !on_screen {
            let was_open = self.browse.visible;
            self.toggle_browse();
            self.browse_to_checked();
            self.browse.for_checked = !was_open;
        } else if self.browse.place != Place::Checked {
            self.browse_to_checked();
            self.browse_take_keys(true);
        } else {
            let closes = std::mem::take(&mut self.browse.for_checked);
            self.browse_back();
            if closes {
                self.show_browse(false);
            }
        }
        self.emit_panels_changed();
    }

    /// Have the list, for the place that shows it. It's another one only when there are other files in it.
    pub(super) fn list_checked(&mut self) {
        let now = self.selection.changes();
        let done = self.browse.listing.is_some() && self.browse.checked_at == Some(now);
        if self.browse.place != Place::Checked || done {
            return;
        }
        self.browse.checked_at = Some(now);
        let mut files: Vec<PathBuf> = self.selection.on_disk().map(PathBuf::from).collect();
        let name = |p: &Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        // A folder at a time, each in the order that everything in Blaze has.
        files.sort_by(|a, b| {
            let cmp = blaze_source::order::name_cmp;
            let folder = |p: &Path| p.parent().map(|f| f.to_string_lossy().into_owned());
            let (fa, fb) = (folder(a).unwrap_or_default(), folder(b).unwrap_or_default());
            cmp(&fa, &fb)
                .then_with(|| cmp(&name(a), &name(b)))
                .then_with(|| a.cmp(b))
        });
        let same = self.browse.listing.as_ref().is_some_and(|l| {
            l.len() == files.len() && files.iter().enumerate().all(|(i, f)| l.path(i) == Some(f))
        });
        if same {
            return;
        }
        let folders: std::collections::BTreeSet<&Path> =
            files.iter().filter_map(|f| f.parent()).collect();
        self.browse.checked_folders = folders.len();
        self.browse.checked_below = common(&folders);
        self.browse.listing = Some(Listing::of_files(files));
    }

    /// Which folder a checked file is in, for a list that has files from several: as little of the path as tells them apart. "" in any other place.
    pub(super) fn folder_of_checked(&self, path: Option<&Path>) -> String {
        let folder = path.and_then(Path::parent);
        let Some(folder) = folder.filter(|_| self.browse.place == Place::Checked) else {
            return String::new();
        };
        match folder.strip_prefix(&self.browse.checked_below) {
            Ok(inside) if !inside.as_os_str().is_empty() => inside.display().to_string(),
            _ => crate::fs_tree::display_name(folder),
        }
    }

    // ── Bringing them together (task #396; the owner, 2026-12-30: "commands to move or copy checked files makes some sense") ──

    /// Where Move and Copy bring the checked files: into the folder that's selected, and that's the new one right after New Folder. Otherwise it's the folder that's
    /// listed. And whether it's a selected one.
    fn checked_go_to(&self) -> Option<(PathBuf, bool)> {
        if !self.browse_visible() || !self.browse.rows_match() {
            return None;
        }
        let listing = self.browse_rows().and_then(|r| r.listing());
        let focus = self.browse.focus.as_ref();
        let one = focus.filter(|_| self.browse.picks.many.is_none());
        let folder = one.and_then(|f| Some(listing?.folder(f.entry)?.path.clone()));
        if let Some(folder) = folder {
            return Some((folder, true));
        }
        match &self.browse.place {
            Place::Folder(folder) if self.browse.trouble.is_none() => Some((folder.clone(), false)),
            _ => None,
        }
    }

    /// The checked files that aren't in this folder already.
    fn checked_outside(&self, folder: &Path) -> Vec<PathBuf> {
        let files = self.selection.on_disk().map(PathBuf::from);
        let mut files: Vec<_> = files.filter(|f| f.parent() != Some(folder)).collect();
        files.sort();
        files
    }

    /// What the two commands are called, Move and Copy, for `into` or for where they go by themselves. `None`: there's nothing for them to do.
    pub fn browse_put_checked_titles(&self, into: Option<&Path>) -> Option<[String; 2]> {
        let (folder, named) = match into {
            Some(folder) => (folder.to_path_buf(), true),
            None => self.checked_go_to()?,
        };
        let files = self.checked_outside(&folder);
        let movable = |how| self.browse_put_does(&files, &folder, how).is_some();
        if files.is_empty() || !movable(super::browse_put::Put::Move) {
            return None;
        }
        let what = match files.len() {
            1 => "1 Checked File".to_string(),
            n => format!("{} Checked Files", number(n)),
        };
        let place = match named {
            true => {
                let name = crate::fs_tree::display_name(&folder);
                format!("to “{}”", crate::browse_picks::short(&name))
            }
            false => "Here".into(),
        };
        Some(["Move", "Copy"].map(|verb| format!("{verb} {what} {place}")))
    }

    /// Move the checked files there, or copy them. `false`: nothing to do, or somebody is asked something right now.
    pub fn browse_put_checked(&mut self, into: Option<&Path>, moving: bool) -> bool {
        let folder = into.map(Path::to_path_buf);
        let Some(folder) = folder.or_else(|| Some(self.checked_go_to()?.0)) else {
            return false;
        };
        let how = match moving {
            true => super::browse_put::Put::Move,
            false => super::browse_put::Put::Copy,
        };
        self.browse_put(self.checked_outside(&folder), &folder, how)
    }

    /// What the empty list says. An entry that leads to nothing should at least say how something gets there.
    pub(super) fn nothing_checked_words(&self) -> Option<String> {
        let empty = self.browse.place == Place::Checked && self.browse_checked().count == 0;
        // A bare V is a name's in the list, and this one works beside the photo as well.
        empty.then(|| match self.browse_check_key() {
            None => "Nothing is checked".to_string(),
            Some(key) => format!("Nothing is checked. Press {key} to check a file."),
        })
    }

    /// The entry's x: nothing is checked any more, in no folder. Undo brings the checks back.
    pub fn uncheck_all_files(&mut self) {
        let id = self.ids_to_select();
        let ids = self.selection.uncheck_on_disk(id);
        if ids.is_empty() {
            return;
        }
        self.selection_changed();
        let words = match ids.len() {
            1 => "1 file".to_string(),
            n => format!("{} files", number(n)),
        };
        // Each has its own folder, so the place is nobody's.
        let place = (crate::selection::Deck::Files, PathBuf::from("\0"));
        self.say_unchecked(place, ids, words);
    }

    /// Say so, and let it be undone.
    pub(super) fn say_unchecked(
        &mut self,
        place: (crate::selection::Deck, PathBuf),
        ids: std::collections::HashSet<String>,
        words: String,
    ) {
        // The native shell has a message to click.
        if self.native_toast {
            let (item, now) = (self.displayed_item, self.now);
            let said = format!("{words} unchecked");
            self.export.show_notice(said, true, item, now);
        } else {
            self.show_toast(&self.deselected_words(&words, ids.len() == 1));
        }
        self.undo_stack
            .push(UndoAction::Deselected { place, ids, words });
    }
}

/// The folder that all of these are in or below. Empty when they have none in common.
fn common(folders: &std::collections::BTreeSet<&Path>) -> PathBuf {
    let mut all = folders.iter();
    let Some(first) = all.next() else {
        return PathBuf::new();
    };
    let mut common = first.to_path_buf();
    for folder in all {
        while !folder.starts_with(&common) {
            if !common.pop() {
                return PathBuf::new();
            }
        }
    }
    common
}

#[cfg(test)]
#[path = "browse_checked_tests.rs"]
mod tests;
