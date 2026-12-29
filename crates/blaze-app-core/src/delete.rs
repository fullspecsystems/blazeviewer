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
use std::path::PathBuf;

/// Why nothing in a photo library is deleted, moved or changed (task #256). US English.
pub const IN_PHOTO_LIBRARY: &str = "Blaze doesn't change files in an Apple photo library";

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
    /// The file is *not* in the bin — a bypass-the-bin volume permanently deleted it. No undo;
    /// the caller shows the permanent-delete icon rather than the misleading recycle one.
    /// (Windows/Linux only — macOS never silently nukes, so its [`recycle`] never returns this.)
    Permanent,
}

// ── Windows + FreeDesktop (Linux): restore via the `trash` crate's `os_limited` module ──

/// A restorable handle to a just-recycled file — the `trash` crate's [`trash::TrashItem`] on the
/// platforms that can list and restore the bin (Windows/Linux).
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
#[derive(Clone)]
pub struct RestoreHandle(trash::TrashItem);

/// Send `path` to the OS Recycle Bin / Trash and report whether it actually recycled to a
/// restorable bin. No confirmation — the deletion is reversible, mirroring Explorer's `Del`.
/// `Err` when the OS refused the trash operation (the caller then offers permanent delete).
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub fn recycle(path: &Path) -> Result<RecycleOutcome, String> {
    not_in_a_photo_library(path)?;
    #[cfg(windows)]
    let started = unix_now();
    // Before the delete: a link may not resolve once the file is gone.
    let places = recorded_places(path);
    trash::delete(path).map_err(|e| e.to_string())?;
    // Confirm the file actually reached a restorable bin: a bypass-the-bin volume that slipped
    // past `will_recycle` will have permanently deleted it, and there's nothing to restore.
    #[cfg(windows)]
    let found = find_trashed(&places, started);
    #[cfg(not(windows))]
    let found = find_trashed(&places);
    Ok(match found {
        Some(item) => RecycleOutcome::Recycled(RestoreHandle(item)),
        None => RecycleOutcome::Permanent,
    })
}

/// Restore a recycled file to its original location (Edit ▸ Undo). Errors if something now
/// occupies that path (`RestoreCollision`) or the item can't be restored.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
pub fn restore(handle: RestoreHandle) -> Result<(), String> {
    trash::os_limited::restore_all([handle.0]).map_err(|e| e.to_string())
}

/// The paths the bin may record for `path`: as opened, and with its folder resolved the way
/// `trash::delete` resolves it (a junction, symlink, `subst` drive or 8.3 name becomes the real
/// folder, without the `\\?\` prefix). The file itself is never followed if it is a link.
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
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

/// The newest Trash entry that was at one of `places`, if any. Scans the whole Trash.
#[cfg(all(unix, not(target_os = "macos")))]
fn find_trashed(places: &[PathBuf]) -> Option<trash::TrashItem> {
    let mut items = trash::os_limited::list().ok()?;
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

/// The Recycle Bin entry for the file that was at `places`, deleted no earlier than `started`
/// (Unix seconds).
/// The entry comes back under the file's real name: `restore_all` moves the file to
/// `TrashItem::name`, which the shell gives without its extension when Explorer hides those.
#[cfg(windows)]
fn find_trashed(places: &[PathBuf], started: i64) -> Option<trash::TrashItem> {
    let mut items = trash::os_limited::list().ok()?;
    let texts: Vec<[String; 3]> = items
        .iter()
        .map(|it| {
            [
                it.id.to_string_lossy().into_owned(),
                it.name.to_string_lossy().into_owned(),
                it.original_parent.to_string_lossy().into_owned(),
            ]
        })
        .collect();
    let entries: Vec<BinEntry> = texts
        .iter()
        .zip(&items)
        .map(|([id, name, parent], it)| BinEntry {
            id,
            name,
            parent,
            deleted: it.time_deleted,
        })
        .collect();
    let texts: Vec<_> = places.iter().map(|p| p.to_string_lossy()).collect();
    let texts: Vec<&str> = texts.iter().map(|p| p.as_ref()).collect();
    let hit = pick_binned(&entries, &texts, started)?;
    let mut item = items.swap_remove(hit);
    item.name = places.first()?.file_name()?.to_os_string();
    Some(item)
}

#[cfg(windows)]
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// One Recycle Bin entry as the shell lists it, as text so the matching runs on every platform.
#[cfg(any(windows, test))]
struct BinEntry<'a> {
    id: &'a str,
    name: &'a str,
    parent: &'a str,
    deleted: i64,
}

