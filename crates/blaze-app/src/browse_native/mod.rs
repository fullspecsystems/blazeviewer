//! Browse in Windows' own controls (task #260, `BLAZE_BROWSE=native`): the Windows counterpart of the Mac pane, which is
//! made of AppKit's tables.
//!
//! A child window at the left of the main one holds a bar (Back, Forward, Up, the folder, View folder, the filter, the
//! types and the two views), the folder tree ([`tree`]), a `SysListView32` that's either a list in its Details view or a
//! grid of pictures in its icon view ([`grid`]), and a line with the count at the bottom. Rows and folders can be dragged
//! out as files ([`drag`]). The pane's right edge and the line between tree and list can be dragged.
//!
//! **The controls only show what the core gives them**, so none of Explorer's machinery runs: no thumbnail cache, no
//! shell extensions, no folder history. Icons and type names come from the file's extension alone
//! (`SHGFI_USEFILEATTRIBUTES`), which reads the registry, never the file or its drive.
//!
//! **The list and the tree never have the keyboard.** A click is answered here from a hit test and not passed on, so
//! neither takes the focus, and every key still goes through winit to the core, which knows what it means while Browse
//! has the keys. The list is told that it has the focus while Browse has the keys, so it draws its selection as
//! Explorer's does then. Only the filter is a real text field.
//!
//! The controls ask for a row's text while they paint, from inside Windows' own message dispatch, where the core can't be
//! reached. So the rows are copied here when their version changes ([`NativePane::sync`]), their dates, sizes, pictures
//! and marks only for the rows in view, and what somebody did waits in [`take_events`] until the app's next turn.

mod address;
mod beside;
pub(crate) mod drag;
pub(crate) mod drop;
mod grid;
mod tree;
mod win;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use blaze_app_core::browse::{At, Layout, Named, Sort, SortBy};
use blaze_app_core::media::Media;
use blaze_app_core::AppCore;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    COLORREF, FILETIME, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, SYSTEMTIME, WPARAM,
};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontIndirectW, CreatePen, CreateSolidBrush, DeleteObject,
    DrawTextW, EndPaint, FillRect, GetTextExtentPoint32W, InvalidateRect, ScreenToClient,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, DT_CENTER, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ,
    LOGFONTW, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Controls::{
    SetWindowTheme, DRAWITEMSTRUCT, HDITEMW, LVCOLUMNW, LVHITTESTINFO, LVITEMW, NMCUSTOMDRAW,
    NMHDR, NMLISTVIEW, NMLVCUSTOMDRAW, NMLVDISPINFOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    DefSubclassProc, SHGetFileInfoW, SetWindowSubclass, StrFormatKBSizeW, SHFILEINFOW,
    SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetCursorPos, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
    LoadCursorW, PostMessageW, RegisterClassExW, SendMessageW, SetCursor, SetWindowPos,
    SetWindowTextW, ShowWindow, TrackPopupMenu, HMENU, HWND_TOP, IDC_ARROW, IDC_SIZEWE,
    MENU_ITEM_FLAGS, SM_CXDRAG, SM_CYDRAG, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TRACK_POPUP_MENU_FLAGS, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_TABSTOP, WS_VISIBLE,
};

use crate::browse_pane::{self, group, Event};
use blaze_app_core::browse_picks::Pick;
use blaze_app_core::browse_picks::ToTrash;
use tree::{Node, Tree};
use win::*;

const ID_BACK: usize = 1;
const ID_FORWARD: usize = 2;
const ID_UP: usize = 3;
const ID_FILTER: usize = 4;
const ID_LIST: usize = 5;
const ID_TREE: usize = 6;
const ID_VIEW_FOLDER: usize = 7;
const ID_TYPES: usize = 8;
const ID_AS_LIST: usize = 9;
const ID_AS_GRID: usize = 10;
const ID_SHOW_CURRENT: usize = 11;
const ID_ADDRESS: usize = 12;
/// Under the words of an empty list, when the folder has files that Blaze can't show (#411).
const ID_SHOW_ALL: usize = 13;
/// The tooltip of the Viewing row's x: a part of the pane, not a window.
const TIP_CLOSE_VIEWING: usize = 1;
/// The bar for checked files' buttons, as tooltip tools: Move, Copy, the trash, the x.
const TIP_CHECKED: [usize; 4] = [2, 3, 4, 5];

/// The bar for checked files, where the pane draws it (task #396).
#[derive(Default, Clone, Copy, PartialEq)]
struct CheckedGeometry {
    strip: RECT,
    /// The check sign and the count.
    says: RECT,
    /// Move Here and Copy Here, while a folder is listed.
    put: Option<[RECT; 2]>,
    trash: RECT,
    x: RECT,
    /// " Here" on the buttons.
    roomy: bool,
}

/// Explorer's colours, light and dark.
pub(super) struct Colors {
    back: u32,
    text: u32,
    pub dim: u32,
    field: u32,
    edge: u32,
    hover: u32,
    pressed: u32,
}

pub(super) const LIGHT: Colors = Colors {
    back: 0xFFFFFF,
    text: 0x000000,
    dim: 0x6E6E6E,
    field: 0xF9F9F9,
    edge: 0xE5E5E5,
    hover: 0xF0F0F0,
    pressed: 0xE0E0E0,
};
pub(super) const DARK: Colors = Colors {
    back: 0x191919,
    text: 0xFFFFFF,
    dim: 0x9E9E9E,
    field: 0x2B2B2B,
    edge: 0x3A3A3A,
    hover: 0x2D2D2D,
    pressed: 0x383838,
};

fn colors(dark: bool) -> &'static Colors {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// A colour as `0xRRGGBB` for GDI, which wants `0x00BBGGRR`.
pub(crate) fn rgb(c: u32) -> COLORREF {
    COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF))
}

fn accent() -> u32 {
    let c = blaze_ui::accent();
    (u32::from(c.r()) << 16) | (u32::from(c.g()) << 8) | u32::from(c.b())
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(super) fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

#[track_caller]
pub(super) fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    free_to_call("SendMessageW");
    // SAFETY: a message to one of our own windows, with arguments of the kind it takes.
    unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

/// Before a call into Windows that can come back into one of our window procedures, which would find [`SHARED`] borrowed
/// and panic: nothing of it may be borrowed then. Checked whether or not it comes back this time, so that a debug build
/// finds every such place the first time it's passed, with a stack.
#[track_caller]
pub(super) fn free_to_call(what: &str) {
    debug_assert!(
        SHARED.with(|s| s.try_borrow_mut().is_ok()),
        "{what} while Browse's shared state is borrowed: a window procedure it calls back would find it so"
    );
}

/// A window procedure's body, so that a panic in it never unwinds through Windows' frames, which would end the app. In a
/// release build it's said without any file names, and the message goes to the default procedure; Blaze stays open. A build
/// with debug assertions still stops, so that nothing is hidden from whoever looks for it.
pub(super) fn guarded(
    proc: &str,
    default: impl FnOnce() -> LRESULT,
    body: impl FnOnce() -> LRESULT,
) -> LRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(_) if cfg!(debug_assertions) => std::process::abort(),
        Err(_) => {
            eprintln!(
                "browse: a panic in {proc} was caught; the message went to the default procedure"
            );
            default()
        }
    }
}

/// `SetFocus`, which tells the windows that lose and get the keyboard.
#[track_caller]
pub(super) unsafe fn set_focus(h: HWND) {
    free_to_call("SetFocus");
    let _ = SetFocus(Some(h));
}

/// `ShowWindow`, which can size, paint and move the keyboard.
#[track_caller]
pub(super) unsafe fn show_window(
    h: HWND,
    cmd: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD,
) -> windows::core::BOOL {
    free_to_call("ShowWindow");
    ShowWindow(h, cmd)
}

/// `SetWindowPos`, which sizes and so lays out and paints.
#[track_caller]
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn set_window_pos(
    h: HWND,
    after: Option<HWND>,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS,
) -> windows::core::Result<()> {
    free_to_call("SetWindowPos");
    SetWindowPos(h, after, x, y, cx, cy, flags)
}

/// `SetWindowTextW`, which tells an edit's parent that the text changed.
#[track_caller]
pub(super) unsafe fn set_window_text(h: HWND, text: PCWSTR) -> windows::core::Result<()> {
    free_to_call("SetWindowTextW");
    SetWindowTextW(h, text)
}

/// The columns beside the name, which somebody can choose from the header's menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Modified,
    Kind,
    Size,
}

impl Column {
    const ALL: [Column; 3] = [Column::Modified, Column::Kind, Column::Size];

    fn title(self) -> &'static str {
        match self {
            Column::Modified => "Date modified",
            Column::Kind => "Type",
            Column::Size => "Size",
        }
    }

    fn sort(self) -> SortBy {
        match self {
            Column::Modified => SortBy::Modified,
            Column::Kind => SortBy::Kind,
            Column::Size => SortBy::Size,
        }
    }

    fn width(self) -> f64 {
        match self {
            Column::Modified => 128.0,
            Column::Kind => 96.0,
            Column::Size => 72.0,
        }
    }

    /// Its name in the settings (`browse_columns`).
    fn id(self) -> &'static str {
        match self {
            Column::Modified => "modified",
            Column::Kind => "kind",
            Column::Size => "size",
        }
    }

    fn of(id: &str) -> Option<Column> {
        Column::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// The columns that fit in `room`, each `need(column)` wide: in the order they were chosen, up to the first that doesn't
/// fit, so that a wider list never loses one (as on the Mac, `BrowseTable.fit`). Shown in Explorer's order, whatever the
/// order of choosing.
fn fit(chosen: &[Column], mut room: i32, need: impl Fn(Column) -> i32) -> Vec<Column> {
    let mut fits = Vec::new();
    for &c in chosen {
        if room < need(c) {
            break;
        }
        room -= need(c);
        fits.push(c);
    }
    fits.sort_by_key(|c| Column::ALL.iter().position(|a| a == c));
    fits
}

/// How large a layout's pictures can be, in points, as the core has it: the grid from Explorer's Medium icons to its
/// Extra large, the list from the system's small icons, which its details view has, to a small picture in each row.
fn sizes(layout: Layout) -> (f32, f32) {
    let r = layout.sizes();
    (*r.start(), *r.end())
}
/// How far a notch of the wheel goes with Ctrl held, in points: about twenty notches from end to end either way.
const GRID_STEP: f32 = 16.0;
const LIST_STEP: f32 = 4.0;
/// Explorer's own View menu: Extra large, Large and Medium icons, then Details.
const PRESETS: [(&str, f32); 3] = [
    ("Extra large icons", 256.0),
    ("Large icons", 96.0),
    ("Medium icons", 48.0),
];

/// A row as the controls are told it.
#[derive(Default)]
struct RowText {
    name: Vec<u16>,
    icon: i32,
    kind_key: String,
    kind: Vec<u16>,
    date: Vec<u16>,
    size: Vec<u16>,
    path: Option<PathBuf>,
    folder: bool,
    here: bool,
    checked: bool,
    depth: usize,
    open: bool,
    /// Its cell in the grid, or in the list when that has pictures, once it's been in sight there.
    cell: Option<i32>,
    /// It's one of the selected rows, which a drag from it takes.
    selected: bool,
    /// Its picture's width and height, once its cell has one, for marks at the picture's corners.
    picture: Option<(u32, u32)>,
    /// How much is in it, when it's a folder and that's known (`AppCore::browse_count`).
    count: Option<usize>,
    /// Its own name, without the folder beside it, for its field when it's renamed.
    file_name: String,
}

/// How the photo on screen is marked in the rows. The owner, 2026-12-29, as a try: a small eye, in the list where a
/// folder has its arrow so that no name moves, and in the grid as a badge at the picture's lower left. The outline it
/// replaces (round the row, or the picture, unless that's all that's selected) stays here to go back to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Eye,
    #[allow(dead_code)]
    Outline,
}
const MARK: Mark = Mark::Eye;

/// What's being renamed, and the words to put in its field when it opens: what was there, or what was typed when the
/// core refused it, with why.
#[derive(Clone)]
pub enum Renaming {
    Row {
        at: At,
        /// The file or folder itself: the field finds its row again by it (`AppCore::browse_row_of`), never by the row
        /// number or the name alone, and the name goes to it.
        what: Named,
        text: String,
        folder: bool,
        why: Option<String>,
    },
    Tree {
        path: PathBuf,
        /// The folder from when its field opened (`AppCore::folder_named`).
        what: Named,
        text: String,
        why: Option<String>,
    },
}

/// A name's field while the rows are told to the list again, or after the core refused its name: what it was for, what
/// was typed and the selection in it (as `EM_GETSEL` gives it).
pub struct Kept {
    what: Renaming,
    typed: String,
    sel: isize,
    /// How many times the list didn't open it again.
    tries: u32,
}

/// A box being drawn over the rows.
#[derive(Clone, Copy)]
struct Boxing {
    from: POINT,
    to: POINT,
    keep: bool,
    /// The pointer has gone far enough for it to be a box, not a click beside the rows.
    drawn: bool,
}

/// A button that went down on something that can be dragged.
pub(super) struct Press {
    from: isize,
    x: i32,
    y: i32,
    paths: Vec<PathBuf>,
    /// What the button's coming up does if it wasn't a drag: a row is chosen on the way up, as Explorer chooses one
    /// that's selected, so that dragging never loses the selection.
    click: Option<Event>,
    /// What a drag that begins does first: a row that wasn't selected is the selection then, as in Explorer.
    on_drag: Option<Event>,
}

/// One of the edges being dragged.
#[derive(Clone, Copy)]
enum Resize {
    /// The pane's right edge, from its width when the button went down.
    Edge { x: i32, width: i32 },
    /// The line between tree and list.
    Split { x: i32, width: i32 },
    /// The size slider's knob.
    Slider,
}

/// Where the pane draws things itself, in its own pixels.
#[derive(Default, Clone, Copy)]
struct Geometry {
    title: RECT,
    field: RECT,
    content_top: i32,
    foot: RECT,
    /// The line between tree and list, and the zone it can be dragged by.
    split: Option<(i32, i32)>,
    /// The pane's right edge, and the zone it can be dragged by.
    edge: (i32, i32),
    /// The size slider at the foot: its track, from end to end.
    slider: RECT,
    /// Where the count at the foot has to end.
    count_right: i32,
    /// The Viewing row above the sidebar, and its x.
    viewing: Option<(RECT, RECT)>,
    /// The pinned Checked row below it (JD, 2026-12-31): its strip and its x.
    checked_pinned: Option<(RECT, RECT)>,
    /// The bar for checked files, at the foot of the list.
    checked: Option<CheckedGeometry>,
}

/// What the window procedures read and write, on the app's one thread.
#[derive(Default)]
struct Shared {
    /// A heading was clicked to sort: the rows in their new order start at the top, or at the selected row (Armin: the
    /// row that had been on top kept its place, and the list was left in its middle).
    sorted_by_click: bool,
    /// The text colour of a high-contrast theme while one is on: the tree's rows are drawn in it, none dimmed.
    contrast_text: Option<u32>,
    version: u64,
    rows: Vec<RowText>,
    events: Vec<Event>,
    dark: bool,
    root: isize,
    pane: isize,
    list: isize,
    header: isize,
    filter: isize,
    /// While the app itself puts text in the filter, which isn't somebody typing.
    quiet: bool,
    /// While the list is told it has the focus, which it doesn't.
    pretending: bool,
    /// The list had the real keyboard for a moment and gave it back: it's told again that it has the keys.
    tell_keys_again: bool,
    /// What the list was last told: whether it has the keys.
    told_keys: Option<bool>,
    tree_quiet: bool,
    tree_nodes: Vec<Node>,
    /// The sidebar's headings somebody folded ("Drives"), while Blaze runs.
    tree_folded: std::collections::HashSet<String>,
    pins: Vec<PathBuf>,
    press: Option<Press>,
    back_brush: isize,
    field_brush: isize,
    font: isize,
    icon_font: isize,
    small_icon_font: isize,
    /// Semibold, for the address bar's current folder.
    title_font: isize,
    /// The address bar (task #380): the path's folders, what each part of the bar is on as it was drawn last, the part
    /// under the pointer, whether the field is open in their place, and its offers.
    crumbs: address::Crumbs,
    crumb_hits: Vec<(RECT, address::Hit)>,
    crumb_hover: Option<address::Hit>,
    address_open: bool,
    offers: address::Offers,
    /// The button the pointer is over.
    hover: usize,
    grid: bool,
    /// The list draws its rows' pictures from the cells too, being larger than the system's small icons.
    list_cells: bool,
    /// The size of the layout in view, in points, and how far it goes, for the slider.
    size: f32,
    size_range: (f32, f32),
    /// What's left of the wheel's last steps, less than a point.
    wheel_rest: f32,
    /// The grid's columns, and its first cell's left and top in content pixels with each cell's width and height, for a
    /// box drawn over it.
    grid_columns: usize,
    grid_cell: (i32, i32, i32, i32),
    /// What the View button says.
    view_label: String,
    /// What Go to Viewed says: its words, or "" for the eye alone in a narrow pane; none while what's in the viewer is
    /// among the rows, and there's no button.
    current_label: Option<String>,
    /// Its tooltip, which names what's in the viewer.
    viewed_tip: Option<String>,
    /// And View's.
    opens_tip: String,
    /// Its window, which the tooltip knows it by.
    viewed_button: isize,
    /// What the bar for checked files says and can do (`AppCore::browse_checked_bar`); `None`: nothing is checked.
    checked_bar: Option<blaze_app_core::app_core_impl::browse_checked::CheckedBar>,
    /// Back, Forward and Up, by their windows, with their tooltips (the same words as the egui pane's).
    nav_tips: Vec<(isize, &'static str)>,
    /// Browse's own keys from the keymap, for the filter, which has the keyboard then.
    browse_chords: Vec<blaze_app_core::KeyChord>,
    /// Quit's keys that need Ctrl, Alt or the Windows key (Ctrl+Q), which quit from a field too. Not Esc: that's the field's.
    quit_chords: Vec<blaze_app_core::KeyChord>,
    /// The filter took a key down for Browse: the character it makes isn't typed.
    ate_char: bool,
    /// The sidebar's split has been let go: its width is kept once it's laid out.
    keep_split: bool,
    /// The folder of the tree with the eye: where the viewer is; or "Viewing", while the viewer has those files.
    tree_eye: Option<PathBuf>,
    viewing_eye: bool,
    /// The list's size, in points, for the room its names need.
    list_points: f32,

    /// The row the button last went down on, for its double-click.
    pressed: Option<At>,
    /// How many rows are selected: the photo on screen has no outline when its row is the only one.
    selected_count: usize,
    /// How many the selection's commands are about, as the core counts them, and whether folders are among them: "Rename 12
    /// Items…".
    picked: (usize, bool),
    /// Some of the rows are checked: a right-click offers Select Checked Files.
    checked: bool,
    /// How many files are checked, in all folders: the number at the end of the sidebar's Checked entry.
    checked_files: usize,
    /// While several rows are selected: how many of them are files, and whether all of those are checked, for the row
    /// menu's "Check 12 Files" or "Uncheck 12 Files".
    check_picked: (usize, bool),
    /// Check's shortcut, shown in the row menu.
    check_hint: String,
    /// The name of the row whose field is open, as it was when it opened: the field ends when that file isn't on its row
    /// any more.
    renaming_name: Option<Vec<u16>>,
    /// Somebody gave the name in the field that's open: Return, Tab, or a click or the keyboard going elsewhere on purpose.
    /// Only then does a field's name go to the core. The list and the tree end a field by themselves, too (when the rows
    /// are told again, a scroll bar comes or goes, the size changes, somebody scrolls), and hand over what was typed so far:
    /// that once gave a file a half-typed name, or another file's row the name (Armin, 2026-12-30).
    field_confirmed: bool,
    /// Esc: the field ends without a name.
    field_escaped: bool,
    /// Blaze's window was in front when the field opened.
    field_in_front: bool,
    /// A mouse button went down on the rows of the list or the tree, and the control is taking it in now: if that ends a
    /// field, somebody clicked elsewhere on purpose.
    pressing: bool,
    /// The field's text and selection (`EM_GETSEL`), as they were when it was last seen: at Return, Tab, or losing the
    /// keyboard.
    field_seen: Option<(String, isize)>,
    /// A field that ended by itself, nobody having given its name: it opens again with the next sync, on its file's row.
    reopen: Option<Kept>,
    /// The first half of a letter typed while that field waits, until the second comes.
    half_key: Option<u16>,
    /// A row or a folder of the tree being renamed: its field is open.
    renaming: Option<Renaming>,
    /// Files being dragged over the pane, and the core's last answer about where they'd go (task #360).
    dropping: Option<drop::Dropping>,
    put_answer: Option<drop::Answer>,
    /// What a drag that began in Browse carries, a folder ending in a separator, while it lasts.
    own_drag: Option<Vec<PathBuf>>,
    /// The folder listed, for a drop beside the rows.
    listed_folder: Option<PathBuf>,
    /// What's viewed together, while Browse lists it, for the line at the foot, and where back from it leads.
    viewing_says: Option<String>,
    viewing_from: Option<String>,
    /// The Viewing row above the sidebar: what's viewed ("6 Files"), and whether Browse lists it.
    viewing_row: Option<(String, bool)>,
    /// How many files are checked, and whether Browse lists them, while there are some: the pinned Checked row.
    checked_pinned: Option<(usize, bool)>,
    /// The pane's tooltip window, and the words it was given last (kept until it asks again).
    tip: isize,
    tip_words: Vec<u16>,
    tree: isize,
    /// A box being drawn from beside the rows: where it began, in the list's content (scrolled) pixels, the corner
    /// the pointer is at, in the list's client pixels, and whether it keeps what was selected.
    boxing: Option<Boxing>,
    /// The folder of the tree it last went down on.
    tree_pressed: Option<PathBuf>,
    /// Some folder can be opened in the list, so rows leave room for its arrow.
    arrows: bool,
    /// Which column each of the list's columns after the name is.
    columns: Vec<Column>,
    /// The columns somebody wants, in the order they chose them.
    chosen: Vec<Column>,
    columns_changed: bool,
    empty: Vec<u16>,
    title: Vec<u16>,
    foot: Vec<u16>,
    /// The types for the menu: name, how many, whether only those are listed.
    types: Vec<(&'static str, usize, bool)>,
    types_label: String,
    /// Whether all files are listed, also those Blaze can't show. `None`: there's no choosing, as in an archive (#411).
    all_files: Option<bool>,
    /// The empty list offers to list all files, with Show all files under its words.
    offers_all: bool,
    resize: Option<Resize>,
    geometry: Geometry,
    /// The tree's width while its line is dragged, in pixels.
    tree_width: Option<i32>,
    pane_width: i32,
    scale: f64,
    /// The folder's row with the eye in the list (the photo on screen is somewhere inside it): its row and name, the name
    /// as it's shown, shortened when the eye after it needs the room, and the shown name's width. Measured as the row is
    /// drawn, with the list's font.
    eye_name: Option<EyeName>,
}

#[derive(Clone, Default)]
struct EyeName {
    row: usize,
    name: Vec<u16>,
    shown: Vec<u16>,
    width: i32,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

/// What somebody did since the last turn.
pub fn take_events() -> Vec<Event> {
    SHARED.with(|s| std::mem::take(&mut s.borrow_mut().events))
}

pub(super) fn push(event: Event) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        // Only the last width of a drag counts.
        if matches!(event, Event::Width(_)) {
            s.events.retain(|e| !matches!(e, Event::Width(_)));
        }
        // And the last size of a slide or a spin of the wheel.
        if matches!(event, Event::Size { .. }) {
            s.events.retain(|e| !matches!(e, Event::Size { .. }));
        }

        s.events.push(event);
    });
}

/// A click in the rows or the tree: if the filter had the keyboard, the main window has it again, as the keys are
/// Browse's from here on and go through the core.
pub(super) fn give_back_keyboard() {
    let (root, filter, pane) =
        SHARED.with(|s| (s.borrow().root, s.borrow().filter, s.borrow().pane));
    // SAFETY: the focus within our own window.
    unsafe {
        let address = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(
            Some(hwnd(pane)),
            ID_ADDRESS as i32,
        )
        .unwrap_or_default();
        let focus = GetFocus();
        // The address field too: taking the keyboard from it closes it, and the folders show again (JD: a click on a row
        // left it open, as the rows don't take the keyboard themselves).
        if focus == hwnd(filter) || (!address.is_invalid() && focus == address) {
            set_focus(hwnd(root));
        }
    }
}

/// A click in the main window, beside the pane: a field of the pane that has the keyboard gives it back (the address
/// field closes then), as a click in the pane does.
pub fn click_beside() {
    give_back_keyboard();
}

/// The layout in view takes this size, in points, at once: the slider is drawn there before the app's next turn, and the
/// next notch of the wheel goes on from it.
fn set_size(points: f32) {
    let changed = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let (lo, hi) = s.size_range;
        if hi <= lo {
            return None; // not drawn yet
        }
        let points = points.clamp(lo, hi).round();
        if (points - s.size).abs() < 0.5 {
            return None;
        }
        s.size = points;
        let layout = if s.grid { Layout::Grid } else { Layout::List };
        Some((s.pane, s.geometry.foot, layout, points))
    });
    let Some((pane, foot, layout, points)) = changed else {
        return;
    };
    push(Event::Size { layout, points });
    // SAFETY: repaint part of our own window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd(pane)), Some(&foot), true);
    }
}

/// The wheel, which the main window was told of because it has the keyboard. If the pointer is over the pane, it goes
/// to the rows, where Ctrl sizes them and the wheel alone scrolls them, and this says it was the pane's. `notches` away
/// from you are positive.
pub fn wheel(notches: f32, ctrl: bool) -> bool {
    let (list, pane) = SHARED.with(|s| (s.borrow().list, s.borrow().pane));
    if list == 0 {
        return false;
    }
    let mut at = POINT::default();
    let mut r = RECT::default();
    // SAFETY: the cursor's position, and our own pane's place on the screen.
    let over = unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut at);
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd(pane), &mut r);
        windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd(pane)).as_bool()
            && at.x >= r.left
            && at.x < r.right
            && at.y >= r.top
            && at.y < r.bottom
    };
    if !over {
        return false;
    }
    let delta = (notches * 120.0).round() as i32 as i16 as u16 as usize;
    let keys = if ctrl { MK_CONTROL } else { 0 };
    let lp = ((at.y as i16 as u16 as isize) << 16) | (at.x as i16 as u16 as isize);
    send(hwnd(list), WM_MOUSEWHEEL, (delta << 16) | keys, lp);
    true
}

/// Ctrl and the wheel, as in Explorer: larger away from you, smaller towards you, by so many notches. A touchpad's
/// fractions of a notch add up until they make a whole point, the least a size changes by.
fn step_size(notches: f32) {
    let (grid, size, rest) = SHARED.with(|s| {
        let s = s.borrow();
        (s.grid, s.size, s.wheel_rest)
    });
    let step = rest + notches * if grid { GRID_STEP } else { LIST_STEP };
    let whole = step.trunc();
    SHARED.with(|s| s.borrow_mut().wheel_rest = step - whole);
    if whole != 0.0 {
        set_size(size + whole);
    }
}

/// The size for a point of the slider's track.
fn size_at(x: i32) -> f32 {
    SHARED.with(|s| {
        let s = s.borrow();
        let r = s.geometry.slider;
        let (lo, hi) = s.size_range;
        let f = (x - r.left) as f32 / (r.right - r.left).max(1) as f32;
        lo + f.clamp(0.0, 1.0) * (hi - lo)
    })
}

/// Where the slider's knob is along its track.
fn knob_x(r: RECT, size: f32, (lo, hi): (f32, f32)) -> i32 {
    let f = if hi > lo {
        (size - lo) / (hi - lo)
    } else {
        0.0
    };
    r.left + (f.clamp(0.0, 1.0) * (r.right - r.left) as f32).round() as i32
}

/// A button went down on these files: they're dragged if the pointer goes far enough before it comes up.
pub(super) fn press(
    from: HWND,
    x: i32,
    y: i32,
    paths: Vec<PathBuf>,
    click: Option<Event>,
    on_drag: Option<Event>,
) {
    SHARED.with(|s| {
        s.borrow_mut().press = Some(Press {
            from: from.0 as isize,
            x,
            y,
            paths,
            click,
            on_drag,
        })
    });
}

/// The button came up without a drag: what it went down on is chosen now.
pub(super) fn release() {
    if let Some(click) = SHARED
        .with(|s| s.borrow_mut().press.take())
        .and_then(|p| p.click)
    {
        push(click);
    }
}

/// The pointer moved in a control: start dragging what the button went down on, once it's gone far enough.
pub(super) fn maybe_drag(h: HWND, x: i32, y: i32, buttons: usize) {
    const MK_LBUTTON: usize = 1;
    let far = SHARED.with(|s| {
        let s = s.borrow();
        let Some(p) = s.press.as_ref().filter(|p| p.from == h.0 as isize) else {
            return false;
        };
        // SAFETY: system metrics.
        let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        (x - p.x).abs() > dx || (y - p.y).abs() > dy
    });
    if !far || buttons & MK_LBUTTON == 0 {
        return;
    }
    let Some(p) = SHARED.with(|s| s.borrow_mut().press.take()) else {
        return;
    };
    // SAFETY: the capture was ours; the drag has its own from here on.
    unsafe {
        let _ = ReleaseCapture();
    }
    if let Some(event) = p.on_drag {
        push(event);
    }
    // What a drop on Browse itself will put, a folder's path ending in a separator.
    let own: Vec<PathBuf> = SHARED.with(|s| {
        let s = s.borrow();
        p.paths
            .iter()
            .map(|path| {
                let folder = s
                    .rows
                    .iter()
                    .any(|r| r.folder && r.path.as_ref() == Some(path))
                    || s.tree_nodes.iter().any(|n| {
                        matches!(n, tree::Node::Folder { .. } | tree::Node::Pin(_))
                            && n.path() == Some(path.as_path())
                    });
                match folder {
                    true => PathBuf::from(format!("{}\\", path.display())),
                    false => path.clone(),
                }
            })
            .collect()
    });
    SHARED.with(|s| s.borrow_mut().own_drag = Some(own));
    // Nothing is borrowed now: while the drag goes on, the app runs, the drop included.
    let from_tree = SHARED.with(|s| s.borrow().tree == p.from);
    let at = POINT { x: p.x, y: p.y };
    let rows = match from_tree {
        true => tree::place_of(h, at).into_iter().collect(),
        false => drag::rows_near(h, at, p.paths.len() > 1),
    };
    drag::files(h, at, &rows, &p.paths, drag::may_move(from_tree, &p.paths));
    SHARED.with(|s| s.borrow_mut().own_drag = None);
}

/// A popup menu of `(id, words, flags)`, with 0 for a line. Returns the id chosen, or 0.
fn popup(owner: HWND, x: i32, y: i32, items: &[(usize, &str, u32)]) -> usize {
    // SAFETY: a menu that's ours from creation to destruction here; TrackPopupMenu returns what was chosen.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        for &(id, words, flags) in items {
            if id == 0 {
                let _ = AppendMenuW(menu, MENU_ITEM_FLAGS(MF_SEPARATOR), 0, PCWSTR::null());
            } else {
                // An & would underline the letter after it and vanish: a folder called "Rock & Roll" showed as "Rock
                // _Roll" (Armin). None of these menus has access keys.
                let text = wide(&words.replace('&', "&&"));
                let _ = AppendMenuW(
                    menu,
                    MENU_ITEM_FLAGS(MF_STRING | flags),
                    id,
                    PCWSTR(text.as_ptr()),
                );
            }
        }
        let mut at = POINT { x, y };
        let _ = ClientToScreen(owner, &mut at);
        let flags = TRACK_POPUP_MENU_FLAGS(TPM_RETURNCMD | TPM_RIGHTBUTTON);
        free_to_call("TrackPopupMenu");
        // A slideshow waits while it's open (`menu_loop`).
        crate::menu_loop::opened();
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, owner, None).0;
        crate::menu_loop::closed();
        let _ = DestroyMenu(menu);
        chosen.max(0) as usize
    }
}

