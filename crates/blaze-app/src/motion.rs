//! Whether the system asks for less motion: Windows' Settings > Accessibility > Visual effects > Animation effects. Blinking text in old
//! pictures then stands still.

use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_SETTINGCHANGE,
};

/// Nobody has looked since something was changed in Windows' settings, or at all.
static CHANGED: AtomicBool = AtomicBool::new(true);

/// Whether less motion is asked for, the first time and when it may have changed. The message wakes the app's loop, which asks here.
pub fn news() -> Option<bool> {
    CHANGED.swap(false, Ordering::AcqRel).then(is_reduced)
}

/// Hear of it through the main window.
pub fn watch(window: isize) {
    let window = HWND(window as *mut core::ffi::c_void);
    // SAFETY: the app's own main window, which outlives the subclass.
    unsafe {
        let _ = SetWindowSubclass(window, Some(proc), 0x4D4F, 0);
    }
}

unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_SETTINGCHANGE {
        CHANGED.store(true, Ordering::Release);
    }
    // SAFETY: the message, passed on as it came.
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

fn is_reduced() -> bool {
    let mut animates = windows::core::BOOL(1);
    // SAFETY: it only writes the answer into `animates`, which is what this question needs.
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animates).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && !animates.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETCLIENTAREAANIMATION, WINDOW_EX_STYLE,
        WS_OVERLAPPED,
    };

    fn set_reduced(reduced: bool) {
        let animates = usize::from(!reduced) as *mut core::ffi::c_void;
        // SAFETY: this one takes the answer in place of a pointer. Windows tells the windows only of what it also keeps.
        let set = unsafe {
            SystemParametersInfoW(
                SPI_SETCLIENTAREAANIMATION,
                0,
                Some(animates),
                SPIF_SENDCHANGE | SPIF_UPDATEINIFILE,
            )
        };
        set.unwrap();
    }

    /// As the app's loop does.
    fn pump() {
        let mut msg = MSG::default();
        // SAFETY: this thread's own messages.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }

    /// `cargo test -p blaze-app --bins -- --ignored motion::`, on a PC where nobody minds.
    #[test]
    #[ignore = "changes the setting of this PC for a moment"]
    fn a_change_is_told() {
        struct Back(bool, HWND);
        impl Drop for Back {
            fn drop(&mut self) {
                set_reduced(self.0);
                // SAFETY: the test's own window.
                let _ = unsafe { DestroyWindow(self.1) };
            }
        }
        let (class, style) = (w!("STATIC"), WINDOW_EX_STYLE(0));
        // SAFETY: a window that nobody sees, of a class that every thread has.
        let window = unsafe {
            CreateWindowExW(
                style,
                class,
                w!("motion"),
                WS_OVERLAPPED,
                0,
                0,
                9,
                9,
                None,
                None,
                None,
                None,
            )
        };
        let was = Back(is_reduced(), window.unwrap());
        watch(was.1 .0 as isize);
        pump();
        assert_eq!(news(), Some(was.0), "at the start");
        assert_eq!(news(), None);
        for reduced in [!was.0, was.0] {
            set_reduced(reduced);
            let (begun, mut told) = (Instant::now(), None);
            while told != Some(reduced) && begun.elapsed() < Duration::from_secs(5) {
                pump();
                told = news().or(told);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(told, Some(reduced));
        }
    }
}
