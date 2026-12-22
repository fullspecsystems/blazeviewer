//! Windows single-instance election + launch forwarding (task #14).
//!
//! On Windows, opening a photo from Explorer (double-click via the file
//! association, or "Open") spawns a **fresh Blaze Viewer process every time** — each
//! with its own decode pool + resident VRAM ring, all racing to write
//! `settings.toml`. Multi-selecting N files launches N processes (Explorer caps
//! this at ~15). macOS already does the right thing through LaunchServices (one
//! instance, one batch open); this module gives Windows the same behavior.
//!
//! **How it works.** The first launch creates a named mutex and becomes the
//! *primary*: it runs a tiny message-only window on a background thread that
//! listens for `WM_COPYDATA`. Every later launch finds the mutex already held,
//! becomes a *secondary*, forwards its (absolutized) paths to the primary's window
//! via `WM_COPYDATA`, asks the OS to let the primary take the foreground, and
//! exits **before** it ever builds a GPU surface or decode pool. The primary opens
//! the forwarded paths exactly as if they'd been dropped on the window
//! (`classify_inputs` → `open_input`), so a single file scans its folder, several
//! files become an explicit playlist, a folder browses recursively, and an archive
//! opens — one code path for every entry point.
//!
//! Paired with `MultiSelectModel=Player` on the ProgIds (see `default_app.rs`),
//! Explorer collapses a multi-select "Open" into **one** invocation with all paths
//! in a deterministic order, so the whole selection arrives as a single, ordered
//! `WM_COPYDATA` instead of a storm of racing single-file processes.
//!
//! `--new-window` is the reserved escape hatch: it skips election entirely and runs
//! a standalone instance (no mutex, no forwarding, no IPC server).
//!
//! **Privacy (ADR-018).** This is IPC + process bookkeeping only. The mutex and
//! window names are static and carry no photo data; the forwarded paths live in RAM
//! for the duration of one `SendMessage` and are never persisted. Same category as
//! the association registry writes — setup/plumbing, not a viewing trace.
//!
//! Best-effort throughout: any failure (mutex, window, or send) degrades to the old
//! behavior — the launch just runs as its own instance rather than being lost.
//!
//! **A primary that is dying (task #232).** A force-killed or crashed primary keeps its mutex
//! and its window for a moment while the process is torn down. A launch in that moment could
//! hand its paths to the dying window (accepted, then lost with the process), or find the mutex
//! but no window and run standalone for good, with no mutex or server, so every later launch
//! opened its own window. [`elect`] therefore confirms the primary outlives the hand-off, and
//! when it doesn't, or no window answers, holds the election again: by then the dead primary's
//! mutex is gone and this launch becomes the primary itself.

use core::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowExW,
    GetMessageW, GetWindowThreadProcessId, RegisterClassW, SendMessageW, TranslateMessage,
    HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WNDCLASSW,
};

/// The per-user, per-session mutex name. `Local\` scopes it to the login session
/// (a second RDP/console session for the same user gets its own primary — desired).
///
/// Built at runtime rather than `const` because it derives from
/// [`blaze_app_core::APP_IDENT`]; both are called once at startup, so the allocation is
/// irrelevant. Renaming the app renames these, which means a build from before the
/// rename and one from after do not see each other — two primaries. Harmless, and
/// only during the changeover.
fn mutex_name() -> String {
    format!("Local\\{}.SingleInstance", blaze_app_core::APP_IDENT)
}

/// The message-only window's class name. The secondary finds the primary by this
/// class under `HWND_MESSAGE`; the primary registers it on its IPC thread.
fn window_class() -> String {
    format!("{}.SingleInstance.Ipc", blaze_app_core::APP_IDENT)
}

/// `COPYDATASTRUCT::dwData` tag ("PB14") so the primary only accepts a payload that
/// is actually one of ours, not an unrelated `WM_COPYDATA` from another app.
const MAGIC: usize = 0x5042_3134;

/// What secondary launches handed over, drained by the app each tick, and whether the app has
/// begun to close. One lock for both, so a launch is either taken before the app starts closing
/// (and keeps it open) or refused after (and runs by itself): never accepted and then lost.
static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    paths: Vec::new(),
    raise: false,
    closing: false,
});