/// A right-click on "Viewing": go back to the folder somebody was in before, as the Mac's row has its x for.
pub(super) fn viewing_menu(owner: HWND, x: i32, y: i32) {
    let back = SHARED.with(|s| s.borrow().viewing_from.clone());
    let words = match back {
        Some(name) => format!("Back to {name}"),
        None => "Close".to_string(),
    };
    if popup(owner, x, y, &[(1, words.as_str(), 0)]) == 1 {
        push(Event::CloseViewing);
    }
}

/// The sidebar's Checked entry's right-click: Uncheck All, while something is checked.
pub(super) fn checked_menu(owner: HWND, x: i32, y: i32) {
    let on = if SHARED.with(|s| s.borrow().checked_files) > 0 {
        0
    } else {
        MF_GRAYED
    };
    if popup(owner, x, y, &[(1, "Uncheck All", on)]) == 1 {
        push(Event::UncheckAll);
    }
}

/// What a right-click on a folder offers, in the tree or in the list (`at`).
/// The menu's ways of renaming, with these ids: Rename and Advanced Rename… for one, and "Rename 12 Files…" for several
/// (task #369). The tree's folder (`picked` None) has only Rename.
fn rename_items(picked: Option<(usize, bool)>, flags: u32) -> Vec<(usize, String, u32)> {
    let Some((count, folders)) = picked else {
        return vec![(RENAME, "Rename".into(), flags)];
    };
    browse_pane::rename_items(count, folders)
        .into_iter()
        .map(|(item, label)| {
            let id = match item {
                browse_pane::RenameItem::One => RENAME,
                browse_pane::RenameItem::Many => RENAME_MANY,
            };
            (id, label, flags)
        })
        .collect()
}

const RENAME: usize = 6;
const RENAME_MANY: usize = 7;
/// "Calculate size", after the renaming items, when folders on a disk are among what the menu is about (task #365).
const CALCULATE: usize = 10;
const SELECT_CHECKED: usize = 8;
const CHECK: usize = 9;
const PUT_MOVE: usize = 30;
const TRASH: usize = 32;
const PUT_COPY: usize = 31;

/// A menu of the list's that has Move and Copy Checked Files, whose words only the core knows: main asks it, then opens
/// the menu ([`show_menu`]).
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAsk {
    /// A folder's row.
    Folder {
        owner: isize,
        x: i32,
        y: i32,
        path: PathBuf,
        pinned: bool,
        at: At,
        picked: (usize, bool),
    },
    /// Beside the rows: about the folder that's listed.
    Empty { owner: isize, x: i32, y: i32 },
    /// A file's row. `check`: its Check or Uncheck words.
    File {
        owner: isize,
        x: i32,
        y: i32,
        path: Option<PathBuf>,
        at: At,
        picked: (usize, bool),
        check: String,
    },
}

impl MenuAsk {
    /// Where the checked files would go: the folder of the row, or (`None`) where they go by themselves.
    pub fn folder(&self) -> Option<&Path> {
        match self {
            MenuAsk::Folder { path, .. } => Some(path),
            MenuAsk::Empty { .. } | MenuAsk::File { .. } => None,
        }
    }

    /// The row it's the menu of, for what its Delete is about.
    pub fn row(&self) -> Option<At> {
        match self {
            MenuAsk::Folder { at, .. } | MenuAsk::File { at, .. } => Some(*at),
            MenuAsk::Empty { .. } => None,
        }
    }
}

/// The menu asked for, with Move and Copy Checked Files called `put` (`None`: there's nothing for them to do, and they're
/// grey). `listed`: a folder on disk is listed, which New folder goes into. `trash`: what the row's Delete is about, from
/// now (`AppCore::browse_to_trash`); `None`: it has no Delete.
/// `put`: Move and Copy Checked Files as the core calls them, and for the list's empty part the folder they name.
pub fn show_menu(
    ask: &MenuAsk,
    (put, to): (Option<[String; 2]>, Option<PathBuf>),
    listed: bool,
    trash: Option<ToTrash>,
) {
    match ask {
        MenuAsk::Folder {
            owner,
            x,
            y,
            path,
            pinned,
            at,
            picked,
        } => folder_menu(
            hwnd(*owner),
            *x,
            *y,
            path,
            *pinned,
            Some(*at),
            Some(*picked),
            Some(put),
            trash,
        ),
        MenuAsk::Empty { owner, x, y } => view_menu(hwnd(*owner), *x, *y, (put, to), listed),
        MenuAsk::File {
            owner,
            x,
            y,
            path,
            at,
            picked,
            check,
        } => file_menu(
            hwnd(*owner),
            *x,
            *y,
            path.as_deref(),
            *at,
            *picked,
            check,
            trash,
        ),
    }
}

/// Move and Copy Checked Files, after a line, as the core calls them, or grey with what they'd be (task #396).
fn put_items(items: &mut Vec<(usize, String, u32)>, put: &Option<[String; 2]>) {
    items.push((0, String::new(), 0));
    match put {
        Some([moving, copying]) => {
            items.push((PUT_MOVE, moving.clone(), 0));
            items.push((PUT_COPY, copying.clone(), 0));
        }
        None => {
            items.push((PUT_MOVE, "Move Checked Files Here".into(), MF_GRAYED));
            items.push((PUT_COPY, "Copy Checked Files Here".into(), MF_GRAYED));
        }
    }
}

/// Select Checked Files at the end, while some rows are checked (the owner, 2026-12-29): after a line, or right below a
/// file's Check.
fn select_checked_item(items: &mut Vec<(usize, &str, u32)>, line: bool) {
    if SHARED.with(|s| s.borrow().checked) {
        if line {
            items.push((0, "", 0));
        }
        items.push((SELECT_CHECKED, "Select Checked Files", 0));
    }
}

/// `picked`: how many the menu's commands are about, and whether folders are among them; `None` in the tree. `put`: Move
/// and Copy Checked Files into it, as the core calls them; `None` in the tree, which hasn't got them.
#[allow(clippy::too_many_arguments)]
pub(super) fn folder_menu(
    owner: HWND,
    x: i32,
    y: i32,
    path: &Path,
    pinned: bool,
    at: Option<At>,
    picked: Option<(usize, bool)>,
    put: Option<Option<[String; 2]>>,
    trash: Option<ToTrash>,
) {
    const OPEN: usize = 1;
    const VIEW: usize = 2;
    const PIN: usize = 3;
    const SHOW: usize = 4;
    const COPY: usize = 5;
    let renames = rename_items(picked, 0);
    let mut items: Vec<(usize, &str, u32)> = vec![
        (OPEN, "Open", 0),
        (VIEW, "View folder", 0),
        (PIN, if pinned { "Unpin" } else { "Pin" }, 0),
        (0, "", 0),
    ];
    items.extend(
        renames
            .iter()
            .map(|(id, label, flags)| (*id, label.as_str(), *flags)),
    );
    // In the list, where a right-click selects what it's about; the tree's folders aren't a selection.
    if at.is_some() {
        items.push((CALCULATE, "Calculate size", 0));
    }
    items.extend([
        (0, "", 0),
        (SHOW, "Show in File Explorer", 0),
        (COPY, "Copy as path", 0),
    ]);
    if at.is_some() {
        select_checked_item(&mut items, true);
    }
    let mut puts = Vec::new();
    if let Some(put) = &put {
        put_items(&mut puts, put);
    }
    items.extend(puts.iter().map(|(id, w, f)| (*id, w.as_str(), *f)));
    // The last file command, after a line, as Explorer has it, about what the menu was opened for.
    let trash_words = trash.as_ref().map(|t| browse_pane::delete_words(t.count()));
    if let Some(words) = &trash_words {
        items.push((0, "", 0));
        items.push((TRASH, words.as_str(), 0));
    }
    match popup(owner, x, y, &items) {
        TRASH => {
            if let Some(these) = trash {
                push(Event::TrashThese(these));
            }
        }
        n @ (PUT_MOVE | PUT_COPY) => push(Event::PutChecked {
            into: Some(path.to_path_buf()),
            moving: n == PUT_MOVE,
        }),
        OPEN => push(match at {
            Some(at) => Event::Open(at),
            None => Event::TreeClick {
                path: Some(path.to_path_buf()),
                here: false,
            },
        }),
        VIEW => push(match at {
            Some(at) => Event::ViewFolder(Some(at)),
            None => Event::TreeOpen {
                path: path.to_path_buf(),
                here: false,
            },
        }),
        // In the list, the selected row's name, when the core says so; in the tree, the folder's own field at once.
        RENAME => push(match at {
            Some(_) => Event::NamePicked,
            None => Event::NameTreeFolder(path.to_path_buf()),
        }),
        RENAME_MANY => push(Event::RenameMany),
        CALCULATE => push(Event::CalculateSize),
        SELECT_CHECKED => push(Event::SelectChecked),
        PIN if pinned => push(Event::Unpin(path.to_path_buf())),
        PIN => push(Event::Pin(path.to_path_buf())),
        SHOW => show_in_explorer(path),
        COPY => copy_path(owner, path),
        _ => {}
    }
}

/// What a right-click on a file offers. `check`: its Check or Uncheck, for it or for the selected files it's one of.
#[allow(clippy::too_many_arguments)]
fn file_menu(
    owner: HWND,
    x: i32,
    y: i32,
    path: Option<&Path>,
    at: At,
    picked: (usize, bool),
    check: &str,
    trash: Option<ToTrash>,
) {
    const OPEN: usize = 1;
    const SHOW: usize = 4;
    const COPY: usize = 5;
    let on = if path.is_some() { 0 } else { MF_GRAYED };
    // One file has its field in the list and Advanced Rename…; several have the dialog (the owner, 2026-12-29).
    let renames = rename_items(Some(picked), on);
    let mut items: Vec<(usize, &str, u32)> = vec![(OPEN, "Open", 0), (0, "", 0)];
    items.extend(
        renames
            .iter()
            .map(|(id, label, flags)| (*id, label.as_str(), *flags)),
    );
    // Several selected with folders among them: their sizes, and the files' (task #365).
    if picked.1 {
        items.push((CALCULATE, "Calculate size", 0));
    }
    items.extend([
        (0, "", 0),
        (SHOW, "Show in File Explorer", on),
        (COPY, "Copy as path", on),
    ]);
    let trash_words = trash.as_ref().map(|t| browse_pane::delete_words(t.count()));
    if let Some(words) = &trash_words {
        items.push((0, "", 0));
        items.push((TRASH, words.as_str(), 0));
    }
    items.extend([(0, "", 0), (CHECK, check, on)]);
    select_checked_item(&mut items, false);
    match (popup(owner, x, y, &items), path) {
        (TRASH, _) => {
            if let Some(these) = trash {
                push(Event::TrashThese(these));
            }
        }
        (OPEN, _) => push(Event::Open(at)),
        (SELECT_CHECKED, _) => push(Event::SelectChecked),
        (CHECK, Some(_)) => push(Event::CheckPicked),
        (RENAME, Some(_)) => push(Event::NamePicked),
        (RENAME_MANY, Some(_)) => push(Event::RenameMany),
        (CALCULATE, _) => push(Event::CalculateSize),
        (SHOW, Some(path)) => show_in_explorer(path),
        (COPY, Some(path)) => copy_path(owner, path),
        _ => {}
    }
}

/// Explorer, with the file selected. It's Explorer that asks the drive, not this process.
fn show_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
}

/// The path, in quotes as Explorer's Copy as path puts it, on the clipboard.
fn copy_path(owner: HWND, path: &Path) {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let text = wide(&format!("\"{}\"", path.display()));
    // SAFETY: the clipboard opened, filled with memory it owns from then on, and closed.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let to = GlobalLock(memory) as *mut u16;
            // The clipboard owns the memory only once SetClipboardData has taken it.
            let taken = !to.is_null() && {
                std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
                let _ = GlobalUnlock(memory);
                SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_ok()
            };
            if !taken {
                let _ = GlobalFree(Some(memory));
            }
        }
        let _ = CloseClipboard();
    }
}

/// What the pane was last laid out for: its rectangle, the tree's width, the types, Go to Viewed and the sidebar.
type LayoutKey = (i32, i32, i32, i32, i32, bool, i32, (bool, bool, u8, bool));

/// The pane and its controls.
pub struct NativePane {
    pane: HWND,
    list: HWND,
    header: HWND,
    tree: Tree,
    buttons: Vec<(usize, HWND)>,
    filter: HWND,
    /// The address bar's field, and the window with its offers below it; the openings and the version they were last set
    /// up for.
    address: HWND,
    offers: HWND,
    address_openings: Option<u64>,
    address_version: Option<u64>,
    font: HFONT,
    icon_font: HFONT,
    small_icon_font: HFONT,
    title_font: HFONT,
    small_icons: isize,
    cells: Option<grid::Cells>,
    /// What the controls were last set up for: the grid or not, and the cells' edge in pixels in each (0 for the
    /// list's system icons).
    images: Option<(bool, i32, i32)>,
    scale: f64,
    shown: bool,
    layout_key: Option<LayoutKey>,
    /// Where the photo on screen and the selected row were last, as the core follows them while a key is held.
    followed: Option<blaze_app_core::browse::Follow>,
    /// The theme the controls were last given: Blaze's dark or light, and a high-contrast theme's colours.
    dark: Option<(bool, Option<crate::toolbar_native::Contrast>)>,
    /// When a click on a heading put the list at its top: while it stays there, rows that move as folders' sizes come in
    /// leave it at the top, for a while (Armin: after Size it was at row 80 two seconds later).
    /// And in which folder: going elsewhere, its own place is shown as before.
    top_after_click: Option<(std::time::Instant, Option<PathBuf>)>,
    version: Option<u64>,
    focus: Option<usize>,
    has_keys: Option<bool>,
    sort: Option<Sort>,
    grid: Option<bool>,
    columns_in_grid: usize,
    marks: Option<(u64, usize, Option<usize>)>,
    /// The version and the core's number for the checks the rows in sight were last marked for.
    checks: Option<(u64, u64)>,
    /// The version, the core's number for the selection, and the focus, as the control was last told them.
    selection: Option<(u64, u64, Option<usize>)>,
    /// The View button's width, in pixels, for what it says.
    view_w: i32,
    in_view: Option<(u64, usize, usize)>,
    facts_version: u64,
    /// The folder listed and its name, as the heading was last written for them.
    folder: Option<(Option<PathBuf>, String)>,
    can: [bool; 4],

    tree_width: i32,
    /// Icon and type name by extension, read from the registry once.
    kinds: HashMap<String, (i32, Vec<u16>)>,
    /// A name the core refused while the pane still showed older rows: its field opens again on its file's row with the
    /// next sync.
    refused: Option<Kept>,
    /// A name's field was open at the last sync.
    was_renaming: bool,
    /// The places of the main window left uncovered for the overlay's popups ([`uncover`](Self::uncover)).
    uncovered: Vec<(i32, i32, i32, i32)>,
    /// How large the pane was then: the region with the holes is made for one size, and what's outside it isn't drawn.
    uncovered_in: (i32, i32),
}

