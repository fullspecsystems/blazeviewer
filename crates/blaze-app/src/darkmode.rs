//! Windows dark-mode glue for the native menu bar.
//!
//! muda custom-draws the menu *bar* dark and lets the OS theme the popup
//! dropdowns — but only once the app opts into dark mode through uxtheme's
//! **undocumented** exports, which winit's (documented, DWM-based) dark title bar
//! does not do. Without this, `MenuTheme::Auto`'s `IsDarkModeAllowedForWindow`
//! gate is false and the menu renders light even on a dark desktop.
//!
//! So we run the same win32-darkmode init the Notepad++/Tauri menus use:
//! `SetPreferredAppMode(AllowDark)` (the app follows the system theme) +
//! `FlushMenuThemes` (dark popups), and `AllowDarkModeForWindow(hwnd, true)`
//! per window (so `Auto`'s gate passes). All three are resolved by ordinal from
//! `uxtheme.dll`; a missing export just leaves the menu light (best-effort, never
//! fatal). Once enabled, muda's `Auto` tracks light↔dark at runtime on its own.

use windows::core::PCSTR;
use windows::Win32::Foundation::{FARPROC, HMODULE, HWND};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

// uxtheme.dll ordinals (stable across Win10 1903+ and Win11).
const ORD_ALLOW_DARK_MODE_FOR_WINDOW: usize = 133;
const ORD_SET_PREFERRED_APP_MODE: usize = 135;
const ORD_FLUSH_MENU_THEMES: usize = 136;

/// `PreferredAppMode::AllowDark` — "use dark mode where the system asks for it"
/// (i.e. follow the OS), as opposed to forcing dark/light.
const APPMODE_ALLOW_DARK: i32 = 1;
/// `PreferredAppMode::ForceDark` / `ForceLight` — pin the app's menus to one
/// scheme regardless of the OS setting (the Appearance = Dark/Light preference).
const APPMODE_FORCE_DARK: i32 = 2;
const APPMODE_FORCE_LIGHT: i32 = 3;

/// Resolve an export from `uxtheme.dll` by ordinal. The library is loaded once and
/// intentionally never freed (it lives for the process). `None` if it can't be
/// loaded or the ordinal is absent.
fn uxtheme_proc(ordinal: usize) -> FARPROC {
    use std::sync::OnceLock;
    static UXTHEME: OnceLock<usize> = OnceLock::new();
    let handle = *UXTHEME.get_or_init(|| unsafe {
        LoadLibraryA(PCSTR(c"uxtheme.dll".as_ptr() as *const u8))
            .map(|m| m.0 as usize)
            .unwrap_or(0)
    });
    if handle == 0 {
        return None;
    }
    // SAFETY: ordinal lookup — the ordinal goes in the low word of the name
    // pointer (MAKEINTRESOURCE); a valid module handle is required, which we have.
    unsafe {
        GetProcAddress(
            HMODULE(handle as *mut core::ffi::c_void),
            PCSTR(ordinal as *const u8),
        )
    }
}

/// Opt the whole app into following the system dark/light setting for menus, and
/// flush cached menu themes so popup dropdowns pick it up. Idempotent — safe to
/// call once at startup (and again on a theme change).
pub fn init_app() {
    set_app_mode(None);
}

/// Set the app's preferred menu scheme: `None` = follow the OS (`AllowDark`),
/// `Some(true/false)` = force dark/light (the pinned Appearance preference —
/// popup dropdowns are OS-drawn, so without this a pinned theme only restyled
/// the bar while the popups kept following the desktop). Flushes cached menu
/// themes so open state doesn't linger.
pub fn set_app_mode(dark: Option<bool>) {
    if let Some(p) = uxtheme_proc(ORD_SET_PREFERRED_APP_MODE) {
        let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
            unsafe { std::mem::transmute(p) };
        let mode = match dark {
            None => APPMODE_ALLOW_DARK,
            Some(true) => APPMODE_FORCE_DARK,
            Some(false) => APPMODE_FORCE_LIGHT,
        };
        unsafe { set_preferred_app_mode(mode) };
    }
    flush_menu_themes();
}

/// Allow dark mode for one window so muda's `MenuTheme::Auto` gate
/// (`IsDarkModeAllowedForWindow`) passes and the menu bar can render dark.
pub fn allow_for_window(hwnd: isize) {
    if let Some(p) = uxtheme_proc(ORD_ALLOW_DARK_MODE_FOR_WINDOW) {
        let allow_dark_mode_for_window: unsafe extern "system" fn(HWND, bool) -> bool =
            unsafe { std::mem::transmute(p) };
        unsafe { allow_dark_mode_for_window(HWND(hwnd as *mut core::ffi::c_void), true) };
    }
}

