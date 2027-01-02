//! Browse in the Windows and Linux app (task #260), for now a comparison behind `BLAZE_BROWSE`.
//!
//! `BLAZE_BROWSE=native` shows the core's rows in Windows' own list control ([`crate::browse_native`]), and
//! `BLAZE_BROWSE=egui` draws them with egui ([`crate::browse_egui`], which Linux would use either way). Without the
//! switch nothing about the window is different: Ctrl+B does nothing and the picture has the whole width.
//!
//! Either way the pane only draws what [`AppCore::browse_view`] and the rows say, and passes on what somebody did as an
//! [`Event`]. Whatever names a row carries the version it was drawn from, so a click that comes late never means
//! another file.

use std::sync::OnceLock;

use std::path::PathBuf;

use blaze_app_core::browse::{At, Layout, Named, Sort, SortBy};
use blaze_app_core::browse_picks::Pick;
use blaze_app_core::AppCore;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The system's list control. Windows only; elsewhere it's egui.
    Native,
    Egui,
}

/// How far beside the line between the pane and the picture that can be grabbed, in points: less on the pane's side, where the list has its scroll bar.
pub const EDGE_IN: f32 = 2.0;
pub const EDGE_OUT: f32 = 7.0;

/// That line, where the window draws the pane itself and the system has none for it (Linux). All in the window's pixels.
#[derive(Default, Debug)]
pub struct Edge {
    /// How far from the line it was taken: the line stays that far from the pointer, and doesn't jump to it.
    held: Option<f64>,
}

impl Edge {
    pub fn reaches(x: f64, line: f64, scale: f64) -> bool {
        x >= line - f64::from(EDGE_IN) * scale && x <= line + f64::from(EDGE_OUT) * scale
    }

    pub fn press(&mut self, x: f64, line: f64) {
        self.held = Some(x - line);
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Where the line belongs now, in points.
    pub fn drag(&self, x: f64, scale: f64) -> Option<f32> {
        Some((((x - self.held?) / scale) as f32).max(LEAST))
    }

    /// Whether it was held.
    pub fn release(&mut self) -> bool {
        self.held.take().is_some()
    }
}

/// Which pane, if any. Read once.
pub fn kind() -> Option<Kind> {
    static KIND: OnceLock<Option<Kind>> = OnceLock::new();
    // On for everybody (0.12): Windows has the native list, Linux egui. `BLAZE_BROWSE=0` turns it off, and `native` or
    // `egui` choose one to compare them.
    let usual = if cfg!(windows) {
        Kind::Native
    } else {
        Kind::Egui
    };
    *KIND.get_or_init(
        || match std::env::var("BLAZE_BROWSE").ok().as_deref().map(str::trim) {
            Some("0" | "off") => None,
            Some("egui") => Some(Kind::Egui),
            Some("native") if cfg!(windows) => Some(Kind::Native),
            _ => Some(usual),
        },
    )
}

/// The pane's width in points.
pub const WIDTH: f32 = 600.0;

/// The narrowest it gets, and how much of the window it leaves for the picture at least.
pub const LEAST: f32 = 280.0;
pub const PICTURE: f32 = 240.0;

/// What somebody did in the pane.
/// The buttons of the bar for checked files, at the foot of the list (task #396).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedButton {
    /// Move Here, or Copy Here: into the folder that's listed.
    Put { moving: bool },
    /// The trash: the checked files go, with the question for more than one.
    Trash,
    /// The x: nothing is checked any more.
    Uncheck,
}

/// Where the bar's buttons say "Here" (list width in points, as the Mac's), and where everything is on one line.
pub const CHECKED_IN_LINE: f32 = 440.0;
pub const CHECKED_ROOMY: f32 = 260.0;

/// What Move and Copy say at this width of the list, in points: " Here" only while there's room (JD, 2026-12-30: the icon
/// stays, who has used them knows them by it).
pub fn checked_words(list_points: f32) -> [&'static str; 2] {
    if list_points >= CHECKED_ROOMY {
        ["Move Here", "Copy Here"]
    } else {
        ["Move", "Copy"]
    }
}