impl NativePane {
    /// Make the pane inside the main window. `None` if Windows won't.
    pub fn new(root: isize, scale: f64) -> Option<Self> {
        // SAFETY: plain Win32 window creation on the app's own thread, with handles that outlive the calls.
        unsafe {
            let class = w!("BlazeBrowsePane");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(pane_proc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc); // a second time fails harmlessly
            let pane = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR::null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                10,
                10,
                Some(hwnd(root)),
                None,
                None,
                None,
            )
            .ok()?;
            crate::darkmode::allow_for_window(pane.0 as isize);
            let child = |class: PCWSTR, text: PCWSTR, style: u32, id: usize| {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    text,
                    // Clipped by their siblings: the address bar's offers lie over some of them.
                    WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(style),
                    0,
                    0,
                    10,
                    10,
                    Some(pane),
                    Some(HMENU(id as *mut core::ffi::c_void)),
                    None,
                    None,
                )
                .unwrap_or_default()
            };
            let ids = [
                ID_BACK,
                ID_FORWARD,
                ID_UP,
                ID_VIEW_FOLDER,
                ID_TYPES,
                ID_AS_LIST,
                ID_AS_GRID,
                ID_SHOW_CURRENT,
                ID_SHOW_ALL,
            ];
            let buttons: Vec<_> = ids
                .iter()
                .map(|&id| {
                    let b = child(w!("Button"), PCWSTR::null(), BS_OWNERDRAW, id);
                    let _ = SetWindowSubclass(b, Some(button_proc), id, 0);
                    if id == ID_SHOW_ALL {
                        // Only under an empty list's words, placed there (`paint_empty`).
                        let _ = show_window(b, SW_HIDE);
                    }
                    (id, b)
                })
                .collect();
            let filter = child(
                w!("Edit"),
                PCWSTR::null(),
                ES_AUTOHSCROLL | WS_TABSTOP.0,
                ID_FILTER,
            );
            let cue = wide("Filter by name");
            send(filter, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            // Beside the address bar's offers, which lie over it, it mustn't paint where those are.
            let tree_style = WS_CLIPSIBLINGS.0
                | TVS_HASBUTTONS
                | TVS_EDITLABELS
                | TVS_LINESATROOT
                | TVS_SHOWSELALWAYS
                | TVS_FULLROWSELECT
                | TVS_TRACKSELECT
                | TVS_NOHSCROLL;
            let tree = child(w!("SysTreeView32"), PCWSTR::null(), tree_style, ID_TREE);
            // The arrows are always there, not only while the pointer is over the tree (JD: a drive seemed to have none).
            let ex = TVS_EX_DOUBLEBUFFER;
            send(tree, TVM_SETEXTENDEDSTYLE, ex, ex as isize);
            // Beside the address bar's offers, which lie over it, it mustn't paint where those are.
            let list_style = WS_CLIPSIBLINGS.0
                | LVS_REPORT
                | LVS_OWNERDATA
                | LVS_SHOWSELALWAYS
                | LVS_SHAREIMAGELISTS
                | LVS_EDITLABELS;
            let list = child(w!("SysListView32"), PCWSTR::null(), list_style, ID_LIST);
            let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
            send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex as isize);
            let header = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut core::ffi::c_void);
            let _ = SetWindowSubclass(list, Some(list_proc), 1, 0);
            let _ = SetWindowSubclass(tree, Some(tree::tree_proc), 1, 0);
            let _ = SetWindowSubclass(filter, Some(filter_proc), 1, 0);
            // The address bar's field, hidden until it's opened, and its offers.
            let address = child(w!("Edit"), PCWSTR::null(), ES_AUTOHSCROLL, ID_ADDRESS);
            let _ = show_window(address, SW_HIDE);
            let _ = SetWindowSubclass(address, Some(address::field_proc), 1, 0);
            let offers_class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(address::offers_proc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: address::OFFERS_CLASS,
                ..Default::default()
            };
            RegisterClassExW(&offers_class);
            let offers = child(address::OFFERS_CLASS, PCWSTR::null(), WS_CLIPSIBLINGS.0, 0);
            let _ = show_window(offers, SW_HIDE);
            // The system's small icons, shared with Explorer and never destroyed by the controls.
            let mut info = SHFILEINFOW::default();
            let small_icons = SHGetFileInfoW(
                w!(".txt"),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
            ) as isize;
            send(list, LVM_SETIMAGELIST, LVSIL_SMALL, small_icons);
            send(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, small_icons);
            // Size first: as the list gets narrower, the date goes before the size does (Rowan, as on the Mac).
            let chosen = vec![Column::Size, Column::Modified];
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.root = root;
                s.pane = pane.0 as isize;
                s.list = list.0 as isize;
                s.header = header.0 as isize;
                s.filter = filter.0 as isize;
                s.tree = tree.0 as isize;
                s.chosen = chosen;
                s.columns_changed = true;
            });
            let mut me = NativePane {
                refused: None,
                uncovered: Vec::new(),
                was_renaming: false,
                uncovered_in: (0, 0),
                pane,
                list,
                header,
                tree: Tree::new(tree),
                buttons,
                filter,
                address,
                offers,
                address_openings: None,
                address_version: None,
                font: HFONT::default(),
                icon_font: HFONT::default(),
                small_icon_font: HFONT::default(),
                title_font: HFONT::default(),
                small_icons,
                cells: None,
                images: None,
                scale: 0.0,
                shown: false,
                layout_key: None,
                followed: None,
                dark: None,
                top_after_click: None,
                version: None,
                focus: None,
                has_keys: None,
                sort: None,
                grid: None,
                columns_in_grid: 0,
                marks: None,
                checks: None,
                selection: None,
                view_w: 0,
                in_view: None,
                facts_version: u64::MAX,
                folder: None,
                can: [true; 4],

                tree_width: 0,
                kinds: HashMap::new(),
            };
            me.rescale(scale);
            me.tree_width = me.px(150.0);
            drop::register(me.list, me.tree.hwnd);
            me.tips();
            Some(me)
        }
    }

    /// The pane's tooltips: the View button says which folder it loads (its words never name one, the owner, 2026-12-30), and
    /// the Viewing row's x where it goes back to. Their words are asked for when they're shown (`tip_text`).
    fn tips(&mut self) {
        use windows::Win32::UI::Controls::{TOOLTIP_FLAGS, TTTOOLINFOW};
        const TTS_ALWAYSTIP: u32 = 0x01;
        const TTS_NOPREFIX: u32 = 0x02;
        const TTF_IDISHWND: u32 = 0x01;
        const TTF_SUBCLASS: u32 = 0x10;
        const TTM_ADDTOOLW: u32 = 0x0400 + 50;
        const TTM_SETMAXTIPWIDTH: u32 = 0x0400 + 24;
        // SAFETY: a tooltip window of our own, owned by the pane, with tools on our own windows.
        unsafe {
            let Ok(tip) = windows::Win32::UI::WindowsAndMessaging::CreateWindowExW(
                windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST,
                w!("tooltips_class32"),
                PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    windows::Win32::UI::WindowsAndMessaging::WS_POPUP.0
                        | TTS_ALWAYSTIP
                        | TTS_NOPREFIX,
                ),
                0,
                0,
                0,
                0,
                Some(self.pane),
                None,
                None,
                None,
            ) else {
                return;
            };
            send(tip, TTM_SETMAXTIPWIDTH, 0, self.px(320.0) as isize);
            let add = |flags: u32, id: usize| {
                let info = TTTOOLINFOW {
                    cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TOOLTIP_FLAGS(flags),
                    hwnd: self.pane,
                    uId: id,
                    lpszText: windows::core::PWSTR(-1isize as *mut u16), // LPSTR_TEXTCALLBACKW
                    ..Default::default()
                };
                send(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize);
            };
            add(
                TTF_IDISHWND | TTF_SUBCLASS,
                self.button(ID_VIEW_FOLDER).0 as usize,
            );
            let viewed = self.button(ID_SHOW_CURRENT);
            add(TTF_IDISHWND | TTF_SUBCLASS, viewed.0 as usize);
            let nav: Vec<(isize, &'static str)> = [
                (ID_BACK, "Back (Alt+Left)"),
                (ID_FORWARD, "Forward (Alt+Right)"),
                (ID_UP, "Up (Alt+Up)"),
            ]
            .into_iter()
            .map(|(id, words)| (self.button(id).0 as isize, words))
            .collect();
            for (button, _) in &nav {
                add(TTF_IDISHWND | TTF_SUBCLASS, *button as usize);
            }
            add(TTF_SUBCLASS, TIP_CLOSE_VIEWING);
            for id in TIP_CHECKED {
                add(TTF_SUBCLASS, id);
            }
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.tip = tip.0 as isize;
                s.viewed_button = viewed.0 as isize;
                s.nav_tips = nav;
            });
        }
    }

    fn button(&self, id: usize) -> HWND {
        self.buttons
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, h)| *h)
            .unwrap_or_default()
    }

    /// The columns after the name: those chosen that fit beside it.
    fn columns(&mut self, width: i32) {
        let (chosen, now) =
            SHARED.with(|s| (s.borrow().chosen.clone(), s.borrow().columns.clone()));
        // The name keeps at least this much, more with larger pictures and the indent that goes by them, and the columns
        // chosen first stay longest.
        let pictures = SHARED.with(|s| s.borrow().list_points) - 16.0;
        let room = width - self.px(170.0 + 3.0 * f64::from(pictures.max(0.0))) - self.px(20.0);
        // Up to the first that doesn't fit: a narrower one after it took its place (Armin: Size without the date, at 439
        // points, and the date without Size at 520).
        let fits = fit(&chosen, room, |c| self.px(c.width()));
        if fits == now
            && !SHARED.with(|s| s.borrow().columns_changed)
            && send(self.header, 0x1200, 0, 0) > 0
        {
            return; // HDM_GETITEMCOUNT
        }
        // Name first, then those.
        while send(self.list, LVM_DELETECOLUMN, 0, 0) != 0 {}
        let mut all = vec![("Name", 0)];
        all.extend(
            fits.iter()
                .map(|c| (c.title(), if *c == Column::Size { LVCFMT_RIGHT } else { 0 })),
        );
        for (i, (name, fmt)) in all.into_iter().enumerate() {
            let mut text = wide(name);
            let column = LVCOLUMNW {
                mask: windows::Win32::UI::Controls::LVCOLUMNW_MASK(
                    LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
                ),
                fmt: windows::Win32::UI::Controls::LVCOLUMNW_FORMAT(fmt),
                cx: 100,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            send(
                self.list,
                LVM_INSERTCOLUMNW,
                i,
                &column as *const _ as isize,
            );
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.columns = fits;
            s.columns_changed = false;
        });
        self.sort = None; // the arrows go on the new headers
        self.widths(width);
    }

    fn widths(&self, width: i32) {
        let columns = SHARED.with(|s| s.borrow().columns.clone());
        let others: i32 = columns.iter().map(|c| self.px(c.width())).sum();
        let name = (width - others - self.px(20.0)).max(self.px(120.0));
        send(self.list, LVM_SETCOLUMNWIDTH, 0, name as isize);
        for (i, c) in columns.iter().enumerate() {
            send(
                self.list,
                LVM_SETCOLUMNWIDTH,
                i + 1,
                self.px(c.width()) as isize,
            );
        }
    }

    /// Fonts and sizes for another display scale.
    fn rescale(&mut self, scale: f64) {
        if (scale - self.scale).abs() < 0.001 {
            return;
        }
        let ratio = if self.scale > 0.0 {
            scale / self.scale
        } else {
            1.0
        };
        self.scale = scale;
        let font = |face: &str, points: f64, weight: i32| {
            let mut lf = LOGFONTW {
                lfHeight: -((points * 96.0 / 72.0 * scale).round() as i32),
                lfWeight: weight,
                lfQuality: CLEARTYPE_QUALITY,
                ..Default::default()
            };
            for (dst, src) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                *dst = src;
            }
            // SAFETY: a font from a filled-in description.
            unsafe { CreateFontIndirectW(&lf) }
        };
        let old = [
            self.font,
            self.icon_font,
            self.small_icon_font,
            self.title_font,
        ];
        // Explorer's own: Segoe UI at 9 points, and the icon font for its buttons.
        self.font = font("Segoe UI", 9.0, FW_NORMAL.0 as i32);
        self.title_font = font("Segoe UI", 9.0, FW_SEMIBOLD.0 as i32);
        // Windows 10 has no Segoe Fluent Icons: there the older icon font, which has the same letters for these, as the
        // toolbar does. Asked for one that isn't there, GDI took another font and the buttons showed boxes.
        let icons = match crate::toolbar_native::has_font("Segoe Fluent Icons") {
            true => "Segoe Fluent Icons",
            false => "Segoe MDL2 Assets",
        };
        self.icon_font = font(icons, 10.0, FW_NORMAL.0 as i32);
        self.small_icon_font = font(icons, 6.5, FW_NORMAL.0 as i32);
        let f = self.font.0 as usize;
        for h in [
            self.list,
            self.filter,
            self.address,
            self.header,
            self.tree.hwnd,
        ] {
            send(h, WM_SETFONT, f, 1);
        }
        send(self.tree.hwnd, TVM_SETITEMHEIGHT, self.px(24.0) as usize, 0);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.font = self.font.0 as isize;
            s.icon_font = self.icon_font.0 as isize;
            s.small_icon_font = self.small_icon_font.0 as isize;
            s.title_font = self.title_font.0 as isize;
            s.scale = scale;
        });
        for f in old.into_iter().filter(|f| !f.is_invalid()) {
            // SAFETY: fonts the controls used before, which nothing uses any more.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
        }
        self.tree_width = (f64::from(self.tree_width) * ratio).round() as i32;
        self.drop_cells();
        self.layout_key = None;
    }

    fn px(&self, points: f64) -> i32 {
        (points * self.scale).round() as i32
    }

    fn place(h: HWND, x: i32, y: i32, w: i32, height: i32) {
        // SAFETY: moving one of our own windows.
        unsafe {
            let _ = set_window_pos(
                h,
                None,
                x,
                y,
                w.max(0),
                height.max(0),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
            );
        }
    }

    /// `current`: whether there's Go to Viewed, which leads to what's in the viewer.
    fn layout(&mut self, rect: (i32, i32, i32, i32), types_on: bool, current: bool, sidebar: bool) {
        let viewing = SHARED.with(|s| s.borrow().viewing_row.is_some());
        let checked_row = SHARED.with(|s| s.borrow().checked_pinned.is_some());
        // The bar for checked files: 0 none, 1 with Move and Copy, 2 without (no folder is listed).
        let bar = SHARED.with(|s| match &s.borrow().checked_bar {
            None => 0u8,
            Some(b) if b.here => 1,
            Some(_) => 2,
        });
        let key = (
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            self.tree_width,
            types_on,
            i32::from(current),
            (sidebar, viewing, bar, checked_row),
        );
        if self.layout_key == Some(key) {
            return;
        }
        self.layout_key = Some(key);
        self.field_aside();
        let (x, y, w, h) = rect;
        Self::place(self.pane, x, y, w, h);
        let pad = self.px(8.0);
        let gap = self.px(2.0);
        let button = self.px(32.0);
        let edge = self.px(6.0);
        let right = w - edge - pad;
        // The bar's first line: Back, Forward, Up, the folder, View folder.
        for (i, id) in [ID_BACK, ID_FORWARD, ID_UP].into_iter().enumerate() {
            Self::place(
                self.button(id),
                pad + i as i32 * (button + gap),
                pad,
                button,
                button,
            );
        }
        let title_x = pad + 3 * (button + gap) + self.px(6.0);
        let title = RECT {
            left: title_x,
            top: pad,
            right,
            bottom: pad + button,
        };
        // Its second line: the filter, the button with the eye, View folder, the types and the two views. The eye and View
        // folder get a line of their own when the filter would be too narrow beside them, as far as the pane's width says:
        // what the eye names changes with each photo, and the bar's height mustn't.
        let line = pad + button + self.px(6.0);
        let field_h = self.px(30.0);
        let as_grid_x = right - button;
        let as_list_x = as_grid_x - button - gap;
        Self::place(self.button(ID_AS_GRID), as_grid_x, line, button, field_h);
        Self::place(self.button(ID_AS_LIST), as_list_x, line, button, field_h);
        let types_w = if types_on { self.px(112.0) } else { button };
        let types_x = as_list_x - self.px(8.0) - types_w;
        Self::place(self.button(ID_TYPES), types_x, line, types_w, field_h);
        let view_w = self.view_w.max(self.px(108.0));
        // Whether the two have a line of their own goes by the width alone, never by what View says: "View 2 Folders" put
        // them on their own line and the list two rows down, under the next click (Armin). As on the Mac, by how wide
        // "View 12 Folders" is, which is what it says, or more than it says, for nearly everybody.
        let usual_w = self.text_width("View 12 Folders") + self.px(44.0);
        // Go to Viewed's words, beside its eye, are never cut; the bar's lines don't depend on whether it's there.
        let words_w = self.text_width(AppCore::GO_TO_VIEWED) + self.px(40.0);
        let least_filter = self.px(140.0);
        let own_line =
            types_x - self.px(8.0) - pad - usual_w - words_w - self.px(12.0) < least_filter;
        // Only where the two can't stand side by side on their line is it the eye alone, with the name in its tooltip (the
        // owner, 2026-12-30: "it could just become the eye in a narrow pane").
        let eye_alone = own_line && right - pad < words_w + self.px(6.0) + usual_w;
        let current_w = match (current, eye_alone) {
            (false, _) => 0,
            (true, false) => words_w,
            (true, true) => field_h,
        };
        let label = current.then(|| match eye_alone {
            false => AppCore::GO_TO_VIEWED.to_string(),
            true => String::new(),
        });
        if SHARED.with(|s| s.borrow().current_label != label) {
            SHARED.with(|s| s.borrow_mut().current_label = label);
            // SAFETY: repaint our own button.
            unsafe {
                let _ = InvalidateRect(Some(self.button(ID_SHOW_CURRENT)), None, true);
            }
        }
        let (view_y, view_right) = if own_line {
            (line + field_h + self.px(6.0), right)
        } else {
            (line, types_x - self.px(8.0))
        };
        let view_x = view_right - view_w;
        Self::place(self.button(ID_VIEW_FOLDER), view_x, view_y, view_w, field_h);
        // Go to Viewed, beside View folder.
        let current_x = view_x - self.px(6.0) - current_w;
        let current = self.button(ID_SHOW_CURRENT);
        Self::place(current, current_x, view_y, current_w, field_h);
        // SAFETY: showing or hiding our own button.
        unsafe {
            let _ = show_window(
                current,
                if current_w > 0 {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_HIDE
                },
            );
        }
        let field_right = match (own_line, current_w > 0) {
            (true, _) => types_x,
            (false, true) => current_x,
            (false, false) => view_x,
        } - self.px(8.0);
        let field = RECT {
            left: pad,
            top: line,
            right: field_right,
            bottom: line + field_h,
        };
        let inner = self.px(10.0);
        let text_h = self.px(18.0);
        Self::place(
            self.filter,
            field.left + inner,
            line + (field_h - text_h) / 2,
            field.right - field.left - 2 * inner,
            text_h,
        );
        // The rows, the tree beside them, and the line at the bottom.
        let top = view_y.max(line) + field_h + self.px(8.0);
        let foot_h = self.px(26.0);
        let foot = RECT {
            left: 0,
            top: h - foot_h,
            right: w - edge,
            bottom: h,
        };
        // The size slider at the right, as Photos and Paint have theirs, with room at its ends for the knob.
        let slider_w = self.px(96.0);
        let knob = self.px(9.0);
        let slider = RECT {
            left: foot.right - pad - knob - slider_w,
            top: foot.top,
            right: foot.right - pad - knob,
            bottom: foot.bottom,
        };
        let count_right = slider.left - knob - self.px(8.0);
        let body = foot.top - top - 1;
        let least_tree = self.px(110.0);
        let least_list = self.px(190.0);
        let split_zone = self.px(6.0);
        // The line between them counts too, or the tree's width below has no room to be in.
        // The sidebar can be hidden, as in Finder (View ▸ Show Sidebar).
        let has_tree = sidebar && w - edge >= least_tree + split_zone + least_list;
        let (list_x, split) = if has_tree {
            self.tree_width = self
                .tree_width
                .clamp(least_tree, w - edge - split_zone - least_list);
            // What's viewed together: a row above the part that scrolls, always in sight while it's there (the owner,
            // 2026-12-30: scrolled down, he never saw it come). The tree is below it.
            // And Checked below it, while something is checked: one block of pinned rows (JD, 2026-12-31).
            let strip = (i32::from(viewing) + i32::from(checked_row)) * self.px(34.0);
            Self::place(
                self.tree.hwnd,
                0,
                top + 1 + strip,
                self.tree_width,
                body - strip,
            );
            (
                self.tree_width + split_zone,
                Some((self.tree_width, self.tree_width + split_zone)),
            )
        } else {
            (0, None)
        };
        // SAFETY: showing or hiding our own control.
        unsafe {
            let _ = show_window(
                self.tree.hwnd,
                if has_tree { SW_SHOWNOACTIVATE } else { SW_HIDE },
            );
        }
        let viewing_rects = (has_tree && viewing).then(|| {
            let strip = RECT {
                left: 0,
                top: top + 1,
                right: self.tree_width,
                bottom: top + 1 + self.px(34.0),
            };
            let x = RECT {
                left: strip.right - self.px(26.0),
                right: strip.right - self.px(6.0),
                ..strip
            };
            (strip, x)
        });
        let checked_rects = (has_tree && checked_row).then(|| {
            let top = top + 1 + if viewing { self.px(34.0) } else { 0 };
            let strip = RECT {
                left: 0,
                top,
                right: self.tree_width,
                bottom: top + self.px(34.0),
            };
            let x = RECT {
                left: strip.right - self.px(26.0),
                right: strip.right - self.px(6.0),
                ..strip
            };
            (strip, x)
        });
        let list_w = w - edge - list_x;
        // The bar for checked files, under the list and above the count (task #396). The list gives up its bottom: the rows
        // at the top stay where they are when it comes or goes.
        let checked =
            (bar != 0).then(|| self.checked_layout(list_x, w - edge, foot.top - 1, bar == 1));
        let bar_h = checked.map_or(0, |c| c.strip.bottom - c.strip.top);
        Self::place(self.list, list_x, top + 1, list_w, body - bar_h);
        self.columns(list_w);
        self.widths(list_w);
        self.columns_in_grid = 0;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.geometry = Geometry {
                title,
                field,
                content_top: top,
                foot,
                split,
                edge: (w - edge, w),
                slider,
                count_right,
                viewing: viewing_rects,
                checked_pinned: checked_rects,
                checked,
            };
            s.pane_width = w;
            if s.tip != 0 {
                const TTM_NEWTOOLRECTW: u32 = 0x0400 + 52;
                let info = windows::Win32::UI::Controls::TTTOOLINFOW {
                    cbSize: std::mem::size_of::<windows::Win32::UI::Controls::TTTOOLINFOW>() as u32,
                    hwnd: self.pane,
                    uId: TIP_CLOSE_VIEWING,
                    rect: viewing_rects.map_or(RECT::default(), |(_, x)| x),
                    ..Default::default()
                };
                let tip = hwnd(s.tip);
                drop(s);
                send(tip, TTM_NEWTOOLRECTW, 0, &info as *const _ as isize);
                // The bar's buttons, where they are now, or nowhere.
                let rects = checked.map_or([RECT::default(); 4], |c| {
                    let [m, cp] = c.put.unwrap_or_default();
                    [m, cp, c.trash, c.x]
                });
                for (id, rect) in TIP_CHECKED.into_iter().zip(rects) {
                    let info = windows::Win32::UI::Controls::TTTOOLINFOW {
                        cbSize: std::mem::size_of::<windows::Win32::UI::Controls::TTTOOLINFOW>()
                            as u32,
                        hwnd: self.pane,
                        uId: id,
                        rect,
                        ..Default::default()
                    };
                    send(tip, TTM_NEWTOOLRECTW, 0, &info as *const _ as isize);
                }
            }
        });
        // SAFETY: repaint our own window.
        unsafe {
            // Everything, the controls that moved included: nothing of where they were stays behind.
            free_to_call("RedrawWindow");
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                Some(self.pane),
                None,
                None,
                windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                    | windows::Win32::Graphics::Gdi::RDW_ERASE
                    | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
            );
        }
    }

    fn theme(&mut self, dark: bool) {
        // A plain read of the system's settings, asked each turn so a theme switched while Blaze runs is followed.
        let contrast = crate::toolbar_native::high_contrast();
        if self.dark == Some((dark, contrast)) {
            return;
        }
        self.dark = Some((dark, contrast));
        let c = colors(dark);
        let theme = |h: HWND, name: PCWSTR| {
            crate::darkmode::allow_for_window(h.0 as isize);
            // SAFETY: a theme name for one of our own controls.
            unsafe {
                let _ = SetWindowTheme(h, name, PCWSTR::null());
            }
        };
        // Explorer's own list is drawn with the ItemsView classes, whose selection is grey in the dark and light blue
        // in the light; the plain Explorer theme outlines it in blue. Its navigation pane is a tree with Explorer's.
        if dark {
            // Explorer's dark theme, as the tree has: its scroll bars are dark. Under DarkMode_ItemsView, whose grey
            // selection is Windows 11's, the list's scroll bars stayed light whatever else was tried.
            theme(self.list, w!("DarkMode_Explorer"));
            theme(self.header, w!("DarkMode_ItemsView"));
            theme(self.tree.hwnd, w!("DarkMode_Explorer"));
            theme(self.filter, w!("DarkMode_CFD"));
            theme(self.address, w!("DarkMode_CFD"));
        } else {
            theme(self.list, w!("ItemsView"));
            theme(self.header, w!("ItemsView"));
            theme(self.tree.hwnd, w!("Explorer"));
            theme(self.filter, w!("CFD"));
            theme(self.address, w!("CFD"));
        }
        send(self.list, LVM_SETBKCOLOR, 0, rgb(c.back).0 as isize);
        send(self.list, LVM_SETTEXTBKCOLOR, 0, rgb(c.back).0 as isize);
        send(self.list, LVM_SETTEXTCOLOR, 0, rgb(c.text).0 as isize);
        send(self.tree.hwnd, TVM_SETBKCOLOR, 0, rgb(c.back).0 as isize);
        send(self.tree.hwnd, TVM_SETTEXTCOLOR, 0, rgb(c.text).0 as isize);
        // In a high-contrast theme the tree and the list's heading are the system's own, in the theme's colours, as the
        // toolbar is (Rowan, for 0.12): Explorer's and ItemsView's styles drew the tree's arrows in the theme's text on
        // our white (1.0 to 1, Armin) and the sorted column's name pale on light blue (1.5 to 1). The rest of Browse
        // follows a contrast theme later (task #424).
        if let Some(hc) = contrast {
            // SAFETY: back to the system's own style, for two of our own controls.
            unsafe {
                let _ = SetWindowTheme(self.tree.hwnd, PCWSTR::null(), PCWSTR::null());
                let _ = SetWindowTheme(self.header, PCWSTR::null(), PCWSTR::null());
            }
            send(self.tree.hwnd, TVM_SETBKCOLOR, 0, rgb(hc.window).0 as isize);
            send(self.tree.hwnd, TVM_SETTEXTCOLOR, 0, rgb(hc.text).0 as isize);
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.dark = dark;
            s.contrast_text = contrast.map(|hc| hc.text);
            // SAFETY: brushes for painting, and the ones they replace, which nothing holds any more.
            unsafe {
                for old in [s.back_brush, s.field_brush] {
                    if old != 0 {
                        let _ = DeleteObject(HGDIOBJ(old as *mut core::ffi::c_void));
                    }
                }
                s.back_brush = CreateSolidBrush(rgb(c.back)).0 as isize;
                s.field_brush = CreateSolidBrush(rgb(c.field)).0 as isize;
            }
        });
        self.drop_cells(); // the icons were drawn for the other background
                           // SAFETY: repaint our own windows.
        unsafe {
            let _ = InvalidateRect(Some(self.pane), None, true);
            for h in [self.list, self.header, self.filter, self.tree.hwnd] {
                let _ = InvalidateRect(Some(h), None, true);
            }
            for (_, b) in &self.buttons {
                let _ = InvalidateRect(Some(*b), None, true);
            }
        }
    }

    /// Let go of the cells, after the list has: it shares them and never destroys them itself.
    fn drop_cells(&mut self) {
        send(self.list, LVM_SETIMAGELIST, LVSIL_NORMAL, 0);
        send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL, self.small_icons);
        self.cells = None;
        self.images = None;
    }

    /// The list or the grid, as the core says, and how large each draws its pictures, in points.
    fn view(&mut self, grid: bool, grid_points: f32, list_points: f32) {
        let (grid_range, list_range) = (sizes(Layout::Grid), sizes(Layout::List));
        let grid_edge = self.px(f64::from(grid_points.clamp(grid_range.0, grid_range.1)));
        // At its smallest the list has the system's own small icons, crisp at every scale, as Explorer's details do.
        let list_points = list_points.clamp(list_range.0, list_range.1);
        let list_edge = if list_points < list_range.0 + 0.5 {
            0
        } else {
            self.px(f64::from(list_points))
        };
        let (size, range) = if grid {
            (grid_points, grid_range)
        } else {
            (list_points, list_range)
        };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.geometry.slider.right > s.geometry.slider.left
                && ((s.size - size).abs() >= 0.5 || s.size_range != range)
            {
                // SAFETY: repaint part of our own window.
                unsafe {
                    let _ = InvalidateRect(Some(self.pane), Some(&s.geometry.foot), true);
                }
            }
            if !matches!(s.resize, Some(Resize::Slider)) {
                s.size = size.round(); // while the knob is held, it stays where the pointer has it
            }
            s.size_range = range;
            if (s.list_points - list_points).abs() >= 0.5 {
                s.list_points = list_points;
                s.columns_changed = true; // the name's room changed with the pictures
            }
        });
        let key = (grid, grid_edge, list_edge);
        if self.images == Some(key) && (self.cells.is_some() || !grid && list_edge == 0) {
            return;
        }
        // Taller or shorter rows: the field goes to its row's new place (Armin: it stayed over another file's name).
        self.field_aside();
        let was = self.images.map(|k| k.0);
        let edge = if grid { grid_edge } else { list_edge };
        // The list lets go of the old cells before they go.
        send(self.list, LVM_SETIMAGELIST, LVSIL_NORMAL, 0);
        send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL, self.small_icons);
        self.cells = (edge > 0).then(|| grid::Cells::new(edge, !grid));
        self.images = Some(key);
        self.grid = Some(grid);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.grid = grid;
            s.list_cells = !grid && edge > 0;
            s.rows.iter_mut().for_each(|r| r.cell = None);
        });
        let cells = self.cells.as_ref().map_or(0, |c| c.handle().0);
        if grid {
            send(self.list, LVM_SETIMAGELIST, LVSIL_NORMAL, cells);
            let (cx, cy) = (edge + self.px(20.0), edge + self.px(44.0));
            send(
                self.list,
                LVM_SETICONSPACING,
                0,
                ((cy as isize) << 16) | cx as isize,
            );
            if was != Some(true) {
                send(self.list, LVM_SETVIEW, LV_VIEW_ICON, 0);
            }
        } else {
            if cells != 0 {
                // Rows as tall as their pictures; the indent of a folder's rows goes by them too.
                send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL, cells);
            }
            if was != Some(false) {
                send(self.list, LVM_SETVIEW, LV_VIEW_DETAILS, 0);
            }
        }
        self.columns_in_grid = 0;
        self.in_view = None;
        self.marks = None;
        self.focus = None; // chosen again below, which brings it into sight in the new arrangement
                           // SAFETY: repaint our own control, and the two buttons that say which view it is.
        unsafe {
            let _ = InvalidateRect(Some(self.list), None, true);
            if was != Some(grid) {
                for id in [ID_AS_LIST, ID_AS_GRID] {
                    let _ = InvalidateRect(Some(self.button(id)), None, true);
                }
            }
        }
    }

    /// Bring the pane up to date with the core. Cheap when nothing changed. `top` is the window's chrome above the
    /// picture, and `width` the pane's, in pixels.
    /// The sidebar's width, in points, and the columns beside the name, by their names, as somebody left them (kept in
    /// the settings). `None`: the usual ones. A name this version doesn't know is passed over.
    pub fn kept(&mut self, sidebar: Option<f32>, columns: Option<&[String]>) {
        if let Some(points) = sidebar.filter(|w| w.is_finite() && *w > 0.0) {
            self.tree_width = self.px(f64::from(points));
            self.layout_key = None;
        }
        if let Some(ids) = columns {
            let chosen: Vec<Column> = ids.iter().filter_map(|id| Column::of(id)).collect();
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.chosen = chosen;
                s.columns_changed = true;
            });
        }
    }

    pub fn sync(&mut self, core: &mut AppCore, size: (u32, u32), top: u32, width: u32, scale: f64) {
        let on = core.browse_on_screen();
        if on != self.shown {
            self.shown = on;
            // Hidden, the pane keeps no keyboard: not in the filter, the address field or a name's field. A name's field ends
            // as Esc ends it, since Browse is put away already and takes no name now. Left there, the field took the keys
            // away from the photo, invisibly, and a refused name opened it again.
            // SAFETY: which window has the keyboard, and our own controls' fields ended.
            let inside = unsafe {
                let focus = GetFocus();
                !focus.is_invalid()
                    && windows::Win32::UI::WindowsAndMessaging::IsChild(self.pane, focus).as_bool()
            };
            if !on && SHARED.with(|s| s.borrow_mut().renaming.take()).is_some() {
                send(self.list, LVM_CANCELEDITLABEL, 0, 0);
                send(self.tree.hwnd, TVM_ENDEDITLABELNOW, 1, 0);
            }
            if !on && inside {
                self.give_back_focus();
            }
            // SAFETY: showing or hiding our own window, without taking the activation.
            unsafe {
                let _ = show_window(self.pane, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
        if !on {
            return;
        }
        // While a key is held the core tells the rest nothing new: only the mark and the selection move, cheaply, every
        // frame. Nothing is asked of the core that it would have to build.
        if core.held_nav().is_some() {
            self.follow(core.browse_follow());
            return;
        }
        self.rescale(scale);
        if let Some(w) = SHARED.with(|s| s.borrow_mut().tree_width.take()) {
            self.tree_width = w;
        }
        let view = core.browse_view();
        let types_on = self.types(&view);
        let viewing = core.browse_viewing();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.viewing_says = viewing.as_ref().filter(|v| v.here).map(|v| v.says.clone());
            s.viewing_from = viewing.as_ref().and_then(|v| v.from.clone());
            let row = viewing.as_ref().map(|v| (v.name.clone(), v.here));
            if s.viewing_row != row {
                s.viewing_row = row;
                let g = s.geometry.viewing;
                drop(s);
                if let Some((strip, _)) = g {
                    // SAFETY: repaint part of our own window.
                    unsafe {
                        let _ = InvalidateRect(Some(self.pane), Some(&strip), false);
                    }
                }
            }
        });
        // The pinned Checked row: laid out again when it comes or goes, drawn again when its count or its mark changes.
        let checked = core.browse_checked();
        let row = (checked.count > 0).then_some((checked.count, checked.here));
        let (came, strip) = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let was = std::mem::replace(&mut s.checked_pinned, row);
            (
                was.is_some() != row.is_some(),
                (was != row).then_some(s.geometry.checked_pinned).flatten(),
            )
        });
        if came {
            self.layout_key = None;
        } else if let Some((strip, _)) = strip {
            // SAFETY: repaint part of our own window.
            unsafe {
                let _ = InvalidateRect(Some(self.pane), Some(&strip), false);
            }
        }
        // The bar for checked files (task #396): drawn again when what it says changes; laid out again when it comes, goes,
        // or gets or loses Move and Copy (the layout's key says so).
        let bar = core.browse_checked_bar();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.checked_bar != bar {
                s.checked_bar = bar;
                let strip = s.geometry.checked.map(|c| c.strip);
                drop(s);
                if let Some(strip) = strip {
                    // SAFETY: repaint part of our own window.
                    unsafe {
                        let _ = InvalidateRect(Some(self.pane), Some(&strip), false);
                    }
                }
            }
        });
        // Browse's key, as the filter has to know it while it has the keyboard, and Quit's with Ctrl.
        let chords = core.keymap.bindings_for(blaze_app_core::Action::Browse);
        let quits: Vec<blaze_app_core::KeyChord> = core
            .keymap
            .bindings_for(blaze_app_core::Action::Quit)
            .iter()
            .filter(|c| c.ctrl || c.alt || c.logo)
            .cloned()
            .collect();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.browse_chords != chords {
                s.browse_chords = chords.to_vec();
            }
            if s.quit_chords != quits {
                s.quit_chords = quits;
            }
        });
        // Go to Viewed, which leads to what's in the viewer: there only while that isn't among the rows. Its tooltip names
        // it; its words never change (the owner, 2026-12-30).
        let viewed_tip = core.browse_viewed_tip();
        let current = viewed_tip.is_some();
        let opens_tip = core.browse_opens_tip();
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.viewed_tip != viewed_tip {
                s.viewed_tip = viewed_tip;
            }
            if s.opens_tip != opens_tip {
                s.opens_tip = opens_tip;
            }
        });
        if SHARED.with(|s| s.borrow().columns_changed) {
            self.layout_key = None;
        }
        let height = size.1 as i32 - top as i32;
        // The list moving or changing size ends its field for a name: the field is set aside and comes back on its row
        // (`field_aside`), so the pane follows the window and its edges at once (Armin: they stayed put until the field
        // closed). The sidebar's own field still waits for the layout until it's closed.
        if !SHARED.with(|s| matches!(s.borrow().renaming, Some(Renaming::Tree { .. }))) {
            self.layout(
                (0, top as i32, (width as i32).min(size.0 as i32), height),
                types_on,
                current,
                core.browse_sidebar(),
            );
        }
        if SHARED.with(|s| std::mem::take(&mut s.borrow_mut().keep_split)) {
            push(Event::KeepWidths {
                pane: None,
                sidebar: Some((f64::from(self.tree_width) / self.scale.max(0.1)) as f32),
            });
        }
        self.theme(core.hud_dark);
        let grid = view.layout == Layout::Grid;
        self.view(grid, view.grid_size, view.list_size);
        // When the tree begins at a drive, it hangs under that drive in This PC, as in File Explorer (JD). It isn't made to
        // begin there: with every folder above listed, a path through a big folder (a Temp with 7,000 folders) made the
        // sidebar 7,600 rows, drawn anew in up to a second each time another folder was read, and typed letters were
        // late or lost. That waits for a sidebar that doesn't draw every row again.
        self.tree.sync(core, &view.folder);
        self.sync_address(core, &view);
        SHARED.with(|s| s.borrow_mut().pins = core.browse_pins().to_vec());
        // The rows told to the list again (in `rows`, below) may end a name's field there: what was typed is kept first, and
        // it opens again with its file after `rows_in_view`.
        let kept = self.field_kept(view.version);
        // With fewer rows, or its file on another row, the field ends now, without a name, before the list hears of the
        // rows, and opens again after: the list ended it by itself on a row that had gone, or kept it and stayed scrolled
        // past its start, drawing nothing (Armin, 2026-12-30). Not drawn meanwhile, so it doesn't flicker.
        let hidden = kept.as_ref().is_some_and(|k| {
            let Renaming::Row { at, what, .. } = &k.what else {
                return false;
            };
            let fewer = view.rows < SHARED.with(|s| s.borrow().rows.len());
            fewer || core.browse_row_of(what).map(|now| now.row) != Some(at.row)
        });
        // Drawn again however the sync ends, a caught panic included.
        let _drawn = hidden.then(|| NotDrawn::on(self.list));
        if hidden {
            // SAFETY: the keyboard to our own list, which ends its field; with no row set, its name goes nowhere.
            unsafe { set_focus(self.list) };
        }
        if self.version != Some(view.version) {
            self.version = Some(view.version);
            // Whether it stands at its very top, before the rows change.
            let was_at_top = send(self.list, LVM_GETTOPINDEX, 0, 0) <= 0;
            self.rows(core, view.rows, view.version);
            self.focus = None;
            self.in_view = None;
            self.marks = None;
            // Asked first: after a sort the core finds the old top row in the new order, and that kept its place
            // (Armin). Only once the rows are in their new order.
            let clicked = !view.pending
                && SHARED.with(|s| std::mem::take(&mut s.borrow_mut().sorted_by_click));
            let stays_at_top = was_at_top
                && self.top_after_click.as_ref().is_some_and(|(at, folder)| {
                    at.elapsed() < std::time::Duration::from_secs(10) && *folder == view.folder
                });
            if clicked {
                // Sorted by a click on a heading: the selected row in sight, as Explorer keeps it, or the top.
                self.top_after_click = None;
                match view.focus.filter(|_| view.selected > 0) {
                    Some(row) => {
                        send(self.list, LVM_ENSUREVISIBLE, row, 0);
                    }
                    None => {
                        self.scroll_to_top(0);
                        self.top_after_click =
                            Some((std::time::Instant::now(), view.folder.clone()));
                    }
                }
            } else if stays_at_top {
                // The rows moved as folders' sizes came in, and nobody has scrolled: the top stays in sight.
                self.scroll_to_top(0);
            } else if let Some(top) = view.top {
                self.top_after_click = None;
                self.scroll_to_top(top);
                self.top_in_rows(view.rows);
            }
        }
        self.grid_columns(core, grid);
        if !view.has_keys && self.filter_has_focus() {
            self.give_back_focus(); // somebody clicked the picture: the keys are the viewer's
        }
        // While a field for a name is open, the selection and the focus the list is told of wait: changing either
        // ends the control's field. They're brought up to date once it closes.
        let renaming = SHARED.with(|s| s.borrow().renaming.is_some());
        // A name's field had the real keyboard, and the list was told it lost it: once the field has closed, it's told
        // again, or its selection stayed grey (Armin).
        let again = SHARED.with(|s| std::mem::take(&mut s.borrow_mut().tell_keys_again));
        if (std::mem::replace(&mut self.was_renaming, renaming) || again) && !renaming {
            self.has_keys = None;
        }
        if !renaming && self.has_keys != Some(view.has_keys) {
            self.has_keys = Some(view.has_keys);
            SHARED.with(|s| s.borrow_mut().told_keys = Some(view.has_keys));
            // The list draws its selection in the accent while it has the focus, and in grey without. It's told so,
            // and never given the keyboard: the keys stay with the main window and go to the core.
            SHARED.with(|s| s.borrow_mut().pretending = true);
            send(
                self.list,
                if view.has_keys {
                    WM_SETFOCUS
                } else {
                    WM_KILLFOCUS
                },
                0,
                0,
            );
            SHARED.with(|s| s.borrow_mut().pretending = false);
        }
        // Checking a photo changes no selection, and the right-click offers Select Checked Files from then on; and Check
        // or Uncheck for the selected files.
        let check_picked = match view.selected > 1 {
            true => core.browse_check_count(),
            false => (0, false),
        };
        let check_hint = crate::menu::check_hint(&core.keymap);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.checked = view.checked > 0;
            s.check_picked = check_picked;
            s.check_hint = check_hint;
        });
        let selection = (view.version, view.selection, view.focus);
        if !renaming && self.selection != Some(selection) {
            self.select(core, &view, self.focus != view.focus);
            self.selection = Some(selection);
        }
        if self.sort != Some(view.sort) {
            self.sort = Some(view.sort);
            self.arrows(view.sort);
        }
        let heading = (view.folder.clone(), view.title.clone());
        if self.folder.as_ref() != Some(&heading) {
            let text = browse_pane::heading_text(&view);
            SHARED.with(|s| s.borrow_mut().title = wide(&text));
            self.folder = Some(heading);
            self.repaint_pane();
        }
        let label = if view.opens.is_empty() {
            "View Folder".to_string()
        } else {
            view.opens.clone()
        };
        if SHARED.with(|s| s.borrow().view_label != label) {
            let w = self.text_width(&label);
            SHARED.with(|s| s.borrow_mut().view_label = label);
            // Room for what it says, as far as the bar has it: a long name is cut off with an ellipsis.
            // Never narrower than "View 12 Folders": Go to Viewed, beside it, moved when the selection or the filter
            // changed what it says, and somebody clicked the wrong one (Fabio).
            let least = self.text_width("View 12 Folders") + self.px(44.0);
            let view_w = (w + self.px(44.0)).clamp(least.max(self.px(108.0)), self.px(240.0));
            if view_w != self.view_w {
                self.view_w = view_w;
                self.layout_key = None;
            }
            // SAFETY: repaint our own button.
            unsafe {
                let _ = InvalidateRect(Some(self.button(ID_VIEW_FOLDER)), None, true);
            }
        }
        let can = [
            view.can_go_back,
            view.can_go_forward,
            view.can_go_up,
            view.can_view,
        ];
        if can != self.can {
            self.can = can;
            for (id, on) in [ID_BACK, ID_FORWARD, ID_UP, ID_VIEW_FOLDER]
                .into_iter()
                .zip(can)
            {
                // SAFETY: our own buttons.
                unsafe {
                    let _ = EnableWindow(self.button(id), on);
                }
            }
        }
        if !self.filter_has_focus() && self.filter_text() != view.filter {
            SHARED.with(|s| s.borrow_mut().quiet = true);
            // SAFETY: text for our own control.
            unsafe {
                let _ = set_window_text(self.filter, PCWSTR(wide(&view.filter).as_ptr()));
            }
            SHARED.with(|s| s.borrow_mut().quiet = false);
        }
        self.words(&view);

        let refused = self.refused.take();
        let ended = SHARED.with(|s| s.borrow_mut().reopen.take());
        self.rows_in_view(core, view.version, view.rows, (view.checked, view.checks));
        self.field_follows(core, view.version, kept);
        self.field_follows(core, view.version, refused);
        match ended {
            Some(Kept {
                what: Renaming::Tree { path, what, .. },
                typed,
                ..
            }) => self.open_field(Renaming::Tree {
                path,
                what,
                text: typed,
                why: None,
            }),
            ended => self.field_follows(core, view.version, ended),
        }
        // Files dragged over the pane from another program: the core says what dropping them there would do.
        let question = SHARED.with(|s| {
            let s = s.borrow();
            let d = s.dropping.as_ref().filter(|d| !d.ours)?;
            let (folder, how) = (d.folder.clone()?, d.how?);
            let asked = s
                .put_answer
                .as_ref()
                .is_some_and(|a| a.folder == folder && a.how == how);
            (!asked).then(|| (d.files.clone(), folder, how))
        });
        if let Some((files, folder, how)) = question {
            let does = core.browse_put_does(&files, &folder, how);
            SHARED.with(|s| s.borrow_mut().put_answer = Some(drop::Answer { folder, how, does }));
        }
        SHARED.with(|s| s.borrow_mut().listed_folder = view.folder.clone());
        // Somebody wants to type a row's name: its field opens, once.
        if let Some(at) = core.browse_name_now() {
            if let Some(what) = core.browse_named(at) {
                self.rename_row(at, what);
            }
        }
        let follow = core.browse_follow();
        // The owner, 2026-12-29: while the photo has the keys, the list goes along to the photo's row, by as little as it
        // takes, whatever is selected. Without a row for it, nothing moves.
        if !view.has_keys && Some(follow.version) == self.version {
            if let Some(row) = follow
                .here
                .filter(|_| self.followed.is_none_or(|f| f.here != follow.here))
            {
                send(self.list, LVM_ENSUREVISIBLE, row, 0);
            }
        }
        self.followed = Some(follow);
    }

    /// How many pictures a line of the grid has, for Up and Down. Measured every turn, after the rows are in: a scroll
    /// bar that comes or goes with them changes the width there is.
    fn grid_columns(&mut self, core: &mut AppCore, grid: bool) {
        let columns = if grid {
            let mut r = RECT::default();
            // SAFETY: our own control's size, without its scroll bar.
            unsafe {
                let _ = GetClientRect(self.list, &mut r);
            }
            let edge = self.cells.as_ref().map_or(1, |c| c.edge());
            ((r.right - r.left) / (edge + self.px(20.0))).max(1) as usize
        } else {
            1
        };
        if columns != self.columns_in_grid {
            self.columns_in_grid = columns;
            self.in_view = None;
            core.browse_set_columns(columns);
        }
        if grid {
            let edge = self.cells.as_ref().map_or(1, |c| c.edge());
            let (w, h) = (edge + self.px(20.0), edge + self.px(44.0));
            let mut first = RECT {
                left: LVIR_BOUNDS,
                ..Default::default()
            };
            let mut origin = POINT::default();
            send(self.list, LVM_GETITEMRECT, 0, &mut first as *mut _ as isize);
            send(self.list, LVM_GETORIGIN, 0, &mut origin as *mut _ as isize);
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.grid_columns = columns;
                s.grid_cell = (first.left + origin.x, first.top + origin.y, w, h);
            });
        }
    }

    /// Open the field for a row, to rename its file or folder (task #360): when the core says somebody wants to type its
    /// name (F2, the menu, a new folder). The rows are shown by then: the core says so of the version it has, and the
    /// pane takes that one in the same turn, before.
    fn rename_row(&mut self, at: At, what: Named) {
        let (version, text, folder) = SHARED.with(|s| {
            let s = s.borrow();
            let r = s.rows.get(at.row);
            (
                s.version,
                r.map(|r| r.file_name.clone()),
                r.is_some_and(|r| r.folder),
            )
        });
        let Some(text) = text.filter(|_| version == at.version) else {
            return;
        };
        self.open_field(Renaming::Row {
            at,
            what,
            text,
            folder,
            why: None,
        });
    }

    /// Leave these places of the main window (physical pixels) uncovered: the overlay's tooltips and menus there are drawn
    /// in the main window, under the pane, and would be hidden by it. The pane's window region has holes for them.
    pub fn uncover(&mut self, places: &[(i32, i32, i32, i32)]) {
        use windows::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, SetWindowRgn, HRGN, RGN_DIFF,
        };
        let mut r = RECT::default();
        // SAFETY: our own window's place, in its parent's client area.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.pane, &mut r);
            let mut corner = POINT {
                x: r.left,
                y: r.top,
            };
            let root = hwnd(SHARED.with(|s| s.borrow().root));
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(root, &mut corner);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            r = RECT {
                left: corner.x,
                top: corner.y,
                right: corner.x + w,
                bottom: corner.y + h,
            };
        }
        // Only those over the pane, in its own pixels.
        let over: Vec<(i32, i32, i32, i32)> = places
            .iter()
            .filter(|p| p.0 < r.right && p.2 > r.left && p.1 < r.bottom && p.3 > r.top)
            .map(|p| (p.0 - r.left, p.1 - r.top, p.2 - r.left, p.3 - r.top))
            .collect();
        let size = (r.right - r.left, r.bottom - r.top);
        if over == self.uncovered && (over.is_empty() || size == self.uncovered_in) {
            return;
        }
        // SAFETY: regions made here; the window owns the one it's given.
        unsafe {
            if over.is_empty() {
                let _ = SetWindowRgn(self.pane, None, true);
            } else {
                let whole = CreateRectRgn(0, 0, r.right - r.left, r.bottom - r.top);
                for p in &over {
                    let hole = CreateRectRgn(p.0, p.1, p.2, p.3);
                    let _ = CombineRgn(Some(whole), Some(whole), Some(hole), RGN_DIFF);
                    let _ = DeleteObject(HGDIOBJ(hole.0));
                }
                if SetWindowRgn(self.pane, Some(whole), true) == 0 {
                    let _ = DeleteObject(HGDIOBJ(whole.0));
                }
                let _: HRGN = whole;
            }
        }
        (self.uncovered, self.uncovered_in) = (over, size);
    }

    /// The core couldn't give the name: the field opens again with what was typed, and why not beside it.
    /// `at` is the row its file has now in the core's rows (`browse_row_of`). If the pane still shows older ones, the field
    /// opens with the next sync, on the row the file has then: opened on a row number of other rows, it took another
    /// file's name and gave that file the next one (Armin, 2026-12-30).
    /// Blaze is closing: a name's field that's open ends as with Esc, and its name isn't given. Hidden, the window would
    /// take the keyboard from it, and a field that loses the keyboard gives its name (Alt+F4 or the X renamed a file so).
    pub fn drop_field(&mut self) {
        let tree = match SHARED.with(|s| s.borrow().renaming.clone()) {
            None => return,
            Some(Renaming::Tree { .. }) => true,
            Some(_) => false,
        };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.reopen = None;
            s.field_confirmed = false;
        });
        self.refused = None;
        let edit = match tree {
            true => send(self.tree.hwnd, TVM_GETEDITCONTROL, 0, 0),
            false => send(self.list, LVM_GETEDITCONTROL, 0, 0),
        };
        if edit != 0 {
            const VK_ESCAPE: usize = 0x1B;
            send(
                HWND(edit as *mut core::ffi::c_void),
                WM_KEYDOWN,
                VK_ESCAPE,
                0,
            );
        }
    }

    pub fn rename_refused(&mut self, what: Renaming) {
        let Renaming::Row { at, text, .. } = &what else {
            self.open_field(what);
            return;
        };
        let (at, typed) = (*at, text.clone());
        // The part before the ending selected, as when a field opens.
        let end = match typed.rfind('.') {
            Some(dot) if dot > 0 && !matches!(what, Renaming::Row { folder: true, .. }) => {
                typed[..dot].encode_utf16().count()
            }
            _ => typed.encode_utf16().count(),
        } as isize;
        let kept = Kept {
            what,
            typed,
            sel: end << 16,
            tries: 0,
        };
        match SHARED.with(|s| s.borrow().version) == at.version {
            true => self.reopen(at, kept),
            false => self.refused = Some(kept),
        }
    }

    /// The list's own field for a name has three traps, each of which cost an evening (2026-12-30):
    /// - Telling the list its rows again (`LVM_SETITEMCOUNT`, in `rows`) may end a field that's open, or keep it and stay
    ///   scrolled past its start, drawing nothing. Keep what was typed before that, end the field when there are fewer
    ///   rows or its file moved, and open it again after ([`field_kept`](Self::field_kept)).
    /// - `LVM_CANCELEDITLABEL` arrives late: sent while another field opens, it ends the new one. Move the keyboard instead,
    ///   which ends the old field at once, with no row set so that its name goes nowhere.
    /// - The list gives no name (`pszText` null, as for Esc) when the field's text is still what it began with, even if that
    ///   isn't the file's name. A field opened with something typed must begin with the file's own name and have the typed
    ///   text put in as typing would (`EM_REPLACESEL`).
    fn open_field(&mut self, what: Renaming) {
        self.open_field_or(what, true);
    }

    /// [`open_field`](Self::open_field), saying whether the field opened. `give_back`: if the list won't open it, the
    /// keyboard goes back to the photo. Not for a field opening again (`reopen`): that's tried once more with the next
    /// sync, and the keyboard stays with the list meanwhile, so that a key typed then goes into it, not to the photo
    /// (letters went astray in the camera case that way).
    fn open_field_or(&mut self, what: Renaming, give_back: bool) -> bool {
        // Only on the rows the pane shows: a row number of other rows is another file.
        if let Renaming::Row { at, .. } = &what {
            if SHARED.with(|s| s.borrow().version) != at.version {
                return false;
            }
        }
        // The keyboard to the control first: a field that's open still ends with the row it was opened for, keeping what
        // was typed, as a click elsewhere does. Told the new row before, it gave that row the other one's name.
        let control = match &what {
            Renaming::Row { .. } => self.list,
            Renaming::Tree { .. } => self.tree.hwnd,
        };
        // A field that's still open was left for this one on purpose (F2 or Rename on another): it gives its name. And a
        // field that ended by itself doesn't come back over this one.
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.field_confirmed |= s.renaming.is_some();
            s.reopen = None;
        });
        // SAFETY: the keyboard to our own control.
        unsafe { set_focus(control) };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.renaming_name = match &what {
                Renaming::Row { at, .. } => s.rows.get(at.row).map(|r| r.name.clone()),
                Renaming::Tree { .. } => None,
            };
            s.renaming = Some(what.clone());
        });
        // SAFETY: the keyboard to our own control, which a field needs, and the field opened on it.
        unsafe {
            match &what {
                Renaming::Row { at, .. } => {
                    set_focus(self.list);
                    send(self.list, LVM_ENSUREVISIBLE, at.row, 0);
                    if send(self.list, LVM_EDITLABELW, at.row, 0) == 0 {
                        SHARED.with(|s| s.borrow_mut().renaming = None);
                        if give_back {
                            self.give_back_focus();
                        }
                        return false;
                    }
                }
                Renaming::Tree { path, .. } => {
                    set_focus(self.tree.hwnd);
                    if !self.tree.edit(path) {
                        SHARED.with(|s| s.borrow_mut().renaming = None);
                        self.give_back_focus();
                        return false;
                    }
                }
            }
        }
        true
    }

    /// A name's field before the rows are told to the list again, which ends any field there: what it's for, what was typed
    /// and the selection. It's taken out of `renaming` first, so that if the list ends it with a name meanwhile, that name
    /// goes nowhere (Armin once saw a name given that way while files came in). `None` without a field, or when the rows
    /// aren't others.
    fn field_kept(&self, version: u64) -> Option<Kept> {
        let what = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            match &s.renaming {
                Some(Renaming::Row { at, .. }) if at.version != version => s.renaming.take(),
                _ => None,
            }
        })?;
        let edit = HWND(send(self.list, LVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
        if edit.is_invalid() {
            SHARED.with(|s| s.borrow_mut().renaming_name = None);
            return None;
        }
        Some(Kept {
            what,
            typed: text_of(edit),
            sel: send(edit, EM_GETSEL, 0, 0),
            tries: 0,
        })
    }

    /// The rows are others now: a name's field stays with its file, which the core finds by itself (`browse_row_of`), not
    /// by its row or its name: a file of the same name in an open folder once took the field (Armin, 2026-12-30). On the
    /// same row the field stays; on another, or ended by the list as the rows were told again, it opens there with what
    /// was typed and the selection it had. When the file isn't listed any more, the field ends as Esc ends it.
    fn field_follows(&mut self, core: &AppCore, version: u64, kept: Option<Kept>) {
        // While the folder is being read there may be no rows for its file for a moment (as the Mac's field knows): then it
        // waits for the next sync, and doesn't end. Armin's field ended for good when ten files above went at once.
        let reading = {
            let view = core.browse_view();
            view.reading || view.pending
        };
        let Some(kept) = kept else {
            return;
        };
        let Renaming::Row { at, what, .. } = &kept.what else {
            return;
        };
        let now = core
            .browse_row_of(what)
            .filter(|now| now.version == version);
        let edit = HWND(send(self.list, LVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
        let still_open = !edit.is_invalid();
        if now.is_none() && reading {
            match still_open {
                true => SHARED.with(|s| s.borrow_mut().renaming = Some(kept.what)),
                false => SHARED.with(|s| s.borrow_mut().reopen = Some(kept)),
            }
            return;
        }
        if still_open && now.is_some_and(|now| now.row == at.row) {
            let mut back = kept.what;
            if let Renaming::Row { at, .. } = &mut back {
                at.version = version;
            }
            SHARED.with(|s| s.borrow_mut().renaming = Some(back));
            return;
        }
        if still_open {
            // SAFETY: the keyboard away from the old field, which ends it at once; with no row set, its name goes nowhere.
            unsafe { set_focus(self.list) };
        }
        match now {
            Some(now) => self.reopen(now, kept),
            None => {
                SHARED.with(|s| s.borrow_mut().renaming_name = None);
                self.give_back_focus();
            }
        }
    }

    /// The list's field for a name ends now, without a name, and comes back on its file's row with the rest of this sync
    /// (as a field the list ended by itself does), with what was typed and the caret: before the list moves, changes size,
    /// or gets taller or shorter rows, any of which would end it or leave it over another file's row.
    fn field_aside(&self) {
        let what = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            match s.renaming {
                Some(Renaming::Row { .. }) => s.renaming.take(),
                _ => None,
            }
        });
        let Some(what) = what else {
            return;
        };
        let edit = HWND(send(self.list, LVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
        let (typed, sel) = match edit.is_invalid() {
            false => (text_of(edit), send(edit, EM_GETSEL, 0, 0)),
            true => match SHARED.with(|s| s.borrow().field_seen.clone()) {
                Some(seen) => seen,
                None => return,
            },
        };
        // SAFETY: the keyboard to our own list, which ends its field; with no row set, its name goes nowhere.
        unsafe { set_focus(self.list) };
        SHARED.with(|s| {
            s.borrow_mut().reopen = Some(Kept {
                what,
                typed,
                sel,
                tries: 0,
            })
        });
    }

    /// The field opens on this row, which its file has now, with what was typed and the selection. It opens with the file's
    /// own name, and what was typed replaces that as typing would: the list gives no name for a field whose text is still
    /// what it began with, so Return would have ended it like Esc.
    fn reopen(&mut self, at: At, kept: Kept) {
        let Renaming::Row {
            what, folder, why, ..
        } = kept.what
        else {
            return;
        };
        let own = SHARED.with(|s| {
            let s = s.borrow();
            (s.version == at.version)
                .then(|| s.rows.get(at.row).map(|r| r.file_name.clone()))
                .flatten()
        });
        let Some(own) = own else {
            SHARED.with(|s| s.borrow_mut().renaming_name = None);
            self.give_back_focus();
            return;
        };
        let what_again = what.clone();
        self.open_field_or(
            Renaming::Row {
                at,
                what,
                text: own,
                folder,
                why: why.clone(),
            },
            false,
        );
        let edit = HWND(send(self.list, LVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
        if edit.is_invalid() {
            // The list didn't open it now (it may be scrolling): again with the next sync, a few times.
            let tries = kept.tries + 1;
            if tries < 20 {
                let what = Renaming::Row {
                    at,
                    what: what_again,
                    text: String::new(),
                    folder,
                    why,
                };
                let typed = kept.typed;
                let sel = kept.sel;
                SHARED.with(|s| {
                    s.borrow_mut().reopen = Some(Kept {
                        what,
                        typed,
                        sel,
                        tries,
                    })
                });
            }
            return;
        }
        let typed = wide(&kept.typed);
        send(edit, EM_SETSEL, 0, -1);
        send(edit, EM_REPLACESEL, 1, typed.as_ptr() as isize);
        let (from, to) = (kept.sel & 0xFFFF, (kept.sel >> 16) & 0xFFFF);
        send(edit, EM_SETSEL, from as usize, to);
        // Seen like this already, before the field's own procedure is on it.
        SHARED.with(|s| s.borrow_mut().field_seen = Some((kept.typed.clone(), kept.sel)));
        // What was typed replaced the text, and with it what's said beside the field: why the core refused it says again.
        if let Some(why) = why {
            balloon(edit, Some(&why));
        }
    }

    /// Open the field for a folder of the tree, from its right-click menu. `what`: the folder as it is now
    /// (`AppCore::folder_named`), which the name goes to.
    pub fn rename_tree_folder(&mut self, path: &Path, what: Named) {
        let text = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.open_field(Renaming::Tree {
            path: path.to_path_buf(),
            what,
            text,
            why: None,
        });
    }

    /// The photo on screen and the selected row, where the core follows them while a key is held: each moves from its
    /// old row to its new one, and only those are drawn again. Of other rows than those shown, nothing.
    fn follow(&mut self, now: blaze_app_core::browse::Follow) {
        let Some(was) = self.followed.filter(|f| f.version == now.version) else {
            return;
        };
        if Some(now.version) != self.version || was == now {
            return;
        }
        let item = |bits: u32, on: bool| LVITEMW {
            mask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_FLAGS(LVIF_STATE),
            state: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(if on {
                bits
            } else {
                0
            }),
            stateMask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(bits),
            ..Default::default()
        };
        let mut redraw = Vec::new();
        if was.focus != now.focus {
            let bits = LVIS_SELECTED | LVIS_FOCUSED;
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(r) = was.focus.and_then(|row| s.rows.get_mut(row)) {
                    r.selected = false;
                }
                if let Some(r) = now.focus.and_then(|row| s.rows.get_mut(row)) {
                    r.selected = true;
                }
            });
            if let Some(row) = was.focus {
                send(
                    self.list,
                    LVM_SETITEMSTATE,
                    row,
                    &item(bits, false) as *const _ as isize,
                );
            }
            if let Some(row) = now.focus {
                send(
                    self.list,
                    LVM_SETITEMSTATE,
                    row,
                    &item(bits, true) as *const _ as isize,
                );
            }
            self.focus = now.focus;
        }
        if was.here != now.here {
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(r) = was.here.and_then(|row| s.rows.get_mut(row)) {
                    r.here = false;
                }
                if let Some(r) = now.here.and_then(|row| s.rows.get_mut(row)) {
                    r.here = true;
                }
            });
            redraw.extend(was.here.into_iter().chain(now.here));
            // A key held is the photo's: its row is kept in sight.
            if let Some(row) = now.here {
                send(self.list, LVM_ENSUREVISIBLE, row, 0);
            }
        }
        for row in redraw {
            self.repaint_rows(row, row);
        }
        self.followed = Some(now);
    }

    /// The height of a line in the pane's font, in pixels.
    fn line_height(&self) -> i32 {
        // SAFETY: the pane's own DC, given back at once.
        unsafe {
            let dc = windows::Win32::Graphics::Gdi::GetDC(Some(self.pane));
            let old = SelectObject(dc, HGDIOBJ(self.font.0));
            let mut tm = windows::Win32::Graphics::Gdi::TEXTMETRICW::default();
            let _ = windows::Win32::Graphics::Gdi::GetTextMetricsW(dc, &mut tm);
            SelectObject(dc, old);
            windows::Win32::Graphics::Gdi::ReleaseDC(Some(self.pane), dc);
            tm.tmHeight
        }
    }

    /// How wide some words are in the pane's font, in pixels.
    /// Where the bar for checked files and its parts go, from `left` to `right` above `bottom` (the line over the count).
    /// One line from 440 points of the list's width, as on the Mac; below that the buttons have a line of their own, and
    /// below 260 they say "Move" and "Copy" without " Here".
    fn checked_layout(&self, left: i32, right: i32, bottom: i32, here: bool) -> CheckedGeometry {
        let points = (right - left) as f32 / self.scale.max(0.1) as f32;
        let one_line = !here || points >= browse_pane::CHECKED_IN_LINE;
        let pad = self.px(10.0);
        let row = self.px(24.0);
        let gap = self.px(6.0);
        let height = if one_line {
            2 * gap + row
        } else {
            3 * gap + 2 * row
        };
        let strip = RECT {
            left,
            top: bottom - height,
            right,
            bottom,
        };
        let first = strip.top + gap;
        let x = RECT {
            left: right - pad - row,
            top: first,
            right: right - pad,
            bottom: first + row,
        };
        let says = RECT {
            left: left + pad,
            top: first,
            right: x.left - gap,
            bottom: first + row,
        };
        let roomy = points >= browse_pane::CHECKED_ROOMY;
        let words = browse_pane::checked_words(points);
        let trash_w = self.px(30.0);
        // A button is its icon and its words, with room at its ends.
        let button_w = |w: &str| self.px(9.0 + 14.0 + 5.0 + 9.0) + self.text_width(w);
        let (put, trash) = if one_line {
            let trash = RECT {
                left: x.left - gap - trash_w,
                right: x.left - gap,
                ..x
            };
            let put = here.then(|| {
                let copy_w = button_w(words[1]);
                let copy = RECT {
                    left: trash.left - gap - copy_w,
                    right: trash.left - gap,
                    ..x
                };
                let move_w = button_w(words[0]);
                let moving = RECT {
                    left: copy.left - gap - move_w,
                    right: copy.left - gap,
                    ..x
                };
                [moving, copy]
            });
            (put, trash)
        } else {
            // The second line: Move and Copy share it, and the trash is at its end.
            let second = first + row + gap;
            let trash = RECT {
                left: right - pad - trash_w,
                top: second,
                right: right - pad,
                bottom: second + row,
            };
            let each = (trash.left - gap - (left + pad) - gap) / 2;
            let moving = RECT {
                left: left + pad,
                top: second,
                right: left + pad + each,
                bottom: second + row,
            };
            let copy = RECT {
                left: moving.right + gap,
                right: moving.right + gap + each,
                ..moving
            };
            (Some([moving, copy]), trash)
        };
        CheckedGeometry {
            strip,
            says,
            put,
            trash,
            x,
            roomy,
        }
    }

    fn text_width(&self, words: &str) -> i32 {
        let w: Vec<u16> = words.encode_utf16().collect();
        // SAFETY: the pane's own DC, given back at once.
        unsafe {
            let dc = windows::Win32::Graphics::Gdi::GetDC(Some(self.pane));
            let old = SelectObject(dc, HGDIOBJ(self.font.0));
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &w, &mut size);
            SelectObject(dc, old);
            windows::Win32::Graphics::Gdi::ReleaseDC(Some(self.pane), dc);
            size.cx
        }
    }

    /// The types for the menu, and whether only some are listed.
    fn types(&mut self, view: &blaze_app_core::browse::View) -> bool {
        let types: Vec<_> = Media::ALL
            .iter()
            .enumerate()
            .map(|(i, m)| (m.words(), view.counts[i], view.types.has(*m)))
            .collect();
        let on: Vec<&'static str> = types.iter().filter(|t| t.2).map(|t| t.0).collect();
        let label = match on.as_slice() {
            [] => String::new(),
            [one] => one.to_string(),
            more => format!("{} types", more.len()),
        };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if s.types_label != label {
                s.types_label = label;
                // SAFETY: repaint our own button.
                unsafe {
                    let _ = InvalidateRect(Some(self.button(ID_TYPES)), None, true);
                }
            }
            s.types = types;
            s.all_files = view.all_files;
        });
        !on.is_empty()
    }

    /// What's said instead of rows, and the count below them.
    fn words(&mut self, view: &blaze_app_core::browse::View) {
        let empty = if let Some(trouble) = &view.trouble {
            trouble.clone()
        } else if view.reading {
            "Reading this folder\u{2026}".to_string()
        } else {
            // The core says what an empty list is about: an empty folder, no viewable files, a filter (#411).
            view.empty.clone()
        };
        let offers = view.offers_all_files && view.trouble.is_none() && !view.reading;
        let offers_changed =
            SHARED.with(|s| std::mem::replace(&mut s.borrow_mut().offers_all, offers) != offers);
        if offers_changed {
            // SAFETY: our own list, drawn again with the button placed or hidden (`paint_empty`).
            unsafe {
                let _ = InvalidateRect(Some(self.list), None, true);
            }
            if !offers {
                // SAFETY: hiding our own button.
                unsafe {
                    let _ = show_window(self.button(ID_SHOW_ALL), SW_HIDE);
                }
            }
        }
        let viewing = SHARED.with(|s| s.borrow().viewing_says.clone());
        let foot = browse_pane::foot_text(view, viewing.as_deref());
        let (empty, foot) = (wide(&empty), wide(&foot));
        let (empty_changed, foot_changed) = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let e = s.empty != empty;
            let f = s.foot != foot;
            s.empty = empty;
            s.foot = foot;
            (e, f)
        });
        if empty_changed {
            // `paint_empty` draws it with the list.
            // SAFETY: repaint our own control.
            unsafe {
                let _ = InvalidateRect(Some(self.list), None, true);
            }
        }
        if foot_changed {
            let r = SHARED.with(|s| s.borrow().geometry.foot);
            // SAFETY: repaint part of our own window.
            unsafe {
                let _ = InvalidateRect(Some(self.pane), Some(&r), true);
            }
        }
    }

    fn repaint_pane(&self) {
        // SAFETY: repaint our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.pane), None, true);
        }
    }

    /// The rows' names and icons, for a new version. Dates, sizes and pictures come for the rows in view.
    fn rows(&mut self, core: &AppCore, count: usize, version: u64) {
        let many = browse_pane::many_folders(core);
        let mut rows = Vec::with_capacity(count);
        let mut arrows = false;
        for row in 0..count {
            let Some(r) = core.browse_row(row) else {
                rows.push(RowText::default());
                continue;
            };
            let key = kind_key(&r.name, r.is_folder);
            let (icon, kind) = self.kind(&key, r.is_folder);
            let name = wide(&browse_pane::listed_name(core, row, &r, many));
            arrows |= r.is_folder;
            rows.push(RowText {
                file_name: r.name.clone(),
                name,
                icon,
                kind_key: key,
                kind,
                path: core.browse_path(row).map(Path::to_path_buf),
                folder: r.is_folder,
                here: r.here,
                checked: r.checked,
                depth: r.depth,
                open: r.is_open,
                ..Default::default()
            });
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.rows = rows;
            s.version = version;
            s.arrows = arrows;
        });
        send(self.list, LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL);
        self.top_in_rows(count);
        // SAFETY: repaint our own control.
        unsafe {
            let _ = InvalidateRect(Some(self.list), None, false);
        }
    }

    /// The list's top row is one of its rows: at least the first, and at most the first of the last page. Told fewer rows
    /// while a name's field was open, the list once stayed scrolled past its start (its top row -3) and drew nothing, for
    /// good (Armin, 2026-12-30). Moved by pixels from where it really is, which also mends a top row below 0.
    fn top_in_rows(&self, count: usize) {
        if count == 0 {
            return;
        }
        let top = send(self.list, LVM_GETTOPINDEX, 0, 0);
        let page = send(self.list, LVM_GETCOUNTPERPAGE, 0, 0).max(1);
        let last_page = (count as isize - page).max(0);
        let want = top.clamp(0, last_page);
        if want == top {
            return;
        }
        // The height of a row, from the first one.
        let mut r = RECT {
            left: 0, // LVIR_BOUNDS
            ..Default::default()
        };
        send(self.list, LVM_GETITEMRECT, 0, &mut r as *mut RECT as isize);
        let row = (r.bottom - r.top).max(1) as isize;
        send(self.list, LVM_SCROLL, 0, (want - top) * row);
    }

    /// The system's icon and type name for a kind of file, by its extension alone.
    fn kind(&mut self, key: &str, folder: bool) -> (i32, Vec<u16>) {
        if let Some(known) = self.kinds.get(key) {
            return known.clone();
        }
        let (icon, kind) = shell_kind(key, folder);
        let known = (icon, wide(&kind));
        self.kinds.insert(key.to_string(), known.clone());
        known
    }

    fn scroll_to_top(&self, row: usize) {
        let count = SHARED.with(|s| s.borrow().rows.len());
        if count == 0 {
            return;
        }
        // Down to the last row first, then up to this one, so that it ends up at the top as far as that goes.
        let page = send(self.list, LVM_GETCOUNTPERPAGE, 0, 0).max(1) as usize;
        send(
            self.list,
            LVM_ENSUREVISIBLE,
            (row + page - 1).min(count - 1),
            0,
        );
        send(self.list, LVM_ENSUREVISIBLE, row, 0);
    }

    /// The selected rows as the core has them, as runs, and the focus among them, which is brought into sight when it
    /// moved. A run of every row is said to the control at once.
    fn select(&mut self, core: &AppCore, view: &blaze_app_core::browse::View, moved: bool) {
        let state = |row: isize, bits: u32, on: bool| {
            let item = LVITEMW {
                mask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_FLAGS(LVIF_STATE),
                state: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(if on {
                    bits
                } else {
                    0
                }),
                stateMask: windows::Win32::UI::Controls::LIST_VIEW_ITEM_STATE_FLAGS(bits),
                ..Default::default()
            };
            send(
                self.list,
                LVM_SETITEMSTATE,
                row as usize,
                &item as *const _ as isize,
            );
        };
        let count = view.rows;
        let runs: Vec<std::ops::Range<usize>> = core
            .browse_selected_rows()
            .into_iter()
            .map(|r| r.start.min(count)..r.end.min(count))
            .filter(|r| !r.is_empty())
            .collect();
        state(-1, LVIS_SELECTED | LVIS_FOCUSED, false);
        if runs.len() == 1 && runs[0] == (0..count) {
            state(-1, LVIS_SELECTED, true);
        } else {
            for row in runs.iter().flat_map(|r| r.clone()) {
                state(row as isize, LVIS_SELECTED, true);
            }
        }
        if let Some(row) = view.focus {
            state(row as isize, LVIS_FOCUSED, true);
            // The selected row is kept in sight while Browse has the keys; while the photo has them, its row is.
            if moved && view.has_keys {
                send(self.list, LVM_ENSUREVISIBLE, row, 0);
            }
        }
        let picked = match view.selected > 1 {
            true => (core.browse_trash_count(), core.browse_picks_folders()),
            false => (view.selected, false),
        };
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.rows.iter_mut().for_each(|r| r.selected = false);
            for row in runs.iter().flat_map(|r| r.clone()) {
                if let Some(r) = s.rows.get_mut(row) {
                    r.selected = true;
                }
            }
            s.selected_count = view.selected;
            s.picked = picked;
        });
        self.focus = view.focus;
        // SAFETY: repaint our own control: the outline at the photo on screen goes by the selection.
        unsafe {
            let _ = InvalidateRect(Some(self.list), None, false);
        }
    }

    fn arrows(&self, sort: Sort) {
        let columns = SHARED.with(|s| s.borrow().columns.clone());
        let column = match sort.by {
            SortBy::Folder | SortBy::Name => Some(0),
            by => columns.iter().position(|c| c.sort() == by).map(|i| i + 1),
        };
        for i in 0..=columns.len() {
            let mut item = HDITEMW {
                mask: windows::Win32::UI::Controls::HDI_MASK(HDI_FORMAT),
                ..Default::default()
            };
            send(self.header, HDM_GETITEMW, i, &mut item as *mut _ as isize);
            let mut fmt = item.fmt.0 & !(HDF_SORTUP | HDF_SORTDOWN);
            if Some(i) == column {
                fmt |= if sort.reversed {
                    HDF_SORTDOWN
                } else {
                    HDF_SORTUP
                };
            }
            item.fmt = windows::Win32::UI::Controls::HEADER_CONTROL_FORMAT_FLAGS(fmt);
            send(self.header, HDM_SETITEMW, i, &item as *const _ as isize);
        }
    }

    /// The rows in view: which they are, for the core, and their dates, sizes, pictures and marks.
    fn rows_in_view(
        &mut self,
        core: &mut AppCore,
        version: u64,
        count: usize,
        (checked, checks_changed): (usize, u64),
    ) {
        if count == 0 {
            return;
        }
        let grid = self.grid == Some(true);
        // Folders are added up by themselves only where somebody sees their size: the Size column has room, and it's not
        // the grid (task #365). Sorting by size adds them up anyway.
        let sizes = !grid && SHARED.with(|s| s.borrow().columns.contains(&Column::Size));
        core.browse_sizes_in_sight(sizes);
        let (first, last) = if grid {
            let mut origin = POINT::default();
            send(self.list, LVM_GETORIGIN, 0, &mut origin as *mut _ as isize);
            let mut r = RECT::default();
            // SAFETY: our own control's size.
            unsafe {
                let _ = GetClientRect(self.list, &mut r);
            }
            let edge = self.cells.as_ref().map_or(1, |c| c.edge());
            let line = edge + self.px(44.0);
            let columns = self.columns_in_grid.max(1);
            let first = (origin.y.max(0) / line) as usize * columns;
            let lines = ((r.bottom - r.top) / line + 2) as usize;
            (
                first.min(count - 1),
                (first + lines * columns).min(count) - 1,
            )
        } else {
            let first = send(self.list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
            let page = send(self.list, LVM_GETCOUNTPERPAGE, 0, 0).max(1) as usize;
            (first.min(count - 1), (first + page).min(count - 1))
        };
        let facts = core.browse_tiles_version();
        let marks = (version, checked, core.displayed_item);
        let moved = self.in_view != Some((version, first, last));
        // The core's number moves whenever a check may have come or gone: the rows in sight are marked again then.
        let checks = (version, checks_changed);
        let checks_moved = self.checks != Some(checks);
        self.checks = Some(checks);
        let _ = checked;
        if !moved && !checks_moved && facts == self.facts_version && self.marks == Some(marks) {
            return;
        }
        if moved {
            self.in_view = Some((version, first, last));
            let at = |row| At { version, row };
            let pixels = match &self.cells {
                Some(cells) => cells.edge() as u32,
                None => self.px(16.0) as u32,
            };
            browse_pane::apply(
                core,
                Event::InView {
                    first: at(first),
                    last: at(last),
                    pixels,
                },
            );
        }
        self.facts_version = facts;
        self.marks = Some(marks);
        if self.cells.as_mut().is_some_and(|c| c.make_room()) {
            SHARED.with(|s| s.borrow_mut().rows.iter_mut().for_each(|r| r.cell = None));
        }
        let mut news = Vec::new();
        for row in first..=last {
            let facts = core.browse_facts(row);
            let date = facts
                .and_then(|f| f.modified)
                .map(short_date)
                .unwrap_or_default();
            let size = facts
                .and_then(|f| Some((f.size?, f.more)))
                .map(|(size, more)| browse_pane::at_least(explorer_size(size), more))
                .unwrap_or_default();
            let r = core.browse_row(row);
            let (folder, key, icon) = SHARED.with(|s| {
                let s = s.borrow();
                s.rows.get(row).map_or((false, String::new(), 0), |r| {
                    (r.folder, r.kind_key.clone(), r.icon)
                })
            });
            let mut picture = None;
            let cell =
                self.cells
                    .as_mut()
                    .map(|cells| match core.browse_tile(row).filter(|_| !folder) {
                        Some(tile) => {
                            picture = Some((tile.width, tile.height));
                            cells.tile(tile.key, tile.width, tile.height, tile.rgba)
                        }
                        None => cells.kind(&key, icon),
                    });
            news.push((
                row,
                wide(&date),
                wide(&size),
                r.map(|r| (r.here, r.checked, r.is_open)),
                cell,
                picture,
                core.browse_count(row),
            ));
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            for (row, date, size, marks, cell, picture, count) in news {
                if let Some(r) = s.rows.get_mut(row) {
                    r.date = date;
                    r.size = size;
                    if let Some((here, checked, open)) = marks {
                        (r.here, r.checked, r.open) = (here, checked, open);
                    }
                    if cell.is_some() {
                        r.cell = cell;
                        r.picture = picture;
                    }
                    r.count = count;
                }
            }
        });
        self.repaint_rows(first, last);
    }

    /// These rows drawn again, across the list's whole width. `LVM_REDRAWITEMS` repaints a row from its indent on, but the
    /// eye is drawn left of the row's picture, in the indent: while blazing only a sliver of the new eye was drawn, and
    /// the old one stayed until something else repainted the list (owner, 2026-12-30).
    fn repaint_rows(&self, first: usize, last: usize) {
        send(self.list, LVM_REDRAWITEMS, first, last as isize);
        if self.grid == Some(true) {
            return; // a cell's eye lies on its picture, inside the cell
        }
        let mut client = RECT::default();
        // SAFETY: our own list's size, and parts of it marked to be drawn again.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(self.list, &mut client);
            for row in [first, last] {
                let mut r = RECT {
                    left: 0, // LVIR_BOUNDS
                    ..Default::default()
                };
                if send(
                    self.list,
                    LVM_GETITEMRECT,
                    row,
                    &mut r as *mut RECT as isize,
                ) == 0
                {
                    continue;
                }
                let strip = RECT {
                    left: client.left,
                    right: client.right,
                    ..r
                };
                let _ = InvalidateRect(Some(self.list), Some(&strip), true);
            }
            if last > first + 1 {
                // The rows between, as one strip.
                let (mut a, mut b) = (RECT::default(), RECT::default());
                send(
                    self.list,
                    LVM_GETITEMRECT,
                    first,
                    &mut a as *mut RECT as isize,
                );
                send(
                    self.list,
                    LVM_GETITEMRECT,
                    last,
                    &mut b as *mut RECT as isize,
                );
                let strip = RECT {
                    left: client.left,
                    top: a.top,
                    right: client.right,
                    bottom: b.bottom,
                };
                let _ = InvalidateRect(Some(self.list), Some(&strip), true);
            }
        }
    }

    fn filter_has_focus(&self) -> bool {
        // SAFETY: which window has the keyboard.
        unsafe { GetFocus() == self.filter }
    }

    fn filter_text(&self) -> String {
        text_of(self.filter)
    }

    fn give_back_focus(&self) {
        let root = SHARED.with(|s| s.borrow().root);
        // SAFETY: the keyboard back to the main window.
        unsafe {
            set_focus(hwnd(root));
        }
    }

    /// Tab in the address field: the chosen offer went in, and this is the text now, the caret at its end.
    pub fn set_address_text(&mut self, text: &str) {
        address::set_text(self.address, text);
        let n = text.encode_utf16().count();
        send(self.address, EM_SETSEL, n, n as isize);
    }

    /// The address bar after the core's turn: the path's folders, and the field and its offers while it's open.
    fn sync_address(&mut self, core: &AppCore, view: &blaze_app_core::browse::View) {
        let crumbs = address::Crumbs {
            steps: core
                .browse_crumbs()
                .into_iter()
                .map(|c| (c.name, c.path, c.opens))
                .collect(),
            title: view.title.clone(),
        };
        let bar = SHARED.with(|s| s.borrow().geometry.title);
        let changed = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let changed = s.crumbs != crumbs;
            s.crumbs = crumbs;
            changed
        });
        let a = core.browse_address();
        let was_open = SHARED.with(|s| std::mem::replace(&mut s.borrow_mut().address_open, a.open));
        // SAFETY: our own controls, shown, hidden, moved and given the keyboard.
        unsafe {
            if changed || was_open != a.open {
                let _ = InvalidateRect(Some(self.pane), Some(&bar), false);
            }
            if !a.open {
                if was_open {
                    // Asked first: hidden, the field would have handed the keyboard to the pane already.
                    let had_keys = GetFocus() == self.address;
                    SHARED.with(|s| s.borrow_mut().quiet = true);
                    let _ = show_window(self.address, SW_HIDE);
                    let _ = show_window(self.offers, SW_HIDE);
                    if had_keys {
                        self.give_back_focus();
                    }
                    SHARED.with(|s| s.borrow_mut().quiet = false);
                }
                return;
            }
            // Where the names are, its text where theirs was: no margins, the same font, as tall as a line of it and
            // centred as they are (`DT_VCENTER` centres by the same height).
            let scale = SHARED.with(|s| s.borrow().scale);
            let (x0, x1) = (
                address::text_left(bar, scale),
                address::text_right(bar, scale),
            );
            let line = self.line_height();
            Self::place(
                self.address,
                x0,
                (bar.top + bar.bottom - line) / 2,
                (x1 - x0).max(1),
                line,
            );
            if self.address_openings != Some(a.openings) {
                self.address_openings = Some(a.openings);
                const EC_LEFTMARGIN: usize = 1;
                const EC_RIGHTMARGIN: usize = 2;
                const EM_SETMARGINS: u32 = 0x00D3;
                send(
                    self.address,
                    EM_SETMARGINS,
                    EC_LEFTMARGIN | EC_RIGHTMARGIN,
                    0,
                );
                address::set_text(self.address, &a.text);
                let _ = show_window(self.address, SW_SHOWNOACTIVATE);
                set_focus(self.address);
                // Its end in sight, where the names' end was, and all of it selected.
                let n = a.text.encode_utf16().count();
                send(self.address, EM_SETSEL, n, n as isize);
                const EM_SCROLLCARET: u32 = 0x00B7;
                send(self.address, EM_SCROLLCARET, 0, 0);
                send(self.address, EM_SETSEL, 0, -1);
            }
            if self.address_version != Some(a.version) {
                self.address_version = Some(a.version);
                let offers = SHARED.with(|s| {
                    let mut s = s.borrow_mut();
                    let top = address::keep_in_sight(s.offers.top, a.chosen, a.offers.len());
                    s.offers = address::Offers {
                        names: a.offers.clone(),
                        chosen: a.chosen,
                        trouble: a.trouble.to_string(),
                        looking: a.looking,
                        top,
                    };
                    s.offers.clone()
                });
                if offers.names.is_empty() && offers.trouble.is_empty() && !offers.looking {
                    let _ = show_window(self.offers, SW_HIDE);
                } else {
                    let h = address::offers_height(&offers, self.scale);
                    let _ = set_window_pos(
                        self.offers,
                        Some(HWND_TOP),
                        bar.left,
                        bar.bottom + self.px(2.0),
                        bar.right - bar.left,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = InvalidateRect(Some(self.offers), None, false);
                }
            }
        }
    }

    /// Ctrl+F while Browse has the keys: into the filter.
    pub fn focus_filter(&self) {
        // SAFETY: the keyboard to our own field.
        unsafe {
            set_focus(self.filter);
        }
        send(self.filter, EM_SETSEL, 0, -1);
    }
}

