//! Browse for the Mac (task #260): the calls of `blaze_app_core::browse`, one by one. What they mean is in
//! `.taskmaster/docs/browse-plan.md`. The app doesn't call any of them yet.
//!
//! A row is named by the version of the rows and its number, as it was drawn. One from before the last change does
//! nothing.

use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use blaze_app_core::app_core_impl::browse_put::Put;
use blaze_app_core::browse::{At, Layout, Sort, SortBy};
use blaze_app_core::browse_picks::Pick;
use blaze_app_core::contract::Modifiers;
use blaze_app_core::media::Media;
use blaze_app_core::quick_sort::SortMode;
use blaze_app_core::BlazeKey;

use crate::{ffi, AppCoreHandle};

/// The orders by their number on the bridge.
const ORDERS: [SortBy; 5] = [
    SortBy::Folder,
    SortBy::Name,
    SortBy::Size,
    SortBy::Modified,
    SortBy::Kind,
];

fn put(how: u8) -> Put {
    match how {
        1 => Put::Move,
        2 => Put::Copy,
        _ => Put::Usual,
    }
}

fn layout(grid: bool) -> Layout {
    match grid {
        true => Layout::Grid,
        false => Layout::List,
    }
}

impl AppCoreHandle {
    pub(crate) fn browse_show(&mut self, on: bool) {
        self.core.now = Instant::now();
        self.core.show_browse(on);
    }

    pub(crate) fn started_with_nothing(&mut self) {
        self.core.now = Instant::now();
        self.core.started_with_nothing();
    }

    pub(crate) fn browse_toggle(&mut self) {
        self.core.now = Instant::now();
        self.core.toggle_browse();
    }

    pub(crate) fn browse_escape(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_escape();
    }

    pub(crate) fn browse_put_does(&self, files: Vec<String>, folder: &str, how: u8) -> u8 {
        let files: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
        match self
            .core
            .browse_put_does(&files, Path::new(folder), put(how))
        {
            None => 0,
            Some(SortMode::Move) => 1,
            Some(SortMode::Copy) => 2,
        }
    }

    /// `ours`: somebody has dragged them from Blaze itself.
    pub(crate) fn browse_put(
        &mut self,
        files: Vec<String>,
        folder: &str,
        how: u8,
        ours: bool,
    ) -> bool {
        self.core.now = Instant::now();
        let files = files.into_iter().map(PathBuf::from).collect();
        let (folder, how) = (Path::new(folder), put(how));
        match ours {
            true => self.core.browse_put(files, folder, how),
            false => self.core.browse_put_from_outside(files, folder, how),
        }
    }

    /// What Move and Copy are called for the checked files (task #396), into this folder, or where they go by themselves for "". Empty: nothing to do.
    pub(crate) fn browse_put_checked_titles(&self, into: &str) -> Vec<String> {
        let into = Some(Path::new(into)).filter(|p| !p.as_os_str().is_empty());
        let titles = self.core.browse_put_checked_titles(into);
        titles.map(Vec::from).unwrap_or_default()
    }

    /// The folder that those titles without one are about, for the click.
    pub(crate) fn browse_put_checked_to(&self) -> String {
        let to = self.core.browse_put_checked_to();
        to.map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub(crate) fn browse_put_checked(&mut self, into: &str, moving: bool) -> bool {
        self.core.now = Instant::now();
        let into = Some(Path::new(into)).filter(|p| !p.as_os_str().is_empty());
        self.core.browse_put_checked(into, moving)
    }

    pub(crate) fn browse_checked_bar(&self) -> ffi::BrowseCheckedBarFfi {
        let bar = self.core.browse_checked_bar();
        let can = bar.as_ref().is_some_and(|b| b.put.is_some());
        let put = bar.as_ref().and_then(|b| b.put.clone());
        let all_here = || blaze_app_core::app_core_impl::browse_checked::ALL_IN_HERE.to_string();
        let [moves, copies] = put.unwrap_or_else(|| [all_here(), all_here()]);
        let (says, here, trash) = bar.map_or_else(Default::default, |b| (b.says, b.here, b.trash));
        ffi::BrowseCheckedBarFfi {
            says,
            here,
            can,
            moves,
            copies,
            trash,
        }
    }

    pub(crate) fn browse_put_checked_here(&mut self, moving: bool) -> bool {
        self.core.now = Instant::now();
        self.core.browse_put_checked_here(moving)
    }

    pub(crate) fn browse_trash_checked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_trash_checked();
    }

