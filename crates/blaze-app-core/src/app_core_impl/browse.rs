//! Browse (task #260): the `AppCore` half of [`crate::browse`].
//!
//! A host shows it, passes on what's typed and clicked, and draws [`browse_view`](AppCore::browse_view) and the rows in
//! view. Whatever is about a row names it by [`At`], as it was drawn, and goes by which file that is. So a click that
//! comes late never means another file.
//!
//! **Browse has a folder of its own** (the owner, 2026-12-28): someone can dig through a tree without anything happening
//! to what's on screen or playing. Two commands do change that, and a host decides what leads to them:
//! [`browse_open`](AppCore::browse_open) with a file, and [`browse_view_folder`](AppCore::browse_view_folder). As long
//! as nobody has gone anywhere, Browse is where the viewer is and goes along with it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use super::compare::{item_id, path_id};
use super::*;
use crate::browse::{
    between, file_name, find, At, Checked, Layout, Place, Row, Rows, Sort, Spot, Stop, View,
    Viewing,
};
use crate::browse_folder::{read_with, Listing, Parts, Reading, Trouble};
use crate::browse_tiles::{Asking, Facts};
use crate::packed_folder::Packed;
use crate::text_file::proven::Looking;

impl AppCore {
    /// Open it, or put it away. The folder, the filter, the order, the focus and where it was scrolled to are still there
    /// on coming back. While it's away it does nothing at all.
    pub fn show_browse(&mut self, on: bool) {
        self.browse.comes_back = false;
        if std::mem::replace(&mut self.browse.visible, on) == on {
            return;
        }
        self.settings.browse_open = on;
        self.save_settings_soon();
        if on {
            if let Some(listing) = self.browse_listing() {
                self.browse.wake(&listing);
            }
            // With nothing open there'd be nothing to list, and that's when somebody wants to look around most.
            let empty = self.source.is_empty() && !self.scanning;
            if empty && self.browse.place == Place::Deck {
                self.begin_browse_in(self.where_browse_begins());
            }
            // Files may have come and gone meanwhile.
            self.browse.stale = true;
            self.follow_in_browse();
            self.share_tile_memory();
        } else {
            self.browse.has_keys = false;
            (self.browse.looking, self.browse.lands) = (None, None);
            self.browse.ahead = None;
            self.share_tile_memory();
            self.browse.rest();
        }
        self.emit_panels_changed();
    }

    /// Blaze has started and knows by now that nobody has handed it anything. Then there's nothing to look at, and Browse is where to go from
    /// here, if it was open the last time or this is the first one. It has the keys, as if somebody had just opened it.
    pub fn started_with_nothing(&mut self) {
        use contract::CoreEffect::{BeginArchiveOpen, BeginDirScan};
        let opens =
            |e: &contract::CoreEffect| matches!(e, BeginArchiveOpen { .. } | BeginDirScan { .. });
        let something = !self.source.is_empty()
            || self.scanning
            || self.launching
            || self.opening.is_some()
            || self.archive_load.is_some()
            || self.library_open()
            || self.effects.iter().any(opens);
        if something || self.browse.visible {
            return;
        }
        if self.bring_browse_back() {
            // Always the same place, as in Finder and Explorer: nobody has asked for anything yet, so it doesn't show where somebody was last.
            let pinned = self.settings.picker_dir.clone().into_iter();
            self.begin_browse_in(pinned.chain(crate::engine::usual_folders()).collect());
            self.follow_in_browse();
            self.browse_take_keys(true);
        }
    }

    /// As it was left, for the first folder that's opened after a start. The keys stay with the viewer. It lists that folder as soon as
    /// there's something of it. `false`: it stays closed.
    pub(super) fn bring_browse_back(&mut self) -> bool {
        let off = std::env::var_os("BLAZE_BROWSE").is_some_and(|v| v == "0");
        if !std::mem::take(&mut self.browse.comes_back) || off {
            return false;
        }
        self.browse.visible = true;
        self.browse.stale = true;
        self.share_tile_memory();
        self.emit_panels_changed();
        true
    }

    /// Whether the first of these folders is there turns out when it's read, and then it's the next one's turn. Asking first
    /// would hold everything up when its drive doesn't answer.
    pub(super) fn begin_browse_in(&mut self, mut folders: Vec<PathBuf>) {
        if folders.is_empty() {
            return;
        }
        let place = Place::Folder(folders.remove(0));
        self.go_in_browse(Stop {
            place,
            ..Default::default()
        });
        self.browse.strayed = false; // nobody has chosen it, so it goes along with what's opened next
        self.browse.else_begins = folders;
    }

    pub fn browse_visible(&self) -> bool {
        self.browse.visible
    }

    /// Open, and not hidden with Tab.
    pub fn browse_on_screen(&self) -> bool {
        self.browse.visible && !self.panels.hidden
    }

    /// Show Browse, with the keys in the list, or put it away. While Tab hides everything it only ever shows, like the
    /// other panels.
    pub fn toggle_browse(&mut self) {
        let hidden = self.panels.reveal();
        if hidden {
            self.refresh_tree_visibility();
            self.refresh_slot();
        }
        self.show_browse(hidden || !self.browse.visible);
        self.browse_take_keys(true);
        self.emit_panels_changed();
    }

    /// The file on disk that a row is about, or the folder. None for what's in an archive or a library.
    pub fn browse_path(&self, row: usize) -> Option<&Path> {
        // The rows' own listing. There may be a newer one that they aren't made from yet.
        let rows = self.browse_rows()?;
        rows.listing()?.path(*rows.entries.get(row)?)
    }

    /// Only the folders and files with these words in their names. Nothing is opened by it, however few are left.
    pub fn browse_set_filter(&mut self, text: &str) {
        self.follow_in_browse(); // so that it isn't cleared again a moment later
        if self.browse.filter != text {
            self.browse.filter = text.to_string();
            (self.browse.looks_soon, self.browse.opens_soon) = (false, false);
            self.ask_browse();
        }
    }

    /// Only files of these types, and the folders. None of them lists everything.
    pub(super) fn browse_set_types(&mut self, types: crate::media::Types) {
        if self.browse.types != types {
            self.browse.types = types;
            (self.browse.looks_soon, self.browse.opens_soon) = (false, false);
            // One that isn't checked has to be read first.
            self.read_for_browse();
            self.ask_browse();
        }
    }

    /// List all files, or only those that Blaze can show. It's kept, as the order is. The folder is read again: the others are nowhere yet.
    pub fn browse_set_all_files(&mut self, all: bool) {
        if self.settings.browse_all_files != all {
            self.settings.browse_all_files = all;
            self.save_settings_soon();
            self.browse.counts.look_again();
            self.browse.sizes.look_again();
            self.read_for_browse();
            self.emit_panels_changed();
        }
    }

    /// Whether all files are listed. `None`: there's no choosing.
    fn all_files(&self) -> Option<bool> {
        (self.browse.place != Place::Deck).then_some(self.settings.browse_all_files)
    }

    /// Whether every file of the folder has a row, unless a filter or a kind hides it.
    pub(super) fn sees_all_files(&self) -> bool {
        // Among the checked files only those are listed, and nothing that's beside them.
        self.browse_visible()
            && self.browse.place != Place::Checked
            && (self.all_files() == Some(true)
                || self.all_files().is_some() && self.browse_lists().others)
    }

    /// What goes along with these files, for a command that's given now. **The rule: nothing does that has a row of its own** on the screen and isn't one of them (the
    /// owner, 2026-12-31). So a type that Blaze learns to show has to stop being a companion. Whether all files are listed says too little: with a filter, for only one
    /// kind, in the grid or for another folder nobody sees the `.xmp` or the Live Photo's movie that stayed behind (Codex, Giz and Fabio, 2027-01-01).
    pub(super) fn along(&self, files: &[PathBuf]) -> crate::quick_sort::Along {
        let rows = self.browse_rows().filter(|_| self.browse_on_screen());
        let rows = rows.into_iter().flat_map(|rows| {
            let listing = rows.listing();
            let file = move |&entry: &usize| {
                let listing = listing?;
                listing.item(entry).and_then(|_| listing.path(entry))
            };
            rows.entries.iter().filter_map(file)
        });
        crate::quick_sort::Along::beside(files, rows).but(&self.texts_by_themselves(files))
    }

    /// The same for the photo on screen. Browse's rows don't matter there: who sorts in the viewer means the photo with all of it (the owner, 2027-01-01).
    pub(super) fn along_from_the_viewer(&self, file: &Path) -> crate::quick_sort::Along {
        let file = [file.to_path_buf()];
        crate::quick_sort::Along::default().but(&self.texts_by_themselves(&file))
    }

    /// The texts in the viewer that are called like one of these files, and aren't one of them.
    fn texts_by_themselves(&self, files: &[PathBuf]) -> Vec<PathBuf> {
        use crate::quick_sort::{begins, may_belong};
        // A photo and its notes can be in the viewer as two files: somebody has picked both. In a folder they're one, also when somebody has
        // opened the notes or a Live Photo's movie by themselves just now, which then has a place beside its photo for a while.
        // Files that were opened together with a folder have been picked as well.
        let picked = match self.can_read_again().is_empty() {
            true => None,
            false if self.browse.together.is_empty() => return Vec::new(),
            false => Some(&self.browse.together),
        };
        let all: HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
        let name = |path: &Path| Some(begins(path.file_name()?.to_str()?));
        let alike: HashSet<String> = files.iter().filter_map(|f| name(f)).collect();
        let all_of_it = (0..self.source.len()).filter(|_| picked.is_none());
        let deck = all_of_it.filter_map(|i| self.source.path(i));
        let deck = deck.chain(picked.into_iter().flatten().map(PathBuf::as_path));
        // This goes through the whole deck on the window's thread, so the names come first, and nothing is set aside for each.
        let mut small = String::new();
        let is_a_text = |path: &Path| {
            let name = path.file_name().and_then(|n| n.to_str());
            name.and_then(crate::text_file::kind_of).is_some()
        };
        let mut is_alike = |path: &Path| {
            let first = path.file_name().and_then(|n| n.to_str()?.split('.').next());
            small.clear();
            small.extend(
                first
                    .unwrap_or_default()
                    .chars()
                    .map(|c| c.to_ascii_lowercase()),
            );
            alike.contains(&small)
        };
        let apart = deck
            .filter(|p| is_alike(p))
            .filter(|p| may_belong(p) && !all.contains(p))
            // Only a text is ever a file of its own. An `.xmp` or a Live Photo's movie isn't, whoever put it in.
            .filter(|p| is_a_text(p))
            .map(Path::to_path_buf);
        apart.collect()
    }

    /// What's said when there are no rows, and whether there are files to list that Blaze can't show.
    fn browse_empty_words(&self, rows: usize) -> (String, bool) {
        let b = &self.browse;
        if rows > 0 || b.pending() || b.trouble.is_some() || b.place == Place::Checked {
            return Default::default();
        }
        let filter = b.filter.trim();
        if !filter.is_empty() {
            return (format!("Nothing here matches “{filter}”"), false);
        }
        let mut types = crate::media::Media::ALL
            .into_iter()
            .filter(|&m| b.types.has(m));
        match (types.next(), types.next()) {
            (Some(crate::media::Media::Model), None) => return ("No 3D models here".into(), false),
            (Some(one), None) => return (format!("No {} here", one.words().to_lowercase()), false),
            (Some(_), Some(_)) => return ("Nothing of these types here".into(), false),
            (None, _) => {}
        }
        let left_out = b.listing.as_ref().map_or(0, |l| l.left_out);
        let viewable = |l: &crate::browse_folder::Listing| {
            l.here.iter().sum::<usize>() > l.here[crate::media::Media::Other as usize]
        };
        match left_out {
            _ if b.place == Place::Deck => ("Nothing here".into(), false),
            0 => ("This folder is empty".into(), false),
            // Blaze can show them, but their kinds aren't checked.
            n if b.listing.as_ref().is_some_and(viewable) => {
                let files = match n {
                    1 => "one file that isn’t".to_string(),
                    n => format!("{} files that aren’t", crate::words::number(n)),
                };
                (format!("This folder has {files} listed."), true)
            }
            1 => (
                "No viewable files. There’s one other file in here.".into(),
                true,
            ),
            n => {
                let n = crate::words::number(n);
                (
                    format!("No viewable files. There are {n} other files in here."),
                    true,
                )
            }
        }
    }