impl Drop for NativePane {
    fn drop(&mut self) {
        drop::revoke(self.list, self.tree.hwnd);
        // The list lets go of the cells while it's still there to be told.
        self.drop_cells();
        // SAFETY: our own window and fonts, which nothing uses after this.
        unsafe {
            free_to_call("DestroyWindow");
            let _ = DestroyWindow(self.pane);
            for f in [
                self.font,
                self.icon_font,
                self.small_icon_font,
                self.title_font,
            ] {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            for brush in [
                std::mem::take(&mut s.back_brush),
                std::mem::take(&mut s.field_brush),
            ] {
                if brush != 0 {
                    // SAFETY: brushes only the pane painted with, and it's gone.
                    unsafe {
                        let _ = DeleteObject(HGDIOBJ(brush as *mut core::ffi::c_void));
                    }
                }
            }
        });
    }
}

fn text_of(h: HWND) -> String {
    // SAFETY: reading a control's text into a buffer of its length.
    unsafe {
        let n = GetWindowTextLengthW(h).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(h, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got])
    }
}

/// What a file's icon and type name are looked up by: its extension in lower case, or a backslash for a folder.
pub(crate) fn kind_key(name: &str, folder: bool) -> String {
    if folder {
        "\\".to_string()
    } else {
        name.rsplit_once('.')
            .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
    }
}

