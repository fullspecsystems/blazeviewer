//! Whether a menu is open (Rowan, #414): a slideshow waits while one is, so that a command chosen in it is about the photo
//! that was on screen when it opened, and the photo has its whole time again afterwards ([`AppCore::menu_is_open`]).
//!
//! Windows runs a menu in a loop of its own, in which the app's loop may not turn at all. So each opening is counted as it
//! happens: the main window says when its menu bar or a context menu of its opens and closes (`WM_ENTERMENULOOP`,
//! `WM_EXITMENULOOP`), and Browse's own popups say so around `TrackPopupMenu`. The app looks at the next turn, whether
//! the menu is still open or already closed.
//!
//! [`AppCore::menu_is_open`]: blaze_app_core::AppCore::menu_is_open

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// How many menus have opened so far.
static OPENED: AtomicU64 = AtomicU64::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);

/// A menu opens.
#[cfg(windows)]
pub fn opened() {
    OPENED.fetch_add(1, Ordering::Relaxed);
    OPEN.store(true, Ordering::Relaxed);
}

/// The last one closed.
#[cfg(windows)]
pub fn closed() {
    OPEN.store(false, Ordering::Relaxed);
}

/// How many have opened, and whether one is open now.
pub fn state() -> (u64, bool) {
    (OPENED.load(Ordering::Relaxed), OPEN.load(Ordering::Relaxed))
}

/// Hear the main window's menus open and close.
#[cfg(windows)]
pub fn watch(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;
    // SAFETY: the app's own main window, which outlives the subclass.
    unsafe {
        let _ = SetWindowSubclass(HWND(hwnd as *mut _), Some(proc), 0x4D4C, 0);
    }
}

#[cfg(windows)]
unsafe extern "system" fn proc(
    h: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
    _: usize,
    _: usize,
) -> windows::Win32::Foundation::LRESULT {
    const WM_ENTERMENULOOP: u32 = 0x0211;
    const WM_EXITMENULOOP: u32 = 0x0212;
    match msg {
        WM_ENTERMENULOOP => opened(),
        WM_EXITMENULOOP => closed(),
        _ => {}
    }
    // SAFETY: the message, passed on as it came.
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(h, msg, wp, lp) }
}
