//! Full screen goes along when a display comes, goes, or changes its size or scale.
//!
//! On Windows, Blaze's full screen is a window without a frame that's as large as the display. It got that size once, on the way in. With a new resolution or scale Windows moved it
//! by itself and counted in a frame that isn't there, so it was 8 to 11 pixels too large on each side, and after a smaller resolution F led back to a window whose close button was
//! off the screen (Armin, 2026-12-31). On the Mac it was the same with a monitor that's plugged in (`ScreenFit.filling`).

use std::time::{Duration, Instant};

/// Left, top, width and height, in pixels.
pub type Rect = (i32, i32, u32, u32);

/// Windows speaks of a change more than once, and moves windows in between. So it's looked at several times.
const AFTER: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(300),
    Duration::from_secs(1),
    Duration::from_millis(2500),
];

/// When to look whether full screen still fills the display, the next time first.
#[derive(Default)]
pub struct Looks {
    at: Vec<Instant>,
    /// The displays have changed since the window went into full screen, so its old place may be off them.
    pub changed: bool,
}

impl Looks {
    pub fn begin(&mut self, now: Instant) {
        self.at = AFTER.iter().map(|after| now + *after).collect();
        self.changed = true;
    }

    pub fn is_due(&mut self, now: Instant) -> bool {
        let all = self.at.len();
        self.at.retain(|at| *at > now);
        self.at.len() < all
    }

    pub fn next(&self) -> Option<Instant> {
        self.at.first().copied()
    }

    /// The window leaves full screen: nothing more to look at. Says whether the displays have changed meanwhile.
    pub fn end(&mut self) -> bool {
        self.at.clear();
        std::mem::take(&mut self.changed)
    }
}

/// `window`, moved wholly into `free`, and made smaller if it's larger than that. `frame`: how far a window may reach over the left, right and lower edge, as Windows counts a few
/// pixels around it that nobody sees. `None`: it fits.
pub fn into_free(window: Rect, free: Rect, frame: u32) -> Option<Rect> {
    let f = frame as i32;
    let free = (free.0 - f, free.1, free.2 + 2 * frame, free.3 + frame);
    let (w, h) = (window.2.min(free.2), window.3.min(free.3));
    let along =
        |at: i32, size: u32, from: i32, room: u32| at.min(from + (room - size) as i32).max(from);
    let to = (
        along(window.0, w, free.0, free.2),
        along(window.1, h, free.1, free.3),
        w,
        h,
    );
    (to != window).then_some(to)
}

#[cfg(windows)]
mod windows_only {
    use super::Rect;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_DISPLAYCHANGE, WM_DPICHANGED};

    static CHANGED: AtomicBool = AtomicBool::new(false);

    /// Whether the displays have changed since the last time somebody asked.
    pub fn have_changed() -> bool {
        CHANGED.swap(false, Ordering::AcqRel)
    }

    /// Hear of it through the main window. winit tells nobody about a new resolution.
    pub fn watch(window: isize) {
        // SAFETY: the app's own main window, which outlives the subclass.
        unsafe {
            let _ = SetWindowSubclass(hwnd(window), Some(proc), 0x5343, 0);
        }
    }

    fn hwnd(window: isize) -> HWND {
        HWND(window as *mut core::ffi::c_void)
    }

    /// The part of the window's display that the taskbar leaves free.
    pub fn free_beside_taskbar(window: isize) -> Option<Rect> {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a window's handle, and a structure of the size it says.
        let known = unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(hwnd(window), MONITOR_DEFAULTTONEAREST),
                &mut info,
            )
        };
        let r = info.rcWork;
        (known.as_bool() && r.right > r.left && r.bottom > r.top).then(|| {
            (
                r.left,
                r.top,
                (r.right - r.left) as u32,
                (r.bottom - r.top) as u32,
            )
        })
    }

    unsafe extern "system" fn proc(
        h: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED) {
            CHANGED.store(true, Ordering::Release);
        }
        // SAFETY: the message, passed on as it came.
        unsafe { DefSubclassProc(h, msg, wp, lp) }
    }
}
#[cfg(windows)]
pub use windows_only::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_looked_at_four_times_and_then_no_more() {
        let now = Instant::now();
        let ms = |n| now + Duration::from_millis(n);
        let mut looks = Looks::default();
        assert!(!looks.is_due(now) && looks.next().is_none() && !looks.end());
        looks.begin(now);
        assert!(looks.is_due(now) && !looks.is_due(ms(10)));
        assert_eq!(looks.next(), Some(ms(300)));
        assert!(looks.is_due(ms(310)));
        // A late turn of the loop takes two at once.
        assert!(looks.is_due(ms(3000)) && !looks.is_due(ms(9000)));
        assert_eq!(looks.next(), None);
        assert!(looks.end(), "the displays have changed");
        assert!(!looks.end(), "and that's said once");
    }

    #[test]
    fn a_second_change_begins_anew() {
        let now = Instant::now();
        let mut looks = Looks::default();
        looks.begin(now);
        assert!(looks.is_due(now + Duration::from_millis(1100)));
        looks.begin(now + Duration::from_millis(1200));
        assert_eq!(looks.next(), Some(now + Duration::from_millis(1200)));
    }

    #[test]
    fn an_old_place_is_brought_onto_a_smaller_display() {
        // Armin's case: 2086 x 1293 at 67, 40, and the display has 1600 x 1000 now, 48 of them for the taskbar.
        let free = (0, 0, 1600, 952);
        assert_eq!(
            into_free((67, 40, 2086, 1293), free, 8),
            Some((-8, 0, 1616, 960))
        );
        assert_eq!(
            into_free((1200, 700, 800, 600), free, 8),
            Some((808, 360, 800, 600))
        );
        assert_eq!(
            into_free((-2000, -900, 800, 600), free, 8),
            Some((-8, 0, 800, 600))
        );
        assert_eq!(into_free((100, 100, 800, 600), free, 8), None);
        // At the edges, as Windows itself puts a window on half of the display.
        assert_eq!(into_free((-8, 0, 816, 960), free, 8), None);
        // A display to the left of the main one.
        assert_eq!(
            into_free((0, 0, 800, 600), (-1920, 0, 1920, 1040), 8),
            Some((-792, 0, 800, 600))
        );
    }
}
