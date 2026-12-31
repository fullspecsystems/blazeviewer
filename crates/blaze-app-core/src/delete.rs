//! Delete the current photo (tasks.json #28): `Del` → Recycle Bin (recoverable, no
//! prompt), `Shift+Del` → permanent **with a confirmation**. This is the first op
//! that *removes* a user's file — like Save Rotation it only ever runs on an explicit
//! command, never as a byproduct of viewing (the "modify only on explicit command"
//! boundary in CLAUDE.md).
//!
//! The pure playlist-cursor math (`cursor_after_removal`) moved to `blaze_app_core::engine`
//! (NS0 5.5 / Phase B) with `flush_pending_delete`; the file deletion ([`recycle`] /
//! [`delete_permanently`]) is the I/O shell that stays here. The permanent-delete confirmation
//! is a themed egui dialog (`dialog::DialogKind::Confirm`), and the playlist rebuild + advance
//! live in `AppCore` now.
//!
//! **Recycle-Bin awareness (task #86).** A drive can be configured to *bypass* the Recycle
//! Bin (Recycle Bin Properties → "Don't move files to the Recycle Bin"). On such a volume a
//! "recycle" silently permanently deletes — the shell honors the per-volume policy — with no
//! undo and (via the `trash` crate's `FOF_NO_UI`) no warning. Two seams close that hole:
//! [`will_recycle`] predicts it *before* the delete (so `Del` can route to the permanent-delete
//! confirmation), and [`recycle`] reports the actual outcome *after* (so the toast icon is honest
//! and an undo entry is only recorded when the file is genuinely restorable).
//!
//! **In-app Undo ([`restore`]) is now cross-platform.** On Windows/Linux the `trash` crate's
//! `os_limited` module lists the bin and restores from it. macOS has no such listing API, so we
//! delete through `NSFileManager trashItemAtURL:resultingItemURL:` ourselves (see [`macos`]),
//! keep the file's resulting location in the Trash, and Undo just moves it back — the Trash lives
//! on the deleted file's own volume, so the restore is a same-volume rename.

use std::path::Path;
#[cfg(any(not(target_os = "macos"), test))]
#[cfg(any(not(windows), test))]
use std::path::PathBuf;

/// Why nothing in a photo library is deleted, moved or changed (task #256). US English.
pub const IN_PHOTO_LIBRARY: &str = "Blaze doesn't change files in an Apple photo library";

/// A host's own tests leave the real Trash alone. The Mac's Swift tests load this library as it ships, so `cfg!(test)`
/// doesn't hold in it, and a test that went wrong put a made-up picture into the Trash of whoever ran it (2026-12-29).
static LEAVE_THE_TRASH_ALONE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
const LEFT_ALONE: &str = "tests leave the real Trash alone";

/// From now on nothing in this process goes to the Trash, as if no drive had one. There's no way back.
pub fn leave_the_trash_alone() {
    LEAVE_THE_TRASH_ALONE.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn trash_is_left_alone() -> Result<(), String> {
    match LEAVE_THE_TRASH_ALONE.load(std::sync::atomic::Ordering::Relaxed) {
        true => Err(LEFT_ALONE.into()),
        false => Ok(()),
    }
}

/// The last check before a file is changed or leaves its folder, however it was asked for.
pub(crate) fn not_in_a_photo_library(path: &Path) -> Result<(), String> {
    match in_a_photo_library(path) {
        true => Err(IN_PHOTO_LIBRARY.into()),
        false => Ok(()),
    }
}

/// Whether `path` is a photo library or something in one, also by way of a link to a folder in it. Asks
/// the disk, so not on every frame.
pub(crate) fn in_a_photo_library(path: &Path) -> bool {
    let in_one = |p: &Path| blaze_source::photo_library_of(p).is_some();
    // The closest folder that's there: a new one may be on its way.
    let folder = || path.ancestors().skip(1).find_map(|p| p.canonicalize().ok());
    in_one(path) || folder().is_some_and(|p| in_one(&p))
}

/// Permanently delete `path` (irreversible). Reached only after the egui confirm
/// dialog answers Yes, mirroring Explorer's `Shift+Del`.
pub fn delete_permanently(path: &Path) -> Result<(), String> {
    not_in_a_photo_library(path)?;
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// The system doesn't permit it, although this person may take files out of the folder. Then it's the Trash that can't be made or written there, as on some shares, and that's the same as none.
/// Nobody knows for sure, so it's a reason to ask, and not more.
#[cfg(unix)]
fn not_permitted(path: &Path, why: String) -> NotTrashed {
    use std::os::unix::ffi::OsStrExt;
    let folder = path.parent().map(|f| f.as_os_str().as_bytes());
    let folder = folder.and_then(|f| std::ffi::CString::new(f).ok());
    // SAFETY: a path that ends with a nul.
    let may = folder.is_some_and(|f| unsafe { libc::access(f.as_ptr(), libc::W_OK) == 0 });
    match may {
        true => NotTrashed::Stopped(why),
        false => NotTrashed::Failed(why),
    }
}

/// Whether sending `path` to the Recycle Bin will actually *recycle* it (recoverable) rather
/// than silently permanently delete it. `false` only when we can positively determine the
/// path's volume bypasses the bin; **any uncertainty returns `true`** (the caller then does the
/// normal recoverable delete, and [`recycle`] catches a mispredict after the fact) so a normal
/// drive never gets a spurious permanent-delete confirmation.
///
/// Windows-only signal today (the per-volume `NukeOnDelete` policy). On macOS/Linux the Trash is
/// always used and there is no silent-nuke volume policy — a Trash that can't be written *fails
/// loudly* rather than deleting — so this is `true`, and the failure is handled by routing to the
/// permanent-delete confirmation instead (see `AppCore::do_delete`).
#[cfg(windows)]
pub fn will_recycle(path: &Path) -> bool {
    if cfg!(test) && test_nobin(path) {
        return false;
    }
    win::will_recycle(path).unwrap_or(true)
}

/// Non-Windows: the Trash is always used, so a recycle always recycles (a failure is a loud
/// error, never a silent permanent delete — see the Windows doc above).
#[cfg(not(windows))]
pub fn will_recycle(path: &Path) -> bool {
    !(cfg!(test) && test_nobin(path))
}

/// In tests, a file with "nobin" in its path is on a drive that deletes for good, and Blaze
/// knows it beforehand (Windows' per-volume setting). "stuck" (`test_trash`) is found out after.
fn test_nobin(path: &Path) -> bool {
    path.to_string_lossy().contains("nobin")
}

/// The pure Recycle-Bin decision given the two registry signals: the group-policy
/// `NoRecycleFiles` (`policy_nuke`) and the path's per-volume `NukeOnDelete` (`volume_nuke`),
/// each `Some(true|false)` when read or `None` when absent. Recycles unless a signal explicitly
/// forces permanent deletion — an absent per-volume value means "use the default", which is to
/// recycle. Split out so it's unit-testable without touching the registry.
#[cfg(windows)]
pub(crate) fn recycle_decision(policy_nuke: Option<bool>, volume_nuke: Option<bool>) -> bool {
    if policy_nuke == Some(true) {
        return false;
    }
    !matches!(volume_nuke, Some(true))
}

/// The outcome of a recoverable ([`recycle`]) delete.
pub enum RecycleOutcome {
    /// The file is in the bin and can be restored (Edit ▸ Undo) via [`restore`].
    Recycled(RestoreHandle),
    /// It's in the Trash, and the system doesn't say where, so Blaze can't bring it back. (Linux)
    Unfound,
    /// The file is *not* in the bin — a bypass-the-bin volume permanently deleted it. No undo;
    /// the caller shows the permanent-delete icon rather than the misleading recycle one.
    /// (Windows/Linux only — macOS never silently nukes, so its [`recycle`] never returns this.)
    Permanent,
}

/// Why a file didn't go to the Trash. It's still there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotTrashed {
    /// Its drive has none, or it's turned off for it.
    NoBin(String),
    /// It was stopped, on a kind of drive that mostly has none. That may be why, and nobody knows. **Never a reason to delete it for good**, only to ask somebody.
    Stopped(String),
    /// There may be one. The attempt was stopped, another program has the file open, or whatever else the system says. **Never a reason to delete it for good.**
    Failed(String),
}

impl NotTrashed {
    pub fn why(self) -> String {
        let (NotTrashed::NoBin(why) | NotTrashed::Stopped(why) | NotTrashed::Failed(why)) = self;
        why
    }
}

/// [`try_recycle`], for whoever only says what went wrong.
pub fn recycle(path: &Path) -> Result<RecycleOutcome, String> {
    try_recycle(path).map_err(NotTrashed::why)
}

// ── Windows + FreeDesktop (Linux): restore via the `trash` crate's `os_limited` module ──

/// A restorable handle to a just-recycled file — the `trash` crate's [`trash::TrashItem`] on the
/// platforms that can list and restore the bin (Windows/Linux).
///
/// The number tells handles apart for good: two entries never have the same key, even where one has gone from the bin and
/// another has since been given its name.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
#[derive(Clone)]
pub struct RestoreHandle {
    item: trash::TrashItem,
    number: u64,
    /// Which one it was: just before it went, or on Windows the bin's own file just after (the shell says which it made). Undo
    /// brings back only that one: a name in the bin that's used again for another file never brings back a stranger's.
    is: Option<crate::file_stamp::FileStamp>,
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
impl RestoreHandle {
    fn new(item: trash::TrashItem) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self {
            item,
            number: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            is: None,
        }
    }

    /// Which entry of the bin that is.
    pub(crate) fn key(&self) -> crate::trashed::Key {
        crate::trashed::Key(format!("{:?} #{}", self.item.id, self.number))
    }

    /// The folder it goes back to has another name.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        m.follow(&mut self.item.original_parent);
    }
}

