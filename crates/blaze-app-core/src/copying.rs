//! Copying a large file so that somebody can see how far it is, and stop it (the owner, 2026-12-29). Only the bytes are copied here. Whoever asks for it has
//! the careful part: a temporary name, a look at the size, and never another file's name ([`crate::quick_sort`], [`crate::folder_work`]).
//!
//! The systems' own calls do the work, because they know best: a copy on the same drive costs nothing with APFS, a file server copies by itself for Windows,
//! and whatever belongs to a file goes along.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Why a file is still where it was: somebody has stopped the command.
pub(crate) const STOPPED: &str = "Stopped.";

/// Instead of a size: all files of a folder are counted together, and nobody knows how many there are.
const FOLDER: u64 = u64::MAX;

/// Below that nobody wonders how far it is.
const LARGE: u64 = 16 << 20;

/// What the thread that works through the files is at.
#[derive(Default)]
pub(crate) struct Meter {
    /// Of the command's current file, or of the folder's files so far.
    bytes: AtomicU64,
    /// How large that file is. 0: nobody knows, as with a folder.
    of: AtomicU64,
    stop: AtomicBool,
    commands: Mutex<Commands>,
}

/// What somebody can stop: a command for many files, or one file that was sent somewhere with a Quick Sort key, by its place in Undo.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Command {
    Batch(u64),
    Alone(u64),
}

#[derive(Default)]
struct Commands {
    now: Option<Command>,
    stopped: HashSet<Command>,
}

thread_local! {
    static METER: RefCell<Option<Arc<Meter>>> = const { RefCell::new(None) };
}

impl Meter {
    /// This thread's copying is counted here from now on.
    pub fn of_this_thread(self: &Arc<Self>) {
        METER.set(Some(self.clone()));
    }

    /// The next file of a command, or one of no command. `false`: that one was stopped, so it stays where it is.
    pub fn begin(&self, command: Option<Command>) -> bool {
        let mut commands = self.commands.lock().unwrap();
        commands.now = command;
        let stopped = command.is_some_and(|c| commands.stopped.contains(&c));
        self.stop.store(stopped, Relaxed);
        self.bytes.store(0, Relaxed);
        self.of.store(0, Relaxed);
        !stopped
    }

    /// No more of this command, and nothing more of the file it's at.
    pub fn stop(&self, command: Command) {
        let mut commands = self.commands.lock().unwrap();
        commands.stopped.insert(command);
        if commands.now == Some(command) {
            self.stop.store(true, Relaxed);
        }
    }

    /// Blaze is about to end, whatever this is. A copy that's stopped takes its half file away, and one that's cut off leaves it there.
    pub fn stop_now(&self) {
        let _commands = self.commands.lock().unwrap();
        self.stop.store(true, Relaxed);
    }

    /// The command whose large file is being copied, how many bytes of it are there, and how many it has.
    pub fn large_file(&self) -> Option<(Command, u64, u64)> {
        let now = self.commands.lock().unwrap().now?;
        let of = Some(self.of.load(Relaxed)).filter(|of| (LARGE..FOLDER).contains(of))?;
        Some((now, self.bytes.load(Relaxed), of))
    }

    /// How many bytes, and of how many if that's known. `None` while there's nothing large.
    pub fn how_far(&self) -> Option<(u64, Option<u64>)> {
        let (bytes, of) = (self.bytes.load(Relaxed), self.of.load(Relaxed));
        let known = Some(of).filter(|of| (1..FOLDER).contains(of));
        (bytes > 0).then_some((bytes, known))
    }
}

/// Halves that couldn't be taken away, because their drive had gone. Only ever names that Blaze has made up itself.
static HALVES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Take away what's there of a copy that didn't come to its end: a file, or a folder with what's in it.
pub(crate) fn take_away(half: &Path) {
    if !taken_away(half) {
        HALVES.lock().unwrap().push(half.to_path_buf());
    }
}