    /// The order is how somebody likes the rows, in every folder, so it's kept for the next start.
    pub fn browse_set_sort(&mut self, sort: Sort) {
        if self.browse.sort != sort {
            self.browse.sort = sort;
            self.settings.browse_sort = sort.by.name().to_string();
            self.settings.browse_sort_reversed = sort.reversed;
            self.save_settings_soon();
            self.ask_browse();
        }
    }

    /// Whether the rows aren't all there is.
    pub(super) fn browse_filters(&self) -> bool {
        let b = &self.browse;
        b.visible && !(b.filter.trim().is_empty() && b.types.is_empty())
    }

    /// Finder's Command-1 and Command-2. With Browse closed they open it that way. Linux has no grid yet.
    pub(super) fn browse_as(&mut self, layout: Layout) {
        if layout == Layout::List || cfg!(any(target_os = "macos", windows, test)) {
            self.browse_set_layout(layout);
        }
        if !self.browse.visible {
            self.toggle_browse();
        }
    }

    /// A grid or a list, of the same rows. Kept for the next start.
    pub fn browse_set_layout(&mut self, layout: Layout) {
        if self.browse.layout != layout {
            self.browse.layout = layout;
            self.settings.browse_grid = layout == Layout::Grid;
            self.save_settings_soon();
            if !self.browse.open.is_empty() || !self.browse.together.is_empty() {
                self.follow_in_browse();
                self.ask_browse(); // what's in open folders comes or goes
            }
            self.emit_panels_changed();
        }
    }

    // ── Folders that are opened in the list ──

    /// Show what's in a folder below its row, or hide it again. What's listed stays, and the viewer isn't told.
    pub fn browse_set_open(&mut self, at: At, open: bool) -> bool {
        let Some(folder) = self.browse_folder_at(at) else {
            return false;
        };
        let changes = match open {
            true => self.browse.layout == Layout::List && self.browse.open.insert(folder.clone()),
            false => self.browse.open.remove(&folder),
        };
        if !changes {
            return false;
        }
        // What was selected in there isn't listed any more, and isn't selected any more either. It used to be the folder then, and Delete was about all that's in it (Fabio,
        // 2026-12-31). The arrows go on from the folder, and when that's opened again, the row is back as it was.
        if let Some(near) = self.browse_spot(at).filter(|_| !open) {
            let within = Path::new(&near.id);
            // What's in an archive is only called by its name there, so its id says nothing about these folders.
            let packed = self.browse_rows().and_then(|r| r.listing().cloned());
            let packed = packed.filter(|l| l.packed.is_some());
            let packed_in = |e: usize| packed.as_ref().is_some_and(|l| l.is_in(e, near.entry));
            let inside = |s: &&Spot| {
                s.id != near.id && (Path::new(&s.id).starts_with(within) || packed_in(s.entry))
            };
            let one = self.browse.focus.as_ref().filter(inside);
            if let Some(was) = one.filter(|_| self.browse.picks.many.is_none()).cloned() {
                let listing = self.browse_rows().and_then(|r| r.listing());
                let folder = listing.map(|l| l.folder(was.entry).is_some());
                self.browse_pick_none();
                self.browse.left = Some(crate::browse::Left { was, folder, near });
            } else if let Some(many) = self.browse.picks.many.clone() {
                // Of several, those that are still listed stay selected, from this moment on.
                let listing = self.browse_rows().and_then(|r| r.listing().cloned());
                let listed = |e: &usize| {
                    let id = listing.as_ref().map(|l| l.id(*e)).unwrap_or_default();
                    id == near.id || !(Path::new(&id).starts_with(within) || packed_in(*e))
                };
                let set: std::collections::BTreeSet<usize> =
                    many.set.iter().copied().filter(listed).collect();
                if set.is_empty() {
                    self.browse_pick_none();
                } else if set.len() < many.set.len() {
                    let focus = self.browse.focus.clone();
                    let entry = focus.filter(|f| set.contains(&f.entry)).map(|f| f.entry);
                    let entry = entry.or(set.first().copied()).unwrap_or(near.entry);
                    let id = listing.map(|l| l.id(entry)).unwrap_or_default();
                    self.select_entries(set, Some(Spot { entry, id }));
                }
            }
        }
        self.browse.opened = true;
        self.read_for_browse();
        self.emit_panels_changed();
        true
    }

    /// The right arrow in the list: open the folder. The left one: close it, or go to the folder that this is in.
    pub(super) fn browse_unfold(&mut self, open: bool) {
        let version = self.browse.version;
        let Some(row) = self.browse_view().focus else {
            return;
        };
        if self.browse_set_open(At { version, row }, open) || open {
            return;
        }
        let up = self.browse_rows().and_then(|rows| {
            let folder = rows.listing()?.above(*rows.entries.get(row)?)?;
            rows.row_of(folder)
        });
        if let Some(row) = up {
            self.browse_focus(At { version, row });
        }
    }

    // ── Going from folder to folder ──

    /// Look into this folder. The viewer isn't told.
    pub fn browse_to(&mut self, folder: PathBuf) {
        // A photo library is a folder on disk, and nobody looks into it that way.
        if blaze_source::is_photo_library(&folder) {
            return;
        }
        let place = self.place_at(folder);
        if place == self.browse.place {
            return self.browse_refresh();
        }
        self.browse.leave_a_trail();
        let filter = String::new();
        self.step_in_browse(Stop {
            place,
            filter,
            ..Default::default()
        });
    }

    /// The archive that's open, with all its names, for the folders in it. A PDF has pages and no folders, also when it's in an archive.
    pub(super) fn open_archive_names(&self) -> Option<Packed> {
        let scope = self.archive_scope.as_ref()?;
        let at = scope.full.container().filter(|_| !self.shows_pages())?;
        let mut archive = Packed {
            at: at.to_path_buf(),
            whole: scope.full.clone(),
            contents: Arc::new([]),
            aside: Arc::default(),
        };
        let names = self.browse.names.as_ref();
        if let Some(names) = names.filter(|n| n.are_of(&archive)) {
            (archive.contents, archive.aside) = (names.files.clone(), names.aside.clone());
        }
        Some(archive)
    }

    fn shows_pages(&self) -> bool {
        self.source.page(0).is_some()
    }

    /// What a path in the browser stands for. **It goes by the archive that's open, and not by how a path looks:** a folder on a disk can be called `trip.zip` as well.
    pub(super) fn place_at(&self, folder: PathBuf) -> Place {
        let archive = self.archive_on_disk().filter(|_| !self.shows_pages());
        match archive.is_some_and(|a| folder.starts_with(a)) {
            true if self.archive_scope.is_some() => Place::Packed(folder),
            _ => match self.archive_on_disk() == Some(&folder) {
                true => Place::Deck, // the PDF whose pages these are
                false => Place::Folder(folder),
            },
        }
    }

    /// Whether this can only be a made-up path: it leads into the file that the open archive is. Nothing can be put there.
    pub(super) fn is_in_the_archive(&self, path: &Path) -> bool {
        self.archive_on_disk().is_some_and(|a| path.starts_with(a))
    }

    /// The same without the archive itself, which is a file like any other and can be moved.
    pub(super) fn is_only_in_the_archive(&self, path: &Path) -> bool {
        self.is_in_the_archive(path) && self.archive_on_disk() != Some(path)
    }

    /// List everything the viewer has open, with what's in folders below, too.
    pub fn browse_all_open(&mut self) {
        if self.browse.place != Place::Deck {
            self.browse.leave_a_trail();
            self.step_in_browse(Stop::default());
        }
    }

    /// The folder this one is in, with the focus on where one comes from. `false`: there's none.
    pub fn browse_up(&mut self) -> bool {
        let Some((folder, from)) = self.above_browse() else {
            return false;
        };
        self.browse.leave_a_trail();
        let id = path_id(&from);
        self.step_in_browse(Stop {
            place: self.place_at(folder),
            focus: Some(Spot { entry: 0, id }),
            ..Default::default()
        });
        true
    }

    /// Where Up goes, and which row it comes from there.
    pub(super) fn above_browse(&self) -> Option<(PathBuf, PathBuf)> {
        let from = match &self.browse.place {
            Place::Folder(folder) | Place::Packed(folder) => folder.as_path(),
            Place::Deck => (self.disk_container()).or(self.scan_root.as_deref())?,
            Place::Checked => return None,
        };
        let folder = from.parent().filter(|p| !p.as_os_str().is_empty())?;
        Some((folder.to_path_buf(), from.to_path_buf()))
    }

    /// The place before this one, as it was left. `false`: this is where it began.
    pub fn browse_back(&mut self) -> bool {
        let mut from = self.browse.back.iter();
        let Some(at) = from.rposition(|stop| self.leads_elsewhere(stop)) else {
            return false;
        };
        self.browse.back.truncate(at + 1);
        let Some(stop) = self.browse.back.pop() else {
            return false;
        };
        self.browse.forward.push(self.browse.stop());
        self.step_in_browse(stop);
        true
    }

    pub fn browse_forward(&mut self) -> bool {
        let mut from = self.browse.forward.iter();
        let Some(at) = from.rposition(|stop| self.leads_elsewhere(stop)) else {
            return false;
        };
        self.browse.forward.truncate(at + 1);
        let Some(stop) = self.browse.forward.pop() else {
            return false;
        };
        self.browse.back.push(self.browse.stop());
        self.step_in_browse(stop);
        true
    }

    /// Refresh: somebody wants to see what's there now, and the sizes and counts of folders as well.
    pub fn browse_refresh(&mut self) {
        // In an archive that isn't the same any more there's nothing to read again but all of it.
        if self.browse.packed().is_some() {
            if self.open_changed_archive() {
                return;
            }
            self.still_there.archive.refresh();
        }
        self.browse.counts.look_again();
        self.browse.sizes.refresh();
        self.browse_reads_again();
    }

    /// Read the folder again.
    pub(super) fn browse_reads_again(&mut self) {
        self.browse.stale = true;
        self.browse.trouble_before = self.browse.says_trouble();
        self.browse.trouble = None;
        self.read_for_browse();
        self.emit_panels_changed();
    }