/// Send `path` to the OS Recycle Bin / Trash and report whether it actually recycled to a
/// restorable bin. No confirmation — the deletion is reversible, mirroring Explorer's `Del`.
/// `Err` when the OS refused the trash operation (the caller then offers permanent delete).
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub fn try_recycle(path: &Path) -> Result<RecycleOutcome, NotTrashed> {
    trash_is_left_alone().map_err(NotTrashed::NoBin)?;
    not_in_a_photo_library(path).map_err(NotTrashed::Failed)?;
    // Windows says which item it made in the bin: that's the one to restore, with nothing to search for.
    #[cfg(windows)]
    return windows_bin::recycle(path);
    #[cfg(not(windows))]
    {
        // Before the delete: a link may not resolve once the file is gone.
        let places = recorded_places(path);
        let is = crate::file_stamp::FileStamp::of(path);
        trash::delete(path).map_err(|e| {
            use std::io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem, Unsupported};
            let no = [PermissionDenied, ReadOnlyFilesystem, Unsupported];
            match &e {
                trash::Error::FileSystem { source, .. } if no.contains(&source.kind()) => {
                    not_permitted(path, e.to_string())
                }
                _ => NotTrashed::Failed(e.to_string()),
            }
        })?;
        // Confirm the file actually reached a restorable bin: a bypass-the-bin volume that slipped
        // past `will_recycle` will have permanently deleted it, and there's nothing to restore.
        Ok(match find_trashed(&places, is) {
            Some(item) => {
                let mut handle = RestoreHandle::new(item);
                handle.is = is;
                RecycleOutcome::Recycled(handle)
            }
            // `trash` never deletes anything for good.
            None => RecycleOutcome::Unfound,
        })
    }
}

/// The Recycle Bin on Windows (task #360): the shell's own file operation moves the file there and, in its progress
/// sink's `PostDeleteItem`, names the item it made in the bin. That item is what Undo restores. Before, the bin was
/// listed afterwards and the file looked for by name and folder, which failed for every file once the bin held one
/// entry listed without its extension (a shortcut always is), and couldn't tell two files of one name apart for sure.
#[cfg(windows)]
mod windows_bin {
    use super::{NotTrashed, RecycleOutcome, RestoreHandle};
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{implement, Interface, Ref, HRESULT, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, FOF_ALLOWUNDO, FOF_NO_UI, FOF_WANTNUKEWARNING,
        SIGDN_DESKTOPABSOLUTEPARSING,
    };

    /// What the shell said about the one item deleted.
    #[derive(Default)]
    struct Told {
        result: Option<HRESULT>,
        /// The item's parsing name in the bin, when it went there.
        binned: Option<OsString>,
        /// It was about to be deleted for good.
        no_bin: bool,
    }

    #[implement(IFileOperationProgressSink)]
    struct Sink(RefCell<Told>);

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn StartOperations(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
            Ok(())
        }
        fn PreRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
            // TSF_DELETE_RECYCLE_IF_POSSIBLE. Without it the shell is about to delete the item for good, as with a path that's too long for the bin. Nobody has
            // said yes to that, so it's stopped here, and whoever called this asks.
            const RECYCLES: u32 = 0x80;
            if flags & RECYCLES == 0 {
                self.0.borrow_mut().no_bin = true;
                return Err(windows::Win32::Foundation::E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            result: HRESULT,
            created: Ref<IShellItem>,
        ) -> windows::core::Result<()> {
            let mut told = self.0.borrow_mut();
            told.result = Some(result);
            if let Some(item) = created.as_ref() {
                // SAFETY: a name the shell allocates for us, read and freed here.
                unsafe {
                    if let Ok(name) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) {
                        told.binned =
                            Some(OsString::from(String::from_utf16_lossy(name.as_wide())));
                        CoTaskMemFree(Some(name.0 as *const _));
                    }
                }
            }
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> windows::core::Result<()> {
            Ok(())
        }
    }

    thread_local! {
        /// COM on this thread, once, as the `trash` crate has it: apartment-threaded, and never let go.
        static COM: () = {
            // SAFETY: initialising COM for the calling thread; a thread that has it already in another mode is fine.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        };
    }

    /// The path as the shell takes it, ending in a nul: without the `\\?\` that it doesn't know, and a share's
    /// `\\?\UNC\server\share` as `\\server\share`.
    pub(super) fn shell_path(path: &Path) -> Vec<u16> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        let long: Vec<u16> = r"\\?\".encode_utf16().collect();
        let mut out = if wide.len() > unc.len()
            && wide[..unc.len()].iter().zip(&unc).all(|(a, b)| {
                char::from_u32(u32::from(*a)).map(|c| c.to_ascii_uppercase())
                    == char::from_u32(u32::from(*b))
            }) {
            let mut share: Vec<u16> = r"\\".encode_utf16().collect();
            share.extend_from_slice(&wide[unc.len()..]);
            share
        } else if wide.starts_with(&long) {
            wide[long.len()..].to_vec()
        } else {
            wide
        };
        out.push(0);
        out
    }

    /// The shell shows nothing here. Where it would ask whether to delete for good, because the drive has no bin, it stops instead. That's the same answer as for
    /// any other delete that was stopped, so it only counts as "no bin" on a drive of a kind that has none.
    pub fn recycle(path: &Path) -> Result<RecycleOutcome, NotTrashed> {
        // Whoever calls this has mostly asked before. Nobody knows whether the shell says so by itself for a drive that's set to delete for good.
        if !super::will_recycle(path) {
            return Err(NotTrashed::NoBin("it's turned off for this drive".into()));
        }
        let mut told = Told::default();
        let done = recycle_or_stop(path, &mut told);
        what_happened(done, told.no_bin, || super::win::kind_without_a_bin(path))
    }

    /// Only what's known from before, or what Windows was about to do, says that there's no bin. A delete that was stopped doesn't, whatever the drive.
    #[test]
    fn a_stopped_delete_never_says_that_theres_no_bin() {
        let stopped = |drive: bool| what_happened(Ok(None), false, || drive);
        assert!(matches!(stopped(false), Err(NotTrashed::Failed(_))));
        assert!(matches!(stopped(true), Err(NotTrashed::Stopped(_))));
        let for_good = what_happened(Ok(None), true, || true);
        assert!(matches!(for_good, Err(NotTrashed::NoBin(_))));
    }

    fn what_happened(
        done: Result<Option<RecycleOutcome>, String>,
        no_bin: bool,
        mostly_without: impl Fn() -> bool,
    ) -> Result<RecycleOutcome, NotTrashed> {
        match done {
            // Whatever the shell says about it then.
            _ if no_bin => Err(NotTrashed::NoBin(
                "Windows would have deleted it for good".into(),
            )),
            Ok(Some(outcome)) => Ok(outcome),
            Ok(None) if mostly_without() => {
                Err(NotTrashed::Stopped("the delete was stopped".into()))
            }
            Ok(None) => Err(NotTrashed::Failed("the delete was stopped".into())),
            Err(why) => Err(NotTrashed::Failed(why)),
        }
    }

