//! Rename a file without ever replacing another one.
//!
//! `std::fs::rename` replaces the destination without a word, and looking first leaves a gap in
//! which another program, or a second Blaze, can put a file there. Each system has a rename that
//! refuses instead.

use std::io;
use std::path::Path;

/// Rename `from` to `to`. `AlreadyExists` when `to` is taken, and `CrossesDevices` when the two
/// are on different disks, as with a plain rename.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    match exclusive(from, to) {
        // A network or memory-card file system without it: look, then rename. Two that do so at once can both find the name free, and on a
        // memory card nearly always do (Fabio, 2026-12-29), so Blaze does it one at a time. What's left is another program, or a computer
        // elsewhere, that takes the same name in the same instant. Reserving it with an empty file would close that, too, but the empty file
        // would stay beside the photo when the card is pulled out, which happens far more often.
        Err(e) if unsupported(&e) => {
            let _turn = turn();
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, to)
        }
        result => result,
    }
}

/// Wait until no other thread and no other Blaze of this person looks and renames. It's the home folder that's locked, so nothing is left anywhere.
/// `None`: somebody has it for longer than a rename takes, or it can't be locked. Then it goes without.
fn turn() -> Option<std::fs::File> {
    use std::time::{Duration, Instant};
    let home = std::fs::File::open(std::env::home_dir()?).ok()?;
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match home.try_lock() {
            Ok(()) => return Some(home),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(_) => return None,
        }
    }
}

/// Whether `to` is `from` itself under other letters, on a disk that takes `IMG_1.JPG` and `img_1.jpg` for one name, or an accent
/// for the same one written in another way. Then a rename has nothing to replace.
pub fn respelled(from: &Path, to: &Path) -> bool {
    use unicode_normalization::UnicodeNormalization;
    let alike = |p: &Path| {
        let name = p.file_name()?.to_str()?;
        Some(name.nfc().collect::<String>().to_lowercase())
    };
    let same_folder = from.parent() == to.parent() && from.file_name() != to.file_name();
    same_folder && alike(from).is_some() && alike(from) == alike(to) && same_entry(from, to)
}

#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let of = |p: &Path| {
        std::fs::symlink_metadata(p)
            .ok()
            .map(|m| (m.dev(), m.ino()))
    };
    of(a).is_some() && of(a) == of(b)
}

#[cfg(not(unix))]
fn same_entry(a: &Path, b: &Path) -> bool {
    // It answers with the name as it's on the disk.
    let of = |p: &Path| std::fs::canonicalize(p).ok();
    of(a).is_some() && of(a) == of(b)
}

/// Why a file can't be called that, in words for the person. Whether the name is taken is another question.
pub fn name_trouble(name: &str) -> Option<&'static str> {
    let windows = cfg!(target_os = "windows");
    let bad: &[char] = match windows {
        true => &['<', '>', ':', '"', '/', '\\', '|', '?', '*'],
        false if cfg!(target_os = "macos") => &['/', ':'],
        false => &['/'],
    };
    if name.trim().is_empty() {
        return Some("Type a name.");
    }
    if name.contains(|c: char| bad.contains(&c) || c.is_control()) {
        return Some(match windows {
            true => "A name can't have any of these in it: < > : \" / \\ | ? *",
            false if cfg!(target_os = "macos") => "A name can't have a slash or a colon in it.",
            false => "A name can't have a slash in it.",
        });
    }
    if name.starts_with('.') {
        return Some("A file whose name begins with a dot is hidden.");
    }
    if name.len() > 255 {
        return Some("That name is too long.");
    }
    if windows && (name.ends_with(['.', ' ']) || reserved(name)) {
        return Some("Windows doesn't allow that name.");
    }
    None
}

