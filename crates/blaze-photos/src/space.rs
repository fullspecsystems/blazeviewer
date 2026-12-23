//! Room on the disk. Photos keeps what it downloads for us, and only makes room again when it wants
//! to, so browsing leaves a nearly full disk alone.

use blaze_app_core::library_fetch::DiskSpace;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Less than this, and no whole photo is downloaded just for looking (the owner's decision). macOS
/// seems to clear space from about 12 GB free until it has about 15, and downloading at the same time
/// would work against it (`.taskmaster/docs/icloud-photos-storage.md`).
const ENOUGH: u64 = 16_000_000_000;
/// From here on, Blaze needn't be choosy: at some 4 MB a photo, that's room for more than 10,000.
const PLENTY: u64 = 50_000_000_000;

/// How much room there is on the disk with the home folder, where the library is unless someone has
/// moved it. PhotoKit doesn't say where that is. The other disks don't count: a Time Machine disk is
/// always nearly full.
pub(crate) fn left() -> DiskSpace {
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/".into());
    rate(free(Path::new(&home)))
}

/// Not knowing counts as nearly full.
fn rate(free: Option<u64>) -> DiskSpace {
    match free {
        Some(free) if free >= PLENTY => DiskSpace::Plenty,
        Some(free) if free >= ENOUGH => DiskSpace::Fair,
        _ => DiskSpace::Low,
    }
}

/// What's really free, without what macOS could clear away. `None` when it can't be told.
fn free(at: &Path) -> Option<u64> {
    let at = CString::new(at.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a path that ends in a zero, and room for the answer, which is only read when there
    // is one.
    let info = unsafe {
        if libc::statfs(at.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        info.assume_init()
    };
    Some(info.f_bavail * u64::from(info.f_bsize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_full_disk_is_left_alone() {
        assert_eq!(rate(Some(PLENTY)), DiskSpace::Plenty);
        assert_eq!(rate(Some(PLENTY - 1)), DiskSpace::Fair);
        assert_eq!(rate(Some(ENOUGH)), DiskSpace::Fair);
        assert_eq!(rate(Some(ENOUGH - 1)), DiskSpace::Low);
        assert_eq!(rate(None), DiskSpace::Low);
        assert_eq!(free(Path::new("/no/such/place")), None);
        let here = free(&std::env::temp_dir()).unwrap();
        assert!(here > 1_000_000 && here < 1 << 60, "{here}");
    }
}
