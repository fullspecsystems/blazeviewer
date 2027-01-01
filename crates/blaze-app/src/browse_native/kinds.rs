//! Browse's menu of kinds on Windows (task #290): a small window of its own below its button. No menu of Windows' has two things to click in
//! a row. What's in it and what the keys do is [`crate::kinds_menu`]'s; this draws it and takes the clicks.
//!
//! It works as a menu does: it has the keyboard while the main window still looks active, and Esc, a click elsewhere or another window
//! closes it. That click isn't passed on. So it has the mouse, too, while it's open. But it isn't modal: the files behind it change with
//! each check.
//!
//! On every check and every eye lies a real check box, which draws nothing and lets the mouse through, as on the toolbar. The one where the
//! keys are has the keyboard, so Narrator says what it is and whether it's on.

use std::cell::RefCell;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontIndirectW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    GetObjectW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor,
    DRAW_TEXT_FORMAT, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HDC, HGDIOBJ,
    LOGFONTW, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetActiveWindow, SetCapture, SetFocus,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowRect, LoadCursorW,
    PostMessageW, RegisterClassExW, SetCursor, CS_DROPSHADOW, IDC_ARROW, SW_SHOW, WINDOW_STYLE,
    WNDCLASSEXW, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use super::{colors, draw_icon, guarded, hwnd, push, rgb, send, show_window, wide, SHARED};
use crate::browse_pane::{group, Event};
use crate::kinds_menu::{self as model, Key, Menu, Place, Row};

const WM_ACTIVATE: u32 = 0x0006;
const WM_GETTEXT: u32 = 0x000D;
const WM_GETTEXTLENGTH: u32 = 0x000E;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_NOTIFY: u32 = 0x004E;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCACTIVATE: u32 = 0x0086;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_SYSCHAR: u32 = 0x0106;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const WM_PAINT: u32 = 0x000F;

const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;

/// This one's number among the main window's subclasses.
const ACTIVE: usize = 0x4B49;

/// The menu while it's open.
struct Open {
    window: isize,
    main: isize,
    rows: Vec<Row>,
    menu: Menu,
    /// The check boxes for a screen reader, one on each check and each eye.
    boxes: Vec<(Place, isize)>,
    /// Where the mouse button went down.
    pressed: Option<Place>,
    /// Where the mouse was last: it's told again when a window moves under it, and then the keys keep their place.
    mouse: (i32, i32),
    tip: isize,
    tip_words: Vec<u16>,
    scale: f64,
    dark: bool,
    font: isize,
    small: isize,
    icons: isize,
    /// Another window is in front already, and the menu goes with the next message.
    leaving: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

fn read<T>(f: impl FnOnce(&mut Open) -> T) -> Option<T> {
    OPEN.with(|o| o.borrow_mut().as_mut().map(f))
}

/// Below its button, with both right edges in one line, or where there's room on the screen.
fn place(button: RECT, size: (i32, i32), screen: RECT) -> (i32, i32) {
    let gap = (button.bottom - button.top) / 8;
    let x = (button.right - size.0).min(screen.right - size.0);
    let below = button.bottom + gap;
    let above = button.top - gap - size.1;
    let y = match below + size.1 > screen.bottom && above >= screen.top {
        true => above,
        false => below.min(screen.bottom - size.1),
    };
    (x.max(screen.left), y.max(screen.top))
}

/// Open it below its button.
pub(super) fn open(button: HWND) {
    close();
    let (main, dark, scale, font, icons, rows) = SHARED.with(|s| {
        let s = s.borrow();
        let rows = s.kinds.clone();
        (s.root, s.dark, s.scale, s.font, s.icon_font, rows)
    });
    let class = w!("BlazeBrowseKinds");
    // SAFETY: a window of our own with children of its own, on the main window's thread, owned by the main window. Nothing is borrowed
    // while Windows calls back.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc); // a second time fails harmlessly
        let mut from = RECT::default();
        let _ = GetWindowRect(button, &mut from);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let at = POINT {
            x: from.left,
            y: from.bottom,
        };
        let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
        let size = pixels(&rows, scale);
        let (x, y) = place(from, size, info.rcWork);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("Kinds of files"),
            WS_POPUP,
            x,
            y,
            size.0,
            size.1,
            Some(hwnd(main)),
            None,
            None,
            None,
        ) else {
            return;
        };
        crate::darkmode::allow_for_window(window.0 as isize);
        round(window);
        let mut lf = LOGFONTW::default();
        let _ = GetObjectW(
            HGDIOBJ(font as *mut _),
            std::mem::size_of::<LOGFONTW>() as i32,
            Some(&mut lf as *mut _ as *mut _),
        );
        lf.lfHeight = (f64::from(lf.lfHeight) * 0.89).round() as i32;
        let small = CreateFontIndirectW(&lf).0 as isize;
        OPEN.with(|o| {
            *o.borrow_mut() = Some(Open {
                window: window.0 as isize,
                main,
                rows,
                menu: Menu::default(),
                boxes: Vec::new(),
                pressed: None,
                mouse: (i32::MIN, i32::MIN),
                tip: 0,
                tip_words: Vec::new(),
                scale,
                dark,
                font,
                small,
                icons,
                leaving: false,
            })
        });
        make_boxes();
        let _ = SetWindowSubclass(hwnd(main), Some(main_proc), ACTIVE, 0);
        // A slideshow waits while it's open.
        crate::menu_loop::opened();
        let _ = show_window(window, SW_SHOW);
        let _ = SetFocus(Some(window));
        SetCapture(window);
    }
}

