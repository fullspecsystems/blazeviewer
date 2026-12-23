//! Room on the disk. Photos keeps what it downloads for us, and only makes room again when it wants
//! to, so browsing leaves a nearly full disk alone.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Less than this, and nothing is downloaded just for looking.
const ENOUGH: u64 = 5_000_000_000;

/// Whether there's room on the disk with the home folder, where the library is unless someone has
/// moved it. PhotoKit doesn't say where that is. The other disks don't count: a Time Machine disk is
/// always nearly full.
pub(crate) fn enough() -> bool {
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/".into());
    is_enough(free(Path::new(&home)))
}

/// Not knowing is no.
fn is_enough(free: Option<u64>) -> bool {
    free.is_some_and(|free| free >= ENOUGH)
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
        assert!(is_enough(Some(ENOUGH)));
        assert!(!is_enough(Some(ENOUGH - 1)));
        assert!(!is_enough(None));
        assert_eq!(free(Path::new("/no/such/place")), None);
        let here = free(&std::env::temp_dir()).unwrap();
        assert!(here > 1_000_000 && here < 1 << 60, "{here}");
    }
}
