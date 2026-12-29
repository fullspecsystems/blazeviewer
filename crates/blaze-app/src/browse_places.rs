//! The places above Browse's folders (task #260): the user's own folders and the drives, as each system's file browser
//! has them. Explorer's Home, Desktop, Downloads, Documents, Pictures, Music and Videos, and its drives; on Linux the
//! home folder and the XDG user folders, and the mounted drives.
//!
//! Nothing here asks a drive anything: the folders come from the system's settings (the shell's known folders, or
//! `user-dirs.dirs`), and the drives from the list of drive letters and their kinds (or `/proc/self/mounts`). Whether a
//! folder is still there is found out when somebody goes to it, off the UI thread, as for any other folder.

use std::path::PathBuf;

/// What a place is, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Home,
    Folder,
    Drive,
    Removable,
    Network,
    #[cfg_attr(not(windows), allow(dead_code))] // Linux doesn't say which drive that is
    Disc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
}

/// The user's own folders, home first.
pub fn favorites() -> Vec<Place> {
    platform::favorites()
}

/// The drives there are now.
pub fn drives() -> Vec<Place> {
    platform::drives()
}

#[cfg(windows)]
mod platform {
    use super::{Kind, Place};
    use std::path::PathBuf;
    use windows::core::GUID;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDriveStringsW};
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, SHGetKnownFolderPath,
        KF_FLAG_DONT_VERIFY,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;

    fn known(id: &GUID) -> Option<PathBuf> {
        // SAFETY: the shell allocates the path, which is read and freed here. DONT_VERIFY: the folder isn't looked at.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let path = p.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(p.0 as *const _));
            path
        }
    }

    pub fn favorites() -> Vec<Place> {
        let mut out = Vec::new();
        if let Some(home) = known(&FOLDERID_Profile) {
            out.push(Place {
                name: "Home".into(),
                path: home,
                kind: Kind::Home,
            });
        }
        // In Explorer's order.
        for (name, id) in [
            ("Desktop", &FOLDERID_Desktop),
            ("Downloads", &FOLDERID_Downloads),
            ("Documents", &FOLDERID_Documents),
            ("Pictures", &FOLDERID_Pictures),
            ("Music", &FOLDERID_Music),
            ("Videos", &FOLDERID_Videos),
        ] {
            if let Some(path) = known(id) {
                out.push(Place {
                    name: name.into(),
                    path,
                    kind: Kind::Folder,
                });
            }
        }
        out
    }

    pub fn drives() -> Vec<Place> {
        let mut buf = vec![0u16; 512];
        // SAFETY: a buffer the call fills with the drives' roots, each ending in a nul.
        let n = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
        if n == 0 || n > buf.len() {
            return Vec::new();
        }
        buf[..n]
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|root| {
                let mut z = root.to_vec();
                z.push(0);
                // SAFETY: a root such as `C:\`, ending in a nul. Only the kind of drive, not what's on it.
                let kind = unsafe { GetDriveTypeW(windows::core::PCWSTR(z.as_ptr())) };
                let root = String::from_utf16_lossy(root);
                let letter = root.trim_end_matches('\\').to_string();
                let (words, kind) = match kind {
                    DRIVE_FIXED => ("Local Disk", Kind::Drive),
                    DRIVE_REMOVABLE => ("USB Drive", Kind::Removable),
                    DRIVE_REMOTE => ("Network Drive", Kind::Network),
                    DRIVE_CDROM => ("DVD Drive", Kind::Disc),
                    _ => return None,
                };
                Some(Place {
                    name: format!("{words} ({letter})"),
                    path: PathBuf::from(root),
                    kind,
                })
            })
            .collect()
    }
}

#[cfg(not(windows))]
mod platform {
    use super::Place;
    use std::path::PathBuf;

    pub fn favorites() -> Vec<Place> {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return Vec::new();
        };
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        super::user_dirs(&dirs, &home)
    }

    pub fn drives() -> Vec<Place> {
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        super::mounted(&mounts)
    }
}