#[derive(Clone, Debug, PartialEq)]
// The egui pane, the only one on Linux, doesn't do all of it yet.
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Event {
    /// Quit's key with Ctrl (Ctrl+Q) while one of the pane's fields had the keyboard: Blaze quits, as from anywhere.
    Quit,
    /// A button of the bar for checked files (task #396). The keys stay where they are.
    Checked(CheckedButton),
    /// A row menu's Delete: exactly what the menu was about when it opened, whatever is listed or selected by now
    /// (`AppCore::browse_to_trash`). With more than one the core asks first.
    TrashThese(blaze_app_core::browse_picks::ToTrash),
    /// The checked files moved, or copied, into this folder, or into where they go by themselves: the selected folder,
    /// or else the one listed (task #396).
    PutChecked {
        into: Option<PathBuf>,
        moving: bool,
    },
    /// A menu of the list's to open once the core has said what Move and Copy Checked Files are called there.
    #[cfg(windows)]
    Menu(crate::browse_native::MenuAsk),
    /// A row was clicked: it's selected, and a photo is shown at once.
    Click(At),
    /// A double-click: a folder is looked into, a file opened (and played).
    Open(At),
    /// A column's header.
    Sort(SortBy),
    Back,
    Forward,
    Up,
    /// What's typed in the filter.
    Filter(String),
    /// Return in the filter: open what was found, once the rows match what was typed.
    OpenFound,
    /// Down or Tab in the filter: into the list, at its first row if none is selected, once the rows match.
    EnterRows,
    /// The keys are Browse's, or the viewer's again.
    TakeKeys(bool),
    /// These rows are in view.
    InView {
        first: At,
        last: At,
        pixels: u32,
    },
    /// Ctrl+click selects a row as well, or no more; Shift+click everything from the last one clicked to it, and
    /// Ctrl+Shift+click that too, keeping what was selected. As in Explorer.
    Pick {
        at: At,
        how: Pick,
    },
    /// A box drawn from beside the rows begins, with what's selected now kept for `keep` below.
    BeginBox,
    /// The rows inside the box, as runs. `keep`: with what was selected when it began (Ctrl or Shift held).
    PickRows {
        version: u64,
        rows: Vec<std::ops::Range<usize>>,
        keep: bool,
    },
    /// A click beside the rows: nothing is selected.
    PickNone,
    /// A row's file or folder gets the name typed in its field (task #360). What the core says if it can't is said
    /// beside the field, which comes back for another try.
    Rename {
        /// The file or folder itself, as its field opened: its row may be another by the time the name comes, and a row
        /// number or a name alone once gave the name to another file (Armin, 2026-12-30).
        what: Named,
        name: String,
    },
    /// The same for a folder of the tree: `what` is the folder from when its field opened (`AppCore::folder_named`), so
    /// that another folder that took its place keeps its name. `path`, for its field to open again on.
    RenameFolder {
        path: PathBuf,
        what: Named,
        name: String,
    },
    /// Rename from the right-click menu: the selected row's name is typed, when the core says so (task #360).
    NamePicked,
    /// Rename a folder of the tree, from its right-click menu: its field opens at once. The shell's.
    NameTreeFolder(PathBuf),
    /// A new folder in the one listed; its name is typed at once, when the core says so.
    NewFolder,
    /// The files being viewed together, in the sidebar's "Viewing" (task #360): Browse lists just those.
    AllOpen,
    /// Away from them, back to the folder somebody was in before.
    CloseViewing,
    /// Files dropped into a folder (task #360): moved on the same drive, copied from another, unless a key said which.
    Put {
        files: Vec<PathBuf>,
        folder: PathBuf,
        how: blaze_app_core::app_core_impl::browse_put::Put,
        /// Dragged from here. From another program it's exactly those files, and nothing that belongs to them.
        ours: bool,
    },
    /// The rest of a paste, from a drive or computer that has said which are folders, into the folder it was asked in.
    PasteTo {
        files: Vec<PathBuf>,
        folder: PathBuf,
        moving: bool,
    },
    /// Esc in the filter (the owner: "should clear the filter, otherwise just quit"): the core clears it if there's
    /// one, and otherwise quits. The field isn't told the filter is empty first, or the core would quit at once.
    Escape,
    /// Browse's own key from the keymap, pressed in the native filter, which has the keys then (task #260).
    ToggleBrowse,
    /// Advanced Rename, or Rename for several: the dialog for what's selected (task #369).
    RenameMany,
    /// Add up how large the selected folders and files are together (task #365).
    CalculateSize,
    /// Select Checked Files, from a right-click as from the Edit menu (task #361).
    SelectChecked,
    /// The sidebar's Checked entry: the checked files are listed.
    ToChecked,
    /// Its x, and its right-click's Uncheck All: no file is checked any more.
    UncheckAll,
    /// A row menu's Check or Uncheck: for the selected files.
    CheckPicked,
    /// The address bar (task #380): a folder of the path was clicked, or one from its "…".
    ToAbove(PathBuf),
    /// A click beside the names, or on the current one: the field in their place.
    OpenAddress,
    /// Esc in the field, or a click elsewhere: the names are back.
    CloseAddress,
    /// What's in the field now.
    AddressTyped(String),
    /// Up or Down in the field: to the offer before or after (`true`: before).
    AddressMove(bool),
    /// Tab: the chosen offer goes into the field. The shell gives the field its new text.
    AddressComplete,
    /// Return in the field.
    AddressGo,
    /// An offer was clicked.
    AddressPick(usize),
    /// A drag of Browse's edge (`pane`) or of its sidebar's has ended: the width it left, in points, to be kept.
    KeepWidths {
        pane: Option<f32>,
        sidebar: Option<f32>,
    },
    /// The columns shown beside the name, in their order, by their names in the settings: to be kept.
    KeepColumns(Vec<String>),
    /// View: the selected folder or files, or the folder that's listed, as the button says (`View::opens`).
    ViewPicked,
    /// Load a folder into the viewer: the row's, or with `None` the one that's listed.
    ViewFolder(Option<At>),
    /// To the photo in the viewer: its folder and its row.
    ShowCurrent,
    /// All files are listed, or only those that Blaze can show.
    AllFiles(bool),
    /// In the menu of kinds: what Browse lists, and what the viewer stops on.
    Kinds(crate::kinds_menu::Asked),
    Layout(Layout),
    /// Show what's in a folder below its row, or hide it.
    SetOpen {
        at: At,
        open: bool,
    },
    /// A click in the tree lists that folder; `None` is the way up, which begins the tree further up.
    TreeClick {
        path: Option<PathBuf>,
        here: bool,
    },
    /// A double-click in the tree views the folder.
    TreeOpen {
        path: PathBuf,
        here: bool,
    },
    /// The arrow beside a folder in the tree.
    TreeToggle(PathBuf),
    /// The last row under the drives, as the Go menu's command: the system connects to a folder on another computer (task #432).
    ConnectToServer,
    /// A mapped drive that isn't connected, by its root. The shell's: it says so, and offers to connect it.
    #[cfg_attr(not(windows), allow(dead_code))]
    AwayDrive(PathBuf),
    /// Connect, under the words of a list whose folder is on another computer. The shell's.
    ConnectListed,
    Pin(PathBuf),
    Unpin(PathBuf),
    /// The pane's right edge was dragged to this width, in points. The window's, not the core's.
    Width(f32),
    /// How large a layout draws its pictures, in points: the slider, a preset or Ctrl and the wheel.
    Size {
        layout: Layout,
        points: f32,
    },
}