/// Which entry is the file that was at `places` until a delete that began at `started`?
/// `places` are paths to the same file, through different names for its folder.
///
/// The listed name is a display name: Explorer's "hide extensions" setting (on by default)
/// drops the extension, so `x.jpg` is listed as `x`, and `x.jpg.mov` as `x.jpg`. The bin's own
/// file name keeps the real extension (`$R1A2B3C.jpg`), so both have to agree. `None` when
/// nothing fits or two entries fit equally well: no Undo is better than the wrong file.
#[cfg(any(windows, test))]
fn pick_binned(entries: &[BinEntry], places: &[&str], started: i64) -> Option<usize> {
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let (_, file) = places.last()?.rsplit_once(['\\', '/'])?;
    let (stem, ext) = split_ext(file);
    let fits = |e: &BinEntry, listed: &str| {
        let stored = e.id.rsplit(['\\', '/']).next().unwrap_or_default();
        // The two clocks are read separately, so allow for a second ticking over between them.
        e.deleted >= started - 1
            && stored.starts_with("$R")
            && same(split_ext(stored).1, ext)
            && same(e.name, listed)
            && places
                .iter()
                .filter_map(|p| p.rsplit_once(['\\', '/']))
                .any(|(folder, _)| {
                    // A drive's root is listed as `D:\`.
                    same(e.parent.trim_end_matches(['\\', '/']), folder)
                })
    };
    // `None` when nothing is listed as `listed`, else the one newest entry, if only one is.
    let by = |listed: &str| {
        let hits = || (0..entries.len()).filter(|&i| fits(&entries[i], listed));
        let newest = hits().map(|i| entries[i].deleted).max()?;
        let mut last = hits().filter(|&i| entries[i].deleted == newest);
        Some(last.next().filter(|_| last.next().is_none()))
    };
    if stem == file {
        return by(file)?;
    }
    // Explorer lists every entry the same way. One listed without its extension shows that
    // extensions are hidden: an entry listed as our stem is then ours, and one listed as our whole
    // name is `x.jpg.jpg.jpg`'s. Without that, an entry listed by our stem may be another file
    // whose whole name it is (`x.jpg` beside our `x.jpg.jpg`).
    let hidden = entries.iter().any(|e| {
        let stored = e.id.rsplit(['\\', '/']).next().unwrap_or_default();
        let ext = split_ext(stored).1.to_lowercase();
        !ext.is_empty() && !e.name.to_lowercase().ends_with(&ext)
    });
    match (by(stem), by(file)) {
        (Some(ours), _) if hidden => ours,
        (None, Some(_)) if hidden => None,
        (Some(ours), None) | (None, Some(ours)) => ours,
        // Both fit, and nothing says which is which: no Undo rather than the wrong file.
        (Some(_), Some(_)) | (None, None) => None,
    }
}

/// Split a file name before its last dot, as the shell does: `.jpg` is all extension.
#[cfg(any(windows, test))]
fn split_ext(name: &str) -> (&str, &str) {
    name.split_at(name.rfind('.').unwrap_or(name.len()))
}

