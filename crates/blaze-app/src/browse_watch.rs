//! New files show up in Browse by themselves (task #362): the folders the core names ([`AppCore::browse_watched`]) are
//! watched, and when the system says something in one changed, the core hears it ([`AppCore::browse_folder_changed`]),
//! gathers and reads it.
//!
//! Nothing is held open on Windows: with any handle on a folder, nobody could rename the ones it's in. So a folder on a fixed
//! drive is asked now and then when it last changed, and elsewhere the shell says what was done through it, which wakes no
//! drive and lets a stick be ejected. That happens on a thread of its own with its own message-only window, so that a drive
//! that takes its time never holds up the app. On Linux it's inotify, read on a thread of its own. Either wakes the app's
//! loop, which takes what changed at its next turn ([`Watcher::take`]).
//!
//! [`AppCore::browse_watched`]: blaze_app_core::AppCore::browse_watched
//! [`AppCore::browse_folder_changed`]: blaze_app_core::AppCore::browse_folder_changed

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What changed since the app last asked, by folder.
type Changed = Arc<Mutex<Vec<PathBuf>>>;

/// The file on screen, once it was written and then left alone ([`Watcher::take_file`]).
type FileChanged = Arc<Mutex<Option<PathBuf>>>;

/// A file's size and last write, as a look sees them.
#[cfg_attr(not(windows), allow(dead_code))]
type Stamp = (u64, u64);

/// The file on screen, looked at now and then: it's told once its size or time moved and then stayed the same for two
/// looks in a row, so that a file still being written isn't read half done (Rowan). Nothing is held open.
#[cfg_attr(not(windows), allow(dead_code))]
struct FileLook {
    path: PathBuf,
    seen: Option<Stamp>,
    pending: Option<Stamp>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl FileLook {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            seen: None,
            pending: None,
        }
    }

    /// One look's answer (`None`: it couldn't be read, such as while it's away for a moment); whether it's to be told.
    fn step(&mut self, now: Option<Stamp>) -> bool {
        let Some(now) = now else {
            self.pending = None;
            return false;
        };
        match self.seen {
            None => {
                self.seen = Some(now);
                false
            }
            Some(seen) if seen == now => {
                self.pending = None;
                false
            }
            _ if self.pending == Some(now) => {
                self.seen = Some(now);
                self.pending = None;
                true
            }
            _ => {
                self.pending = Some(now);
                false
            }
        }
    }
}

/// Drives the system said came (`true`) or went (`false`), by their root, since the app last asked (`Watcher::take_drives`).
#[cfg_attr(not(windows), allow(dead_code))]
static DRIVES: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

pub struct Watcher {
    changed: Changed,
    file_changed: FileChanged,
    watched: Vec<PathBuf>,
    watched_file: Option<PathBuf>,
    platform: platform::Watch,
}

