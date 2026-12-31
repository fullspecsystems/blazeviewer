//! Bringing one of Blaze's windows forward, without taking the keys from somebody working in another program.
//!
//! winit's `focus_window` on Windows makes up an Alt press with `SendInput` when the window isn't in front, so that
//! `SetForegroundWindow` is allowed. The program in front gets that Alt, and it can open its menu (task #410, found by
//! Armin). Here a window comes forward only when Windows allows it anyway: Blaze is in front already, or somebody just
//! asked Blaze for something, such as opening a file from Explorer. Otherwise its button on the taskbar flashes.

use winit::window::Window;

/// Bring `window` forward and give it the keys. `asked`: somebody asked Blaze for this just now (a file opened from
/// another program or dropped on it), so trying to come forward from behind is fine.
pub fn bring_forward(window: &Window, asked: bool) {
    #[cfg(windows)]
    win::bring_forward(window, asked);
    #[cfg(not(windows))]
    {
        let _ = asked;
        window.focus_window();
    }
}

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SetForegroundWindow, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    pub fn bring_forward(window: &Window, asked: bool) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(h.hwnd.get() as *mut core::ffi::c_void);
        // SAFETY: plain Win32 calls on our own window handle, on its thread.
        unsafe {
            // As winit: a hidden or minimized window isn't brought forward.
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return;
            }
            let front = GetForegroundWindow();
            if front == hwnd {
                return;
            }
            if (asked || ours(front)) && SetForegroundWindow(hwnd).as_bool() {
                return;
            }
            // Somebody is working in another program: the taskbar says that Blaze has something, until it's in front.
            let flash = FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 0,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&flash);
        }
    }

    /// Whether the window in front is one of Blaze's, or none is (as between two windows).
    unsafe fn ours(front: HWND) -> bool {
        if front.is_invalid() {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(front, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}
