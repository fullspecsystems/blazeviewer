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
        // A network or memory-card file system without it: look, then rename.
        Err(e) if unsupported(&e) => {
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, to)
        }
        result => result,
    }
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
    unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }.map_err(|_| io::Error::last_os_error())
}

/// A path Windows takes at any length. The standard library does this for its own calls.
#[cfg(windows)]
fn long(path: &Path) -> io::Result<std::ffi::OsString> {
    let full = std::path::absolute(path)?.into_os_string();
    let text = full.to_string_lossy();
    if full.len() < 248 || text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
        return Ok(full);
    }
    let mut long = std::ffi::OsString::from(if text.starts_with(r"\\") {
        r"\\?\UNC"
    } else {
        r"\\?\"
    });
    if text.starts_with(r"\\") {
        long.push(&text[1..]);
    } else {
        long.push(&full);
    }
    Ok(long)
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
}
