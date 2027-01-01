//! Several selected rows in Browse (task #361): the `AppCore` half of [`crate::browse_picks`].
//!
//! Nothing here changes what the viewer shows, except [`AppCore::browse_view_picked`], which is for that.

use super::compare::path_id;
use super::*;
use crate::browse::{At, Named, Place, Rows, Spot};
use crate::browse_picks::{Many, Pick, ToTrash};
use crate::words::number;
use std::collections::BTreeSet;
use std::ops::Range;

/// What View would open.
enum Opens {
    Nothing,
    /// The folder that's listed.
    Listed,
    /// So many files that a filter has found in it.
    Found(usize),
    Picked,
}

impl AppCore {
    /// Whether the rows are still the ones with this number.
    pub fn browse_has(&self, version: u64) -> bool {
        self.browse.version == version
    }

    /// A click with Command or Shift on a row.
    pub fn browse_pick(&mut self, at: At, how: Pick) -> bool {
        self.browse_take_keys(true);
        let Some(spot) = self.browse_spot(at) else {
            return false;
        };
        match how {
            Pick::Toggle => {
                let mut set = self.picked_entries();
                if !set.remove(&spot.entry) {
                    set.insert(spot.entry);
                }
                let picks = &mut self.browse.picks;
                (picks.anchor, picks.base) = (Some(spot.clone()), set.clone());
                self.select_entries(set, Some(spot));
            }
            Pick::Through { keep } => self.pick_through(spot, keep),
        }
        true
    }

    /// Shift with an arrow: the end of the range goes so many rows on, or back.
    pub(super) fn browse_reach(&mut self, to: usize) {
        let version = self.browse.version;
        if let Some(spot) = self.browse_spot(At { version, row: to }) {
            self.pick_through(spot, true);
        }
    }

    fn pick_through(&mut self, spot: Spot, keep: bool) {
        let Some(rows) = self.browse_rows() else {
            return;
        };
        let from = self.browse.picks.anchor.as_ref();
        let from = from.or(self.browse.focus.as_ref());
        let from = from.and_then(|a| rows.row_of(a.entry));
        let (Some(from), Some(to)) = (from, rows.row_of(spot.entry)) else {
            self.browse_focus_spot(Some(spot)); // there's nothing to go on from
            return;
        };
        let range = rows.entries[from.min(to)..=from.max(to)].iter().copied();
        let mut set: BTreeSet<usize> = range.collect();
        if keep {
            set.extend(self.browse.picks.base.iter().filter(|&&e| rows.has(e)));
        }
        if self.browse.picks.anchor.is_none() {
            self.browse.picks.anchor = self.browse.focus.clone();
        }
        self.select_entries(set, Some(spot));
    }

    /// Everything that's listed, folders as well.
    pub fn browse_pick_all(&mut self) -> bool {
        let Some(rows) = self.browse_rows().filter(|_| self.browse.rows_match()) else {
            return false;
        };
        let set: BTreeSet<usize> = rows.entries.iter().copied().collect();
        let focus = self.browse.focus.clone();
        self.select_entries(set, focus);
        true
    }

    /// No row at all.
    pub fn browse_pick_none(&mut self) {
        self.browse_focus_spot(None);
        self.browse.picks.none = true;
    }

    /// The rows in a box that somebody draws, as runs of them. `keep`: together with what was selected when they began (Command or
    /// Shift held).
    pub fn browse_pick_rows(&mut self, version: u64, rows: &[Range<usize>], keep: bool) -> bool {
        let Some(all) = self.browse_rows() else {
            return false;
        };
        if version != self.browse.version {
            return false;
        }
        let count = all.entries.len();
        let rows = rows
            .iter()
            .flat_map(|r| r.start.min(count)..r.end.min(count));
        let mut set: BTreeSet<usize> = rows.map(|r| all.entries[r]).collect();
        if keep {
            set.extend(self.browse.picks.base.iter().filter(|&&e| all.has(e)));
        }
        let focus = self.browse.focus.clone();
        self.select_entries(set, focus);
        true
    }