struct Inbox {
    /// Paths to open.
    paths: Vec<PathBuf>,
    /// A launch asked the window to come forward ([`take_raise`]).
    raise: bool,
    /// The app has begun to close ([`close_for_exit`]): launches are refused.
    closing: bool,
}

impl Inbox {
    /// Take a launch's paths (none for a bare launch, which only raises the window). False,
    /// taking nothing, once the app has begun to close.
    fn accept(&mut self, paths: Vec<PathBuf>) -> bool {
        if self.closing {
            return false;
        }
        self.paths.extend(paths);
        self.raise = true;
        true
    }

    /// Begin closing: refuse launches from now on. False, and nothing changes, when a launch is
    /// already waiting: it was promised an answer, so the app stays open for it.
    fn close(&mut self) -> bool {
        if self.raise || !self.paths.is_empty() {
            return false;
        }
        self.closing = true;
        true
    }
}

/// Called as the app starts to close for good (window hidden, files still being written).
/// From then on a new launch is refused and runs by itself, instead of handing its file to a
/// process that is going away. Returns false when a launch got in first: then the app should
/// stay open and show it, which the next tick does.
pub fn close_for_exit() -> bool {
    INBOX.lock().map(|mut inbox| inbox.close()).unwrap_or(true)
}

/// Wakes the winit event loop when a forward arrives (the loop is `ControlFlow::Wait`,
/// so an idle primary would otherwise never notice). Set once by [`serve`].
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The outcome of the single-instance election ([`elect`]).
pub enum Elected<G = Guard> {
    /// We hold the mutex — run normally and (via [`serve`]) receive forwards.
    /// The guard must be kept alive for the whole process.
    Primary(G),
    /// A running primary took the paths — exit.
    Forwarded,
    /// No primary could be reached and the mutex never came free: run as our own
    /// instance rather than lose the open (no mutex, no server).
    Standalone,
}

/// One hand-off attempt's result.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Handoff {
    /// The primary accepted the paths and is still running.
    Delivered,
    /// No primary window answered, it refused the paths, or its process ended right after
    /// accepting them (a primary being torn down).
    Lost,
}

/// Election rounds before giving up and running standalone.
const ELECTION_ROUNDS: usize = 3;
/// How long the first round looks for a primary window (a primary still starting up),
/// and how long later rounds look (by then a live primary would long have one).
const FIRST_LOOK: Duration = Duration::from_secs(5);
const RETRY_LOOK: Duration = Duration::from_secs(1);
/// How long a primary must outlive the hand-off for it to count. A primary killed or
/// crashing as we send still runs its message pump for a moment; its process ends within
/// milliseconds after. A secondary lingers this long invisibly; the open itself isn't delayed.
const CONFIRM: Duration = Duration::from_millis(500);
/// Pause between rounds, so a dead primary's handles (the mutex) are released.
const BETWEEN_ROUNDS: Duration = Duration::from_millis(200);

/// Decide primary or secondary, forwarding `paths` when another primary runs. See the
/// module notes on a dying primary (task #232).
pub fn elect(paths: &[PathBuf]) -> Elected {
    elect_with(acquire, |round| {
        if round > 0 {
            std::thread::sleep(BETWEEN_ROUNDS);
        }
        forward(paths, if round == 0 { FIRST_LOOK } else { RETRY_LOOK })
    })
}

/// The election's decisions, over injectable steps so they can be tested: `acquire` returns
/// the guard when this process won the mutex, `hand_off(round)` tries to forward.
fn elect_with<G>(
    mut acquire: impl FnMut() -> Option<G>,
    mut hand_off: impl FnMut(usize) -> Handoff,
) -> Elected<G> {
    for round in 0..ELECTION_ROUNDS {
        if let Some(guard) = acquire() {
            return Elected::Primary(guard);
        }
        if hand_off(round) == Handoff::Delivered {
            return Elected::Forwarded;
        }
    }
    Elected::Standalone
}