fn pixels(rows: &[Row], scale: f64) -> (i32, i32) {
    let px = |points: f64| (points * scale).round() as i32;
    (px(model::WIDTH), px(model::tops(rows).1))
}

/// Round corners as Windows' own menus have. Windows 10 has none and answers with an error.
unsafe fn round(window: HWND) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    let round = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        window,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &round as *const _ as *const _,
        std::mem::size_of_val(&round) as u32,
    );
}

/// Close it. The main window has the keyboard again, unless another window is in front.
pub(super) fn close() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    crate::menu_loop::closed();
    let (window, main) = (hwnd(open.window), hwnd(open.main));
    // SAFETY: our own windows on their thread. The menu is out of `OPEN` already, so that what Windows calls back finds it closed.
    unsafe {
        let _ = ReleaseCapture();
        let _ = RemoveWindowSubclass(main, Some(main_proc), ACTIVE);
        if !open.leaving {
            // First this, then the menu goes, or Windows looks for a window to activate by itself.
            let _ = SetActiveWindow(main);
            let _ = SetFocus(Some(main));
        }
        if open.tip != 0 {
            let _ = DestroyWindow(hwnd(open.tip));
        }
        let _ = DestroyWindow(window);
        let _ = DeleteObject(HGDIOBJ(open.small as *mut _));
    }
}

/// Another window of Blaze or another program is in front. Within that message the menu can't be destroyed: it still counts as active,
/// and Windows would put its owner in front again.
unsafe fn leave(window: HWND, other: HWND) {
    let Some(main) = read(|o| {
        o.leaving = true;
        hwnd(o.main)
    }) else {
        return;
    };
    if other != main {
        // It kept the look of an active window until now.
        send(main, WM_NCACTIVATE, 0, 0);
    }
    let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
}

/// What the folder has now, at each turn of the app.
pub(super) fn follow(rows: &[Row], dark: bool) {
    let news = read(|o| {
        let same_boxes = Place::all(&o.rows) == Place::all(rows);
        let changed = o.rows != rows || o.dark != dark;
        let was = std::mem::replace(&mut o.rows, rows.to_vec());
        o.dark = dark;
        o.menu.follow(rows);
        (o.window, changed, same_boxes, was)
    });
    let Some((window, true, same_boxes, was)) = news else {
        return;
    };
    // SAFETY: our own window, drawn again.
    unsafe {
        let _ = InvalidateRect(Some(hwnd(window)), None, false);
    }
    if !same_boxes {
        resize();
        make_boxes();
        return;
    }
    const EVENT_OBJECT_STATECHANGE: u32 = 0x800A;
    for (row, before) in rows.iter().zip(&was) {
        let places = [
            (false, row.listed != before.listed),
            (true, row.viewed != before.viewed),
        ];
        for (eye, _) in places.into_iter().filter(|p| p.1) {
            let kind = row.kind;
            if let Some(h) = box_of(Some(Place { kind, eye })) {
                tell(h, EVENT_OBJECT_STATECHANGE);
            }
        }
    }
}