/// The home folder and the XDG folders that `user-dirs.dirs` names, in Explorer's order. A folder that's the home
/// itself (as XDG writes one that isn't wanted) is left out.
#[cfg_attr(windows, allow(dead_code))]
fn user_dirs(text: &str, home: &std::path::Path) -> Vec<Place> {
    let mut out = vec![Place {
        name: "Home".into(),
        path: home.to_path_buf(),
        kind: Kind::Home,
    }];
    let named = |key: &str| {
        text.lines().find_map(|line| {
            let (k, v) = line.trim().split_once('=')?;
            if k.trim() != key {
                return None;
            }
            let v = v.trim().trim_matches('"');
            let path = match v.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None if v.starts_with('/') => PathBuf::from(v),
                None => return None,
            };
            (path != home).then_some(path)
        })
    };
    for (key, fallback) in [
        ("XDG_DESKTOP_DIR", "Desktop"),
        ("XDG_DOWNLOAD_DIR", "Downloads"),
        ("XDG_DOCUMENTS_DIR", "Documents"),
        ("XDG_PICTURES_DIR", "Pictures"),
        ("XDG_MUSIC_DIR", "Music"),
        ("XDG_VIDEOS_DIR", "Videos"),
    ] {
        if let Some(path) = named(key) {
            let name = path.file_name().map_or_else(
                || fallback.to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            out.push(Place {
                name,
                path,
                kind: Kind::Folder,
            });
        }
    }
    out
}

/// The drives in a mount table: the file system, and what's mounted where removable and network drives go.
#[cfg_attr(windows, allow(dead_code))]
fn mounted(table: &str) -> Vec<Place> {
    // The table writes a space and a few other characters as octal escapes.
    let unescape = |s: &str| {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                let digits: String = chars.clone().take(3).collect();
                if digits.len() == 3 && digits.chars().all(|d| ('0'..='7').contains(&d)) {
                    if let Ok(n) = u8::from_str_radix(&digits, 8) {
                        out.push(n as char);
                        chars.nth(2);
                        continue;
                    }
                }
            }
            out.push(c);
        }
        out
    };
    let mut out = Vec::new();
    for line in table.lines() {
        let mut fields = line.split_whitespace();
        let (Some(_), Some(at), Some(fs)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        let at = unescape(at);
        let network = matches!(
            fs,
            "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "fuse.sshfs" | "9p"
        );
        let kind = if at == "/" {
            Kind::Drive
        } else if ["/media/", "/run/media/", "/mnt/"]
            .iter()
            .any(|p| at.starts_with(p))
        {
            if network {
                Kind::Network
            } else {
                Kind::Removable
            }
        } else if network {
            Kind::Network
        } else {
            continue;
        };
        let name = if at == "/" {
            "File System".to_string()
        } else {
            std::path::Path::new(&at)
                .file_name()
                .map_or_else(|| at.clone(), |n| n.to_string_lossy().into_owned())
        };
        let place = Place {
            name,
            path: PathBuf::from(&at),
            kind,
        };
        if !out.contains(&place) {
            out.push(place);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_xdg_folders_come_in_explorers_order_under_their_own_names() {
        let text = r#"
# written by xdg-user-dirs-update
XDG_MUSIC_DIR="$HOME/Musik"
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_PICTURES_DIR="/data/photos"
XDG_VIDEOS_DIR="$HOME/"
XDG_TEMPLATES_DIR="$HOME/Templates"
"#;
        let home = Path::new("/home/someone");
        let names: Vec<_> = user_dirs(text, home)
            .into_iter()
            .map(|p| (p.name, p.path))
            .collect();
        assert_eq!(
            names,
            [
                ("Home".to_string(), home.to_path_buf()),
                ("Desktop".to_string(), home.join("Desktop")),
                ("Downloads".to_string(), home.join("Downloads")),
                ("photos".to_string(), PathBuf::from("/data/photos")),
                ("Musik".to_string(), home.join("Musik")),
            ],
            "Documents isn't named, and Videos is the home itself: neither is listed"
        );
    }

    #[test]
    fn a_mount_table_gives_the_file_system_and_the_drives_somebody_put_in() {
        let table = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
proc /proc proc rw 0 0
tmpfs /run tmpfs rw 0 0
/dev/sdb1 /media/someone/HOLIDAY\\040PHOTOS vfat rw 0 0
//nas/media /mnt/nas cifs rw 0 0
server:/export /srv/export nfs4 rw 0 0
/dev/sdb1 /media/someone/HOLIDAY\\040PHOTOS vfat rw 0 0
";
        let got: Vec<_> = mounted(table)
            .into_iter()
            .map(|p| (p.name, p.kind))
            .collect();
        assert_eq!(
            got,
            [
                ("File System".to_string(), Kind::Drive),
                ("HOLIDAY PHOTOS".to_string(), Kind::Removable),
                ("nas".to_string(), Kind::Network),
                ("export".to_string(), Kind::Network),
            ]
        );
    }
}