/// The name somebody has typed, with the file's ending if they've left that out. A photo called "Ferry" is no photo any more, for no program. An ending is
/// only theirs when it's one that Blaze knows, or when Blaze didn't know the file before: "Day 1.5" has none.
pub(crate) fn with_ending(old: &str, typed: &str) -> String {
    let known = |name: &str| crate::video::classify_library_file(Path::new(name)).is_some();
    let ending = |name: &str| {
        let end = Path::new(name).extension()?.to_str()?.to_string();
        let packed = blaze_source::archive_kind(Path::new(name)).is_some();
        let double = packed
            && name
                .to_ascii_lowercase()
                .ends_with(&format!(".tar.{end}").to_ascii_lowercase());
        let from = name.len() - end.len() - if double { 4 } else { 0 };
        Some(name[from..].to_string()).filter(|e| !e.is_empty())
    };
    let Some(its) = ending(old) else {
        return typed.to_string();
    };
    // Nobody means what's after the last letter there, and Windows refuses it at the end of a name.
    let typed = typed.trim_end_matches(['.', ' ']);
    let theirs = ending(typed).is_some_and(|e| {
        e.eq_ignore_ascii_case(&its)
            || known(typed)
            || !known(old) && e.contains(char::is_alphabetic)
    });
    match theirs {
        true => typed.to_string(),
        false => format!("{typed}.{its}"),
    }
}

/// What the system calls a copy beside the first one: "a copy" and "a copy 2" in Finder, "a - Copy" and "a - Copy (2)" in Explorer.
pub(crate) fn twin_name(stem: &str, n: u32) -> String {
    if cfg!(target_os = "macos") {
        // A copy of a copy is the next one.
        let without = |s: &str| s.strip_suffix(" copy").map(str::to_string);
        let number = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let first = without(stem).or_else(|| without(number.strip_suffix(' ')?));
        let first = first.unwrap_or_else(|| stem.to_string());
        return match n {
            1 => format!("{first} copy"),
            n => format!("{first} copy {n}"),
        };
    }
    match (cfg!(target_os = "windows"), n) {
        (true, 1) => format!("{stem} - Copy"),
        (true, n) => format!("{stem} - Copy ({n})"),
        (false, 1) => format!("{stem} (copy)"),
        (false, n) => format!("{stem} (copy {n})"),
    }
}

/// Names that mean a device on Windows, with any ending.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |of: &str| {
        let rest = stem.strip_prefix(of);
        rest.is_some_and(|n| n.len() == 1 && ("1"..="9").contains(&n))
    };
    ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT")
}

#[cfg(unix)]
fn unsupported(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP | libc::EPERM)
    ) || e.raw_os_error() == Some(libc::EOPNOTSUPP)
}

#[cfg(windows)]
fn unsupported(_: &io::Error) -> bool {
    false
}

#[cfg(unix)]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (from, to) = (c(from)?, c(to)?);
    // SAFETY: two nul-terminated paths that outlive the call.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    // SAFETY: the same. The raw call, because older C libraries have no name for it.
    #[cfg(not(target_os = "macos"))]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    let (from, to) = (HSTRING::from(long(from)?), HSTRING::from(long(to)?));
    // SAFETY: two nul-terminated strings that outlive the call. Without flags it neither
    // replaces a file nor copies across disks.
    let moved = unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) };
    let Err(_) = moved else { return Ok(()) };
    let e = io::Error::last_os_error();
    // A file another program holds open without delete sharing fails with a sharing violation
    // before Windows looks at the drives. Across drives it is a copy's job anyway, which only
    // needs to read the file, so say so; on one drive it stays a refusal.
    const ERROR_SHARING_VIOLATION: i32 = 32;
    if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) && volume(&from) != volume(&to) {
        return Err(io::ErrorKind::CrossesDevices.into());
    }
    Err(e)
}