    /// Somebody begins to draw a box: what's selected now is what's kept with it.
    pub fn browse_begin_box(&mut self) {
        self.browse.picks.base = self.picked_entries();
    }

    /// How many files a menu's Check is about, and whether it would take the checks away: when all of them have one.
    pub fn browse_check_count(&self) -> (usize, bool) {
        let files = self.picked_file_rows();
        let all = files.iter().all(|&r| self.is_row_checked(r));
        (files.len(), !files.is_empty() && all)
    }

    /// The rows of the selected files, without folders. With a folder open in the list, files and folders are in any order.
    pub(super) fn picked_file_rows(&self) -> Vec<usize> {
        let Some(rows) = self.browse_rows().filter(|_| self.browse.rows_match()) else {
            return Vec::new();
        };
        let folders = rows.listing().map_or(0, |l| l.folders.len());
        let files = (0..rows.entries.len()).filter(|&r| rows.entries[r] >= folders);
        files.filter(|&r| self.is_picked(rows.entries[r])).collect()
    }

    /// Edit > Select Checked Files: the checked files that are listed here. Those in other folders can't be, and it says so.
    pub fn browse_pick_checked(&mut self) {
        let Some(rows) = self.browse_rows().filter(|_| self.browse.rows_match()) else {
            return;
        };
        let checked = (0..rows.entries.len()).filter(|&row| self.is_row_checked(row));
        let set: BTreeSet<usize> = checked.map(|row| rows.entries[row]).collect();
        let (here, elsewhere) = self.selection.at_stake();
        let others = (here + elsewhere).saturating_sub(set.len());
        if set.is_empty() {
            self.show_toast("No checked files are listed here");
            return;
        }
        let focus = self.browse.focus.clone();
        self.select_entries(set, focus);
        if others > 0 {
            let files = if others == 1 {
                "file isn't"
            } else {
                "files aren't"
            };
            self.show_toast(&format!("{} checked {files} listed here", number(others)));
        }
    }

    /// The selected rows, as runs of them: with everything selected in a huge folder that's one.
    pub fn browse_selected_rows(&self) -> Vec<Range<usize>> {
        let Some(rows) = self.browse_rows() else {
            return Vec::new();
        };
        let Some(many) = &self.browse.picks.many else {
            let one = self
                .browse
                .focus
                .as_ref()
                .and_then(|f| rows.row_of(f.entry));
            return one.map(|r| r..r + 1).into_iter().collect();
        };
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (row, _) in (rows.entries.iter().enumerate()).filter(|(_, e)| many.set.contains(e)) {
            match runs.last_mut().filter(|r| r.end == row) {
                Some(run) => run.end += 1,
                None => runs.push(row..row + 1),
            }
        }
        runs
    }

    /// Whether a row is selected.
    pub(super) fn is_picked(&self, entry: usize) -> bool {
        match &self.browse.picks.many {
            Some(many) => many.set.contains(&entry),
            None => self.browse.focus.as_ref().is_some_and(|f| f.entry == entry),
        }
    }

    fn picked_entries(&self) -> BTreeSet<usize> {
        if let Some(many) = &self.browse.picks.many {
            return many.set.clone();
        }
        let listed = |e: &usize| self.browse_rows().is_some_and(|r| r.has(*e));
        let focus = self.browse.focus.as_ref().map(|f| f.entry);
        focus.filter(listed).into_iter().collect()
    }