/// The heading over the rows: the folder's path as Explorer's address bar has it, or else what's listed by its name (an
/// archive, an album), or everything the viewer has open.
#[cfg(any(windows, test))] // the pane on Linux has the address bar in its place
pub fn heading_text(view: &blaze_app_core::browse::View) -> String {
    match &view.folder {
        Some(folder) => folder.display().to_string(),
        None if !view.title.is_empty() => view.title.clone(),
        None => "Everything open".to_string(),
    }
}

/// What the context menu says for renaming: Rename for one, with Advanced Rename… beside it, and the dialog's own words for
/// several ("Rename 12 Files…", task #369). `picked`: how many the selection's commands are about.
pub fn rename_items(picked: usize, folders: bool) -> Vec<(RenameItem, String)> {
    match picked > 1 {
        true => vec![(
            RenameItem::Many,
            format!(
                "{}\u{2026}",
                blaze_app_core::rename_words::rename(picked, folders)
            ),
        )],
        false => vec![
            (RenameItem::One, "Rename".into()),
            (RenameItem::Many, "Advanced Rename\u{2026}".into()),
        ],
    }
}

/// A row menu's Check (the owner, 2026-12-30): for one file "Check" or "Uncheck", for one of several selected ones
/// "Check 12 Files" or "Uncheck 12 Files". It takes the checks away when all of them have one.
pub fn check_words(files: usize, all_checked: bool) -> String {
    let verb = if all_checked { "Uncheck" } else { "Check" };
    match files {
        0 | 1 => verb.to_string(),
        n => format!("{verb} {} Files", group(n)),
    }
}

