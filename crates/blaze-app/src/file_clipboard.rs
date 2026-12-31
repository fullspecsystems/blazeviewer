//! Files on the clipboard for Browse's Copy, Cut and Paste (task #360), as Explorer and the file managers have them.
//!
//! Windows: `CF_HDROP` with a "Preferred DropEffect" of Move for a cut and Copy otherwise. A paste of what Blaze put there
//! doesn't read the clipboard at all. Explorer's files are read through the shell, which knows a folder without asking the
//! drive, and a folder's path gets a separator at its end for the core; a plain list is taken as it's written (task #403).
//! After files that were cut have been pasted, the clipboard is emptied, as Explorer empties it.
//!
//! Linux: `text/uri-list` through arboard, which has no word for a cut. So on every system Blaze remembers what it put
//! there itself. Only Linux infers Cut from this list. Windows uses the current clipboard's preferred effect.
//!
//! Whether the clipboard still holds what Blaze put there: on Windows its sequence number says, which changes with every
//! write by anybody (another program can copy the very same files after Blaze, Armin). On Linux the paths say.
//!
//! The clipboard is an explicit command, outside the no-trace guarantee (see `clipboard.rs`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Tests run side by side, and what's below is there once.
#[cfg(all(test, windows))]
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// What Blaze itself last put on the clipboard: the files, a folder ending in a separator, and whether they were cut.
static OURS: Mutex<Option<(Vec<PathBuf>, bool)>> = Mutex::new(None);
/// The clipboard's sequence number right after Blaze put them there (Windows; `None` elsewhere).
static OURS_AT: Mutex<Option<u32>> = Mutex::new(None);