/// Where tests put what they trash: a folder beside the file. The real Trash is not for tests. A file
/// with "stuck" in its path is on a drive without one.
#[cfg(test)]
pub(crate) fn test_trash(path: &Path) -> Result<Option<RestoreHandle>, String> {
    if path.to_string_lossy().contains("stuck") || test_nobin(path) {
        return Err("no Trash here".into());
    }
    let to = path.with_file_name(".test-trash");
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let to = to.join(path.file_name().ok_or("no name")?);
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    return Ok(Some(RestoreHandle {
        original: path.to_path_buf(),
        trashed: to,
    }));
    #[cfg(not(target_os = "macos"))]
    Ok(None)
}

// ── macOS: no `os_limited` in the `trash` crate, so we drive `NSFileManager` ourselves ──

/// A restorable handle on macOS: the file's original location plus where it now lives inside the
/// Trash (from `trashItemAtURL:resultingItemURL:`). Undo moves `trashed` back to `original`.
#[cfg(target_os = "macos")]
#[derive(Clone)]
pub struct RestoreHandle {
    original: std::path::PathBuf,
    trashed: std::path::PathBuf,
}

/// Send `path` to the macOS Trash and return a restorable handle. macOS never silently
/// permanently deletes (a Trash it can't write *fails*), so a success is always `Recycled`.
/// `Err` when the OS refused (read-only / some network volumes) — the caller then offers a
/// permanent delete with confirmation.
#[cfg(target_os = "macos")]
pub fn recycle(path: &Path) -> Result<RecycleOutcome, String> {
    not_in_a_photo_library(path)?;
    let trashed = macos::trash_item(path)?;
    Ok(RecycleOutcome::Recycled(RestoreHandle {
        original: path.to_path_buf(),
        trashed,
    }))
}