/// Owns the mutex handle; closing it on drop releases primacy (moot at process exit,
/// but tidy). Held in `main` for the process lifetime.
pub struct Guard(HANDLE);

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// UTF-16, NUL-terminated — for a class / mutex name passed as `PCWSTR`.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Create-or-open the named mutex to decide whether we are the primary (`Some`) or a
/// secondary (`None`). A brand-new mutex → primary; an already-existing one → secondary.
/// A create failure degrades to primary (no single-instance, but the app still runs).
fn acquire() -> Option<Guard> {
    let name = wide(&mutex_name());
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                // ERROR_ALREADY_EXISTS: the handle is valid but names the *existing*
                // mutex — someone else is primary. Close our reference and forward.
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    None
                } else {
                    Some(Guard(handle))
                }
            }
            // Can't create it at all: don't block the launch — run standalone.
            Err(_) => Some(Guard(HANDLE::default())),
        }
    }
}

/// Make each path absolute (Explorer passes absolute paths already; a CLI relative
/// path is resolved against *this* process's cwd before it's sent, since the
/// primary's cwd may differ). Uses `std::path::absolute` — it does not touch the
/// disk or resolve symlinks, so paths keep the plain form the primary's folder scan
/// produces, which its cursor match relies on (unlike `canonicalize`'s `\\?\`).
pub fn absolutize(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()))
        .collect()
}