impl Watcher {
    /// Start watching nothing yet. `wake` wakes the app's loop, from the watch thread.
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let changed = Changed::default();
        let file_changed = FileChanged::default();
        let platform =
            platform::Watch::start(changed.clone(), file_changed.clone(), Box::new(wake))?;
        Some(Self {
            changed,
            file_changed,
            watched: Vec::new(),
            watched_file: None,
            platform,
        })
    }

    /// Watch this file too, the one on screen ([`AppCore::shown_file`]), or none: when it's written over in place, which
    /// its folder's own time doesn't show, the app hears it once the writing is over ([`Watcher::take_file`]).
    ///
    /// [`AppCore::shown_file`]: blaze_app_core::AppCore::shown_file
    /// Asked each turn: nothing is copied or sent unless it's another file.
    pub fn watch_file(&mut self, file: Option<&std::path::Path>) {
        if file != self.watched_file.as_deref() {
            let file = file.map(std::path::Path::to_path_buf);
            self.watched_file = file.clone();
            *self.file_changed.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.platform.watch_file(file);
        }
    }

    /// The file on screen, if it was written over since the last time and has been left alone since.
    pub fn take_file(&self) -> Option<PathBuf> {
        let file = self
            .file_changed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        (self.watched_file.as_ref() == Some(&file)).then_some(file)
    }

    /// Watch these folders now, and only these.
    pub fn watch(&mut self, folders: Vec<PathBuf>) {
        if folders != self.watched {
            self.watched = folders.clone();
            self.platform.watch(folders);
        }
    }

    /// The drives that came (`true`) or went (`false`) since the last time, by their root, in order: a USB stick put in or
    /// pulled out, which Browse's list and tree hear of at once (Rowan: "300 items" stayed after a drive had gone).
    pub fn take_drives(&self) -> Vec<(PathBuf, bool)> {
        std::mem::take(&mut *DRIVES.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The folders in which something changed since the last time, each once.
    pub fn take(&self) -> Vec<PathBuf> {
        let mut changed =
            std::mem::take(&mut *self.changed.lock().unwrap_or_else(|e| e.into_inner()));
        changed.sort();
        changed.dedup();
        changed
    }
}

/// Note that the file on screen was written over, and wake the app.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn note_file(file_changed: &FileChanged, file: PathBuf, wake: &(dyn Fn() + Send)) {
    *file_changed.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    wake();
}

/// Note a change in `folder`, and wake the app if it wasn't already told.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn note(changed: &Changed, folder: PathBuf, wake: &(dyn Fn() + Send)) {
    let mut list = changed.lock().unwrap_or_else(|e| e.into_inner());
    let first = list.is_empty();
    list.push(folder);
    drop(list);
    if first {
        wake();
    }
}