/// Which of the menu's ways of renaming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameItem {
    /// The field in the list.
    One,
    /// The dialog.
    Many,
}

/// The line at the foot, as Explorer's status bar has it: how many are listed, of how many, and how many are selected.
/// Nothing while a folder is read or can't be.
/// `says`: what's being viewed together, while Browse lists it ("6 files from 2 folders"), in place of the count.
pub fn foot_text(view: &blaze_app_core::browse::View, says: Option<&str>) -> String {
    // A name being typed in the list (task #384) is said in place of the numbers, until it's done.
    if !view.typed.is_empty() {
        return view.typed.clone();
    }
    if view.reading || view.trouble.is_some() {
        return String::new();
    }
    let items = |n: usize| match n {
        1 => "1 item".to_string(),
        n => format!("{} items", group(n)),
    };
    let listed = if let Some(says) = says.filter(|_| view.rows == view.of) {
        says.to_string()
    } else if view.rows == view.of {
        items(view.of)
    } else {
        format!("{} of {}", group(view.rows), items(view.of))
    };
    // As Explorer counts them: "1 item selected" too. Checks are said apart from the selection.
    let selected = match view.selected {
        0 => String::new(),
        1 => "    1 item selected".to_string(),
        n => format!("    {} items selected", group(n)),
    };
    // How many are checked is the bar's to say, which is there while any are (task #396): said here too, it was there twice.
    format!("{listed}{selected}")
}

/// A number with commas between its thousands.
pub fn group(n: usize) -> String {
    blaze_app_core::words::number(n)
}

/// The name a row is listed under. In "Viewing", with files from more than one folder, each says its own folder, by the
/// last part of its name (the core's `Row::folder` says too little for some and too much for others there). Elsewhere,
/// the folder the core gives, after the name.
pub fn listed_name(
    core: &AppCore,
    row: usize,
    r: &blaze_app_core::browse::Row,
    many_folders: bool,
) -> String {
    let own = || {
        let path = core.browse_path(row)?;
        let folder = path.parent()?.file_name()?;
        Some(folder.to_string_lossy().into_owned())
    };
    // In the Checked list the folder is said only when they're from more than one.
    let checked = core.browse_checked();
    if checked.here && checked.folders <= 1 {
        return r.name.clone();
    }
    match (many_folders, r.depth) {
        (true, 0) => match own() {
            Some(folder) => format!("{}  \u{b7}  {}", r.name, folder),
            None => r.name.clone(),
        },
        (true, _) => r.name.clone(),
        (false, _) if r.folder.is_empty() || r.depth > 0 => r.name.clone(),
        (false, _) => format!("{}  \u{b7}  {}", r.name, r.folder),
    }
}

/// In "Viewing", with files from more than one folder: each row says its own.
pub fn many_folders(core: &AppCore) -> bool {
    core.browse_viewing()
        .is_some_and(|v| v.here && v.folders > 1)
}

/// How a column's first click sorts, as in Explorer: names from A, dates and sizes from the newest and largest.
pub fn sort_after(now: Sort, by: SortBy) -> Sort {
    let same = now.by == by || (by == SortBy::Name && now.by == SortBy::Folder);
    let first = matches!(by, SortBy::Modified | SortBy::Size);
    // Type goes from A, as names do.
    Sort {
        by,
        reversed: if same { !now.reversed } else { first },
    }
}

/// What a row's Delete says: "Delete" for one, "Delete 3 Items" for several, so that the menu says how many it's about
/// (as on the Mac).
pub fn delete_words(count: usize) -> String {
    match count {
        0 | 1 => "Delete".to_string(),
        n => format!("Delete {} Items", blaze_app_core::words::number(n)),
    }
}

