//! The places above Browse's folders (task #260): the user's own folders and the drives, as each system's file browser
//! has them. Explorer's Home, Desktop, Downloads, Documents, Pictures, Music and Videos, and its drives; on Linux the
//! home folder and the XDG user folders, and the mounted drives.
//!
//! The thread that draws asks no drive anything: the folders come from the system's settings (the shell's known folders,
//! or `user-dirs.dirs`), and the drives from the list of drive letters (or `/proc/self/mounts`). A drive's kind and name
//! are asked on a thread of their own (task #403). Whether a folder is still there is found out when somebody goes to it,
//! off the UI thread, as for any other folder.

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

/// A drive came or went: what's in the drives is asked about again at the next look, not after a while.
pub fn drives_changed() {
    platform::drives_changed();
}

/// What wakes the app's loop when the survey's thread has learnt something of the drives, so that the sidebar shows it
/// without waiting for somebody to move the mouse. Set once.
static WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

pub fn wake_with(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
}

#[cfg_attr(not(windows), allow(dead_code))]
fn wake() {
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

/// Another number whenever what's known of the drives changed (a card put in, a name read): the sidebar is drawn again.
pub fn drives_version() -> u64 {
    platform::drives_version()
}

/// The drives in this computer, where the address bar may offer folders before somebody has gone there (task #380): the
/// fixed ones only. A network drive or a USB stick isn't woken by somebody typing. On Windows the drives are known once
/// the survey has asked: tell the core again when [`drives_version`] moves.
pub fn own_drives() -> Vec<std::path::PathBuf> {
    let mut own: Vec<std::path::PathBuf> = drives()
        .into_iter()
        .filter(|d| d.kind == Kind::Drive)
        .map(|d| d.path)
        .collect();
    if cfg!(unix) && !own.iter().any(|p| p.as_os_str() == "/") {
        own.insert(0, std::path::PathBuf::from("/"));
    }
    own
}

#[cfg(windows)]
mod platform {
    use super::{Kind, Place};
    use std::path::PathBuf;
    use windows::core::GUID;
    use windows::Win32::Storage::FileSystem::GetLogicalDriveStringsW;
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
            // By the folder's own name, as File Explorer shows it, with its icon: Explorer's "Home" is a page of its own,
            // and this is the folder (JD, 2026-12-31).
            let name = home.file_name().map(|n| n.to_string_lossy().into_owned());
            out.push(Place {
                name: name.unwrap_or_else(|| "Home".into()),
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
        let mut roots = Vec::new();
        let listed = buf[..n]
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|root| {
                let root = String::from_utf16_lossy(root);
                roots.push(root.clone());
                // The kind of drive, as the survey's thread asked it: a drive isn't listed before it's known, which takes
                // a moment at the first look.
                let kind = survey::kind(&root)?;
                let letter = root.trim_end_matches('\\').to_string();
                let (words, kind) = match kind {
                    DRIVE_FIXED => ("Local Disk", Kind::Drive),
                    DRIVE_REMOVABLE => ("USB Drive", Kind::Removable),
                    DRIVE_REMOTE => ("Network Drive", Kind::Network),
                    DRIVE_CDROM => ("DVD Drive", Kind::Disc),
                    _ => return None,
                };
                // What's in it, as far as the survey knows. A slot or a disc drive with nothing in it isn't listed, as
                // File Explorer hides empty drives (JD: "This PC shows C: and D: and nothing else").
                let seen = survey::seen(&root);
                if matches!(kind, Kind::Removable | Kind::Disc) && !matches!(seen, Some(Some(_))) {
                    return None;
                }
                let name = match seen.flatten().filter(|label| !label.is_empty()) {
                    Some(label) => format!("{label} ({letter})"),
                    None => format!("{words} ({letter})"),
                };
                Some(Place {
                    name,
                    path: PathBuf::from(root),
                    kind,
                })
            })
            .collect();
        survey::ask_soon(&roots);
        listed
    }

    pub fn drives_version() -> u64 {
        survey::version()
    }

    pub fn drives_changed() {
        survey::forget_when();
    }

    /// What's in each drive, and its name, asked on a thread of its own: never by the thread that draws (a card reader or
    /// a disc drive can take a while to say it's empty). Network drives aren't asked, so that none is woken for a name.
    mod survey {
        use std::collections::HashMap;
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};

        // kernel32's own, declared here rather than with another feature of the windows crate for one call.
        #[link(name = "kernel32")]
        extern "system" {
            fn SetThreadErrorMode(new: u32, old: *mut u32) -> i32;
        }
        const SEM_FAILCRITICALERRORS: u32 = 0x0001;
        const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;

        #[derive(Default)]
        struct Survey {
            /// By root: `Some(label)` with something in it (the label may be empty), `None` when it's empty.
            seen: HashMap<String, Option<String>>,
            /// By root: the kind of drive (`GetDriveTypeW`).
            kinds: HashMap<String, u32>,
            version: u64,
            asking: bool,
            asked: Option<Instant>,
        }

        static SURVEY: Mutex<Option<Survey>> = Mutex::new(None);

        /// Asked again at most this often, while the sidebar is drawn: a card put in shows up in a few seconds.
        const AGAIN: Duration = Duration::from_secs(5);

        pub fn kind(root: &str) -> Option<u32> {
            let s = SURVEY.lock().ok()?;
            s.as_ref()?.kinds.get(root).copied()
        }

        pub fn seen(root: &str) -> Option<Option<String>> {
            let s = SURVEY.lock().ok()?;
            s.as_ref()?.seen.get(root).cloned()
        }

        /// Asked again at the next look.
        pub fn forget_when() {
            if let Ok(mut s) = SURVEY.lock() {
                if let Some(s) = s.as_mut() {
                    s.asked = None;
                }
            }
        }

        pub fn version() -> u64 {
            SURVEY
                .lock()
                .ok()
                .and_then(|s| s.as_ref().map(|s| s.version))
                .unwrap_or(0)
        }

        /// These drives asked on a thread, unless that's being done or was just done: each one's kind, and what's in the
        /// ones that aren't network drives.
        pub fn ask_soon(roots: &[String]) {
            {
                let Ok(mut s) = SURVEY.lock() else {
                    return;
                };
                let s = s.get_or_insert_with(Survey::default);
                if s.asking || s.asked.is_some_and(|at| at.elapsed() < AGAIN) {
                    return;
                }
                s.asking = true;
            }
            let roots = roots.to_vec();
            let started = std::thread::Builder::new()
                .name("drive-survey".into())
                .spawn(move || {
                    let kinds: HashMap<String, u32> = roots
                        .into_iter()
                        .map(|root| {
                            let kind = kind_of(&root);
                            (root, kind)
                        })
                        .collect();
                    let seen: HashMap<String, Option<String>> = kinds
                        .iter()
                        .filter(|(_, kind)| **kind != super::DRIVE_REMOTE)
                        .map(|(root, _)| (root.clone(), label_of(root)))
                        .collect();
                    let mut learnt = false;
                    if let Ok(mut s) = SURVEY.lock() {
                        let s = s.get_or_insert_with(Survey::default);
                        if s.seen != seen || s.kinds != kinds {
                            s.seen = seen;
                            s.kinds = kinds;
                            s.version += 1;
                            learnt = true;
                        }
                        s.asking = false;
                        s.asked = Some(Instant::now());
                    }
                    if learnt {
                        crate::browse_places::wake();
                    }
                });
            if started.is_err() {
                if let Ok(mut s) = SURVEY.lock() {
                    if let Some(s) = s.as_mut() {
                        s.asking = false;
                    }
                }
            }
        }

        /// The kind of drive. Only its kind, not what's on it.
        fn kind_of(root: &str) -> u32 {
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            // SAFETY: a root such as `C:\`, ending in a nul.
            unsafe { GetDriveTypeW(windows::core::PCWSTR(wide.as_ptr())) }
        }

        /// The drive's name, or `None` when there's nothing in it. No "Insert a disk" box.
        fn label_of(root: &str) -> Option<String> {
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            let mut name = [0u16; 261];
            // SAFETY: a root ending in a nul, a buffer for the name, and this thread's own error mode, put back after.
            unsafe {
                let mut old = 0u32;
                SetThreadErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX, &mut old);
                let found = GetVolumeInformationW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    Some(&mut name),
                    None,
                    None,
                    None,
                    None,
                )
                .is_ok();
                SetThreadErrorMode(old, std::ptr::null_mut());
                let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                found.then(|| String::from_utf16_lossy(&name[..n]))
            }
        }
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
        let dirs = blaze_app_core::user_folders::xdg_config(&home);
        super::user_dirs(&dirs, &home)
    }

    pub fn drives_changed() {}

    /// Nothing is asked on a thread here: the mounts are read as they are.
    pub fn drives_version() -> u64 {
        0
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
    let named = |key: &str| blaze_app_core::user_folders::xdg_dir(text, home, key);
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