    /// `focus`: where the arrows go on from, whether it's one of them or not.
    pub(super) fn select_entries(&mut self, set: BTreeSet<usize>, focus: Option<Spot>) {
        let Some(rows) = self.browse_rows() else {
            return;
        };
        let one = set.first().copied().filter(|_| set.len() == 1);
        let one = one.and_then(|entry| {
            let id = rows.listing()?.id(entry);
            Some(Spot { entry, id })
        });
        let many = (set.len() > 1).then(|| Arc::new(Many::of(set, rows)));
        let focus = match many {
            Some(_) => focus,
            None => one,
        };
        if many == self.browse.picks.many && focus == self.browse.focus {
            return;
        }
        self.browse.picks.none = many.is_none() && focus.is_none();
        (self.browse.ours, self.browse.left) = (None, None);
        self.browse.picks.many = many;
        self.browse.picks.changes += 1;
        self.browse.focus = focus;
        self.browse.waits_at = None;
        self.emit_panels_changed();
    }

    /// The selected files and folders on disk, in the order they're listed. What's in an archive or a library has no path.
    pub fn browse_picked(&self) -> Vec<PathBuf> {
        let Some((rows, listing)) = self.browse_rows().and_then(|r| Some((r, r.listing()?))) else {
            return Vec::new();
        };
        let path = |e: usize| {
            let folder = listing.folder(e).and_then(|f| f.on_disk());
            folder.or_else(|| listing.path(e)).map(Path::to_path_buf)
        };
        match &self.browse.picks.many {
            Some(many) => {
                let picked = rows.entries.iter().filter(|e| many.set.contains(e));
                picked.filter_map(|&e| path(e)).collect()
            }
            None => {
                let one = self.browse.focus.as_ref().map(|f| f.entry);
                one.filter(|&e| rows.has(e))
                    .and_then(path)
                    .into_iter()
                    .collect()
            }
        }
    }

    // ── Delete ──

    /// The selected files go to the Trash. With more than one it asks first and says how many (the owner, 2026-12-29).
    pub fn browse_trash_picked(&mut self) {
        // Right after a letter was typed, nobody has seen yet what's selected now.
        if !self.browse.rows_match() {
            return;
        }
        let (files, folders) = self.picked_to_trash();
        if files.is_empty() && folders.is_empty() && !self.dialog_open && !self.quitting() {
            return self.show_toast(match self.browse_view().selected {
                0 => crate::command_target::NOTHING_SELECTED,
                _ => "Only files can be moved or deleted",
            });
        }
        self.browse_trash_these(self.to_trash_now(files, folders));
    }

    /// What Delete in the menu of this row is about: all the selected rows if it's one of them, and otherwise that row alone. A menu asks when it opens and keeps the
    /// answer, for its words ([`ToTrash::count`]) and for [`browse_trash_these`](Self::browse_trash_these). It can be open for a long time, and the rows can be others
    /// by then, or others can be selected. `None`: there's nothing on disk in that row, or the row is from before.
    pub fn browse_to_trash(&self, at: At) -> Option<ToTrash> {
        let spot = self.browse_spot(at).filter(|_| self.browse.rows_match())?;
        let several = self.browse.picks.many.is_some() && self.is_picked(spot.entry);
        let (files, folders) = match several {
            true => self.picked_to_trash(),
            false => {
                let listing = self.browse_rows()?.listing()?;
                let at = listing.path(spot.entry).map(Path::to_path_buf);
                let (folder, file) = match listing.folder(spot.entry) {
                    Some(_) => (at, None),
                    None => (None, at),
                };
                (file.into_iter().collect(), folder.into_iter().collect())
            }
        };
        let some = !files.is_empty() || !folders.is_empty();
        some.then(|| self.to_trash_now(files, folders))
    }

    /// These, as they are now.
    fn to_trash_now(&self, files: Vec<PathBuf>, folders: Vec<PathBuf>) -> ToTrash {
        let all = files.iter().chain(&folders).cloned().collect();
        let asked = crate::file_stamp::Asked::about(all, false, self.listed());
        ToTrash {
            asked: asked.with(self.along(&files)),
            files,
            folders,
        }
    }