/// The system's small icon and type name for a [`kind_key`], as Explorer shows them.
pub(crate) fn shell_kind(key: &str, folder: bool) -> (i32, String) {
    let (probe, attributes) = if folder {
        ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY)
    } else {
        (format!("file.{key}"), FILE_ATTRIBUTE_NORMAL)
    };
    let mut info = SHFILEINFOW::default();
    // SAFETY: SHGFI_USEFILEATTRIBUTES: the name is never looked up on a disk, only its extension in the registry.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(wide(&probe).as_ptr()),
            attributes,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_TYPENAME,
        );
    }
    let n = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(0);
    (info.iIcon, String::from_utf16_lossy(&info.szTypeName[..n]))
}

/// A date as Explorer writes it: the user's short date and their time without seconds.
pub(crate) fn short_date(t: SystemTime) -> String {
    let Ok(since) = t.duration_since(SystemTime::UNIX_EPOCH) else {
        return String::new();
    };
    let ticks = since.as_nanos() / 100 + 116_444_736_000_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let mut date = [0u16; 64];
    let mut time = [0u16; 64];
    // SAFETY: conversions between filled-in structures, and the user's own formats into buffers of their length.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
        let d = GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&local),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        );
        let t = GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&local),
            PCWSTR::null(),
            Some(&mut time),
        );
        let d = String::from_utf16_lossy(&date[..(d.max(1) - 1) as usize]);
        let t = String::from_utf16_lossy(&time[..(t.max(1) - 1) as usize]);
        format!("{d} {t}")
    }
}

/// A size as Explorer writes it, with the system's own call.
fn explorer_size(bytes: u64) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: a buffer of its length.
    let p = unsafe { StrFormatKBSizeW(bytes as i64, &mut buf) };
    if p.is_null() {
        return browse_pane::explorer_kb(bytes);
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..n])
}

fn loword(v: usize) -> usize {
    v & 0xFFFF
}

fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}

fn point_of(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xFFFF) as i16 as i32,
        ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

/// Where the pointer is in a window.
fn cursor_in(h: HWND) -> POINT {
    let mut p = POINT::default();
    // SAFETY: the pointer's position, in the window's own pixels.
    unsafe {
        let _ = GetCursorPos(&mut p);
        let _ = ScreenToClient(h, &mut p);
    }
    p
}

/// [`pane_proc_body`], with a panic in it caught ([`super::guarded`]).
unsafe extern "system" fn pane_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let _pressing = Pressing::quiet(msg);
    guarded(
        "pane_proc",
        || unsafe { DefWindowProcW(h, msg, wp, lp) },
        || unsafe { pane_proc_body(h, msg, wp, lp) },
    )
}

unsafe fn pane_proc_body(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NOTIFY => {
            // Copied out, so that nothing borrows the header while the notification is written through `lp` below.
            let (id, code) = {
                let hdr = &*(lp.0 as *const NMHDR);
                (hdr.idFrom, hdr.code)
            };
            const TTN_GETDISPINFOW: u32 = (-530i32) as u32;
            if code == TTN_GETDISPINFOW {
                let words = tip_text(id);
                let info = &mut *(lp.0 as *mut windows::Win32::UI::Controls::NMTTDISPINFOW);
                let ptr = SHARED.with(|s| {
                    let mut s = s.borrow_mut();
                    s.tip_words = wide(&words);
                    s.tip_words.as_mut_ptr()
                });
                info.lpszText = windows::core::PWSTR(ptr);
                return LRESULT(0);
            }
            if id == ID_LIST {
                if let Some(r) = list_notify(code, lp) {
                    return LRESULT(r);
                }
            } else if id == ID_TREE && code == NM_CUSTOMDRAW {
                return LRESULT(tree::custom_draw(lp));
            } else if id == ID_TREE && (code == TVN_BEGINLABELEDITW || code == TVN_ENDLABELEDITW) {
                return LRESULT(tree::label_edit(code, lp));
            }
        }
        // The mouse's side buttons over Browse, and a keyboard's Back and Forward keys: Windows makes them an app command,
        // which comes up to here from whichever control is under the pointer. Back and Forward, once per press, as in
        // File Explorer.
        WM_APPCOMMAND => {
            const BROWSER_BACKWARD: u32 = 1;
            const BROWSER_FORWARD: u32 = 2;
            match hiword(lp.0 as usize) & !0xF000 {
                BROWSER_BACKWARD => {
                    push(Event::Back);
                    return LRESULT(1);
                }
                BROWSER_FORWARD => {
                    push(Event::Forward);
                    return LRESULT(1);
                }
                _ => {}
            }
        }
        WM_COMMAND => {
            let id = loword(wp.0);
            let code = hiword(wp.0);
            // An owner-drawn button says a quick second click is a double click, and not a click: Back clicked twice
            // went back once (JD). Back, Forward and Up go as far as they're clicked, as in Explorer; the others, which
            // open or switch something, take one click.
            let again = code == BN_DOUBLECLICKED && matches!(id, ID_BACK | ID_FORWARD | ID_UP);
            if code == BN_CLICKED || again {
                button_clicked(h, id);
                return LRESULT(0);
            }
            if (id, code) == (ID_ADDRESS, EN_CHANGE) {
                let (quiet, open) = SHARED.with(|s| (s.borrow().quiet, s.borrow().address_open));
                if !quiet && open {
                    push(Event::AddressTyped(text_of(HWND(
                        lp.0 as *mut core::ffi::c_void,
                    ))));
                }
            }
            if (id, code) == (ID_FILTER, EN_CHANGE) {
                let (quiet, filter) = SHARED.with(|s| (s.borrow().quiet, s.borrow().filter));
                if !quiet {
                    push(Event::Filter(text_of(hwnd(filter))));
                }
            }
            return LRESULT(0);
        }
        // The buttons too: moved or sized, a button is erased before it's drawn, in white unless it's told otherwise. That
        // was the white flashing while Browse's edge was dragged (the owner, 2026-12-30).
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dark = SHARED.with(|s| s.borrow().dark);
            let c = colors(dark);
            let hdc = HDC(wp.0 as *mut core::ffi::c_void);
            let field = msg == WM_CTLCOLOREDIT;
            SetTextColor(hdc, rgb(c.text));
            windows::Win32::Graphics::Gdi::SetBkColor(
                hdc,
                rgb(if field { c.field } else { c.back }),
            );
            let brush = SHARED.with(|s| {
                if field {
                    s.borrow().field_brush
                } else {
                    s.borrow().back_brush
                }
            });
            return LRESULT(brush);
        }
        WM_DRAWITEM => {
            draw_button(&*(lp.0 as *const DRAWITEMSTRUCT));
            return LRESULT(1);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            paint_pane(h);
            return LRESULT(0);
        }
        // On the Viewing row, which is the pane's: back to the folder from before, as its x does. It was asked in the list,
        // in the list's own pixels, and a row as high as the Viewing row had its menu instead of its own (Armin).
        WM_RBUTTONUP => {
            let (x, y) = point_of(lp);
            if let Some((strip, _)) = SHARED.with(|s| s.borrow().geometry.viewing) {
                if x >= strip.left && x < strip.right && y >= strip.top && y < strip.bottom {
                    viewing_menu(h, x, y);
                    return LRESULT(0);
                }
            }
            if let Some((strip, _)) = SHARED.with(|s| s.borrow().geometry.checked_pinned) {
                if x >= strip.left && x < strip.right && y >= strip.top && y < strip.bottom {
                    checked_menu(h, x, y);
                    return LRESULT(0);
                }
            }
        }
        WM_SETCURSOR => {
            let p = cursor_in(h);
            if resize_at(p.x, p.y).is_some() {
                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                return LRESULT(1);
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point_of(lp);
            // Anywhere but on the slider and the edges, which only change sizes, a click gives a name being typed, before
            // it does anything else (a folder of the address bar would list another folder first).
            if !on_slider(x, y) && resize_at(x, y).is_none() {
                give_the_name();
            }
            // The bar for checked files: its buttons. The keys stay where they are, as with the toolbar's.
            if let Some(g) = SHARED.with(|s| s.borrow().geometry.checked) {
                let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                if inside(g.strip) {
                    let can_put = SHARED.with(|s| {
                        s.borrow()
                            .checked_bar
                            .as_ref()
                            .is_some_and(|b| b.put.is_some())
                    });
                    let button = match g.put {
                        Some([m, _]) if can_put && inside(m) => {
                            Some(browse_pane::CheckedButton::Put { moving: true })
                        }
                        Some([_, c]) if can_put && inside(c) => {
                            Some(browse_pane::CheckedButton::Put { moving: false })
                        }
                        _ if inside(g.trash) => Some(browse_pane::CheckedButton::Trash),
                        _ if inside(g.x) => Some(browse_pane::CheckedButton::Uncheck),
                        _ => None,
                    };
                    if let Some(button) = button {
                        push(Event::Checked(button));
                    }
                    return LRESULT(0);
                }
            }
            // The pinned Checked row: its x unchecks them all, with Undo and without a question; anywhere else lists them.
            if let Some((strip, close)) = SHARED.with(|s| s.borrow().geometry.checked_pinned) {
                let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                if inside(strip) {
                    push(if inside(close) {
                        Event::UncheckAll
                    } else {
                        Event::ToChecked
                    });
                    push(Event::TakeKeys(true));
                    return LRESULT(0);
                }
            }
            // The Viewing row: its x goes back to the folder from before; anywhere else on it lists what's viewed.
            if let Some((strip, close)) = SHARED.with(|s| s.borrow().geometry.viewing) {
                let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                if inside(strip) {
                    push(if inside(close) {
                        Event::CloseViewing
                    } else {
                        Event::AllOpen
                    });
                    push(Event::TakeKeys(true));
                    return LRESULT(0);
                }
            }
            // The address bar: a folder of the path, its "…", or the field.
            if address::click(h, x, y) {
                return LRESULT(0);
            }
            // The slider and the edges only change sizes: a name being typed stays, with the keyboard.
            let typing = SHARED.with(|s| s.borrow().renaming.is_some());
            if on_slider(x, y) {
                SHARED.with(|s| s.borrow_mut().resize = Some(Resize::Slider));
                let _ = SetCapture(h);
                set_size(size_at(x));
                if !typing {
                    push(Event::TakeKeys(true));
                    give_back_keyboard();
                }
                return LRESULT(0);
            }
            match resize_at(x, y) {
                Some(r) => {
                    SHARED.with(|s| s.borrow_mut().resize = Some(r));
                    let _ = SetCapture(h);
                }
                None => push(Event::TakeKeys(true)),
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // Over the slider, or anywhere with Ctrl, the wheel sizes the pictures; it never reaches the photo behind.
            let mut p = point_of(lp);
            let mut at = POINT { x: p.0, y: p.1 };
            let _ = ScreenToClient(h, &mut at);
            p = (at.x, at.y);
            if loword(wp.0) & MK_CONTROL != 0 || on_slider(p.0, p.1) {
                step_size(f32::from(hiword(wp.0) as u16 as i16) / 120.0);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point_of(lp);
            // A name of the address bar lights up under the pointer.
            let over = address::hit(x, y);
            if SHARED.with(|s| std::mem::replace(&mut s.borrow_mut().crumb_hover, over)) != over {
                let bar = SHARED.with(|s| s.borrow().geometry.title);
                let _ = InvalidateRect(Some(h), Some(&bar), false);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            let (resize, scale) = SHARED.with(|s| (s.borrow().resize, s.borrow().scale.max(0.1)));
            match resize {
                Some(Resize::Edge { x: from, width }) => {
                    push(Event::Width((f64::from(width + x - from) / scale) as f32));
                }
                Some(Resize::Split { x: from, width }) => {
                    SHARED.with(|s| s.borrow_mut().tree_width = Some(width + x - from));
                    // The app lays it out on its next turn, which this message brings.
                }
                Some(Resize::Slider) => set_size(size_at(x)),
                None => {}
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            // A drag of the edge or the split has ended: the width it left is kept.
            let (resize, scale) = SHARED.with(|s| (s.borrow().resize, s.borrow().scale.max(0.1)));
            if msg == WM_LBUTTONUP {
                let (x, _) = point_of(lp);
                let points = |w: i32| (f64::from(w) / scale) as f32;
                match resize {
                    Some(Resize::Edge { x: from, width }) => push(Event::KeepWidths {
                        pane: Some(points(width + x - from).max(browse_pane::LEAST)),
                        sidebar: None,
                    }),
                    // What the pane leaves the list decides how wide the sidebar is: it's kept as it's laid out.
                    Some(Resize::Split { .. }) => SHARED.with(|s| s.borrow_mut().keep_split = true),
                    _ => {}
                }
            }
            SHARED.with(|s| s.borrow_mut().resize = None);
            if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            return LRESULT(0);
        }
        // The pane itself never keeps the keyboard: it passes no keys on. A field hidden while typed in hands it here.
        WM_SETFOCUS => {
            let _ = PostMessageW(Some(h), WM_APP_BOUNCE, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if SHARED.with(|s| s.borrow_mut().crumb_hover.take()).is_some() {
                let bar = SHARED.with(|s| s.borrow().geometry.title);
                let _ = InvalidateRect(Some(h), Some(&bar), false);
            }
        }
        WM_APP_LATE => {
            // SAFETY: the box `drop::Asking::go` posted, once.
            drop::arrived(lp.0);
            return LRESULT(0);
        }
        WM_APP_FIELD_HOOK => {
            let edit = HWND(wp.0 as *mut core::ffi::c_void);
            if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(edit)).as_bool() {
                let _ = SetWindowSubclass(edit, Some(name_field_proc), 9, 0);
                // A Ctrl+Backspace that came before this was put on wrote U+007F: it takes its word, as it would have.
                scrub_ctrl_backspace(edit);
            }
            return LRESULT(0);
        }
        WM_APP_BOUNCE => {
            // A field being typed in keeps the keyboard, and so does one waiting to open again: a key typed meanwhile goes
            // into it, by way of the list, not to the photo.
            let (root, renaming) = SHARED.with(|s| {
                let s = s.borrow();
                (s.root, s.renaming.is_some() || s.reopen.is_some())
            });
            if !renaming {
                set_focus(hwnd(root));
                // And the list is told at once that it still has the keys, if it has: after a double-click between two
                // headings there may be no sync to do it (Armin). The next sync tells it again in any case.
                let (list, told) = SHARED.with(|s| (s.borrow().list, s.borrow().told_keys));
                if told == Some(true) {
                    SHARED.with(|s| s.borrow_mut().pretending = true);
                    send(hwnd(list), WM_SETFOCUS, 0, 0);
                    SHARED.with(|s| s.borrow_mut().pretending = false);
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// What a tooltip says, by its tool: the View button, or the Viewing row's x.
fn tip_text(id: usize) -> String {
    SHARED.with(|s| {
        let s = s.borrow();
        if let Some((_, words)) = s.nav_tips.iter().find(|(b, _)| *b == id as isize) {
            return words.to_string();
        }
        if id as isize == s.viewed_button && s.viewed_button != 0 {
            return s.viewed_tip.clone().unwrap_or_default();
        }
        if let Some(n) = TIP_CHECKED.iter().position(|&t| t == id) {
            let Some(bar) = &s.checked_bar else {
                return String::new();
            };
            let all_here = blaze_app_core::app_core_impl::browse_checked::ALL_IN_HERE;
            return match n {
                0 | 1 => bar
                    .put
                    .as_ref()
                    .map_or_else(|| all_here.to_string(), |p| p[n].clone()),
                2 => bar.trash.clone(),
                _ => "Uncheck All".to_string(),
            };
        }
        if id == TIP_CLOSE_VIEWING {
            return match &s.viewing_from {
                Some(from) => format!("Close these and go back to \u{201C}{from}\u{201D}"),
                None => "Close these".to_string(),
            };
        }
        s.opens_tip.clone()
    })
}

/// The Viewing row above the sidebar, as the Mac has it: the stack in the accent, "Viewing" in grey, what's viewed in the
/// text colour, its x always there, a thin line below, and grey behind it while Browse lists them.
/// `line`: the line below it, when the Checked row isn't: the two are one block with one line below both, as on the Mac.
unsafe fn paint_viewing(hdc: HDC, strip: RECT, x: RECT, dark: bool, line: Option<HBRUSH>) {
    let (row, scale, font) = SHARED.with(|s| {
        let s = s.borrow();
        (s.viewing_row.clone(), s.scale, s.font)
    });
    let Some((name, here)) = row else {
        return;
    };
    let c = colors(dark);
    let px = |points: f64| (points * scale).round() as i32;
    let back = CreateSolidBrush(rgb(c.back));
    FillRect(hdc, &strip, back);
    let _ = DeleteObject(HGDIOBJ(back.0));
    let inner = RECT {
        left: strip.left + px(5.0),
        top: strip.top + px(4.0),
        right: strip.right - px(5.0),
        bottom: strip.bottom - px(4.0),
    };
    if here {
        let round = px(6.0);
        smooth_round_rect(hdc, inner, round / 2, c.hover, None);
    }
    let icon = RECT {
        left: inner.left + px(4.0),
        right: inner.left + px(22.0),
        ..inner
    };
    let line_of_words = beside::Line::of(hdc, font);
    let icon_place = line_of_words.beside(icon, px(14.0));
    draw_icon(
        hdc,
        icon_place,
        px(14.0),
        accent(),
        blaze_ui::icon::Icon::Images,
    );
    SetBkMode(hdc, TRANSPARENT);
    let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    let mut words = RECT {
        left: icon.right + px(5.0),
        right: x.left - px(2.0),
        ..inner
    };
    let flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    let lead = wide("Viewing");
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &lead[..lead.len() - 1], &mut size);
    let both = size.cx + px(4.0) + {
        let n = wide(&name);
        let mut s2 = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &n[..n.len() - 1], &mut s2);
        s2.cx
    };
    // "Viewing" first, if both fit; otherwise only what's viewed.
    if both <= words.right - words.left {
        SetTextColor(hdc, rgb(c.dim));
        let mut lead_r = words;
        DrawTextW(hdc, &mut lead.clone()[..lead.len() - 1], &mut lead_r, flags);
        words.left += size.cx + px(4.0);
    }
    SetTextColor(hdc, rgb(c.text));
    let mut n = wide(&name);
    let len = n.len() - 1;
    if len > 0 {
        DrawTextW(
            hdc,
            &mut n[..len],
            &mut words,
            flags | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
        );
    }
    SelectObject(hdc, old);
    let x = line_of_words.beside(x, px(9.0));
    draw_icon(hdc, x, px(9.0), c.dim, blaze_ui::icon::Icon::Xmark);
    if let Some(line) = line {
        let under = RECT {
            top: strip.bottom - 1,
            ..strip
        };
        FillRect(hdc, &under, line);
    }
}

/// The pinned Checked row (JD, 2026-12-31): a check in a disc of the accent, "Checked", how many, and its x, which
/// unchecks all of them at once, with Undo.
unsafe fn paint_checked_pinned(hdc: HDC, strip: RECT, x: RECT, dark: bool, line: HBRUSH) {
    let (row, scale, font) = SHARED.with(|s| {
        let s = s.borrow();
        (s.checked_pinned, s.scale, s.font)
    });
    let Some((count, here)) = row else {
        return;
    };
    let c = colors(dark);
    let px = |points: f64| (points * scale).round() as i32;
    let back = CreateSolidBrush(rgb(c.back));
    FillRect(hdc, &strip, back);
    let _ = DeleteObject(HGDIOBJ(back.0));
    let inner = RECT {
        left: strip.left + px(5.0),
        top: strip.top + px(4.0),
        right: strip.right - px(5.0),
        bottom: strip.bottom - px(4.0),
    };
    if here {
        smooth_round_rect(hdc, inner, px(6.0) / 2, c.hover, None);
    }
    let side = px(14.0);
    let line_of_words = beside::Line::of(hdc, font);
    let disc = RECT {
        left: inner.left + px(6.0),
        right: inner.left + px(6.0) + side,
        ..line_of_words.beside(inner, side)
    };
    draw_disc(hdc, disc, side, accent());
    draw_icon(
        hdc,
        disc,
        (f64::from(side) * 0.56).round() as i32,
        0xFFFFFF,
        blaze_ui::icon::Icon::Check,
    );
    SetBkMode(hdc, TRANSPARENT);
    let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    let flags = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    let mut number = wide(&blaze_app_core::words::number(count));
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &number[..number.len() - 1], &mut size);
    let mut count_r = RECT {
        left: x.left - px(4.0) - size.cx,
        right: x.left - px(4.0),
        ..inner
    };
    SetTextColor(hdc, rgb(c.dim));
    let len = number.len() - 1;
    DrawTextW(hdc, &mut number[..len], &mut count_r, flags | DT_RIGHT);
    SetTextColor(hdc, rgb(c.text));
    let mut words = RECT {
        left: disc.right + px(7.0),
        right: count_r.left - px(4.0),
        ..inner
    };
    let mut name = wide("Checked");
    let len = name.len() - 1;
    DrawTextW(
        hdc,
        &mut name[..len],
        &mut words,
        flags | DT_LEFT | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
    );
    SelectObject(hdc, old);
    let x = line_of_words.beside(x, px(9.0));
    draw_icon(hdc, x, px(9.0), c.dim, blaze_ui::icon::Icon::Xmark);
    let under = RECT {
        top: strip.bottom - 1,
        ..strip
    };
    FillRect(hdc, &under, line);
}

/// Whether a point of the pane is on the size slider, its knob's overhang at the ends included.
fn on_slider(x: i32, y: i32) -> bool {
    SHARED.with(|s| {
        let s = s.borrow();
        let r = s.geometry.slider;
        let pad = (r.bottom - r.top) / 2;
        s.size_range.1 > s.size_range.0
            && x >= r.left - pad
            && x < r.right + pad
            && y >= r.top
            && y < r.bottom
    })
}

/// Which edge a point of the pane is on, to be dragged.
fn resize_at(x: i32, y: i32) -> Option<Resize> {
    SHARED.with(|s| {
        let s = s.borrow();
        let g = s.geometry;
        if x >= g.edge.0 && x < g.edge.1 {
            return Some(Resize::Edge {
                x,
                width: s.pane_width,
            });
        }
        let (a, b) = g.split?;
        (x >= a && x < b && y > g.content_top && y < g.foot.top)
            .then_some(Resize::Split { x, width: a })
    })
}

fn button_clicked(h: HWND, id: usize) {
    match id {
        ID_BACK => push(Event::Back),
        ID_FORWARD => push(Event::Forward),
        ID_UP => push(Event::Up),
        ID_VIEW_FOLDER => push(Event::ViewPicked),
        ID_AS_LIST => push(Event::Layout(Layout::List)),
        ID_AS_GRID => push(Event::Layout(Layout::Grid)),
        ID_SHOW_CURRENT => push(Event::ShowCurrent),
        ID_TYPES => types_menu(h),
        ID_SHOW_ALL => push(Event::AllFiles(true)),
        _ => {}
    }
    // A button press leaves the keys where they are.
    let root = SHARED.with(|s| s.borrow().root);
    // SAFETY: the keyboard back to the main window.
    unsafe {
        set_focus(hwnd(root));
    }
}

thread_local! {
    /// When the menu of types last closed: a click on its button that closed it can reach the button too, and opened it
    /// again (JD, "not every time").
    static TYPES_MENU_CLOSED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Which types of files are listed. Only those the folder has are offered, and a new type is in it by itself.
fn types_menu(pane: HWND) {
    // The click that closed the menu, just now: it stays closed.
    let just = TYPES_MENU_CLOSED
        .with(|c| c.take())
        .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
    if just {
        return;
    }
    let (types, all_files) = SHARED.with(|s| (s.borrow().types.clone(), s.borrow().all_files));
    let none = types.iter().all(|t| !t.2);
    let labels: Vec<String> = types
        .iter()
        .map(|(name, count, _)| format!("{name}\t{}", group(*count)))
        .collect();
    let mut items = Vec::new();
    // Only what Blaze can show, or every file (#411), where there's a choice: not in an archive or an album.
    if let Some(all) = all_files {
        let mark = |on: bool| if on { MF_CHECKED } else { 0 };
        items.push((998, "Viewable Files", mark(!all)));
        items.push((999, "All Files", mark(all)));
        items.push((0, "", 0));
    }
    items.push((1000, "All Types", if none { MF_CHECKED } else { 0 }));
    items.push((0, "", 0));
    for (i, (_, count, on)) in types.iter().enumerate() {
        if *count > 0 || *on {
            items.push((
                1001 + i,
                labels[i].as_str(),
                if *on { MF_CHECKED } else { 0 },
            ));
        }
    }
    let button = SHARED.with(|s| s.borrow().geometry.field);
    let chosen = popup(pane, button.right, button.bottom, &items);
    TYPES_MENU_CLOSED.with(|c| c.set(Some(std::time::Instant::now())));
    let bits = |on: &dyn Fn(usize) -> bool| {
        Media::ALL
            .iter()
            .enumerate()
            .filter(|(i, _)| on(*i))
            .fold(0u32, |b, (_, m)| b | 1 << *m as u32)
    };
    match chosen {
        998 => push(Event::AllFiles(false)),
        999 => push(Event::AllFiles(true)),
        1000 => push(Event::Types(0)),
        n if n > 1000 => {
            let picked = n - 1001;
            push(Event::Types(bits(&|i| types[i].2 != (i == picked))));
        }
        _ => {}
    }
}

/// The list's notifications. `None` for the control's own answer.
unsafe fn list_notify(code: u32, lp: LPARAM) -> Option<isize> {
    match code {
        LVN_GETDISPINFOW => {
            let info = &mut *(lp.0 as *mut NMLVDISPINFOW);
            let item = &mut info.item;
            SHARED.with(|s| {
                let s = s.borrow();
                let Some(row) = s.rows.get(item.iItem.max(0) as usize) else {
                    return;
                };
                if item.mask.0 & LVIF_IMAGE != 0 {
                    item.iImage = if s.grid || s.list_cells {
                        row.cell.unwrap_or(-1)
                    } else {
                        row.icon
                    };
                }
                const LVIF_INDENT: u32 = 0x0010;
                if item.mask.0 & LVIF_INDENT != 0 && !s.grid {
                    // The room before the icon is a folder's arrow's, and the eye's at the photo on screen.
                    let room = s.arrows || MARK == Mark::Eye;
                    item.iIndent = (row.depth + usize::from(room)) as i32;
                }
                if item.mask.0 & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
                    let eye = s.eye_name.as_ref().filter(|e| {
                        e.row == item.iItem.max(0) as usize
                            && row.here
                            && row.folder
                            && e.name == row.name
                    });
                    let text: &[u16] = match item.iSubItem {
                        0 => eye.map_or(&row.name, |e| &e.shown),
                        n => match s.columns.get(n as usize - 1) {
                            Some(Column::Modified) => &row.date,
                            Some(Column::Kind) => &row.kind,
                            Some(Column::Size) => &row.size,
                            None => &[],
                        },
                    };
                    let n = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                    let n = n.min(item.cchTextMax as usize - 1);
                    std::ptr::copy_nonoverlapping(text.as_ptr(), item.pszText.0, n);
                    *item.pszText.0.add(n) = 0;
                }
            });
            Some(0)
        }
        LVN_BEGINLABELEDITW => {
            // Only a field the pane opened; the control never begins one by itself.
            let Some(Renaming::Row {
                text, folder, why, ..
            }) = SHARED.with(|s| s.borrow().renaming.clone())
            else {
                return Some(1);
            };
            let list = hwnd(SHARED.with(|s| s.borrow().list));
            let edit = HWND(send(list, LVM_GETEDITCONTROL, 0, 0) as *mut core::ffi::c_void);
            field_opened(edit, &text, folder, why.as_deref());
            Some(0)
        }
        LVN_ENDLABELEDITW => {
            let info = &*(lp.0 as *const NMLVDISPINFOW);
            let typed = (!info.item.pszText.is_null())
                .then(|| info.item.pszText.to_string().unwrap_or_default());
            let (renaming, own, confirmed, escaped, seen) = SHARED.with(|s| {
                let mut s = s.borrow_mut();
                (
                    s.renaming.take(),
                    s.renaming_name.take(),
                    std::mem::take(&mut s.field_confirmed),
                    std::mem::take(&mut s.field_escaped),
                    s.field_seen.take(),
                )
            });
            let own = own.map(|w| {
                let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
                String::from_utf16_lossy(&w[..n])
            });
            match renaming {
                // Somebody gave the name: it goes to the file itself. What the field showed counts, as the list gives no
                // name for a text that's still what the field began with.
                Some(Renaming::Row { what, text, .. }) if confirmed => {
                    let name = seen.map(|(t, _)| t).or(typed);
                    if let Some(name) = name.filter(|n| *n != own.unwrap_or(text)) {
                        push(Event::Rename { what, name });
                    }
                }
                // The list ended it by itself: nobody gave a name, and the field comes back with what was typed.
                Some(row @ Renaming::Row { .. }) if !escaped => {
                    let (typed, sel) = match seen {
                        Some(seen) => seen,
                        None => (typed.or(own).unwrap_or_default(), 0),
                    };
                    SHARED.with(|s| {
                        s.borrow_mut().reopen = Some(Kept {
                            what: row,
                            typed,
                            sel,
                            tries: 0,
                        })
                    });
                }
                _ => {}
            }
            field_closed();
            Some(0) // the control keeps nothing: the rows are the core's
        }
        LVN_COLUMNCLICK => {
            // A heading that sorts gives a name being typed, as a click elsewhere does. Dragging a heading's edge sends no
            // click, and only changes a size: the field stays.
            give_the_name();
            let nm = &*(lp.0 as *const NMLISTVIEW);
            let by = match nm.iSubItem {
                0 => Some(SortBy::Name),
                n => SHARED.with(|s| s.borrow().columns.get(n as usize - 1).map(|c| c.sort())),
            };
            if let Some(by) = by {
                SHARED.with(|s| s.borrow_mut().sorted_by_click = true);
                push(Event::Sort(by));
            }
            push(Event::TakeKeys(true));
            Some(0)
        }
        // The list says nothing of its own when empty: `paint_empty` draws what's said, legibly in both themes.
        LVN_GETEMPTYMARKUP => Some(0),
        NM_CUSTOMDRAW => Some(list_custom_draw(lp)),
        _ => None,
    }
}

/// The marks of a row: a check on the icon of one that's checked, as Explorer badges its own (OneDrive's, a shortcut's),
/// and a thin outline in the accent round the photo on screen, unless it's all that's selected (the owner, 2026-12-29:
/// the dot that was there went). Both are drawn over the row, so the name keeps its room. And in the list, the arrow of
/// a folder that can be opened there.
unsafe fn list_custom_draw(lp: LPARAM) -> isize {
    let cd = &mut *(lp.0 as *mut NMLVCUSTOMDRAW);
    let row = cd.nmcd.dwItemSpec;
    let (marked, folder, open, grid, arrows, dark, list, small, scale, count, here) =
        SHARED.with(|s| {
            let s = s.borrow();
            let r = s.rows.get(row);
            (
                r.is_some_and(|r| {
                    r.checked || r.here && (MARK == Mark::Eye || !all_selected(&s, row))
                }),
                r.is_some_and(|r| r.folder),
                r.is_some_and(|r| r.open),
                s.grid,
                s.arrows,
                s.dark,
                s.list,
                s.small_icon_font,
                s.scale,
                r.and_then(|r| r.count),
                r.is_some_and(|r| r.here),
            )
        });
    // On a folder's row in the list the eye goes after the name, as in the sidebar's tree; on a file's, before its icon.
    let eye_after_name = here && folder && !grid && MARK == Mark::Eye;
    match cd.nmcd.dwDrawStage.0 {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT,
        CDDS_POSTPAINT => {
            paint_box(hwnd(list), cd.nmcd.hdc, dark);
            CDRF_DODEFAULT
        }
        CDDS_ITEMPREPAINT if marked || (folder && (arrows && !grid || count.is_some())) => {
            if eye_after_name {
                fit_eye_name(cd.nmcd.hdc, hwnd(list), row, scale);
            }
            CDRF_NOTIFYPOSTPAINT
        }
        CDDS_ITEMPOSTPAINT => {
            let mut icon = RECT {
                left: LVIR_ICON,
                ..Default::default()
            };
            send(
                hwnd(list),
                LVM_GETITEMRECT,
                row,
                &mut icon as *mut _ as isize,
            );
            let hdc = cd.nmcd.hdc;
            let c = colors(dark);
            // No arrow for a folder known to be empty (JD: it opened onto nothing), unless it's open, to be closed.
            if folder && arrows && !grid && (count != Some(0) || open) {
                let side = icon.bottom - icon.top;
                let mut at = RECT {
                    left: icon.left - side,
                    right: icon.left,
                    ..icon
                };
                let glyph = wide(if open { "\u{E70D}" } else { "\u{E76C}" });
                // Its room cleared to the row's own ground first (sampled at a corner, hovered or selected or not): drawn
                // again over itself at every repaint, as a hover makes, its edges added up and it looked brighter (JD).
                let ground = windows::Win32::Graphics::Gdi::GetPixel(hdc, at.left + 1, at.top + 1);
                if ground.0 != u32::MAX {
                    let brush = CreateSolidBrush(ground);
                    FillRect(hdc, &at, brush);
                    let _ = DeleteObject(HGDIOBJ(brush.0));
                }
                let old = SelectObject(hdc, HGDIOBJ(small as *mut core::ffi::c_void));
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, rgb(c.dim));
                let n = glyph.len() - 1;
                DrawTextW(
                    hdc,
                    &mut glyph.clone()[..n],
                    &mut at,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(hdc, old);
            }
            if marked {
                let (here, checked) = SHARED.with(|s| {
                    let s = s.borrow();
                    s.rows.get(row).map_or((false, false), |r| {
                        (
                            r.here && (MARK == Mark::Eye || !all_selected(&s, row)),
                            r.checked,
                        )
                    })
                });
                if here && eye_after_name {
                    let font = SHARED.with(|s| s.borrow().icon_font);
                    let width = SHARED.with(|s| {
                        s.borrow()
                            .eye_name
                            .as_ref()
                            .filter(|e| e.row == row)
                            .map(|e| e.width)
                    });
                    if let Some(width) = width {
                        paint_eye_after(hdc, hwnd(list), row, width, dark, scale, font);
                    }
                } else if here && MARK == Mark::Eye {
                    let (font, picture) = SHARED.with(|s| {
                        let s = s.borrow();
                        (s.icon_font, s.rows.get(row).and_then(|r| r.picture))
                    });
                    // In the grid, the picture's own corner: it's scaled into the middle of its square cell.
                    let at = match (grid, picture) {
                        (true, Some((w, h))) if w > 0 && h > 0 => {
                            let edge = (icon.right - icon.left).min(icon.bottom - icon.top) as f64;
                            let fit = (edge / f64::from(w.max(h))).min(1.0);
                            let (pw, ph) =
                                ((f64::from(w) * fit) as i32, (f64::from(h) * fit) as i32);
                            let left = icon.left + (icon.right - icon.left - pw) / 2;
                            let top = icon.top + (icon.bottom - icon.top - ph) / 2;
                            RECT {
                                left,
                                top,
                                right: left + pw,
                                bottom: top + ph,
                            }
                        }
                        _ => icon,
                    };
                    paint_eye(hdc, at, grid, dark, scale, font);
                }
                if here && MARK == Mark::Outline {
                    // Round the row in the list, from where its highlight begins (after the indent), round the picture
                    // in the grid.
                    let mut r = RECT {
                        left: if grid { LVIR_ICON } else { LVIR_BOUNDS },
                        ..Default::default()
                    };
                    send(hwnd(list), LVM_GETITEMRECT, row, &mut r as *mut _ as isize);
                    if !grid {
                        r.left = r.left.max(icon.left - ((2.0 * scale).round() as i32));
                    }
                    let width = ((1.5 * scale).round() as i32).max(1);
                    let brush = CreateSolidBrush(rgb(accent()));
                    for edge in [
                        RECT {
                            bottom: r.top + width,
                            ..r
                        },
                        RECT {
                            top: r.bottom - width,
                            ..r
                        },
                        RECT {
                            right: r.left + width,
                            ..r
                        },
                        RECT {
                            left: r.right - width,
                            ..r
                        },
                    ] {
                        FillRect(hdc, &edge, brush);
                    }
                    let _ = DeleteObject(HGDIOBJ(brush.0));
                }
                let side = if grid {
                    (22.0 * scale) as i32
                } else {
                    ((icon.bottom - icon.top) * 3 / 5).clamp(8, (14.0 * scale) as i32)
                };
                let (x, y) = (icon.right - side, icon.bottom - side);
                if checked {
                    let at = RECT {
                        left: x,
                        top: y,
                        right: x + side,
                        bottom: y + side,
                    };
                    ringed_disc(hdc, at, side, accent(), c.back, scale);
                    // A larger share of a small badge, or the check is too thin to see in the list.
                    let share = if side < (20.0 * scale) as i32 {
                        0.68
                    } else {
                        0.56
                    };
                    let check = (side as f64 * share).round() as i32;
                    draw_icon(hdc, at, check, 0xFFFFFF, blaze_ui::icon::Icon::Check);
                }
            }
            if let Some(n) = count.filter(|_| folder) {
                paint_count(hdc, hwnd(list), row, icon, grid, n, dark, scale, small);
            }
            CDRF_DODEFAULT
        }
        _ => CDRF_DODEFAULT,
    }
}

/// The room the eye takes after a name: its glyph and the gap before it.
fn eye_room(scale: f64) -> i32 {
    (22.0 * scale) as i32
}

/// The name of the folder's row with the eye as it can be shown: shortened at the end, as the list itself does, when the
/// eye after it wouldn't fit in the name's column otherwise (the owner, 2026-12-30). `hdc` has the list's font.
unsafe fn fit_eye_name(hdc: HDC, list: HWND, row: usize, scale: f64) {
    let Some(name) = SHARED.with(|s| s.borrow().rows.get(row).map(|r| r.name.clone())) else {
        return;
    };
    let mut label = RECT {
        top: 0,
        left: LVIR_LABEL,
        ..Default::default()
    };
    send(list, LVM_GETSUBITEMRECT, row, &mut label as *mut _ as isize);
    let pad = (6.0 * scale) as i32;
    let room = label.right - label.left - pad * 2 - eye_room(scale);
    let len = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
    let (shown, width) = fit_end(&name[..len], room, |s| {
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, s, &mut size);
        size.cx
    });
    let mut shown = shown;
    shown.push(0);
    SHARED.with(|s| {
        s.borrow_mut().eye_name = Some(EyeName {
            row,
            name,
            shown,
            width,
        })
    });
}

/// `text` as it fits in `room`, with an ellipsis at the end when it doesn't, and its width.
fn fit_end(text: &[u16], room: i32, measure: impl Fn(&[u16]) -> i32) -> (Vec<u16>, i32) {
    let whole = measure(text);
    if whole <= room {
        return (text.to_vec(), whole);
    }
    let mut keep = text.len();
    while keep > 0 {
        keep -= 1;
        // Not between the halves of a pair that makes one character.
        if (0xDC00..=0xDFFF).contains(&text[keep]) {
            continue;
        }
        let mut short = text[..keep].to_vec();
        short.push(0x2026);
        let w = measure(&short);
        if w <= room {
            return (short, w);
        }
    }
    let short = vec![0x2026];
    let w = measure(&short);
    (short, w)
}

/// The eye right after a folder's name in the list, whose shown name is `width` wide.
unsafe fn paint_eye_after(
    hdc: HDC,
    list: HWND,
    row: usize,
    width: i32,
    dark: bool,
    scale: f64,
    font: isize,
) {
    let mut label = RECT {
        top: 0,
        left: LVIR_LABEL,
        ..Default::default()
    };
    send(list, LVM_GETSUBITEMRECT, row, &mut label as *mut _ as isize);
    // The list begins the name about 2 points into its column.
    let left = label.left + (2.0 * scale) as i32 + width + (2.0 * scale) as i32;
    let at = RECT {
        left,
        right: (left + (18.0 * scale) as i32).min(label.right),
        ..label
    };
    let _ = font;
    draw_eye(hdc, at, (13.0 * scale).round() as i32, colors(dark).text);
}

/// What's said instead of rows ([`NativePane::words`]): near the top of the list, centred, in the dim text colour, as
/// Explorer says "This folder is empty". Nothing while there are rows.
unsafe fn paint_empty(list: HWND) {
    let (text, has_rows, dark, font, scale, header, offers, field) = SHARED.with(|s| {
        let s = s.borrow();
        (
            s.empty.clone(),
            !s.rows.is_empty(),
            s.dark,
            s.font,
            s.scale,
            s.header,
            s.offers_all,
            s.geometry.field,
        )
    });
    let show_all = windows::Win32::UI::WindowsAndMessaging::GetDlgItem(
        windows::Win32::UI::WindowsAndMessaging::GetParent(list).ok(),
        ID_SHOW_ALL as i32,
    )
    .unwrap_or_default();
    let n = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    if has_rows || n == 0 {
        let _ = show_window(show_all, SW_HIDE);
        return;
    }
    let mut client = RECT::default();
    let _ = GetClientRect(list, &mut client);
    let mut head = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd(header), &mut head);
    let top = if windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd(header)).as_bool() {
        head.bottom - head.top
    } else {
        0
    };
    let px = |points: f64| (points * scale).round() as i32;
    let mut r = RECT {
        left: client.left + px(16.0),
        right: client.right - px(16.0),
        top: top + px(20.0),
        bottom: client.bottom,
    };
    let hdc = windows::Win32::Graphics::Gdi::GetDC(Some(list));
    let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, rgb(colors(dark).dim));
    let mut t = text[..n].to_vec();
    let flags = DT_CENTER | DT_NOPREFIX | windows::Win32::Graphics::Gdi::DT_WORDBREAK;
    // The columns' lines run through where it goes: a patch of the background under it first.
    let mut size = r;
    DrawTextW(
        hdc,
        &mut t,
        &mut size,
        flags | windows::Win32::Graphics::Gdi::DT_CALCRECT,
    );
    let (w, h) = (size.right - size.left, size.bottom - size.top);
    let mid = (r.left + r.right) / 2;
    let patch = RECT {
        left: mid - w / 2 - px(8.0),
        right: mid + w / 2 + px(8.0),
        top: r.top - px(4.0),
        bottom: r.top + h + px(4.0),
    };
    let back = CreateSolidBrush(rgb(colors(dark).back));
    FillRect(hdc, &patch, back);
    let _ = DeleteObject(HGDIOBJ(back.0));
    DrawTextW(hdc, &mut t, &mut r, flags);
    // Show all files, under the words (#411): as wide as its words and some room, as high as the filter field.
    if offers {
        let words = wide_no_nul(SHOW_ALL);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &words, &mut size);
        let bh = (field.bottom - field.top).max(px(28.0));
        let bw = size.cx + px(32.0);
        let mut at = POINT {
            x: mid - bw / 2,
            y: patch.bottom + px(12.0),
        };
        let _ = windows::Win32::Graphics::Gdi::MapWindowPoints(
            Some(list),
            windows::Win32::UI::WindowsAndMessaging::GetParent(list).ok(),
            std::slice::from_mut(&mut at),
        );
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            show_all,
            Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOP),
            at.x,
            at.y,
            bw,
            bh,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE
                | windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
        );
    } else {
        let _ = show_window(show_all, SW_HIDE);
    }
    SelectObject(hdc, old);
    windows::Win32::Graphics::Gdi::ReleaseDC(Some(list), hdc);
}