pub fn apply(core: &mut AppCore, event: Event) {
    match event {
        Event::Click(at) => _ = core.browse_click(at),
        Event::Open(at) => {
            core.browse_take_keys(true);
            core.browse_open(at);
        }
        Event::Sort(by) => {
            let sort = sort_after(core.browse_view().sort, by);
            core.browse_set_sort(sort);
        }
        Event::Back => _ = core.browse_back(),
        Event::Forward => _ = core.browse_forward(),
        Event::Up => _ = core.browse_up(),
        Event::Filter(text) => core.browse_set_filter(&text),
        Event::OpenFound => core.browse_open_found(),
        Event::EnterRows => core.browse_enter_rows(),
        Event::TakeKeys(take) => core.browse_take_keys(take),
        Event::InView {
            first,
            last,
            pixels,
        } => {
            core.browse_scrolled(first);
            core.browse_in_view(first, last, pixels);
        }
        Event::Pick { at, how } => _ = core.browse_pick(at, how),
        Event::BeginBox => core.browse_begin_box(),
        Event::PickRows {
            version,
            rows,
            keep,
        } => _ = core.browse_pick_rows(version, &rows, keep),
        // The shell takes these itself, to show what went wrong beside the field; here only for a pane without one.
        Event::Rename { what, name } => _ = core.browse_rename_it(&what, &name),
        Event::RenameFolder { what, name, .. } => _ = core.browse_rename_it(&what, &name),
        Event::NamePicked => core.browse_name_picked(),
        Event::Escape => core.browse_escape(),
        Event::ToggleBrowse => core.toggle_browse(),
        Event::RenameMany => core.browse_rename_picked(),
        Event::CalculateSize => core.browse_calculate_sizes(),
        Event::SelectChecked => core.browse_pick_checked(),
        Event::ToChecked => {
            core.browse_take_keys(true);
            core.browse_to_checked();
        }
        Event::UncheckAll => core.uncheck_all_files(),
        Event::CheckPicked => core.browse_check_picked(),
        Event::ToAbove(path) => {
            core.browse_take_keys(true);
            core.browse_to_above(path);
        }
        Event::OpenAddress => core.browse_open_address(),
        Event::CloseAddress => core.browse_close_address(),
        Event::AddressTyped(text) => core.browse_address_typed(&text),
        Event::AddressMove(back) => core.browse_address_move(back),
        // The shell's own (`App::browse_events`), as the field's text is the shell's; here only for a pane without one.
        Event::AddressComplete => _ = core.browse_address_complete(),
        Event::AddressGo => core.browse_address_go(),
        Event::AddressPick(i) => core.browse_address_pick(i),
        Event::KeepWidths { pane, sidebar } => core.browse_keep_widths(pane, sidebar),
        Event::KeepColumns(columns) => core.browse_keep_columns(columns),
        Event::AllOpen => {
            core.browse_take_keys(true);
            core.browse_all_open();
        }
        Event::CloseViewing => core.browse_close_viewing(),
        Event::Put {
            files,
            folder,
            how,
            ours,
        } => {
            _ = match ours {
                true => core.browse_put(files, &folder, how),
                false => core.browse_put_from_outside(files, &folder, how),
            }
        }
        Event::PasteTo {
            files,
            folder,
            moving,
        } => _ = core.browse_paste_to(folder, files, moving),
        Event::NameTreeFolder(_) => {}
        #[cfg(windows)]
        Event::Menu(_) => {}
        Event::TrashThese(these) => {
            core.browse_take_keys(true);
            core.browse_trash_these(these);
        }
        Event::Checked(button) => match button {
            CheckedButton::Put { moving } => _ = core.browse_put_checked_here(moving),
            CheckedButton::Trash => core.browse_trash_checked(),
            CheckedButton::Uncheck => core.uncheck_all_files(),
        },
        Event::Quit => core.dispatch_action(blaze_app_core::Action::Quit),
        Event::PutChecked { into, moving } => _ = core.browse_put_checked(into.as_deref(), moving),
        Event::NewFolder => {
            if let Err(why) = core.browse_new_folder() {
                core.show_toast(&why);
            }
        }
        Event::PickNone => {
            core.browse_take_keys(true);
            core.browse_pick_none();
        }
        Event::ViewPicked => {
            core.browse_take_keys(true);
            _ = core.browse_view_picked();
        }
        Event::ViewFolder(at) => _ = core.browse_view_folder(at),
        Event::ShowCurrent => {
            core.browse_take_keys(true);
            core.browse_show_current();
        }
        Event::AllFiles(all) => core.browse_set_all_files(all),
        Event::Kinds(asked) => asked.apply(core),
        Event::Layout(layout) => {
            core.browse_take_keys(true);
            core.browse_set_layout(layout);
        }
        Event::SetOpen { at, open } => _ = core.browse_set_open(at, open),
        Event::TreeClick { path, here } => {
            core.browse_take_keys(true);
            match path {
                None => core.browse_tree_up(),
                Some(path) if !here => core.browse_to(path),
                Some(_) => {}
            }
        }
        Event::TreeOpen { path, here } => {
            if !here {
                core.browse_to(path);
            }
            core.browse_view_folder(None);
        }
        Event::TreeToggle(path) => core.browse_tree_toggle(&path),
        Event::Pin(path) => _ = core.browse_pin(&path, None),
        Event::Unpin(path) => _ = core.browse_unpin(&path),
        Event::Size { layout, points } => core.browse_set_size(layout, points),
        Event::ConnectToServer => {
            core.dispatch_action(blaze_app_core::Action::ConnectToServer);
        }
        // The shell's.
        Event::Width(_) | Event::AwayDrive(_) | Event::ConnectListed => {}
    }
}