fn tell(h: isize, event: u32) {
    #[link(name = "user32")]
    extern "system" {
        fn NotifyWinEvent(event: u32, hwnd: HWND, id_object: i32, id_child: i32);
    }
    const OBJID_CLIENT: i32 = -4;
    // SAFETY: a plain notification about a window of ours.
    unsafe { NotifyWinEvent(event, hwnd(h), OBJID_CLIENT, 0) };
}

fn box_of(place: Option<Place>) -> Option<isize> {
    let place = place?;
    read(|o| o.boxes.iter().find(|b| b.0 == place).map(|b| b.1))?
}

/// A kind came or went.
fn resize() {
    use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER};
    let Some((window, (w, h))) = read(|o| (o.window, pixels(&o.rows, o.scale))) else {
        return;
    };
    // SAFETY: our own window.
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = super::set_window_pos(hwnd(window), None, 0, 0, w, h, flags);
    }
}

/// Where a check or an eye is, in pixels. What's lit under the keys or the mouse.
fn target(rows: &[Row], place: Place, scale: f64) -> RECT {
    let px = |points: f64| (points * scale).round() as i32;
    let (tops, _) = model::tops(rows);
    let top = place.row(rows).map_or(0.0, |row| tops[row]);
    let middle = model::WIDTH - model::ROOM - model::EYE;
    let (left, right) = match place.eye {
        true => (middle + 1.0, model::WIDTH - model::ROOM),
        false => (model::ROOM, middle - 1.0),
    };
    RECT {
        left: px(left),
        right: px(right),
        top: px(top),
        bottom: px(top + model::ROW),
    }
}

/// The check boxes and the tooltips, made for the rows there are now.
fn make_boxes() {
    const BS_CHECKBOX: u32 = 0x2;
    let taken = read(|o| {
        let old = (std::mem::take(&mut o.boxes), std::mem::take(&mut o.tip));
        let places = Place::all(&o.rows);
        let rects: Vec<_> = places
            .iter()
            .map(|p| (*p, target(&o.rows, *p, o.scale)))
            .collect();
        (o.window, old, rects, o.menu.at, o.dark)
    });
    let Some((window, (boxes, tip), rects, at, dark)) = taken else {
        return;
    };
    let mut made = Vec::new();
    // SAFETY: children of our own window, made and destroyed on its thread, while nothing is borrowed.
    unsafe {
        for (i, (place, r)) in rects.iter().enumerate() {
            let Ok(h) = CreateWindowExW(
                WS_EX_TRANSPARENT,
                w!("BUTTON"),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_CHECKBOX),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(hwnd(window)),
                None,
                None,
                None,
            ) else {
                continue;
            };
            let _ = SetWindowSubclass(h, Some(box_proc), ACTIVE, i);
            made.push((*place, h.0 as isize));
        }
        let new_tip = make_tip(hwnd(window), &rects, dark);
        read(|o| (o.boxes, o.tip) = (made, new_tip));
        // The old ones go last, so that the keyboard goes from one of them to a new one.
        give_keyboard(at);
        if tip != 0 {
            let _ = DestroyWindow(hwnd(tip));
        }
        for (_, h) in boxes {
            let _ = DestroyWindow(hwnd(h));
        }
    }
}