/// The words of the button under an empty list's words (#411), as the Mac and the other pane have them.
const SHOW_ALL: &str = "Show all files";

fn wide_no_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The eye at the photo on screen: in the list in the room before the icon, in the text's colour; in the grid a round
/// badge at the picture's lower left, white on dark, as the check is at its lower right.
unsafe fn paint_eye(hdc: HDC, icon: RECT, grid: bool, dark: bool, scale: f64, font: isize) {
    if grid {
        let side = (22.0 * scale) as i32;
        let (x, y) = (icon.left, icon.bottom - side);
        let at = RECT {
            left: x,
            top: y,
            right: x + side,
            bottom: y + side,
        };
        ringed_disc(hdc, at, side, 0x2B2B2B, colors(dark).back, scale);
        let r = RECT {
            left: x,
            top: y,
            right: x + side,
            bottom: y + side,
        };
        draw_eye(hdc, r, (side as f64 * 0.6).round() as i32, 0xFFFFFF);
    } else {
        let side = icon.bottom - icon.top;
        let room = (16.0 * scale).round() as i32;
        let r = RECT {
            left: icon.left - room.min(side),
            right: icon.left,
            ..icon
        };
        draw_eye(hdc, r, (13.0 * scale).round() as i32, colors(dark).text);
    }
    let _ = font;
}

/// How much is in a folder, in grey: at the end of its name's column when there's room after the name, and on its icon
/// in the grid (the owner, 2026-12-29). In the list without room it isn't shown: on a list's small icon it was a tiny,
/// hardly legible number that made the icon look broken (JD, 2026-12-30). The name is never shortened for it: the control cuts the name at
/// the column's width, whatever the number is.
#[allow(clippy::too_many_arguments)]
unsafe fn paint_count(
    hdc: HDC,
    list: HWND,
    row: usize,
    icon: RECT,
    grid: bool,
    n: usize,
    dark: bool,
    scale: f64,
    small: isize,
) {
    let c = colors(dark);
    let words: Vec<u16> = group(n).encode_utf16().collect();
    SetBkMode(hdc, TRANSPARENT);
    let measure = |s: &[u16]| {
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, s, &mut size);
        size.cx
    };
    if !grid {
        // The name's column, and how much of it the name takes.
        let mut label = RECT {
            top: 0,
            left: LVIR_LABEL,
            ..Default::default()
        };
        send(list, LVM_GETSUBITEMRECT, row, &mut label as *mut _ as isize);
        let name = SHARED.with(|s| {
            s.borrow()
                .rows
                .get(row)
                .map(|r| r.name.clone())
                .unwrap_or_default()
        });
        let name_len = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
        let pad = (6.0 * scale) as i32;
        let (mut name_w, count_w) = (measure(&name[..name_len]), measure(&words));
        // A folder with the eye after its name: the eye's room too.
        let eye = SHARED.with(|s| {
            s.borrow()
                .eye_name
                .as_ref()
                .filter(|e| e.row == row && e.name == name)
                .map(|e| e.width)
        });
        if let Some(width) = eye {
            name_w = width + eye_room(scale);
        }
        if label.left + pad + name_w + pad * 2 + count_w <= label.right - pad {
            SetTextColor(hdc, rgb(c.dim));
            let mut r = RECT {
                left: label.right - pad - count_w,
                right: label.right - pad,
                ..label
            };
            let mut w = words.clone();
            DrawTextW(
                hdc,
                &mut w,
                &mut r,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        return;
    }
    // On the icon in the grid: a small grey label at its lower right, on the background so that it can be read.
    let old = SelectObject(hdc, HGDIOBJ(small as *mut core::ffi::c_void));
    let side = if grid {
        (icon.right - icon.left).min(icon.bottom - icon.top) * 3 / 5
    } else {
        icon.bottom - icon.top
    };
    let (cx, cy) = ((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
    let inner = RECT {
        left: cx - side / 2,
        top: cy - side / 2,
        right: cx + side / 2,
        bottom: cy + side / 2,
    };
    let w = measure(&words) + (4.0 * scale) as i32;
    let h = ((icon.bottom - icon.top).min((16.0 * scale) as i32)).max(1);
    let mut r = RECT {
        left: inner.right - w,
        top: inner.bottom - h,
        right: inner.right + (2.0 * scale) as i32,
        bottom: inner.bottom,
    };
    let back = CreateSolidBrush(rgb(c.back));
    FillRect(hdc, &r, back);
    let _ = DeleteObject(HGDIOBJ(back.0));
    SetTextColor(hdc, rgb(c.dim));
    let mut w2 = words;
    DrawTextW(
        hdc,
        &mut w2,
        &mut r,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old);
}

/// Whether a row is the only one selected, when the photo on screen needs no outline.
fn all_selected(s: &Shared, row: usize) -> bool {
    s.selected_count == 1 && s.rows.get(row).is_some_and(|r| r.selected)
}

/// A field opened for a name: the words in it, the part before the ending selected as in Explorer (all of a folder's),
/// and why the core refused it last time, if it did.
pub(super) unsafe fn field_opened(edit: HWND, text: &str, folder: bool, why: Option<&str>) {
    if edit.is_invalid() {
        return;
    }
    // Dark in the dark, as the filter is: its colours come from the parent's WM_CTLCOLOREDIT.
    if SHARED.with(|s| s.borrow().dark) {
        crate::darkmode::allow_for_window(edit.0 as isize);
        let _ = SetWindowTheme(edit, w!("DarkMode_CFD"), PCWSTR::null());
    }
    let in_front = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
        == windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            edit,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        );
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.field_confirmed = false;
        s.field_escaped = false;
        s.field_seen = None;
        s.field_in_front = in_front;
    });
    // Later, not now: the list puts its own window procedure on the field after this, and that one ends the field at
    // Return before ours would hear of it. Posted, it's there before the next key (put on now, it stays under the list's
    // even when put on again later, and Return gave no name).
    let pane = SHARED.with(|s| s.borrow().pane);
    let _ = PostMessageW(
        Some(hwnd(pane)),
        WM_APP_FIELD_HOOK,
        WPARAM(edit.0 as usize),
        LPARAM(0),
    );
    let _ = set_window_text(edit, PCWSTR(wide(text).as_ptr()));
    let end = match text.rfind('.') {
        Some(dot) if !folder && dot > 0 => text[..dot].encode_utf16().count(),
        _ => text.encode_utf16().count(),
    };
    send(edit, EM_SETSEL, 0, end as isize);
    // Seen like this from the start: if the list ends it before a key is pressed, it comes back with the name selected.
    SHARED.with(|s| s.borrow_mut().field_seen = Some((text.to_string(), (end as isize) << 16)));
    if let Some(why) = why {
        balloon(edit, Some(why));
    }
}

/// The colours of a field for a name, as the filter's: the field's own in the dark, the system's in the light.
pub(super) unsafe fn field_colors(hdc: HDC) -> isize {
    let (dark, brush) = SHARED.with(|s| (s.borrow().dark, s.borrow().field_brush));
    let c = colors(dark);
    SetTextColor(hdc, rgb(c.text));
    windows::Win32::Graphics::Gdi::SetBkColor(hdc, rgb(c.field));
    brush
}

/// The name in the field changed: what's wrong with it is said beside it, and goes when it's right again.
pub(super) fn field_changed(edit: HWND) {
    let text = text_of(edit);
    balloon(edit, blaze_app_core::name_trouble(&text));
}

/// The field closed: the keys are the main window's again.
pub(super) fn field_closed() {
    let pane = SHARED.with(|s| s.borrow().pane);
    // SAFETY: a message to our own window.
    unsafe {
        let _ = PostMessageW(Some(hwnd(pane)), WM_APP_BOUNCE, WPARAM(0), LPARAM(0));
    }
}

/// A balloon beside a field with why its name can't be, or none.
pub(super) fn balloon(edit: HWND, why: Option<&str>) {
    #[repr(C)]
    struct EditBalloonTip {
        size: u32,
        title: PCWSTR,
        text: PCWSTR,
        icon: i32,
    }
    match why {
        Some(why) => {
            let (title, text) = (wide("Can't be named that"), wide(why));
            let tip = EditBalloonTip {
                size: std::mem::size_of::<EditBalloonTip>() as u32,
                title: PCWSTR(title.as_ptr()),
                text: PCWSTR(text.as_ptr()),
                icon: 3, // TTI_ERROR
            };
            send(edit, EM_SHOWBALLOONTIP, 0, &tip as *const _ as isize);
        }
        None => {
            send(edit, EM_HIDEBALLOONTIP, 0, 0);
        }
    }
}

/// A point of the list in its content's pixels: where it would be with nothing scrolled.
fn to_content(list: HWND, p: POINT) -> POINT {
    let grid = SHARED.with(|s| s.borrow().grid);
    if grid {
        let mut origin = POINT::default();
        send(list, LVM_GETORIGIN, 0, &mut origin as *mut _ as isize);
        return POINT {
            x: p.x + origin.x,
            y: p.y + origin.y,
        };
    }
    let (top, height, y0) = list_lines(list);
    POINT {
        x: p.x,
        y: p.y - y0 + top as i32 * height,
    }
}

