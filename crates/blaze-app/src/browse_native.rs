//! Browse in Windows' own list control (task #260, `BLAZE_BROWSE=native`): the comparison with egui.
//!
//! A child window at the left of the main one holds the buttons, the filter and a `SysListView32` in its Details view,
//! with the Explorer theme. **The control only shows what the core gives it**, so none of Explorer's machinery runs:
//! no thumbnail cache, no shell extensions, no folder history. Icons and type names come from the file's extension
//! alone (`SHGFI_USEFILEATTRIBUTES`), which reads the registry, never the file or its drive.
//!
//! **The list never has the keyboard.** A click is answered here from a hit test and not passed on, so the control
//! never takes the focus, and every key still goes through winit to the core, which knows what it means while Browse
//! has the keys. Only the filter is a real text field.
//!
//! The control asks for a row's text while it paints, from inside Windows' own message dispatch, where the core can't
//! be reached. So the rows are copied here when their version changes ([`NativePane::sync`]), the dates and sizes only
//! for the rows in view, and what somebody did waits in [`take_events`] until the app's next turn.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

use blaze_app_core::browse::{At, Sort, SortBy};
use blaze_app_core::AppCore;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, FILETIME, HWND, LPARAM, LRESULT, POINT, RECT, SYSTEMTIME, WPARAM,
};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontIndirectW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW,
    EndPaint, FillRect, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_NORMAL, HBRUSH, HDC,
    HFONT, HGDIOBJ, LOGFONTW, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Controls::{
    SetWindowTheme, DRAWITEMSTRUCT, HDITEMW, LVCOLUMNW, LVHITTESTINFO, LVITEMW, NMCUSTOMDRAW,
    NMHDR, NMLISTVIEW, NMLVDISPINFOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::Shell::{
    DefSubclassProc, SHGetFileInfoW, SetWindowSubclass, StrFormatKBSizeW, SHFILEINFOW,
    SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowTextLengthW, GetWindowTextW,
    LoadCursorW, PostMessageW, RegisterClassExW, SendMessageW, SetWindowPos, SetWindowTextW,
    ShowWindow, HMENU, IDC_ARROW, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_TABSTOP, WS_VISIBLE,
};

use crate::browse_pane::{self, Event};

// Messages and styles, as numbers: the crate's typed wrappers differ from one constant to the next.
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETFOCUS: u32 = 0x0007;
const WM_SETFONT: u32 = 0x0030;
const WM_DRAWITEM: u32 = 0x002B;
const WM_NOTIFY: u32 = 0x004E;
const WM_COMMAND: u32 = 0x0111;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_APP_BOUNCE: u32 = 0x8000 + 0x260;

const VK_TAB: usize = 0x09;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
const VK_DOWN: usize = 0x28;

const BN_CLICKED: u32 = 0;
const EN_CHANGE: u32 = 0x0300;
const BS_OWNERDRAW: u32 = 0x000B;
const ES_AUTOHSCROLL: u32 = 0x0080;
const SS_LEFTNOWORDWRAP: u32 = 0x000C;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_NOPREFIX: u32 = 0x0080;
const SS_CENTERIMAGE: u32 = 0x0200;
const EM_SETCUEBANNER: u32 = 0x1501;

const LVS_REPORT: u32 = 0x0001;
const LVS_SINGLESEL: u32 = 0x0004;
const LVS_SHOWSELALWAYS: u32 = 0x0008;
const LVS_SHAREIMAGELISTS: u32 = 0x0040;
const LVS_OWNERDATA: u32 = 0x1000;
const LVS_EX_FULLROWSELECT: usize = 0x0020;
const LVS_EX_DOUBLEBUFFER: usize = 0x0001_0000;
const LVM_SETBKCOLOR: u32 = 0x1001;
const LVM_SETIMAGELIST: u32 = 0x1003;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const LVM_REDRAWITEMS: u32 = 0x1015;
const LVM_SETCOLUMNWIDTH: u32 = 0x101E;
const LVM_GETHEADER: u32 = 0x101F;
const LVM_SETTEXTCOLOR: u32 = 0x1024;
const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
const LVM_GETTOPINDEX: u32 = 0x1027;
const LVM_GETCOUNTPERPAGE: u32 = 0x1028;
const LVM_SETITEMSTATE: u32 = 0x102B;
const LVM_SETITEMCOUNT: u32 = 0x102F;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
const LVM_HITTEST: u32 = 0x1012;
const LVM_INSERTCOLUMNW: u32 = 0x1061;
const LVSICF_NOSCROLL: usize = 0x0002;
const LVSIL_SMALL: usize = 1;
const LVIS_FOCUSED: u32 = 0x0001;
const LVIS_SELECTED: u32 = 0x0002;
const LVIF_TEXT: u32 = 0x0001;
const LVIF_IMAGE: u32 = 0x0002;
const LVIF_STATE: u32 = 0x0008;
const LVCF_FMT: u32 = 0x0001;
const LVCF_WIDTH: u32 = 0x0002;
const LVCF_TEXT: u32 = 0x0004;
const LVCFMT_RIGHT: i32 = 0x0001;
const HDM_GETITEMW: u32 = 0x120B;
const HDM_SETITEMW: u32 = 0x120C;
const HDI_FORMAT: u32 = 0x0004;
const HDF_SORTDOWN: i32 = 0x0200;
const HDF_SORTUP: i32 = 0x0400;

const NM_CUSTOMDRAW: u32 = (-12i32) as u32;
const LVN_GETDISPINFOW: u32 = (-177i32) as u32;
const LVN_COLUMNCLICK: u32 = (-108i32) as u32;
const CDDS_PREPAINT: u32 = 0x0001;
const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
const CDRF_DODEFAULT: isize = 0;
const CDRF_NOTIFYITEMDRAW: isize = 0x20;
const WM_KILLFOCUS: u32 = 0x0008;
const ODS_SELECTED: u32 = 0x0001;
const ODS_DISABLED: u32 = 0x0004;

const ID_BACK: usize = 1;
const ID_FORWARD: usize = 2;
const ID_UP: usize = 3;
const ID_FILTER: usize = 4;
const ID_LIST: usize = 5;

/// Explorer's colours in its Details view, light and dark.
struct Colors {
    back: u32,
    text: u32,
    dim: u32,
    field: u32,
    edge: u32,
    pressed: u32,
}

const LIGHT: Colors = Colors {
    back: 0xFFFFFF,
    text: 0x000000,
    dim: 0x6E6E6E,
    field: 0xF9F9F9,
    edge: 0xE5E5E5,
    pressed: 0xE5E5E5,
};
const DARK: Colors = Colors {
    back: 0x191919,
    text: 0xFFFFFF,
    dim: 0x9E9E9E,
    field: 0x2B2B2B,
    edge: 0x3A3A3A,
    pressed: 0x3A3A3A,
};

/// A colour as `0xRRGGBB` for GDI, which wants `0x00BBGGRR`.
fn rgb(c: u32) -> COLORREF {
    COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A row as the control is told it.
#[derive(Default)]
struct RowText {
    name: Vec<u16>,
    icon: i32,
    kind: Vec<u16>,
    date: Vec<u16>,
    size: Vec<u16>,
}

/// What the control's window procedures read and write, on the app's one thread.
#[derive(Default)]
struct Shared {
    version: u64,
    rows: Vec<RowText>,
    events: Vec<Event>,
    dark: bool,
    root: isize,
    pane: isize,
    list: isize,
    filter: isize,
    /// While the app itself puts text in the filter, which isn't somebody typing.
    quiet: bool,
    /// While the list is told it has the focus, which it doesn't.
    pretending: bool,
    back_brush: isize,
    field_brush: isize,
    icon_font: isize,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

/// What somebody did since the last turn.
pub fn take_events() -> Vec<Event> {
    SHARED.with(|s| std::mem::take(&mut s.borrow_mut().events))
}

fn push(event: Event) {
    SHARED.with(|s| s.borrow_mut().events.push(event));
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    // SAFETY: a message to one of our own windows, with arguments of the kind it takes.
    unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

/// The pane and its controls.
pub struct NativePane {
    pane: HWND,
    list: HWND,
    header: HWND,
    buttons: [HWND; 3],
    path: HWND,
    filter: HWND,
    font: HFONT,
    icon_font: HFONT,
    scale: f64,
    shown: bool,
    rect: (i32, i32, i32, i32),
    dark: Option<bool>,
    version: Option<u64>,
    focus: Option<usize>,
    has_keys: Option<bool>,
    sort: Option<Sort>,
    in_view: Option<(u64, usize, usize)>,
    facts_version: u64,
    folder: Option<Option<PathBuf>>,
    can: [bool; 3],
    /// Icon and type name by extension, read from the registry once.
    kinds: HashMap<String, (i32, Vec<u16>)>,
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
            let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
            let pane = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR::null(),
                style,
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
            let child = |class: PCWSTR, text: PCWSTR, style: u32, id: usize| {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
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
            let glyphs = [w!("\u{E72B}"), w!("\u{E72A}"), w!("\u{E74A}")];
            let ids = [ID_BACK, ID_FORWARD, ID_UP];
            let buttons = [0, 1, 2].map(|i| child(w!("Button"), glyphs[i], BS_OWNERDRAW, ids[i]));
            let path = child(
                w!("Static"),
                PCWSTR::null(),
                SS_LEFTNOWORDWRAP | SS_ENDELLIPSIS | SS_NOPREFIX | SS_CENTERIMAGE,
                0,
            );
            let filter = child(
                w!("Edit"),
                PCWSTR::null(),
                ES_AUTOHSCROLL | WS_TABSTOP.0,
                ID_FILTER,
            );
            let cue = wide("Filter by name");
            send(filter, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            let list_style = LVS_REPORT
                | LVS_OWNERDATA
                | LVS_SINGLESEL
                | LVS_SHOWSELALWAYS
                | LVS_SHAREIMAGELISTS;
            let list = child(w!("SysListView32"), PCWSTR::null(), list_style, ID_LIST);
            let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
            send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex as isize);
            let header = HWND(send(list, LVM_GETHEADER, 0, 0) as *mut core::ffi::c_void);
            let _ = SetWindowSubclass(list, Some(list_proc), 1, 0);
            let _ = SetWindowSubclass(filter, Some(filter_proc), 1, 0);
            let mut me = NativePane {
                pane,
                list,
                header,
                buttons,
                path,
                filter,
                font: HFONT::default(),
                icon_font: HFONT::default(),
                scale: 0.0,
                shown: false,
                rect: (0, 0, 0, 0),
                dark: None,
                version: None,
                focus: None,
                has_keys: None,
                sort: None,
                in_view: None,
                facts_version: u64::MAX,
                folder: None,
                can: [true; 3],
                kinds: HashMap::new(),
            };
            me.columns();
            me.rescale(scale);
            // The system's small icons, shared with Explorer and never destroyed by the control (LVS_SHAREIMAGELISTS).
            let mut info = SHFILEINFOW::default();
            let icons = SHGetFileInfoW(
                w!(".txt"),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
            );
            send(list, LVM_SETIMAGELIST, LVSIL_SMALL, icons as isize);
            SHARED.with(|s| {
                let mut s = s.borrow_mut();
                s.root = root;
                s.pane = pane.0 as isize;
                s.list = list.0 as isize;
                s.filter = filter.0 as isize;
            });
            Some(me)
        }
    }

    fn columns(&self) {
        let columns = [
            ("Name", 0),
            ("Date modified", 0),
            ("Type", 0),
            ("Size", LVCFMT_RIGHT),
        ];
        for (i, (name, fmt)) in columns.into_iter().enumerate() {
            let mut text = wide(name);
            let column = LVCOLUMNW {
                mask: windows::Win32::UI::Controls::LVCOLUMNW_MASK(
                    LVCF_FMT | LVCF_WIDTH | LVCF_TEXT,
                ),
                fmt: windows::Win32::UI::Controls::LVCOLUMNW_FORMAT(fmt),
                cx: 100,
                pszText: windows::core::PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            send(
                self.list,
                LVM_INSERTCOLUMNW,
                i,
                &column as *const _ as isize,
            );
        }
    }

    /// Fonts and column widths for another display scale.
    fn rescale(&mut self, scale: f64) {
        if (scale - self.scale).abs() < 0.001 {
            return;
        }
        self.scale = scale;
        let font = |face: &str, points: f64| {
            let mut lf = LOGFONTW {
                lfHeight: -((points * 96.0 / 72.0 * scale).round() as i32),
                lfWeight: FW_NORMAL.0 as i32,
                lfQuality: CLEARTYPE_QUALITY,
                ..Default::default()
            };
            for (dst, src) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                *dst = src;
            }
            // SAFETY: a font from a filled-in description.
            unsafe { CreateFontIndirectW(&lf) }
        };
        let old = (self.font, self.icon_font);
        // Explorer's own: Segoe UI at 9 points, and the icon font for its buttons.
        self.font = font("Segoe UI", 9.0);
        self.icon_font = font("Segoe Fluent Icons", 10.0);
        let f = self.font.0 as usize;
        for h in [self.list, self.path, self.filter, self.header] {
            send(h, WM_SETFONT, f, 1);
        }
        SHARED.with(|s| s.borrow_mut().icon_font = self.icon_font.0 as isize);
        if !old.0.is_invalid() {
            // SAFETY: the fonts the controls used before, which nothing uses any more.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0 .0));
                let _ = DeleteObject(HGDIOBJ(old.1 .0));
            }
        }
        self.rect = (0, 0, 0, 0); // lay out again
    }

    fn px(&self, points: f64) -> i32 {
        (points * self.scale).round() as i32
    }

    fn layout(&mut self, rect: (i32, i32, i32, i32)) {
        if rect == self.rect {
            return;
        }
        self.rect = rect;
        let (x, y, w, h) = rect;
        let place = |hw: HWND, x: i32, y: i32, w: i32, h: i32| {
            // SAFETY: moving one of our own windows.
            unsafe {
                let _ = SetWindowPos(
                    hw,
                    None,
                    x,
                    y,
                    w.max(0),
                    h.max(0),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        };
        place(self.pane, x, y, w, h);
        let pad = self.px(8.0);
        let button = self.px(32.0);
        for (i, b) in self.buttons.iter().enumerate() {
            place(
                *b,
                pad + i as i32 * (button + self.px(2.0)),
                pad,
                button,
                button,
            );
        }
        let path_x = pad + 3 * (button + self.px(2.0)) + self.px(6.0);
        place(self.path, path_x, pad, w - path_x - pad, button);
        let field_y = pad + button + self.px(8.0);
        let field_h = self.px(30.0);
        let inner = self.px(8.0);
        let text_h = self.px(18.0);
        place(
            self.filter,
            pad + inner,
            field_y + (field_h - text_h) / 2,
            w - 2 * (pad + inner),
            text_h,
        );
        let list_y = field_y + field_h + self.px(8.0);
        place(self.list, 0, list_y, w, h - list_y);
        // Name takes what the date, the type and the size leave, less the scroll bar.
        let (date, kind, size) = (self.px(128.0), self.px(96.0), self.px(72.0));
        let name = (w - date - kind - size - self.px(20.0)).max(self.px(120.0));
        for (i, cx) in [name, date, kind, size].into_iter().enumerate() {
            send(self.list, LVM_SETCOLUMNWIDTH, i, cx as isize);
        }
    }

    fn theme(&mut self, dark: bool) {
        if self.dark == Some(dark) {
            return;
        }
        self.dark = Some(dark);
        let c = if dark { &DARK } else { &LIGHT };
        let theme = |h: HWND, name: PCWSTR| {
            crate::darkmode::allow_for_window(h.0 as isize);
            // SAFETY: a theme name for one of our own controls.
            unsafe {
                let _ = SetWindowTheme(h, name, PCWSTR::null());
            }
        };
        // Explorer's own list is drawn with the ItemsView classes, whose selection is grey in the dark and light blue in
        // the light; the plain Explorer theme outlines it in blue.
        if dark {
            theme(self.list, w!("DarkMode_ItemsView"));
            theme(self.header, w!("DarkMode_ItemsView"));
            theme(self.filter, w!("DarkMode_CFD"));
        } else {
            theme(self.list, w!("ItemsView"));
            theme(self.header, w!("ItemsView"));
            theme(self.filter, w!("CFD"));
        }
        send(self.list, LVM_SETBKCOLOR, 0, rgb(c.back).0 as isize);
        send(self.list, LVM_SETTEXTBKCOLOR, 0, rgb(c.back).0 as isize);
        send(self.list, LVM_SETTEXTCOLOR, 0, rgb(c.text).0 as isize);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.dark = dark;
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
        // SAFETY: repaint our own windows.
        unsafe {
            let _ = InvalidateRect(Some(self.pane), None, true);
            for h in [self.list, self.header, self.filter, self.path] {
                let _ = InvalidateRect(Some(h), None, true);
            }
        }
    }

    /// Bring the pane up to date with the core: whether it's there, where, its rows, the focus, the order, the buttons
    /// and the filter. Cheap when nothing changed. `top` is the window's chrome above the picture, in pixels.
    pub fn sync(&mut self, core: &mut AppCore, size: (u32, u32), top: u32, scale: f64) {
        let on = core.browse_on_screen();
        if on != self.shown {
            self.shown = on;
            // SAFETY: showing or hiding our own window, without taking the activation.
            unsafe {
                let _ = ShowWindow(self.pane, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            if !on && self.filter_has_focus() {
                self.give_back_focus();
            }
        }
        if !on {
            return;
        }
        self.rescale(scale);
        let width = browse_pane::width_px(scale) as i32;
        self.layout((
            0,
            top as i32,
            width.min(size.0 as i32),
            size.1 as i32 - top as i32,
        ));
        self.theme(core.hud_dark);
        let view = core.browse_view();
        if self.version != Some(view.version) {
            self.version = Some(view.version);
            self.rows(core, view.rows, view.version);
            self.focus = None;
            self.in_view = None;
            if let Some(top) = view.top {
                self.scroll_to_top(top);
            }
        }
        if self.has_keys != Some(view.has_keys) {
            self.has_keys = Some(view.has_keys);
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
        if self.focus != view.focus {
            self.select(view.focus);
        }
        if self.sort != Some(view.sort) {
            self.sort = Some(view.sort);
            self.arrows(view.sort);
        }
        if self.folder.as_ref() != Some(&view.folder) {
            let text = match &view.folder {
                Some(folder) => folder.display().to_string(),
                None => "Everything open".to_string(),
            };
            // SAFETY: text for our own control.
            unsafe {
                let _ = SetWindowTextW(self.path, PCWSTR(wide(&text).as_ptr()));
            }
            self.folder = Some(view.folder.clone());
        }
        let can = [view.can_go_back, view.can_go_forward, view.can_go_up];
        if can != self.can {
            self.can = can;
            for (b, on) in self.buttons.iter().zip(can) {
                // SAFETY: our own buttons.
                unsafe {
                    let _ = EnableWindow(*b, on);
                }
            }
        }
        if !self.filter_has_focus() && self.filter_text() != view.filter {
            SHARED.with(|s| s.borrow_mut().quiet = true);
            // SAFETY: text for our own control.
            unsafe {
                let _ = SetWindowTextW(self.filter, PCWSTR(wide(&view.filter).as_ptr()));
            }
            SHARED.with(|s| s.borrow_mut().quiet = false);
        }
        self.rows_in_view(core, view.version, view.rows);
    }

    /// The rows' names and icons, for a new version. Dates and sizes come for the rows in view.
    fn rows(&mut self, core: &AppCore, count: usize, version: u64) {
        let mut rows = Vec::with_capacity(count);
        for row in 0..count {
            let Some(r) = core.browse_row(row) else {
                rows.push(RowText::default());
                continue;
            };
            let (icon, kind) = self.icon(&r.name, r.is_folder);
            let name = if r.folder.is_empty() {
                wide(&r.name)
            } else {
                wide(&format!("{}  ·  {}", r.name, r.folder))
            };
            rows.push(RowText {
                name,
                icon,
                kind,
                ..Default::default()
            });
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.rows = rows;
            s.version = version;
        });
        send(self.list, LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
        // SAFETY: repaint our own control.
        unsafe {
            let _ = InvalidateRect(Some(self.list), None, false);
        }
    }

    /// The system's icon and type name for a file of this kind, by its extension alone.
    fn icon(&mut self, name: &str, folder: bool) -> (i32, Vec<u16>) {
        let key = kind_key(name, folder);
        if let Some(known) = self.kinds.get(&key) {
            return known.clone();
        }
        let (icon, kind) = shell_kind(&key, folder);
        let known = (icon, wide(&kind));
        self.kinds.insert(key, known.clone());
        known
    }

    fn scroll_to_top(&self, row: usize) {
        if SHARED.with(|s| s.borrow().rows.is_empty()) {
            return;
        }
        // Down to the last row first, then up to this one, so that it ends up at the top as far as that goes.
        let last = SHARED.with(|s| s.borrow().rows.len()) - 1;
        let page = send(self.list, LVM_GETCOUNTPERPAGE, 0, 0).max(1) as usize;
        send(self.list, LVM_ENSUREVISIBLE, (row + page - 1).min(last), 0);
        send(self.list, LVM_ENSUREVISIBLE, row, 0);
    }

    fn select(&mut self, focus: Option<usize>) {
        let state = |row: isize, on: bool| {
            let bits = LVIS_SELECTED | LVIS_FOCUSED;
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
        state(-1, false);
        if let Some(row) = focus {
            state(row as isize, true);
            send(self.list, LVM_ENSUREVISIBLE, row, 0);
        }
        self.focus = focus;
    }

    fn arrows(&self, sort: Sort) {
        let column = match sort.by {
            SortBy::Folder | SortBy::Name => 0,
            SortBy::Modified => 1,
            SortBy::Kind => 2,
            SortBy::Size => 3,
        };
        for i in 0..4 {
            let mut item = HDITEMW {
                mask: windows::Win32::UI::Controls::HDI_MASK(HDI_FORMAT),
                ..Default::default()
            };
            send(self.header, HDM_GETITEMW, i, &mut item as *mut _ as isize);
            let mut fmt = item.fmt.0 & !(HDF_SORTUP | HDF_SORTDOWN);
            if i == column {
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

    /// Tell the core which rows are in view, and fill in their dates and sizes once the drive has said them.
    fn rows_in_view(&mut self, core: &mut AppCore, version: u64, count: usize) {
        if count == 0 {
            return;
        }
        let first = send(self.list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
        let page = send(self.list, LVM_GETCOUNTPERPAGE, 0, 0).max(1) as usize;
        let last = (first + page).min(count - 1);
        let facts = core.browse_tiles_version();
        let moved = self.in_view != Some((version, first, last));
        if !moved && facts == self.facts_version {
            return;
        }
        if moved {
            self.in_view = Some((version, first, last));
            let at = |row| At { version, row };
            browse_pane::apply(
                core,
                Event::InView {
                    first: at(first),
                    last: at(last),
                    pixels: self.px(16.0) as u32,
                },
            );
        }
        self.facts_version = facts;
        let mut texts = Vec::new();
        for row in first..=last {
            let Some(f) = core.browse_facts(row) else {
                continue;
            };
            let date = f.modified.map(short_date).unwrap_or_default();
            let size = f.size.map(explorer_size).unwrap_or_default();
            texts.push((row, wide(&date), wide(&size)));
        }
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            for (row, date, size) in texts {
                if let Some(r) = s.rows.get_mut(row) {
                    r.date = date;
                    r.size = size;
                }
            }
        });
        send(self.list, LVM_REDRAWITEMS, first, last as isize);
    }

    fn filter_has_focus(&self) -> bool {
        // SAFETY: which window has the keyboard.
        unsafe { GetFocus() == self.filter }
    }

    fn filter_text(&self) -> String {
        // SAFETY: reading our own control's text into a buffer of its length.
        unsafe {
            let n = GetWindowTextLengthW(self.filter).max(0) as usize;
            let mut buf = vec![0u16; n + 1];
            let got = GetWindowTextW(self.filter, &mut buf).max(0) as usize;
            String::from_utf16_lossy(&buf[..got])
        }
    }

    fn give_back_focus(&self) {
        let root = SHARED.with(|s| s.borrow().root);
        // SAFETY: the keyboard back to the main window.
        unsafe {
            let _ = SetFocus(Some(hwnd(root)));
        }
    }

    /// Ctrl+F while Browse has the keys: into the filter.
    pub fn focus_filter(&self) {
        // SAFETY: the keyboard to our own field.
        unsafe {
            let _ = SetFocus(Some(self.filter));
            send(self.filter, 0x00B1, 0, -1); // EM_SETSEL: all of it, to type over
        }
    }
}

impl Drop for NativePane {
    fn drop(&mut self) {
        // SAFETY: our own window and fonts, which nothing uses after this.
        unsafe {
            let _ = DestroyWindow(self.pane);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            let _ = DeleteObject(HGDIOBJ(self.icon_font.0));
        }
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

unsafe extern "system" fn pane_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NOTIFY => {
            let hdr = &*(lp.0 as *const NMHDR);
            if hdr.idFrom == ID_LIST {
                if let Some(r) = list_notify(hdr, lp) {
                    return LRESULT(r);
                }
            }
        }
        WM_COMMAND => {
            let id = loword(wp.0);
            let code = hiword(wp.0);
            match (id, code) {
                (ID_BACK, BN_CLICKED) => push(Event::Back),
                (ID_FORWARD, BN_CLICKED) => push(Event::Forward),
                (ID_UP, BN_CLICKED) => push(Event::Up),
                (ID_FILTER, EN_CHANGE) => {
                    let (quiet, filter) = SHARED.with(|s| (s.borrow().quiet, s.borrow().filter));
                    if !quiet {
                        let f = hwnd(filter);
                        let n = GetWindowTextLengthW(f).max(0) as usize;
                        let mut buf = vec![0u16; n + 1];
                        let got = GetWindowTextW(f, &mut buf).max(0) as usize;
                        push(Event::Filter(String::from_utf16_lossy(&buf[..got])));
                    }
                }
                _ => {}
            }
            if code == BN_CLICKED && (ID_BACK..=ID_UP).contains(&id) {
                // A button press leaves the keys where they are.
                let root = SHARED.with(|s| s.borrow().root);
                let _ = SetFocus(Some(hwnd(root)));
            }
            return LRESULT(0);
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dark = SHARED.with(|s| s.borrow().dark);
            let c = if dark { &DARK } else { &LIGHT };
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
        WM_LBUTTONDOWN => push(Event::TakeKeys(true)),
        WM_APP_BOUNCE => {
            let root = SHARED.with(|s| s.borrow().root);
            let _ = SetFocus(Some(hwnd(root)));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// The list's notifications. `None` for the control's own answer.
unsafe fn list_notify(hdr: &NMHDR, lp: LPARAM) -> Option<isize> {
    match hdr.code {
        LVN_GETDISPINFOW => {
            let info = &mut *(lp.0 as *mut NMLVDISPINFOW);
            let item = &mut info.item;
            SHARED.with(|s| {
                let s = s.borrow();
                let Some(row) = s.rows.get(item.iItem.max(0) as usize) else {
                    return;
                };
                if item.mask.0 & LVIF_IMAGE != 0 {
                    item.iImage = row.icon;
                }
                if item.mask.0 & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
                    let text: &[u16] = match item.iSubItem {
                        0 => &row.name,
                        1 => &row.date,
                        2 => &row.kind,
                        _ => &row.size,
                    };
                    let n = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                    let n = n.min(item.cchTextMax as usize - 1);
                    std::ptr::copy_nonoverlapping(text.as_ptr(), item.pszText.0, n);
                    *item.pszText.0.add(n) = 0;
                }
            });
            Some(0)
        }
        LVN_COLUMNCLICK => {
            let nm = &*(lp.0 as *const NMLISTVIEW);
            let by = match nm.iSubItem {
                0 => SortBy::Name,
                1 => SortBy::Modified,
                2 => SortBy::Kind,
                _ => SortBy::Size,
            };
            push(Event::Sort(by));
            push(Event::TakeKeys(true));
            Some(0)
        }
        _ => None,
    }
}

/// The list itself: clicks are answered from a hit test so that it never takes the keyboard, and the header's text is
/// light in the dark.
unsafe extern "system" fn list_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => {
            let mut hit = LVHITTESTINFO {
                pt: POINT {
                    x: (lp.0 & 0xFFFF) as i16 as i32,
                    y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
                },
                ..Default::default()
            };
            let row = send(h, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
            let version = SHARED.with(|s| s.borrow().version);
            if row >= 0 {
                let at = At {
                    version,
                    row: row as usize,
                };
                push(if msg == WM_LBUTTONDBLCLK {
                    Event::Open(at)
                } else {
                    Event::Click(at)
                });
            } else {
                push(Event::TakeKeys(true));
            }
            return LRESULT(0);
        }
        WM_SETFOCUS if !SHARED.with(|s| s.borrow().pretending) => {
            // Whatever gave it the keyboard anyway, it goes back to the main window.
            let pane = SHARED.with(|s| s.borrow().pane);
            let _ = PostMessageW(Some(hwnd(pane)), WM_APP_BOUNCE, WPARAM(0), LPARAM(0));
        }
        WM_NOTIFY => {
            let hdr = &*(lp.0 as *const NMHDR);
            let dark = SHARED.with(|s| s.borrow().dark);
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

/// The filter: Return opens what the focus is at, Down and Tab go into the list, and Esc clears it, then leaves it.
unsafe extern "system" fn filter_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let root = || hwnd(SHARED.with(|s| s.borrow().root));
    match (msg, wp.0) {
        (WM_KEYDOWN, VK_RETURN) => {
            push(Event::OpenFocus);
            let _ = SetFocus(Some(root()));
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_DOWN | VK_TAB) => {
            push(Event::TakeKeys(true));
            let _ = SetFocus(Some(root()));
            return LRESULT(0);
        }
        (WM_KEYDOWN, VK_ESCAPE) => {
            if GetWindowTextLengthW(h) > 0 {
                let _ = SetWindowTextW(h, w!(""));
            } else {
                push(Event::TakeKeys(true));
                let _ = SetFocus(Some(root()));
            }
            return LRESULT(0);
        }
        // Without a beep.
        (WM_CHAR, 0x0D | 0x1B | 0x09) => return LRESULT(0),
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// Back, Forward and Up, flat as in Explorer.
unsafe fn draw_button(d: &DRAWITEMSTRUCT) {
    let (dark, font) = SHARED.with(|s| (s.borrow().dark, s.borrow().icon_font));
    let c = if dark { &DARK } else { &LIGHT };
    let pressed = d.itemState.0 & ODS_SELECTED != 0;
    let disabled = d.itemState.0 & ODS_DISABLED != 0;
    let brush = CreateSolidBrush(rgb(if pressed { c.pressed } else { c.back }));
    FillRect(d.hDC, &d.rcItem, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let mut text = [0u16; 4];
    let n = GetWindowTextW(d.hwndItem, &mut text).max(0) as usize;
    let old = SelectObject(d.hDC, HGDIOBJ(font as *mut core::ffi::c_void));
    SetBkMode(d.hDC, TRANSPARENT);
    SetTextColor(d.hDC, rgb(if disabled { c.dim } else { c.text }));
    let mut rc = d.rcItem;
    DrawTextW(
        d.hDC,
        &mut text[..n],
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(d.hDC, old);
}

/// The pane's own background, and the rounded field round the filter.
unsafe fn paint_pane(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(h, &mut ps);
    let (dark, back, field, filter) = SHARED.with(|s| {
        let s = s.borrow();
        (s.dark, s.back_brush, s.field_brush, s.filter)
    });
    let c = if dark { &DARK } else { &LIGHT };
    FillRect(hdc, &ps.rcPaint, HBRUSH(back as *mut core::ffi::c_void));
    // The field goes round the edit control, which sits inside it.
    let mut r = RECT::default();
    let f = hwnd(filter);
    let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(f, &mut r);
    let mut pts = [
        POINT {
            x: r.left,
            y: r.top,
        },
        POINT {
            x: r.right,
            y: r.bottom,
        },
    ];
    windows::Win32::Graphics::Gdi::MapWindowPoints(None, Some(h), &mut pts);
    let (l, t, rr, b) = (pts[0].x, pts[0].y, pts[1].x, pts[1].y);
    let inner_x = (b - t) / 2 + 2;
    let pen = CreatePen(PS_SOLID, 1, rgb(c.edge));
    let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
    let old_brush = SelectObject(hdc, HGDIOBJ(field as *mut core::ffi::c_void));
    let pad_y = (b - t) / 3;
    let radius = (b - t) / 2;
    let _ = RoundRect(
        hdc,
        l - inner_x,
        t - pad_y,
        rr + inner_x,
        b + pad_y,
        radius,
        radius,
    );
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(HGDIOBJ(pen.0));
    let _ = EndPaint(h, &ps);
}