/// The root of the volume `path` is on (`C:\`, `\\server\share\`, a mount point), or `None` when
/// Windows can't tell. It works for a path that doesn't exist yet.
#[cfg(windows)]
fn volume(path: &windows::core::HSTRING) -> Option<Vec<u16>> {
    use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
    let mut root = [0u16; 1024];
    // SAFETY: a nul-terminated input and a buffer whose length is passed with it.
    unsafe { GetVolumePathNameW(path, &mut root) }.ok()?;
    let len = root.iter().position(|&c| c == 0).unwrap_or(root.len());
    // Drive letters compare without case, and a long path's `\\?\` (`\\?\UNC\` on a share)
    // names the same volume as the short form `long` leaves alone.
    let upper = |c: &u16| {
        if (0x61..=0x7A).contains(c) {
            c - 0x20
        } else {
            *c
        }
    };
    let root: Vec<u16> = root[..len].iter().map(upper).collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let plain: Vec<u16> = r"\\?\".encode_utf16().collect();
    Some(if root.starts_with(&unc) {
        // `\\?\UNC\server\share\` → `\\server\share\`.
        [&[0x5C_u16][..], &root[unc.len() - 1..]].concat()
    } else if root.starts_with(&plain) {
        root[plain.len()..].to_vec()
    } else {
        root
    })
}