    /// Exactly these go to the Trash, whatever is selected by now. With more than one it asks first.
    pub fn browse_trash_these(&mut self, these: ToTrash) {
        let ToTrash {
            files,
            folders,
            asked,
        } = these;
        if self.dialog_open || self.quitting() {
            return;
        }
        match files.len() + folders.len() {
            0 => {}
            1 => self.trash_asked(files, folders, Some(asked)),
            n => {
                let photos =
                    folders.is_empty() && files.iter().all(|f| crate::batch::is_picture(f));
                let name = crate::batch::count(n, photos);
                self.forget_delete_question();
                let asked = match folders.is_empty() {
                    true => self.about_to_trash(&files, Some(asked)),
                    false => asked,
                };
                self.browse.to_trash = Some((files, folders, asked.clone()));
                let question = contract::CoreEffect::ShowDeleteConfirm {
                    name,
                    many: true,
                    to_trash: true,
                    no_trash: false,
                };
                self.ask_once_known(asked, crate::selection::Then::Ask(question));
            }
        }
    }

    /// How many files and folders that would be, for a menu that says so before anybody is asked. It's the number in
    /// the question: what's in a selected folder isn't counted, since it goes along.
    pub fn browse_trash_count(&self) -> usize {
        let (files, folders) = self.picked_to_trash();
        files.len() + folders.len()
    }

    /// The selected files and folders that go to the Trash themselves.
    fn picked_to_trash(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (mut files, mut folders) = self.picked_paths();
        crate::folder_work::outermost(&mut files, &mut folders);
        (files, folders)
    }

    /// The answer to that. Returns false when the question was another one.
    pub(super) fn answer_browse_trash(&mut self, yes: bool) -> bool {
        let Some((files, folders, asked)) = self.browse.to_trash.take() else {
            return false;
        };
        if yes {
            self.trash_asked(files, folders, Some(asked));
        }
        true
    }

    /// The selected files, and the selected folders.
    /// Whether a folder is among what's selected.
    pub fn browse_picks_folders(&self) -> bool {
        !self.picked_paths().1.is_empty()
    }

    /// What's selected and can be viewed: the folders, and the files that aren't of a kind Blaze can't show.
    fn picked_to_view(&self) -> Vec<PathBuf> {
        let other = |p: &PathBuf| crate::video::classify_library_file(p).is_none();
        let others: HashSet<PathBuf> = self.picked_files().into_iter().filter(other).collect();
        let all = self.browse_picked().into_iter();
        all.filter(|p| !others.contains(p)).collect()
    }

