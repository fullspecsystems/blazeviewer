//! While one of Windows' own dialogs is up: Open, Export, or the choice of a folder.
//!
//! Such a dialog runs a loop of its own, and Blaze opens it from inside winit's event handler. When Windows wants the window drawn meanwhile, winit can't hand that on and asks for
//! the same drawing again, each time. The window always has its turn before its parts and before the dialog, so the toolbar, Browse and the dialog itself were never drawn, and
//! Blaze ran in circles until the dialog was closed (JD and Armin, 2026-12-31; 0.11.2 did so, too). So the window says here that it's drawn, and is drawn once afterwards.

#![cfg(windows)]

use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{RedrawWindow, RDW_INTERNALPAINT};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_PAINT};

static UP: AtomicUsize = AtomicUsize::new(0);
/// The windows that wanted to be drawn meanwhile.
static OWED: Mutex<Vec<isize>> = Mutex::new(Vec::new());
/// The viewer's window.
static VIEWER: AtomicIsize = AtomicIsize::new(0);

/// As long as this is there, a dialog of the system's is up. The viewer waits as behind a question: the dialog switches its owner off, and for one that Settings opens that's
/// Settings, so the toolbar's Trash button still took the photo afterwards (Armin). It's on again before the dialog's owner has the keyboard back, as `Waits` goes by a count.
pub struct Up(Option<crate::waits::Waits>);

/// `owner`: the window the dialog belongs to, which it switches off by itself.
pub fn up(owner: Option<HWND>) -> Up {
    UP.fetch_add(1, Ordering::AcqRel);
    let viewer = VIEWER.load(Ordering::Acquire);
    let another = viewer != 0 && owner.is_none_or(|o| o.0 as isize != viewer);
    Up(another.then(|| crate::waits::Waits::of(viewer)))
}

/// Which window is the viewer's.
pub fn viewer_is(window: isize) {
    VIEWER.store(window, Ordering::Release);
}

impl Drop for Up {
    fn drop(&mut self) {
        self.0 = None;
        if UP.fetch_sub(1, Ordering::AcqRel) > 1 {
            return;
        }
        let owed = OWED.lock().map(|mut o| std::mem::take(&mut *o));
        for window in owed.unwrap_or_default() {
            // SAFETY: a window's handle, and nothing is lost if that's gone. It only marks the window, as winit's own `request_redraw` does.
            unsafe {
                let _ = RedrawWindow(Some(hwnd(window)), None, None, RDW_INTERNALPAINT);
            }
        }
    }
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut core::ffi::c_void)
}

/// The window that the dialog belongs to: the one somebody is in, the viewer or Settings. Without an owner the viewer still took clicks, and did afterwards what they were on.
pub fn owner() -> Option<HWND> {
    // SAFETY: asks which window of this thread is active.
    let active = unsafe { GetActiveWindow() };
    (!active.is_invalid()).then_some(active)
}

/// For each window that winit made.
pub fn watch(window: isize) {
    // SAFETY: a window of this thread, which outlives the subclass.
    unsafe {
        let _ = SetWindowSubclass(hwnd(window), Some(proc), 0x5344, 0);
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
    if msg == WM_PAINT && UP.load(Ordering::Acquire) > 0 {
        if let Ok(mut owed) = OWED.lock() {
            let window = h.0 as isize;
            if !owed.contains(&window) {
                owed.push(window);
            }
        }
        // SAFETY: Windows' own answer, which draws nothing and says that it's done.
        return unsafe { DefWindowProcW(h, msg, wp, lp) };
    }
    // SAFETY: the message, passed on as it came.
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect};
    use windows::Win32::UI::WindowsAndMessaging::*;

    static ASKED: AtomicU32 = AtomicU32::new(0);

    /// As winit does it while it's in a handler: it draws nothing and asks for the same again.
    unsafe extern "system" fn asks_again(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let answer = unsafe { DefWindowProcW(h, m, wp, lp) };
        if m == WM_PAINT {
            ASKED.fetch_add(1, Ordering::Relaxed);
            unsafe {
                let _ = RedrawWindow(Some(h), None, None, RDW_INTERNALPAINT);
            }
        }
        answer
    }

    /// Takes this thread's messages for as long as there are some, but no more than `most`.
    fn turns(most: u32) -> u32 {
        let mut n = 0;
        let mut m = MSG::default();
        // SAFETY: this thread's own messages.
        while n < most && unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&m) };
            n += 1;
        }
        n
    }

    #[test]
    fn a_window_is_quiet_while_a_dialog_is_up_and_drawn_afterwards() {
        // SAFETY: a class and a window of this test's own, on this thread, far off the screen.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(asks_again),
                lpszClassName: w!("BlazeTestAsksAgain"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("BlazeTestAsksAgain"),
                w!(""),
                WS_POPUP,
                -4000,
                -4000,
                50,
                50,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            // Nothing of it is seen out there, so nobody asks it to draw. This does, but not in a session without a screen, as the CI's: no window is ever drawn there.
            let _ = RedrawWindow(Some(h), None, None, RDW_INTERNALPAINT);
            let drawn_here = turns(500) == 500; // it runs in circles by itself
            watch(h.0 as isize);
            // What Windows would say, said directly. How often the window heard of it:
            let paint = || {
                let before = ASKED.load(Ordering::Relaxed);
                SendMessageW(h, WM_PAINT, None, None);
                ASKED.load(Ordering::Relaxed) - before
            };
            let owed = || OWED.lock().unwrap().contains(&(h.0 as isize));
            assert_eq!((paint(), owed()), (1, false), "as ever without a dialog");
            {
                let _up = up(None);
                assert_eq!((paint(), owed()), (0, true), "not with one up");
                let another = up(Some(h));
                drop(another);
                assert_eq!((paint(), owed()), (0, true), "the first is still up");
                if drawn_here {
                    let _ = InvalidateRect(Some(h), None, true);
                    assert!(turns(500) < 50, "no more circles");
                    assert!(
                        !GetUpdateRect(h, None, false).as_bool(),
                        "it counts as drawn"
                    );
                }
            }
            assert!(!owed(), "it has been asked to draw again");
            let before = ASKED.load(Ordering::Relaxed);
            turns(5);
            if drawn_here {
                assert!(ASKED.load(Ordering::Relaxed) > before, "and it does");
            }
            assert_eq!(paint(), 1);
            let _ = DestroyWindow(h);
        }
    }
}