/// The list's first row in sight, the rows' height, and where that row begins in the client.
fn list_lines(list: HWND) -> (usize, i32, i32) {
    let top = send(list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
    let mut r = RECT {
        left: LVIR_BOUNDS,
        ..Default::default()
    };
    send(list, LVM_GETITEMRECT, top, &mut r as *mut _ as isize);
    (top, (r.bottom - r.top).max(1), r.top)
}

/// The pointer moved while a box is drawn: the rows inside it are selected, and the box is drawn anew.
fn draw_box(list: HWND, at: POINT) {
    let Some(mut b) = SHARED.with(|s| s.borrow().boxing) else {
        return;
    };
    // SAFETY: system metrics.
    let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
    let here = to_content(list, at);
    b.drawn |= (here.x - b.from.x).abs() > dx || (here.y - b.from.y).abs() > dy;
    b.to = at;
    SHARED.with(|s| s.borrow_mut().boxing = Some(b));
    if !b.drawn {
        return;
    }
    let (version, count, grid, columns, cell) = SHARED.with(|s| {
        let s = s.borrow();
        (
            s.version,
            s.rows.len(),
            s.grid,
            s.grid_columns.max(1),
            s.grid_cell,
        )
    });
    let (lo, hi) = (
        POINT {
            x: b.from.x.min(here.x),
            y: b.from.y.min(here.y),
        },
        POINT {
            x: b.from.x.max(here.x),
            y: b.from.y.max(here.y),
        },
    );
    let rows = if grid {
        box_cells(lo, hi, cell, columns, count)
    } else {
        let (_, height, _) = list_lines(list);
        let first = (lo.y.max(0) / height) as usize;
        let last = (hi.y.max(0) / height) as usize;
        if count == 0 || first >= count {
            Vec::new()
        } else {
            std::iter::once(first..(last + 1).min(count)).collect()
        }
    };
    push(Event::PickRows {
        version,
        rows,
        keep: b.keep,
    });
    // SAFETY: repaint our own control.
    unsafe {
        let _ = InvalidateRect(Some(list), None, false);
    }
}

/// The box being drawn over the rows, as Explorer draws it: the accent, faint inside and solid at its edge.
unsafe fn paint_box(list: HWND, hdc: HDC, dark: bool) {
    let Some(b) = SHARED.with(|s| s.borrow().boxing).filter(|b| b.drawn) else {
        return;
    };
    // Where it began, back in the list's client pixels as it's scrolled now.
    let start = {
        let here = to_content(list, POINT::default());
        POINT {
            x: b.from.x - here.x,
            y: b.from.y - here.y,
        }
    };
    let r = RECT {
        left: start.x.min(b.to.x),
        top: start.y.min(b.to.y),
        right: start.x.max(b.to.x) + 1,
        bottom: start.y.max(b.to.y) + 1,
    };
    let color = accent();
    // A pixel of the accent, a quarter covering, stretched over the box.
    let alpha: u32 = if dark { 0x50 } else { 0x40 };
    let premultiplied = |c: u32| c * alpha / 255;
    let (red, green, blue) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    let pixel = (alpha << 24)
        | (premultiplied(red) << 16)
        | (premultiplied(green) << 8)
        | premultiplied(blue);
    let info = windows::Win32::Graphics::Gdi::BITMAPINFO {
        bmiHeader: windows::Win32::Graphics::Gdi::BITMAPINFOHEADER {
            biSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32,
            biWidth: 1,
            biHeight: 1,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let Ok(dot) = windows::Win32::Graphics::Gdi::CreateDIBSection(
        Some(hdc),
        &info,
        windows::Win32::Graphics::Gdi::DIB_RGB_COLORS,
        &mut bits,
        None,
        0,
    ) else {
        return;
    };
    *(bits as *mut u32) = pixel;
    let mem = windows::Win32::Graphics::Gdi::CreateCompatibleDC(Some(hdc));
    let old = SelectObject(mem, HGDIOBJ(dot.0));
    let blend = windows::Win32::Graphics::Gdi::BLENDFUNCTION {
        BlendOp: 0, // AC_SRC_OVER
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: 1, // AC_SRC_ALPHA
    };
    let _ = windows::Win32::Graphics::Gdi::AlphaBlend(
        hdc,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        mem,
        0,
        0,
        1,
        1,
        blend,
    );
    SelectObject(mem, old);
    let _ = windows::Win32::Graphics::Gdi::DeleteDC(mem);
    let _ = DeleteObject(HGDIOBJ(dot.0));
    let edge = CreateSolidBrush(rgb(color));
    let _ = windows::Win32::Graphics::Gdi::FrameRect(hdc, &r, edge);
    let _ = DeleteObject(HGDIOBJ(edge.0));
}

/// The grid's cells that a box from `lo` to `hi` (content pixels) touches, as a run for each line: cells of `cell`
/// (first's left and top, then width and height), `columns` to a line.
fn box_cells(
    lo: POINT,
    hi: POINT,
    cell: (i32, i32, i32, i32),
    columns: usize,
    count: usize,
) -> Vec<std::ops::Range<usize>> {
    let (x0, y0, w, h) = cell;
    if w <= 0 || h <= 0 || count == 0 || hi.x < x0 || hi.y < y0 {
        return Vec::new();
    }
    let col = |x: i32| (((x - x0).max(0) / w) as usize).min(columns - 1);
    let line = |y: i32| ((y - y0).max(0) / h) as usize;
    let (c0, c1) = (col(lo.x), col(hi.x));
    if lo.x - x0 >= w * columns as i32 {
        return Vec::new(); // right of every column
    }
    let mut runs = Vec::new();
    for l in line(lo.y)..=line(hi.y) {
        let start = l * columns + c0;
        if start >= count {
            break;
        }
        runs.push(start..(l * columns + c1 + 1).min(count));
    }
    runs
}

/// The row under a point of the list, and whether it was the arrow of a folder.
fn list_hit(h: HWND, x: i32, y: i32) -> Option<(usize, bool)> {
    let mut hit = LVHITTESTINFO {
        pt: POINT { x, y },
        ..Default::default()
    };
    let row = send(h, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
    if row < 0 {
        return None;
    }
    let row = row as usize;
    // A folder known to be empty has no arrow, unless it's open (see the drawing in `custom_draw`).
    let (folder, grid, arrows) = SHARED.with(|s| {
        let s = s.borrow();
        let r = s.rows.get(row);
        (
            r.is_some_and(|r| r.folder && (r.count != Some(0) || r.open)),
            s.grid,
            s.arrows,
        )
    });
    if !folder || grid || !arrows {
        return Some((row, false));
    }
    let mut icon = RECT {
        left: LVIR_ICON,
        ..Default::default()
    };
    send(h, LVM_GETITEMRECT, row, &mut icon as *mut _ as isize);
    let side = icon.bottom - icon.top;
    Some((row, x >= icon.left - side && x < icon.left))
}

/// [`list_proc_body`], with a panic in it caught ([`super::guarded`]).
unsafe extern "system" fn list_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let _pressing = Pressing::on(msg);
    guarded(
        "list_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { list_proc_body(h, msg, wp, lp, id, data) },
    )
}

/// A key that came to the list while its field waits to open again (`Shared::reopen`): letters and Backspace change what
/// was typed, at the caret; Return gives the name; Esc drops the field; other keys do nothing meanwhile. `None` when no
/// field waits, or for another message.
fn key_for_waiting_field(msg: u32, wp: WPARAM) -> Option<LRESULT> {
    use windows::Win32::UI::WindowsAndMessaging::WM_KEYUP;
    if !matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_CHAR) {
        return None;
    }
    let waits = SHARED.with(|s| {
        matches!(
            s.borrow().reopen,
            Some(Kept {
                what: Renaming::Row { .. },
                ..
            })
        )
    });
    if !waits {
        return None;
    }
    const VK_RETURN: usize = 0x0D;
    const VK_ESCAPE: usize = 0x1B;
    const VK_TAB: usize = 0x09;
    match msg {
        // Return and Tab give the name, as in the open field.
        WM_KEYDOWN if wp.0 == VK_RETURN || wp.0 == VK_TAB => give_the_name(),
        WM_KEYDOWN if wp.0 == VK_ESCAPE => SHARED.with(|s| s.borrow_mut().reopen = None),
        // A letter beyond the first 65,536 comes as two halves: the first waits for the second.
        WM_CHAR => SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let unit = wp.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                s.half_key = Some(unit);
                return;
            }
            let letter = match s.half_key.take() {
                Some(high) if (0xDC00..0xE000).contains(&unit) => vec![high, unit],
                _ => vec![unit],
            };
            if let Some(kept) = s.reopen.as_mut() {
                kept.typed_key(&letter);
            }
        }),
        _ => {}
    }
    Some(LRESULT(0))
}

/// Ctrl+Backspace in an edit control: the selection, or the word before the caret, goes. The control itself put an
/// invisible U+007F in its text (Armin). `true`: the key was this one.
pub(super) unsafe fn delete_word(h: HWND, msg: u32, wp: WPARAM, path: bool) -> bool {
    if msg != WM_CHAR || wp.0 != 0x7F {
        return false;
    }
    let text: Vec<u16> = text_of(h).encode_utf16().collect();
    let sel = send(h, EM_GETSEL, 0, 0);
    let (a, b) = ((sel & 0xFFFF) as usize, ((sel >> 16) & 0xFFFF) as usize);
    let from = if a != b {
        a.min(b)
    } else {
        word_start_in(&text, a, path)
    };
    send(h, EM_SETSEL, from, b.max(a) as isize);
    let nothing = [0u16];
    send(h, EM_REPLACESEL, 1, nothing.as_ptr() as isize);
    true
}

/// Each U+007F in a field's text (a Ctrl+Backspace that reached the bare control) taken out, with the word before it.
/// The caret stays where it was, less what went before it (Armin: it stood where the word had been, so the next letter
/// went in front of those typed after).
pub(super) unsafe fn scrub_ctrl_backspace(h: HWND) {
    loop {
        let text: Vec<u16> = text_of(h).encode_utf16().collect();
        let Some(at) = text.iter().position(|&c| c == 0x7F) else {
            return;
        };
        let (start, end) = (word_start(&text, at), at + 1);
        let sel = send(h, EM_GETSEL, 0, 0);
        let (a, b) = ((sel & 0xFFFF) as usize, ((sel >> 16) & 0xFFFF) as usize);
        send(h, EM_SETSEL, start, end as isize);
        let nothing = [0u16];
        send(h, EM_REPLACESEL, 1, nothing.as_ptr() as isize);
        send(
            h,
            EM_SETSEL,
            after_taking(a, start, end),
            after_taking(b, start, end) as isize,
        );
    }
}

/// Where a place in a text is once `start..end` was taken out of it.
fn after_taking(at: usize, start: usize, end: usize) -> usize {
    if at >= end {
        at - (end - start)
    } else {
        at.min(start)
    }
}

/// Where the word before `at` begins, as Ctrl+Backspace takes it in a name: the spaces before the caret, then the letters
/// before those, up to a space or a sign that ends a word in a file's name (`.`, `-`, `_`).
fn word_start(text: &[u16], at: usize) -> usize {
    word_start_in(text, at, false)
}

/// As [`word_start`], and in a `path` a folder's `\\` or `/` ends a word too (the address field).
fn word_start_in(text: &[u16], at: usize, path: bool) -> usize {
    let at = at.min(text.len());
    let ends_a_word =
        |c: u16| matches!(c, 0x20 | 0x2E | 0x2D | 0x5F) || (path && matches!(c, 0x5C | 0x2F));
    let mut i = at;
    while i > 0 && text[i - 1] == 0x20 {
        i -= 1;
    }
    // A folder's `\` (or `/`) goes with the name before it, as in Explorer's address bar: `C:\Users\` leaves `C:\`.
    if path && i > 0 && matches!(text[i - 1], 0x5C | 0x2F) {
        i -= 1;
        while i > 0 && !ends_a_word(text[i - 1]) {
            i -= 1;
        }
        return i;
    }
    if i > 0 && ends_a_word(text[i - 1]) {
        return i - 1;
    }
    while i > 0 && !ends_a_word(text[i - 1]) {
        i -= 1;
    }
    i
}

impl Kept {
    /// What a key does to the text as an edit would: a letter replaces the selection, Backspace removes it or the letter
    /// before the caret. Counted in UTF-16, as the selection is.
    fn typed_key(&mut self, letter: &[u16]) {
        let Some(&unit) = letter.first() else {
            return;
        };
        let mut text: Vec<u16> = self.typed.encode_utf16().collect();
        let a = ((self.sel & 0xFFFF) as usize).min(text.len());
        let b = (((self.sel >> 16) & 0xFFFF) as usize).min(text.len());
        let (from, to) = (a.min(b), a.max(b));
        let caret = match unit {
            // Ctrl+Backspace: the word before the caret, or the selection.
            0x7F => {
                let start = if from < to {
                    from
                } else {
                    word_start(&text, from)
                };
                text.drain(start..to.max(from));
                start
            }
            0x08 if from < to => {
                text.drain(from..to);
                from
            }
            // A letter beyond the first 65,536 is two units: both go (Armin found half of an emoji left in a name).
            0x08 if from > 1
                && (0xDC00..0xE000).contains(&text[from - 1])
                && (0xD800..0xDC00).contains(&text[from - 2]) =>
            {
                text.drain(from - 2..from);
                from - 2
            }
            0x08 if from > 0 => {
                text.remove(from - 1);
                from - 1
            }
            0x08 => from,
            u if u >= 0x20 => {
                text.splice(from..to, letter.iter().copied());
                from + letter.len()
            }
            _ => return,
        };
        self.typed = String::from_utf16_lossy(&text);
        self.sel = (caret as isize) | ((caret as isize) << 16);
    }
}

thread_local! {
    /// The icons' white sprites, by icon and size in pixels.
    static SPRITES: RefCell<std::collections::HashMap<(blaze_ui::icon::Icon, i32), Vec<u8>>> = RefCell::default();
}

/// The eye, Font Awesome's solid one as on the Mac (the owner, 2026-12-30: rather a solid icon, like the Mac's, than
/// Segoe's outline), `side` pixels square, centred in `r`, in `color`.
pub(super) unsafe fn draw_eye(hdc: HDC, r: RECT, side: i32, color: u32) {
    draw_icon(hdc, r, side, color, blaze_ui::icon::Icon::Eye);
}

/// An icon of blaze-ui's (Font Awesome Free solid), `side` pixels square, centred in `r`, in `color`, drawn with GDI.
pub(super) unsafe fn draw_icon(
    hdc: HDC,
    r: RECT,
    side: i32,
    color: u32,
    icon: blaze_ui::icon::Icon,
) {
    let side = side.clamp(4, 256);
    let Some(white) = SPRITES.with(|e| {
        let mut e = e.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(slot) = e.entry((icon, side)) {
            slot.insert(blaze_ui::icon::white_rgba(icon, side as u32)?);
        }
        e.get(&(icon, side)).cloned()
    }) else {
        return;
    };
    let coverage: Vec<u8> = white.chunks_exact(4).map(|p| p[3]).collect();
    blend_coverage(hdc, r, side, color, &coverage);
}

/// A disc, `side` pixels across, centred in `r`, in `color`, with smooth edges: GDI's `Ellipse` has none, and at the
/// size of a small icon it came out as an octagon (JD, 2026-12-30, of Checked's).
pub(super) unsafe fn draw_disc(hdc: HDC, r: RECT, side: i32, color: u32) {
    let side = side.clamp(2, 256);
    blend_coverage(hdc, r, side, color, &disc_coverage(side));
}

/// A badge: a disc of `fill` with a thin ring of `ring` round it (the background, to part it from the picture), smooth.
pub(super) unsafe fn ringed_disc(hdc: HDC, r: RECT, side: i32, fill: u32, ring: u32, scale: f64) {
    let width = (scale.round() as i32).max(1);
    draw_disc(hdc, r, side, ring);
    draw_disc(hdc, r, side - 2 * width, fill);
}

/// How much of each pixel of a `side` square a disc filling it covers, 0 to 255, from 4 × 4 samples in each.
fn disc_coverage(side: i32) -> Vec<u8> {
    let n = side as usize;
    let radius = side as f64 / 2.0;
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let mut inside = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let dx = x as f64 + (sx as f64 + 0.5) / 4.0 - radius;
                    let dy = y as f64 + (sy as f64 + 0.5) / 4.0 - radius;
                    inside += u32::from(dx * dx + dy * dy <= radius * radius);
                }
            }
            out.push((inside * 255 / 16) as u8);
        }
    }
    out
}

/// `color` put over `hdc`, a `side` square centred in `r`, as much in each pixel as `coverage` says.
unsafe fn blend_coverage(hdc: HDC, r: RECT, side: i32, color: u32, coverage: &[u8]) {
    let (x, y) = (
        r.left + ((r.right - r.left) - side) / 2,
        r.top + ((r.bottom - r.top) - side) / 2,
    );
    blend_area(hdc, x, y, side, side, color, coverage);
}

/// `color` put over `hdc` at `x`, `y`, `w` by `h` pixels, as much in each pixel as `coverage` says (row by row).
pub(crate) unsafe fn blend_area(
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    color: u32,
    coverage: &[u8],
) {
    if w <= 0 || h <= 0 || coverage.len() < (w * h) as usize {
        return;
    }
    let (red, green, blue) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    // Premultiplied BGRA, the coverage in its alpha.
    let pixels: Vec<u32> = coverage
        .iter()
        .map(|&a| {
            let a = u32::from(a);
            (a << 24) | ((red * a / 255) << 16) | ((green * a / 255) << 8) | (blue * a / 255)
        })
        .collect();
    let info = windows::Win32::Graphics::Gdi::BITMAPINFO {
        bmiHeader: windows::Win32::Graphics::Gdi::BITMAPINFOHEADER {
            biSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // from the top down
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let Ok(bitmap) = windows::Win32::Graphics::Gdi::CreateDIBSection(
        Some(hdc),
        &info,
        windows::Win32::Graphics::Gdi::DIB_RGB_COLORS,
        &mut bits,
        None,
        0,
    ) else {
        return;
    };
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, (w * h) as usize);
    let mem = windows::Win32::Graphics::Gdi::CreateCompatibleDC(Some(hdc));
    let old = SelectObject(mem, HGDIOBJ(bitmap.0));
    let blend = windows::Win32::Graphics::Gdi::BLENDFUNCTION {
        BlendOp: 0, // AC_SRC_OVER
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: 1, // AC_SRC_ALPHA
    };
    let _ = windows::Win32::Graphics::Gdi::AlphaBlend(hdc, x, y, w, h, mem, 0, 0, w, h, blend);
    SelectObject(mem, old);
    let _ = windows::Win32::Graphics::Gdi::DeleteDC(mem);
    let _ = DeleteObject(HGDIOBJ(bitmap.0));
}

/// How much of each pixel of a `w` by `h` rectangle with corners of `radius` it covers, 0 to 255, from 4 × 4 samples.
fn round_rect_coverage(w: i32, h: i32, radius: f64) -> Vec<u8> {
    let (fw, fh) = (w as f64, h as f64);
    let radius = radius.clamp(0.0, fw.min(fh) / 2.0);
    let mut out = Vec::with_capacity((w.max(0) * h.max(0)) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut inside = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / 4.0;
                    let py = y as f64 + (sy as f64 + 0.5) / 4.0;
                    let dx = (radius - px).max(px - (fw - radius)).max(0.0);
                    let dy = (radius - py).max(py - (fh - radius)).max(0.0);
                    inside += u32::from(dx * dx + dy * dy <= radius * radius);
                }
            }
            out.push((inside * 255 / 16) as u8);
        }
    }
    out
}

/// A rectangle with round corners of `radius`, filled with `fill`, and a line of `edge` round it, one pixel, all smooth.
/// GDI's RoundRect has no smoothing: its corners and the slider's knob were lumpy (JD).
pub(crate) unsafe fn smooth_round_rect(
    hdc: HDC,
    r: RECT,
    radius: i32,
    fill: u32,
    edge: Option<u32>,
) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let radius = f64::from(radius);
    match edge {
        Some(edge) => {
            blend_area(
                hdc,
                r.left,
                r.top,
                w,
                h,
                edge,
                &round_rect_coverage(w, h, radius),
            );
            let inner = round_rect_coverage(w - 2, h - 2, (radius - 1.0).max(0.0));
            blend_area(hdc, r.left + 1, r.top + 1, w - 2, h - 2, fill, &inner);
        }
        None => blend_area(
            hdc,
            r.left,
            r.top,
            w,
            h,
            fill,
            &round_rect_coverage(w, h, radius),
        ),
    }
}

/// The list isn't drawn until this is dropped, and then drawn whole: while a name's field ends and opens again.
struct NotDrawn(HWND);

impl NotDrawn {
    fn on(list: HWND) -> NotDrawn {
        send(list, WM_SETREDRAW, 0, 0);
        NotDrawn(list)
    }
}

impl Drop for NotDrawn {
    fn drop(&mut self) {
        send(self.0, WM_SETREDRAW, 1, 0);
        // SAFETY: repaint our own control, its field with it.
        unsafe {
            let _ = InvalidateRect(Some(self.0), None, true);
        }
    }
}

/// While the list or the tree takes in a mouse button going down on its rows: `Shared::pressing`. Not the scroll bars,
/// whose presses come as `WM_NC…` messages: scrolling never gives a name.
pub(super) struct Pressing(bool);

impl Pressing {
    /// A press in the list, the tree or a button: it gives an open field its name.
    pub(super) fn on(msg: u32) -> Pressing {
        let pressing = Pressing::quiet(msg);
        if pressing.0 {
            give_the_name();
        }
        pressing
    }

    /// Only noted: the pane itself gives the name once it knows the press isn't on one of its edges or its slider, which
    /// only change sizes (Rowan: a new size never gives a name; Armin found dragging the pane's edge did).
    pub(super) fn quiet(msg: u32) -> Pressing {
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN,
        };
        let down = matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK
        );
        if down {
            SHARED.with(|s| s.borrow_mut().pressing = true);
        }
        Pressing(down)
    }
}

/// A mouse button went down in Browse, outside a name's field that's open: somebody clicked elsewhere, which gives the name,
/// as in Explorer. The field ends now, before the click does anything: the list and the tree answer their clicks themselves
/// and wouldn't end it, and a click on another folder would list that one first, which ended the field without its name
/// (Armin, 2026-12-30). The keyboard goes to the field's own list or tree, which ends it with the name.
pub(super) fn give_the_name() {
    // A field the list or tree has just ended by itself is still open as far as anybody can see: it would come back with
    // the next sync. Its name is given too (a press on a heading ends the list's field before the heading sorts).
    if let Some(Kept { what, typed, .. }) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        match s.renaming {
            None => s.reopen.take(),
            Some(_) => None,
        }
    }) {
        match what {
            Renaming::Row { what, text, .. } if typed != text => {
                push(Event::Rename { what, name: typed })
            }
            Renaming::Tree { path, what, .. }
                if path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy() != typed.as_str()) =>
            {
                push(Event::RenameFolder {
                    path,
                    what,
                    name: typed,
                })
            }
            _ => {}
        }
        return;
    }
    let (owner, open) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let owner = match &s.renaming {
            Some(Renaming::Row { .. }) => s.list,
            Some(Renaming::Tree { .. }) => s.tree,
            None => return (0, false),
        };
        s.field_confirmed = true;
        (owner, true)
    });
    if open {
        // SAFETY: the keyboard to our own list or tree.
        unsafe { set_focus(hwnd(owner)) };
    }
}

impl Drop for Pressing {
    fn drop(&mut self) {
        if self.0 {
            SHARED.with(|s| s.borrow_mut().pressing = false);
        }
    }
}

/// The list itself: clicks are answered from a hit test so that it never takes the keyboard, a row can be dragged out,
/// and the header's text is light in the dark.
unsafe fn list_proc_body(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let (x, y) = point_of(lp);
    let version = || SHARED.with(|s| s.borrow().version);
    // No scrolling while a name's field is open: the list would end the field, and scrolling is never somebody giving the
    // name (Rowan, 2026-12-30: a brush over the touchpad mustn't name a file). The wheel does nothing until it's done.
    const WM_MOUSEWHEEL: u32 = 0x020A;
    const WM_MOUSEHWHEEL: u32 = 0x020E;
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
        && SHARED.with(|s| matches!(s.borrow().renaming, Some(Renaming::Row { .. })))
    {
        return LRESULT(0);
    }
    // A field the list ended by itself comes back with the next sync. A key typed meanwhile comes here: it goes into that
    // field, not to the list (one letter in six was lost in the camera case, typed in that moment).
    if let Some(done) = key_for_waiting_field(msg, wp) {
        return done;
    }
    // A key for the list while its field is open goes to the field: the list would end the field on it, as a key for the
    // rows. (Posted to the list in the moment the field was opening again, a letter was lost that way.)
    if matches!(msg, WM_KEYDOWN | WM_CHAR)
        || msg == windows::Win32::UI::WindowsAndMessaging::WM_KEYUP
    {
        let edit = HWND(
            DefSubclassProc(h, LVM_GETEDITCONTROL, WPARAM(0), LPARAM(0)).0
                as *mut core::ffi::c_void,
        );
        let open = SHARED.with(|s| matches!(s.borrow().renaming, Some(Renaming::Row { .. })));
        if open && !edit.is_invalid() {
            return LRESULT(send(edit, msg, wp.0, lp.0));
        }
    }
    if msg == WM_PAINT {
        // What the list says when there are no rows, drawn here: the list's own empty text is grey italic on black in the
        // dark theme, all but invisible, and there's no saying otherwise.
        let r = DefSubclassProc(h, msg, wp, lp);
        paint_empty(h);
        return r;
    }
    match msg {
        WM_LBUTTONDOWN => {
            match list_hit(h, x, y) {
                Some((row, true)) => {
                    let open = SHARED.with(|s| s.borrow().rows.get(row).is_some_and(|r| r.open));
                    push(Event::SetOpen {
                        at: At {
                            version: version(),
                            row,
                        },
                        open: !open,
                    });
                    push(Event::TakeKeys(true));
                }
                Some((row, false)) => {
                    let at = At {
                        version: version(),
                        row,
                    };
                    let (ctrl, shift) = (wp.0 & MK_CONTROL != 0, wp.0 & MK_SHIFT != 0);
                    let click = match (ctrl, shift) {
                        (_, true) => Event::Pick {
                            at,
                            how: Pick::Through { keep: ctrl },
                        },
                        (true, false) => Event::Pick {
                            at,
                            how: Pick::Toggle,
                        },
                        (false, false) => Event::Click(at),
                    };
                    // As Explorer drags: from a selected row everything that's selected, from another only that one,
                    // which is then the selection.
                    let (selected, paths) = SHARED.with(|s| {
                        let s = s.borrow();
                        let this = s.rows.get(row);
                        if this.is_some_and(|r| r.selected) {
                            let all = s.rows.iter().filter(|r| r.selected);
                            (true, all.filter_map(|r| r.path.clone()).collect())
                        } else {
                            let one = this.and_then(|r| r.path.clone());
                            (false, one.into_iter().collect::<Vec<_>>())
                        }
                    });
                    SHARED.with(|s| s.borrow_mut().pressed = Some(at));
                    if paths.is_empty() || ctrl || shift {
                        push(click);
                    } else {
                        // A click waits to see whether it's a drag.
                        push(Event::TakeKeys(true));
                        let on_drag = (!selected).then_some(Event::Click(at));
                        press(h, x, y, paths, Some(click), on_drag);
                        let _ = SetCapture(h);
                    }
                }
                None => {
                    // Beside the rows: a box, or with no more than a click, nothing selected.
                    let keep = wp.0 & (MK_CONTROL | MK_SHIFT) != 0;
                    push(Event::TakeKeys(true));
                    push(Event::BeginBox);
                    let from = to_content(h, POINT { x, y });
                    SHARED.with(|s| {
                        s.borrow_mut().boxing = Some(Boxing {
                            from,
                            to: POINT { x, y },
                            keep,
                            drawn: false,
                        })
                    });
                    let _ = SetCapture(h);
                }
            }
            give_back_keyboard();
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            // The first click can have changed the rows (a folder opened); the second opens only what the first was on.
            let pressed = SHARED.with(|s| s.borrow_mut().pressed.take());
            let hit = list_hit(h, x, y).filter(|&(row, arrow)| {
                arrow
                    || pressed
                        == Some(At {
                            version: version(),
                            row,
                        })
            });
            if let Some((row, arrow)) = hit {
                let at = At {
                    version: version(),
                    row,
                };
                push(if arrow {
                    let open = SHARED.with(|s| s.borrow().rows.get(row).is_some_and(|r| r.open));
                    Event::SetOpen { at, open: !open }
                } else {
                    Event::Open(at)
                });
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if SHARED.with(|s| s.borrow().boxing.is_some()) {
                draw_box(h, POINT { x, y });
                return LRESULT(0);
            }
            maybe_drag(h, x, y, wp.0);
        }
        WM_LBUTTONUP => {
            if let Some(b) = SHARED.with(|s| s.borrow_mut().boxing.take()) {
                if !b.drawn && !b.keep {
                    push(Event::PickNone);
                }
                let _ = InvalidateRect(Some(h), None, false);
            }
            release();
            let _ = ReleaseCapture();
        }
        WM_CAPTURECHANGED => SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.press = None;
            if s.boxing.take().is_some() {
                let _ = InvalidateRect(Some(h), None, false);
            }
        }),
        WM_RBUTTONDOWN => {
            give_back_keyboard();
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some((row, _)) = list_hit(h, x, y) {
                let at = At {
                    version: version(),
                    row,
                };
                let (folder, path, pinned, selected, checked) = SHARED.with(|s| {
                    let s = s.borrow();
                    let r = s.rows.get(row);
                    let path = r.and_then(|r| r.path.clone());
                    let pinned = path.as_ref().is_some_and(|p| s.pins.contains(p));
                    (
                        r.is_some_and(|r| r.folder),
                        path,
                        pinned,
                        r.is_some_and(|r| r.selected),
                        r.is_some_and(|r| r.checked),
                    )
                });
                // As in Explorer: what's right-clicked is selected, unless it was already, so that the menu's commands
                // are about it.
                if !selected {
                    push(Event::Click(at));
                }
                // A row outside the selection is that row alone; one of several selected means all of them.
                let picked = match selected {
                    true => SHARED.with(|s| s.borrow().picked),
                    false => (1, folder),
                };
                match (folder, path) {
                    // Opened once the core has said what Move and Copy Checked Files are called for it.
                    (true, Some(path)) => push(Event::Menu(MenuAsk::Folder {
                        owner: h.0 as isize,
                        x,
                        y,
                        path,
                        pinned,
                        at,
                        picked,
                    })),
                    (_, path) => {
                        // One of several selected: Check is for those; otherwise for this file.
                        let (many, check_picked) = SHARED
                            .with(|s| (s.borrow().selected_count > 1, s.borrow().check_picked));
                        let check = match selected && many {
                            true => browse_pane::check_words(check_picked.0, check_picked.1),
                            false => browse_pane::check_words(1, checked),
                        };
                        let hint = SHARED.with(|s| s.borrow().check_hint.clone());
                        let check = match hint.is_empty() {
                            true => check,
                            false => format!("{check}\t{hint}"),
                        };
                        // Opened once the core has said what its Delete is about.
                        push(Event::Menu(MenuAsk::File {
                            owner: h.0 as isize,
                            x,
                            y,
                            path,
                            at,
                            picked,
                            check,
                        }))
                    }
                }
            } else {
                // As in Explorer, a click beside the rows is about the folder listed: nothing is selected any more.
                push(Event::PickNone);
                push(Event::Menu(MenuAsk::Empty {
                    owner: h.0 as isize,
                    x,
                    y,
                }));
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL if loword(wp.0) & MK_CONTROL != 0 => {
            step_size(f32::from(hiword(wp.0) as u16 as i16) / 120.0);
            return LRESULT(0);
        }
        WM_COMMAND if hiword(wp.0) == EN_CHANGE => {
            // The field being typed in: what's wrong with the name, as soon as it's typed.
            field_changed(HWND(lp.0 as *mut core::ffi::c_void));
        }
        WM_CTLCOLOREDIT => return LRESULT(field_colors(HDC(wp.0 as *mut core::ffi::c_void))),
        WM_SETFOCUS if !SHARED.with(|s| s.borrow().pretending || s.borrow().renaming.is_some()) => {
            // Whatever gave it the keyboard anyway, it goes back to the main window, and the list will be told again that
            // it has the keys: losing the real keyboard, it drew its selection grey (Armin: after a click on a heading).
            SHARED.with(|s| s.borrow_mut().tell_keys_again = true);
            let pane = SHARED.with(|s| s.borrow().pane);
            let _ = PostMessageW(Some(hwnd(pane)), WM_APP_BOUNCE, WPARAM(0), LPARAM(0));
        }
        WM_NOTIFY => {
            let hdr = &*(lp.0 as *const NMHDR);
            let (dark, header) = SHARED.with(|s| (s.borrow().dark, s.borrow().header));
            if hdr.hwndFrom.0 as isize == header && hdr.code == NM_RCLICK {
                columns_menu(h);
                return LRESULT(1);
            }
            if dark && hdr.code == NM_CUSTOMDRAW {
                let cd = &*(lp.0 as *const NMCUSTOMDRAW);
                match cd.dwDrawStage.0 {
                    CDDS_PREPAINT => return LRESULT(CDRF_NOTIFYITEMDRAW),
                    CDDS_ITEMPREPAINT => {
                        SetTextColor(cd.hdc, rgb(DARK.text));
                        return LRESULT(CDRF_DODEFAULT);
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// A right-click beside the rows, as Explorer's View: three sizes of icons, or the details.
fn view_menu(
    list: HWND,
    x: i32,
    y: i32,
    (put, to): (Option<[String; 2]>, Option<PathBuf>),
    listed: bool,
) {
    const DETAILS: usize = 10;
    let (grid, size) = SHARED.with(|s| (s.borrow().grid, s.borrow().size));
    let mut items: Vec<_> = PRESETS
        .iter()
        .enumerate()
        .map(|(i, (words, points))| {
            let on = grid && (size - points).abs() < 0.5;
            (1 + i, *words, if on { MF_CHECKED } else { 0 })
        })
        .collect();
    const NEW_FOLDER: usize = 20;
    items.push((DETAILS, "Details", if grid { 0 } else { MF_CHECKED }));
    items.push((0, "", 0));
    // Grey among folders viewed together, where there's no one folder to put it in.
    items.push((NEW_FOLDER, "New folder", if listed { 0 } else { MF_GRAYED }));
    let mut puts = Vec::new();
    put_items(&mut puts, &put);
    items.extend(puts.iter().map(|(id, w, f)| (*id, w.as_str(), *f)));
    select_checked_item(&mut items, true);
    match popup(list, x, y, &items) {
        // Into the folder the words named when the menu opened, even if it has gone meanwhile (Rowan).
        n @ (PUT_MOVE | PUT_COPY) => push(Event::PutChecked {
            into: to,
            moving: n == PUT_MOVE,
        }),
        DETAILS => push(Event::Layout(Layout::List)),
        SELECT_CHECKED => push(Event::SelectChecked),
        NEW_FOLDER => push(Event::NewFolder),
        n if n >= 1 && n <= PRESETS.len() => {
            push(Event::Layout(Layout::Grid));
            push(Event::Size {
                layout: Layout::Grid,
                points: PRESETS[n - 1].1,
            });
        }
        _ => {}
    }
    push(Event::TakeKeys(true));
}

/// A right-click on the headers, as in Explorer: which columns there are beside the name.
fn columns_menu(list: HWND) {
    let chosen = SHARED.with(|s| s.borrow().chosen.clone());
    let items: Vec<_> = Column::ALL
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (
                1 + i,
                c.title(),
                if chosen.contains(c) { MF_CHECKED } else { 0 },
            )
        })
        .collect();
    let p = cursor_in(list);
    let n = popup(list, p.x, p.y, &items);
    let Some(&column) = n.checked_sub(1).and_then(|i| Column::ALL.get(i)) else {
        return;
    };
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(i) = s.chosen.iter().position(|c| *c == column) {
            s.chosen.remove(i);
        } else {
            // The one chosen last goes first when there isn't room for all.
            s.chosen.insert(0, column);
        }
        s.columns_changed = true;
        let kept = s.chosen.iter().map(|c| c.id().to_string()).collect();
        s.events.push(Event::KeepColumns(kept));
    });
    push(Event::TakeKeys(true));
}

/// [`filter_proc_body`], with a panic in it caught ([`super::guarded`]).
/// A name's field, of the list or the tree: whether somebody gave its name, and what's in it (see `Shared::field_confirmed`).
unsafe extern "system" fn name_field_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    guarded(
        "name_field_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { name_field_body(h, msg, wp, lp) },
    )
}

unsafe fn name_field_body(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    const VK_TAB: usize = 0x09;
    const VK_RETURN: usize = 0x0D;
    const VK_ESCAPE: usize = 0x1B;
    let seen = || (text_of(h), send(h, EM_GETSEL, 0, 0));
    // Ctrl+Q quits from here too, and the name isn't given: the field ends as with Esc first. Closing, it would have
    // given it (a quick test renamed a file so).
    if msg == WM_KEYDOWN && quits_from_field(wp, lp) {
        send(h, WM_KEYDOWN, VK_ESCAPE, 0);
        return LRESULT(0);
    }
    if msg == WM_CHAR
        && wp.0 < 0x20
        && SHARED.with(|s| std::mem::take(&mut s.borrow_mut().ate_char))
    {
        return LRESULT(0);
    }
    match msg {
        WM_KEYDOWN if wp.0 == VK_RETURN => {
            let seen = seen();
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.field_confirmed = true;
                s.field_seen = Some(seen);
            });
        }
        // Tab gives the name too, as on the Mac. The field doesn't end at a Tab by itself: the keyboard goes to the list,
        // which ends it.
        WM_KEYDOWN if wp.0 == VK_TAB => {
            let seen = seen();
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.field_confirmed = true;
                s.field_seen = Some(seen);
            });
            if let Ok(owner) = windows::Win32::UI::WindowsAndMessaging::GetParent(h) {
                set_focus(owner);
            }
            return LRESULT(0);
        }
        WM_CHAR if wp.0 == VK_TAB => return LRESULT(0),
        // Ctrl+Backspace: the word before the caret goes, as in Explorer's field.
        WM_CHAR if delete_word(h, msg, wp, false) => return LRESULT(0),
        WM_KEYDOWN if wp.0 == VK_ESCAPE => SHARED.with(|s| s.borrow_mut().field_escaped = true),
        // The keyboard goes elsewhere. On purpose when it goes anywhere but the list or tree the field is in, or when a
        // mouse button is down on the rows of that list or tree (a click on another row). When the list or tree ends the
        // field by itself, it takes the keyboard back without a click: no name then.
        WM_KILLFOCUS => {
            let to = HWND(wp.0 as *mut core::ffi::c_void);
            let owner = windows::Win32::UI::WindowsAndMessaging::GetParent(h).unwrap_or_default();
            let pressing = SHARED.with(|s| s.borrow().pressing);
            let on_purpose = to != owner && (!to.is_invalid() || away_from_blaze(h)) || pressing;
            let seen = seen();
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.field_confirmed |= on_purpose;
                s.field_seen = Some(seen);
            });
        }
        windows::Win32::UI::WindowsAndMessaging::WM_NCDESTROY => {
            let _ = windows::Win32::UI::Shell::RemoveWindowSubclass(h, Some(name_field_proc), 9);
        }
        _ => {}
    }
    let done = DefSubclassProc(h, msg, wp, lp);
    // What's in it and where the caret is, after each key, click or edit: when the list ends the field by itself, it comes
    // back like that (Armin: after the list scrolled, the caret was at the start, and the next letter went in front).
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_CLEAR, WM_CUT, WM_KEYUP, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PASTE, WM_UNDO,
    };
    let changes = matches!(
        msg,
        WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_LBUTTONUP | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO
    ) || (msg == WM_MOUSEMOVE && wp.0 & 1 != 0)
        || msg == EM_SETSEL
        || msg == EM_REPLACESEL;
    if changes
        && windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(h)).as_bool()
        && SHARED.with(|s| s.borrow().renaming.is_some())
    {
        let seen = seen();
        SHARED.with(|s| s.borrow_mut().field_seen = Some(seen));
    }
    done
}