/// Re-flush cached menu themes (call on a runtime theme change so popups update to
/// the new system theme the next time they open).
pub fn flush_menu_themes() {
    if let Some(p) = uxtheme_proc(ORD_FLUSH_MENU_THEMES) {
        let flush: unsafe extern "system" fn() = unsafe { std::mem::transmute(p) };
        unsafe { flush() };
    }
}

/// Keep the row under the menu bar the bar's own color (task #348).
///
/// Between the menu bar and the client area lies one row that nothing paints: the "annoying
/// line" muda paints over in dark mode (after Notepad++). In light mode it was left alone, and
/// after a move and a resize at once (seen at 175%) it kept stale pixels, a slice through the
/// menu's labels that looked like a ghost of them, until the window was minimized. This
/// subclass paints it after every non-client paint with the color the bar has at its right end,
/// past the items: light in light mode, and the same dark muda used in dark mode. The bar's own
/// last row goes with it, which at 175% showed as a light line under the dark bar.
pub fn keep_menu_bar_line(hwnd: isize) {
    use windows::Win32::UI::Shell::SetWindowSubclass;
    // SAFETY: `hwnd` is the live main window, on its own thread; the subclass holds no data.
    unsafe {
        let _ = SetWindowSubclass(
            HWND(hwnd as *mut core::ffi::c_void),
            Some(menu_line_proc),
            MENU_LINE_SUBCLASS,
            0,
        );
    }
}

/// This subclass's id (any constant unique to it).
const MENU_LINE_SUBCLASS: usize = 0x5042_4d4c; // "PBML"

unsafe extern "system" fn menu_line_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT};
    // SAFETY: the documented way to pass a message on from a subclass procedure.
    let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_NCPAINT || msg == WM_NCACTIVATE {
        // SAFETY: plain queries and a fill on this window's own DC, on its thread.
        unsafe { paint_menu_bar_line(hwnd) };
    } else if msg == WM_NCDESTROY {
        // A subclass goes before its window does.
        // SAFETY: this subclass, on its own window, during the window's last message.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(menu_line_proc), MENU_LINE_SUBCLASS) };
    }
    res
}

unsafe fn paint_menu_bar_line(hwnd: HWND) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, CreateSolidBrush, DeleteObject, FillRect, GetPixel, GetWindowDC, ReleaseDC,
        CLR_INVALID,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetMenuBarInfo, GetMenuItemCount, GetMenuItemRect, GetWindowRect,
        MENUBARINFO, OBJID_MENU,
    };
    let mut bar = MENUBARINFO {
        cbSize: std::mem::size_of::<MENUBARINFO>() as u32,
        ..Default::default()
    };
    // No menu bar (full screen hides it): nothing to keep.
    if unsafe { GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut bar) }.is_err()
        || bar.rcBar.bottom <= bar.rcBar.top
    {
        return;
    }
    let mut window = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    if unsafe { GetWindowRect(hwnd, &mut window) }.is_err()
        || unsafe { GetClientRect(hwnd, &mut client) }.is_err()
        || !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool()
    {
        return;
    }
    // From the bar's last row (at 175% a light line in dark mode too) down to the client
    // area, across its width, in window coordinates.
    let bottom = origin.y - window.top;
    let top = (bar.rcBar.bottom - window.top - 1).min(bottom - 1);
    if bottom - top > 3 {
        return; // not the thin edge this is about
    }
    let row = RECT {
        left: origin.x - window.left,
        top,
        right: origin.x - window.left + client.right,
        bottom,
    };
    // Where the color is read: on the bar's bottom line, right of its last item, so neither a
    // letter nor a highlighted item. A window so narrow that items reach the end (or the bar
    // wraps and its last line is full) leaves the row alone that time.
    let items_right = (0..unsafe { GetMenuItemCount(Some(bar.hMenu)) }.max(0))
        .filter_map(|i| {
            let mut rc = RECT::default();
            unsafe { GetMenuItemRect(Some(hwnd), bar.hMenu, i as u32, &mut rc) }
                .is_ok()
                .then_some(rc)
        })
        .filter(|rc| rc.bottom >= bar.rcBar.bottom - 1)
        .map(|rc| rc.right)
        .max()
        .unwrap_or(bar.rcBar.left);
    let x = bar.rcBar.right - 3;
    if x - items_right < 3 {
        return;
    }
    let hdc = unsafe { GetWindowDC(Some(hwnd)) };
    if hdc.is_invalid() {
        return;
    }
    let color = unsafe { GetPixel(hdc, x - window.left, bar.rcBar.bottom - window.top - 2) };
    if color.0 != CLR_INVALID {
        let brush = unsafe { CreateSolidBrush(color) };
        unsafe { FillRect(hdc, &row, brush) };
        let _ = unsafe { DeleteObject(brush.into()) };
    }
    unsafe { ReleaseDC(Some(hwnd), hdc) };
}