/// A tooltip for each check and each eye, its words asked for when it shows ([`window_proc`]).
unsafe fn make_tip(window: HWND, rects: &[(Place, RECT)], dark: bool) -> isize {
    use windows::Win32::UI::Controls::{SetWindowTheme, TTF_SUBCLASS, TTM_ADDTOOLW, TTTOOLINFOW};
    use windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST;
    const TTS_ALWAYSTIP: u32 = 0x01;
    const TTS_NOPREFIX: u32 = 0x02;
    const TTM_SETMAXTIPWIDTH: u32 = 0x0400 + 24;
    let Ok(tip) = CreateWindowExW(
        WS_EX_TOPMOST,
        w!("tooltips_class32"),
        PCWSTR::null(),
        WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
        0,
        0,
        0,
        0,
        Some(window),
        None,
        None,
        None,
    ) else {
        return 0;
    };
    if dark {
        crate::darkmode::allow_for_window(tip.0 as isize);
        let _ = SetWindowTheme(tip, w!("DarkMode_Explorer"), PCWSTR::null());
    }
    send(tip, TTM_SETMAXTIPWIDTH, 0, 480);
    for (i, (_, r)) in rects.iter().enumerate() {
        let info = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS,
            hwnd: window,
            uId: i,
            rect: *r,
            lpszText: windows::core::PWSTR(-1isize as *mut u16), // LPSTR_TEXTCALLBACKW
            ..Default::default()
        };
        send(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize);
    }
    tip.0 as isize
}

/// The keyboard on the box of `at`, or on the menu itself.
fn give_keyboard(at: Option<Place>) {
    let Some(window) = read(|o| o.window) else {
        return;
    };
    let h = hwnd(box_of(at).unwrap_or(window));
    // SAFETY: the focus within our own window.
    unsafe {
        if GetFocus() != h {
            let _ = SetFocus(Some(h));
        }
    }
}

/// The keys or the mouse went elsewhere.
fn goes_to(at: Option<Place>) {
    let Some((window, true)) = read(|o| {
        let moved = o.menu.at != at;
        o.menu.at = at;
        (o.window, moved)
    }) else {
        return;
    };
    // SAFETY: our own window, drawn again.
    unsafe {
        let _ = InvalidateRect(Some(hwnd(window)), None, false);
    }
    give_keyboard(at);
}

fn is_down(key: i32) -> bool {
    // SAFETY: a plain query.
    unsafe { GetKeyState(key) < 0 }
}

/// A click, Space or a screen reader's press on `place`.
fn act(place: Place, only: bool) {
    if let Some(Some(asked)) = read(|o| place.act(&o.rows, only)) {
        push(Event::Kinds(asked));
    }
}

/// A key. Everything is the menu's while it's open, apart from commands, which are the main window's and close it.
fn key(msg: u32, wp: WPARAM, lp: LPARAM) {
    const VK_F4: usize = 0x73;
    let held = lp.0 & (1 << 30) != 0;
    let (shift, ctrl, alt) = (
        is_down(VK_SHIFT),
        is_down(VK_CONTROL),
        is_down(VK_MENU) || msg == WM_SYSKEYDOWN,
    );
    let key = match wp.0 {
        0x1B => Key::Escape,
        0x20 => Key::Space,
        0x0D => Key::Return,
        // One that's only held down for what comes next.
        0x10..=0x12 => return,
        _ if ctrl || (alt && wp.0 == VK_F4) => {
            let Some(main) = read(|o| o.main) else {
                return;
            };
            close();
            // SAFETY: the same key for the main window, which has the keyboard now.
            unsafe {
                let _ = PostMessageW(Some(hwnd(main)), msg, wp, lp);
            }
            return;
        }
        0x09 => Key::Tab { back: shift },
        0x23 => Key::Last,
        0x24 => Key::First,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        _ => return,
    };
    let Some((pressed, at)) = read(|o| {
        let mut menu = o.menu.clone();
        let pressed = menu.press(key, alt || ctrl, held, &o.rows);
        let at = menu.at;
        // `goes_to` sees to the place, so that it's drawn.
        menu.at = o.menu.at;
        o.menu = menu;
        (pressed, at)
    }) else {
        return;
    };
    goes_to(at);
    if let Some(asked) = pressed.asked {
        push(Event::Kinds(asked));
    }
    if pressed.closes {
        close();
    }
}