/// Those that stayed, now that their drive may be there again. Before the next command, on the thread that copies.
pub(crate) fn take_halves_away() {
    let halves = std::mem::take(&mut *HALVES.lock().unwrap());
    halves.iter().for_each(|half| take_away(half));
}

fn taken_away(half: &Path) -> bool {
    let remove = || match std::fs::symlink_metadata(half) {
        Ok(it) if it.is_dir() => std::fs::remove_dir_all(half),
        Ok(_) => std::fs::remove_file(half),
        Err(e) => Err(e),
    };
    let done = remove().or_else(|_| {
        // A copy of a file that's locked in Finder is locked, too, and nobody can remove it like that.
        unlock_all(half);
        remove()
    });
    // It was never made, if at least its folder is there.
    done.is_ok() || !half.exists() && half.parent().is_some_and(Path::is_dir)
}

/// Finder's Locked on a file, or a folder: nobody can rename or remove it. Takes it off and says what there was, for [`lock_again`]. Only ever for copies that Blaze is making.
#[cfg(target_os = "macos")]
pub(crate) fn unlock(path: &Path) -> Option<u32> {
    use std::os::macos::fs::MetadataExt;
    let about = std::fs::symlink_metadata(path).ok()?;
    let flags = about.st_flags();
    let locked = flags & LOCKED != 0 && !about.is_symlink();
    (locked && set_flags(path, flags & !LOCKED)).then_some(flags)
}

#[cfg(target_os = "macos")]
const LOCKED: u32 = libc::UF_IMMUTABLE | libc::UF_APPEND;

#[cfg(target_os = "macos")]
fn set_flags(path: &Path, flags: u32) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a path that ends with a nul.
    unsafe { libc::chflags(path.as_ptr(), flags) == 0 }
}