/// The button under what's said instead of rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnderWords {
    /// The folder has files that Blaze doesn't list.
    ShowAllFiles,
    /// Its network drive isn't connected, or its server has refused (task #432).
    Connect,
}

impl UnderWords {
    pub fn of(view: &blaze_app_core::browse::View) -> Option<Self> {
        let reads = view.reading || view.trouble.is_some();
        match view.connect {
            Some(_) => Some(Self::Connect),
            None => (view.offers_all_files && !reads).then_some(Self::ShowAllFiles),
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::ShowAllFiles => "Show all files",
            Self::Connect => "Connect",
        }
    }

    pub fn event(self) -> Event {
        match self {
            Self::ShowAllFiles => Event::AllFiles(true),
            Self::Connect => Event::ConnectListed,
        }
    }
}

/// A file's type in words, as the system names it: "JPG File", "File folder". Elsewhere than on Windows, its extension.
pub fn kind_text(name: &str, folder: bool) -> String {
    #[cfg(windows)]
    {
        let key = crate::browse_native::kind_key(name, folder);
        crate::browse_native::shell_kind(&key, folder).1
    }
    #[cfg(not(windows))]
    {
        match name.rsplit_once('.') {
            _ if folder => "Folder".to_string(),
            Some((_, ext)) => format!("{} file", ext.to_ascii_uppercase()),
            None => "File".to_string(),
        }
    }
}

/// A date as the system writes it: on Windows the user's short date and time, as Explorer has them.
pub fn date_text(t: std::time::SystemTime) -> String {
    #[cfg(windows)]
    {
        crate::browse_native::short_date(t)
    }
    #[cfg(not(windows))]
    {
        let secs = t
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let days = (secs / 86_400) as i64;
        // Days to a civil date (Howard Hinnant's algorithm), in UTC: Linux has no one place for the user's format.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        let (h, min) = ((secs % 86_400) / 3600, (secs % 3600) / 60);
        format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
    }
}

/// "9 KB+": a folder of which not everything could be read.
pub fn at_least(size: String, more: bool) -> String {
    match more {
        true => size + "+",
        false => size,
    }
}