fn typed(unit: usize) {
    // The second half of a pair finds no name either.
    let Some(letter) = char::from_u32(unit as u32) else {
        return;
    };
    let at = read(|o| {
        let mut menu = o.menu.clone();
        menu.type_in(letter.encode_utf8(&mut [0; 4]), Instant::now(), &o.rows);
        let at = menu.at;
        menu.at = o.menu.at;
        o.menu = menu;
        at
    });
    if let Some(at) = at {
        goes_to(at);
    }
}

/// The keys as they come to the menu itself or to one of its boxes. Whether that's all about it.
fn keys(msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => key(msg, wp, lp),
        WM_CHAR => typed(wp.0),
        // Alt by itself, and Alt+Space: no menu of the window's.
        WM_KEYUP | WM_SYSKEYUP | WM_SYSCHAR => {}
        _ => return false,
    }
    true
}

/// The main window's title stays as it is while the menu has the keyboard, as with Windows' own menus.
unsafe extern "system" fn main_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let stays = || read(|o| !o.leaving) == Some(true);
    let wp = match msg == WM_NCACTIVATE && wp.0 == 0 && stays() {
        true => WPARAM(1),
        false => wp,
    };
    DefSubclassProc(h, msg, wp, lp)
}

/// A box draws nothing, lets the mouse through, and says what it is from the menu's rows.
unsafe extern "system" fn box_proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    guarded(
        "kinds::box_proc",
        || unsafe { DefSubclassProc(h, msg, wp, lp) },
        || unsafe { box_proc_body(h, msg, wp, lp) },
    )
}

unsafe fn box_proc_body(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    const HTTRANSPARENT: isize = -1;
    const WM_SETTEXT: u32 = 0x000C;
    const WM_ENABLE: u32 = 0x000A;
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_SETFOCUS: u32 = 0x0007;
    const WM_UPDATEUISTATE: u32 = 0x0128;
    const BM_GETCHECK: u32 = 0x00F0;
    const BM_SETCHECK: u32 = 0x00F1;
    const BM_GETSTATE: u32 = 0x00F2;
    const BM_SETSTATE: u32 = 0x00F3;
    const BM_CLICK: u32 = 0x00F5;
    if keys(msg, wp, lp) {
        return LRESULT(0);
    }
    let here = || {
        read(|o| {
            let place = o.boxes.iter().find(|b| hwnd(b.1) == h)?.0;
            Some((place, o.rows[place.row(&o.rows)?]))
        })
        .flatten()
    };
    let words = || -> Vec<u16> {
        here().map_or(Vec::new(), |(place, row)| {
            row.spoken(place.eye).encode_utf16().collect()
        })
    };
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT),
        WM_ERASEBKGND | WM_SETTEXT => return LRESULT(1),
        WM_GETTEXTLENGTH => return LRESULT(words().len() as isize),
        WM_GETTEXT => {
            let (room, out) = (wp.0, lp.0 as *mut u16);
            if room == 0 || out.is_null() {
                return LRESULT(0);
            }
            let words = words();
            let n = words.len().min(room - 1);
            std::ptr::copy_nonoverlapping(words.as_ptr(), out, n);
            *out.add(n) = 0;
            return LRESULT(n as isize);
        }
        BM_GETCHECK | BM_GETSTATE => {
            let on = here().is_some_and(|(place, row)| match place.eye {
                true => row.viewed == Some(true),
                false => row.listed,
            });
            return LRESULT(isize::from(on));
        }
        // It would draw itself.
        BM_SETCHECK | BM_SETSTATE | WM_ENABLE | WM_UPDATEUISTATE | WM_KILLFOCUS => {
            return LRESULT(0)
        }
        // A screen reader can give it the keyboard by itself.
        WM_SETFOCUS => {
            if let Some((place, _)) = here() {
                goes_to(Some(place));
            }
            return LRESULT(0);
        }
        BM_CLICK => {
            if let Some((place, _)) = here() {
                goes_to(Some(place));
                act(place, false);
            }
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    guarded(
        "kinds::window_proc",
        || unsafe { DefWindowProcW(h, msg, wp, lp) },
        || unsafe { window_proc_body(h, msg, wp, lp) },
    )
}