#[cfg(target_os = "macos")]
pub(crate) fn lock_again(path: &Path, flags: Option<u32>) {
    if let Some(flags) = flags {
        set_flags(path, flags);
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn unlock(_: &Path) -> Option<u32> {
    None
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn lock_again(_: &Path, _: Option<u32>) {}

fn unlock_all(half: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    unlock(half);
    let is_folder = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if is_folder(half) {
        let inside = std::fs::read_dir(half).into_iter().flatten().flatten();
        inside.for_each(|e| unlock_all(&e.path()));
    }
}

/// The day a file was made goes along on the Mac, as with Finder. It's the only date that some scans have, and after a move to another drive nobody has the first one any more. A failure only
/// costs the date.
pub(crate) fn made_when(original: &std::fs::Metadata, copy: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::FileTimesExt;
        let file = std::fs::File::open(copy);
        if let (Ok(made), Ok(file)) = (original.created(), file) {
            let _ = file.set_times(std::fs::FileTimes::new().set_created(made));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (original, copy);
}

/// What a Mac keeps about a folder besides its files: Finder's tags and icon, whether it's hidden, and the day it was made.
pub(crate) fn like_the_folder(from: &Path, to: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        use std::os::unix::ffi::OsStrExt;
        let text = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        if let (Ok(a), Ok(b)) = (text(from), text(to)) {
            let what = libc::COPYFILE_XATTR | libc::COPYFILE_ACL;
            // SAFETY: two paths that end with a nul, and no state.
            unsafe { libc::copyfile(a.as_ptr(), b.as_ptr(), std::ptr::null_mut(), what) };
        }
        if let Ok(about) = std::fs::symlink_metadata(from) {
            if about.st_flags() & libc::UF_HIDDEN != 0 {
                set_flags(to, libc::UF_HIDDEN);
            }
            made_when(&about, to);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (from, to);
}

/// Whether what this thread is at has been stopped.
pub(crate) fn is_stopped() -> bool {
    METER.with_borrow(|m| m.as_ref().is_some_and(|m| m.stop.load(Relaxed)))
}

/// A folder is copied: its files are counted together.
pub(crate) fn a_folder() {
    METER.with_borrow(|m| {
        if let Some(m) = m {
            m.of.store(FOLDER, Relaxed);
        }
    });
}

/// Copy a file with everything that belongs to it, as [`std::fs::copy`] does. Stopped, it's an error that says so, and part of it may be at `to`.
pub(crate) fn copy(from: &Path, to: &Path) -> io::Result<u64> {
    let meter = METER.with_borrow(Clone::clone);
    let size = std::fs::metadata(from)?.len();
    let Some(meter) = meter else {
        return std::fs::copy(from, to);
    };
    let before = meter.bytes.load(Relaxed);
    let folder = meter.of.load(Relaxed) == FOLDER;
    if !folder {
        meter.of.store(size, Relaxed);
    }
    if size < LARGE {
        let done = std::fs::copy(from, to)?;
        meter.bytes.store(before + done, Relaxed);
        return Ok(done);
    }
    let on = |done: u64| {
        meter.bytes.store(before + done, Relaxed);
        #[cfg(test)]
        if done > 0 {
            tests::wait_on_a_slow_drive(from, &meter); // Windows also calls before the first byte
        }
        !meter.stop.load(Relaxed)
    };
    #[cfg(all(test, target_os = "macos"))]
    if tests::is_slow(from) {
        return system::by_bytes(from, to, &on).map(|()| size); // a clone is there at once
    }
    system::copy(from, to, size, &on)?;
    meter.bytes.store(before + size, Relaxed);
    Ok(std::fs::metadata(to)?.len())
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, STOPPED)
}

/// Calls `on` with the bytes there are, every now and then, and stops when it says no.
#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;

    // copyfile.h
    const STATE_STATUS_CB: u32 = 6;
    const STATE_STATUS_CTX: u32 = 7;
    const STATE_COPIED: u32 = 8;
    const COPY_DATA: c_int = 4;
    const ERR: c_int = 3;
    const PROGRESS: c_int = 4;
    const CONTINUE: c_int = 0;
    const QUIT: c_int = 2;

    type On<'a> = &'a dyn Fn(u64) -> bool;

    struct Copy<'a> {
        on: On<'a>,
        /// Why it couldn't go on. The system forgets that when it's told to quit.
        failed: Option<io::Error>,
    }

    unsafe extern "C" fn each(
        what: c_int,
        stage: c_int,
        state: libc::copyfile_state_t,
        _: *const c_char,
        _: *const c_char,
        copy: *mut c_void,
    ) -> c_int {
        let why = io::Error::last_os_error(); // before anything else can change it
                                              // SAFETY: it's the one below, which outlives the copy, and nobody else has it meanwhile.
        let copy = unsafe { &mut *copy.cast::<Copy>() };
        // The disk is full, or its drive has gone. To go on would be to try the same again, for ever, and nobody could stop it (torn away for a test,
        // 2026-12-30).
        if what == COPY_DATA && stage == ERR {
            copy.failed = Some(why);
            return QUIT;
        }
        if what != COPY_DATA || stage != PROGRESS {
            return CONTINUE;
        }
        let mut done: libc::off_t = 0;
        // SAFETY: the state is the one of this copy, and that's where it keeps the number.
        unsafe { libc::copyfile_state_get(state, STATE_COPIED, (&raw mut done).cast()) };
        let go_on = (copy.on)(done as u64);
        if go_on {
            CONTINUE
        } else {
            QUIT
        }
    }

    pub fn copy(from: &Path, to: &Path, _: u64, on: On) -> io::Result<()> {
        let (a, b) = (text(from)?, text(to)?);
        // On the same drive it's there at once and takes no room.
        // SAFETY: two paths that end with a nul.
        match unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), 0) } {
            0 => Ok(()),
            _ => by_bytes(from, to, on),
        }
    }

    fn text(path: &Path) -> io::Result<CString> {
        CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
    }

    /// TEST ONLY: what's answered when a write has failed with this number, and the reason that's kept.
    #[cfg(test)]
    pub fn told(errno: c_int) -> (c_int, Option<io::Error>) {
        let on = |_: u64| true;
        let mut copy = Copy {
            on: &on,
            failed: None,
        };
        let copy_at = (&raw mut copy).cast();
        let (state, none) = (std::ptr::null_mut(), std::ptr::null());
        // SAFETY: errno is this thread's own. On an error nothing is looked at but the copy.
        let said = unsafe {
            *libc::__error() = errno;
            each(COPY_DATA, ERR, state, none, none, copy_at)
        };
        (said, copy.failed)
    }

    pub fn by_bytes(from: &Path, to: &Path, on: On) -> io::Result<()> {
        let (from, to) = (text(from)?, text(to)?);
        let mut copy = Copy { on, failed: None };
        // SAFETY: two paths that end with a nul, and a state that's given back at the end.
        unsafe {
            let state = libc::copyfile_state_alloc();
            if state.is_null() {
                return Err(io::Error::last_os_error());
            }
            libc::copyfile_state_set(state, STATE_STATUS_CB, each as *const c_void);
            libc::copyfile_state_set(state, STATE_STATUS_CTX, (&raw mut copy).cast());
            let all = libc::COPYFILE_METADATA | libc::COPYFILE_DATA | libc::COPYFILE_EXCL;
            let done = libc::copyfile(from.as_ptr(), to.as_ptr(), state, all);
            let why = io::Error::last_os_error();
            libc::copyfile_state_free(state);
            if let Some(why) = copy.failed {
                return Err(why);
            }
            match (done, why.raw_os_error()) {
                (0, _) => Ok(()),
                (_, Some(libc::ECANCELED)) => Err(stopped()),
                _ => Err(why),
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_REQUEST_ABORTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CopyFileExW, COPYFILE_FLAGS, COPYPROGRESSROUTINE_PROGRESS,
        LPPROGRESS_ROUTINE_CALLBACK_REASON,
    };

    type On<'a> = &'a dyn Fn(u64) -> bool;
    const CONTINUE: COPYPROGRESSROUTINE_PROGRESS = COPYPROGRESSROUTINE_PROGRESS(0);
    const CANCEL: COPYPROGRESSROUTINE_PROGRESS = COPYPROGRESSROUTINE_PROGRESS(1);

    #[allow(clippy::too_many_arguments)]
    unsafe extern "system" fn each(
        _: i64,
        done: i64,
        _: i64,
        _: i64,
        _: u32,
        _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
        _: HANDLE,
        _: HANDLE,
        on: *const c_void,
    ) -> COPYPROGRESSROUTINE_PROGRESS {
        // SAFETY: it's the one below, which outlives the copy.
        match unsafe { (*on.cast::<On>())(done as u64) } {
            true => CONTINUE,
            false => CANCEL,
        }
    }

    pub fn copy(from: &Path, to: &Path, _: u64, on: On) -> io::Result<()> {
        // More than 260 letters need this form, in which only a whole path is allowed.
        let text = |p: &Path| -> io::Result<Vec<u16>> {
            let whole = std::path::absolute(p)?;
            let plain = whole.to_string_lossy().into_owned();
            let long = match plain.strip_prefix(r"\\") {
                _ if plain.starts_with(r"\\?\") || plain.len() < 240 => whole.into_os_string(),
                Some(share) => format!(r"\\?\UNC\{share}").into(),
                None => format!(r"\\?\{plain}").into(),
            };
            Ok(long.encode_wide().chain([0]).collect())
        };
        let (from, to) = (text(from)?, text(to)?);
        // SAFETY: two paths that end with a nul, and `on` lives until the call is over.
        let done = unsafe {
            CopyFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                Some(each),
                Some((&raw const on).cast()),
                None,
                COPYFILE_FLAGS(0),
            )
        };
        done.map_err(|e| match e.code() == ERROR_REQUEST_ABORTED.to_hresult() {
            true => stopped(),
            false => io::Error::from_raw_os_error(e.code().0 & 0xffff),
        })
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::*;
    use std::io::Read;

    /// In pieces, each of them by the system itself.
    pub fn copy(from: &Path, to: &Path, size: u64, on: &dyn Fn(u64) -> bool) -> io::Result<()> {
        let from = std::fs::File::open(from)?;
        let mut new = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(to)?;
        let mut done = 0;
        loop {
            let piece = io::copy(&mut (&from).take(super::LARGE), &mut new)?;
            done += piece;
            if piece == 0 {
                break;
            }
            if !on(done.min(size)) {
                return Err(stopped());
            }
        }
        new.set_permissions(from.metadata()?.permissions())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test's file with this in its name is on a drive so slow that it never gets there, until somebody stops it.
    pub fn is_slow(from: &Path) -> bool {
        from.to_string_lossy().contains(".slow.")
    }

    pub fn wait_on_a_slow_drive(from: &Path, meter: &Meter) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while is_slow(from) && !meter.stop.load(Relaxed) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn large(name: &std::path::Path) -> Vec<u8> {
        let bytes: Vec<u8> = (0..LARGE * 3 + 77).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(name, &bytes).unwrap();
        bytes
    }

    /// Every byte arrives, by the system's own way and in pieces, and it says how far it is.
    #[test]
    fn a_large_file_arrives_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("film.mkv"), dir.path().join("copy.mkv"));
        let bytes = large(&from);
        let meter = Arc::<Meter>::default();
        meter.of_this_thread();
        assert!(meter.begin(Some(Command::Batch(7))) && meter.how_far().is_none());
        assert_eq!(copy(&from, &to).unwrap(), bytes.len() as u64);
        assert!(std::fs::read(&to).unwrap() == bytes);
        let all = bytes.len() as u64;
        assert_eq!(meter.how_far(), Some((all, Some(all))));
        // The files of a folder are counted together.
        meter.begin(Some(Command::Batch(8)));
        a_folder();
        for name in ["one", "two"] {
            copy(&from, &dir.path().join(name)).unwrap();
        }
        assert_eq!(meter.how_far(), Some((all * 2, None)));
        METER.set(None);
    }

    /// The disk is full, or its drive has gone: that ends it, with the reason. It went on trying for ever, and nobody could stop it.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_error_ends_it_and_keeps_its_reason() {
        let (said, why) = system::told(28); // ENOSPC
        assert_eq!((said, why.unwrap().kind()), (2, io::ErrorKind::StorageFull));
        // COPYFILE_QUIT
    }

    /// Not a clone: the bytes really go over, and somebody stops it on the way.
    #[test]
    fn it_can_be_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("film.mkv"), dir.path().join("copy.mkv"));
        large(&from);
        let meter = Arc::<Meter>::default();
        meter.of_this_thread();
        meter.begin(Some(Command::Batch(7)));
        meter.stop(Command::Alone(7));
        assert!(!is_stopped(), "the same number, but another command");
        meter.stop(Command::Batch(7));
        assert!(is_stopped());
        assert!(
            !meter.begin(Some(Command::Batch(7))),
            "none of its files begins any more"
        );
        assert!(
            meter.begin(Some(Command::Batch(9))) && !is_stopped(),
            "another command goes on"
        );
        METER.set(None);
        let size = LARGE * 3 + 77;
        // The third time it's asked, it says no.
        let asked = std::cell::Cell::new(0);
        let on = |done: u64| {
            assert!(done <= size);
            asked.set(asked.get() + 1);
            asked.get() < 3
        };
        #[cfg(target_os = "macos")] // or it would be a clone, which is there at once
        let why = system::by_bytes(&from, &to, &on);
        #[cfg(not(target_os = "macos"))]
        let why = system::copy(&from, &to, size, &on);
        assert_eq!(why.unwrap_err().to_string(), STOPPED);
        assert_eq!(asked.get(), 3);
        // Windows takes it away by itself. Elsewhere whoever asked for the copy does.
        assert!(std::fs::metadata(&to).map_or(0, |m| m.len()) < size);
        let _ = std::fs::remove_file(&to);
        #[cfg(target_os = "macos")]
        {
            system::by_bytes(&from, &to, &|_| true).unwrap();
            assert!(std::fs::read(&to).unwrap() == std::fs::read(&from).unwrap());
        }
    }
}