/// Secondary path: find the primary's message-only window and hand it `paths` via
/// `WM_COPYDATA`, then let the primary take the foreground. `Lost` means the caller
/// should hold the election again (and in the end run standalone rather than drop the open).
///
/// Polls for up to `look`: the primary can hold the mutex a moment before its IPC window
/// exists (a cold start racing this launch). After a send it waits [`CONFIRM`] for the
/// primary's process: one that ends right after accepting was being torn down (task #232).
fn forward(paths: &[PathBuf], look: Duration) -> Handoff {
    let class = wide(&window_class());
    let tries = (look.as_millis() / 100).max(1);
    for _ in 0..tries {
        let hwnd = unsafe {
            FindWindowExW(
                Some(HWND_MESSAGE),
                None,
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
            )
        };
        if let Ok(hwnd) = hwnd {
            if !hwnd.0.is_null() {
                return unsafe { send_and_confirm(hwnd, paths) };
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Handoff::Lost
}

/// Send, then check the primary outlives it. Without a process handle (access refused) a
/// delivered send counts, as before.
unsafe fn send_and_confirm(hwnd: HWND, paths: &[PathBuf]) -> Handoff {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let process = if pid != 0 {
        OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok()
    } else {
        None
    };
    if !send_paths(hwnd, paths) {
        // Refused (the primary is closing) or not ours: no need to watch it end. The election
        // tries again at once and, if the primary is still there, runs this launch by itself.
        if let Some(process) = process {
            let _ = CloseHandle(process);
        }
        return Handoff::Lost;
    }
    let mut result = Handoff::Delivered;
    if let Some(process) = process {
        let ended = WaitForSingleObject(process, CONFIRM.as_millis() as u32) == WAIT_OBJECT_0;
        if ended {
            result = Handoff::Lost;
        }
        let _ = CloseHandle(process);
    }
    result
}

/// Send `paths` to the primary window as a single `WM_COPYDATA` (newline-joined
/// UTF-8), first granting the primary's process the right to take the foreground so
/// its `SetForegroundWindow` (via winit's `focus_window`) actually raises the window.
///
/// `SendMessageW` (never `PostMessage`) is mandatory for `WM_COPYDATA`: the call is
/// synchronous, so the payload buffer stays valid until the primary has copied it.
unsafe fn send_paths(hwnd: HWND, paths: &[PathBuf]) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 {
        let _ = AllowSetForegroundWindow(pid);
    }

    // Windows paths cannot contain '\n', so it is a safe separator.
    let joined = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    let bytes = joined.as_bytes();
    let cds = COPYDATASTRUCT {
        dwData: MAGIC,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut c_void,
    };
    let r = SendMessageW(
        hwnd,
        WM_COPYDATA,
        Some(WPARAM(0)),
        Some(LPARAM(&cds as *const COPYDATASTRUCT as isize)),
    );
    // Our wndproc returns 1 for an accepted payload.
    r.0 != 0
}

/// Primary path: start the IPC server (a message-only window on its own thread) and
/// register the loop `waker`. Called once, after the event loop exists, only when
/// this process won the election. Failure to create the window is non-fatal — the
/// primary just won't receive forwards (secondaries then run standalone).
pub fn serve<F: Fn() + Send + Sync + 'static>(waker: F) {
    let _ = WAKER.set(Box::new(waker));
    let _ = std::thread::Builder::new()
        .name("blaze-single-instance".into())
        .spawn(|| unsafe { run_ipc_window() });
}

/// Drain the paths forwarded by secondary launches since the last call. Cheap when
/// empty; called by the app each tick after a wake.
/// Whether a launch has asked this primary to come forward since the last call: every
/// accepted forward does, including one with nothing to open. Called by the app each tick
/// after a wake, beside [`take_forwarded`].
pub fn take_raise() -> bool {
    INBOX
        .lock()
        .map(|mut inbox| std::mem::take(&mut inbox.raise))
        .unwrap_or(false)
}

pub fn take_forwarded() -> Vec<PathBuf> {
    INBOX
        .lock()
        .map(|mut inbox| std::mem::take(&mut inbox.paths))
        .unwrap_or_default()
}

/// Register the class, create the `HWND_MESSAGE` window, and pump its messages
/// forever (until the process exits). Runs on the dedicated IPC thread.
unsafe fn run_ipc_window() {
    let Ok(hmodule) = GetModuleHandleW(None) else {
        return;
    };
    let hinstance = HINSTANCE(hmodule.0);
    let class = wide(&window_class());

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // Returns 0 on failure (incl. already-registered); either way we try to create
    // the window next and bail only if *that* fails.
    RegisterClassW(&wc);

    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(class.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        Some(hinstance),
        None,
    );
    if hwnd.is_err() {
        return;
    }

    let mut msg = MSG::default();
    loop {
        let r = GetMessageW(&mut msg, None, 0, 0);
        // 0 = WM_QUIT (never sent here), -1 = error — either ends the pump.
        if r.0 <= 0 {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

/// The message-only window's proc: accept our tagged `WM_COPYDATA`, split the
/// newline-joined UTF-8 payload into paths, put them in the [`INBOX`] with a request to come
/// forward, and wake the event loop. A launch with nothing to open sends an empty payload: it
/// only raises the window, restoring it if minimized. Once the app is closing the payload is
/// refused (0), so the launch runs by itself. Everything else falls through to the default
/// proc.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA {
        let cds = lparam.0 as *const COPYDATASTRUCT;
        if !cds.is_null() {
            let cds = &*cds;
            if cds.dwData == MAGIC {
                let bytes = if cds.lpData.is_null() || cds.cbData == 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                };
                if let Ok(text) = std::str::from_utf8(bytes) {
                    let paths: Vec<PathBuf> = text
                        .split('\n')
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                        .collect();
                    let accepted = INBOX.lock().is_ok_and(|mut inbox| inbox.accept(paths));
                    if !accepted {
                        return LRESULT(0);
                    }
                    if let Some(waker) = WAKER.get() {
                        waker();
                    }
                }
            }
        }
        // Report handled so the sender's SendMessage returns non-zero.
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolutize_makes_relative_paths_absolute() {
        let rel = PathBuf::from("some_photo.jpg");
        let out = absolutize(std::slice::from_ref(&rel));
        assert_eq!(out.len(), 1);
        assert!(out[0].is_absolute(), "relative path should be absolutized");
        assert!(out[0].ends_with("some_photo.jpg"));
    }

    #[test]
    fn absolutize_leaves_absolute_paths_intact() {
        let abs = PathBuf::from("C:\\photos\\a.jpg");
        let out = absolutize(std::slice::from_ref(&abs));
        assert_eq!(out, vec![abs]);
    }

    /// A step script for [`elect_with`]: whether each round wins the mutex, and what each
    /// hand-off returns. Returns the outcome and how many hand-offs ran.
    fn run(acquired: &[bool], handoffs: &[Handoff]) -> (&'static str, usize) {
        let mut a = acquired.iter().copied();
        let mut h = handoffs.iter().copied();
        let mut sent = 0;
        let out = elect_with(
            || a.next().unwrap_or(false).then_some(()),
            |_| {
                sent += 1;
                h.next().unwrap_or(Handoff::Lost)
            },
        );
        let name = match out {
            Elected::Primary(()) => "primary",
            Elected::Forwarded => "forwarded",
            Elected::Standalone => "standalone",
        };
        (name, sent)
    }

    #[test]
    fn the_first_launch_is_primary_and_a_second_forwards() {
        assert_eq!(run(&[true], &[]), ("primary", 0));
        assert_eq!(run(&[false], &[Handoff::Delivered]), ("forwarded", 1));
    }

    /// Task #232 (A): the paths went to a primary that then died. The next round finds the
    /// mutex free and this launch opens the file itself.
    #[test]
    fn a_handoff_to_a_dying_primary_holds_the_election_again() {
        assert_eq!(run(&[false, true], &[Handoff::Lost]), ("primary", 1));
    }

    /// Task #232 (B): the mutex outlived its window. Rather than run standalone for good, the
    /// launch retries and becomes the primary once the mutex is released.
    #[test]
    fn a_mutex_without_a_window_is_retried_before_running_standalone() {
        assert_eq!(
            run(&[false, false, true], &[Handoff::Lost, Handoff::Lost]),
            ("primary", 2)
        );
        assert_eq!(
            run(&[false, false], &[Handoff::Lost, Handoff::Delivered]),
            ("forwarded", 2)
        );
        assert_eq!(run(&[false; 3], &[Handoff::Lost; 3]), ("standalone", 3));
    }

    /// Starting Blaze Viewer again with nothing to open still reaches the running one, which
    /// must come forward (restored if minimized): the launch exits, so it's the only answer
    /// the person gets.
    #[test]
    fn a_launch_with_nothing_to_open_raises_the_running_window() {
        let cds = COPYDATASTRUCT {
            dwData: MAGIC,
            cbData: 0,
            lpData: std::ptr::null_mut(),
        };
        let r = unsafe {
            wndproc(
                HWND(std::ptr::null_mut()),
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&cds as *const COPYDATASTRUCT as isize),
            )
        };
        assert_eq!(r.0, 1, "accepted");
        assert!(take_raise(), "the running window is asked to come forward");
        assert!(!take_raise(), "once per launch");

        // Another app's `WM_COPYDATA` raises nothing. (One test, not two: the flag is
        // process-wide, and parallel tests would take each other's raise.)
        let cds = COPYDATASTRUCT {
            dwData: 0x1234,
            cbData: 0,
            lpData: std::ptr::null_mut(),
        };
        unsafe {
            wndproc(
                HWND(std::ptr::null_mut()),
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&cds as *const COPYDATASTRUCT as isize),
            )
        };
        assert!(!take_raise());

        // Once the app is closing, our own payload is refused, so the launch runs by itself.
        assert!(close_for_exit());
        let cds = COPYDATASTRUCT {
            dwData: MAGIC,
            cbData: 0,
            lpData: std::ptr::null_mut(),
        };
        let r = unsafe {
            wndproc(
                HWND(std::ptr::null_mut()),
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&cds as *const COPYDATASTRUCT as isize),
            )
        };
        assert_eq!(r.0, 0, "refused while closing");
        assert!(!take_raise());
    }

    /// A launch that arrives before the app starts closing keeps it open; one that arrives after
    /// is refused, so it runs by itself. Nothing accepted is ever dropped.
    #[test]
    fn a_closing_app_refuses_launches_and_keeps_those_it_took() {
        let mut inbox = Inbox {
            paths: Vec::new(),
            raise: false,
            closing: false,
        };
        assert!(inbox.accept(vec![PathBuf::from(r"C:\photos\a.jpg")]));
        assert!(!inbox.close(), "a launch is waiting: stay open for it");
        assert_eq!(inbox.paths.len(), 1, "and it is still there to open");

        inbox.paths.clear();
        assert!(
            !inbox.close(),
            "a bare launch waiting to raise the window counts too"
        );
        inbox.raise = false;

        assert!(inbox.close(), "nothing waiting: close");
        assert!(
            !inbox.accept(vec![PathBuf::from(r"C:\photos\b.jpg")]),
            "refused"
        );
        assert!(!inbox.accept(Vec::new()), "a bare launch too");
        assert!(
            inbox.paths.is_empty() && !inbox.raise,
            "nothing taken that would be lost"
        );
    }

    #[test]
    fn take_forwarded_is_empty_by_default() {
        // Nothing has been pushed in this unit-test process.
        assert!(take_forwarded().is_empty());
    }
}