    /// `ours`: nobody has put anything on the pasteboard since Blaze did.
    pub(crate) fn browse_paste(&mut self, files: Vec<String>, moving: bool, ours: bool) -> bool {
        self.core.now = Instant::now();
        let files = files.into_iter().map(PathBuf::from).collect();
        self.core.browse_paste_from(files, moving, ours)
    }

    pub(crate) fn browse_sidebar(&self) -> bool {
        self.core.browse_sidebar()
    }

    pub(crate) fn browse_set_sidebar(&mut self, on: bool) {
        self.core.now = Instant::now();
        self.core.browse_set_sidebar(on);
    }

    pub(crate) fn a_drive_has_gone(&mut self, at: String) {
        self.core.now = Instant::now();
        self.core.a_drive_has_gone(Path::new(&at));
    }

    pub(crate) fn a_drive_has_come(&mut self, at: String) {
        self.core.now = Instant::now();
        self.core.a_drive_has_come(Path::new(&at));
    }

    pub(crate) fn came_to_front(&mut self) {
        self.core.now = Instant::now();
        self.core.came_to_front();
    }

    pub(crate) fn browse_view(&self) -> ffi::BrowseViewFfi {
        let view = self.core.browse_view();
        let row = |row: Option<usize>| row.map_or(-1, |r| r as i64);
        ffi::BrowseViewFfi {
            visible: self.core.browse_on_screen(),
            tree: self.core.browse_tree_version(),
            above: self.core.browse_tree_above().unwrap_or_default(),
            version: view.version,
            tiles: self.core.browse_tiles_version(),
            filter: view.filter,
            types: view.types.bits(),
            sort_by: ORDERS
                .iter()
                .position(|&by| by == view.sort.by)
                .unwrap_or(0) as u8,
            reversed: view.sort.reversed,
            grid: view.layout == Layout::Grid,
            size: match view.layout {
                Layout::List => view.list_size,
                Layout::Grid => view.grid_size,
            },
            rows: view.rows,
            folders: view.folders,
            of: view.of,
            folder: view
                .folder
                .map_or(String::new(), |f| f.display().to_string()),
            reading: view.reading,
            pending: view.pending,
            trouble: view.trouble.unwrap_or_default(),
            not_allowed: view.not_allowed,
            connect: view.connect.unwrap_or_default(),
            title: view.title,
            selected: view.selected,
            selection: view.selection,
            typed: view.typed,
            opens: view.opens,
            can_view: view.can_view,
            can_go_back: view.can_go_back,
            can_go_forward: view.can_go_forward,
            can_go_up: view.can_go_up,
            focus: row(view.focus),
            top: row(view.top),
            on_screen: row(self.core.displayed_item),
            has_keys: view.has_keys,
            checked: view.checked,
            checked_hidden: view.checked_hidden,
            away: view.viewer_is_elsewhere,
            lists: match view.all_files {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            },
            empty: view.empty,
            offers_all_files: view.offers_all_files,
        }
    }