    /// `None`: it was stopped.
    fn recycle_or_stop(path: &Path, told: &mut Told) -> Result<Option<RecycleOutcome>, String> {
        COM.with(|_| {});
        let wide = shell_path(path);
        let sink: IFileOperationProgressSink = Sink(RefCell::new(Told::default())).into();
        // SAFETY: COM calls on this thread with a path and a sink that outlive them.
        unsafe {
            let op: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            op.SetOperationFlags(FOF_NO_UI | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING)
                .map_err(|e| e.to_string())?;
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)
                .map_err(|e| e.to_string())?;
            op.DeleteItem(&item, &sink).map_err(|e| e.to_string())?;
            let performed = op.PerformOperations();
            if let Ok(sink) = sink.cast_object_ref::<Sink>() {
                *told = std::mem::take(&mut *sink.0.borrow_mut());
            }
            performed.map_err(|e| e.to_string())?;
            if op
                .GetAnyOperationsAborted()
                .map_err(|e| e.to_string())?
                .as_bool()
            {
                return Ok(None);
            }
        }
        if let Some(result) = told.result.filter(|r| r.is_err()) {
            return Err(windows::core::Error::from(result).to_string());
        }
        let Some(id) = told.binned.take() else {
            // Deleted, and not into the bin: a drive without one. The reason only, never the name.
            eprintln!(
                "delete: the shell put no item in the Recycle Bin ({:?}); it's gone for good",
                told.result
            );
            return Ok(Some(RecycleOutcome::Permanent));
        };
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(Some(RecycleOutcome::Permanent));
        };
        let deleted = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let item = trash::TrashItem {
            id,
            name: name.to_os_string(),
            original_parent: parent.to_path_buf(),
            time_deleted: deleted,
        };
        let mut handle = RestoreHandle::new(item);
        // The bin's own file, just made: Undo brings back this one and no other that gets its name later.
        handle.is = super::elsewhere::entry_path(&handle)
            .and_then(|at| crate::file_stamp::FileStamp::of(&at));
        Ok(Some(RecycleOutcome::Recycled(handle)))
    }

    /// The rights a file or folder inherits are taken again from the folder it's in now, and passed on to all that's in it;
    /// those set on it stay. Not for one whose inheritance is switched off, nor on a drive without rights (FAT, exFAT),
    /// where there's no list: set, an empty one would let everybody in. `Err`: Windows' error code.
    pub(super) fn inherit_from_folder(path: &Path) -> Result<(), u32> {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::null_mut;
        #[link(name = "advapi32")]
        extern "system" {
            fn GetNamedSecurityInfoW(
                name: *const u16,
                kind: i32,
                info: u32,
                owner: *mut *mut c_void,
                group: *mut *mut c_void,
                dacl: *mut *mut c_void,
                sacl: *mut *mut c_void,
                descriptor: *mut *mut c_void,
            ) -> u32;
            fn SetNamedSecurityInfoW(
                name: *const u16,
                kind: i32,
                info: u32,
                owner: *mut c_void,
                group: *mut c_void,
                dacl: *mut c_void,
                sacl: *mut c_void,
            ) -> u32;
            fn GetSecurityDescriptorControl(
                descriptor: *mut c_void,
                control: *mut u16,
                revision: *mut u32,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn LocalFree(memory: *mut c_void) -> *mut c_void;
        }
        const SE_FILE_OBJECT: i32 = 1;
        const DACL_SECURITY_INFORMATION: u32 = 0x4;
        const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
        const SE_DACL_PROTECTED: u16 = 0x1000;
        // As the rename before it: a photo deep in folders, past 260 letters, gets its rights back too (Rowan).
        let path = crate::rename::long(path).map_err(|_| u32::MAX - 1)?;
        let wide: Vec<u16> = path.encode_wide().chain(Some(0)).collect();
        let (mut dacl, mut descriptor) = (null_mut(), null_mut());
        // SAFETY: a path that ends in a nul; what Windows hands back is freed below, once.
        unsafe {
            let got = GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            );
            if got != 0 {
                return Err(got);
            }
            let (mut control, mut revision) = (0u16, 0u32);
            let known = GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) != 0;
            let done = if !known {
                Err(u32::MAX)
            } else if dacl.is_null() || control & SE_DACL_PROTECTED != 0 {
                Ok(())
            } else {
                match SetNamedSecurityInfoW(
                    wide.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null_mut(),
                ) {
                    0 => Ok(()),
                    code => Err(code),
                }
            };
            LocalFree(descriptor);
            done
        }
    }

    /// Explorer told that a file came out of the bin: where it is now, and that the bin changed, so that an open Recycle Bin
    /// window shows no entry that's gone.
    pub(super) fn told_moved(from: &Path, to: &Path) {
        use windows::Win32::UI::Shell::{
            SHChangeNotify, SHCNE_RENAMEFOLDER, SHCNE_RENAMEITEM, SHCNF_PATHW,
        };
        // A folder has its own word for it, or an open Explorer window may keep its old entry (Rowan).
        let event = match to.is_dir() {
            true => SHCNE_RENAMEFOLDER,
            false => SHCNE_RENAMEITEM,
        };
        let (from, to) = (shell_path(from), shell_path(to));
        // SAFETY: two paths that end in a nul and outlive the call.
        unsafe {
            SHChangeNotify(
                event,
                SHCNF_PATHW,
                Some(from.as_ptr().cast()),
                Some(to.as_ptr().cast()),
            );
        }
        // An open Recycle Bin window listens to the bin's own place among the shell's, not to the folder on the drive:
        // without this its entry stayed (Armin: gone in 35 to 48 ms with it, and with nothing else that names paths).
        use windows::Win32::UI::Shell::{FOLDERID_RecycleBinFolder, SHCNE_UPDATEDIR, SHCNF_IDLIST};
        // Declared here: the crate's own need a feature of the windows crate that this one doesn't build with by itself.
        #[link(name = "shell32")]
        extern "system" {
            fn SHGetKnownFolderIDList(
                id: *const windows::core::GUID,
                flags: u32,
                token: *mut std::ffi::c_void,
                list: *mut *mut std::ffi::c_void,
            ) -> windows::core::HRESULT;
            fn ILFree(list: *mut std::ffi::c_void);
        }
        let mut bin = std::ptr::null_mut();
        // SAFETY: the bin's ID list, freed once after the call.
        unsafe {
            let got = SHGetKnownFolderIDList(
                &FOLDERID_RecycleBinFolder,
                0,
                std::ptr::null_mut(),
                &mut bin,
            );
            if got.is_ok() && !bin.is_null() {
                SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_IDLIST, Some(bin as *const _), None);
                ILFree(bin);
            }
        }
    }
}

/// Restore a recycled file to its original location (Edit ▸ Undo). Errors if something now
/// occupies that path (`RestoreCollision`) or the item can't be restored.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub fn restore(handle: RestoreHandle) -> Result<(), String> {
    // Windows: the bin's own file is moved back, and never over anything. The shell's restore (and `trash::restore_all`)
    // looks whether the name is free and then moves with FOF_NO_UI, which answers yes to replacing: a file that a program
    // put back in between was replaced, for good. Here the file system refuses if the name is taken, in the same step.
    #[cfg(windows)]
    if let Some(at) = elsewhere::entry_path(&handle) {
        if let Some(is) = handle.is {
            if !crate::file_stamp::FileStamp::of(&at).is_some_and(|now| is.is_the_one(now)) {
                return Err(crate::quick_sort::NOT_IN_TRASH.into());
            }
        }
        let home = handle.item.original_parent.join(&handle.item.name);
        crate::rename::rename_no_replace(&at, &home).map_err(|e| e.to_string())?;
        // Into the bin, the shell swapped what it inherited for the bin's rights; a rename keeps those. It takes them from
        // its folder again, and everything in it (Armin: others who could read the photo couldn't after Undo). It's back
        // whatever happens here.
        if let Err(code) = windows_bin::inherit_from_folder(&home) {
            eprintln!("undo: the rights weren't taken from the folder again (error {code})");
        }
        // Its record goes too, so that the bin shows no entry without a file. The tests' bin would otherwise give the next
        // delete this name again.
        if let Some(info) = crate::bin_entry::info_path(&at) {
            let _ = std::fs::remove_file(info);
        }
        windows_bin::told_moved(&at, &home);
        return Ok(());
    }
    // Somebody can have taken it out, and thrown away another one that has got its name in the Trash.
    #[cfg(not(windows))]
    if let Some(at) = from_trash::entry(&handle) {
        let now = crate::file_stamp::FileStamp::of(&at);
        if handle
            .is
            .zip(now)
            .is_some_and(|(is, now)| !is.is_the_one(now))
        {
            return Err(crate::quick_sort::NOT_IN_TRASH.into());
        }
        #[cfg(test)]
        if at.parent().is_some_and(|f| f.ends_with(".test-trash")) {
            let home = handle.item.original_path();
            crate::rename::rename_no_replace(&at, &home).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&handle.item.id);
            return Ok(());
        }
    }
    trash::os_limited::restore_all([handle.item]).map_err(|e| e.to_string())
}

/// The paths the bin may record for `path`: as opened, and with its folder resolved the way
/// `trash::delete` resolves it (a junction, symlink, `subst` drive or 8.3 name becomes the real
/// folder, without the `\\?\` prefix). The file itself is never followed if it is a link.
#[cfg(all(unix, not(target_os = "macos")))]
fn recorded_places(path: &Path) -> Vec<PathBuf> {
    let mut places = vec![path.to_path_buf()];
    let folder = match path.parent() {
        Some(p) if p.as_os_str().is_empty() => Path::new("."),
        Some(p) => p,
        None => return places,
    };
    if let (Ok(real), Some(name)) = (folder.canonicalize(), path.file_name()) {
        let real = match real.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            Some(plain) if cfg!(windows) => PathBuf::from(plain),
            _ => real,
        };
        places.push(real.join(name));
    }
    places.dedup();
    places
}

/// The Trash entry that was at one of `places`, if any: the very file by its number, or the newest where a drive has no numbers. Scans the whole Trash.
#[cfg(all(unix, not(target_os = "macos")))]
fn find_trashed(
    places: &[PathBuf],
    is: Option<crate::file_stamp::FileStamp>,
) -> Option<trash::TrashItem> {
    let mut items = trash::os_limited::list().ok()?;
    let the_one = items.iter().position(|it| {
        let at = from_trash::beside_info(&it.id);
        places.contains(&it.original_path())
            && at.is_some_and(|at| crate::file_stamp::FileStamp::is_the_very_one(&at, is))
    });
    if let Some(the_one) = the_one {
        return Some(items.swap_remove(the_one));
    }
    let entries: Vec<(PathBuf, i64)> = items
        .iter()
        .map(|it| (it.original_path(), it.time_deleted))
        .collect();
    let hit = pick_trashed(&entries, places)?;
    Some(items.swap_remove(hit))
}

/// The newest `(original path, deleted)` entry whose path is exactly one of `places`. `None`
/// when two share the newest time: no Undo is better than the wrong file.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn pick_trashed(entries: &[(PathBuf, i64)], places: &[PathBuf]) -> Option<usize> {
    let hits = || (0..entries.len()).filter(|&i| places.contains(&entries[i].0));
    let newest = hits().map(|i| entries[i].1).max()?;
    let mut last = hits().filter(|&i| entries[i].1 == newest);
    last.next().filter(|_| last.next().is_none())
}

