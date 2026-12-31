//! What a file or folder may be opened by, after it has moved on one drive (Windows only; elsewhere a moved file keeps its
//! own rights, as Finder and file managers leave them). Explorer gives a moved item the inherited rights of its new folder;
//! a rename keeps those of the old one, so photos moved into a shared folder couldn't be opened by the others, and those
//! moved out of one stayed readable for them (Rowan, task #429). The Recycle Bin does the same on the way in, which Undo
//! puts right.

#[cfg(windows)]
use std::path::Path;

/// After a move on one drive: if the two folders pass on other rights, `to` takes those of its new folder, with all that's
/// in it, as Explorer does. Rights set on an item itself stay, and a protected item is left alone. When both pass on the
/// same, the usual case, nothing is done, so a folder of 100,000 photos moves as quickly as before. The move is done
/// whatever happens here: a failure is one line on the console, without names.
#[cfg(windows)]
pub(crate) fn after_a_move(from_folder: &Path, to: &Path) {
    let Some(to_folder) = to.parent() else {
        return;
    };
    // Only another name.
    if from_folder == to_folder || pass_on_the_same(from_folder, to_folder) {
        return;
    }
    if let Err(code) = inherit_from_folder(to) {
        eprintln!("move: the rights weren't taken from the new folder (error {code})");
    }
}

/// Whether both folders pass on the same. On a drive without rights neither has a list, which is the same as well.
///
/// It's asked once for all files of a move. On a server each look goes there and back a few times, and for thousands of photos that would be minutes.
#[cfg(windows)]
fn pass_on_the_same(a: &Path, b: &Path) -> bool {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    type Last = Option<(PathBuf, PathBuf, bool, Instant)>;
    thread_local! {
        static LAST: RefCell<Last> = const { RefCell::new(None) };
    }
    const HOLDS: Duration = Duration::from_secs(5);
    let known = LAST.with_borrow(|last| {
        let last = last.as_ref();
        let last = last.filter(|(x, y, _, at)| x == a && y == b && at.elapsed() < HOLDS);
        last.map(|last| last.2)
    });
    known.unwrap_or_else(|| {
        let same = passed_on(a) == passed_on(b);
        LAST.set(Some((a.into(), b.into(), same, Instant::now())));
        same
    })
}

#[cfg(not(windows))]
pub(crate) fn after_a_move(_: &std::path::Path, _: &std::path::Path) {}

/// What a folder passes on to what's in it: its entries that files or folders inherit (OI, CI), in SDDL, as a set, with
/// whether each was its own or inherited left out. `None`: no list (a drive without rights) or it couldn't be read.
#[cfg(windows)]
fn passed_on(folder: &Path) -> Option<std::collections::BTreeSet<String>> {
    let text = sddl(folder)?;
    let dacl = text.split_once("D:")?.1;
    let aces = dacl
        .split('(')
        .skip(1)
        .filter_map(|ace| ace.split(')').next());
    let set = aces
        .filter_map(|ace| {
            let mut parts: Vec<&str> = ace.split(';').collect();
            let flags = *parts.get(1)?;
            let inherits = flags.contains("OI") || flags.contains("CI");
            // "ID": inherited from above. That isn't what's passed on, which is the same either way.
            let kept: String = flags
                .as_bytes()
                .chunks(2)
                .filter(|f| *f != b"ID")
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect();
            parts[1] = &kept;
            inherits.then(|| parts.join(";"))
        })
        .collect();
    Some(set)
}

/// A folder's access list as SDDL, read with the long form of its path.
#[cfg(windows)]
fn sddl(path: &Path) -> Option<String> {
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
        .ok()?
        .encode_wide()
        .chain(Some(0))
        .collect();
    let (mut dacl, mut descriptor) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut text, mut n) = (std::ptr::null_mut(), 0u32);
    // SAFETY: a path that ends in a nul; what Windows hands back is freed once.
    unsafe {
        if GetNamedSecurityInfoW(
            wide.as_ptr(),
            1,
            4,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        ) != 0
        {
            return None;
        }
        let made = !dacl.is_null()
            && ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor, 1, 4, &mut text, &mut n,
            ) != 0;
        let out =
            made.then(|| String::from_utf16_lossy(std::slice::from_raw_parts(text, n as usize)));
        if made {
            LocalFree(text.cast());
        }
        LocalFree(descriptor);
        out.map(|s| s.trim_end_matches('\0').to_string())
    }
}