#[cfg(windows)]
mod platform {
    //! Nothing is held open, so that the folder and the folders it's in can always be renamed, deleted or ejected: any
    //! handle on a folder kept the one above it from being renamed, even with every sharing allowed, and so did the
    //! shell's own watching of what other programs do (`SHCNRF_InterruptLevel`). On a fixed drive the folder's last
    //! change is looked at every so often, which NTFS moves when anything in it is added, deleted or renamed: one cheap
    //! question, on this thread. Elsewhere, a USB stick, a card or a network drive, which a question could wake, the shell
    //! says what was done through it.
    use super::{note, note_file, Changed, FileChanged, FileLook, Stamp};
    use std::cell::RefCell;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path, PathBuf, Prefix};
    use std::sync::{Arc, Mutex};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        ILCreateFromPathW, ILFree, SHCNRF_NewDelivery, SHCNRF_ShellLevel,
        SHChangeNotification_Lock, SHChangeNotification_Unlock, SHChangeNotifyDeregister,
        SHChangeNotifyEntry, SHChangeNotifyRegister, SHGetPathFromIDListEx, GPFIDL_DEFAULT,
        SHCNE_CREATE, SHCNE_DELETE, SHCNE_MKDIR, SHCNE_RENAMEFOLDER, SHCNE_RENAMEITEM, SHCNE_RMDIR,
        SHCNE_UPDATEDIR, SHCNE_UPDATEITEM,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, MsgWaitForMultipleObjectsEx,
        PeekMessageW, PostMessageW, RegisterClassExW, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
        QS_ALLINPUT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_DEVICECHANGE, WM_QUIT, WNDCLASSEXW,
    };

    /// The shell's word that something changed.
    const WM_CHANGED: u32 = WM_APP + 1;
    /// Other folders to watch are waiting in `Watch::wanted`.
    const WM_WATCH: u32 = WM_APP + 2;
    const DRIVE_FIXED: u32 = 3;
    /// How often a folder on a fixed drive is looked at.
    const EVERY_MS: u32 = 1500;

    pub struct Watch {
        window: isize,
        wanted: Arc<Mutex<Option<Vec<PathBuf>>>>,
        /// The file on screen to look at from now on, until the watch thread has taken it: `Some(None)` for none.
        wanted_file: Arc<Mutex<Option<Option<PathBuf>>>>,
    }

    /// How a folder is watched: its last change, looked at now and then, or the shell's word.
    enum Way {
        Look(Option<u64>),
        Shell(u32, *mut ITEMIDLIST),
    }

    /// The watch thread's own: what's watched, and where to say what changed.
    struct Here {
        changed: Changed,
        file_changed: FileChanged,
        wake: Box<dyn Fn() + Send>,
        wanted: Arc<Mutex<Option<Vec<PathBuf>>>>,
        wanted_file: Arc<Mutex<Option<Option<PathBuf>>>>,
        watched: Vec<(PathBuf, Way)>,
        /// The file on screen, on a fixed drive: looked at with the folders.
        file: Option<FileLook>,
    }

    thread_local! {
        static HERE: RefCell<Option<Here>> = const { RefCell::new(None) };
    }

    impl Watch {
        pub fn start(
            changed: Changed,
            file_changed: FileChanged,
            wake: Box<dyn Fn() + Send>,
        ) -> Option<Self> {
            let wanted = Arc::new(Mutex::new(None));
            let wanted_file = Arc::new(Mutex::new(None));
            let (tell, told) = std::sync::mpsc::channel();
            let thread_wanted = wanted.clone();
            let thread_wanted_file = wanted_file.clone();
            std::thread::Builder::new()
                .name("browse-watch".into())
                .spawn(move || {
                    // SAFETY: a window of this thread's own, never shown, and its loop, which also runs the reads'
                    // completions (an alertable wait). Not a message-only one: the system says that a drive came or went
                    // only to top-level windows.
                    unsafe {
                        let class = w!("BlazeBrowseWatch");
                        let wc = WNDCLASSEXW {
                            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                            lpfnWndProc: Some(proc),
                            lpszClassName: class,
                            ..Default::default()
                        };
                        RegisterClassExW(&wc);
                        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
                        const WS_POPUP: u32 = 0x8000_0000;
                        let window = CreateWindowExW(
                            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW),
                            class,
                            PCWSTR::null(),
                            WINDOW_STYLE(WS_POPUP),
                            0,
                            0,
                            0,
                            0,
                            None,
                            None,
                            None,
                            None,
                        );
                        let Ok(window) = window else {
                            let _ = tell.send(0isize);
                            return;
                        };
                        HERE.with(|h| {
                            *h.borrow_mut() = Some(Here {
                                changed,
                                file_changed,
                                wake,
                                wanted: thread_wanted,
                                wanted_file: thread_wanted_file,
                                watched: Vec::new(),
                                file: None,
                            })
                        });
                        let _ = tell.send(window.0 as isize);
                        let mut msg = MSG::default();
                        loop {
                            let woke = MsgWaitForMultipleObjectsEx(
                                None,
                                until_the_next_look(),
                                QS_ALLINPUT,
                                MWMO_INPUTAVAILABLE,
                            );
                            // WAIT_TIMEOUT: time to look at the folders.
                            if woke.0 == 0x102 && std::panic::catch_unwind(look).is_err() {
                                eprintln!(
                                    "browse-watch: a panic was caught while looking at a folder"
                                );
                            }
                            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                                if msg.message == WM_QUIT {
                                    return;
                                }
                                DispatchMessageW(&msg);
                            }
                        }
                    }
                })
                .ok()?;
            let window = told.recv().ok().filter(|&w| w != 0)?;
            Some(Watch {
                window,
                wanted,
                wanted_file,
            })
        }

        /// The watch thread's window, for a test to send it what the system would.
        #[cfg(test)]
        pub fn window(&self) -> isize {
            self.window
        }

        pub fn watch_file(&mut self, file: Option<PathBuf>) {
            *self.wanted_file.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
            // SAFETY: a message to the watch thread's own window.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.window as *mut core::ffi::c_void)),
                    WM_WATCH,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }

        pub fn watch(&mut self, folders: Vec<PathBuf>) {
            *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = Some(folders);
            // SAFETY: a message to the watch thread's own window.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.window as *mut core::ffi::c_void)),
                    WM_WATCH,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    /// Whether the folder is on a fixed drive of this computer, as its letter's drive type says.
    fn on_a_fixed_drive(folder: &Path) -> bool {
        let Some(Component::Prefix(prefix)) = folder.components().next() else {
            return false;
        };
        let letter = match prefix.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => l,
            _ => return false, // a share, or a device
        };
        let root = wide(Path::new(&format!("{}:\\", char::from(letter))));
        // SAFETY: a drive's root, ending in a nul. Only its kind, not what's on it.
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
    }

    /// The watch thread's window.
    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_WATCH => {
                if std::panic::catch_unwind(|| unsafe { rewatch(h) }).is_err() {
                    eprintln!("browse-watch: a panic was caught while watching other folders");
                }
                LRESULT(0)
            }
            WM_CHANGED => {
                if std::panic::catch_unwind(|| unsafe { shell_changed(wp, lp) }).is_err() {
                    eprintln!("browse-watch: a panic was caught while reading a change");
                }
                LRESULT(0)
            }
            WM_DEVICECHANGE => {
                if std::panic::catch_unwind(|| unsafe { device_changed(wp, lp) }).is_err() {
                    eprintln!("browse-watch: a panic was caught while reading a drive's change");
                }
                LRESULT(1) // TRUE: nothing here says no to a drive going
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }

    /// A volume came or went: its letters, from the unit mask, for the app (`Watcher::take_drives`).
    unsafe fn device_changed(wp: WPARAM, lp: LPARAM) {
        const DBT_DEVICEARRIVAL: usize = 0x8000;
        const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
        const DBT_DEVTYP_VOLUME: u32 = 2;
        #[repr(C)]
        struct Volume {
            size: u32,
            device_type: u32,
            reserved: u32,
            unit_mask: u32,
            flags: u16,
        }
        let came = match wp.0 {
            DBT_DEVICEARRIVAL => true,
            DBT_DEVICEREMOVECOMPLETE => false,
            _ => return,
        };
        if lp.0 == 0 {
            return;
        }
        let volume = &*(lp.0 as *const Volume);
        if volume.device_type != DBT_DEVTYP_VOLUME {
            return;
        }
        let roots: Vec<(PathBuf, bool)> = (0..26u8)
            .filter(|i| volume.unit_mask & (1 << i) != 0)
            .map(|i| (PathBuf::from(format!("{}:\\", char::from(b'A' + i))), came))
            .collect();
        if roots.is_empty() {
            return;
        }
        super::DRIVES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(roots);
        HERE.with(|here| {
            if let Some(here) = here.borrow().as_ref() {
                (here.wake)();
            }
        });
    }

    /// Let go of the folders no longer wanted, and watch those that are new.
    unsafe fn rewatch(h: HWND) {
        HERE.with(|here| {
            let mut here = here.borrow_mut();
            let Some(here) = here.as_mut() else {
                return;
            };
            // The file on screen: looked at only on a fixed drive, where a look wakes nothing; its first look is taken now.
            if let Some(file) = here
                .wanted_file
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
            {
                here.file = file.filter(|f| on_a_fixed_drive(f)).map(|f| {
                    let mut look = FileLook::new(f);
                    look.step(stamp(&look.path));
                    look
                });
            }
            let Some(wanted) = here.wanted.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            here.watched.retain(|(path, way)| {
                let keep = wanted.contains(path);
                if !keep {
                    if let Way::Shell(id, pidl) = way {
                        let _ = SHChangeNotifyDeregister(*id);
                        ILFree(Some(*pidl as *const ITEMIDLIST));
                    }
                }
                keep
            });
            for folder in wanted {
                if here.watched.iter().any(|(p, _)| *p == folder) {
                    continue;
                }
                let way = match on_a_fixed_drive(&folder) {
                    true => Some(Way::Look(last_change(&folder))),
                    false => shell_for(h, &folder),
                };
                if let Some(way) = way {
                    here.watched.push((folder, way));
                }
            }
        });
    }

    /// When anything in the folder was last added, deleted or renamed, as its own last change says. Nothing is kept open.
    fn last_change(folder: &Path) -> Option<u64> {
        let path = wide(folder);
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        // SAFETY: a path of ours, ending in a nul, and a struct for the answer.
        let ok = unsafe {
            GetFileAttributesExW(
                PCWSTR(path.as_ptr()),
                GetFileExInfoStandard,
                (&mut data as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
            )
        };
        let t = data.ftLastWriteTime;
        ok.is_ok()
            .then(|| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime))
    }

    /// A file's size and last write. Nothing is kept open.
    fn stamp(file: &Path) -> Option<Stamp> {
        let path = wide(file);
        let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
        // SAFETY: a path of ours, ending in a nul, and a struct for the answer.
        let ok = unsafe {
            GetFileAttributesExW(
                PCWSTR(path.as_ptr()),
                GetFileExInfoStandard,
                (&mut data as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
            )
        };
        let t = data.ftLastWriteTime;
        ok.is_ok().then(|| {
            (
                (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
                (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime),
            )
        })
    }

    /// With nothing to look at, such as while Browse is closed, the thread sleeps until somebody writes to it.
    fn until_the_next_look() -> u32 {
        const FOREVER: u32 = u32::MAX;
        let looks = |here: &Here| {
            here.file.is_some() || (here.watched.iter()).any(|(_, way)| matches!(way, Way::Look(_)))
        };
        match HERE.with(|here| here.borrow().as_ref().is_some_and(looks)) {
            true => EVERY_MS,
            false => FOREVER,
        }
    }

    /// Look at the folders on fixed drives: each whose last change moved, or that went away, is told.
    fn look() {
        HERE.with(|here| {
            let mut here = here.borrow_mut();
            let Some(here) = here.as_mut() else {
                return;
            };
            let mut moved = Vec::new();
            for (folder, way) in here.watched.iter_mut() {
                if let Way::Look(seen) = way {
                    let now = last_change(folder);
                    if now != *seen {
                        *seen = now;
                        moved.push(folder.clone());
                    }
                }
            }
            for folder in moved {
                note(&here.changed, folder, here.wake.as_ref());
            }
            if let Some(file) = here.file.as_mut() {
                if file.step(stamp(&file.path)) {
                    note_file(&here.file_changed, file.path.clone(), here.wake.as_ref());
                }
            }
        });
    }

    /// Elsewhere: what's done through the shell, without holding anything open.
    unsafe fn shell_for(h: HWND, folder: &Path) -> Option<Way> {
        let path = wide(folder);
        let pidl = ILCreateFromPathW(PCWSTR(path.as_ptr()));
        if pidl.is_null() {
            return None;
        }
        let entry = SHChangeNotifyEntry {
            pidl,
            fRecursive: false.into(),
        };
        let events = SHCNE_CREATE.0
            | SHCNE_DELETE.0
            | SHCNE_MKDIR.0
            | SHCNE_RMDIR.0
            | SHCNE_RENAMEITEM.0
            | SHCNE_RENAMEFOLDER.0
            | SHCNE_UPDATEDIR.0
            | SHCNE_UPDATEITEM.0;
        let sources = SHCNRF_ShellLevel | SHCNRF_NewDelivery;
        let id = SHChangeNotifyRegister(h, sources, events as i32, WM_CHANGED, 1, &entry);
        if id == 0 {
            ILFree(Some(pidl as *const ITEMIDLIST));
            return None;
        }
        Some(Way::Shell(id, pidl))
    }

    /// The shell says what changed: the folder of each item, or the folder itself, is told.
    unsafe fn shell_changed(wp: WPARAM, lp: LPARAM) {
        let mut pidls: *mut *mut ITEMIDLIST = std::ptr::null_mut();
        let mut event = 0i32;
        let lock = SHChangeNotification_Lock(
            HANDLE(wp.0 as *mut core::ffi::c_void),
            lp.0 as u32,
            Some(&mut pidls),
            Some(&mut event),
        );
        if lock.is_invalid() || pidls.is_null() {
            return;
        }
        let mut folders = Vec::new();
        for i in 0..2 {
            let pidl = *pidls.add(i);
            if pidl.is_null() {
                continue;
            }
            let mut path = vec![0u16; 32768];
            if !SHGetPathFromIDListEx(pidl as *const ITEMIDLIST, &mut path, GPFIDL_DEFAULT)
                .as_bool()
            {
                continue;
            }
            let n = path.iter().position(|&c| c == 0).unwrap_or(path.len());
            let path = PathBuf::from(String::from_utf16_lossy(&path[..n]));
            let folder = match event as u32 & SHCNE_UPDATEDIR.0 != 0 {
                true => Some(path),
                false => path.parent().map(Path::to_path_buf),
            };
            folders.extend(folder);
        }
        let _ = SHChangeNotification_Unlock(lock);
        HERE.with(|here| {
            if let Some(here) = here.borrow().as_ref() {
                for folder in folders {
                    note(&here.changed, folder, here.wake.as_ref());
                }
            }
        });
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{note, note_file, Changed, FileChanged};
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    pub struct Watch {
        fd: i32,
        /// Each watch's number and the folder it's for, shared with the reading thread.
        watches: Arc<Mutex<HashMap<i32, PathBuf>>>,
        wanted: Wanted,
        /// The file on screen: told when a program that wrote to it closes it (IN_CLOSE_WRITE), so it's never read half
        /// done. Its folder is watched already, as Browse watches the folder on screen.
        file: Arc<Mutex<Option<PathBuf>>>,
    }

    /// The folders to watch from now on, until a thread has taken them.
    type Wanted = Arc<Mutex<Option<Vec<PathBuf>>>>;

    impl Watch {
        pub fn start(
            changed: Changed,
            file_changed: FileChanged,
            wake: Box<dyn Fn() + Send>,
        ) -> Option<Self> {
            // SAFETY: a new inotify instance, closed when the process ends.
            let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
            if fd < 0 {
                return None;
            }
            let watches: Arc<Mutex<HashMap<i32, PathBuf>>> = Arc::default();
            let read_watches = watches.clone();
            let file: Arc<Mutex<Option<PathBuf>>> = Arc::default();
            let read_file = file.clone();
            std::thread::Builder::new()
                .name("browse-watch".into())
                .spawn(move || {
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        // SAFETY: reading events into a buffer of ours.
                        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                        if n <= 0 {
                            if std::io::Error::last_os_error().kind()
                                == std::io::ErrorKind::Interrupted
                            {
                                continue;
                            }
                            return;
                        }
                        let mut at = 0usize;
                        let head = std::mem::size_of::<libc::inotify_event>();
                        while at + head <= n as usize {
                            // SAFETY: an event the kernel wrote at `at`, read unaligned.
                            let event: libc::inotify_event =
                                unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast()) };
                            let folder = read_watches
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get(&event.wd)
                                .cloned();
                            if let Some(folder) = folder {
                                // The name follows the event, nul-padded.
                                let start = at + head;
                                let end = (start + event.len as usize).min(n as usize);
                                let name = &buf[start..end];
                                let name = &name
                                    [..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
                                if event.mask & libc::IN_CLOSE_WRITE != 0 && !name.is_empty() {
                                    let written = folder.join(std::ffi::OsStr::from_bytes(name));
                                    let shown =
                                        read_file.lock().unwrap_or_else(|e| e.into_inner()).clone();
                                    if shown.as_ref() == Some(&written) {
                                        note_file(&file_changed, written, wake.as_ref());
                                    }
                                }
                                note(&changed, folder, wake.as_ref());
                            }
                            at += head + event.len as usize;
                        }
                    }
                })
                .ok()?;
            Some(Watch {
                fd,
                watches,
                wanted: Wanted::default(),
                file,
            })
        }

        pub fn watch_file(&mut self, file: Option<PathBuf>) {
            *self.file.lock().unwrap_or_else(|e| e.into_inner()) = file;
        }

        /// On a thread of its own: adding a watch asks the drive, and the app's thread never does.
        pub fn watch(&mut self, folders: Vec<PathBuf>) {
            *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = Some(folders);
            let (fd, watches, wanted) = (self.fd, self.watches.clone(), self.wanted.clone());
            let _ = std::thread::Builder::new()
                .name("browse-watch-add".into())
                .spawn(move || rewatch(fd, &watches, &wanted));
        }
    }

    /// One at a time, and each takes what's wanted by then. Somebody who goes quickly from folder to folder starts several, and the last one to run
    /// may be the first one that was started.
    fn rewatch(fd: i32, watches: &Mutex<HashMap<i32, PathBuf>>, wanted: &Wanted) {
        {
            let mut watches = watches.lock().unwrap_or_else(|e| e.into_inner());
            let Some(folders) = wanted.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            watches.retain(|wd, path| {
                let keep = folders.contains(path);
                if !keep {
                    // SAFETY: a watch of ours.
                    unsafe { libc::inotify_rm_watch(fd, *wd) };
                }
                keep
            });
            let mask = libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_MOVED_FROM
                | libc::IN_MOVED_TO
                | libc::IN_CLOSE_WRITE
                | libc::IN_ATTRIB
                | libc::IN_ONLYDIR;
            for folder in folders {
                if watches.values().any(|p| *p == folder) {
                    continue;
                }
                let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else {
                    continue;
                };
                // SAFETY: a watch on a path of ours, for this instance.
                let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
                if wd >= 0 {
                    watches.insert(wd, folder);
                }
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::{Changed, FileChanged};
    use std::path::PathBuf;

    pub struct Watch;

    impl Watch {
        pub fn start(
            _changed: Changed,
            _file_changed: FileChanged,
            _wake: Box<dyn Fn() + Send>,
        ) -> Option<Self> {
            None
        }

        pub fn watch(&mut self, _folders: Vec<PathBuf>) {}

        pub fn watch_file(&mut self, _file: Option<PathBuf>) {}
    }
}

#[cfg(test)]
mod file_look_tests {
    use super::FileLook;

    /// Told once it moved and then stayed for two looks, once; not while it's still growing, nor while it can't be read.
    #[test]
    fn a_file_is_told_once_it_was_written_and_left_alone() {
        let mut look = FileLook::new("a.jpg".into());
        assert!(!look.step(Some((10, 1))), "the first look only notes it");
        assert!(!look.step(Some((10, 1))), "unchanged");
        assert!(!look.step(Some((20, 2))), "being written");
        assert!(!look.step(Some((30, 3))), "still being written");
        assert!(!look.step(None), "away for a moment");
        assert!(!look.step(Some((40, 4))), "written again");
        assert!(look.step(Some((40, 4))), "the same twice in a row: told");
        assert!(!look.step(Some((40, 4))), "and once only");
        assert!(!look.step(Some((40, 5))), "touched");
        assert!(
            !look.step(Some((40, 4))),
            "back as it was before: nothing to tell"
        );
        assert!(!look.step(Some((40, 4))));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn told(watcher: &Watcher, folder: &std::path::Path) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if watcher.take().iter().any(|f| f == folder) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// Quickly from folder to folder: the last one is watched, whichever thread comes last.
    #[test]
    fn the_last_folder_is_watched() {
        let dir = tempfile::tempdir().unwrap();
        let folders: Vec<_> = (0..40).map(|n| dir.path().join(n.to_string())).collect();
        folders.iter().for_each(|f| std::fs::create_dir(f).unwrap());
        let mut watcher = Watcher::start(|| {}).unwrap();
        for folder in &folders {
            watcher.watch(vec![folder.clone()]);
        }
        let last = folders.last().unwrap();
        // A watch takes a moment, so another file is written until one is noticed.
        let end = Instant::now() + Duration::from_secs(10);
        let mut n = 0;
        while watcher.take().is_empty() {
            assert!(Instant::now() < end, "nobody watches it");
            std::fs::write(last.join(format!("{n}.jpg")), b"x").unwrap();
            n += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        watcher.take();
        std::fs::write(folders[3].join("a.jpg"), b"x").unwrap();
        std::fs::write(last.join("b.jpg"), b"x").unwrap();
        assert!(told(&watcher, last));
        assert!(watcher.take().is_empty(), "and none of those before");
        std::fs::rename(last.join("b.jpg"), last.join("c.jpg")).unwrap();
        assert!(told(&watcher, last), "another name");
        std::thread::sleep(Duration::from_millis(100));
        watcher.take();
        std::fs::remove_file(last.join("c.jpg")).unwrap();
        assert!(told(&watcher, last), "deleted");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// The system's word that a volume came or went reaches the app as its root, in order, and wakes it: as Windows sends
    /// it when a USB stick is put in or pulled out (here sent to the watch thread's window directly).
    #[test]
    fn a_drive_that_comes_and_goes_is_told() {
        let woke = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = woke.clone();
        let watcher = Watcher::start(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
        .expect("the watch thread");
        #[repr(C)]
        struct Volume {
            size: u32,
            device_type: u32,
            reserved: u32,
            unit_mask: u32,
            flags: u16,
        }
        let e = Volume {
            size: std::mem::size_of::<Volume>() as u32,
            device_type: 2, // DBT_DEVTYP_VOLUME
            reserved: 0,
            unit_mask: 1 << 4, // E:
            flags: 0,
        };
        let window =
            windows::Win32::Foundation::HWND(watcher.platform.window() as *mut core::ffi::c_void);
        for event in [0x8000usize, 0x8004] {
            // SAFETY: a message to our own window, with a structure that lives until it has been read.
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                    window,
                    windows::Win32::UI::WindowsAndMessaging::WM_DEVICECHANGE,
                    Some(windows::Win32::Foundation::WPARAM(event)),
                    Some(windows::Win32::Foundation::LPARAM(
                        &e as *const Volume as isize,
                    )),
                );
            }
        }
        let end = Instant::now() + Duration::from_secs(5);
        let mut told = Vec::new();
        while told.len() < 2 && Instant::now() < end {
            told.extend(watcher.take_drives());
            std::thread::sleep(Duration::from_millis(5));
        }
        let e_root = PathBuf::from("E:\\");
        assert_eq!(told, vec![(e_root.clone(), true), (e_root, false)]);
        assert!(
            woke.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "the app was woken"
        );
    }

    /// A file on screen written over in place, which its folder's own time doesn't show: told once the writing is over,
    /// within a few looks, and only for the file on screen.
    #[test]
    fn the_file_on_screen_written_over_in_place_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let shown = dir.path().join("a.jpg");
        let other = dir.path().join("b.jpg");
        std::fs::write(&shown, b"first").unwrap();
        std::fs::write(&other, b"first").unwrap();
        let mut watcher = Watcher::start(|| {}).expect("the watch thread");
        watcher.watch_file(Some(&shown));
        // Its first look is taken when the thread takes the file.
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(&other, b"second, longer").unwrap();
        std::fs::write(&shown, b"second, longer").unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let mut told = None;
        while told.is_none() && Instant::now() < end {
            told = watcher.take_file();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(told, Some(shown.clone()));
        std::thread::sleep(Duration::from_millis(3500));
        assert_eq!(watcher.take_file(), None, "once");
        watcher.watch_file(None);
        std::fs::write(&shown, b"third, longer still").unwrap();
        std::thread::sleep(Duration::from_millis(3500));
        assert_eq!(watcher.take_file(), None, "no longer on screen");
    }
}