/// The keyboard left for another program (Alt+Tab, a click in another window): Blaze's window was in front when the
/// field opened, and isn't now. Only then: a field the list destroys also loses the keyboard to no window, and with Blaze
/// behind another window that once read as leaving it, and gave a half-typed name (a test window, 2026-12-30).
unsafe fn away_from_blaze(h: HWND) -> bool {
    let ours = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
        h,
        windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
    );
    SHARED.with(|s| s.borrow().field_in_front)
        && windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() != ours
}

unsafe extern "system" fn filter_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    guarded(
        "filter_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { filter_proc_body(h, msg, wp, lp, id, data) },
    )
}

/// The filter: Return opens what the focus is at, Down and Tab go into the list, and Esc clears it, then leaves it.
unsafe fn filter_proc_body(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let root = || hwnd(SHARED.with(|s| s.borrow().root));
    if delete_word(h, msg, wp, false) {
        return LRESULT(0);
    }
    // Browse's own key puts it away from here too, as from anywhere (Ctrl+B unless somebody changed it).
    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        SHARED.with(|s| s.borrow_mut().ate_char = false);
        if let Some(chord) = chord_of(wp.0) {
            if SHARED.with(|s| s.borrow().browse_chords.contains(&chord)) {
                // Held, it's once.
                if lp.0 & (1 << 30) == 0 {
                    set_focus(root());
                    push(Event::ToggleBrowse);
                }
                SHARED.with(|s| s.borrow_mut().ate_char = true);
                return LRESULT(0);
            }
        }
        if quits_from_field(wp, lp) {
            return LRESULT(0);
        }
    }
    if (msg == WM_CHAR || msg == WM_SYSCHAR)
        && SHARED.with(|s| std::mem::take(&mut s.borrow_mut().ate_char))
    {
        return LRESULT(0);
    }
    match (msg, wp.0) {
        (WM_KEYDOWN, VK_RETURN) => {
            // Ctrl+Enter is View, as everywhere in Browse; Return opens what was found.
            let ctrl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0;
            push(if ctrl {
                Event::ViewPicked
            } else {
                Event::OpenFound
            });
            set_focus(root());
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_DOWN | VK_TAB) => {
            push(Event::EnterRows);
            set_focus(root());
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_ESCAPE) => {
            // The field empties without saying so, the keys go back, and the core clears its filter or quits.
            SHARED.with(|s| s.borrow_mut().quiet = true);
            let _ = set_window_text(h, w!(""));
            SHARED.with(|s| s.borrow_mut().quiet = false);
            set_focus(root());
            push(Event::Escape);
            return LRESULT(0);
        }
        // As in the rows and the tree. The pane took the keyboard from the filter again at its next turn, as the keys were the photo's.
        (WM_LBUTTONDOWN | WM_RBUTTONDOWN, _) => push(Event::TakeKeys(true)),
        // Without a beep.
        (WM_CHAR, 0x0D | 0x1B | 0x09) => return LRESULT(0),
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// The chord a key down in the filter makes with the modifiers held now, for the keys a shortcut there can use: letters,
/// digits and F1 to F12.
/// Quit's key with Ctrl (Ctrl+Q) in one of the pane's fields: Blaze quits, as it does from anywhere, once however long
/// it's held, and the field gets no character for it (a control character, which it would ignore with a beep).
/// `true`: it was that key.
pub(super) fn quits_from_field(wp: WPARAM, lp: LPARAM) -> bool {
    let Some(chord) = chord_of(wp.0) else {
        return false;
    };
    if !SHARED.with(|s| s.borrow().quit_chords.contains(&chord)) {
        return false;
    }
    if lp.0 & (1 << 30) == 0 {
        push(Event::Quit);
    }
    SHARED.with(|s| s.borrow_mut().ate_char = true);
    true
}

fn chord_of(vk: usize) -> Option<blaze_app_core::KeyChord> {
    let name = match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        _ => return None,
    };
    let key = blaze_app_core::BlazeKey::from_name(&name)?;
    // SAFETY: reading the keyboard's state for this thread.
    let down =
        |vk: i32| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) < 0 };
    Some(blaze_app_core::KeyChord::new(
        key,
        down(0x11),
        down(0x10),
        down(0x12),
        down(0x5B) || down(0x5C),
    ))
}

/// [`button_proc_body`], with a panic in it caught ([`super::guarded`]).
unsafe extern "system" fn button_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let _pressing = Pressing::on(msg);
    guarded(
        "button_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { button_proc_body(h, msg, wp, lp, id, data) },
    )
}

/// The buttons light up under the pointer, as Explorer's do.
unsafe fn button_proc_body(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if SHARED.with(|s| std::mem::replace(&mut s.borrow_mut().hover, id)) != id {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let _ = InvalidateRect(Some(h), None, false);
            }
        }
        WM_MOUSELEAVE => {
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                if s.hover == id {
                    s.hover = 0;
                }
            });
            let _ = InvalidateRect(Some(h), None, false);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// The bar's buttons, flat as in Explorer: a glyph, words, or both.
unsafe fn draw_button(d: &DRAWITEMSTRUCT) {
    let (dark, hover, font, icon_font, label, grid, view_label, current_label) = SHARED.with(|s| {
        let s = s.borrow();
        (
            s.dark,
            s.hover,
            s.font,
            s.icon_font,
            s.types_label.clone(),
            s.grid,
            s.view_label.clone(),
            s.current_label.clone(),
        )
    });
    let c = colors(dark);
    let id = d.CtlID as usize;
    let pressed = d.itemState.0 & ODS_SELECTED != 0;
    let disabled = d.itemState.0 & ODS_DISABLED != 0;
    let on = match id {
        ID_AS_LIST => !grid,
        ID_AS_GRID => grid,
        _ => false,
    };
    let filtering = id == ID_TYPES && !label.is_empty();
    let fill = if filtering {
        accent()
    } else if id == ID_SHOW_ALL {
        // A button of its own beside nothing, not one of the bar's flat ones: it always has its ground.
        if pressed || hover == id {
            c.pressed
        } else {
            c.hover
        }
    } else if pressed || on {
        c.pressed
    } else if hover == id && !disabled {
        c.hover
    } else {
        c.back
    };
    let back = CreateSolidBrush(rgb(c.back));
    FillRect(d.hDC, &d.rcItem, back);
    let _ = DeleteObject(HGDIOBJ(back.0));
    if fill != c.back {
        let r = d.rcItem;
        smooth_round_rect(d.hDC, r, (r.bottom - r.top) / 8, fill, None);
    }
    let (glyph, words) = match id {
        ID_BACK => ("\u{E72B}", String::new()),
        ID_FORWARD => ("\u{E72A}", String::new()),
        ID_UP => ("\u{E74A}", String::new()),
        ID_VIEW_FOLDER => ("\u{E91B}", view_label),
        ID_TYPES => ("\u{E71C}", label),
        ID_AS_LIST => ("\u{E8FD}", String::new()),
        ID_AS_GRID => ("\u{F0E2}", String::new()),
        // Its eye is the solid one, painted in the glyph's place below.
        ID_SHOW_CURRENT => ("\u{E890}", current_label.unwrap_or_default()),
        ID_SHOW_ALL => ("", SHOW_ALL.to_string()),
        _ => ("", String::new()),
    };
    let text = if filtering {
        0xFFFFFF
    } else if id == ID_SHOW_CURRENT {
        accent()
    } else if disabled {
        c.dim
    } else {
        c.text
    };
    SetBkMode(d.hDC, TRANSPARENT);
    SetTextColor(d.hDC, rgb(text));
    let measure = |f: isize, s: &[u16]| {
        let old = SelectObject(d.hDC, HGDIOBJ(f as *mut core::ffi::c_void));
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(d.hDC, s, &mut size);
        SelectObject(d.hDC, old);
        size.cx
    };
    let g: Vec<u16> = glyph.encode_utf16().collect();
    let t: Vec<u16> = words.encode_utf16().collect();
    let space = if g.is_empty() || t.is_empty() {
        0
    } else {
        (d.rcItem.bottom - d.rcItem.top) / 5
    };
    // The eye of Go to Viewed is painted, not a letter of the icon font: as wide as it is tall.
    let eye = (id == ID_SHOW_CURRENT)
        .then(|| ((d.rcItem.bottom - d.rcItem.top) as f64 * 0.42).round() as i32);
    let glyph_w = |f: isize, s: &[u16]| match eye {
        Some(side) if f == icon_font => side,
        _ => measure(f, s),
    };
    let total = glyph_w(icon_font, &g) + space + measure(font, &t);
    let mut x = d.rcItem.left + ((d.rcItem.right - d.rcItem.left) - total).max(0) / 2;
    // What doesn't fit ends in an ellipsis, a little in from the edge.
    let end = d.rcItem.right - (d.rcItem.bottom - d.rcItem.top) / 4;
    // Beside words, the icon is where their capitals are.
    let words_line = (!g.is_empty() && !t.is_empty()).then(|| beside::Line::of(d.hDC, font));
    for (f, s) in [(icon_font, g), (font, t)] {
        if s.is_empty() {
            continue;
        }
        let w = glyph_w(f, &s);
        let place = match words_line {
            Some(line) if f == icon_font => line.beside(d.rcItem, eye.unwrap_or(w)),
            _ => d.rcItem,
        };
        if let (Some(side), true) = (eye, f == icon_font) {
            let at = RECT {
                left: x,
                right: x + side,
                ..place
            };
            draw_eye(d.hDC, at, side, text);
            x += w + space;
            continue;
        }
        let old = SelectObject(d.hDC, HGDIOBJ(f as *mut core::ffi::c_void));
        let mut r = RECT {
            left: x,
            right: (x + w + 1).min(end),
            ..place
        };
        let mut s = s;
        DrawTextW(
            d.hDC,
            &mut s,
            &mut r,
            DT_LEFT
                | DT_VCENTER
                | DT_SINGLELINE
                | DT_NOPREFIX
                | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
        );
        SelectObject(d.hDC, old);
        x += w + space;
    }
}

/// `over` laid over `under`, `amount` of it (0 to 1), colour by colour.
fn mix(under: u32, over: u32, amount: f32) -> u32 {
    let part = |shift: u32| {
        let (u, o) = ((under >> shift) & 0xFF, (over >> shift) & 0xFF);
        ((u as f32 + (o as f32 - u as f32) * amount).round() as u32) << shift
    };
    part(16) | part(8) | part(0)
}

/// The bar for checked files (task #396): a light tint of the accent with a line above, the check sign and the count, and
/// Move Here, Copy Here, the trash and the x, as on the Mac.
unsafe fn paint_checked(hdc: HDC, g: CheckedGeometry, dark: bool, line: HBRUSH) {
    let (bar, font, scale) = SHARED.with(|s| {
        let s = s.borrow();
        (s.checked_bar.clone(), s.font, s.scale)
    });
    let Some(bar) = bar else {
        return;
    };
    let c = colors(dark);
    let px = |points: f64| (points * scale).round() as i32;
    let tint = mix(c.back, accent(), if dark { 0.16 } else { 0.10 });
    let brush = CreateSolidBrush(rgb(tint));
    FillRect(hdc, &g.strip, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let top = RECT {
        bottom: g.strip.top + 1,
        ..g.strip
    };
    FillRect(hdc, &top, line);
    // The check sign and "3 checked".
    let side = px(16.0);
    let line_of_words = beside::Line::of(hdc, font);
    let mark = RECT {
        left: g.says.left,
        right: g.says.left + side,
        ..line_of_words.beside(g.says, side)
    };
    draw_disc(hdc, mark, side, accent());
    draw_icon(hdc, mark, px(9.0), 0xFFFFFF, blaze_ui::icon::Icon::Check);
    let old = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, rgb(c.text));
    let mut says = RECT {
        left: mark.right + px(6.0),
        ..g.says
    };
    let mut words = wide(&bar.says);
    let n = words.len() - 1;
    DrawTextW(
        hdc,
        &mut words[..n],
        &mut says,
        DT_LEFT
            | DT_VCENTER
            | DT_SINGLELINE
            | DT_NOPREFIX
            | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
    );
    // The buttons: a rounded ground, an icon, and words.
    let ground = mix(tint, c.text, if dark { 0.12 } else { 0.07 });
    let button = |r: RECT, icon: blaze_ui::icon::Icon, words: Option<&str>, on: bool| {
        smooth_round_rect(hdc, r, (r.bottom - r.top) / 2, ground, None);
        let ink = if on { c.text } else { mix(ground, c.text, 0.4) };
        let icon_side = px(14.0);
        // The icon and the words together in the middle, as on the Mac: on a line of their own the buttons are wide.
        let icon_at = match words {
            Some(w) => {
                let t: Vec<u16> = w.encode_utf16().collect();
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(hdc, &t, &mut size);
                let left = (r.left + r.right) / 2 - (icon_side + px(5.0) + size.cx) / 2;
                RECT {
                    left,
                    right: left + icon_side,
                    ..line_of_words.beside(r, icon_side)
                }
            }
            None => r,
        };
        draw_icon(hdc, icon_at, icon_side, ink, icon);
        if let Some(w) = words {
            SetTextColor(hdc, rgb(ink));
            let mut at = RECT {
                left: icon_at.right + px(5.0),
                right: r.right - px(4.0),
                ..r
            };
            let mut t = wide(w);
            let n = t.len() - 1;
            DrawTextW(
                hdc,
                &mut t[..n],
                &mut at,
                DT_LEFT
                    | DT_VCENTER
                    | DT_SINGLELINE
                    | DT_NOPREFIX
                    | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
            );
        }
    };
    if let Some([moving, copy]) = g.put {
        let words = browse_pane::checked_words(if g.roomy {
            browse_pane::CHECKED_ROOMY
        } else {
            0.0
        });
        let on = bar.put.is_some();
        button(moving, blaze_ui::icon::Icon::Folder, Some(words[0]), on);
        button(copy, blaze_ui::icon::Icon::Copy, Some(words[1]), on);
    }
    button(g.trash, blaze_ui::icon::Icon::Trash, None, true);
    draw_icon(hdc, g.x, px(10.0), c.dim, blaze_ui::icon::Icon::Xmark);
    SelectObject(hdc, old);
}

/// The pane's own drawing: its background, the folder, the rounded field round the filter, the lines between its parts
/// and the count at the bottom.
unsafe fn paint_pane(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(h, &mut ps);
    let (dark, back, field_brush, g, title, foot, font, size, range) = SHARED.with(|s| {
        let s = s.borrow();
        (
            s.dark,
            s.back_brush,
            s.field_brush,
            s.geometry,
            s.title.clone(),
            s.foot.clone(),
            s.font,
            s.size,
            s.size_range,
        )
    });
    let c = colors(dark);
    FillRect(hdc, &ps.rcPaint, HBRUSH(back as *mut core::ffi::c_void));
    SetBkMode(hdc, TRANSPARENT);
    let old_font = SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    // The address bar: the path's folders, or the field while it's typed in (task #380).
    let _ = &title;
    address::paint(hdc, g.title);
    SelectObject(hdc, HGDIOBJ(font as *mut core::ffi::c_void));
    // The field round the filter.
    let pen = CreatePen(PS_SOLID, 1, rgb(c.edge));
    let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = field_brush;
    let f = g.field;
    smooth_round_rect(hdc, f, (f.bottom - f.top) / 4, c.field, Some(c.edge));
    // The lines: under the bar, beside the tree, above the count, and at the right edge.
    let line = CreateSolidBrush(rgb(c.edge));
    let rect = |l, t, r, b| RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    let mut client = RECT::default();
    let _ = GetClientRect(h, &mut client);
    let lines = [
        rect(0, g.content_top, g.edge.0, g.content_top + 1),
        rect(0, g.foot.top - 1, g.edge.0, g.foot.top),
        rect(client.right - 1, 0, client.right, client.bottom),
    ];
    for l in lines {
        FillRect(hdc, &l, line);
    }
    if let Some((a, b)) = g.split {
        let x = (a + b) / 2;
        FillRect(hdc, &rect(x, g.content_top, x + 1, g.foot.top), line);
    }
    if let Some((strip, x)) = g.viewing {
        paint_viewing(
            hdc,
            strip,
            x,
            dark,
            g.checked_pinned.is_none().then_some(line),
        );
    }
    if let Some((strip, x)) = g.checked_pinned {
        paint_checked_pinned(hdc, strip, x, dark, line);
    }
    if let Some(bar) = g.checked {
        paint_checked(hdc, bar, dark, line);
    }
    let _ = DeleteObject(HGDIOBJ(line.0));
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(HGDIOBJ(pen.0));
    // The size slider, drawn as Windows draws its own: a thin track, filled in the accent up to a round knob.
    if range.1 > range.0 && g.slider.right > g.slider.left {
        let s = g.slider;
        let mid = (s.top + s.bottom) / 2;
        let track = ((s.bottom - s.top) / 7).max(2);
        let knob = (s.bottom - s.top) * 9 / 26;
        let at = knob_x(s, size, range);
        let round = |r: RECT, color: u32, edge: Option<u32>| {
            smooth_round_rect(hdc, r, (r.bottom - r.top) / 2, color, edge);
        };
        let line = |l, r| RECT {
            left: l,
            top: mid - track / 2,
            right: r,
            bottom: mid - track / 2 + track,
        };
        round(line(s.left, s.right), c.edge, None);
        round(line(s.left, at), accent(), None);
        // The knob: a ring of the edge's colour round the field's, and the accent's dot in it, all smooth (GDI's own
        // circles have no smoothing, and at this size the knob was lumpy, JD).
        let centre = RECT {
            left: at - knob,
            top: mid - knob,
            right: at + knob,
            bottom: mid + knob,
        };
        draw_disc(hdc, centre, 2 * knob, c.edge);
        draw_disc(hdc, centre, 2 * knob - 2, c.field);
        draw_disc(hdc, centre, 2 * (knob * 5 / 9), accent());
    }
    // The count, as Explorer's status bar has it, in the room the slider leaves.
    SetTextColor(hdc, rgb(c.dim));
    let mut r = RECT {
        left: g.foot.left + (g.foot.bottom - g.foot.top) / 2,
        right: g.count_right,
        ..g.foot
    };
    if let Some(n) = foot.iter().position(|&ch| ch == 0).filter(|&n| n > 0) {
        let mut t = foot[..n].to_vec();
        DrawTextW(
            hdc,
            &mut t,
            &mut r,
            DT_LEFT
                | DT_VCENTER
                | DT_SINGLELINE
                | DT_NOPREFIX
                | windows::Win32::Graphics::Gdi::DT_END_ELLIPSIS,
        );
    }
    SelectObject(hdc, old_font);
    let _ = EndPaint(h, &ps);
}

#[cfg(test)]
mod tests {
    /// Up to the first column that doesn't fit, so a wider list never loses one; Size chosen first stays longest; shown in
    /// Explorer's order (Armin: Size alone at 439, the date alone at 520, both at 600).
    #[test]
    fn a_wider_list_never_loses_a_column() {
        use super::{fit, Column};
        let need = |c: Column| c.width() as i32;
        let chosen = [Column::Size, Column::Modified];
        let at = |room| fit(&chosen, room, need);
        assert_eq!(at(60), vec![]);
        assert_eq!(at(150), vec![Column::Size]);
        assert_eq!(at(199), vec![Column::Size]);
        assert_eq!(
            at(200),
            vec![Column::Modified, Column::Size],
            "Explorer's order"
        );
        // Wider never loses one.
        let mut had = 0;
        for room in 0..400 {
            let n = at(room).len();
            assert!(n >= had, "{room}: {n} after {had}");
            had = n;
        }
        // Saved in another order, that order decides which stay: the date first.
        let old = fit(&[Column::Modified, Column::Size], 150, need);
        assert_eq!(old, vec![Column::Modified]);
        let three = fit(&[Column::Kind, Column::Size, Column::Modified], 170, need);
        assert_eq!(three, vec![Column::Kind, Column::Size]);
    }

    use super::*;

    /// Windows 10 has no Segoe Fluent Icons, and Browse draws its icons with Segoe MDL2 Assets there: that font has to be
    /// there and have every one of them, or the buttons are boxes. The icons are read out of Browse's own source, so a new
    /// one is asked about too.
    #[test]
    fn every_icon_is_in_windows_10s_icon_font() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateFontIndirectW, DeleteDC, DeleteObject, GetGlyphIndicesW,
            GetTextFaceW, SelectObject, GGI_MARK_NONEXISTING_GLYPHS, HGDIOBJ, LOGFONTW,
        };
        let sources = [
            include_str!("mod.rs"),
            include_str!("address.rs"),
            include_str!("beside.rs"),
            include_str!("drag.rs"),
            include_str!("drop.rs"),
            include_str!("grid.rs"),
            include_str!("tree.rs"),
            include_str!("win.rs"),
        ];
        // The private-use letters, where the icon fonts keep their icons.
        let mut icons = std::collections::BTreeSet::new();
        for s in sources {
            for (at, _) in s.match_indices("\\u{") {
                let hex: String = s[at + 3..].chars().take_while(|c| *c != '}').collect();
                if let Ok(c) = u16::from_str_radix(&hex, 16) {
                    if (0xE000..=0xF8FF).contains(&c) {
                        icons.insert(c);
                    }
                }
            }
        }
        assert!(icons.len() >= 10, "found {icons:x?}");
        assert!(crate::toolbar_native::has_font("Segoe MDL2 Assets"));
        let mut want = LOGFONTW {
            lfHeight: -20,
            ..Default::default()
        };
        let name: Vec<u16> = "Segoe MDL2 Assets".encode_utf16().collect();
        want.lfFaceName[..name.len()].copy_from_slice(&name);
        let text: Vec<u16> = icons.iter().copied().collect();
        let mut glyphs = vec![0u16; text.len()];
        // SAFETY: a memory DC and a font of the test's own, both let go at the end; the buffers are as long as said.
        let face = unsafe {
            let dc = CreateCompatibleDC(None);
            let font = CreateFontIndirectW(&want);
            let old = SelectObject(dc, HGDIOBJ(font.0));
            let mut face = [0u16; 64];
            let n = GetTextFaceW(dc, Some(&mut face));
            GetGlyphIndicesW(
                dc,
                windows::core::PCWSTR(text.as_ptr()),
                text.len() as i32,
                glyphs.as_mut_ptr(),
                GGI_MARK_NONEXISTING_GLYPHS,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(dc);
            String::from_utf16_lossy(&face[..n.max(1) as usize - 1])
        };
        assert_eq!(face, "Segoe MDL2 Assets", "GDI took another font");
        let missing: Vec<String> = text
            .iter()
            .zip(&glyphs)
            .filter(|(_, g)| **g == 0xFFFF)
            .map(|(c, _)| format!("{c:X}"))
            .collect();
        assert!(missing.is_empty(), "not in Segoe MDL2 Assets: {missing:?}");
    }

    /// Keys typed while a field waits to open again change its text as the field would: a letter replaces the selection,
    /// Backspace removes it or the letter before the caret, and the caret follows.
    #[test]
    fn keys_for_a_waiting_field_edit_its_text() {
        let core = AppCore::headless(blaze_app_core::Viewport {
            width: 1,
            height: 1,
            scale_factor: 1.0,
        });
        let tree = Renaming::Tree {
            path: PathBuf::from("x"),
            what: core.folder_named(Path::new("x")),
            text: String::new(),
            why: None,
        };
        let mut kept = Kept {
            what: tree,
            typed: "pic05.jpg".into(),
            sel: 5 << 16, // "pic05" selected, as a field opens
            tries: 0,
        };
        kept.typed_key(&[u16::from(b'H')]);
        assert_eq!((kept.typed.as_str(), kept.sel), ("H.jpg", 1 | (1 << 16)));
        kept.typed_key(&[u16::from(b'a')]);
        kept.typed_key(&[0x08]);
        kept.typed_key(&[0x08]);
        kept.typed_key(&[0x08]);
        assert_eq!((kept.typed.as_str(), kept.sel), (".jpg", 0));
        // A letter beyond the Basic Plane is two units, given together.
        let face: Vec<u16> = "\u{1F600}".encode_utf16().collect();
        kept.typed_key(&face);
        assert_eq!(
            (kept.typed.as_str(), kept.sel),
            ("\u{1F600}.jpg", 2 | (2 << 16))
        );
        // Backspace after it takes both halves, not one.
        kept.typed_key(&[0x08]);
        assert_eq!((kept.typed.as_str(), kept.sel), (".jpg", 0));
        kept.typed_key(&face);
        kept.typed_key(&[0x0D]); // a control key changes nothing
                                 // Ctrl+Backspace takes the word before the caret.
        let mut words = Kept {
            what: kept.what.clone(),
            typed: "Holiday photo 12.jpg".into(),
            sel: 16 | (16 << 16), // after "12"
            tries: 0,
        };
        words.typed_key(&[0x7F]);
        assert_eq!(words.typed, "Holiday photo .jpg");
        assert_eq!(word_start(&"a b".encode_utf16().collect::<Vec<_>>(), 3), 2);
        // In a path, a folder at a time (Armin: the whole of `C:\Users\Public` went).
        let path: Vec<u16> = r"C:\Users\Public".encode_utf16().collect();
        assert_eq!(word_start_in(&path, path.len(), true), 9, r"C:\Users\");
        assert_eq!(word_start_in(&path, 9, true), 3, r"C:\");
        assert_eq!(word_start_in(&path, 3, true), 0);
        // In a name, as before.
        assert_eq!(word_start(&path, path.len()), 0);
        // The caret after a word taken out before it: back by as much; inside it, at its start.
        assert_eq!(after_taking(12, 4, 9), 7);
        assert_eq!(after_taking(6, 4, 9), 4);
        assert_eq!(after_taking(2, 4, 9), 2);
        assert_eq!(kept.typed, "\u{1F600}.jpg");
    }

    /// A call that can come back into a window procedure, made while the shared state is borrowed, is caught in a build
    /// with debug assertions, whether anything comes back or not.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "while Browse's shared state is borrowed")]
    fn a_call_while_borrowed_is_caught() {
        SHARED.with(|s| {
            let _held = s.borrow();
            free_to_call("SendMessageW");
        });
    }

    #[test]
    fn a_call_while_nothing_is_borrowed_passes() {
        free_to_call("SendMessageW");
    }

    /// A folder's name with the eye after it is shortened at the end when the eye needs the room, never between the two
    /// halves of a character such as an emoji.
    #[test]
    fn a_name_makes_room_for_the_eye() {
        let units = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        let wide = |t: &[u16]| t.len() as i32 * 10;
        assert_eq!(fit_end(&units("Trips"), 50, wide), (units("Trips"), 50));
        assert_eq!(
            fit_end(&units("Holiday photos"), 80, wide),
            (units("Holiday\u{2026}"), 80)
        );
        // "Ab🌊cd": shortened to four units, it would end in half the wave, so it's three and the ellipsis.
        let (short, _) = fit_end(&units("Ab\u{1F30A}cd"), 50, wide);
        assert_eq!(String::from_utf16(&short).unwrap(), "Ab\u{1F30A}\u{2026}");
        let (short, _) = fit_end(&units("Ab\u{1F30A}cd"), 40, wide);
        assert_eq!(String::from_utf16(&short).unwrap(), "Ab\u{2026}");
    }

    const CELL: (i32, i32, i32, i32) = (10, 0, 100, 150);

    #[test]
    fn a_box_selects_the_cells_it_touches_line_by_line() {
        let at = |x, y| POINT { x, y };
        // Four columns of 100 from x=10: a box over the second and third column of the first two lines.
        let runs = box_cells(at(150, 20), at(250, 200), CELL, 4, 50);
        assert_eq!(runs, vec![1..3, 5..7]);
    }

    #[test]
    fn a_box_stops_at_the_last_cell_and_past_the_columns() {
        let at = |x, y| POINT { x, y };
        assert_eq!(
            box_cells(at(10, 0), at(900, 1000), CELL, 4, 10),
            vec![0..4, 4..8, 8..10]
        );
        assert!(
            box_cells(at(500, 0), at(600, 100), CELL, 4, 10).is_empty(),
            "right of every column"
        );
        assert!(
            box_cells(at(0, 0), at(5, 100), CELL, 4, 10).is_empty(),
            "left of the first"
        );
        assert!(
            box_cells(at(10, 0), at(50, 50), CELL, 4, 0).is_empty(),
            "no rows"
        );
    }
}