/// A size as Explorer writes it in its Details view: in KB, rounded up, with the system's digit grouping.
pub fn explorer_kb(bytes: u64) -> String {
    let kb = bytes.div_ceil(1024);
    let digits = kb.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + " KB"
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_empty_list_has_the_button_that_helps() {
        use super::{Event, UnderWords};
        let mut view = blaze_app_core::browse::View::default();
        assert_eq!(UnderWords::of(&view), None);
        view.offers_all_files = true;
        let all = UnderWords::of(&view).unwrap();
        assert!(all.words() == "Show all files" && matches!(all.event(), Event::AllFiles(true)));
        view.reading = true;
        assert_eq!(UnderWords::of(&view), None, "nobody knows yet what's in it");
        view.reading = false;
        view.trouble = Some("\u{201c}photos\u{201d} isn't connected".into());
        assert_eq!(UnderWords::of(&view), None);
        view.connect = Some("smb://attic/photos".into());
        let connect = UnderWords::of(&view).unwrap();
        assert!(connect.words() == "Connect" && matches!(connect.event(), Event::ConnectListed));
    }

    /// The line between Browse and the picture goes with the pointer from where it was taken, and never makes the pane too narrow. (Linux had none at all until
    /// 2026-12-30.)
    #[test]
    fn the_edge_goes_with_the_pointer() {
        use super::{Edge, LEAST};
        let (line, scale) = (1200.0, 2.0);
        let over = |x: f64| Edge::reaches(x, line, scale);
        assert!(over(1196.0) && over(1200.0) && over(1214.0));
        assert!(
            !over(1195.0) && !over(1215.0),
            "the scroll bar and the picture"
        );
        let mut edge = Edge::default();
        assert_eq!(edge.drag(900.0, scale), None, "nobody has it");
        edge.press(1210.0, line);
        assert_eq!(edge.drag(1210.0, scale), Some(600.0), "it doesn't jump");
        assert_eq!(edge.drag(1010.0, scale), Some(500.0));
        assert_eq!(edge.drag(-40.0, scale), Some(LEAST));
        assert!(edge.release() && !edge.is_held() && !edge.release());
    }

    /// One file has its field and the dialog beside it; several have only the dialog, in the dialog's own words (task #369).
    #[test]
    fn the_menu_renames_one_or_several() {
        use super::{rename_items, RenameItem};
        let one: Vec<String> = rename_items(1, false).into_iter().map(|(_, l)| l).collect();
        assert_eq!(one, ["Rename", "Advanced Rename\u{2026}"]);
        let files = rename_items(12, false);
        assert_eq!(
            files,
            [(RenameItem::Many, "Rename 12 Files\u{2026}".to_string())]
        );
        assert_eq!(rename_items(3, true)[0].1, "Rename 3 Items\u{2026}");
    }

    /// Check for one file or several, and Uncheck when all of them have one.
    #[test]
    fn a_row_menu_checks_or_unchecks() {
        use super::check_words;
        assert_eq!(check_words(1, false), "Check");
        assert_eq!(check_words(1, true), "Uncheck");
        assert_eq!(check_words(1_200, false), "Check 1,200 Files");
        assert_eq!(check_words(12, true), "Uncheck 12 Files");
    }

    /// The foot doesn't say how many are checked: the bar for checked files says it, and it's there while any are.
    #[test]
    fn the_foot_leaves_the_checks_to_the_bar() {
        use blaze_app_core::browse::View;
        let view = View {
            rows: 4,
            of: 4,
            checked: 4,
            ..View::default()
        };
        assert_eq!(super::foot_text(&view, None), "4 items");
        let list = View {
            is_checked_list: true,
            ..view
        };
        assert_eq!(super::foot_text(&list, None), "4 items");
    }

    #[test]
    fn the_heading_is_the_path_or_else_the_name() {
        use blaze_app_core::browse::View;
        let folder = std::path::PathBuf::from("photos").join("2026");
        let in_folder = View {
            folder: Some(folder.clone()),
            title: "2026".into(),
            ..View::default()
        };
        assert_eq!(heading_text(&in_folder), folder.display().to_string());
        let archive = View {
            title: "trip.zip".into(),
            ..View::default()
        };
        assert_eq!(heading_text(&archive), "trip.zip");
        assert_eq!(heading_text(&View::default()), "Everything open");
    }

    use super::*;

    #[test]
    fn columns_sort_as_in_explorer() {
        let names = Sort::default();
        let by_name = sort_after(names, SortBy::Name);
        assert!(
            by_name.reversed,
            "the order is by name already, so a click turns it round"
        );
        let by_date = sort_after(names, SortBy::Modified);
        assert_eq!(
            by_date,
            Sort {
                by: SortBy::Modified,
                reversed: true
            }
        );
        assert!(!sort_after(by_date, SortBy::Modified).reversed);
        assert!(sort_after(by_date, SortBy::Size).reversed);
        assert!(!sort_after(by_date, SortBy::Name).reversed);
        assert!(
            !sort_after(by_date, SortBy::Kind).reversed,
            "types go from A"
        );
    }

    #[test]
    fn sizes_go_in_kb() {
        assert_eq!(explorer_kb(0), "0 KB");
        assert_eq!(explorer_kb(1), "1 KB");
        assert_eq!(explorer_kb(1024), "1 KB");
        assert_eq!(explorer_kb(1025), "2 KB");
        assert_eq!(explorer_kb(5_000_000), "4,883 KB");
        assert_eq!(explorer_kb(1_234_567_890), "1,205,633 KB");
    }
}