/// A path Windows takes at any length. The standard library does this for its own calls.
/// Worked on as UTF-16, as Windows stores names, so a name that isn't valid Unicode survives.
#[cfg(windows)]
pub(crate) fn long(path: &Path) -> io::Result<std::ffi::OsString> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let full: Vec<u16> = std::path::absolute(path)?
        .as_os_str()
        .encode_wide()
        .collect();
    let starts = |prefix: &str| full.starts_with(&prefix.encode_utf16().collect::<Vec<_>>());
    if full.len() < 248 || starts(r"\\?\") || starts(r"\\.\") {
        return Ok(std::ffi::OsString::from_wide(&full));
    }
    // `\\server\share\…` becomes `\\?\UNC\server\share\…`; `D:\…` becomes `\\?\D:\…`.
    let (prefix, rest) = if starts(r"\\") {
        (r"\\?\UNC", &full[1..])
    } else {
        (r"\\?\", &full[..])
    };
    let mut long: Vec<u16> = prefix.encode_utf16().collect();
    long.extend_from_slice(rest);
    Ok(std::ffi::OsString::from_wide(&long))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_moves_a_file_and_never_replaces_one() {
        let dir = std::env::temp_dir().join(format!("blaze_rename_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let deep = dir.join("d".repeat(120)).join("e".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        for folder in [&dir, &deep] {
            let [a, b, c] = ["a.jpg", "b.jpg", "写真.jpg"].map(|n| folder.join(n));
            std::fs::write(&a, b"mine").unwrap();
            std::fs::write(&b, b"theirs").unwrap();
            // The system's own refusal, with nothing looked at first.
            assert_eq!(
                exclusive(&a, &b).unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            assert!(rename_no_replace(&a, &b).is_err());
            assert_eq!(std::fs::read(&a).unwrap(), b"mine");
            assert_eq!(std::fs::read(&b).unwrap(), b"theirs");
            rename_no_replace(&a, &c).unwrap();
            assert!(!a.exists());
            assert_eq!(std::fs::read(&c).unwrap(), b"mine");
        }
        let gone = rename_no_replace(&dir.join("none"), &dir.join("x")).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file held open by another program without delete sharing (an editor, a preview pane)
    /// can't be renamed, and Windows says so with a sharing violation before it notices the two
    /// paths are on different drives. Across drives that must still read as "crosses devices",
    /// so the caller copies instead: an Undo of a move to another drive then brings the original
    /// back and leaves the held copy. On one drive it stays a refusal.
    ///
    /// Needs a second fixed drive beside the temporary folder's; skipped (and said so) without.
    #[cfg(windows)]
    #[test]
    fn a_held_file_on_another_drive_reads_as_crossing_devices() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = std::env::temp_dir().join(format!("blaze_held_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let tmp_drive = tmp
            .to_string_lossy()
            .chars()
            .next()
            .unwrap()
            .to_ascii_uppercase();
        let other = ('C'..='Z')
            .filter(|d| *d != tmp_drive)
            .map(|d| std::path::PathBuf::from(format!(r"{d}:\")))
            // Only this computer's own. Ten of these folders stayed on a share that a test machine had as a drive (2026-12-30).
            .filter(|root| {
                use std::os::windows::ffi::OsStrExt;
                const FIXED: u32 = 3;
                let root: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
                // SAFETY: a drive's root that ends with a nul.
                let kind = unsafe {
                    windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(
                        root.as_ptr(),
                    ))
                };
                kind == FIXED
            })
            .find_map(|root| {
                let dir = root.join(format!("blaze_held_{}", std::process::id()));
                std::fs::create_dir_all(&dir).ok().map(|_| dir)
            });
        let Some(other) = other else {
            eprintln!("no second writable drive here: skipped");
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        };
        // Removed even if an assertion fails: the folders sit at the top of real drives.
        struct Cleanup(Vec<std::path::PathBuf>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for dir in &self.0 {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
        }
        let _cleanup = Cleanup(vec![other.clone(), tmp.clone()]);
        let held = other.join("a.jpg");
        std::fs::write(&held, b"sorted").unwrap();
        // Read and write sharing, not delete: what most programs that open a file do.
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&held)
            .unwrap();

        let across = exclusive(&held, &tmp.join("a.jpg")).unwrap_err();
        assert_eq!(across.kind(), io::ErrorKind::CrossesDevices, "{across:?}");
        let same = exclusive(&held, &other.join("b.jpg")).unwrap_err();
        assert_ne!(
            same.kind(),
            io::ErrorKind::CrossesDevices,
            "one drive: a plain refusal"
        );
        // The same with one path long enough to carry the `\\?\` prefix.
        let deep = other.join("d".repeat(250));
        std::fs::create_dir_all(&deep).unwrap();
        let same_long = exclusive(&held, &deep.join("b.jpg")).unwrap_err();
        assert_ne!(
            same_long.kind(),
            io::ErrorKind::CrossesDevices,
            "a long path on the same drive"
        );

        // And the move a sort's Undo makes copies it back, leaving the held one where it is.
        let back = tmp.join("a.jpg");
        let mode = crate::quick_sort::move_file(&held, &back).unwrap();
        assert_eq!(
            mode,
            crate::quick_sort::SortMode::Copy,
            "copied; the original stays"
        );
        assert_eq!(std::fs::read(&back).unwrap(), b"sorted");
        assert!(held.exists());

        drop(handle);
    }

    /// Long paths get the prefix that lifts the length limit: `\\?\` on a drive, `\\?\UNC\` on a
    /// share. Short ones, and ones that already have it, are left alone. A name Windows allows
    /// but Unicode doesn't (an unpaired surrogate) must come through intact.
    #[cfg(windows)]
    #[test]
    fn long_paths_get_the_prefix_for_their_kind() {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let deep = "f".repeat(260);
        let share = format!(r"\\server\share\{deep}\a.jpg");
        assert_eq!(
            long(Path::new(&share)).unwrap(),
            OsString::from(format!(r"\\?\UNC\server\share\{deep}\a.jpg"))
        );
        let drive = format!(r"D:\{deep}\a.jpg");
        assert_eq!(
            long(Path::new(&drive)).unwrap(),
            OsString::from(format!(r"\\?\D:\{deep}\a.jpg"))
        );
        for short in [r"\\server\share\a.jpg", r"D:\photos\a.jpg"] {
            assert_eq!(long(Path::new(short)).unwrap(), OsString::from(short));
        }
        let prefixed = format!(r"\\?\D:\{deep}\a.jpg");
        assert_eq!(
            long(Path::new(&prefixed)).unwrap(),
            OsString::from(&prefixed)
        );

        for base in [format!(r"\\server\share\{deep}\"), format!(r"D:\{deep}\")] {
            let mut name: Vec<u16> = OsString::from(&base).encode_wide().collect();
            name.extend([0xD800, u16::from(b'x')]); // a lone high surrogate, then "x"
            let path = OsString::from_wide(&name);
            let out: Vec<u16> = long(Path::new(&path)).unwrap().encode_wide().collect();
            assert!(out.ends_with(&name[1..]), "the name comes through intact");
        }
    }
}