/// Without the separator at a folder's end, as Explorer and the file managers want a path. A drive's root keeps it.
pub fn without_separator(path: &Path) -> PathBuf {
    let s = path.as_os_str().to_string_lossy();
    match s.strip_suffix(['\\', '/']) {
        Some(rest) if !rest.is_empty() && !rest.ends_with(':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// The files as the clipboard lists them, compared with what Blaze put there: those, with their separators and whether
/// they were cut, when it's the same list; otherwise the list as it is, copied.
fn recognised(listed: Vec<PathBuf>, ours: Option<&(Vec<PathBuf>, bool)>) -> (Vec<PathBuf>, bool) {
    match ours {
        Some((files, cut))
            if files
                .iter()
                .map(|f| without_separator(f))
                .eq(listed.iter().map(|f| without_separator(f))) =>
        {
            (files.clone(), *cut)
        }
        _ => (listed, false),
    }
}

/// Put files on the clipboard, cut or copied.
pub fn put(files: &[PathBuf], cut: bool) -> Result<(), String> {
    platform::put(files, cut)?;
    *OURS.lock().unwrap_or_else(|e| e.into_inner()) = Some((files.to_vec(), cut));
    *OURS_AT.lock().unwrap_or_else(|e| e.into_inner()) = sequence();
    Ok(())
}

/// The clipboard's sequence number, which every write changes (Windows); `None` where there's none.
fn sequence() -> Option<u32> {
    #[cfg(test)]
    if let Some(n) = TEST_SEQUENCE.with(|s| s.get()) {
        return Some(n);
    }
    platform::sequence()
}

/// What of a list on the clipboard is still being asked which are folders: those of another drive or computer, which come
/// later, and the window doesn't wait for them (Windows; elsewhere there's nothing to ask).
#[cfg(windows)]
pub use crate::browse_native::drop::Asking as Later;
#[cfg(not(windows))]
#[derive(Default, Debug)]
pub struct Later {}
#[cfg(not(windows))]
impl Later {
    pub fn is_empty(&self) -> bool {
        true
    }
}

/// The files on the clipboard, a folder ending in a separator, whether they're to be moved, and whether they're what
/// Blaze put there itself (nobody has written to the clipboard since). And what's still being asked of a plain list.
/// `None`: no files.
pub fn take() -> Option<(Vec<PathBuf>, bool, bool, Later)> {
    // Nobody has written to the clipboard since Blaze put its files there, as its number says: they're those, as they were,
    // and the clipboard isn't read. Read, a plain list of files can have the shell ask each one's drive (#403).
    let then = *OURS_AT.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(then), Some(now)) = (then, sequence()) {
        let ours = OURS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some((files, cut)) = ours.filter(|_| then == now) {
            return Some((files, cut, true, Later::default()));
        }
    }
    #[cfg(test)]
    let (listed, moving, later) = match TEST_READ.with(|mock| mock.take()) {
        Some((files, moving)) => (files, moving, Later::default()),
        None => platform::take()?,
    };
    #[cfg(not(test))]
    let (listed, moving, later) = platform::take()?;
    let record = OURS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Where the clipboard says whether it's still ours, only then is it: the same paths from another program are its.
    let still = match (
        *OURS_AT.lock().unwrap_or_else(|e| e.into_inner()),
        sequence(),
    ) {
        (Some(then), Some(now)) => then == now,
        (None, Some(_)) => false,
        (_, None) => true,
    };
    // Ours: nobody has written since, and it's Blaze's own list. Then folders keep their mark, and a cut on Linux says so.
    let record = record.filter(|_| still);
    let (files, ours_cut) = recognised(listed.clone(), record.as_ref());
    let ours = record.as_ref().is_some_and(|(mine, _)| {
        mine.iter()
            .map(|p| without_separator(p))
            .eq(listed.iter().map(|p| without_separator(p)))
    });
    // A later Copy in Explorer can have the exact same paths as an earlier Cut here.
    Some((files, moving || (!cfg!(windows) && ours_cut), ours, later))
}

/// Files that were cut have been pasted: the clipboard is emptied, so that a second paste doesn't move them again.
pub fn pasted_cut() {
    *OURS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    platform::empty();
}

#[cfg(windows)]
mod platform {
    use std::path::PathBuf;
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Ole::{
        OleGetClipboard, ReleaseStgMedium, CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE,
    };

    fn preferred_effect() -> u32 {
        // SAFETY: a format registered by name; the same number every time.
        unsafe { RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) }
    }

    /// Memory for the clipboard with these bytes in it. The clipboard owns it once SetClipboardData takes it.
    unsafe fn global(bytes: &[u8]) -> Option<windows::Win32::Foundation::HGLOBAL> {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let to = GlobalLock(memory) as *mut u8;
        if to.is_null() {
            let _ = GlobalFree(Some(memory));
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
        let _ = GlobalUnlock(memory);
        Some(memory)
    }

    pub fn put(files: &[PathBuf], cut: bool) -> Result<(), String> {
        let plain: Vec<PathBuf> = files.iter().map(|f| super::without_separator(f)).collect();
        let drop = crate::browse_native::drag::drop_files(&plain);
        let effect = if cut {
            DROPEFFECT_MOVE.0
        } else {
            DROPEFFECT_COPY.0
        };
        // SAFETY: the clipboard opened, filled with memory it owns from then on, and closed; what it didn't take is freed.
        unsafe {
            OpenClipboard(None).map_err(|e| e.to_string())?;
            let _ = EmptyClipboard();
            let mut ok = true;
            for (format, bytes) in [
                (u32::from(CF_HDROP.0), drop),
                (preferred_effect(), effect.to_le_bytes().to_vec()),
            ] {
                match global(&bytes) {
                    Some(memory) => {
                        if SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
                            let _ = GlobalFree(Some(memory));
                            ok = false;
                        }
                    }
                    None => ok = false,
                }
            }
            let _ = CloseClipboard();
            if ok {
                Ok(())
            } else {
                Err("The files couldn't be put on the clipboard.".into())
            }
        }
    }

    /// Whether the data says the files are to be moved: its Preferred DropEffect.
    unsafe fn moving(data: &IDataObject) -> bool {
        let format = FORMATETC {
            cfFormat: preferred_effect() as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let Ok(mut medium) = data.GetData(&format) else {
            return false;
        };
        let memory = medium.u.hGlobal;
        let mut effect = 0u32;
        if GlobalSize(memory) >= 4 {
            let from = GlobalLock(memory) as *const u8;
            if !from.is_null() {
                let mut b = [0u8; 4];
                std::ptr::copy_nonoverlapping(from, b.as_mut_ptr(), 4);
                effect = u32::from_le_bytes(b);
                let _ = GlobalUnlock(memory);
            }
        }
        ReleaseStgMedium(&mut medium);
        effect == DROPEFFECT_MOVE.0
    }

    /// The clipboard's sequence number, which every write by anybody changes.
    pub fn sequence() -> Option<u32> {
        // SAFETY: a plain query.
        Some(unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() })
    }

    pub fn take() -> Option<(Vec<PathBuf>, bool, super::Later)> {
        // SAFETY: the clipboard's data object, asked for its files and its effect, and let go.
        unsafe {
            let data = OleGetClipboard().ok()?;
            let (files, later) = crate::browse_native::drop::files_of(&data);
            if files.is_empty() && later.is_empty() {
                return None;
            }
            Some((files, moving(&data), later))
        }
    }

    pub fn empty() {
        // SAFETY: the clipboard opened, emptied and closed.
        unsafe {
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::PathBuf;

    pub fn put(files: &[PathBuf], _cut: bool) -> Result<(), String> {
        let plain: Vec<PathBuf> = files.iter().map(|f| super::without_separator(f)).collect();
        let mut board = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        board.set().file_list(&plain).map_err(|e| e.to_string())
    }

    /// No number to tell writes apart: the paths say whether it's what Blaze put there.
    pub fn sequence() -> Option<u32> {
        None
    }

    /// A list from elsewhere has no word for a cut, and folders are known only when Blaze put them there.
    pub fn take() -> Option<(Vec<PathBuf>, bool, super::Later)> {
        let mut board = arboard::Clipboard::new().ok()?;
        let files = board.get().file_list().ok()?;
        (!files.is_empty()).then(|| (files, false, super::Later::default()))
    }

    pub fn empty() {
        if let Ok(mut board) = arboard::Clipboard::new() {
            let _ = board.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_loses_its_separator_for_the_clipboard_but_a_drive_keeps_it() {
        assert_eq!(
            without_separator(Path::new("/photos/trip/")),
            PathBuf::from("/photos/trip")
        );
        assert_eq!(
            without_separator(Path::new(r"C:\photos\trip\")),
            PathBuf::from(r"C:\photos\trip")
        );
        assert_eq!(
            without_separator(Path::new(r"C:\photos\a.jpg")),
            PathBuf::from(r"C:\photos\a.jpg")
        );
        assert_eq!(without_separator(Path::new(r"C:\")), PathBuf::from(r"C:\"));
        assert_eq!(without_separator(Path::new("/")), PathBuf::from("/"));
    }

    #[test]
    fn what_blaze_cut_comes_back_as_it_was_and_to_be_moved() {
        let ours = (
            vec![PathBuf::from("/p/a.jpg"), PathBuf::from("/p/trip/")],
            true,
        );
        let listed = vec![PathBuf::from("/p/a.jpg"), PathBuf::from("/p/trip")];
        assert_eq!(recognised(listed, Some(&ours)), (ours.0.clone(), true));
    }

    #[test]
    fn another_list_is_taken_as_it_is_and_copied() {
        let ours = (vec![PathBuf::from("/p/a.jpg")], true);
        let listed = vec![PathBuf::from("/q/b.jpg")];
        assert_eq!(
            recognised(listed.clone(), Some(&ours)),
            (listed.clone(), false)
        );
        assert_eq!(recognised(listed.clone(), None), (listed, false));
    }
}

#[cfg(test)]
thread_local! {
    static TEST_READ: std::cell::Cell<Option<(Vec<PathBuf>, bool)>> = const { std::cell::Cell::new(None) };
    static TEST_SEQUENCE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

#[test]
#[cfg(windows)]
fn a_later_copy_of_the_same_files_is_not_an_earlier_cut() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let paths = vec![PathBuf::from(r"C:\fixture\file.jpg")];
    *OURS.lock().unwrap() = Some((paths.clone(), true));
    *OURS_AT.lock().unwrap() = Some(7);
    TEST_SEQUENCE.with(|s| s.set(Some(8)));
    TEST_READ.with(|mock| mock.set(Some((paths.clone(), false))));
    let actual = take().map(|(files, cut, ours, _)| (files, cut, ours));
    *OURS.lock().unwrap() = None;
    *OURS_AT.lock().unwrap() = None;
    TEST_SEQUENCE.with(|s| s.set(None));
    assert_eq!(actual, Some((paths, false, false)));
}

/// While the clipboard is still what Blaze put there, it isn't read at all: its own record says what's on it (#403).
#[test]
#[cfg(windows)]
fn blazes_own_files_are_known_without_reading_the_clipboard() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ours = vec![
        PathBuf::from(r"\\192.0.2.1\nobody\a.jpg"),
        PathBuf::from(r"C:\p\trip\"),
    ];
    *OURS.lock().unwrap() = Some((ours.clone(), true));
    *OURS_AT.lock().unwrap() = Some(5);
    TEST_SEQUENCE.with(|s| s.set(Some(5)));
    // What a read would find. It isn't read.
    let read = vec![PathBuf::from(r"C:\elsewhere\b.jpg")];
    TEST_READ.with(|mock| mock.set(Some((read, false))));
    let actual = take().map(|(files, cut, ours, _)| (files, cut, ours));
    let unread = TEST_READ.with(|mock| mock.take()).is_some();
    *OURS.lock().unwrap() = None;
    *OURS_AT.lock().unwrap() = None;
    TEST_SEQUENCE.with(|s| s.set(None));
    assert_eq!(actual, Some((ours, true, true)));
    assert!(unread, "the clipboard was read");
}

/// What Blaze put there is its own while nobody has written to the clipboard since; the very same files copied by another
/// program after that are the other program's (Armin), and a folder keeps its mark only while they're ours.
#[test]
#[cfg(windows)]
fn the_clipboard_is_blazes_only_while_nobody_has_written_to_it() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let ours = vec![PathBuf::from(r"C:\p\a.jpg"), PathBuf::from(r"C:\p\trip\")];
    let listed = vec![PathBuf::from(r"C:\p\a.jpg"), PathBuf::from(r"C:\p\trip")];
    *OURS.lock().unwrap() = Some((ours.clone(), false));
    *OURS_AT.lock().unwrap() = Some(41);
    TEST_SEQUENCE.with(|s| s.set(Some(41)));
    TEST_READ.with(|mock| mock.set(Some((listed.clone(), false))));
    assert_eq!(
        take().map(|(files, cut, ours, _)| (files, cut, ours)),
        Some((ours.clone(), false, true)),
        "nobody wrote since"
    );
    TEST_SEQUENCE.with(|s| s.set(Some(42)));
    TEST_READ.with(|mock| mock.set(Some((listed.clone(), true))));
    assert_eq!(
        take().map(|(files, cut, ours, _)| (files, cut, ours)),
        Some((listed, true, false)),
        "another program cut the same files"
    );
    *OURS.lock().unwrap() = None;
    *OURS_AT.lock().unwrap() = None;
    TEST_SEQUENCE.with(|s| s.set(None));
}