    pub(super) fn picked_paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let files = self.picked_files();
        let folders = self.browse_picked();
        let of: HashSet<&PathBuf> = files.iter().collect();
        let folders = folders.into_iter().filter(|p| !of.contains(p)).collect();
        (files, folders)
    }

    fn picked_files(&self) -> Vec<PathBuf> {
        let Some((rows, listing)) = self.browse_rows().and_then(|r| Some((r, r.listing()?))) else {
            return Vec::new();
        };
        let files = rows.entries.iter().filter(|&&e| self.is_picked(e));
        let files = files.filter(|&&e| listing.folder(e).is_none());
        files
            .filter_map(|&e| listing.path(e).map(Path::to_path_buf))
            .collect()
    }

    // ── Rename ──

    /// A new folder in the one that's listed. It's selected as soon as it's there.
    pub fn browse_new_folder(&mut self) -> Result<(), String> {
        match self.browse.place.clone() {
            Place::Folder(folder) => self.new_folder(&folder),
            Place::Deck | Place::Packed(_) | Place::Checked => {
                Err("There can't be a new folder here.".into())
            }
        }
    }

    /// Give the file or folder in this row another name (task #360). `Err`: why not, in words for the person, to say beside the field. The
    /// row stays selected. One that was drawn before the rows changed is nobody's.
    pub fn browse_rename(&mut self, at: At, name: &str) -> Result<(), String> {
        match self.browse_named(at) {
            None => Err("That can't be renamed.".into()),
            Some(it) => self.browse_rename_it(&it, name),
        }
    }

    /// What's in this row, for a field that opens there for its name. The field keeps this and not the row: other programs add and delete files while somebody
    /// types, and then another file is in that row. With a row number a name went to the wrong file (Armin, 2026-12-30). **Once, when the field opens:** it also
    /// has a thread look which file that is, since another one can take its place.
    pub fn browse_named(&self, at: At) -> Option<Named> {
        let spot = self.browse_spot(at)?;
        let listing = self.browse_rows()?.listing()?;
        let path = listing.path(spot.entry)?.to_path_buf();
        let asked = crate::file_stamp::Asked::about(vec![path.clone()], false, self.listed());
        Some(Named {
            folder: listing.folder(spot.entry).is_some(),
            asked: asked.with(self.along(std::slice::from_ref(&path))),
            path,
        })
    }

    /// The same for a folder in the tree beside the list. Once, when the field opens.
    pub fn folder_named(&self, folder: &Path) -> Named {
        let path = folder.to_path_buf();
        Named {
            folder: true,
            asked: crate::file_stamp::Asked::about(vec![path.clone()], false, self.listed()),
            path,
        }
    }

    /// Where it is now, for the field to go there. `None`: it isn't listed any more, and the field ends.
    pub fn browse_row_of(&self, it: &Named) -> Option<At> {
        let rows = self.browse_rows()?;
        let id = path_id(&it.path);
        let row = rows.row_of(rows.find(&Spot { entry: 0, id })?.entry)?;
        let version = self.browse.version;
        Some(At { version, row })
    }

    /// [`browse_rename`](Self::browse_rename), wherever its row is by now. If the file has gone meanwhile, a message says so, and no other gets the name.
    pub fn browse_rename_it(&mut self, it: &Named, name: &str) -> Result<(), String> {
        if let Some(at) = self.browse_row_of(it) {
            self.browse_focus(at);
        }
        match it.folder {
            true => self.rename_the_folder(&it.path, name, Some(it.asked.clone())),
            false => self.rename_the_file(&it.path, name, Some(it.asked.clone())),
        }
    }

    /// Somebody wants to type another name for what's selected.
    pub fn browse_name_picked(&mut self) {
        let view = self.browse_view();
        let one = self.browse.focus.as_ref().filter(|_| view.selected == 1);
        match one.map(|f| f.id.clone()) {
            Some(_) if !self.selected_row_is_on_disk() => {
                self.show_toast("Only files and folders can be renamed");
            }
            Some(id) => {
                self.browse.name_wanted = Some(id);
                self.emit_panels_changed();
            }
            None if view.selected > 1 && self.rename_many.has_dialog => self.browse_rename_picked(),
            None if view.selected > 1 => {
                self.show_toast("Only one file or folder at a time can be renamed")
            }
            None => {}
        }
    }

    /// The row whose name somebody wants to type, **once**: after Rename, and for a new folder as soon as its row is there. A host asks
    /// after each `PanelsChanged`, and begins its field there.
    pub fn browse_name_now(&mut self) -> Option<At> {
        let wanted = self.browse.name_wanted.as_ref()?;
        let focus = self.browse.focus.as_ref().filter(|f| f.id == *wanted);
        let Some(focus) = focus.filter(|_| self.browse.visible) else {
            self.browse.name_wanted = None; // they've gone somewhere else meanwhile
            return None;
        };
        if !self.browse.rows_match() || focus.entry == crate::browse::NOT_YET {
            return None; // it's still being read
        }
        let row = self.browse_rows()?.row_of(focus.entry);
        self.browse.name_wanted = None;
        row.map(|row| At {
            version: self.browse.version,
            row,
        })
    }

    // ── View ──

    fn browse_opens(&self) -> Opens {
        let listed = match (&self.browse.place, self.count_found()) {
            _ if !self.browse.rows_match() => Opens::Nothing,
            (Place::Folder(_), 0) => Opens::Listed,
            (Place::Folder(_), found) => Opens::Found(found),
            (Place::Packed(_), _) => return self.packed_opens(),
            (Place::Deck, _) | (Place::Checked, 0) => Opens::Nothing,
            (Place::Checked, all) => Opens::Found(all),
        };
        let Some(listing) = self.browse_rows().and_then(|r| r.listing()) else {
            return listed;
        };
        let on_disk = |e: usize| listing.folder(e).is_some() || listing.path(e).is_some();
        match (&self.browse.picks.many, &self.browse.focus) {
            (Some(many), _) if many.set.len() == many.others => Opens::Nothing,
            (Some(many), _) if many.set.first().is_some_and(|&e| on_disk(e)) => Opens::Picked,
            (Some(_), _) => Opens::Nothing,
            // A photo that's selected is on screen already. Its folder is what else there is to open.
            (None, Some(f)) if listing.folder(f.entry).is_some() && self.is_listed(f) => {
                Opens::Picked
            }
            _ => listed,
        }
    }

    /// In an archive it's one folder at a time: the selected one, or the one that's listed.
    fn packed_opens(&self) -> Opens {
        let listing = self.browse_rows().and_then(|r| r.listing());
        let focus = self.browse.focus.as_ref().filter(|f| self.is_listed(f));
        let folder = focus.zip(listing).and_then(|(f, l)| l.folder(f.entry));
        match (self.browse.picks.many.is_some(), folder) {
            (true, _) => Opens::Nothing,
            (_, Some(_)) => Opens::Picked,
            (_, None) => Opens::Listed,
        }
    }

    /// How many files on disk a filter has found. Asked with every look at Browse, so it doesn't go through them.
    fn count_found(&self) -> usize {
        let on_disk = self.found_files().next().is_some();
        let files = |r: &Rows| r.entries.len() - r.folders - r.others;
        self.browse_rows().filter(|_| on_disk).map_or(0, files)
    }

    /// The files on disk that are listed with a filter, and that the viewer can show. None without one: then it's the folder. The checked ones aren't one.
    fn found_files(&self) -> impl Iterator<Item = &Path> {
        let some = self.browse_filters() || self.browse.place == Place::Checked;
        let rows = self.browse_rows().filter(|_| some);
        let rows = rows.and_then(|r| Some((r, r.listing()?)));
        let files = rows.into_iter().flat_map(|(rows, listing)| {
            let files = rows
                .entries
                .iter()
                .filter(|&&e| listing.folder(e).is_none() && !listing.is_other(e));
            files.filter_map(|&e| listing.path(e))
        });
        files
    }

    /// Those of them that are files of their own. A caption in the list is there as one of the other files, and isn't counted either.
    pub(super) fn found_to_view(&self) -> Vec<PathBuf> {
        use crate::text_file::beside::{in_their_folders, Here};
        let found = self.found_files().map(Path::to_path_buf).collect();
        let Some((rows, listing)) = self.browse_rows().and_then(|r| Some((r, r.listing()?))) else {
            return found;
        };
        if rows.others == 0 {
            return found;
        }
        // Whoever read the folder has said whose they are: then nobody goes through the folder again for it, on the window's thread.
        if let Some(theirs) = &listing.theirs {
            return found.into_iter().filter(|p| !theirs.contains(p)).collect();
        }
        // As the rows were made: by all that's in the folder, whatever the filter has left.
        let files = (0..listing.len()).filter_map(|e| Some((e, listing.path(e)?)));
        let files = files.filter(|&(e, _)| listing.folder(e).is_none());
        let here = in_their_folders(files.map(|(e, path)| (e, path.parent(), listing.name(e))));
        let aside: HashSet<&Path> = here
            .iter()
            .filter(|(_, here)| **here == Here::Sidecar)
            .filter_map(|(&e, _)| listing.path(e))
            .collect();
        let own = |p: &PathBuf| !aside.contains(p.as_path());
        found.into_iter().filter(own).collect()
    }

    fn is_listed(&self, spot: &Spot) -> bool {
        self.browse_rows().is_some_and(|r| r.has(spot.entry))
    }

    /// What the button for [`browse_view_picked`](Self::browse_view_picked) says: what it opens, and whether there's anything.
    pub(super) fn browse_opens_words(&self) -> (String, bool) {
        let words = match (self.browse_opens(), &self.browse.picks.many) {
            (Opens::Nothing, _) if self.browse.place == Place::Checked => {
                return ("View Files".into(), false)
            }
            (Opens::Nothing, _) => return ("View Folder".into(), false),
            (Opens::Listed, _) => "View Folder".into(),
            (Opens::Found(1), _) => "View 1 File".into(),
            (Opens::Found(n), _) => format!("View {} Files", number(n)),
            (Opens::Picked, Some(many)) => {
                let (n, what) = match (many.files() - many.others, many.folders) {
                    // The others that are selected can't be viewed, so one can be left.
                    (1, 0) => (1, "File"),
                    (0, 1) => (1, "Folder"),
                    (n, 0) => (n, "Files"),
                    (0, n) => (n, "Folders"),
                    (a, b) => (a + b, "Items"),
                };
                format!("View {} {what}", number(n))
            }
            (Opens::Picked, None) => "View Folder".into(),
        };
        (words, true)
    }

    /// And its tooltip: which folder or files that loads, which the button's words never name (the owner, 2026-12-30).
    pub fn browse_opens_tip(&self) -> String {
        let one = || {
            let focus = self.browse.focus.as_ref()?;
            let folder = self.browse_rows()?.listing()?.folder(focus.entry)?;
            let name = crate::browse_picks::short(&folder.name);
            Some(format!("Load “{name}” into the viewer"))
        };
        let words = match (self.browse_opens(), &self.browse.picks.many) {
            (Opens::Picked, None) => return one().unwrap_or_default(),
            (Opens::Picked, Some(_)) => "Load what's selected into the viewer",
            (Opens::Found(_), _) => "Load the files listed here into the viewer",
            (Opens::Nothing, _) if self.browse.place == Place::Checked => {
                "Load the files listed here into the viewer"
            }
            (Opens::Listed | Opens::Nothing, _) => "Load everything in this folder into the viewer",
        };
        words.into()
    }

    /// Show the selected folder in the viewer, or all the selected files, or the folder that's listed. It's an Open, so it ends
    /// what's playing.
    pub fn browse_view_picked(&mut self) -> bool {
        // Right after a letter was typed, nobody has seen yet what's selected now.
        if !self.browse.rows_match() {
            return false;
        }
        match self.browse_opens() {
            Opens::Nothing => false,
            Opens::Listed => self.browse_view_folder(None),
            // What somebody sees is what they get (Fabio, 2026-12-29): three were found, and the whole folder was opened.
            Opens::Found(_) => {
                let found = self.found_to_view();
                match &found[..] {
                    // An archive or a disc opens. Anything else is the one file that was found, and not its whole folder.
                    [one] if blaze_source::archive_kind(one).is_some() => {
                        self.open_paths(found, None)
                    }
                    [_] => self.view_one(found),
                    _ => self.view_together(found),
                }
                true
            }
            Opens::Picked if self.browse.packed().is_some() => {
                let view = self.browse_view();
                let row = view.focus.map(|row| At {
                    version: view.version,
                    row,
                });
                row.is_some_and(|at| self.browse_view_folder(Some(at)))
            }
            Opens::Picked => {
                let picked = self.picked_to_view();
                let some = !picked.is_empty();
                match self.browse.picks.many.is_some() {
                    true => self.view_together(picked),
                    false => self.open_paths(picked, None), // a folder
                }
                some
            }
        }
    }
}

#[cfg(test)]
#[path = "browse_picks_tests.rs"]
pub(super) mod tests;
