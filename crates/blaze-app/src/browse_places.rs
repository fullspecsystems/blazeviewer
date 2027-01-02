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
    /// A network drive that Windows remembers and that isn't connected now (task #432). Nothing of it can be read.
    #[cfg_attr(not(windows), allow(dead_code))]
    Away,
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

/// Where a mapped drive that's away is, as Windows remembers it: `\\attic\photos`.
#[cfg(windows)]
pub fn address_of(root: &std::path::Path) -> Option<String> {
    platform::address_of(root)
}

/// Where the network drives lead, for the core, which knows by it that a pinned folder is on one that isn't connected (task #432). `None` until that has been looked
/// at: nobody says before then that something is away.
pub fn shares() -> Option<blaze_app_core::app_core_impl::browse_shares::Drives> {
    platform::shares()
}

/// What a pinned folder is called. A share of GNOME's file manager has a folder that's called for the program, not for people.
pub fn pin_name(pin: &std::path::Path) -> String {
    let named = share(pin).map(|share| share.name);
    let named = named.or_else(|| Some(pin.file_name()?.to_string_lossy().into_owned()));
    named.unwrap_or_else(|| pin.display().to_string())
}

/// The drives there are, with what's known of the mapped ones: a connected one is called what its share is, and one that's only remembered is in the list as well, as
/// away. `roots`: every letter that's taken, so a stick with a remembered drive's letter stays a stick. `leads_to`: where a connected one leads.
#[cfg_attr(not(windows), allow(dead_code))]
fn with_mapped(
    drives: Vec<Place>,
    roots: &[String],
    leads_to: impl Fn(&std::path::Path) -> Option<String>,
    remembered: &[crate::network_drive::Mapped],
) -> Vec<Place> {
    let named = |mut place: Place| {
        if let (Kind::Network, Some(at)) = (place.kind, leads_to(&place.path)) {
            place.name = crate::network_drive::name(&at, &place.path.to_string_lossy());
        }
        place
    };
    let away = remembered
        .iter()
        .filter(|drive| !roots.contains(&drive.root));
    let away = away.map(|drive| Place {
        name: crate::network_drive::name(&drive.at, &drive.root),
        path: PathBuf::from(&drive.root),
        kind: Kind::Away,
    });
    let mut all: Vec<Place> = drives.into_iter().map(named).chain(away).collect();
    // By letter, as File Explorer has them.
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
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

    /// Every letter that's taken: `C:\`.
    fn roots() -> Vec<String> {
        let mut buf = vec![0u16; 512];
        // SAFETY: a buffer the call fills with the drives' roots, each ending in a nul.
        let n = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
        // None, if it would need a larger one.
        let all = buf.get(..n).unwrap_or_default().split(|&c| c == 0);
        let all = all.filter(|root| !root.is_empty());
        all.map(String::from_utf16_lossy).collect()
    }

    pub fn drives() -> Vec<Place> {
        let roots = roots();
        let listed: Vec<Place> = roots
            .iter()
            .filter_map(|root| {
                // The kind of drive, as the survey's thread asked it: a drive isn't listed before it's known, which takes
                // a moment at the first look.
                let kind = survey::kind(root)?;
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
                let seen = survey::seen(root);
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
        let leads_to = |root: &std::path::Path| survey::leads_to(&root.to_string_lossy());
        super::with_mapped(listed, &roots, leads_to, &survey::remembered())
    }

    pub fn shares() -> Option<blaze_app_core::app_core_impl::browse_shares::Drives> {
        survey::shares()
    }

    pub fn address_of(root: &std::path::Path) -> Option<String> {
        let root = root.to_string_lossy();
        let all = survey::remembered();
        all.into_iter().find(|d| d.root == root).map(|d| d.at)
    }

    pub fn drives_version() -> u64 {
        survey::version()
    }

    pub fn drives_changed() {
        survey::forget_when();
        survey::ask_soon(&roots());
    }

    /// What's in each drive, and its name, asked on a thread of its own: never by the thread that draws (a card reader or
    /// a disc drive can take a while to say it's empty). Network drives aren't asked, so that none is woken for a name: where they lead, connected or only remembered,
    /// Windows has in its own notes (task #432).
    mod survey {
        use crate::network_drive::{self, Mapped};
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
            /// By root: where a connected network drive leads.
            leads: HashMap<String, String>,
            /// The mapped drives that Windows remembers, connected or not.
            remembered: Vec<Mapped>,
            version: u64,
            asking: bool,
            /// Something changed while it was asked, so what it hears may be old.
            again: bool,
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

        pub fn leads_to(root: &str) -> Option<String> {
            let s = SURVEY.lock().ok()?;
            s.as_ref()?.leads.get(root).cloned()
        }

        pub fn shares() -> Option<blaze_app_core::app_core_impl::browse_shares::Drives> {
            let s = SURVEY.lock().ok()?;
            // Its first look makes it 1, as there's always a drive.
            let s = s.as_ref().filter(|s| s.version > 0)?;
            let drive = |(root, at): (&String, &String)| (root.into(), at.clone());
            Some(blaze_app_core::app_core_impl::browse_shares::Drives {
                connected: s.leads.iter().map(drive).collect(),
                remembered: (s.remembered.iter().map(|d| (&d.root, &d.at)))
                    .map(drive)
                    .collect(),
                taken: s.kinds.keys().map(Into::into).collect(),
            })
        }

        pub fn remembered() -> Vec<Mapped> {
            let s = SURVEY.lock().ok();
            let s = s.as_ref().and_then(|s| s.as_ref());
            s.map(|s| s.remembered.clone()).unwrap_or_default()
        }

        /// Asked again at the next look.
        pub fn forget_when() {
            if let Ok(mut s) = SURVEY.lock() {
                if let Some(s) = s.as_mut() {
                    s.asked = None;
                    s.again = s.asking;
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
                    let leads: HashMap<String, String> = kinds
                        .iter()
                        .filter(|(_, kind)| **kind == super::DRIVE_REMOTE)
                        .filter_map(|(root, _)| {
                            Some((root.clone(), network_drive::leads_to(root)?))
                        })
                        .collect();
                    let remembered = network_drive::remembered();
                    let (mut learnt, mut again) = (false, false);
                    if let Ok(mut s) = SURVEY.lock() {
                        let s = s.get_or_insert_with(Survey::default);
                        let before = (&s.seen, &s.kinds, &s.leads, &s.remembered);
                        if before != (&seen, &kinds, &leads, &remembered) {
                            s.seen = seen;
                            s.kinds = kinds;
                            s.leads = leads;
                            s.remembered = remembered;
                            s.version += 1;
                            learnt = true;
                        }
                        s.asking = false;
                        again = std::mem::take(&mut s.again);
                        s.asked = (!again).then(Instant::now);
                    }
                    if learnt {
                        crate::browse_places::wake();
                    }
                    if again {
                        ask_soon(&super::roots());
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

    pub fn drives_changed() {
        shares::forget_when();
    }

    pub fn drives_version() -> u64 {
        shares::version()
    }

    pub fn shares() -> Option<blaze_app_core::app_core_impl::browse_shares::Drives> {
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let found = match super::shares_folder(&mounts) {
            Some(_) => shares::found()?,
            // Nothing that connects to shares is running.
            None => Vec::new(),
        };
        let connected = found.into_iter().filter_map(|share| {
            let at = super::share_address(&share.path)?;
            Some((share.path, at))
        });
        Some(blaze_app_core::app_core_impl::browse_shares::Drives {
            connected: connected.collect(),
            ..Default::default()
        })
    }

    /// The mounts are read as they are, which asks no drive.
    pub fn drives() -> Vec<Place> {
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let mut all = super::mounted(&mounts);
        all.extend(shares::connected(super::shares_folder(&mounts)));
        all
    }

    /// What the desktop's file manager has connected (task #432). GNOME's and its relatives have one mount for all of it, with a folder for each share, so that folder
    /// is listed, on a thread: the program behind it can be busy with a server that doesn't answer.
    mod shares {
        use super::super::{share, Place};
        use std::path::{Path, PathBuf};
        use std::sync::Mutex;
        use std::time::{Duration, Instant};

        struct Shares {
            found: Vec<Place>,
            version: u64,
            asking: bool,
            asked: Option<Instant>,
        }

        static SHARES: Mutex<Shares> = Mutex::new(Shares {
            found: Vec::new(),
            version: 0,
            asking: false,
            asked: None,
        });

        const AGAIN: Duration = Duration::from_secs(3);

        pub fn version() -> u64 {
            SHARES.lock().map_or(0, |s| s.version)
        }

        pub fn forget_when() {
            if let Ok(mut s) = SHARES.lock() {
                s.asked = None;
            }
        }

        /// As they were at the last look. None: there hasn't been one.
        pub fn found() -> Option<Vec<Place>> {
            let s = SHARES.lock().ok()?;
            (s.version > 0).then(|| s.found.clone())
        }

        /// As they were at the last look. The next one begins now, if that's a while ago.
        pub fn connected(folder: Option<PathBuf>) -> Vec<Place> {
            let Ok(mut s) = SHARES.lock() else {
                return Vec::new();
            };
            let Some(folder) = folder else {
                return Vec::new();
            };
            if !s.asking && s.asked.is_none_or(|at| at.elapsed() >= AGAIN) {
                let thread = std::thread::Builder::new().name("share-survey".into());
                s.asking = thread.spawn(move || look(&folder)).is_ok();
            }
            s.found.clone()
        }

        fn look(folder: &Path) {
            let found = listed(folder);
            let Ok(mut s) = SHARES.lock() else {
                return;
            };
            (s.asking, s.asked) = (false, Some(Instant::now()));
            // The first look is news, also when there's nothing.
            if s.found != found || s.version == 0 {
                s.found = found;
                s.version += 1;
                drop(s);
                crate::browse_places::wake();
            }
        }

        pub(super) fn listed(folder: &Path) -> Vec<Place> {
            let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let mut found: Vec<Place> = all.filter_map(|e| share(&e.path())).collect();
            found.sort_by(|a, b| a.name.cmp(&b.name));
            found
        }
    }

    #[cfg(test)]
    #[test]
    fn the_shares_in_the_file_managers_folder_are_found() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "smb-share:server=attic,share=photos",
            "smb-share:server=attic,share=2024%20may",
            "mtp:host=phone",
        ] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let names: Vec<_> = shares::listed(dir.path())
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["2024 may on attic", "photos on attic"]);
        assert!(shares::listed(&dir.path().join("gone")).is_empty());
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

/// The folder with a folder for each share that GNOME's file manager and its relatives have connected, if they're running: `/run/user/1000/gvfs`.
#[cfg_attr(windows, allow(dead_code))]
fn shares_folder(table: &str) -> Option<PathBuf> {
    let mut lines = table.lines().map(|l| l.split_whitespace().skip(1));
    lines.find_map(|mut l| {
        let at = l.next()?;
        (l.next()? == "fuse.gvfsd-fuse").then(|| PathBuf::from(at))
    })
}

/// A connected share, from the name its folder has there, such as `smb-share:server=attic,share=photos`. It's called what Files calls it. Phones and cameras, which are
/// there as well, aren't shares.
#[cfg_attr(windows, allow(dead_code))]
fn share(path: &std::path::Path) -> Option<Place> {
    let (kind, rest) = path.file_name()?.to_str()?.split_once(':')?;
    let value = |key: &str| {
        let mut all = rest.split(',').filter_map(|part| part.split_once('='));
        all.find(|(k, _)| *k == key).map(|(_, v)| v)
    };
    let name = match kind {
        "smb-share" => {
            let address = format!("smb://{}/{}", value("server")?, value("share")?);
            let place = blaze_app_core::network_place::read(&address).ok()?;
            format!("{} on {}", place.share()?, place.server)
        }
        "sftp" | "ftp" | "ftps" | "dav" | "davs" | "nfs" | "afp-volume" => {
            value("host").or_else(|| value("volume"))?.to_string()
        }
        _ => return None,
    };
    Some(Place {
        name,
        path: path.to_path_buf(),
        kind: Kind::Network,
    })
}

/// Where such a folder leads, such as `smb://attic/photos`. Who signed in there isn't in it. `None`: it isn't known how to connect it again.
#[cfg_attr(windows, allow(dead_code))]
fn share_address(path: &std::path::Path) -> Option<String> {
    let (kind, rest) = path.file_name()?.to_str()?.split_once(':')?;
    let value = |key: &str| {
        let mut all = rest.split(',').filter_map(|part| part.split_once('='));
        all.find(|(k, _)| *k == key).map(|(_, v)| v)
    };
    let (protocol, host, folders) = match kind {
        "smb-share" => ("smb", value("server")?, format!("/{}", value("share")?)),
        "sftp" | "ftp" => (kind, value("host")?, String::new()),
        "dav" => {
            let protocol = if value("ssl") == Some("true") {
                "davs"
            } else {
                "dav"
            };
            let folders = value("prefix").unwrap_or_default();
            let folders = folders.replace("%2F", "/").replace("%2f", "/");
            (protocol, value("host")?, folders)
        }
        _ => return None,
    };
    let port = value("port").map(|port| format!(":{port}"));
    let port = port.unwrap_or_default();
    Some(format!("{protocol}://{host}{port}{folders}"))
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

    /// GNOME's Files and its relatives (task #432): one mount for all shares, and a folder in it for each.
    #[test]
    fn a_share_the_file_manager_has_connected_is_called_what_it_calls_it() {
        let table = "proc /proc proc rw 0 0\ngvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw,nosuid,user_id=1000 0 0\n";
        let folder = Path::new("/run/user/1000/gvfs");
        assert_eq!(shares_folder(table).as_deref(), Some(folder));
        assert_eq!(shares_folder("/dev/sda1 / ext4 rw 0 0"), None);
        assert!(mounted(table).is_empty(), "the mount itself is no drive");
        for (at, name) in [
            (
                "smb-share:server=attic,share=photos",
                Some("photos on attic"),
            ),
            (
                "smb-share:port=4450,server=attic.local,share=my%20photos,user=robin",
                Some("my photos on attic.local"),
            ),
            ("sftp:host=attic,user=robin", Some("attic")),
            (
                "dav:host=attic,port=8123,ssl=false,prefix=%2Fphotos",
                Some("attic"),
            ),
            ("mtp:host=Some_Phone", None),
            ("smb-share:server=attic", None),
            ("photos", None),
        ] {
            let got = share(&folder.join(at));
            assert_eq!(got.as_ref().map(|p| p.name.as_str()), name, "{at}");
            assert!(got.is_none_or(|p| p.kind == Kind::Network && p.path == folder.join(at)));
        }
    }

    /// What a pinned folder on a share keeps, so that Blaze can connect it again: the way there, and not who went.
    #[test]
    fn a_share_of_the_file_manager_says_where_it_leads() {
        for (at, address) in [
            (
                "smb-share:server=attic,share=photos",
                Some("smb://attic/photos"),
            ),
            (
                "smb-share:port=4450,server=attic.local,share=my%20photos,user=robin",
                Some("smb://attic.local:4450/my%20photos"),
            ),
            (
                "sftp:host=attic,port=2222,user=robin",
                Some("sftp://attic:2222"),
            ),
            (
                "dav:host=attic,port=8123,ssl=false,prefix=%2Fphotos%2FMay%202024",
                Some("dav://attic:8123/photos/May%202024"),
            ),
            ("dav:host=attic,ssl=true", Some("davs://attic")),
            ("mtp:host=Some_Phone", None),
            ("smb-share:server=attic", None),
            ("photos", None),
        ] {
            let got = share_address(&Path::new("/run/user/1000/gvfs").join(at));
            assert_eq!(got.as_deref(), address, "{at}");
            #[cfg(target_os = "linux")]
            if let Some(got) = got {
                let place = blaze_app_core::network_place::read(&got).unwrap();
                assert_eq!(place.to_keep(), got);
            }
        }
        let share = "/run/user/1000/gvfs/smb-share:server=attic,share=photos";
        assert_eq!(pin_name(Path::new(share)), "photos on attic");
        assert_eq!(pin_name(&Path::new(share).join("May")), "May");
        assert_eq!(pin_name(Path::new("/")), "/");
    }

    /// Windows' drives are known after the survey's first look, and this computer has one at least.
    #[cfg(windows)]
    #[test]
    fn the_survey_tells_which_letters_are_taken() {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let known = loop {
            drives();
            if let Some(known) = shares() {
                break known;
            }
            assert!(std::time::Instant::now() < end, "no look at the drives");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(known.taken.contains(&PathBuf::from("C:\\")));
        let whole = |drives: &[(PathBuf, String)]| drives.iter().all(|(_, at)| !at.is_empty());
        assert!(whole(&known.connected) && whole(&known.remembered));
    }

    /// A mapped drive is called what its share is, and keeps its name and its place when it's away (task #432). Until now it was gone from the sidebar then.
    #[test]
    fn a_mapped_drive_thats_away_stays_in_the_list() {
        let drive = |root: &str, name: &str, kind| Place {
            name: name.into(),
            path: PathBuf::from(root),
            kind,
        };
        let mapped = |root: &str, at: &str| crate::network_drive::Mapped {
            root: root.into(),
            at: at.into(),
        };
        let there = vec![
            drive("C:\\", "Local Disk (C:)", Kind::Drive),
            drive("E:\\", "STICK (E:)", Kind::Removable),
            drive("Q:\\", "Network Drive (Q:)", Kind::Network),
            drive("Z:\\", "Network Drive (Z:)", Kind::Network),
        ];
        // D: is a card reader without a card, which isn't listed.
        let roots = ["C:\\", "D:\\", "E:\\", "Q:\\", "Z:\\"].map(String::from);
        let leads_to = |root: &Path| (root == Path::new("Q:\\")).then(|| r"\\attic\music".into());
        let remembered = [
            mapped("Q:\\", r"\\attic\music"),
            mapped("P:\\", r"\\attic\photos"),
            mapped("D:\\", r"\\attic\cards"),
            mapped("E:\\", r"\\attic\old"),
        ];
        let got = with_mapped(there, &roots, leads_to, &remembered);
        let got: Vec<_> = got.iter().map(|p| (&*p.name, p.kind)).collect();
        assert_eq!(
            got,
            [
                ("Local Disk (C:)", Kind::Drive),
                ("STICK (E:)", Kind::Removable),
                ("photos (P:)", Kind::Away),
                ("music (Q:)", Kind::Network),
                ("Network Drive (Z:)", Kind::Network),
            ]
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