#[cfg(windows)]
/// The rights a file or folder inherits are taken again from the folder it's in now, and passed on to all that's in it;
/// those set on it stay. Not for one whose inheritance is switched off, nor on a drive without rights (FAT, exFAT),
/// where there's no list: set, an empty one would let everybody in. `Err`: Windows' error code.
pub(crate) fn inherit_from_folder(path: &Path) -> Result<(), u32> {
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

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use std::path::Path;

    pub(crate) fn icacls(path: &Path, args: &[&str]) {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    /// Everyone ("WD") may read what's in it.
    pub(crate) fn readable(path: &Path) -> bool {
        super::sddl(path).unwrap().contains(";;;WD)")
    }

    /// A folder others may read, and one only this person and the system may: what each passes on differs.
    pub(crate) fn two_folders(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let (shared, private) = (dir.join("shared"), dir.join("private"));
        std::fs::create_dir(&shared).unwrap();
        std::fs::create_dir(&private).unwrap();
        icacls(&shared, &["/grant", "*S-1-1-0:(OI)(CI)(RX)"]);
        let me = std::env::var("USERNAME").unwrap();
        icacls(
            &private,
            &[
                "/inheritance:r",
                "/grant",
                &format!("{me}:(OI)(CI)F"),
                "/grant",
                "*S-1-5-18:(OI)(CI)F",
            ],
        );
        (shared, private)
    }

    /// Moved into a folder others may read, a photo is readable for them, and moved out again it isn't (Rowan, #429).
    #[test]
    fn a_moved_photo_takes_the_rights_of_its_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, private) = two_folders(dir.path());
        let mine = private.join("a.jpg");
        std::fs::write(&mine, b"x").unwrap();
        assert!(!readable(&mine));
        let there = shared.join("a.jpg");
        crate::quick_sort::move_file(&mine, &there).unwrap();
        assert!(readable(&there), "the others may read it now");
        crate::quick_sort::move_file(&there, &mine).unwrap();
        assert!(!readable(&mine), "and not after it went back");
    }

    /// A new name can have a folder in it.
    #[test]
    fn a_photo_renamed_into_another_folder_takes_its_rights() {
        use crate::rename_batch::{Disk, Real};
        let dir = tempfile::tempdir().unwrap();
        let (shared, private) = two_folders(dir.path());
        let (mine, there) = (private.join("a.jpg"), shared.join("b.jpg"));
        std::fs::write(&mine, b"x").unwrap();
        Real.rename(&mine, &there).unwrap();
        assert!(readable(&there));
        Real.rename(&there, &mine).unwrap();
        assert!(!readable(&mine));
    }

    /// The answer for two folders is kept a while (Rowan: on a server each question is several round trips): a second
    /// and a third photo between the same two folders get the new folder's rights as well, and one moved back the old.
    #[test]
    fn every_photo_between_the_same_two_folders_gets_the_new_rights() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, private) = two_folders(dir.path());
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            let mine = private.join(name);
            std::fs::write(&mine, b"x").unwrap();
            let there = shared.join(name);
            crate::quick_sort::move_file(&mine, &there).unwrap();
            assert!(readable(&there), "{name}");
        }
        for name in ["a.jpg", "b.jpg"] {
            let back = private.join(name);
            crate::quick_sort::move_file(&shared.join(name), &back).unwrap();
            assert!(!readable(&back), "{name} back");
        }
    }

    /// How long the rights take for a folder of 10,000 files moved between two folders that pass on different ones: the
    /// one call on the worker after the rename. `cargo test -p blaze-app-core --lib rights_for_ten_thousand -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a timing, and 10,000 files on the drive"]
    fn rights_for_ten_thousand_files() {
        let dir = tempfile::tempdir().unwrap();
        let (shared, private) = two_folders(dir.path());
        let from = private.join("trip");
        for part in 0..10 {
            let sub = from.join(format!("day {part}"));
            std::fs::create_dir_all(&sub).unwrap();
            for n in 0..1000 {
                std::fs::write(sub.join(format!("{n:04}.jpg")), b"x").unwrap();
            }
        }
        let mut took = Vec::new();
        for round in 0..3 {
            let (a, b) = match round % 2 {
                0 => (&private, &shared),
                _ => (&shared, &private),
            };
            let (at, to) = (a.join("trip"), b.join("trip"));
            std::fs::rename(&at, &to).unwrap();
            // Another pair each time, so nothing is remembered from before.
            let began = std::time::Instant::now();
            super::after_a_move(a, &to);
            took.push(began.elapsed());
            let photo = to.join("day 9").join("0999.jpg");
            assert_eq!(readable(&photo), b == &shared, "round {round}");
        }
        eprintln!("10,000 files: {took:?}");
    }

    /// Two folders that pass on the same: nothing to do. A file with a right of its own keeps it, as Explorer leaves it.
    #[test]
    fn what_the_folders_pass_on_is_compared() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        assert_eq!(super::passed_on(&a), super::passed_on(&b));
        let (shared, private) = two_folders(dir.path());
        assert_ne!(super::passed_on(&shared), super::passed_on(&private));
        let own = private.join("own.jpg");
        std::fs::write(&own, b"x").unwrap();
        icacls(&own, &["/grant", "*S-1-5-32-545:(R)"]);
        let there = shared.join("own.jpg");
        crate::quick_sort::move_file(&own, &there).unwrap();
        let after = super::sddl(&there).unwrap();
        assert!(after.contains(";;;BU)"), "its own right stays: {after}");
        assert!(readable(&there));
    }
}