/// Restore a trashed file (Edit ▸ Undo) by moving it from the Trash back to its original path.
/// Errors on a collision (something now occupies the original path) — matching the Windows/Linux
/// `RestoreCollision` behavior — leaving the file safely in the Trash.
#[cfg(target_os = "macos")]
pub fn restore(handle: RestoreHandle) -> Result<(), String> {
    // The Trash lives on the deleted file's own volume, so this is a same-volume atomic rename.
    crate::rename::rename_no_replace(&handle.trashed, &handle.original).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
mod macos {
    //! The macOS Trash FFI, quarantined here (like the Windows `win` module). `NSFileManager`'s
    //! `trashItemAtURL:resultingItemURL:` moves a file to the Trash *and* hands back where it
    //! landed — the piece the `trash` crate throws away — which is exactly what an in-app Undo
    //! needs to move it back. Runs on the host main thread for one photo, and on the Quick Sort
    //! worker for many (`NSFileManager`'s shared instance is fine with any thread).

    use objc2::rc::Retained;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    use std::path::{Path, PathBuf};

    /// Move `path` to the Trash, returning its resulting location inside the Trash.
    pub fn trash_item(path: &Path) -> Result<PathBuf, String> {
        objc2::rc::autoreleasepool(|_| {
            let src = NSString::from_str(&path.to_string_lossy());
            let url = NSURL::fileURLWithPath(&src);
            let fm = NSFileManager::defaultManager();
            let mut resulting: Option<Retained<NSURL>> = None;
            fm.trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
                .map_err(|e| e.localizedDescription().to_string())?;
            let resulting = resulting.ok_or("Trash returned no resulting URL")?;
            let path = resulting.path().ok_or("Trashed item URL has no path")?;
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
        GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_VALUE_TYPE,
    };

    const BITBUCKET_VOLUME: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\";
    const POLICIES_EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

    /// `Some(true)` if `path`'s volume will recycle, `Some(false)` if it bypasses the bin, `None`
    /// if we couldn't determine it (caller assumes recycling).
    pub fn will_recycle(path: &Path) -> Option<bool> {
        // Group policy forces permanent deletion for every volume when set — check it first so a
        // volume-GUID failure can't mask it.
        let policy_nuke = read_policy_nuke();
        if policy_nuke == Some(true) {
            return Some(false);
        }
        let guid = volume_guid(path)?;
        let volume_nuke = read_dword(
            HKEY_CURRENT_USER,
            &format!("{BITBUCKET_VOLUME}{guid}"),
            "NukeOnDelete",
        )
        .map(|v| v != 0);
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
    #[cfg(windows)]
    use super::recycle_decision;
    use super::{pick_binned, pick_trashed, BinEntry};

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
            super::restore(super::RestoreHandle { original, trashed })
        };
        std::os::unix::fs::symlink(dir.join("gone"), &original).unwrap();
        assert!(undo().is_err());
        assert!(original.is_symlink() && trashed.exists());
        std::fs::remove_file(&original).unwrap();
        undo().unwrap();
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "photo");
        std::fs::remove_dir_all(&dir).unwrap();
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
                RecycleOutcome::Permanent => None,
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
                RecycleOutcome::Permanent => {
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

    const BIN: &str = r"C:\$Recycle.Bin\S-1-5-21-1";

    /// Match `original` against `(stored file, listed name, original folder, deleted)` rows,
    /// for a delete that started at 100. Returns the stored file that would be restored.
    fn pick(original: &str, rows: &[(&str, &str, &str, i64)]) -> Option<String> {
        pick_at(&[original], rows)
    }

    fn pick_at(places: &[&str], rows: &[(&str, &str, &str, i64)]) -> Option<String> {
        let ids: Vec<String> = rows.iter().map(|r| format!(r"{BIN}\{}", r.0)).collect();
        let entries: Vec<BinEntry> = rows
            .iter()
            .zip(&ids)
            .map(|(&(_, name, parent, deleted), id)| BinEntry {
                id,
                name,
                parent,
                deleted,
            })
            .collect();
        pick_binned(&entries, places, 100).map(|i| rows[i].0.to_string())
    }

    #[test]
    fn a_binned_file_is_found_whether_or_not_extensions_are_hidden() {
        for listed in ["x.jpg", "x"] {
            let rows = [("$RAAAAAA.jpg", listed, r"C:\p", 100)];
            assert_eq!(pick(r"C:\p\x.jpg", &rows).as_deref(), Some("$RAAAAAA.jpg"));
        }
        // Several dots, and a file at the root of a drive.
        let rows = [("$RAAAAAA.jpg", "a.b.c", r"D:\", 100)];
        assert_eq!(
            pick(r"D:\a.b.c.jpg", &rows).as_deref(),
            Some("$RAAAAAA.jpg")
        );
        // No extension at all.
        let rows = [("$RAAAAAA", "x", r"C:\p", 100)];
        assert_eq!(pick(r"C:\p\x", &rows).as_deref(), Some("$RAAAAAA"));
    }

    #[test]
    fn a_file_opened_through_a_link_is_found_in_the_real_folder() {
        let places = [r"C:\link\x.jpg", r"D:\real\x.jpg"];
        let real = ("$RAAAAAA.jpg", "x", r"D:\real", 100);
        let opened = ("$RBBBBBB.jpg", "x", r"C:\link", 100);
        let other = ("$RCCCCCC.jpg", "x", r"D:\other", 100);
        assert_eq!(
            pick_at(&places, &[other, real]).as_deref(),
            Some("$RAAAAAA.jpg")
        );
        assert_eq!(pick_at(&places, &[opened]).as_deref(), Some("$RBBBBBB.jpg"));
        // One in each folder, deleted in the same second: either could be the file.
        assert_eq!(pick_at(&places, &[real, opened]), None);
        assert_eq!(pick_at(&places, &[other]), None);
        // The link points at the root of a drive.
        let root = ("$RAAAAAA.jpg", "x", r"D:\", 100);
        assert_eq!(
            pick_at(&[r"C:\link\x.jpg", r"D:\x.jpg"], &[root]).as_deref(),
            Some("$RAAAAAA.jpg")
        );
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

    #[test]
    fn a_live_photo_pair_listed_under_one_name_is_told_apart() {
        let rows = [
            ("$RAAAAAA.JPG", "IMG_1", r"C:\p", 100),
            ("$RBBBBBB.MOV", "IMG_1", r"C:\p", 100),
        ];
        assert_eq!(
            pick(r"C:\p\IMG_1.JPG", &rows).as_deref(),
            Some("$RAAAAAA.JPG")
        );
        assert_eq!(
            pick(r"C:\p\IMG_1.MOV", &rows).as_deref(),
            Some("$RBBBBBB.MOV")
        );
        assert_eq!(pick(r"C:\p\IMG_1.HEIC", &rows), None);
    }

    #[test]
    fn folder_and_case_are_compared_the_windows_way() {
        let rows = [
            ("$RAAAAAA.jpg", "x", r"C:\other", 105),
            ("$RBBBBBB.JPG", "X", r"c:\P\Été", 100),
        ];
        assert_eq!(
            pick(r"C:\p\été\x.jpg", &rows).as_deref(),
            Some("$RBBBBBB.JPG")
        );
        assert_eq!(pick(r"C:\p\x.jpg", &rows), None);
    }

    /// With extensions hidden `x.jpg.mov` is listed as `x.jpg`: the right name on the wrong file.
    #[test]
    fn a_listed_name_alone_never_restores_another_file() {
        let mov = ("$RAAAAAA.mov", "x.jpg", r"C:\p", 101);
        assert_eq!(pick(r"C:\p\x.jpg", &[mov]), None);
        // `x.jpg.jpg` is listed as `x.jpg` beside the real one, listed as `x`.
        let double = ("$RBBBBBB.jpg", "x.jpg", r"C:\p", 101);
        let real = ("$RCCCCCC.jpg", "x", r"C:\p", 100);
        assert_eq!(
            pick(r"C:\p\x.jpg", &[mov, double, real]).as_deref(),
            Some("$RCCCCCC.jpg")
        );
        assert_eq!(
            pick(r"C:\p\x.jpg.jpg", &[mov, double, real]).as_deref(),
            Some("$RBBBBBB.jpg")
        );
        // A stored name that isn't the bin's own `$R` form proves nothing.
        assert_eq!(pick(r"C:\p\x.jpg", &[("x.jpg", "x", r"C:\p", 100)]), None);
    }

    /// With extensions shown, `x.jpg` and then `x.jpg.jpg` deleted in the same second: the stem of
    /// the second is the first's whole name. Nothing in the names says which entry is which.
    #[test]
    fn two_names_that_could_be_each_other_offer_no_undo() {
        let first = ("$RAAAAAA.jpg", "x.jpg", r"C:\p", 100);
        let second = ("$RBBBBBB.jpg", "x.jpg.jpg", r"C:\p", 100);
        assert_eq!(pick(r"C:\p\x.jpg.jpg", &[first, second]), None);
        // An entry listed without its extension shows that extensions are hidden, for every entry:
        // `x.jpg` is then the double one, and a full name is another file's.
        let hidden = ("$RCCCCCC.png", "y", r"C:\q", 10);
        assert_eq!(
            pick(r"C:\p\x.jpg.jpg", &[first, second, hidden]).as_deref(),
            Some("$RAAAAAA.jpg")
        );
        assert_eq!(pick(r"C:\p\x.jpg.jpg", &[second, hidden]), None);
    }

    #[test]
    fn only_this_delete_counts_and_a_tie_offers_no_undo() {
        let old = ("$RAAAAAA.jpg", "x", r"C:\p", 50);
        let new = ("$RBBBBBB.jpg", "x", r"C:\p", 100);
        let twin = ("$RCCCCCC.jpg", "x", r"C:\p", 100);
        assert_eq!(
            pick(r"C:\p\x.jpg", &[old, new]).as_deref(),
            Some("$RBBBBBB.jpg")
        );
        // The bin was bypassed, and an older photo of the same name is still in it.
        assert_eq!(pick(r"C:\p\x.jpg", &[old]), None);
        assert_eq!(pick(r"C:\p\x.jpg", &[new, twin]), None);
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