unsafe fn window_proc_body(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if keys(msg, wp, lp) {
        return LRESULT(0);
    }
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(h, &mut ps);
            paint(h, hdc);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            leave(h, hwnd(lp.0));
            return LRESULT(0);
        }
        WM_CLOSE => {
            close();
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            // Nobody else sets it while the menu has the mouse.
            SetCursor(LoadCursorW(None, IDC_ARROW).ok());
            let at = read(|o| {
                let moved = std::mem::replace(&mut o.mouse, (x, y)) != (x, y);
                moved.then(|| under(o, x, y))
            });
            if let Some(Some(at)) = at {
                goes_to(at);
            }
            return LRESULT(0);
        }
        // Nothing scrolls in it, and nothing behind it, as with Windows' own menus.
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => return LRESULT(0),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let inside = x >= 0 && y >= 0 && x < r.right && y < r.bottom;
            if !inside {
                close();
            } else if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
                read(|o| o.pressed = under(o, x, y));
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            // On the same one where it went down. The click that opened the menu comes up here as well, and went down elsewhere.
            let on = read(|o| {
                let pressed = o.pressed.take();
                under(o, x, y).filter(|at| Some(*at) == pressed)
            });
            if let Some(Some(place)) = on {
                // Where Alt with a click is taken, as by some remote desktops, Ctrl does the same.
                act(place, is_down(VK_MENU) || is_down(VK_CONTROL));
            }
            return LRESULT(0);
        }
        WM_NOTIFY => {
            use windows::Win32::UI::Controls::{NMHDR, NMTTDISPINFOW};
            const TTN_GETDISPINFOW: u32 = (-530i32) as u32;
            let (id, code) = {
                let hdr = &*(lp.0 as *const NMHDR);
                (hdr.idFrom, hdr.code)
            };
            if code == TTN_GETDISPINFOW {
                let words = read(|o| {
                    let (place, _) = *o.boxes.get(id)?;
                    let row = o.rows[place.row(&o.rows)?];
                    o.tip_words = wide(&row.tip(place.eye));
                    Some(o.tip_words.as_mut_ptr())
                });
                if let Some(Some(words)) = words {
                    (*(lp.0 as *mut NMTTDISPINFOW)).lpszText = windows::core::PWSTR(words);
                }
                return LRESULT(0);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn under(o: &Open, x: i32, y: i32) -> Option<Place> {
    model::place_at(&o.rows, f64::from(x) / o.scale, f64::from(y) / o.scale)
}

/// What it's drawn with. In a contrast theme the theme's own colours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    back: u32,
    edge: u32,
    text: u32,
    dim: u32,
    /// Below the keys or the mouse, and the words on it.
    lit: u32,
    lit_text: u32,
}

impl Look {
    fn of(dark: bool, contrast: Option<crate::toolbar_native::Contrast>) -> Look {
        let c = colors(dark);
        match contrast {
            Some(hc) => Look {
                back: hc.window,
                edge: hc.text,
                text: hc.text,
                dim: hc.text,
                lit: hc.highlight,
                lit_text: hc.highlight_text,
            },
            None => Look {
                back: c.field,
                edge: c.edge,
                text: c.text,
                dim: c.dim,
                lit: super::mix(c.field, c.text, 0.09),
                lit_text: c.text,
            },
        }
    }
}

unsafe fn paint(h: HWND, hdc: HDC) {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let Some((rows, at, scale, dark, font, small, icons)) = read(|o| {
        let rows = o.rows.clone();
        (rows, o.menu.at, o.scale, o.dark, o.font, o.small, o.icons)
    }) else {
        return;
    };
    let dc = CreateCompatibleDC(Some(hdc));
    let bitmap = CreateCompatibleBitmap(hdc, r.right, r.bottom);
    let old = SelectObject(dc, HGDIOBJ(bitmap.0));
    let look = Look::of(dark, crate::toolbar_native::high_contrast());
    let fonts = (font, small, icons);
    draw(dc, r, &rows, at, scale, look, fonts);
    let _ = BitBlt(hdc, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
    SelectObject(dc, old);
    let _ = DeleteObject(HGDIOBJ(bitmap.0));
    let _ = DeleteDC(dc);
}

unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    let brush = CreateSolidBrush(rgb(color));
    FillRect(dc, &r, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

unsafe fn say(dc: HDC, font: isize, words: &str, mut r: RECT, color: u32, side: DRAW_TEXT_FORMAT) {
    let old = SelectObject(dc, HGDIOBJ(font as *mut _));
    SetTextColor(dc, rgb(color));
    let mut words: Vec<u16> = words.encode_utf16().collect();
    let flags = side | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    if !words.is_empty() {
        DrawTextW(dc, &mut words, &mut r, flags);
    }
    SelectObject(dc, old);
}

/// `fonts`: for the words, for the line above them, and the icons'.
unsafe fn draw(
    dc: HDC,
    all: RECT,
    rows: &[Row],
    at: Option<Place>,
    scale: f64,
    look: Look,
    (font, small, icons): (isize, isize, isize),
) {
    let px = |points: f64| (points * scale).round() as i32;
    fill(dc, all, look.back);
    SetBkMode(dc, TRANSPARENT);
    let (tops, _) = model::tops(rows);
    let across = |left: f64, right: f64, top: f64, height: f64| RECT {
        left: px(left),
        right: px(right),
        top: px(top),
        bottom: px(top + height),
    };
    let end = model::WIDTH - model::ROOM;
    let inner = 9.0;
    let head = across(model::ROOM + inner, end - inner, model::ROOM, model::HEAD);
    say(dc, small, model::HEADS[0], head, look.dim, DT_LEFT);
    if rows.iter().any(|r| r.viewed.is_some()) {
        say(dc, small, model::HEADS[1], head, look.dim, DT_RIGHT);
    }
    let line = super::beside::Line::of(dc, font);
    for (row, &top) in rows.iter().zip(&tops) {
        let here = |eye: bool| {
            at == Some(Place {
                kind: row.kind,
                eye,
            })
        };
        if let Some(lit) = at.filter(|p| p.kind == row.kind) {
            let r = target(rows, lit, scale);
            super::smooth_round_rect(dc, r, px(4.0), look.lit, None);
        }
        let ink = |eye: bool, usual: u32| if here(eye) { look.lit_text } else { usual };
        if row.listed {
            let r = across(
                model::ROOM + inner,
                model::ROOM + inner + 16.0,
                top,
                model::ROW,
            );
            let r = line.beside(r, px(12.0));
            say(dc, icons, "\u{E73E}", r, ink(false, look.text), DT_LEFT);
        }
        let middle = end - model::EYE;
        let words = across(model::ROOM + inner + 22.0, middle - inner, top, model::ROW);
        say(dc, font, row.name(), words, ink(false, look.text), DT_LEFT);
        let count = group(row.count);
        say(dc, font, &count, words, ink(false, look.dim), DT_RIGHT);
        if let Some(on) = row.viewed {
            let side = px(16.0);
            let r = line.beside(across(middle, end, top, model::ROW), side);
            let faint = super::mix(look.back, look.dim, 0.7);
            let (icon, usual) = match on {
                true => (blaze_ui::icon::Icon::Eye, look.text),
                false => (blaze_ui::icon::Icon::EyeSlash, faint),
            };
            draw_icon(dc, r, side, ink(true, usual), icon);
        }
        if row.kind.is_none() {
            let y = px(top + model::ROW + model::LINE / 2.0);
            let between = RECT {
                top: y,
                bottom: y + px(1.0).max(1),
                ..across(model::ROOM + inner, end - inner, top, 0.0)
            };
            fill(dc, between, look.edge);
        }
    }
    if rows.iter().all(|r| r.kind.is_none()) {
        let (_, height) = model::tops(rows);
        let top = height - model::ROOM - model::ROW;
        let r = across(model::ROOM + inner, end - inner, top, model::ROW);
        say(dc, font, model::NOTHING, r, look.dim, DT_LEFT);
    }
}
