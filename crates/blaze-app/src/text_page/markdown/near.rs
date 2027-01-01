//! Whether a file can be read without asking anybody else, so that looking at a page downloads nothing.
//!
//! Windows marks a file that's only in the cloud. Linux has no such mark: rclone and others mount a server as a folder, and reading there
//! is what downloads. So on Linux only the disks of this computer count, and what isn't known counts as far away.

use std::fs::Metadata;
use std::path::Path;

/// On a worker.
pub fn is_here(file: &Path, about: &Metadata) -> bool {
    !blaze_app_core::is_only_in_the_cloud(about) && is_on_a_disk(file, about)
}

#[cfg(not(target_os = "linux"))]
fn is_on_a_disk(_: &Path, _: &Metadata) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn is_on_a_disk(file: &Path, about: &Metadata) -> bool {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) else {
        return false;
    };
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` ends in a zero, and `info` is read only when the call has filled it.
    let kind = unsafe {
        if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
            return false;
        }
        info.assume_init().f_type as u32
    };
    let device = (libc::major(about.dev()), libc::minor(about.dev()));
    let mounts = || std::fs::read("/proc/self/mountinfo").unwrap_or_default();
    is_a_disk(kind, device, mounts)
}

/// `kind`: what `statfs` says. `mounts`: the system's list, which tells an NTFS disk from a server when FUSE has both.
#[cfg(any(target_os = "linux", test))]
fn is_a_disk(kind: u32, (major, minor): (u32, u32), mounts: impl Fn() -> Vec<u8>) -> bool {
    /// ext2 to ext4, Btrfs, XFS, ZFS, F2FS, bcachefs, JFS, ReiserFS and NILFS. FAT, exFAT and two for NTFS. HFS and HFS+. Discs and packed
    /// disks: ISO 9660, UDF, SquashFS and EROFS. In memory: tmpfs and ramfs. On top of another: overlayfs and eCryptfs.
    const DISKS: [u32; 24] = [
        0xEF53,
        0x9123_683E,
        0x5846_5342,
        0x2FC1_2FC1,
        0xF2F5_2010,
        0xCA45_1A4E,
        0x3153_464A,
        0x5265_4973,
        0x3434,
        0x4D44,
        0x2011_BAB0,
        0x7366_746E,
        0x5346_544E,
        0x4244,
        0x482B,
        0x9660,
        0x1501_3346,
        0x7371_7368,
        0xE0F5_E1E2,
        0x0102_1994,
        0x8584_58F6,
        0x794C_7630,
        0xF15F,
        0x4858,
    ];
    const FUSE: u32 = 0x6573_5546;
    if kind != FUSE {
        return DISKS.contains(&kind);
    }
    let device = format!("{major}:{minor}");
    let mounts = mounts();
    mounts.split(|b| *b == b'\n').any(|line| {
        let mut words = line.split(|b| *b == b' ');
        // After the third word come the places, and after a dash the kind.
        words.nth(2) == Some(device.as_bytes())
            && words.by_ref().any(|w| w == b"-")
            && words.next() == Some(b"fuseblk")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_isnt_a_disk() {
        let none = || panic!("nobody has to look at the list");
        for disk in [0xEF53, 0x9123_683E, 0x5846_5342, 0x4D44, 0x0102_1994] {
            assert!(is_a_disk(disk, (8, 1), none), "{disk:x}");
        }
        // NFS, CIFS, SMB 2, 9P, Ceph, AFS, and one that nobody knows.
        for server in [
            0x6969,
            0xFF53_4D42,
            0xFE53_4D42,
            0x0102_1997,
            0x00C3_6400,
            0x5346_414F,
            1,
        ] {
            assert!(!is_a_disk(server, (0, 40), none), "{server:x}");
        }
    }

    #[test]
    fn fuse_has_disks_and_servers() {
        const FUSE: u32 = 0x6573_5546;
        let list = b"22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n\
            90 22 8:17 / /media/me/A\\040stick rw,nosuid shared:50 - fuseblk /dev/sdb1 rw,user_id=0\n\
            91 22 0:51 / /home/me/cloud rw,nosuid - fuse.rclone drive: rw,user_id=1000\n\
            92 22 0:52 / /home/me/fuseblk rw - fuse.sshfs fuseblk rw\n";
        let disk = |device| is_a_disk(FUSE, device, || list.to_vec());
        assert!(disk((8, 17)));
        assert!(!disk((0, 51)) && !disk((0, 52)) && !disk((0, 5)));
        assert!(!is_a_disk(FUSE, (8, 17), Vec::new), "no list");
    }
}