    pub(crate) fn browse_row(&self, row: usize) -> ffi::BrowseRowFfi {
        let facts = self.core.browse_facts(row).unwrap_or_default();
        let modified = facts
            .modified
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let size = facts
            .size
            .map_or(-1, |s| i64::try_from(s).unwrap_or(i64::MAX));
        let modified = modified.map_or(0.0, |t| t.as_secs_f64());
        let more = facts.more;
        let count = self.core.browse_count(row);
        let count = count.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX));
        match self.core.browse_row(row) {
            Some(row) => ffi::BrowseRowFfi {
                name: row.name,
                is_folder: row.is_folder,
                folder: row.folder,
                checked: row.checked,
                here: row.here,
                depth: u32::try_from(row.depth).unwrap_or(u32::MAX),
                is_open: row.is_open,
                is_archive: row.is_archive,
                selected: row.selected,
                size,
                more,
                count,
                modified,
            },
            None => ffi::BrowseRowFfi {
                name: String::new(),
                is_folder: false,
                folder: String::new(),
                checked: false,
                here: false,
                depth: 0,
                is_open: false,
                selected: false,
                is_archive: false,
                size: -1,
                more: false,
                count: -1,
                modified: 0.0,
            },
        }
    }

    /// Another number for every picture, or 0 while there's none. The host asks for the pixels only when it's new.
    pub(crate) fn browse_tile_key(&self, row: usize) -> u64 {
        self.core.browse_tile(row).map_or(0, |t| t.key)
    }

    pub(crate) fn browse_tile_width(&self, row: usize) -> u32 {
        self.core.browse_tile(row).map_or(0, |t| t.width)
    }

    pub(crate) fn browse_tile_height(&self, row: usize) -> u32 {
        self.core.browse_tile(row).map_or(0, |t| t.height)
    }

    pub(crate) fn browse_tile_rgba(&self, row: usize) -> Vec<u8> {
        let tile = self.core.browse_tile(row);
        tile.map_or(Vec::new(), |t| t.rgba.to_vec())
    }

    pub(crate) fn browse_sizes_in_sight(&mut self, are: bool) {
        self.core.browse_sizes_in_sight(are);
    }

    pub(crate) fn browse_in_view(&mut self, version: u64, first: usize, last: usize, pixels: u32) {
        let at = |row| At { version, row };
        self.core.browse_in_view(at(first), at(last), pixels);
    }

    pub(crate) fn browse_set_filter(&mut self, text: &str) {
        self.core.now = Instant::now();
        self.core.browse_set_filter(text);
    }

    pub(crate) fn browse_kind_count(&self) -> usize {
        self.core.browse_kinds().len()
    }

    pub(crate) fn browse_kind(&self, number: usize) -> ffi::BrowseKindFfi {
        let kinds = self.core.browse_kinds();
        let kind = kinds.get(number);
        ffi::BrowseKindFfi {
            media: kind.map_or(0, |k| k.media as u8),
            count: kind.map_or(0, |k| k.count),
            listed: kind.is_some_and(|k| k.listed),
            has_eye: kind.is_some_and(|k| k.viewed.is_some()),
            viewed: kind.is_some_and(|k| k.viewed == Some(true)),
        }
    }

    /// -1: what's checked is listed.
    pub(crate) fn browse_only(&self) -> i32 {
        self.core.browse_only().map_or(-1, |m| m as i32)
    }

    pub(crate) fn browse_hides_some(&self) -> bool {
        self.core.browse_hides_some()
    }

    pub(crate) fn browse_list_kind(&mut self, media: u8, on: bool) {
        self.core.now = Instant::now();
        if let Some(media) = Media::ALL.get(usize::from(media)) {
            self.core.list_kind(*media, on);
        }
    }

    pub(crate) fn browse_list_only(&mut self, media: u8) {
        self.core.now = Instant::now();
        if let Some(media) = Media::ALL.get(usize::from(media)) {
            self.core.list_only(*media);
        }
    }

    pub(crate) fn browse_list_all(&mut self, all: bool) {
        self.core.now = Instant::now();
        self.core.list_all(all);
    }

    pub(crate) fn view_kind(&mut self, media: u8, on: bool) {
        self.core.now = Instant::now();
        if let Some(media) = Media::ALL.get(usize::from(media)) {
            self.core.view_kind(*media, on);
        }
    }

    pub(crate) fn code_shown(&self) -> u8 {
        crate::text_file::number(self.core.settings.code_in_viewer)
    }

    pub(crate) fn set_code_shown(&mut self, code: u8) {
        self.core.now = Instant::now();
        self.core.set_code_shown(crate::text_file::as_fits(code));
    }

    pub(crate) fn browse_set_all_files(&mut self, all: bool) {
        self.core.now = Instant::now();
        self.core.browse_set_all_files(all);
    }

    pub(crate) fn browse_set_sort(&mut self, by: u8, reversed: bool) {
        let by = ORDERS.get(usize::from(by)).copied().unwrap_or_default();
        self.core.now = Instant::now();
        self.core.browse_set_sort(Sort { by, reversed });
    }

    /// Return in the filter, and Down or Tab.
    pub(crate) fn browse_open_found(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_open_found();
    }

    pub(crate) fn browse_enter_rows(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_enter_rows();
    }

    /// Whether the last key press meant something in Browse, so that it isn't the menu bar's as well.
    pub(crate) fn browse_took_key(&self) -> bool {
        self.core.browse_took_key()
    }

    /// A button beside the photo was clicked, for this command.
    pub(crate) fn browse_gives_way_to(&mut self, id: &str) {
        self.core.now = Instant::now();
        if let Some(action) = blaze_app_core::Action::from_id(id) {
            self.core.browse_gives_way_to(action);
        }
    }

    /// The size of the pictures in the layout there is, in points, and how small and large they can be.
    pub(crate) fn browse_set_size(&mut self, size: f32) {
        self.core.now = Instant::now();
        self.core
            .browse_set_size(self.core.browse_view().layout, size);
    }

    pub(crate) fn browse_least_size(&self, grid: bool) -> f32 {
        *layout(grid).sizes().start()
    }

    pub(crate) fn browse_most_size(&self, grid: bool) -> f32 {
        *layout(grid).sizes().end()
    }

    pub(crate) fn browse_set_grid(&mut self, grid: bool, columns: usize) {
        self.core.browse_set_columns(columns);
        self.core.browse_set_layout(layout(grid));
    }

    pub(crate) fn browse_to(&mut self, folder: &str) {
        self.core.now = Instant::now();
        self.core.browse_to(PathBuf::from(folder));
    }

    pub(crate) fn browse_all_open(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_all_open();
    }

    pub(crate) fn browse_up(&mut self) -> bool {
        self.core.now = Instant::now();
        self.core.browse_up()
    }

    pub(crate) fn browse_back(&mut self) -> bool {
        self.core.now = Instant::now();
        self.core.browse_back()
    }

    pub(crate) fn browse_forward(&mut self) -> bool {
        self.core.now = Instant::now();
        self.core.browse_forward()
    }

    pub(crate) fn browse_watched_count(&self) -> usize {
        self.core.browse_watched().len()
    }

    pub(crate) fn browse_watched_at(&self, i: usize) -> String {
        let folder = self.core.browse_watched().into_iter().nth(i);
        folder.map_or(String::new(), |f| f.to_string_lossy().into_owned())
    }

    pub(crate) fn browse_folder_changed(&mut self, folder: String) {
        self.core.now = Instant::now();
        self.core.browse_folder_changed(folder.as_ref());
    }

    pub(crate) fn browse_refresh(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_refresh();
    }

    /// Whether another program may open a file that Blaze can't show (task #411).
    pub(crate) fn elsewhere_question(&self, program: &str, starts: bool) -> ffi::ElsewhereFfi {
        let program = (!program.is_empty()).then_some(program);
        let usual = blaze_app_core::elsewhere::Usual { program, starts };
        let asks = self.core.elsewhere_question(usual);
        let (title, text, open) = asks.map_or_else(Default::default, |q| (q.title, q.text, q.open));
        ffi::ElsewhereFfi {
            title,
            text,
            open: open.unwrap_or_default(),
            show: blaze_app_core::elsewhere::SHOW.into(),
        }
    }

    pub(crate) fn browse_shares_are(&mut self, drives: Vec<String>) {
        self.core.now = Instant::now();
        let pairs = drives.chunks_exact(2);
        let pairs = pairs.map(|p| (p[0].clone().into(), p[1].clone()));
        self.core.browse_shares_are(pairs.collect());
    }

    pub(crate) fn browse_pin_is_away(&self, i: usize) -> bool {
        let pin = self.core.browse_pins().get(i);
        pin.is_some_and(|p| self.core.browse_away(p).is_some())
    }

    /// The file whose card is in the viewer, as Blaze can't show it (task #452). Empty: there's none.
    pub(crate) fn other_card_path(&self) -> String {
        let path = self.core.other_card_path();
        path.map_or_else(String::new, |p| p.to_string_lossy().into_owned())
    }

    /// What it says, as JSON, with what the system has said about the file's ending.
    pub(crate) fn other_card(&self, program: &str, starts: bool) -> String {
        let program = (!program.is_empty()).then_some(program);
        let usual = blaze_app_core::elsewhere::Usual { program, starts };
        let card = self.core.other_card(usual);
        card.map_or_else(String::new, |c| c.json())
    }

    pub(crate) fn other_card_picture(&self) -> Vec<u8> {
        let picture = self.core.other_card_picture();
        picture.map_or_else(Vec::new, |p| p.pixels.clone())
    }

    /// In pixels. 0: it has none.
    pub(crate) fn other_card_picture_width(&self) -> u32 {
        self.core.other_card_picture().map_or(0, |p| p.width)
    }

    pub(crate) fn other_card_open(&mut self, program: &str, starts: bool) {
        self.core.now = Instant::now();
        let program = (!program.is_empty()).then_some(program);
        let usual = blaze_app_core::elsewhere::Usual { program, starts };
        self.core.other_card_open(usual);
    }

    pub(crate) fn elsewhere_answer(&mut self, answer: u8, starts: bool) {
        use blaze_app_core::elsewhere::Answer;
        self.core.now = Instant::now();
        let answer = match answer {
            0 => Answer::Open,
            1 => Answer::Show,
            _ => Answer::Cancel,
        };
        self.core.elsewhere_answer(answer, starts);
    }

    pub(crate) fn browse_open(&mut self, version: u64, row: usize) -> bool {
        self.core.now = Instant::now();
        self.core.browse_open(At { version, row })
    }

    pub(crate) fn browse_click(&mut self, version: u64, row: usize) -> bool {
        self.core.now = Instant::now();
        self.core.browse_click(At { version, row })
    }

    pub(crate) fn browse_set_open(&mut self, version: u64, row: usize, open: bool) -> bool {
        self.core.now = Instant::now();
        self.core.browse_set_open(At { version, row }, open)
    }

    pub(crate) fn browse_show_current(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_show_current();
    }

    /// The file or folder on disk, or nothing.
    pub(crate) fn browse_path(&self, row: usize) -> String {
        let path = self.core.browse_path(row);
        path.map_or(String::new(), |p| p.to_string_lossy().into_owned())
    }

    pub(crate) fn browse_tree_count(&self) -> usize {
        self.core.browse_tree_rows().len()
    }

    pub(crate) fn browse_tree_row(&self, row: usize) -> ffi::BrowseTreeRowFfi {
        let rows = self.core.browse_tree_rows();
        let Some(row) = rows.get(row) else {
            return ffi::BrowseTreeRowFfi {
                name: String::new(),
                path: String::new(),
                depth: 0,
                expanded: false,
                loading: false,
                has_children: false,
                here: false,
                is_archive: false,
            };
        };
        ffi::BrowseTreeRowFfi {
            name: row.name.to_string(),
            path: row.path.to_string_lossy().into_owned(),
            depth: row.depth,
            expanded: row.expanded,
            loading: row.loading,
            has_children: row.has_children,
            here: row.is_current,
            is_archive: row.is_archive,
        }
    }

    pub(crate) fn browse_pin_count(&self) -> usize {
        self.core.browse_pins().len()
    }

    pub(crate) fn browse_pin_at(&self, number: usize) -> String {
        let pin = self.core.browse_pins().get(number);
        pin.map_or(String::new(), |p| p.to_string_lossy().into_owned())
    }

    /// Before the pin at this place, or after all of them with a negative one.
    pub(crate) fn browse_pin(&mut self, folder: &str, at: i64) -> bool {
        self.core.now = Instant::now();
        let at = usize::try_from(at).ok();
        self.core.browse_pin(std::path::Path::new(folder), at)
    }

    pub(crate) fn browse_unpin(&mut self, folder: &str) -> bool {
        self.core.now = Instant::now();
        self.core.browse_unpin(std::path::Path::new(folder))
    }

    pub(crate) fn browse_tree_toggle(&mut self, folder: &str) {
        self.core.now = Instant::now();
        self.core.browse_tree_toggle(std::path::Path::new(folder));
    }

    pub(crate) fn browse_tree_up(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_tree_up();
    }

    /// Show a folder in the viewer: the row's, or with a negative one the folder that's listed.
    pub(crate) fn browse_view_folder(&mut self, version: u64, row: i64) -> bool {
        self.core.now = Instant::now();
        let row = usize::try_from(row).ok();
        self.core
            .browse_view_folder(row.map(|row| At { version, row }))
    }

    pub(crate) fn browse_has(&self, version: u64) -> bool {
        self.core.browse_has(version)
    }

    pub(crate) fn browse_pick_toggle(&mut self, version: u64, row: usize) -> bool {
        self.core.browse_pick(At { version, row }, Pick::Toggle)
    }

    /// As in Finder: what else was selected stays.
    pub(crate) fn browse_through(&mut self, version: u64, row: usize) -> bool {
        let through = Pick::Through { keep: true };
        self.core.browse_pick(At { version, row }, through)
    }

    pub(crate) fn browse_pick_none(&mut self) {
        self.core.browse_pick_none();
    }

    pub(crate) fn browse_begin_box(&mut self) {
        self.core.browse_begin_box();
    }

    pub(crate) fn browse_pick_rows(&mut self, version: u64, runs: Vec<usize>, keep: bool) -> bool {
        let runs = runs.chunks_exact(2);
        let runs: Vec<_> = runs.map(|r| r[0]..r[0].saturating_add(r[1])).collect();
        self.core.browse_pick_rows(version, &runs, keep)
    }

    pub(crate) fn browse_selected_rows(&self) -> Vec<usize> {
        let runs = self.core.browse_selected_rows();
        runs.iter().flat_map(|r| [r.start, r.len()]).collect()
    }

    pub(crate) fn browse_picked(&self) -> String {
        let paths = self.core.browse_picked();
        paths.iter().map(|p| format!("{}\0", p.display())).collect()
    }

    pub(crate) fn browse_pick_checked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_pick_checked();
    }

    /// Show what's selected in the viewer, or the folder that's listed.
    pub(crate) fn browse_view_picked(&mut self) -> bool {
        self.core.now = Instant::now();
        self.core.browse_view_picked()
    }

    /// The field for a new name opens on this row. What's there now is what gets the name later, and nothing that has taken its place by then.
    pub(crate) fn browse_name_begins(&mut self, version: u64, row: usize) {
        self.naming = self.core.browse_named(At { version, row });
    }

    pub(crate) fn browse_rename(&mut self, version: u64, row: usize, name: &str) -> String {
        self.core.now = Instant::now();
        let now = self.core.browse_named(At { version, row });
        let begun = self.naming.clone().filter(|n| Some(n) == now.as_ref());
        let done = match begun.or(now) {
            Some(it) => self.core.browse_rename_it(&it, name),
            None => Err("That can't be renamed.".into()),
        };
        done.err().unwrap_or_default()
    }

    pub(crate) fn browse_name_picked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_name_picked();
    }

    pub(crate) fn browse_trash_picked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_trash_picked();
    }

    pub(crate) fn browse_picks_folders(&self) -> bool {
        self.core.browse_picks_folders()
    }

    pub(crate) fn browse_trash_count(&self) -> usize {
        self.core.browse_trash_count()
    }

    /// The menu of this row opens. Its Delete stays about what's selected now, or about this row, however long the menu is open. The answer is the number of that
    /// menu, for `browse_trash_aimed`.
    pub(crate) fn browse_aim(&mut self, version: u64, row: usize) -> u64 {
        let what = self.core.browse_to_trash(At { version, row });
        self.aimed = (self.aimed.0 + 1, what);
        self.aimed.0
    }

    pub(crate) fn browse_aimed_count(&self) -> usize {
        self.aimed.1.as_ref().map_or(0, |a| a.count())
    }

    pub(crate) fn browse_trash_aimed(&mut self, aim: u64) {
        self.core.now = Instant::now();
        if self.aimed.0 == aim {
            if let Some(what) = self.aimed.1.take() {
                self.core.browse_trash_these(what);
            }
        }
    }

    pub(crate) fn browse_name_now(&mut self) -> ffi::BrowseAtFfi {
        let at = self.core.browse_name_now();
        ffi::BrowseAtFfi {
            version: at.map_or(0, |at| at.version),
            row: at.map_or(-1, |at| at.row as i64),
        }
    }

    /// The tooltip of Go to Viewed. "": Browse is there, and there's no button.
    pub(crate) fn browse_viewed_tip(&self) -> String {
        self.core.browse_viewed_tip().unwrap_or_default()
    }

    pub(crate) fn browse_opens_tip(&self) -> String {
        self.core.browse_opens_tip()
    }

    pub(crate) fn browse_go_to_viewed(&self) -> String {
        blaze_app_core::AppCore::GO_TO_VIEWED.into()
    }

    pub(crate) fn browse_eye_in_tree(&self) -> String {
        let path = self.core.browse_eye_in_tree();
        path.map_or(String::new(), |p| p.to_string_lossy().into_owned())
    }

    pub(crate) fn browse_viewing(&self) -> ffi::BrowseViewingFfi {
        let row = self.core.browse_viewing();
        let from = row.as_ref().and_then(|v| v.from.clone());
        ffi::BrowseViewingFfi {
            here: row.as_ref().is_some_and(|v| v.here),
            folders: row.as_ref().map_or(0, |v| v.folders),
            says: row.as_ref().map_or(String::new(), |v| v.says.clone()),
            name: row.map_or(String::new(), |v| v.name),
            from: from.unwrap_or_default(),
        }
    }

    pub(crate) fn browse_step_count(&self) -> usize {
        self.core.browse_crumbs().len()
    }

    /// Asked once for each place, so nothing is kept for it.
    pub(crate) fn browse_step(&self, i: usize) -> ffi::BrowseStepFfi {
        let step = self.core.browse_crumbs().into_iter().nth(i);
        let kind = step.as_ref().map(|s| s.kind);
        ffi::BrowseStepFfi {
            opens: step.as_ref().is_some_and(|s| s.opens),
            path: step
                .as_ref()
                .map_or(String::new(), |s| s.path.to_string_lossy().into_owned()),
            name: step.map_or(String::new(), |s| s.name),
            archive: kind == Some(blaze_app_core::fs_tree::CrumbKind::Archive),
        }
    }

    pub(crate) fn browse_calculate_sizes(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_calculate_sizes();
    }

    pub(crate) fn browse_to_above(&mut self, folder: String) {
        self.core.now = Instant::now();
        self.core.browse_to_above(folder.into());
    }

    pub(crate) fn browse_open_address(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_open_address();
    }

    pub(crate) fn browse_close_address(&mut self) {
        self.core.browse_close_address();
    }

    pub(crate) fn browse_address(&self) -> ffi::BrowseAddressFfi {
        let field = self.core.browse_address();
        ffi::BrowseAddressFfi {
            open: field.open,
            openings: field.openings,
            version: field.version,
            text: field.text,
            offers: field.offers.len(),
            chosen: field.chosen.map_or(-1, |i| i as i64),
            trouble: field.trouble.to_string(),
            looking: match field.looking {
                true => blaze_app_core::app_core_impl::browse_address::LOOKING.into(),
                false => String::new(),
            },
        }
    }

    pub(crate) fn browse_address_offer(&self, i: usize) -> String {
        self.core
            .browse_address()
            .offers
            .get(i)
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn browse_address_typed(&mut self, text: String) {
        self.core.now = Instant::now();
        self.core.browse_address_typed(&text);
    }

    pub(crate) fn browse_address_move(&mut self, back: bool) {
        self.core.browse_address_move(back);
    }

    pub(crate) fn browse_address_complete(&mut self) -> String {
        self.core.now = Instant::now();
        self.core.browse_address_complete().unwrap_or_default()
    }

    pub(crate) fn browse_address_go(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_address_go();
    }

    pub(crate) fn browse_address_pick(&mut self, i: usize) {
        self.core.now = Instant::now();
        self.core.browse_address_pick(i);
    }

    pub(crate) fn browse_checked_files(&self) -> ffi::BrowseCheckedFfi {
        let all = self.core.browse_checked();
        let (picked, checked) = self.core.browse_check_count();
        ffi::BrowseCheckedFfi {
            count: all.count,
            here: all.here,
            folders: all.folders,
            picked,
            picked_checked: checked,
        }
    }

    pub(crate) fn browse_to_checked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_to_checked();
    }

    pub(crate) fn browse_check_picked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_check_picked();
    }

    pub(crate) fn uncheck_all_files(&mut self) {
        self.core.now = Instant::now();
        self.core.uncheck_all_files();
    }

    pub(crate) fn browse_close_viewing(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_close_viewing();
    }

    pub(crate) fn browse_follow(&self) -> ffi::BrowseFollowFfi {
        let follow = self.core.browse_follow();
        let row = |row: Option<usize>| row.map_or(-1, |r| r as i64);
        ffi::BrowseFollowFfi {
            version: follow.version,
            here: row(follow.here),
            focus: row(follow.focus),
        }
    }

    pub(crate) fn browse_new_folder(&mut self) -> String {
        self.core.now = Instant::now();
        self.core.browse_new_folder().err().unwrap_or_default()
    }

    pub(crate) fn browse_name_trouble(&self, name: &str) -> String {
        let trouble = blaze_app_core::name_trouble(name);
        trouble.unwrap_or_default().to_string()
    }

    pub(crate) fn browse_focus(&mut self, version: u64, row: usize) -> bool {
        self.core.browse_focus(At { version, row })
    }

    pub(crate) fn browse_scrolled(&mut self, version: u64, row: usize) {
        self.core.browse_scrolled(At { version, row });
    }

    pub(crate) fn browse_check(&mut self, version: u64, row: usize, through: bool) -> bool {
        self.core.now = Instant::now();
        self.core.browse_check(At { version, row }, through)
    }

    /// What a key prints. Whether the list has taken it, and it's no shortcut any more.
    #[allow(clippy::too_many_arguments)] // like `key_down`: Swift has no struct for the four modifiers
    pub(crate) fn browse_type(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        logo: bool,
        prints: &str,
        is_repeat: bool,
    ) -> bool {
        let Some(key) = BlazeKey::from_name(key) else {
            return false;
        };
        let mods = Modifiers {
            ctrl,
            shift,
            alt,
            logo,
        };
        self.core.now = Instant::now();
        self.core.browse_type(key, mods, prints, is_repeat)
    }

    pub(crate) fn browse_take_keys(&mut self, take: bool) {
        self.core.browse_take_keys(take);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// What the Mac's two buttons and its column headings set is what's kept: tiles or a list, and the order by its name.
    /// The numbers the Mac sends for the orders are its own, so they're checked against the names here.
    #[test]
    fn the_layout_and_the_order_are_kept_from_the_mac() {
        let mut h = crate::tests::test_handle(800, 600, 2.0);
        assert!(!h.browse_view().grid && h.browse_view().sort_by == 0);
        h.browse_set_grid(true, 3);
        assert!(h.core.settings.browse_grid);
        for (by, name) in ["", "name", "size", "modified", "kind"]
            .into_iter()
            .enumerate()
        {
            h.browse_set_sort(by as u8, by % 2 == 1);
            assert_eq!(h.core.settings.browse_sort, name);
            assert_eq!(h.core.settings.browse_sort_reversed, by % 2 == 1);
            // And a core that starts with those settings says the same to the Mac.
            let again = blaze_app_core::browse::Browse::kept(&h.core.settings);
            h.core.browse = again;
            let view = h.browse_view();
            assert_eq!(
                (view.grid, view.sort_by, view.reversed),
                (true, by as u8, by % 2 == 1)
            );
        }
    }

    /// Once through everything, with a folder on disk, as the app would: what comes out of the core arrives as it is.
    #[test]
    fn a_folder_goes_over_the_bridge() {
        let dir = std::env::temp_dir().join(format!("blaze_ffi_browse_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("a.jpg"), b"abc").unwrap();
        std::fs::write(dir.join("b.jpg"), b"abcd").unwrap();
        let mut h = crate::tests::test_handle(800, 600, 1.0);
        h.browse_show(true);
        h.browse_sizes_in_sight(false);
        h.browse_to(&dir.display().to_string());
        let settle = |h: &mut AppCoreHandle| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                h.core.now = Instant::now();
                h.core.tick();
                let view = h.browse_view();
                let known = view.rows == 0 || h.browse_row(0).modified > 0.0;
                let known = known && (0..h.browse_tree_count()).any(|i| h.browse_tree_row(i).here);
                if !view.pending && known {
                    return view;
                }
                assert!(Instant::now() < end, "no answer");
                std::thread::sleep(Duration::from_millis(1));
                h.browse_in_view(view.version, 0, 9, 128);
            }
        };
        let view = settle(&mut h);
        assert_eq!(h.browse_path(2), dir.join("b.jpg").display().to_string());
        assert_eq!(h.browse_path(99), "");
        let tree: Vec<_> = (0..h.browse_tree_count())
            .map(|i| h.browse_tree_row(i))
            .collect();
        let here = tree.iter().position(|r| r.here).expect("the folder");
        assert_eq!(tree[here].path, dir.display().to_string());
        assert!(tree[here].expanded && !view.above.is_empty() && view.tree != 0);
        assert_eq!((&*tree[here + 1].name, tree[here + 1].depth), ("in", 2));
        assert!(h.browse_tree_row(tree.len()).name.is_empty());
        assert!(view.visible && view.can_go_up && !view.reading && view.trouble.is_empty());
        assert_eq!((view.rows, view.folders, view.focus), (3, 1, -1));
        assert_eq!(view.folder, dir.display().to_string());
        let (folder, file) = (h.browse_row(0), h.browse_row(2));
        assert!(folder.is_folder && folder.name == "in" && folder.size == -1);
        assert_eq!(
            (&*file.name, file.size, file.is_folder),
            ("b.jpg", 4, false)
        );
        assert!(h.browse_check(view.version, 2, false) && h.browse_row(2).checked);
        assert!(!h.browse_check(view.version, 0, false), "a folder");
        assert!(!h.browse_open(view.version - 1, 2), "it was drawn before");
        assert!(h.browse_row(99).name.is_empty() && h.browse_tile_key(99) == 0);
        // With a Size column the folder gets its size, too.
        h.browse_sizes_in_sight(true);
        let end = Instant::now() + Duration::from_secs(10);
        while h.browse_row(0).size != 0 {
            assert!(Instant::now() < end, "no size");
            settle(&mut h);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!h.browse_row(0).more);
        h.browse_set_filter("B");
        assert_eq!(settle(&mut h).rows, 1);
        assert!(h.browse_back());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