    /// A command of Blaze's own is **done**, and these files and folders aren't there any more. If what's selected in the list is among them, the next one is
    /// selected. If it failed nothing went, and whatever happens to the file then isn't Blaze's doing (Armin, 2026-12-30: a Delete that came too late, and
    /// another one, and a whole folder was gone).
    pub(super) fn ours_went<'a>(&mut self, gone: impl IntoIterator<Item = &'a PathBuf>) {
        let gone: HashSet<String> = gone.into_iter().map(|p| path_id(p)).collect();
        let went = |id: &str| {
            let mut above = Path::new(id).ancestors().filter_map(Path::to_str);
            gone.contains(id) || above.any(|a| gone.contains(a))
        };
        let b = &mut self.browse;
        if let Some(left) = b.left.as_ref().filter(|_| b.focus.is_none()) {
            // The rows are without it already.
            if went(&left.was.id) {
                b.focus = b.rows.as_ref().and_then(|r| r.find(&left.near));
                b.left = None;
                b.picks.none = b.focus.is_none();
                b.picks.changes += 1;
                self.emit_panels_changed();
            }
            return;
        }
        let Some(id) = b.focus.as_ref().map(|f| f.id.clone()) else {
            return;
        };
        let listing = b.rows.as_ref().and_then(|r| r.listing());
        let all = (b.picks.many.as_ref().zip(listing))
            .is_some_and(|(many, l)| many.set.iter().all(|&e| went(&l.id(e))));
        if went(&id) || all {
            b.ours = Some(crate::browse::Ours { id, all });
        }
    }

    /// Something has happened to these files. The folder that's listed may hold them, even if the viewer is elsewhere.
    pub(super) fn browse_hears_of(&mut self, paths: &[PathBuf]) {
        if let Some(folder) = self.browse.reads() {
            let open = &self.browse.open;
            let listed = |f: &Path| f == folder || open.contains(f);
            let nested = self.browse.is_nested();
            let one_of_them = |p: &PathBuf| nested && self.browse.together.contains(p);
            let stale = paths.iter().filter_map(|p| p.parent()).any(listed);
            self.browse.stale |= stale || paths.iter().any(one_of_them);
        }
        self.browse.counts.look_again();
        self.browse.sizes.look_again();
    }

    /// To a folder above the one that's listed, by a click on its name. As with Up, the focus is on where somebody comes from.
    pub fn browse_to_above(&mut self, folder: PathBuf) {
        let from = self.above_browse().map(|(_, from)| from);
        let from = from.and_then(|f| {
            let child = f.ancestors().find(|a| a.parent() == Some(&*folder))?;
            Some(path_id(child))
        });
        let Some(id) = from else {
            return self.browse_to(folder);
        };
        self.browse.leave_a_trail();
        self.step_in_browse(Stop {
            place: self.place_at(folder),
            focus: Some(Spot { entry: 0, id }),
            ..Default::default()
        });
    }

    /// A step that somebody takes. Whoever goes somewhere else isn't typing where to go any more. Browse's own steps leave the address field alone: with Go to
    /// Folder it opens, and only then finds out where it begins.
    pub(super) fn step_in_browse(&mut self, stop: Stop) {
        self.browse_close_address();
        self.go_in_browse(stop);
    }

    /// Back can lead to a folder in an archive that isn't open any more. Then it's the folder that the archive is in, with the row of that. Which part of the path is the
    /// archive can only be told by the names now, and at worst it's a folder further up.
    fn still_a_place(&self, stop: Stop) -> Stop {
        let Place::Packed(folder) = &stop.place else {
            return stop;
        };
        let place = self.place_at(folder.clone());
        if matches!(place, Place::Packed(_)) {
            return stop;
        }
        let archives = folder.ancestors();
        let archive = archives.filter(|p| blaze_source::archive_kind(p).is_some());
        let Some((archive, above)) = archive.last().and_then(|a| Some((a, a.parent()?))) else {
            return Stop::default();
        };
        let id = path_id(archive);
        Stop {
            place: Place::Folder(above.to_path_buf()),
            focus: Some(Spot { entry: 0, id }),
            ..Default::default()
        }
    }

    /// Whether somebody would see that they've gone there. The folders of an archive that isn't open any more are all the folder that it's in, and before them there's often that same
    /// folder once more. Six presses of Back did nothing there (Armin, 2026-12-31).
    fn leads_elsewhere(&self, stop: &Stop) -> bool {
        let same = |place: &Place| *place == self.browse.place && stop.filter == self.browse.filter;
        if !matches!(stop.place, Place::Packed(_)) {
            return !same(&stop.place);
        }
        let only_the_place = Stop {
            place: stop.place.clone(),
            ..Default::default()
        };
        !same(&self.still_a_place(only_the_place).place)
    }

    pub(super) fn go_in_browse(&mut self, stop: Stop) {
        let stop = self.still_a_place(stop);
        self.browse.go(stop);
        self.browse.strayed = self.browse.place != self.place_of_viewer();
        self.follow_in_browse();
        self.emit_panels_changed();
    }

    /// Show a folder in the viewer: the one in this row, or the one that Browse is in. This is Open Folder, so it ends
    /// what's playing.
    pub fn browse_view_folder(&mut self, at: Option<At>) -> bool {
        let folder = match at {
            Some(at) => self.browse_folder_at(at),
            None => match &self.browse.place {
                Place::Folder(folder) | Place::Packed(folder) => Some(folder.clone()),
                Place::Deck | Place::Checked => None,
            },
        };
        let there = folder.is_some();
        if let Some(folder) = folder {
            self.view_folder(folder);
        }
        there
    }

    /// Have a folder in the viewer that the browser lists, or that's a row in it.
    pub(super) fn view_folder(&mut self, folder: PathBuf) {
        if self.browse.packed().is_none() {
            return self.open_paths(vec![folder], None);
        }
        // Another archive is there now, and the places of this one lead nowhere in it. The message says to open it again, and this is the button for it.
        if self.go_into_changed_archive() {
            return;
        }
        // A made-up path is never looked for on a disk.
        let archive = self.open_archive_names();
        if let Some(name) = archive.and_then(|archive| archive.name_of(&folder)) {
            self.rescope_archive(name);
        }
    }

    /// The path of a row's folder, which is made up for one in an archive. Only for going there and for opening it in the list.
    fn browse_folder_at(&self, at: At) -> Option<PathBuf> {
        self.row_folder(at).map(|f| f.at().to_path_buf())
    }

    fn row_folder(&self, at: At) -> Option<crate::browse_folder::Folder> {
        let spot = self.browse_spot(at)?;
        self.browse_rows()?.listing()?.folder(spot.entry).cloned()
    }

    /// Into the folder of a row. One in an archive leads there or nowhere, and never to a folder on a disk, whatever its path looks like.
    fn go_into(&mut self, folder: &crate::browse_folder::Folder) {
        let to = folder.at().to_path_buf();
        let inside = matches!(self.place_at(to.clone()), Place::Packed(_));
        if folder.on_disk().is_some() || inside {
            self.browse_to(to);
        }
    }

    // ── What's listed ──

    /// The list that somebody sees, for a command to be about what's in it ([`Asked`](crate::file_stamp::Asked)). `None`: there's none on screen.
    pub(super) fn listed(&self) -> Option<Listing> {
        let rows = self.browse_visible().then(|| self.browse_rows()).flatten();
        rows.and_then(|r| r.listing().cloned())
    }

    /// What there is in the place that Browse is in. `None`: that's still being read.
    fn browse_listing(&self) -> Option<Listing> {
        let mut listing = match self.browse.place {
            Place::Deck if self.browse.is_nested() => self.browse.listing.clone()?,
            Place::Deck => Listing::of_deck(&self.source),
            // Pictures side by side have no room for what's in a folder.
            Place::Folder(ref folder) | Place::Packed(ref folder)
                if self.browse.layout == Layout::Grid =>
            {
                let flat = self.browse.parts.get(folder).cloned();
                flat.or_else(|| self.browse.listing.clone())?
            }
            Place::Folder(_) | Place::Packed(_) | Place::Checked => self.browse.listing.clone()?,
        };
        if listing.facts.is_none() {
            listing.facts = self.browse.known_about(&listing.files);
        }
        Some(listing)
    }

    pub(super) fn ask_browse(&mut self) {
        let Some(listing) = self.browse_listing() else {
            return; // it's asked when it's here
        };
        if self.browse.visible && self.browse.sort.by.needs_facts() && listing.facts.is_none() {
            let shown = (self.browse_rows())
                .is_some_and(|r| r.from(&listing.files) && self.browse.rows_match());
            self.ask_about_all(&listing);
            if shown {
                return; // they stay as they are until it's known
            }
        }
        if self.browse.visible {
            let begin = self.browse.focus.is_none();
            let here = begin.then(|| self.on_screen_in(&listing)).flatten();
            self.browse.ask(&listing, here);
            self.emit_panels_changed();
        } else {
            self.browse.outdated();
        }
    }

    /// Ask for the sizes and dates of everything in `listing`, for an order that goes by them. Where the system says them
    /// together with the names, nobody ever gets here.
    fn ask_about_all(&mut self, listing: &Listing) {
        if self.browse.asks_about(&listing.files) {
            return;
        }
        self.browse.asking_about = Some(Arc::downgrade(&listing.files));
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        self.browse.asking = Some(Asking {
            about: Vec::new(),
            listing: self.browse.version,
            off: off.clone(),
            answer,
            asked: self.now,
        });
        let first = (0..listing.len()).find_map(|e| listing.path(e));
        let drive = first.map_or(crate::readers::Place::Here, crate::readers::Place::to_list);
        let (listing, stop) = (listing.clone(), off.clone());
        self.tree_readers.run(drive, off, move || {
            let about = |entry: usize| match listing.path(entry) {
                Some(path) => Facts::of(path),
                // An archive says how large what's in it is.
                None => Facts {
                    size: (listing.item(entry))
                        .filter(|_| !listing.has_pages())
                        .and_then(|i| listing.files.size_hint(i)),
                    ..Facts::default()
                },
            };
            let all = (0..listing.len()).take_while(|_| !stop.load(Ordering::Relaxed));
            let _ = tell.send(all.map(about).collect());
        });
    }

    /// Take them in, and put the rows in order. Whether they've come.
    fn poll_all_facts(&mut self) -> bool {
        let Some(asking) = &self.browse.asking else {
            return false;
        };
        let facts = match asking.answer.try_recv() {
            Err(TryRecvError::Empty) => return false,
            facts => facts.unwrap_or_default(),
        };
        let listing = self.browse_listing();
        let right = listing.filter(|l| self.browse.asks_about(&l.files));
        self.browse.asking = None;
        let Some(listing) = right else {
            // The folder was read again meanwhile, or one was opened in it. That's asked about now.
            self.ask_browse();
            return true;
        };
        // One for each, or nobody could say. Then nothing is known, and nobody asks again for these.
        let whole = facts.len() == listing.len();
        let facts = match whole {
            true => facts,
            false => vec![Facts::default(); listing.len()],
        };
        self.browse.known = Some((Arc::downgrade(&listing.files), facts.into()));
        self.ask_browse();
        true
    }

    /// Where the file on screen is in `listing`.
    fn on_screen_in(&self, listing: &Listing) -> Option<usize> {
        let item = self.displayed_item?;
        match &self.browse.place {
            Place::Deck if self.browse.is_nested() => {
                let entry = listing.entry_near(self.source.path(item)?, self.browse.near.get())?;
                self.browse.near.set(entry);
                Some(entry)
            }
            Place::Deck => Some(item),
            Place::Packed(_) => {
                let name = self.source.name(item);
                let entry = listing.packed_entry_near(name, self.browse.near.get())?;
                self.browse.near.set(entry);
                Some(entry)
            }
            Place::Checked => {
                let path = self
                    .source
                    .path(item)
                    .filter(|_| self.selection.contains(item))?;
                let entry = listing.entry_near(path, self.browse.near.get())?;
                self.browse.near.set(entry);
                Some(entry)
            }
            Place::Folder(folder) => {
                let path = self.source.path(item)?;
                let nested = listing.above.is_some() && path.starts_with(folder);
                if !(nested || path.parent() == Some(folder)) {
                    return None;
                }
                let entry = listing.entry_near(path, self.browse.near.get())?;
                self.browse.near.set(entry);
                Some(entry)
            }
        }
    }

    /// The viewer may have another deck: more of the same folder, the folder read anew, or another one. And the rows may
    /// have to be made.
    fn follow_in_browse(&mut self) {
        if self.browse.viewer_has_news(&self.source) {
            self.viewer_moves_browse();
        }
        self.nest_in_browse();
        self.read_for_browse();
        self.list_checked();
        let files = self.browse_listing().map(|l| l.files);
        if files.is_some_and(|f| self.browse.is_new(&f)) {
            self.ask_browse();
        }
    }

    /// Have the folders open that are viewed together, when somebody comes to them, and leave them as they've left them after that.
    fn nest_in_browse(&mut self) {
        let b = &mut self.browse;
        if !b.is_nested() || b.nested_for == b.together {
            return;
        }
        let before = std::mem::replace(&mut b.nested_for, b.together.clone());
        let same =
            |a, b| crate::browse_folder::first_level(a).eq(crate::browse_folder::first_level(b));
        if !before.is_empty() && same(&before, &b.together) {
            // One has joined them, which is in one of them (`look_among_the_others`). Its row is there.
            b.stale = true;
            return;
        }
        let left = b.nested_left.as_ref().filter(|(of, _)| *of == b.together);
        b.open = match left {
            Some((_, open)) => open.clone(),
            None => crate::browse_folder::all_open(&b.together),
        };
        (b.listing, b.reading, b.trouble) = (None, None, None);
        b.trouble_before = None;
        b.parts.clear();
        b.stale = true;
    }

    fn viewer_moves_browse(&mut self) {
        let viewing = self.viewing();
        let another = std::mem::replace(&mut self.browse.viewing, viewing) != self.browse.viewing;
        // Files from the folder that was open have the same root as that.
        if self.browse_goes_to_viewed() {
            return;
        }
        let folder = match &self.browse.place {
            Place::Folder(folder) | Place::Packed(folder) => Some(folder.as_path()),
            Place::Deck | Place::Checked => None,
        };
        // A folder of an archive that isn't open any more can't be listed, wherever somebody has gone in it.
        let open = self
            .archive_on_disk()
            .filter(|_| self.archive_scope.is_some());
        let closed = |f: &Path| !open.is_some_and(|a| f.starts_with(a));
        let closed = self.browse.packed().is_some_and(closed);
        if !another && !closed {
            // Something was deleted, or added, or somebody asked for it to be read again.
            let inside = folder.is_some_and(|f| f.starts_with(&self.root));
            let inside = inside || self.browse.is_nested();
            self.browse.stale |= inside && !self.browse.arriving;
            return;
        }
        let place = self.place_of_viewer();
        // A photo from a folder that's open in the list is right there, too.
        let open =
            matches!(&place, Place::Folder(f) | Place::Packed(f) if self.browse.open.contains(f));
        let same = folder.is_some()
            && !closed
            && (self.browse.place == place || open || folder == self.scan_root.as_deref());
        if same {
            // The viewer comes to where Browse is.
            self.browse.strayed = false;
        } else if !self.browse.strayed || closed {
            self.browse.strayed = false;
            self.browse.go(Stop {
                place,
                ..Default::default()
            });
        }
        self.browse.arriving = self.scanning;
    }

    fn viewing(&self) -> Viewing {
        let archive = self.archive_scope.as_ref();
        let album = self.library_view.as_ref();
        Viewing {
            root: self.root.clone(),
            archive: archive.map(|a| {
                let file = a.full.container().unwrap_or(Path::new(""));
                (file.to_path_buf(), a.prefix.clone())
            }),
            album: album.and_then(|v| v.current.clone()),
        }
    }

    /// The folder of what's on screen, for a deck that's a folder on disk or an archive. Anything else is listed as a whole.
    fn place_of_viewer(&self) -> Place {
        let item = self.playlist.current();
        let item = item.filter(|&i| self.scan_root.is_some() && self.source.feature(i).is_none());
        let folder = item.and_then(|i| self.source.path(i)?.parent());
        if let Some(folder) = folder {
            return Place::Folder(folder.to_path_buf());
        }
        // The same goes for an archive: the folder in it that the photo is in.
        let inside = self.open_archive_names().and_then(|archive| {
            let photo = archive.path_of(self.source.name(self.playlist.current()?));
            Some(photo.parent()?.to_path_buf())
        });
        inside.map_or(Place::Deck, Place::Packed)
    }

    /// Have the folder read, if it has to be. The drive is asked on one of the tree's threads.
    pub(super) fn read_for_browse(&mut self) {
        let b = &mut self.browse;
        let lists = b.reads().or_else(|| b.packed()).map(Path::to_path_buf);
        let Some(folder) = lists else {
            return;
        };
        let archive = self.browse.packed().and(self.open_archive_names());
        let changed = self.archive_has_changed();
        let b = &mut self.browse;
        // Whoever leaves an archive needs its names no more.
        let had = b.names.as_ref().zip(archive.as_ref());
        if !had.is_some_and(|(names, archive)| names.are_of(archive)) {
            // What's in its place by now has another table of contents.
            let archive = archive.as_ref().filter(|_| b.visible && !changed);
            if archive.is_some() {
                self.still_there.archive.look_again();
            }
            let (readers, now) = (&self.tree_readers, self.now);
            b.names = archive.map(|a| crate::packed_folder::Names::read(a, readers, now));
        }
        let together = b.is_nested().then(|| b.together.clone());
        let shown = self.browse_lists();
        let b = &mut self.browse;
        let anew = b.stale || b.shown != Some(shown);
        let old = anew || b.opened;
        // While the viewer reads a folder, only what isn't there at all is worth asking for.
        let wanted = b.listing.is_none() && b.trouble.is_none() || !self.scanning;
        if !(b.visible && old && wanted) || b.reading.is_some() {
            return;
        }
        let unfolds = b.opened;
        (b.stale, b.shown, b.opened) = (false, Some(shown), false);
        // What's there already is only woven anew. The rows on screen are still from it, so it stays until then.
        let mut parts = match anew {
            true => Parts::new(),
            false => b.parts.clone(),
        };
        let open = b.open.clone();
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let stop = off.clone();
        #[cfg(test)]
        let test_read = b.read.clone();
        let asked = self.now;
        b.reading = Some(Reading {
            off: off.clone(),
            answer,
            asked,
            unfolds,
        });
        // A folder that's opened in the list may be on a drive of its own, or one the Mac asks about. That's the one that can
        // take long, so it's the one this counts for.
        let list = crate::readers::Place::to_list;
        let here = list(&folder);
        let drive = open.iter().map(|f| list(f)).find(|p| *p != here);
        let mut drive = drive.unwrap_or(here);
        if archive.is_some() {
            drive = crate::readers::Place::Here; // the names are in memory, and no drive is asked
        }
        self.tree_readers.run(drive, off, move || {
            let read = |folder: &Path| {
                if let Some(archive) = &archive {
                    return archive.list(folder, shown.others).ok_or(Trouble::Gone);
                }
                if let Some(together) = together.as_ref().filter(|_| folder.as_os_str().is_empty())
                {
                    return crate::browse_folder::read_together(together);
                }
                #[cfg(test)]
                if let Some(read) = &test_read {
                    return read(folder, shown, &stop);
                }
                crate::browse_folder::read(folder, shown, &stop)
            };
            let listing = read_with(&folder, &open, &mut parts, read);
            let _ = tell.send((listing, parts));
        });
    }

    /// Take in the folder, if it has been read. Whether there's something new to show.
    fn poll_browse_folder(&mut self) -> bool {
        let Some(reading) = &self.browse.reading else {
            return false;
        };
        let unfolds = reading.unfolds;
        let (read, parts) = match reading.answer.try_recv() {
            Ok(read) => read,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => (Err(Trouble::Unreadable), Parts::new()),
        };
        // Read again and found as it was: nothing is drawn anew for that, and whoever is in the middle of something isn't disturbed.
        let had = self.browse.listing.as_ref();
        let same = match (&read, had) {
            (Ok(now), Some(had)) => now.is_like(had),
            _ => Some(false),
        };
        self.browse_was_read(same == Some(false));
        if same == Some(true) && self.browse.trouble.is_none() && !unfolds {
            self.browse.reading = None;
            self.read_for_browse(); // something may have changed in there meanwhile
            if self.browse.reading.is_none() {
                self.browse.ours = None; // it's as it was, so what we took away is there again
            }
            return false;
        }
        self.browse.parts = parts;
        self.browse.reading = None;
        if let (true, Ok(_)) = (self.browse.is_nested(), &read) {
            let b = &mut self.browse;
            let there = b.parts.get(Path::new("")).map_or(0, |top| top.len());
            let all = crate::browse_folder::first_level(&b.together).count();
            b.nested_gone = all.saturating_sub(there);
        }
        self.browse.trouble = read.as_ref().err().copied();
        self.browse.trouble_before = None;
        self.browse.listing = read.ok();
        if !self.browse.stale {
            self.checks_go_with_their_files();
        }
        self.read_for_browse(); // something may have changed in there meanwhile
        self.browse_tree_learns();
        if self.browse.listing.is_some() {
            self.ask_browse();
        } else if !self.browse.else_begins.is_empty() {
            let next = std::mem::take(&mut self.browse.else_begins);
            self.begin_browse_in(next);
        } else {
            self.browse.rows = None;
            self.browse.version += 1;
            self.browse.never_mind_the_rows();
        }
        true
    }

    /// A checked file that isn't in its folder any more is gone, and its check with it.
    fn checks_go_with_their_files(&mut self) {
        let id = self.ids_to_select();
        for (folder, listing) in &self.browse.parts {
            if !listing.whole || !self.selection.knows_any(folder) {
                continue;
            }
            let files = listing.folders.len()..listing.len();
            let there = files.filter(|&f| {
                let path = listing.path(f).and_then(Path::to_str);
                path.map_or_else(
                    || self.selection.knows(folder, &listing.id(f)),
                    |id| self.selection.knows(folder, id),
                )
            });
            let there: HashSet<String> = there.map(|f| listing.id(f)).collect();
            self.selection.keep_only(folder, &there, &id);
        }
    }

    /// When to look again. Nothing to do and nobody to wake while Browse is closed, or its rows are up to date.
    pub fn tick_browse(&mut self, now: Instant) -> Option<Instant> {
        const SOON: Duration = Duration::from_millis(250);
        const LATER: Duration = Duration::from_millis(100);
        if !self.browse.visible {
            self.leave_other_card();
            return None;
        }
        self.follow_in_browse();
        self.tick_browse_eye();
        self.browse.arriving &= self.scanning;
        if self.browse.names.as_mut().is_some_and(|n| n.poll()) {
            self.browse.stale = true;
            self.read_for_browse();
        }
        let mut new = self.poll_browse_folder();
        new |= self.poll_all_facts();
        if self.browse.poll() {
            new = true;
            // The photo on screen may have come back a moment ago, before its row did.
            if self.browse.waits_at.is_some() {
                self.go_along();
            }
        }
        if self.browse.rows_match() {
            if self.browse.opens_soon {
                self.browse_open_found();
            } else if self.browse.looks_soon {
                self.browse_begin_at_a_row();
            }
        }
        self.play_whats_opened();
        self.tick_browse_ahead();
        self.look_into_where_they_stay();
        self.open_whats_looked_into();
        self.tick_other_card();
        // The row on screen is marked. While somebody holds a key and photos go by, only that moves ([`Follow`]), and the
        // host has a whole view again with the last one.
        // After an undo another photo can have the number that the last one had.
        let on_screen = (self.content_gen, self.displayed_item);
        if self.browse.on_screen != on_screen {
            self.browse.on_screen = on_screen;
            self.go_along();
            let held = self.held_nav().is_some();
            self.browse.followed |= held;
            new |= !held;
        }
        if self.browse.followed && self.held_nav().is_none() {
            self.browse.followed = false;
            new = true;
        }
        new |= self.go_on_in_the_next_folder();
        self.browse.follow = self.browse_follows();
        new |= self.drive_browse_tree();
        new |= self.tick_browse_tiles();
        new |= self.tick_browse_counts();
        new |= self.tick_browse_sizes();
        new |= self.poll_address();
        if new {
            self.emit_panels_changed();
        }
        let watch = self.tick_browse_watch();
        // Whoever waits for a drive that takes long doesn't look with every frame.
        let (tree_waits, tree_asked) = self.browse_tree_waits();
        let (b, tiles) = (&self.browse, &self.browse.tiles);
        let drives = [
            b.reading.as_ref().map(|r| r.asked),
            tiles.asking.as_ref().map(|a| a.asked),
            b.counts.asking.as_ref().map(|a| a.asked),
            b.sizes.adding.as_ref().map(|a| a.began),
            b.asking.as_ref().map(|a| a.asked),
            b.names.as_ref().and_then(|n| n.coming_since()),
            b.address.asking.as_ref().map(|a| a.asked),
            b.address.going.as_ref().map(|a| a.asked),
            b.looking.as_ref().map(|_| self.now),
            self.other_card_waits().then_some(self.now),
            b.lands.as_ref().map(|l| l.1),
            b.ahead.as_ref().and_then(|a| a.waits()),
            tree_asked,
        ];
        let soon = b.arranging() || tiles.working();
        let soon = soon || drives.iter().flatten().any(|&asked| now < asked + SOON);
        let next = if soon { self.frame_interval } else { LATER };
        let waiting = soon || tree_waits || drives.iter().any(Option::is_some);
        let next = waiting.then(|| now + next);
        let typing = self.tick_browse_typing();
        // A folder that's added up again after a while.
        let sizes = self.browse.sizes.due.filter(|&due| due > now);
        let waits = next.into_iter().chain(watch).chain(typing).chain(sizes);
        waits.min()
    }

    // ── What a host draws ──

    /// The rows that can be drawn.
    pub(super) fn browse_rows(&self) -> Option<&Rows> {
        let rows = self.browse.rows.as_ref();
        rows.filter(|r| r.listing().is_some())
    }

    /// Grid or list, for View ▸ Browse as Grid and Browse as List: cheaper for the menus than all of [`browse_view`].
    pub fn browse_layout(&self) -> Layout {
        self.browse.layout
    }

    pub fn browse_view(&self) -> View {
        let (b, rows) = (&self.browse, self.browse_rows());
        let row = |spot: &Option<Spot>| rows?.row_of(spot.as_ref()?.entry);
        let checked = rows.map_or(Checked::default(), |r| self.checked_in_browse(r));
        let (opens, can_view) = self.browse_opens_words();
        let (empty, offers_all_files) =
            self.browse_empty_words(rows.map_or(0, |r| r.entries.len()));
        // A folder that can't be read because its network drive isn't connected.
        let trouble = b.says_trouble();
        let unread = match &b.place {
            Place::Folder(folder) if trouble.is_some() => Some(folder),
            _ => None,
        };
        let away = unread.and_then(|folder| self.browse_away(folder));
        let away_folder = unread.filter(|_| away.is_some());
        // Or because its server has refused.
        let refused = unread.filter(|_| trouble == Some(Trouble::NotLetIn));
        let refused = refused.and_then(|folder| {
            crate::network_place::Place::of_windows_path(&folder.to_string_lossy())
        });
        View {
            all_files: self.all_files(),
            empty,
            offers_all_files,
            version: b.version,
            filter: b.filter.clone(),
            types: b.types,
            counts: rows.map_or(Default::default(), |r| r.counts),
            sort: b.sort,
            layout: b.layout,
            list_size: self.browse_size(Layout::List),
            grid_size: self.browse_size(Layout::Grid),
            rows: rows.map_or(0, |r| r.entries.len()),
            folders: rows.map_or(0, |r| r.folders),
            of: rows.and_then(|r| r.listing()).map_or(0, |l| l.len()),
            folder: match &b.place {
                Place::Folder(folder) => Some(folder.clone()),
                Place::Deck | Place::Packed(_) | Place::Checked => None,
            },
            is_checked_list: b.place == Place::Checked,
            typed: b.typing.words(),
            title: self.browse_title(),
            checks: self.selection.changes(),
            reading: b.reading.is_some() && b.listing.is_none(),
            trouble: match trouble {
                _ if away.is_some() => away.map(|away| away.words()),
                Some(Trouble::Gone) if b.is_nested() => {
                    Some("None of them is there anymore".into())
                }
                Some(t) => Some(match &refused {
                    Some(place) => super::browse_shares::not_let_in(place),
                    None => t.words().to_string(),
                }),
                None => self.nothing_checked_words(),
            },
            connect: match away_folder {
                Some(folder) => self.browse_away_address(folder),
                None => refused.map(|place| place.to_keep()),
            },
            not_allowed: trouble == Some(Trouble::NotAllowed) && away_folder.is_none(),
            can_go_back: b.back.iter().rev().any(|stop| self.leads_elsewhere(stop)),
            can_go_forward: b
                .forward
                .iter()
                .rev()
                .any(|stop| self.leads_elsewhere(stop)),
            can_go_up: self.above_browse().is_some(),
            pending: b.pending(),
            focus: row(&b.focus),
            selected: b.picks.count(row(&b.focus).is_some()),
            selection: b.picks.changes,
            opens,
            can_view,
            has_keys: self.list_has_the_keys(),
            top: row(&b.top),
            checked: checked.rows,
            checked_hidden: checked.hidden,
            viewer_is_elsewhere: self.viewer_is_elsewhere(),
        }
    }

    pub(super) fn browse_title(&self) -> String {
        let name = |path: &Path| crate::fs_tree::display_name(path);
        match &self.browse.place {
            Place::Folder(folder) => name(folder),
            Place::Packed(folder) => crate::packed_folder::shown_name(folder),
            Place::Checked => "Checked".into(),
            Place::Deck => self.deck_title(),
        }
    }

    /// What the viewer has open is called, when that isn't a folder on disk.
    fn deck_title(&self) -> String {
        let name = |path: &Path| crate::fs_tree::display_name(path);
        // A PDF from an archive is called what it's called in there, and so is a folder in one.
        let scope = self
            .archive_scope
            .as_ref()
            .map(|s| s.prefix.trim_end_matches('/'));
        let inside = scope
            .and_then(|p| p.rsplit('/').next())
            .filter(|n| !n.is_empty());
        let inside = inside.map(str::to_string);
        let packed = || self.source.container().map(name);
        let disc = || self.scan_root.as_deref().map(name);
        let album = || self.album_title().or(Some("Photos Library".into()));
        if let Some(viewing) = self.browse_viewing() {
            return viewing.name;
        }
        let title = match self.source.remote() {
            true => album(),
            false => inside.or_else(packed).or_else(disc),
        };
        title.unwrap_or_else(|| "Open Files".into())
    }

    /// How many of what's listed is checked. Counted once for each change.
    pub(super) fn checked_in_browse(&self, rows: &Rows) -> Checked {
        let now = (self.browse.version, self.selection.changes());
        if let Some((_, count)) = self.browse.counted.get().filter(|(at, _)| *at == now) {
            return count;
        }
        let reads = self.browse.reads();
        let count = match (&self.browse.place, rows.listing()) {
            (_, Some(listing)) if reads.is_some_and(|folder| self.may_be_checked_in(folder)) => {
                let folder = reads.unwrap_or(Path::new(""));
                let files = listing.folders.len()..listing.len();
                let checked = files.filter(|&e| self.checked_in(folder, listing, e));
                let (rows, all) = checked.fold((0, 0), |(rows_, all), e| {
                    (rows_ + usize::from(rows.has(e)), all + 1)
                });
                let hidden = all - rows;
                Checked { rows, hidden }
            }
            _ if reads.is_some() => Checked::default(),
            (Place::Folder(_), _) => Checked::default(),
            // The ones that are listed here, of all that are checked in the archive.
            (Place::Packed(_), Some(listing)) => {
                let items = self.selection.items();
                let names: HashSet<&str> = items.iter().map(|&i| self.source.name(i)).collect();
                let files = listing.folders.len()..listing.len();
                let checked =
                    files.filter(|&e| !names.is_empty() && names.contains(listing.name(e)));
                let (there, all) = checked.fold((0, 0), |(there, all), e| {
                    (there + usize::from(rows.has(e)), all + 1)
                });
                Checked {
                    rows: there,
                    hidden: all - there,
                }
            }
            (Place::Packed(_), None) => Checked::default(),
            // All of them are.
            (Place::Checked, listing) => Checked {
                rows: rows.entries.len(),
                hidden: listing.map_or(0, |l| l.len()) - rows.entries.len(),
            },
            (Place::Deck, _) => {
                let items = self.selection.items();
                let there = items.iter().filter(|&&i| rows.has(i)).count();
                let hidden = self.selection.len().saturating_sub(there);
                Checked {
                    rows: there,
                    hidden,
                }
            }
        };
        self.browse.counted.set(Some((now, count)));
        count
    }

    /// Whether it's worth going through the files of what's listed for their checks.
    fn may_be_checked_in(&self, folder: &Path) -> bool {
        let open = self.browse.open.iter().any(|f| self.selection.knows_any(f));
        open || self.selection.knows_any(folder)
            || self.browse.is_nested() && !self.selection.is_empty()
    }

    /// The folder that an entry is in: the one that's listed, or one that's open in it.
    fn folder_of<'a>(&self, folder: &'a Path, listing: &'a Listing, entry: usize) -> &'a Path {
        if folder.as_os_str().is_empty() {
            return listing.path(entry).and_then(Path::parent).unwrap_or(folder);
            // the checked ones, each in its own
        }
        let open = listing.above(entry).and_then(|f| listing.folder(f));
        open.map_or(folder, |f| f.at())
    }

    /// Whether a file of a folder on disk is checked. It's the file that is, wherever the viewer is.
    fn checked_in(&self, folder: &Path, listing: &Listing, entry: usize) -> bool {
        let folder = self.folder_of(folder, listing, entry);
        let path = listing.item(entry).and_then(|i| listing.files.path(i));
        match path.and_then(super::compare::plain_path_id) {
            Some(id) => self.selection.knows(folder, &id),
            None => self.selection.knows(folder, &listing.id(entry)),
        }
    }

    pub fn browse_row(&self, row: usize) -> Option<Row> {
        let rows = self.browse_rows()?;
        let (listing, entry) = (rows.listing()?, *rows.entries.get(row)?);
        let name = listing.shown_name(entry).into_owned();
        let depth = listing.depth(entry);
        let Some(item) = listing.item(entry) else {
            let open = |f: &crate::browse_folder::Folder| self.browse.open.contains(f.at());
            return Some(Row {
                name,
                selected: self.is_picked(entry),
                is_folder: true,
                folder: String::new(),
                checked: false,
                here: self.is_around_the_photo(row),
                depth,
                is_open: self.browse.layout == Layout::List
                    && listing.folder(entry).is_some_and(open),
                is_archive: false,
                is_other: false,
            });
        };
        let deck = &listing.files;
        if let Some(folder) = self.browse.on_disk() {
            let on_screen = self.displayed_item.and_then(|i| self.source.path(i));
            return Some(Row {
                name,
                selected: self.is_picked(entry),
                is_folder: false,
                folder: self.folder_of_checked(deck.path(item)),
                checked: self.checked_in(folder, listing, entry),
                here: on_screen.is_some() && on_screen == deck.path(item)
                    || listing.is_archive(entry) && self.is_around_the_photo(row),
                depth,
                is_open: false,
                is_archive: listing.is_archive(entry),
                is_other: listing.is_other(entry),
            });
        }
        let folder = match deck.path(item) {
            Some(path) => {
                let folder = path.parent()?;
                let inside = folder.strip_prefix(&self.browse.viewing.root);
                inside.unwrap_or(folder).display().to_string()
            }
            // Everything here is in the folder that's listed, or in one that's open in it.
            None if listing.packed.is_some() => String::new(),
            None => {
                let name = deck.name(item);
                name.rsplit_once('/').map_or("", |(f, _)| f).to_string()
            }
        };
        let now = match &listing.packed {
            Some(view) => view.number_in(&self.source, item),
            None => self.same_item_now(deck, item),
        };
        Some(Row {
            name,
            selected: self.is_picked(entry),
            is_folder: false,
            folder,
            checked: now.is_some_and(|i| self.selection.contains(i)),
            here: now.is_some() && now == self.displayed_item,
            depth,
            is_open: false,
            is_archive: listing.is_archive(entry),
            is_other: listing.is_other(entry),
        })
    }

    /// The place in the deck there is now of an item in the rows' deck, if it hasn't moved. That's cheap to say.
    fn same_item_now(&self, deck: &Arc<dyn ItemSource>, item: usize) -> Option<usize> {
        let same = Arc::ptr_eq(deck, &self.source)
            || item < self.source.len() && item_id(deck.as_ref(), item) == self.item_id(item);
        same.then_some(item)
    }

    /// What a row was drawn for.
    pub(super) fn browse_spot(&self, at: At) -> Option<Spot> {
        let rows = self
            .browse_rows()
            .filter(|_| at.version == self.browse.version)?;
        let entry = *rows.entries.get(at.row)?;
        let id = rows.listing()?.id(entry);
        Some(Spot { entry, id })
    }

    // ── What somebody does ──

    /// The arrow keys go on from this row. What's on screen stays.
    pub fn browse_focus(&mut self, at: At) -> bool {
        let spot = self.browse_spot(at);
        let there = spot.is_some();
        if there {
            self.browse_focus_spot(spot);
        }
        there
    }

    /// Only this row is selected, or none.
    pub(super) fn browse_focus_spot(&mut self, spot: Option<Spot>) {
        let same = spot == self.browse.focus && self.browse.picks.many.is_none();
        (self.browse.ours, self.browse.left) = (None, None);
        self.browse.picks.one(spot.clone());
        if !same {
            self.browse.focus = spot;
            self.emit_panels_changed();
        }
    }

    /// Which rows are the photo's and the selected one's, right now. For a host to ask with every frame.
    pub fn browse_follow(&self) -> crate::browse::Follow {
        self.browse.follow
    }

    fn browse_follows(&self) -> crate::browse::Follow {
        let Some(rows) = self.browse_rows() else {
            return Default::default();
        };
        let here = rows.listing().and_then(|l| self.on_screen_in(l));
        let here = here.and_then(|e| rows.row_of(e));
        let here = here.or_else(|| self.row_around_the_photo(rows));
        let focus = self.browse.focus.as_ref().map(|f| f.entry);
        crate::browse::Follow {
            version: self.browse.version,
            here,
            focus: focus.and_then(|e| rows.row_of(e)),
        }
    }

    /// The photo on screen has no row, but it's somewhere in a folder that has one, or in an archive: that row says where somebody is (the owner,
    /// 2026-12-29: the viewer goes through folders below by itself). The nearest one, when a folder that's open in the list is around it as well.
    ///
    /// Asked with every frame, also while a key is held. The answer is the same for all photos of a folder, so it's kept.
    fn row_around_the_photo(&self, rows: &Rows) -> Option<usize> {
        let folder = self.browse.reads()?;
        let photo = self.displayed_item.and_then(|i| self.source.path(i));
        let place = match self.displayed_item {
            Some(_) => self.archive_on_disk().or_else(|| photo?.parent())?,
            None => return None,
        };
        let version = self.browse.version;
        let mut known = self.browse.around.borrow_mut();
        if let Some((v, p, row)) = &*known {
            if *v == version && p == place {
                return *row;
            }
        }
        let listing = rows.listing()?;
        let inside = |p: &&Path| *p != folder && p.starts_with(folder);
        let row = place
            .ancestors()
            .take_while(inside)
            .find_map(|p| rows.row_of(listing.entry_of(p)?));
        *known = Some((version, place.to_path_buf(), row));
        row
    }

    /// Whether this row is the photo's folder or archive, for a row that isn't the photo's own.
    fn is_around_the_photo(&self, row: usize) -> bool {
        let follow = &self.browse.follow;
        follow.version == self.browse.version && follow.here == Some(row)
    }

    /// Another photo is on screen. **The focus goes along if it was on the one before**, whatever moved the viewer.
    /// Somebody who has gone to another row stays there. A photo that isn't listed leaves the focus where it is, and
    /// the next one that is takes it along. Whether it's at another row now.
    fn go_along(&mut self) -> bool {
        let id = self.displayed_item.map(|i| self.item_id(i));
        let was = std::mem::replace(&mut self.browse.on_screen_id, id);
        let Some(focus) = self.browse.focus.as_ref().map(|f| f.id.clone()) else {
            return false;
        };
        if self.browse.picks.many.is_some() {
            return false; // somebody is selecting files, whatever the viewer shows
        }
        let focus = Some(focus);
        let together = focus == was || focus == self.browse.waits_at;
        let row = |rows: &Rows| {
            let listing = rows.listing()?;
            let entry = self.on_screen_in(listing)?;
            let id = listing.id(entry);
            // One that the filter hides isn't there, either.
            rows.row_of(entry).map(|_| Spot { entry, id })
        };
        let Some(spot) = self.browse_rows().and_then(row) else {
            self.browse.waits_at = focus.filter(|_| together);
            return false;
        };
        self.browse.waits_at = None;
        if together {
            self.browse.picks.one(Some(spot.clone()));
            self.browse.focus = Some(spot);
        }
        together
    }

    /// The next photo is in another folder of a deck with several. Browse goes there with it, by the rule of [`go_along`](Self::go_along):
    /// only if the row somebody was at was the photo's. Never while a key is held, when photos of many folders fly by, and not out
    /// of a list that somebody is filtering. Back doesn't lead through all those folders.
    fn go_on_in_the_next_folder(&mut self) -> bool {
        let b = &self.browse;
        let theirs = b.strayed || b.waits_at.is_none() || !b.filter.is_empty();
        if theirs || self.held_nav().is_some() || self.playlist.current() != self.displayed_item {
            return false;
        }
        let (Place::Folder(here) | Place::Packed(here), Some(item)) =
            (&b.place, self.displayed_item)
        else {
            return false;
        };
        let place = self.place_of_viewer();
        if !matches!(&place, Place::Folder(f) | Place::Packed(f) if f != here && !b.open.contains(f))
        {
            return false;
        }
        let id = self.item_id(item);
        self.go_in_browse(Stop {
            place,
            focus: Some(Spot { entry: 0, id }),
            ..Default::default()
        });
        true
    }

    /// Whether the viewer is in the folder that's listed, or in one that's open in it. Somebody who has gone to another folder and clicks a photo there has taken it along, and
    /// from then on the list goes with the photo again.
    fn viewer_is_here(&self) -> bool {
        let place = self.place_of_viewer();
        let open = |f: &PathBuf| self.browse.open.contains(f);
        place == self.browse.place
            || matches!(&place, Place::Folder(f) | Place::Packed(f) if open(f))
    }

    /// Whether there's something on screen that isn't among the rows: it's in another folder, or the filter hides it.
    fn viewer_is_elsewhere(&self) -> bool {
        // The first photo of another deck has the same number.
        let now = (self.browse.version, self.content_gen, self.displayed_item);
        if let Some((_, away)) = self.browse.away.get().filter(|(at, _)| *at == now) {
            return away;
        }
        let row = |rows: &Rows| rows.row_of(self.on_screen_in(rows.listing()?)?);
        let listed = self.browse_rows().and_then(row).is_some();
        let away = self.displayed_item.is_some() && !listed;
        self.browse.away.set(Some((now, away)));
        away
    }

    /// What the button says that leads Browse to the viewer ([`browse_show_current`](Self::browse_show_current)): the folder, archive or album
    /// that's in the viewer. `None`: what's on screen is among the rows, so there's no button (the owner, 2026-12-29: beside View Folder, and
    /// never an icon alone).
    pub(crate) fn browse_viewer_name(&self) -> Option<String> {
        if !self.viewer_is_elsewhere() {
            return None;
        }
        let name = match self.place_of_viewer() {
            // Browse is there, and the filter hides the photo. Or its folder is only being read, and then it has a row in a moment.
            place if place == self.browse.place => {
                if !(self.browse_filters() && self.browse.rows_match()) {
                    return None;
                }
                let photo = self.displayed_item.map(|i| self.source.name(i))?;
                file_name(photo).to_string()
            }
            Place::Folder(folder) => crate::fs_tree::display_name(&folder),
            Place::Packed(folder) => crate::packed_folder::shown_name(&folder),
            Place::Deck | Place::Checked => self.deck_title(),
        };
        Some(crate::browse_picks::short(&name))
    }

    /// What that button says, whatever is in the viewer (the owner, 2026-12-30: a folder's name was cut, "Show Current" didn't say what, and it isn't always a photo).
    pub const GO_TO_VIEWED: &str = "Go to Viewed";

    /// And its tooltip, which has the name. `None`: there's no button.
    pub fn browse_viewed_tip(&self) -> Option<String> {
        self.browse_viewer_name()?;
        let file = file_name(self.source.name(self.displayed_item?));
        let file = crate::browse_picks::short(file);
        Some(format!("Go to “{file}”, which is in the viewer"))
    }

    /// Bring Browse to the photo on screen: its folder, and its row. Back leads to where somebody was.
    pub fn browse_show_current(&mut self) {
        let Some(id) = self.displayed_item.map(|i| self.item_id(i)) else {
            return;
        };
        // Only some types are listed, and this one may not be among them.
        let of = self.displayed_item;
        let media = of.map(|i| crate::media::Media::of(self.source.as_ref(), i));
        let types = self.browse.types;
        if !types.is_empty() && !media.is_some_and(|m| types.has(m)) {
            self.browse.types = Default::default();
        }
        let place = self.place_of_viewer();
        if place != self.browse.place {
            self.browse.leave_a_trail();
        }
        self.go_in_browse(Stop {
            place,
            focus: Some(Spot { entry: 0, id }),
            ..Default::default()
        });
    }

    /// The focus goes so many rows on, or back, and stops at the ends. Without one it begins at the first row.
    pub fn browse_move_focus(&mut self, by: isize) {
        let view = self.browse_view();
        let Some(last) = view.rows.checked_sub(1) else {
            return;
        };
        // From a row that has gone, Down goes to what's in its place now, and Up to the one before that.
        let gone = self.browse.left.as_ref().filter(|_| view.focus.is_none());
        let at = gone.and_then(|l| self.browse_rows()?.row_of(l.near.entry));
        let row = match (view.focus, at) {
            (Some(row), _) => row.saturating_add_signed(by),
            (None, Some(row)) => row.saturating_add_signed(by - isize::from(by > 0)),
            (None, None) => 0,
        };
        let version = view.version;
        self.browse_focus(At {
            version,
            row: row.min(last),
        });
    }

    /// This row is at the top of the view now.
    pub fn browse_scrolled(&mut self, at: At) {
        if let Some(spot) = self.browse_spot(at) {
            self.browse.top = Some(spot);
        }
    }

    /// A click on a row. It takes the keys, and a photo is on screen at once (the owner, 2026-12-28).
    pub fn browse_click(&mut self, at: At) -> bool {
        self.browse_take_keys(true);
        self.browse_typed_it();
        let there = self.browse_focus(at);
        if there {
            self.browse_look();
        }
        there
    }

    /// Whether a film or a song plays, or is about to. One that's paused isn't ended by accident, and a click that did nothing then looked like a bug (the owner,
    /// 2027-01-02).
    fn something_plays(&self) -> bool {
        let film = self.displayed_movie().map(|v| v.state());
        let song = self.audio_here().map(|a| a.session.intent());
        let paused = film == Some(crate::video::VideoSessionState::Paused)
            || song == Some(crate::audio_session::Intent::Pause);
        self.space_toggles_video() && !paused
    }

    /// Somebody has gone to another row, by click or by key: show its file. **While a film or a song plays, it's only
    /// selected**, so nothing ends by accident. A folder is looked into on purpose, with Return or a double-click.
    pub(super) fn browse_look(&mut self) {
        self.browse.looks_soon = false;
        // They've gone on from that file, also when this one is on the screen already.
        (self.browse.looking, self.browse.lands) = (None, None);
        let view = self.browse_view();
        let Some(row) = view.focus.filter(|_| !self.something_plays()) else {
            return;
        };
        // The one on screen has to be shown, too, when another one is on its way: the last click counts.
        let left = self.target_item.is_some() && self.target_item != self.displayed_item;
        let left = left || self.something_opens() || self.reads_here_again().is_some();
        let version = view.version;
        let at = At { version, row };
        let Some(row) = self.browse_row(row).filter(|r| !r.is_folder) else {
            return;
        };
        if row.here && !left {
            return;
        }
        let path = self.row_path(at);
        // Somebody has looked into it before, and the viewer doesn't have it: a worker looks again, and nobody asks the disk here.
        let unnamed = || {
            let path = path.as_deref();
            path.is_some_and(crate::text_file::proven::is_an_unnamed_text)
                && (self.browse_spot(at)).is_some_and(|s| self.browse_item(&s).is_none())
        };
        if !row.is_other && !unnamed() {
            self.show_row(at);
        } else if let Some(path) = path.filter(|_| crate::text_file::enabled()) {
            self.other_card_goes_along(&path);
            self.browse.lands = Some((path, self.now));
        }
    }

    /// The same for a file that a worker has found to be a text already.
    pub(super) fn look_into_at_once(&mut self, path: PathBuf) {
        self.browse.looks_soon = false;
        let now = self.what_is_looked_at();
        let mut looking = Looking::at(path, &self.tree_readers, self.now, now);
        looking.opens = false;
        (self.browse.looking, self.browse.lands) = (Some(looking), None);
    }

    /// Where a row's file is on a disk.
    fn row_path(&self, at: At) -> Option<PathBuf> {
        let spot = self.browse_spot(at)?;
        let path = self.browse_rows()?.listing()?.path(spot.entry)?;
        Some(path.to_path_buf())
    }

    /// Whether this file's row is still the selected one, in rows that are as somebody has asked for them, and nothing plays that it would end.
    pub(super) fn is_at_the_row_of(&self, path: &Path) -> bool {
        let view = self.browse_view();
        let at = |row| At {
            version: view.version,
            row,
        };
        self.browse.rows_match()
            && !self.something_plays()
            && view.focus.and_then(|row| self.row_path(at(row))).as_deref() == Some(path)
    }

    /// Whoever stops at a file that Blaze doesn't know sees it if it's a text, whatever its name (the owner, 2027-01-01). On the way past nothing is
    /// read, and another program only ever gets a file that somebody opens.
    fn look_into_where_they_stay(&mut self) {
        const STAYS: Duration = Duration::from_millis(120);
        let now = self.now;
        let lands = &mut self.browse.lands;
        let stays = lands.take_if(|l| now.saturating_duration_since(l.1) >= STAYS);
        if let Some((path, _)) = stays.filter(|(path, _)| self.is_at_the_row_of(path)) {
            let before = self.what_is_looked_at();
            let mut looking = Looking::at(path, &self.tree_readers, now, before);
            looking.opens = false;
            self.browse.looking = Some(looking);
        }
    }

    /// Open a row, with Return or a double-click: a file is shown in the viewer and **played, if there's something to
    /// play**, as Return does there. An archive opens. A folder is looked into, which the viewer doesn't notice. `false` when
    /// the file is gone, or when the row was drawn before the rows changed.
    pub fn browse_open(&mut self, at: At) -> bool {
        (self.browse.looking, self.browse.lands) = (None, None); // that was for another file
        if let Some(folder) = self.row_folder(at) {
            self.browse_focus(at);
            self.go_into(&folder);
            return true;
        }
        // The archive that's open: into it again, as into a folder. There's nothing to open.
        let open = self.open_archive_names().map(|archive| archive.at);
        if let Some(archive) = open.filter(|_| self.browse.on_disk().is_some()) {
            let row = self.browse_spot(at).map(|s| s.id);
            if row == Some(path_id(&archive)) {
                self.browse_focus(at);
                if !self.go_into_changed_archive() {
                    self.browse_to(archive);
                }
                return true;
            }
        }
        let id = self.browse_spot(at).map(|s| s.id);
        let row = self.browse_row(at.row).filter(|_| id.is_some());
        if let Some(row) = row.as_ref().filter(|r| r.is_other) {
            let name = crate::browse_picks::short(&row.name);
            let path = self.row_path(at);
            self.browse_focus(at);
            match path {
                // Its name says nothing. It can be a text all the same.
                // Return may still be held down while another program is asked about.
                Some(_) if self.dialog_open => {}
                Some(path) if crate::text_file::enabled() => {
                    let now = self.what_is_looked_at();
                    let looking = Looking::at(path, &self.tree_readers, self.now, now);
                    self.browse.looking = Some(looking);
                }
                Some(path) => self.open_elsewhere(path),
                None => self.show_toast(&format!("Blaze can't show “{name}”")),
            }
            return true;
        }
        let here = row.is_some_and(|r| r.here);
        // What's on already goes on.
        if !(here && self.space_toggles_video()) && !self.show_row(at) {
            return false;
        }
        self.browse_focus(at);
        self.browse.plays = id.map(|id| (id, self.displayed_item));
        self.play_whats_opened();
        true
    }

    /// If that changes, somebody has gone on.
    pub(super) fn what_is_looked_at(&self) -> (u64, Option<usize>, Option<usize>, Place) {
        let place = self.browse.place.clone();
        (
            self.content_gen,
            self.displayed_item,
            self.target_item,
            place,
        )
    }

    /// A file whose name says nothing has been looked into. A text is opened here, and anything else is for another program.
    fn open_whats_looked_into(&mut self) {
        // Somebody has gone on to another file or folder, or has closed Browse.
        let now = self.what_is_looked_at();
        let left = |l: &mut Looking| !self.browse.visible || l.before != now;
        if self.browse.looking.take_if(left).is_some() {
            return;
        }
        let Some(looking) = &self.browse.looking else {
            return;
        };
        if !looking.opens && !self.is_at_the_row_of(&looking.path) {
            self.browse.looking = None;
            return;
        }
        let Some(text) = looking.is_text(self.now) else {
            return;
        };
        let (path, opens) = (looking.path.clone(), looking.opens);
        self.browse.looking = None;
        if !text && !opens {
            // The viewer has another file, and that isn't the one that's selected.
            self.show_other_card(path);
        } else if !text {
            self.open_elsewhere(path);
        } else if self.browse.is_nested() {
            self.look_among_the_others(path);
        } else {
            // The worker has seen that it's a file, so nobody asks the disk again.
            let one = blaze_core::open::LaunchInput::Files(vec![path]);
            self.open_asked_for(blaze_core::open::plan(one), false);
        }
    }

    /// Whoever opens a film can be faster than its picture, which may come from a slow drive. So it plays as soon as it's
    /// on screen, unless they've gone to something else by then.
    fn play_whats_opened(&mut self) {
        let Some((id, before)) = &self.browse.plays else {
            return;
        };
        let here = self.displayed_item.map(|i| self.item_id(i));
        if here.as_ref() != Some(id) {
            if self.displayed_item != *before {
                self.browse.plays = None;
            }
            return;
        }
        if self.target_item.is_some() && self.target_item != self.displayed_item {
            return; // it's being left, or not quite there
        }
        self.browse.plays = None;
        if !self.space_toggles_video() {
            self.toggle_play_pause();
        }
    }

    /// Show a file in the viewer.
    fn show_row(&mut self, at: At) -> bool {
        self.browse.plays = None;
        (self.browse.looking, self.browse.lands) = (None, None); // somebody wants to see this one
        let Some(spot) = self.browse_spot(at) else {
            return false;
        };
        if self.browse_row(at.row).is_some_and(|r| r.is_other) {
            return false; // the viewer can't show it, and what's on screen stays
        }
        // One that was deleted a moment ago leaves the deck first, and then the others have moved up.
        self.flush_pending_delete();
        let item = self.browse_item(&spot);
        let file = self.browse_file(&spot);
        let packed = self.browse.packed().is_some();
        if item.is_none() && file.is_none() && !packed {
            return false;
        }
        self.browse_focus(at);
        match (item, file) {
            (Some(item), _) => {
                self.stop_what_opens(item);
                self.thumb_jump(item);
                self.browse.strayed &= !self.viewer_is_here();
            }
            (None, Some(file)) if self.browse.is_nested() => self.look_among_the_others(file),
            // Only a part of the archive is in the viewer, and this is in another one.
            (None, None) => {
                self.bring_back_whats_aside(&spot.id);
                let folder = crate::folder_tree::folder_of(&spot.id).to_string();
                self.rescope_archive_on(folder, Some(&spot.id));
            }
            (None, Some(file)) if blaze_source::archive_kind(&file).is_some() => {
                self.show_its_card(file)
            }
            (None, file) => self.open_to_look(file.into_iter().collect()),
        }
        true
    }

    /// Data that was left aside among an archive's photos comes back with the others when somebody asks for one of them, as in a folder on a disk.
    /// A photo's caption that somebody asks for comes alone: the other photos keep theirs.
    fn bring_back_whats_aside(&mut self, name: &str) {
        let Some(scope) = &mut self.archive_scope else {
            return;
        };
        if let Some(with) = scope.full.with_the_one_asked_for(name) {
            scope.full = with;
        }
    }

    /// An archive that the viewer doesn't have, because it has only just come or been renamed, or it's in another folder. A click shows its card, as with one that the viewer has, and
    /// doesn't open it: somebody who only goes through the list isn't asking for that, and one that's still being copied can't be opened yet (Armin, 2026-12-31).
    fn show_its_card(&mut self, archive: PathBuf) {
        let Some(folder) = archive.parent().map(Path::to_path_buf) else {
            return;
        };
        let source = blaze_core::open::Source::Scan {
            roots: vec![folder],
            recursive: self.settings.recursive,
        };
        self.open_and(source, blaze_core::open::Cursor::At(archive), false);
    }

    /// A photo in one of the folders that are viewed together, which the viewer doesn't have: it has come since, or it's in a folder further down that somebody has opened
    /// in the list. They're all read again, with that folder, and it's the one on screen. By itself it would take the place of them all.
    fn look_among_the_others(&mut self, file: PathBuf) {
        let mut roots = self.browse.together.clone();
        let recursive = self.settings.recursive;
        let has = |f: &Path| roots.iter().any(|r| r == f);
        let covered = match file.parent() {
            Some(folder) if recursive => folder.ancestors().any(has),
            Some(folder) => has(folder),
            None => true,
        };
        if let Some(folder) = file.parent().filter(|_| !covered && !has(&file)) {
            // Right after the one it's in, as in the list.
            let after = roots.iter().rposition(|r| folder.starts_with(r));
            let folder = folder.to_path_buf();
            roots.insert(after.map_or(roots.len(), |i| i + 1), folder);
        }
        let source = blaze_core::open::Source::Scan { roots, recursive };
        self.open_and(source, blaze_core::open::Cursor::At(file), false);
    }

    /// Whether another folder, file or archive is being opened that the viewer has nothing of yet. The folder on screen
    /// being read again isn't one.
    fn something_opens(&self) -> bool {
        let scan = self.dir_scan.as_ref().filter(|_| !self.scan_bootstrapped);
        let another = scan.is_some_and(|s| {
            let several = !s.together.is_empty() && s.together != self.browse.together;
            several || s.root.is_some() && s.root != self.scan_root
        });
        self.opening.is_some() || another || self.bg.active_is_archive()
    }

    /// Somebody has clicked this file of the deck there is, so whatever was being opened mustn't take its place.
    pub(super) fn stop_what_opens(&mut self, clicked: usize) {
        self.stop_opening();
        if self.something_opens() {
            let slow = self.bg.cancel();
            return self.supersede(slow);
        }
        // The folder on screen is being read again, perhaps for a file in it that's new and was clicked first. It has to be
        // read, but what comes up then is this one.
        let scan = self.reads_here_again();
        let scan = scan.and_then(|s| Some((s.root.clone()?, s.recursive, s.remember_folder)));
        let file = self.source.path(clicked).map(Path::to_path_buf);
        if let (Some((root, recursive, remember_folder)), Some(file)) = (scan, file) {
            self.effects.push(contract::CoreEffect::BeginDirScan {
                source: blaze_core::open::Source::Scan {
                    roots: vec![root],
                    recursive,
                },
                cursor: blaze_core::open::Cursor::At(file),
                remember_folder,
            });
        }
    }

    /// The folder on screen is being read again, and nothing has come of it yet.
    fn reads_here_again(&self) -> Option<&crate::dir_scan::DirScanState> {
        let scan = self.dir_scan.as_ref().filter(|_| !self.scan_bootstrapped);
        scan.filter(|s| s.root.is_some() && s.root == self.scan_root)
    }

    /// Return in the filter: the keys go to the list, and what was found is opened, which is the row that's selected. Whoever
    /// types fast is done before the rows are new, and then it's opened as soon as they are.
    pub fn browse_open_found(&mut self) {
        self.browse_take_keys(true);
        self.browse.opens_soon = !self.browse.rows_match();
        if self.browse.opens_soon {
            return;
        }
        let view = self.browse_view();
        if view.focus.is_none() && view.rows > 0 {
            self.browse_focus_first(view.version);
        }
        self.browse_open_focus();
    }

    /// Down or Tab in the filter: on into the list, where a row is selected already, or else the first one is now.
    pub fn browse_enter_rows(&mut self) {
        self.browse_take_keys(true);
        match self.browse.rows_match() {
            true => self.browse_begin_at_a_row(),
            false => self.browse.looks_soon = true,
        }
    }

    fn browse_focus_first(&mut self, version: u64) {
        let row = self.browse_rows().map_or(0, Rows::first);
        self.browse_focus(At { version, row });
    }

    /// Select the first row if none is, and show it. One that's selected already is only shown if somebody has gone there.
    fn browse_begin_at_a_row(&mut self) {
        let asked = std::mem::take(&mut self.browse.looks_soon);
        let view = self.browse_view();
        let new = view.focus.is_none() && view.rows > 0;
        if new {
            self.browse_focus_first(view.version);
        }
        if new || asked {
            self.browse_look();
        }
    }

    /// Open the row that the focus is at. `false` when there's none, and in the moment after a letter was typed, while
    /// the rows are still those from before it.
    pub fn browse_open_focus(&mut self) -> bool {
        if self.browse.picks.many.is_some() {
            return self.browse_view_picked();
        }
        let view = self.browse_view();
        let focus = view.focus.filter(|_| self.browse.rows_match());
        let at = focus.map(|row| At {
            version: view.version,
            row,
        });
        at.is_some_and(|at| self.browse_open(at))
    }

    /// Where a file is in the viewer's deck there is now.
    pub(super) fn browse_item(&self, spot: &Spot) -> Option<usize> {
        let rows = self.browse_rows()?;
        let item = rows.listing()?.item(spot.entry)?;
        if rows.from(&self.source) {
            return Some(item);
        }
        let id = spot.id.clone();
        find(&Listing::of_deck(&self.source), &Spot { entry: item, id })
    }

    /// The file on disk, for one in a folder of Browse's own.
    fn browse_file(&self, spot: &Spot) -> Option<PathBuf> {
        let listing = self.browse_rows()?.listing()?;
        let own = self.browse.on_disk().is_some();
        let path = listing.files.path(listing.item(spot.entry)?)?;
        own.then(|| path.to_path_buf())
    }

    /// Whether a row's file is checked. `None`: it's a folder, or it isn't in the deck any more.
    fn is_spot_checked(&self, spot: &Spot) -> Option<bool> {
        let listing = self.browse_rows()?.listing()?;
        listing.item(spot.entry)?;
        match self.browse.on_disk() {
            Some(folder) => Some(self.checked_in(folder, listing, spot.entry)),
            None => Some(self.selection.contains(self.browse_item(spot)?)),
        }
    }

    /// Check a row, or take the check away. `through`: with Shift, all rows from the last one that was clicked to this one,
    /// as they're shown. Files the filter hides aren't among them, and folders can't be checked.
    pub fn browse_check(&mut self, at: At, through: bool) -> bool {
        let Some(spot) = self.browse_spot(at) else {
            return false;
        };
        let Some(checked) = self.is_spot_checked(&spot) else {
            return false;
        };
        let from = self.browse.check_from.as_ref().filter(|_| through);
        let from = from.and_then(|f| {
            Some((
                self.browse_rows()?.row_of(f.entry)?,
                self.is_spot_checked(f)?,
            ))
        });
        let (rows, on) = match from {
            Some((row, checked)) => (between(row, at.row), checked),
            None => (at.row..at.row + 1, !checked),
        };
        self.browse.check_from = Some(spot);
        self.check_rows(rows, on);
        true
    }

    /// Check the selected files, or take their checks away if all of them have one. Folders can't be checked.
    pub fn browse_check_picked(&mut self) {
        let Some(rows) = self.browse_rows().filter(|_| self.browse.rows_match()) else {
            return;
        };
        let files = self.picked_file_rows();
        let on = !files.iter().all(|&r| self.is_row_checked(r));
        if !on
            && !files.is_empty()
            && files.len() == rows.listing().map_or(0, |l| l.len()) - self.browse_folders()
        {
            // All there is. The viewer may still be finding more that somebody had selected with everything else.
            return self.browse_uncheck_all();
        }
        self.check_rows(files.into_iter(), on);
    }

    fn browse_folders(&self) -> usize {
        let listing = self.browse_rows().and_then(|r| r.listing());
        listing.map_or(0, |l| l.folders.len())
    }

    pub(super) fn is_row_checked(&self, row: usize) -> bool {
        self.browse_row(row).is_some_and(|r| r.checked)
    }

    /// Check all files there are in the rows at this moment. One that turns up later doesn't join them.
    pub fn browse_check_all(&mut self, version: u64) -> bool {
        let these = version == self.browse.version && self.browse.rows_match();
        let Some(rows) = self.browse_rows().filter(|_| these) else {
            return false;
        };
        let all = 0..rows.entries.len();
        self.check_rows(all, true);
        true
    }

    /// Take the check away from every file that's listed, those the filter hides, too.
    pub(super) fn browse_uncheck_all(&mut self) {
        if self.browse.place == Place::Checked {
            return self.uncheck_all_files();
        }
        if let Some(folder) = self.browse.reads() {
            let folder = folder.to_path_buf();
            if let Some(listing) = self.browse_listing() {
                let files: Vec<_> = (listing.folders.len()..listing.len()).collect();
                self.check_elsewhere(&folder, &listing, &files, false, |_| true);
            }
            // Those of them that the viewer has count as its own.
            let id = self.ids_to_select();
            let open = &self.browse.open;
            let nested = self.browse.is_nested();
            let listed = |f: &Path| f == folder || nested || open.contains(f);
            // Somebody may have selected everything while the viewer was still finding more of it, here or below here.
            self.selection.stop_all(|viewers| {
                folder.starts_with(viewers) || open.iter().any(|f| f.starts_with(viewers))
            });
            let here =
                |i: &usize| (self.source.path(*i)).is_some_and(|p| p.parent().is_some_and(listed));
            let items = self.selection.items();
            let here: Vec<_> = items.iter().copied().filter(here).collect();
            self.selection
                .set(here.into_iter().map(|i| (i, id(i))), false);
        } else {
            let id = self.ids_to_select();
            let items = self.selection.items();
            self.selection.stop_all(|_| true);
            self.selection.set(items.iter().map(|&i| (i, id(i))), false);
        }
        self.selection_changed();
    }

    fn check_rows(&mut self, which: impl Iterator<Item = usize>, on: bool) {
        let Some((rows, listing)) = self.browse_rows().and_then(|r| Some((r, r.listing()?))) else {
            return;
        };
        // Folders can't be checked.
        let files = which.filter_map(|row| rows.entries.get(row).copied());
        let files: Vec<usize> = files.filter(|&e| listing.item(e).is_some()).collect();
        let items: Vec<_> = files.iter().filter_map(|&e| listing.item(e)).collect();
        let here = self.items_now(rows, &items);
        let id = self.ids_to_select();
        let here: Vec<_> = here.into_iter().map(|i| (i, id(i))).collect();
        if let Some(folder) = self.browse.on_disk() {
            let (folder, listing) = (folder.to_path_buf(), listing.clone());
            // Those that the viewer doesn't have wait for it to come there. Taken out, a file isn't checked anywhere.
            let known: HashSet<&str> = here.iter().map(|(_, id)| id.as_str()).collect();
            let wait = |id: &str| !on || !known.contains(id);
            self.check_elsewhere(&folder, &listing, &files, on, wait);
        }
        self.selection.set(here.into_iter(), on);
        self.selection_changed();
    }

    /// Check files, or take the checks away, each in the folder it's in: the viewer may come there or not.
    fn check_elsewhere(
        &mut self,
        folder: &Path,
        listing: &Listing,
        files: &[usize],
        on: bool,
        which: impl Fn(&str) -> bool,
    ) {
        let mut inside: std::collections::BTreeMap<&Path, Vec<String>> = Default::default();
        for &file in files {
            let id = listing.id(file);
            if which(&id) {
                let folder = self.folder_of(folder, listing, file);
                inside.entry(folder).or_default().push(id);
            }
        }
        for (folder, ids) in inside {
            self.selection.set_elsewhere(folder, ids.into_iter(), on);
        }
    }

    /// Where these items of the rows' listing are in the viewer's deck there is now. Those that aren't in it are left out.
    fn items_now(&self, rows: &Rows, items: &[usize]) -> Vec<usize> {
        if rows.from(&self.source) {
            return items.to_vec();
        }
        let Some(deck) = rows.listing().map(|l| &l.files) else {
            return Vec::new();
        };
        let ids = items.iter().map(|&i| item_id(deck.as_ref(), i));
        let ids: HashSet<String> = ids.filter(|id| !id.is_empty()).collect();
        let all = 0..self.source.len();
        all.filter(|&i| ids.contains(&self.item_id(i))).collect()
    }
}

#[cfg(test)]
#[path = "browse_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "browse_packed_tests.rs"]
mod packed_tests;

#[cfg(test)]
#[path = "browse_folder_tests.rs"]
pub(super) mod folder_tests;

#[cfg(test)]
#[path = "browse_review_tests.rs"]
mod review_tests;