/// Whether somebody has locked this very file in Finder. **Asks the drive.**
pub(crate) fn is_locked(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const LOCKS: u32 =
            libc::UF_IMMUTABLE | libc::UF_APPEND | libc::SF_IMMUTABLE | libc::SF_APPEND;
        let about = path.symlink_metadata();
        about.is_ok_and(|m| m.st_flags() & LOCKS != 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Whether nothing in this folder can be renamed, moved or deleted. Only for a message after something has failed, as a server can say one thing and do another.
/// **Asks the drive.**
pub(crate) fn is_read_only(folder: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(folder.as_os_str().as_bytes());
        // SAFETY: the path ends in a zero, and nothing is written.
        name.is_ok_and(|n| unsafe { libc::access(n.as_ptr(), libc::W_OK) } != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        false
    }
}

/// Where tests put what they trash: a folder beside the file. The real Trash is not for tests. A file
/// with "stuck" in its path is on a drive without one.
#[cfg(test)]
pub(crate) fn test_trash(path: &Path) -> Result<Option<RestoreHandle>, String> {
    if path.to_string_lossy().contains("stuck") || test_nobin(path) {
        return Err("no Trash here".into());
    }
    // A drive that only turns out to have none once the file is gone.
    if path.to_string_lossy().contains("forgood") {
        let folder = path.is_dir();
        let gone = if folder {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        return gone.map(|()| None).map_err(|e| e.to_string());
    }
    let to = path.with_file_name(".test-trash");
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let name = path.file_name().ok_or("no name")?;
    // Another one of that name is there already. The real one gives it a new name, too.
    let free = |n: u32| match n {
        0 => to.join(name),
        n => to.join(format!("{n} {}", name.to_string_lossy())),
    };
    let to = (0..).map(free).find(|p| p.symlink_metadata().is_err());
    let to = to.ok_or("no free name")?;
    #[cfg(unix)]
    let is = crate::file_stamp::FileStamp::of(path);
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    return Ok(Some(RestoreHandle {
        original: path.to_path_buf(),
        trashed: to,
        is,
    }));
    // With an `$I` file of its own beside the bin, as Windows makes one.
    #[cfg(windows)]
    if let Some(info) = crate::bin_entry::info_path(&to) {
        let folder = info.parent().ok_or("no folder")?;
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        std::fs::write(&info, path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    }
    // And its stamp, as the real bin's file has it.
    #[cfg(windows)]
    #[allow(clippy::needless_return)] // the Linux part follows on that platform
    {
        let mut handle = RestoreHandle::new(trash::TrashItem {
            id: to.clone().into_os_string(),
            name: name.to_os_string(),
            original_parent: path.parent().ok_or("no folder")?.to_path_buf(),
            time_deleted: 0,
        });
        // As the shell does on its way into the bin: what it inherits is the bin's from now on.
        let _ = windows_bin::inherit_from_folder(&to);
        handle.is = crate::file_stamp::FileStamp::of(&to);
        return Ok(Some(handle));
    }
    // With an info file of its own, as the Trash on Linux has one for each entry.
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let infos = path.with_file_name(".test-info");
        std::fs::create_dir_all(&infos).map_err(|e| e.to_string())?;
        let mut info = to.file_name().ok_or("no name")?.to_os_string();
        info.push(".trashinfo");
        let info = infos.join(info);
        std::fs::write(&info, path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let mut handle = RestoreHandle::new(trash::TrashItem {
            id: info.into_os_string(),
            name: name.to_os_string(),
            original_parent: path.parent().ok_or("no folder")?.to_path_buf(),
            time_deleted: 0,
        });
        handle.is = is;
        Ok(Some(handle))
    }
}

// ── macOS: no `os_limited` in the `trash` crate, so we drive `NSFileManager` ourselves ──

/// A restorable handle on macOS: the file's original location plus where it now lives inside the
/// Trash (from `trashItemAtURL:resultingItemURL:`). Undo moves `trashed` back to `original`.
#[cfg(target_os = "macos")]
#[derive(Clone)]
pub struct RestoreHandle {
    original: std::path::PathBuf,
    trashed: std::path::PathBuf,
    /// Which one it was, just before it went.
    is: Option<crate::file_stamp::FileStamp>,
}

#[cfg(target_os = "macos")]
impl RestoreHandle {
    /// Which entry of the Trash that is.
    pub(crate) fn key(&self) -> crate::trashed::Key {
        crate::trashed::Key(self.trashed.to_string_lossy().into_owned())
    }

    /// The folder it goes back to has another name. The Trash itself never has, but the tests' own is beside the file.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        m.follow(&mut self.original);
        m.follow(&mut self.trashed);
    }
}

/// Send `path` to the macOS Trash and return a restorable handle. macOS never silently
/// permanently deletes (a Trash it can't write *fails*), so a success is always `Recycled`.
/// `Err` when the OS refused (read-only / some network volumes) — the caller then offers a
/// permanent delete with confirmation.
#[cfg(target_os = "macos")]
pub fn try_recycle(path: &Path) -> Result<RecycleOutcome, NotTrashed> {
    trash_is_left_alone().map_err(NotTrashed::NoBin)?;
    not_in_a_photo_library(path).map_err(NotTrashed::Failed)?;
    let is = crate::file_stamp::FileStamp::of(path);
    let trashed = macos::trash_item(path)?;
    Ok(RecycleOutcome::Recycled(RestoreHandle {
        original: path.to_path_buf(),
        trashed,
        is,
    }))
}

/// Restore a trashed file (Edit ▸ Undo) by moving it from the Trash back to its original path.
/// Errors on a collision (something now occupies the original path) — matching the Windows/Linux
/// `RestoreCollision` behavior — leaving the file safely in the Trash.
#[cfg(target_os = "macos")]
pub fn restore(handle: RestoreHandle) -> Result<(), String> {
    // Somebody can have taken it out, and thrown away another one of its name.
    let now = crate::file_stamp::FileStamp::of(&handle.trashed);
    if handle
        .is
        .zip(now)
        .is_some_and(|(is, now)| !is.is_the_one(now))
    {
        return Err(crate::quick_sort::NOT_IN_TRASH.into());
    }
    // The Trash lives on the deleted file's own volume, so this is a same-volume atomic rename.
    crate::rename::rename_no_replace(&handle.trashed, &handle.original).map_err(|e| e.to_string())
}

/// Whether Blaze can delete one entry of the Trash for good, and be sure that it's that one (task #412). Where it can't, there's no such command. Shown with the real Recycle Bin on
/// 31 December 2026 (Armin): 35 checks, and nothing went but what Blaze had put there.
pub fn deletes_from_trash() -> bool {
    cfg!(any(unix, windows))
}

#[cfg(windows)]
pub(crate) use elsewhere::*;
#[cfg(unix)]
pub(crate) use from_trash::*;

/// Deleting single entries of the Recycle Bin (task #412), by handle ([`crate::bin_entry`]): each part is checked through the
/// handle that deletes it, a folder whole before anything goes, `$R` before `$I`. NTFS and ReFS only. Everything here asks a
/// drive, so it's for a thread.
#[cfg(windows)]
mod elsewhere {
    use super::RestoreHandle;
    use crate::bin_entry::{self, Refused};
    use crate::file_stamp::FileStamp;
    use crate::folder_contents::Contents;
    use crate::trashed::{Noted, Stays};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    /// The Recycle Bin's own folder among the shell's names.
    const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}\\";

    /// Where the entry lies, `<volume>\$Recycle.Bin\<SID>\$R…`, from the name the shell gave it. Anything else isn't offered.
    pub(super) fn entry_path(handle: &RestoreHandle) -> Option<PathBuf> {
        let id = handle.item.id.to_str()?;
        let id = match id.get(..BIN.len()) {
            Some(head) if head.eq_ignore_ascii_case(BIN) => &id[BIN.len()..],
            _ => id,
        };
        let path = PathBuf::from(id);
        let name = path.file_name()?.to_str()?;
        let bin = path.parent()?.parent()?.file_name()?.to_str()?;
        let in_bin = name.starts_with("$R") && bin.eq_ignore_ascii_case("$Recycle.Bin");
        #[cfg(test)]
        let in_bin = in_bin || path.parent()?.ends_with(".test-trash");
        (path.is_absolute() && in_bin).then_some(path)
    }

    /// What has just been put into the bin. `before`: what it was in its folder, just before that, and it has to be that one by its
    /// numbers, read through the same handle as the entry's own. `None` for a link, on a drive without lasting numbers, or while it's
    /// switched off.
    pub(crate) fn note(handle: &RestoreHandle, before: Option<FileStamp>) -> Option<Noted> {
        if !super::deletes_from_trash() {
            return None;
        }
        let at = entry_path(handle)?;
        let entry = bin_entry::note(&at).ok()?;
        let (volume, number) = entry.short;
        let stamp = FileStamp::of(&at).filter(|s| s.has_number() && s.number_is(volume, number))?;
        if !before.is_some_and(|b| b.number_is(volume, number))
            || !FileStamp::is_the_very_one(&at, before)
        {
            return None;
        }
        Some(Noted {
            handle: handle.clone(),
            stamp,
            came_in: None,
            holds: None,
            entry,
        })
    }

    /// For a folder also what's in it, which can take a while.
    pub(crate) fn note_contents(mut noted: Noted, stop: &AtomicBool) -> Option<Noted> {
        if noted.entry.folder {
            bin_entry::note_contents(&mut noted.entry, stop).ok()?;
            let holds = Contents::of(&noted.entry.path, stop);
            noted.holds = Some(holds).filter(Contents::is_known);
            noted.holds.as_ref()?;
        }
        Some(noted)
    }

    fn stays(refused: Refused, at: &Path) -> Stays {
        match refused {
            // Its folder in the bin is there: the entry has gone. Otherwise the drive has.
            Refused::Gone => match at
                .parent()
                .is_some_and(|bin| bin.symlink_metadata().is_ok())
            {
                true => Stays::Gone,
                false => Stays::Away,
            },
            Refused::Changed | Refused::NotThisDrive => Stays::Another,
            Refused::Stopped => Stays::Stopped,
            Refused::Locked => Stays::Locked,
            Refused::Partly(why) => {
                eprintln!(
                    "a folder in the Recycle Bin was partly deleted: {}",
                    crate::console::reason(&why)
                );
                Stays::Partly
            }
            Refused::Failed(why) => {
                eprintln!(
                    "an item stays in the Recycle Bin: {}",
                    crate::console::reason(&why)
                );
                Stays::Failed
            }
        }
    }

    pub(crate) fn still_in_trash(noted: &Noted, stop: &AtomicBool) -> Result<(), Stays> {
        bin_entry::still_there(&noted.entry, stop).map_err(|r| stays(r, &noted.entry.path))
    }

    /// Delete it for good, through the handles that checked it, and tell an open Recycle Bin window.
    pub(crate) fn delete_from_trash(noted: &Noted, stop: &AtomicBool) -> Result<(), Stays> {
        let deleted = bin_entry::delete(&noted.entry, stop);
        if matches!(deleted, Ok(()) | Err(Refused::Partly(_))) {
            tell_the_shell(&noted.entry.path, noted.entry.folder);
        }
        deleted.map_err(|r| stays(r, &noted.entry.path))
    }

    fn tell_the_shell(at: &Path, folder: bool) {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_DELETE, SHCNE_RMDIR, SHCNF_PATHW};
        let wide: Vec<u16> = at.as_os_str().encode_wide().chain([0]).collect();
        let what = if folder { SHCNE_RMDIR } else { SHCNE_DELETE };
        // SAFETY: a path ending in a nul, read during the call.
        unsafe { SHChangeNotify(what, SHCNF_PATHW, Some(wide.as_ptr().cast()), None) };
    }
}

/// Deleting single entries of the Trash on the Mac and on Linux (task #412). Everything here asks a drive, so it's for a thread.
#[cfg(unix)]
mod from_trash {
    use super::RestoreHandle;
    use crate::file_stamp::FileStamp;
    use crate::folder_contents::Contents;
    use crate::trashed::{CameIn, Noted, Stays};
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// The entry itself, and never what a link leads to.
    fn look_at(at: &Path) -> std::io::Result<std::fs::Metadata> {
        at.symlink_metadata()
    }

    /// Where the entry lies.
    #[cfg(target_os = "macos")]
    fn entry(handle: &RestoreHandle) -> Option<PathBuf> {
        Some(handle.trashed.clone())
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn entry(handle: &RestoreHandle) -> Option<PathBuf> {
        beside_info(&handle.item.id)
    }

    /// `Trash/files/a.jpg` for `Trash/info/a.jpg.trashinfo`, as the freedesktop.org specification has it.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn beside_info(info: &std::ffi::OsStr) -> Option<PathBuf> {
        let info = Path::new(info);
        let name = info
            .extension()
            .filter(|e| *e == "trashinfo")
            .and(info.file_stem())?;
        let (folder, trash) = (info.parent()?, info.parent()?.parent()?);
        match folder.file_name()?.to_str()? {
            "info" => Some(trash.join("files").join(name)),
            #[cfg(test)]
            ".test-info" => Some(trash.join(".test-trash").join(name)),
            _ => None,
        }
    }

    /// The entry's info file, which one it is and what it says. Whoever takes the entry out takes that away as well, and it's another one when it comes back in.
    #[cfg(not(target_os = "macos"))]
    fn came_in(handle: &RestoreHandle, _: &Path) -> Option<CameIn> {
        let info = Path::new(&handle.item.id);
        let stamp = FileStamp::of(info).filter(|s| s.has_number() && s.size() < 64 * 1024)?;
        Some((stamp, std::fs::read(info).ok()?))
    }

    /// When it came into the folder it's in now, by the disk's own books. A new name in there or a new attribute leaves that alone, and so does whatever else the
    /// system notes about something in the Trash, which it does (tried on macOS 27, 2026-12-30: the time of its last change moves within seconds). Taking it out
    /// and putting it back in doesn't. `None` on a drive that keeps no such time.
    #[cfg(target_os = "macos")]
    fn came_in(_: &RestoreHandle, at: &Path) -> Option<CameIn> {
        use std::os::unix::ffi::OsStrExt;
        #[repr(C, packed(4))]
        struct Answer {
            length: u32,
            has: libc::attribute_set_t,
            added: libc::timespec,
        }
        let at = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
        // SAFETY: both are plain numbers, for which all zeros is a value.
        let (mut asks, mut answer): (libc::attrlist, Answer) = unsafe { std::mem::zeroed() };
        asks.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
        asks.commonattr = libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_ADDEDTIME;
        // SAFETY: the path ends in a zero, and the system writes no more than the size that it's told.
        let failed = unsafe {
            libc::getattrlist(
                at.as_ptr(),
                (&raw mut asks).cast(),
                (&raw mut answer).cast(),
                size_of::<Answer>(),
                libc::FSOPT_NOFOLLOW,
            )
        };
        let (has, added) = (answer.has, answer.added);
        let known = failed == 0 && has.commonattr & libc::ATTR_CMN_ADDEDTIME != 0;
        (known && added.tv_sec != 0).then_some((added.tv_sec, added.tv_nsec))
    }

    /// What has just been put into the Trash. `before`: what it was in its folder, just before that, and it has to be that one. `None` for a link, or on a drive that
    /// doesn't say which file is which.
    pub(crate) fn note(handle: &RestoreHandle, before: Option<FileStamp>) -> Option<Noted> {
        let at = entry(handle)?;
        look_at(&at).ok().filter(|m| !m.is_symlink())?;
        if !FileStamp::is_the_very_one(&at, before) {
            return None;
        }
        let stamp = FileStamp::of(&at).filter(|s| s.has_number())?;
        Some(Noted {
            handle: handle.clone(),
            stamp,
            came_in: Some(came_in(handle, &at)?),
            at,
            holds: None,
        })
    }

    /// For a folder also what's in it, which can take a while.
    pub(crate) fn note_contents(mut noted: Noted, stop: &AtomicBool) -> Option<Noted> {
        if noted.stamp.is_folder() {
            let holds = Contents::of(&noted.at, stop);
            noted.holds = Some(holds).filter(Contents::is_known);
            noted.holds.as_ref()?;
        }
        Some(noted)
    }

    /// Whether what's at `at` is that one, with everything in it as it was.
    fn is_the_same(noted: &Noted, at: &Path, stop: &AtomicBool) -> bool {
        FileStamp::is_the_very_one(at, Some(noted.stamp))
            && match &noted.holds {
                Some(holds) => holds.is_like(&Contents::of(at, stop)),
                None => !noted.stamp.is_folder(),
            }
    }

    pub(crate) fn still_in_trash(noted: &Noted, stop: &AtomicBool) -> Result<(), Stays> {
        let at = &noted.at;
        let about = match look_at(at) {
            Ok(about) => about,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let bin = at.parent().is_some_and(|p| look_at(p).is_ok());
                return Err(if bin { Stays::Gone } else { Stays::Away });
            }
            Err(_) => return Err(Stays::Away),
        };
        // Taken out and put back in, by somebody else: that's their doing, and the disk remembers.
        let same = !about.is_symlink()
            && noted.came_in.is_some()
            && came_in(&noted.handle, at) == noted.came_in;
        let same = same && is_the_same(noted, at, stop);
        match same {
            true if is_locked(at, stop) => Err(Stays::Locked),
            _ if stop.load(Ordering::Relaxed) => Err(Stays::Stopped),
            true => Ok(()),
            _ => Err(Stays::Another),
        }
    }

    /// Delete it for good. It gets a name first that nobody else knows, and then it's looked at once more: whatever another program does at its old place from then on,
    /// or has done a moment before, it's this one that goes, or none.
    pub(crate) fn delete_from_trash(noted: &Noted, stop: &AtomicBool) -> Result<(), Stays> {
        still_in_trash(noted, stop)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let at = &noted.at;
        let (id, n) = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let own = at.with_file_name(format!("Blaze Viewer is deleting this ({id}-{n})"));
        let why = |e: std::io::Error| {
            eprintln!(
                "an item stays in the Trash: {}",
                crate::console::reason(&e.to_string())
            );
            Stays::Failed
        };
        crate::rename::rename_no_replace(at, &own).map_err(why)?;
        let back = |stays: Stays| {
            if let Err(e) = crate::rename::rename_no_replace(&own, at) {
                eprintln!("an item in the Trash has another name now: {e}");
            }
            stays
        };
        let link = look_at(&own).map_or(true, |m| m.is_symlink());
        if link || !is_the_same(noted, &own, stop) {
            let stopped = stop.load(Ordering::Relaxed);
            return Err(back(if stopped {
                Stays::Stopped
            } else {
                Stays::Another
            }));
        }
        let gone = match noted.stamp.is_folder() {
            // It never follows a link in there.
            true => std::fs::remove_dir_all(&own),
            false => std::fs::remove_file(&own),
        };
        gone.map_err(|e| {
            let stays = why(e);
            let whole = is_the_same(noted, &own, &AtomicBool::new(false));
            back(if whole { stays } else { Stays::Partly })
        })?;
        // On Linux its info file, too. One that's left over belongs to nothing.
        #[cfg(not(target_os = "macos"))]
        if came_in(&noted.handle, at) == noted.came_in {
            let _ = std::fs::remove_file(&noted.handle.item.id);
        }
        Ok(())
    }

    /// Whether the system would refuse it, or something in it: somebody has locked that in Finder, or it's in a folder that they may not change. Then none of it goes, and
    /// not only what's not locked.
    fn is_locked(at: &Path, stop: &AtomicBool) -> bool {
        #[cfg(target_os = "macos")]
        use std::os::macos::fs::MetadataExt;
        use std::os::unix::ffi::OsStrExt;
        #[cfg(target_os = "macos")]
        const LOCKS: u32 =
            libc::UF_IMMUTABLE | libc::UF_APPEND | libc::SF_IMMUTABLE | libc::SF_APPEND;
        let Ok(about) = look_at(at) else {
            return false;
        };
        #[cfg(target_os = "macos")]
        if about.st_flags() & LOCKS != 0 {
            return true;
        }
        if !about.is_dir() || stop.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(name) = std::ffi::CString::new(at.as_os_str().as_bytes()) else {
            return true;
        };
        // SAFETY: the path ends in a zero, and nothing is written.
        let mine =
            unsafe { libc::access(name.as_ptr(), libc::R_OK | libc::W_OK | libc::X_OK) } == 0;
        let Ok(all) = std::fs::read_dir(at) else {
            return true;
        };
        let mut all = all.flatten().peekable();
        (!mine && all.peek().is_some()) || all.any(|one| is_locked(&one.path(), stop))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    //! The macOS Trash FFI, quarantined here (like the Windows `win` module). `NSFileManager`'s
    //! `trashItemAtURL:resultingItemURL:` moves a file to the Trash *and* hands back where it
    //! landed — the piece the `trash` crate throws away — which is exactly what an in-app Undo
    //! needs to move it back. Runs on the host main thread for one photo, and on the Quick Sort
    //! worker for many (`NSFileManager`'s shared instance is fine with any thread).

    use super::NotTrashed;
    use objc2::rc::Retained;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    use std::path::{Path, PathBuf};

    /// Cocoa's `NSFeatureUnsupportedError`: the volume has no Trash, as many shares.
    const UNSUPPORTED: isize = 3328;
    /// `NSFileWriteNoPermissionError` and `NSFileWriteVolumeReadOnlyError`.
    const NOT_PERMITTED: [isize; 2] = [513, 642];

    /// Move `path` to the Trash, returning its resulting location inside the Trash.
    pub fn trash_item(path: &Path) -> Result<PathBuf, NotTrashed> {
        let failed = |why: &str| NotTrashed::Failed(why.into());
        objc2::rc::autoreleasepool(|_| {
            let src = NSString::from_str(&path.to_string_lossy());
            let url = NSURL::fileURLWithPath(&src);
            let fm = NSFileManager::defaultManager();
            let mut resulting: Option<Retained<NSURL>> = None;
            fm.trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
                .map_err(|e| match e.code() {
                    UNSUPPORTED => NotTrashed::NoBin(e.localizedDescription().to_string()),
                    no if NOT_PERMITTED.contains(&no) => {
                        super::not_permitted(path, e.localizedDescription().to_string())
                    }
                    _ => NotTrashed::Failed(e.localizedDescription().to_string()),
                })?;
            let resulting = resulting.ok_or_else(|| failed("Trash returned no resulting URL"))?;
            let path = resulting
                .path()
                .ok_or_else(|| failed("Trashed item URL has no path"))?;
            Ok(PathBuf::from(path.to_string()))
        })
    }
}

#[cfg(windows)]
mod win {
    //! Windows Recycle-Bin policy probe: map a path to its volume GUID and read the
    //! `NukeOnDelete` / `NoRecycleFiles` registry values that decide whether a delete recycles.
    //! All FFI is quarantined here; the decision itself is [`super::recycle_decision`] (pure,
    //! tested). Any failure returns `None` → the caller assumes recycling.

    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_VALUE_TYPE,
    };

    const BITBUCKET_VOLUME: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\";
    const POLICIES_EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

    const REMOVABLE: u32 = 2;
    const REMOTE: u32 = 4;

    /// The kind of drive `path` is on (`GetDriveTypeW`), from its root; `None` if that isn't known.
    fn drive_kind(path: &Path) -> Option<u32> {
        let wide = wide(path.as_os_str().to_string_lossy().as_ref());
        let mut root = vec![0u16; 260];
        // SAFETY: a path that ends in a nul, and a buffer whose length goes along.
        unsafe {
            GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut root).ok()?;
            Some(GetDriveTypeW(PCWSTR(root.as_ptr())))
        }
    }

    /// A share or a removable drive: Windows has no Recycle Bin on those.
    pub fn kind_without_a_bin(path: &Path) -> bool {
        drive_kind(path).is_some_and(|kind| matches!(kind, REMOVABLE | REMOTE))
    }

    /// Whether a drive of this kind may have a bin after all: a folder of the person's own is on such a drive (Documents
    /// and the like can be moved to a server or a stick, and then have a bin there, as can a share added as a folder of
    /// one's own), the kinds of those are unknown, or the policy that gives removable drives a bin is set. Only when none
    /// of that is so is there certainly no bin (Rowan: never say there's none where there may be one).
    pub(super) fn bin_may_be_there(
        kind: u32,
        policy: bool,
        own_folders: Option<Vec<Option<u32>>>,
    ) -> bool {
        if policy {
            return true;
        }
        match own_folders {
            None => true,
            Some(kinds) => kinds.iter().any(|k| k.is_none_or(|k| k == kind)),
        }
    }

    /// The kinds of drive the person's own folders are on (`None` for one whose kind isn't known), all of the known folders
    /// there are, user-defined ones too, as their paths say without asking whether they're there. `None`: they couldn't be
    /// listed.
    fn own_folder_kinds() -> Option<Vec<Option<u32>>> {
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            IKnownFolderManager, KnownFolderManager, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
        };
        // SAFETY: COM on this worker's thread; what the calls hand back is freed once.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let manager: IKnownFolderManager =
                CoCreateInstance(&KnownFolderManager, None, CLSCTX_INPROC_SERVER).ok()?;
            let (mut ids, mut n) = (std::ptr::null_mut(), 0u32);
            manager.GetFolderIds(&mut ids, &mut n).ok()?;
            let mut kinds = Vec::new();
            for i in 0..n as usize {
                let id = *ids.add(i);
                // A folder with no place on a drive (the Control Panel and such) has no path.
                let Ok(at) = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) else {
                    continue;
                };
                let path = at.to_string().ok();
                CoTaskMemFree(Some(at.0 as *const _));
                let Some(path) = path.filter(|p| !p.is_empty()) else {
                    continue;
                };
                kinds.push(match path.starts_with(r"\\") {
                    true => Some(REMOTE),
                    false => drive_kind(Path::new(&path)),
                });
            }
            CoTaskMemFree(Some(ids as *const _));
            Some(kinds)
        }
    }

    /// `Some(true)` if `path`'s volume will recycle, `Some(false)` if it bypasses the bin, `None`
    /// if we couldn't determine it (caller assumes recycling).
    pub fn will_recycle(path: &Path) -> Option<bool> {
        // Group policy forces permanent deletion for every volume when set — check it first so a
        // volume-GUID failure can't mask it.
        let policy_nuke = read_policy_nuke();
        if policy_nuke == Some(true) {
            return Some(false);
        }
        // A share, a stick or a card has no bin, unless one can be there after all; then it's as unknown as before, and the
        // shell is asked (Armin: two photos on a share got a question about the bin, and then one about deleting for good).
        if let Some(kind) = drive_kind(path).filter(|k| matches!(*k, REMOVABLE | REMOTE)) {
            let policy = read_dword(HKEY_CURRENT_USER, POLICIES_EXPLORER, "RecycleBinDrives")
                .or_else(|| read_dword(HKEY_LOCAL_MACHINE, POLICIES_EXPLORER, "RecycleBinDrives"))
                .is_some();
            return match bin_may_be_there(kind, policy, own_folder_kinds()) {
                true => None,
                false => Some(false),
            };
        }
        let guid = volume_guid(path)?;
        let key = format!("{BITBUCKET_VOLUME}{guid}");
        let of_drive = |name| read_dword(HKEY_CURRENT_USER, &key, name);
        // A bin of no size keeps nothing, either.
        let volume_nuke = match of_drive("MaxCapacity") {
            Some(0) => Some(true),
            _ => of_drive("NukeOnDelete").map(|v| v != 0),
        };
        Some(super::recycle_decision(policy_nuke, volume_nuke))
    }

    /// The group-policy `NoRecycleFiles` value (HKCU wins over HKLM), as a nuke-everything flag.
    fn read_policy_nuke() -> Option<bool> {
        read_dword(HKEY_CURRENT_USER, POLICIES_EXPLORER, "NoRecycleFiles")
            .or_else(|| read_dword(HKEY_LOCAL_MACHINE, POLICIES_EXPLORER, "NoRecycleFiles"))
            .map(|v| v != 0)
    }

    /// The `{GUID}` (braces included — the registry subkey name) of the volume that hosts `path`.
    /// `GetVolumePathNameW` resolves the mount point (handles mounted folders, not just drive
    /// letters); `GetVolumeNameForVolumeMountPointW` maps it to `\\?\Volume{GUID}\`.
    fn volume_guid(path: &Path) -> Option<String> {
        let wide = wide(path.as_os_str().to_string_lossy().as_ref());
        let mut mount = vec![0u16; 260];
        unsafe {
            GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut mount).ok()?;
        }
        // Ensure a trailing separator — GetVolumeNameForVolumeMountPointW requires it.
        let mut mount = trim_wide(&mount);
        if mount.last() != Some(&('\\' as u16)) {
            mount.push('\\' as u16);
        }
        mount.push(0);
        let mut name = vec![0u16; 64];
        unsafe {
            GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut name).ok()?;
        }
        let name = String::from_utf16_lossy(&trim_wide(&name));
        let start = name.find('{')?;
        let end = name.find('}')?;
        Some(name[start..=end].to_string())
    }

    /// Read a `REG_DWORD` value, or `None` if the key/value is missing or the wrong type.
    fn read_dword(root: HKEY, subkey: &str, value: &str) -> Option<u32> {
        unsafe {
            let mut hkey = HKEY::default();
            let sub = wide(subkey);
            if RegOpenKeyExW(root, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut hkey).is_err() {
                return None;
            }
            let val = wide(value);
            let mut data: u32 = 0;
            let mut size: u32 = 4;
            let mut kind = REG_VALUE_TYPE::default();
            let r = RegQueryValueExW(
                hkey,
                PCWSTR(val.as_ptr()),
                None,
                Some(&mut kind),
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut size),
            );
            let _ = RegCloseKey(hkey);
            (r.is_ok() && kind == REG_DWORD).then_some(data)
        }
    }

    /// A NUL-terminated UTF-16 buffer for a Win32 wide-string argument.
    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// A UTF-16 buffer truncated at its first NUL (the Win32 out-buffers are over-allocated).
    fn trim_wide(buf: &[u16]) -> Vec<u16> {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        buf[..end].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::pick_trashed;
    #[cfg(windows)]
    use super::recycle_decision;

    /// A share or a stick certainly has no bin only when nothing could give it one (Rowan): not with a folder of the
    /// person's own on such a drive or one whose drive is unknown, not with the policy, not when the folders can't be listed.
    #[cfg(windows)]
    #[test]
    fn a_share_has_no_bin_only_when_nothing_could_give_it_one() {
        use super::win::bin_may_be_there;
        const FIXED: u32 = 3;
        const REMOVABLE: u32 = 2;
        const REMOTE: u32 = 4;
        let own = |kinds: &[Option<u32>]| Some(kinds.to_vec());
        assert!(!bin_may_be_there(
            REMOTE,
            false,
            own(&[Some(FIXED), Some(FIXED)])
        ));
        assert!(!bin_may_be_there(
            REMOVABLE,
            false,
            own(&[Some(FIXED), Some(REMOTE)])
        ));
        assert!(
            bin_may_be_there(REMOTE, false, own(&[Some(FIXED), Some(REMOTE)])),
            "Documents on a server"
        );
        assert!(
            bin_may_be_there(REMOVABLE, false, own(&[Some(REMOVABLE)])),
            "a folder on a stick"
        );
        assert!(
            bin_may_be_there(REMOTE, false, own(&[Some(FIXED), None])),
            "a folder of unknown kind"
        );
        assert!(
            bin_may_be_there(REMOTE, true, own(&[Some(FIXED)])),
            "the policy"
        );
        assert!(
            bin_may_be_there(REMOTE, false, None),
            "the folders couldn't be listed"
        );
    }

    /// Whatever has the photo's old name stays, even a link that leads nowhere.
    #[cfg(target_os = "macos")]
    #[test]
    fn restoring_never_replaces_what_is_there() {
        let dir = std::env::temp_dir().join(format!("blaze_restore_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [original, trashed] = ["a.jpg", "trashed.jpg"].map(|n| dir.join(n));
        std::fs::write(&trashed, "photo").unwrap();
        let undo = || {
            let (original, trashed) = (original.clone(), trashed.clone());
            let is = None;
            super::restore(super::RestoreHandle {
                original,
                trashed,
                is,
            })
        };
        std::os::unix::fs::symlink(dir.join("gone"), &original).unwrap();
        assert!(undo().is_err());
        assert!(original.is_symlink() && trashed.exists());
        std::fs::remove_file(&original).unwrap();
        undo().unwrap();
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "photo");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real Trash on Linux, in a container of its own (`scripts/check-linux-trash.sh`): one of ours goes with its info file, and a stranger, an edited one and one that was
    /// taken out and thrown away again stay (task #412).
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    #[ignore = "deletes from the real Trash of whoever runs it: only in a container"]
    fn only_ours_goes_from_the_real_trash() {
        use super::{delete_from_trash, from_trash, note, note_contents, restore, still_in_trash};
        use crate::file_stamp::FileStamp;
        use crate::trashed::Stays;
        assert!(std::env::var_os("BLAZE_REAL_TRASH").is_some());
        let never = Default::default();
        let dir = std::env::home_dir().unwrap().join("made up");
        std::fs::create_dir_all(dir.join("trip/in")).unwrap();
        let names = [
            "ours.jpg",
            "stranger.jpg",
            "edited.jpg",
            "again.jpg",
            "trip/in/x.jpg",
            "undone.jpg",
        ];
        for name in names {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let ours = |name: &str| {
            let at = dir.join(name);
            let is = FileStamp::of(&at);
            let super::RecycleOutcome::Recycled(handle) = super::try_recycle(&at).unwrap() else {
                panic!("{name} wasn't found in the Trash");
            };
            let noted = note(&handle, is).and_then(|n| note_contents(n, &never));
            (noted.expect(name), handle)
        };
        trash::delete(dir.join("stranger.jpg")).unwrap();
        let (one, _) = ours("ours.jpg");
        // Another one of the same name, thrown away by somebody else, gets another name in there.
        std::fs::write(dir.join("ours.jpg"), "ours.jpg").unwrap();
        trash::delete(dir.join("ours.jpg")).unwrap();
        let (folder, _) = ours("trip");
        let (edited, _) = ours("edited.jpg");
        std::fs::write(&edited.at, "edited in there").unwrap();
        let (again, handle) = ours("again.jpg");
        restore(handle).unwrap();
        assert_eq!(still_in_trash(&again, &never), Err(Stays::Gone));
        std::thread::sleep(std::time::Duration::from_millis(1100)); // the info file has whole seconds
        trash::delete(dir.join("again.jpg")).unwrap();
        for (noted, says) in [
            (&one, Ok(())),
            (&folder, Ok(())),
            (&edited, Err(Stays::Another)),
            (&again, Err(Stays::Another)),
        ] {
            assert_eq!(still_in_trash(noted, &never), says, "{:?}", noted.at);
            assert_eq!(delete_from_trash(noted, &never), says, "{:?}", noted.at);
        }
        assert_eq!(delete_from_trash(&one, &never), Err(Stays::Gone));
        let mut left: Vec<_> = trash::os_limited::list().unwrap();
        left.sort_by_key(|i| i.name.clone());
        let names: Vec<_> = left.iter().map(|i| i.name.to_string_lossy()).collect();
        assert_eq!(
            names,
            ["again.jpg", "edited.jpg", "ours.jpg", "stranger.jpg"]
        );
        // Nothing is left over, and nothing has a strange name.
        assert!(left
            .iter()
            .all(|i| from_trash::beside_info(&i.id).unwrap().is_file()));
        let files = one.at.parent().unwrap();
        assert_eq!(std::fs::read_dir(files).unwrap().count(), 4);
        assert_eq!(
            std::fs::read_dir(files.with_file_name("info"))
                .unwrap()
                .count(),
            4
        );
        let (_, handle) = ours("undone.jpg");
        restore(handle).unwrap();
        assert!(dir.join("undone.jpg").is_file());
    }

    /// End-to-end round trip against the **real** Recycle Bin / Trash: recycle throwaway temp
    /// files, confirm [`recycle`] reports each restorable, [`restore`] puts it back under its
    /// full name, and it holds its own content again. The two `IMG_0001` files are a Live Photo
    /// pair, which Windows lists under one name when Explorer hides extensions (the default).
    /// `#[ignore]`d because it touches the OS trash (side effects, needs a real desktop
    /// session) — run with `cargo test -- --ignored`.
    /// Covers every platform's restore path (Windows/Linux `os_limited`, macOS `NSFileManager`).
    #[test]
    #[ignore = "touches the real OS Recycle Bin / Trash"]
    fn recycle_then_restore_round_trips_temp_files() {
        let dir = scratch("plain");
        round_trip(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same through a link to the folder: the bin records the real folder, not the link.
    #[test]
    #[ignore = "touches the real OS Recycle Bin / Trash"]
    fn recycle_then_restore_round_trips_through_a_folder_link() {
        let dir = scratch("linked");
        let (real, link) = (dir.join("real"), dir.join("link"));
        std::fs::create_dir(&real).expect("mkdir");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        // A junction needs no special rights, unlike a symlink.
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .is_ok_and(|o| o.status.success()));
        round_trip(&link);
        // The link itself, never what it points to.
        #[cfg(unix)]
        std::fs::remove_file(&link).expect("unlink");
        #[cfg(windows)]
        std::fs::remove_dir(&link).expect("remove the junction");
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An older file of the same name already in the bin neither takes the new one's place nor
    /// stops its Undo. Linux needs real deletion dates for this (`trash`'s `chrono` feature).
    #[test]
    #[ignore = "touches the real OS Recycle Bin / Trash"]
    fn recycle_then_restore_brings_back_the_newest_of_two_with_one_name() {
        use super::{recycle, restore, RecycleOutcome};
        let dir = scratch("twice");
        let file = dir.join("x.jpg");
        let mut handles = ["old", "new"].map(|text| {
            std::fs::write(&file, text).expect("seed");
            let outcome = recycle(&file).expect("recycle");
            // Bins record whole seconds.
            std::thread::sleep(std::time::Duration::from_millis(1100));
            match outcome {
                RecycleOutcome::Recycled(h) => Some(h),
                RecycleOutcome::Unfound | RecycleOutcome::Permanent => None,
            }
        });
        for (i, text) in [(1, "new"), (0, "old")] {
            let handle = handles[i].take();
            restore(handle.unwrap_or_else(|| panic!("no Undo for {text}"))).expect("restore");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
            std::fs::remove_file(&file).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("blaze_undelete_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn round_trip(dir: &std::path::Path) {
        use super::{recycle, restore, RecycleOutcome};
        use std::fs;
        let names = ["victim.txt", "IMG_0001.jpg", "IMG_0001.mov", "a.b.c.jpg"];
        let mut handles = Vec::new();
        for name in names {
            let file = dir.join(name);
            fs::write(&file, name).expect("seed");
            match recycle(&file).expect("recycle") {
                RecycleOutcome::Recycled(h) => handles.push(h),
                RecycleOutcome::Unfound | RecycleOutcome::Permanent => {
                    panic!("a temp-drive delete should recycle, not nuke: {name}")
                }
            }
            assert!(!file.exists(), "{name} left its original location");
        }
        for (name, handle) in names.into_iter().zip(handles).rev() {
            restore(handle).expect("restore from the trash");
            assert_eq!(
                fs::read_to_string(dir.join(name)).expect("restored under its own name"),
                name,
                "content survives the round trip"
            );
        }
        assert_eq!(fs::read_dir(dir).unwrap().count(), names.len());
    }

    /// Linux compares whole paths exactly, as opened or as resolved.
    #[test]
    fn a_trashed_file_is_matched_exactly_as_opened_or_resolved() {
        let entries = [
            ("/link/x.jpg", 5),
            ("/real/x.jpg", 9),
            ("/real/X.jpg", 11),
            ("/other/x.jpg", 12),
            ("/link/y.jpg", 13),
            ("/real/y.jpg", 13),
        ]
        .map(|(p, t)| (p.into(), t));
        let pick = |places: &[&str]| {
            let places: Vec<_> = places.iter().map(|&p| p.into()).collect();
            pick_trashed(&entries, &places)
        };
        assert_eq!(pick(&["/link/x.jpg", "/real/x.jpg"]), Some(1));
        assert_eq!(pick(&["/link/x.jpg"]), Some(0));
        assert_eq!(pick(&["/real/x.JPG"]), None);
        // Both deleted in the same second: either could be the file.
        assert_eq!(pick(&["/link/y.jpg", "/real/y.jpg"]), None);
        assert_eq!(pick(&[]), None);
    }

    /// A path reaches the shell without `\\?\`, and a share's long form as the share.
    #[cfg(windows)]
    #[test]
    fn a_long_path_reaches_the_shell_as_it_knows_it() {
        use std::path::Path;
        let shell =
            |p: &str| String::from_utf16_lossy(&super::windows_bin::shell_path(Path::new(p)));
        assert_eq!(
            shell(r"\\?\UNC\server\share\a.jpg"),
            "\\\\server\\share\\a.jpg\0"
        );
        assert_eq!(shell(r"\\?\C:\photos\a.jpg"), "C:\\photos\\a.jpg\0");
        assert_eq!(shell(r"C:\photos\a.jpg"), "C:\\photos\\a.jpg\0");
        assert_eq!(shell(r"\\server\share\a.jpg"), "\\\\server\\share\\a.jpg\0");
    }

    /// The pure decision: recycle unless a policy or the volume explicitly nukes.
    #[cfg(windows)]
    #[test]
    fn recycle_decision_covers_the_policy_matrix() {
        // No signals at all → recycle (the Windows default).
        assert!(recycle_decision(None, None));
        // Volume opts out of the bin → permanent.
        assert!(!recycle_decision(None, Some(true)));
        // Volume explicitly uses the bin → recycle.
        assert!(recycle_decision(None, Some(false)));
        // Group policy nukes everything, regardless of the per-volume value.
        assert!(!recycle_decision(Some(true), None));
        assert!(!recycle_decision(Some(true), Some(false)));
        // Policy present but not nuking → defer to the volume.
        assert!(recycle_decision(Some(false), None));
        assert!(!recycle_decision(Some(false), Some(true)));
    }
}

/// Undo from the Recycle Bin on Windows, against the tests' own bin (the real one is for the ARM64 VM).
#[cfg(all(test, windows))]
mod undo_tests {
    use super::{restore, test_trash};

    fn bin_file(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        dir.join(".test-trash").join(name)
    }

    /// A file that came back under the name while it was in the bin is never replaced: Undo says no, and both are kept.
    /// The shell's restore looked first and then moved with FOF_NO_UI, which answers yes to replacing.
    #[test]
    fn undo_never_replaces_what_came_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        std::fs::write(&file, b"ours").unwrap();
        let handle = test_trash(&file).unwrap().unwrap();
        std::fs::write(&file, b"theirs, synced back").unwrap();
        assert!(restore(handle).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"theirs, synced back");
        assert_eq!(
            std::fs::read(bin_file(dir.path(), "a.jpg")).unwrap(),
            b"ours"
        );
    }

    /// A name in the bin that's used again for another file: Undo brings back nothing of a stranger's.
    #[test]
    fn undo_brings_back_only_its_own_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        std::fs::write(&file, b"ours").unwrap();
        let handle = test_trash(&file).unwrap().unwrap();
        let entry = bin_file(dir.path(), "a.jpg");
        std::fs::remove_file(&entry).unwrap();
        std::fs::write(&entry, b"a stranger's").unwrap();
        assert_eq!(
            restore(handle).unwrap_err(),
            crate::quick_sort::NOT_IN_TRASH
        );
        assert!(!file.exists());
    }

    /// The rights of each item, as icacls lists them below `path`, with `path` itself named the same each time.
    fn rights(path: &std::path::Path) -> Vec<String> {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(["/T", "/Q"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).replace(&*path.to_string_lossy(), "<it>");
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect()
    }

    /// An item's access list as SDDL, read with the same long form the repair uses.
    fn sddl(path: &std::path::Path) -> String {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "advapi32")]
        extern "system" {
            fn GetNamedSecurityInfoW(
                name: *const u16,
                kind: i32,
                info: u32,
                owner: *mut *mut c_void,
                group: *mut *mut c_void,
                dacl: *mut *mut c_void,
                sacl: *mut *mut c_void,
                descriptor: *mut *mut c_void,
            ) -> u32;
            fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor: *mut c_void,
                revision: u32,
                info: u32,
                text: *mut *mut u16,
                length: *mut u32,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn LocalFree(memory: *mut c_void) -> *mut c_void;
        }
        let wide: Vec<u16> = crate::rename::long(path)
            .unwrap()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let (mut dacl, mut descriptor, mut text, mut n) = (
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0u32,
        );
        // SAFETY: a path that ends in a nul; what Windows hands back is freed once.
        unsafe {
            let got = GetNamedSecurityInfoW(
                wide.as_ptr(),
                1,
                4,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut descriptor,
            );
            assert_eq!(got, 0);
            assert!(
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    descriptor, 1, 4, &mut text, &mut n
                ) != 0
            );
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n as usize));
            LocalFree(text.cast());
            LocalFree(descriptor);
            s.trim_end_matches('\0').to_string()
        }
    }

    /// Past 260 letters: brought back with its rights, as the rename before it is (Rowan).
    #[test]
    fn undo_gives_back_the_rights_of_a_deep_photo() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        let deep = shared
            .join("d".repeat(100))
            .join("e".repeat(100))
            .join("f".repeat(60));
        std::fs::create_dir_all(&deep).unwrap();
        let photo = deep.join("photo.jpg");
        std::fs::write(&photo, b"x").unwrap();
        assert!(photo.as_os_str().len() > 260);
        icacls(&shared, &["/grant", "*S-1-1-0:(OI)(CI)(RX)"]);
        let me = std::env::var("USERNAME").unwrap();
        let bin = deep.join(".test-trash");
        std::fs::create_dir(&bin).unwrap();
        let long_bin = std::path::PathBuf::from(crate::rename::long(&bin).unwrap());
        icacls(
            &long_bin,
            &[
                "/inheritance:r",
                "/grant",
                &format!("{me}:(OI)(CI)F"),
                "/grant",
                "*S-1-5-18:(OI)(CI)F",
            ],
        );
        let before = sddl(&photo);
        assert!(before.contains("WD"), "Everyone may read it: {before}");
        let handle = test_trash(&photo).unwrap().unwrap();
        assert!(
            !sddl(&bin.join("photo.jpg")).contains("WD"),
            "the bin's rights"
        );
        restore(handle).unwrap();
        assert_eq!(sddl(&photo), before);
    }

    fn icacls(path: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "{}",
            String::from_utf8_lossy(&ok.stdout)
        );
    }

    /// The bin takes away what a file or folder inherited and gives it the bin's rights; a rename back kept those, so
    /// others who could read a photo couldn't after Undo (Armin). After Undo every item has the rights it had: a folder two
    /// levels deep, with a protected file and a file with a right of its own in it (Rowan).
    #[test]
    fn undo_gives_back_the_rights_it_had() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        let deep = shared.join("trip").join("day one");
        std::fs::create_dir_all(&deep).unwrap();
        for name in ["plain.jpg", "protected.jpg", "own.jpg"] {
            std::fs::write(deep.join(name), b"x").unwrap();
        }
        let me = std::env::var("USERNAME").unwrap();
        // Everyone may read what's in the shared folder; the bin is only for this person and the system.
        icacls(&shared, &["/grant", "*S-1-1-0:(OI)(CI)(RX)"]);
        let bin = shared.join(".test-trash");
        std::fs::create_dir(&bin).unwrap();
        icacls(
            &bin,
            &[
                "/inheritance:r",
                "/grant",
                &format!("{me}:(OI)(CI)F"),
                "/grant",
                "*S-1-5-18:(OI)(CI)F",
            ],
        );
        icacls(
            &deep.join("protected.jpg"),
            &["/inheritance:r", "/grant", &format!("{me}:F")],
        );
        icacls(&deep.join("own.jpg"), &["/grant", "*S-1-5-32-545:(R)"]);
        for item in [shared.join("trip"), shared.join("single.jpg")] {
            if !item.exists() {
                std::fs::write(&item, b"y").unwrap();
            }
            let before = rights(&item);
            assert!(before.iter().any(|l| l.contains("Everyone")), "{before:?}");
            let handle = test_trash(&item).unwrap().unwrap();
            let in_bin = rights(&bin.join(item.file_name().unwrap()));
            assert_ne!(in_bin, before, "the bin gave it its own rights");
            restore(handle).unwrap();
            assert_eq!(rights(&item), before);
        }
    }

    /// Brought back with its own content, and its record in the bin goes with it.
    #[test]
    fn undo_brings_it_back_and_its_record_goes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        std::fs::write(&file, b"ours").unwrap();
        let handle = test_trash(&file).unwrap().unwrap();
        let info = dir.path().join(".test-trash-info").join("a.jpg");
        assert!(info.is_file());
        restore(handle).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"ours");
        assert!(!bin_file(dir.path(), "a.jpg").exists());
        assert!(!info.exists());
    }
}
