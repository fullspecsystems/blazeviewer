//! Where a person's own folders are: their Pictures as the system has it, which isn't always `home/Pictures`. With
//! OneDrive's folder backup it's in OneDrive, it may have been moved to another drive, and on Linux it's what
//! `user-dirs.dirs` says, such as `~/Bilder`. Nothing here looks at a folder: whether it's there turns out when it's read.

use std::path::{Path, PathBuf};

/// The folder that `user-dirs.dirs` names for `key` (`XDG_PICTURES_DIR`), from its text. `None` when it names none, or the
/// home itself, as XDG writes a folder that isn't wanted.
pub fn xdg_dir(text: &str, home: &Path, key: &str) -> Option<PathBuf> {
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
}

/// The text of `user-dirs.dirs`, in `XDG_CONFIG_HOME` or `home/.config`: a small file on this computer. Empty without one.
pub fn xdg_config(home: &Path) -> String {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default()
}

/// The Pictures folder of the person whose home this is. Where somebody has pointed the home elsewhere (a test's
/// scratch home, a portable setup), it's that home's own.
pub fn pictures(home: &Path) -> PathBuf {
    platform::pictures(home).unwrap_or_else(|| home.join("Pictures"))
}

#[cfg(windows)]
mod platform {
    use std::path::{Path, PathBuf};
    use windows::core::GUID;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_Pictures, FOLDERID_Profile, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
    };

    /// What Windows has for a folder, from its settings: DONT_VERIFY, so the folder isn't looked at.
    pub(super) fn known(id: &GUID) -> Option<PathBuf> {
        // SAFETY: the shell allocates the path, which is read and freed here.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let path = p.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(p.0 as *const _));
            path
        }
    }

    pub(super) fn pictures(home: &Path) -> Option<PathBuf> {
        let profile = known(&FOLDERID_Profile)?;
        let same = |a: &Path, b: &Path| {
            let lower = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
            lower(a) == lower(b)
        };
        if !same(&profile, home) {
            return None;
        }
        known(&FOLDERID_Pictures)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use std::path::{Path, PathBuf};

    pub(super) fn pictures(home: &Path) -> Option<PathBuf> {
        super::xdg_dir(&super::xdg_config(home), home, "XDG_PICTURES_DIR")
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod platform {
    use std::path::{Path, PathBuf};

    pub(super) fn pictures(_home: &Path) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `user-dirs.dirs` names folders under the home or anywhere; one that's the home itself, or isn't named, is none.
    #[test]
    fn the_xdg_folders_are_read_as_written() {
        let home = Path::new("/home/nora");
        let text = "# written by xdg-user-dirs-update\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_MUSIC_DIR=\"/data/music\"\n\
                    XDG_TEMPLATES_DIR=\"$HOME/\"\n";
        assert_eq!(
            xdg_dir(text, home, "XDG_PICTURES_DIR"),
            Some(home.join("Bilder"))
        );
        assert_eq!(
            xdg_dir(text, home, "XDG_MUSIC_DIR"),
            Some(PathBuf::from("/data/music"))
        );
        assert_eq!(
            xdg_dir(text, home, "XDG_TEMPLATES_DIR"),
            None,
            "the home itself"
        );
        assert_eq!(xdg_dir(text, home, "XDG_VIDEOS_DIR"), None, "not named");
    }

    /// A home somebody pointed elsewhere has its own Pictures; the person's own home has the one Windows knows, which
    /// follows OneDrive or a move to another drive.
    #[cfg(windows)]
    #[test]
    fn pictures_is_windows_own_for_the_real_home() {
        let elsewhere = Path::new(r"C:\no such home");
        assert_eq!(pictures(elsewhere), elsewhere.join("Pictures"));
        if let Some(profile) = platform::known(&windows::Win32::UI::Shell::FOLDERID_Profile) {
            let known = platform::known(&windows::Win32::UI::Shell::FOLDERID_Pictures);
            assert_eq!(Some(pictures(&profile)), known);
        }
    }
}