/// The address bar's names, cut out of the path as its field shows it (the last step's): each step's place in that text.
/// So both show the same text in the same places, and a click on the bar changes nothing but the separators (the owner,
/// 2026-12-30: "less layout shift"). The root of a Unix path is its first slash, as on the Mac: `0..1`. `None` when the
/// steps aren't one path (an archive's inside, which has a step without a path).
pub fn path_pieces<'a>(
    paths: impl IntoIterator<Item = &'a std::path::Path>,
) -> Option<(String, Vec<std::ops::Range<usize>>)> {
    let paths: Vec<&std::path::Path> = paths.into_iter().collect();
    let text = blaze_app_core::shown_path(paths.last()?);
    let mut ranges = Vec::new();
    let mut from = 0;
    for path in paths {
        let p = blaze_app_core::shown_path(path);
        if p.is_empty() {
            return None;
        }
        let trimmed = p.trim_end_matches(['\\', '/']);
        if trimmed.is_empty() {
            // The root: its slash, before every name.
            if from != 0 || !text.starts_with(['/', '\\']) {
                return None;
            }
            ranges.push(0..1);
            from = 1;
            continue;
        }
        let end = trimmed.len();
        if !text.starts_with(trimmed) || end <= from {
            return None;
        }
        // After the separator before it; a drive is its letter and colon. A share has its server in front, as in its name ([`blaze_app_core::crumbs`]).
        let share = ranges.is_empty() && trimmed.starts_with(r"\\");
        let begin = match share {
            true => 0,
            false => trimmed.rfind(['\\', '/']).map_or(0, |i| i + 1).max(from),
        };
        if begin >= end {
            return None;
        }
        ranges.push(begin..end);
        from = end;
    }
    Some((text, ranges))
}

#[cfg(test)]
mod path_pieces_tests {
    use super::path_pieces;
    use std::path::Path;

    #[test]
    fn a_windows_path_is_its_drive_and_folders() {
        let steps = [
            r"C:\",
            r"C:\Users",
            r"C:\Users\jd",
            r"C:\Users\jd\Holiday photos",
        ];
        let (text, ranges) = path_pieces(steps.iter().map(Path::new)).unwrap();
        assert_eq!(text, r"C:\Users\jd\Holiday photos");
        let names: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(names, ["C:", "Users", "jd", "Holiday photos"]);
    }

    /// The bar had room for the server's name, and nothing in it (Armin, 2027-01-02).
    #[test]
    fn a_share_has_its_server_in_front() {
        let steps = [r"\\attic\photos\", r"\\attic\photos\2024"];
        let (text, ranges) = path_pieces(steps.iter().map(Path::new)).unwrap();
        let names: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(names, [r"\\attic\photos", "2024"]);
        let (text, ranges) = path_pieces([Path::new(r"\\attic\photos\")]).unwrap();
        assert_eq!(&text[ranges[0].clone()], r"\\attic\photos");
    }

    #[test]
    fn a_unix_path_begins_with_its_root_slash() {
        let steps = ["/", "/home", "/home/jd", "/home/jd/Pictures"];
        let (text, ranges) = path_pieces(steps.iter().map(Path::new)).unwrap();
        assert_eq!(text, "/home/jd/Pictures");
        let names: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(names, ["/", "home", "jd", "Pictures"]);
    }

    #[test]
    fn steps_that_arent_one_path_have_no_pieces() {
        // An archive's inside: its last step has no path.
        let steps = [r"C:\", r"C:\Album.zip", ""];
        assert!(path_pieces(steps.iter().map(Path::new)).is_none());
        let others = [r"C:\Users", r"D:\Media"];
        assert!(path_pieces(others.iter().map(Path::new)).is_none());
    }

    /// In an archive it's drawn as `C:`, and not with the sign that stands in for the colon (Armin, 2026-12-31).
    #[test]
    fn a_drive_letter_in_an_archive_has_its_colon() {
        let steps = ["/", "/a.zip", "/a.zip/C\u{F03A}", "/a.zip/C\u{F03A}/Users"];
        let (text, ranges) = path_pieces(steps.iter().map(Path::new)).unwrap();
        assert_eq!(text, "/a.zip/C:/Users");
        let names: Vec<&str> = ranges.into_iter().map(|r| &text[r]).collect();
        assert_eq!(names, ["/", "a.zip", "C:", "Users"]);
    }
}
