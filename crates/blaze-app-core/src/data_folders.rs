//! Where the speech models and the components are kept on Windows (task #338).
//!
//! They used to be in `%LOCALAPPDATA%\BlazeViewer`, which is Velopack's install folder. Running Setup again over an
//! install renames that whole folder to `BlazeViewer.<16 letters and digits>`, installs afresh, runs our
//! `--veloapp-install` hook and then deletes the renamed folder (Velopack 1.2.161, `install.rs`), so hundreds of MB
//! had to be downloaded again. Now they're beside it, in `%LOCALAPPDATA%\BlazeViewer Data`, which Setup never
//! touches:
//!
//! - **Moved once** at start, each folder on its own ([`move_in`]): a rename on the same drive. One that can't be
//!   moved (a file in use by another Blaze) stays where it is and is used there this time; it's tried again at the
//!   next start.
//! - **Decided once per start** ([`place`], cached by [`crate::config`]): a download never starts in one place and
//!   ends in the other.
//! - **Rescued from a Setup run over 0.11.1** ([`rescue`]): our install hook runs while the renamed folder is still
//!   there, and takes them from it.
//! - **Removed by uninstall** ([`remove`]): the two folders by name, and `BlazeViewer Data` only if it's empty then.
//!
//! Every path is put together from an absolute `%LOCALAPPDATA%` ([`local`]); without one nothing is moved or deleted.
//! The functions take that folder, so the tests use folders of their own. macOS and Linux keep their places.

use std::path::{Path, PathBuf};

/// The folder beside the install folder.
pub const DATA: &str = "BlazeViewer Data";
/// The folders kept there.
pub const MODELS: &str = "models";
pub const COMPONENTS: &str = "components";

/// `%LOCALAPPDATA%`, only when it's an absolute path: nothing is put together from anything else.
pub fn local() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Where `kind` was kept: in the install folder.
pub fn old(local: &Path, kind: &str) -> PathBuf {
    local.join(crate::APP_IDENT).join(kind)
}

/// Where `kind` is kept now.
pub fn new(local: &Path, kind: &str) -> PathBuf {
    local.join(DATA).join(kind)
}

/// Where `kind` is this run: the new place once it's there, the old one while it couldn't be moved, and the new one
/// when there's neither (a first download goes there).
pub fn place(local: &Path, kind: &str) -> PathBuf {
    let (old, new) = (old(local, kind), new(local, kind));
    if !new.exists() && old.is_dir() {
        old
    } else {
        new
    }
}

/// Move each folder that's only in the old place. Run once at start, before anything looks for them.
pub fn move_in(local: &Path) {
    for kind in [MODELS, COMPONENTS] {
        move_one(&old(local, kind), &new(local, kind));
    }
}

/// `from` to `to`, when `from` is a folder and `to` isn't there yet. Whether it moved.
fn move_one(from: &Path, to: &Path) -> bool {
    if !from.is_dir() || to.exists() {
        return false;
    }
    if let Some(parent) = to.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    match std::fs::rename(from, to) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("{} stays where it is this time: {e}", from.display());
            false
        }
    }
}

/// Setup over an install renamed it `BlazeViewer.<16 letters and digits>` and deletes that once the install hook
/// has run: take the models and components from it first, each one the new place doesn't have. Of several such
/// folders (an earlier one that couldn't be deleted), the one changed last.
pub fn rescue(local: &Path) {
    let Ok(entries) = std::fs::read_dir(local) else {
        return;
    };
    let has_ours = |dir: &Path| [MODELS, COMPONENTS].iter().any(|k| dir.join(k).is_dir());
    let set_aside = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_set_aside))
        .map(|e| e.path())
        .filter(|p| p.is_dir() && has_ours(p))
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let Some(dir) = set_aside else {
        return;
    };
    for kind in [MODELS, COMPONENTS] {
        move_one(&dir.join(kind), &new(local, kind));
    }
}

/// Velopack's name for the install folder it set aside: ours, a dot, and 16 ASCII letters and digits.
fn is_set_aside(name: &str) -> bool {
    let rest = name
        .strip_prefix(crate::APP_IDENT)
        .and_then(|r| r.strip_prefix('.'));
    rest.is_some_and(|r| r.len() == 16 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Uninstall: the models and the components by name, and `BlazeViewer Data` only if nothing else is in it.
pub fn remove(local: &Path) {
    for kind in [MODELS, COMPONENTS] {
        let dir = new(local, kind);
        if dir.is_dir() {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                eprintln!("couldn't remove {}: {e}", dir.display());
            }
        }
    }
    let _ = std::fs::remove_dir(local.join(DATA)); // fails, and keeps it, unless it's empty
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `%LOCALAPPDATA%` of the test's own.
    fn local(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blaze-338-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    #[test]
    fn the_folder_is_beside_the_install_folder() {
        assert!(DATA.starts_with(crate::APP_IDENT));
        let l = Path::new(r"C:\Users\x\AppData\Local");
        assert_eq!(new(l, MODELS), l.join("BlazeViewer Data").join("models"));
        assert_eq!(old(l, COMPONENTS), l.join("BlazeViewer").join("components"));
    }

    #[test]
    fn whats_there_is_moved_once_and_the_new_place_is_used() {
        let l = local("move");
        file(&old(&l, MODELS).join("m.bin"), "model");
        file(&old(&l, COMPONENTS).join("installed.json"), "{}");
        assert_eq!(place(&l, MODELS), old(&l, MODELS), "before the move");
        move_in(&l);
        assert_eq!(
            read(&new(&l, MODELS).join("m.bin")).as_deref(),
            Some("model")
        );
        assert_eq!(
            read(&new(&l, COMPONENTS).join("installed.json")).as_deref(),
            Some("{}")
        );
        assert!(!old(&l, MODELS).exists());
        assert_eq!(place(&l, MODELS), new(&l, MODELS));
        assert_eq!(place(&l, COMPONENTS), new(&l, COMPONENTS));
        let _ = std::fs::remove_dir_all(&l);
    }

    #[test]
    fn with_nothing_anywhere_the_new_place_is_used() {
        let l = local("none");
        move_in(&l);
        assert_eq!(place(&l, MODELS), new(&l, MODELS));
        assert!(!l.join(DATA).exists(), "nothing made for nothing");
        let _ = std::fs::remove_dir_all(&l);
    }

    #[test]
    fn when_both_are_there_the_new_one_wins_and_the_old_is_left() {
        let l = local("both");
        file(&old(&l, MODELS).join("m.bin"), "old");
        file(&new(&l, MODELS).join("m.bin"), "new");
        move_in(&l);
        assert_eq!(place(&l, MODELS), new(&l, MODELS));
        assert_eq!(read(&new(&l, MODELS).join("m.bin")).as_deref(), Some("new"));
        assert_eq!(read(&old(&l, MODELS).join("m.bin")).as_deref(), Some("old"));
        let _ = std::fs::remove_dir_all(&l);
    }

    /// A component's file in use (by another Blaze) keeps the components where they are, and only them.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_cant_be_moved_is_used_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt;
        let l = local("locked");
        file(&old(&l, MODELS).join("m.bin"), "model");
        let dll = old(&l, COMPONENTS).join("engine.dll");
        file(&dll, "code");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0) // no sharing: the folder can't be renamed while it's open
            .open(&dll)
            .unwrap();
        move_in(&l);
        assert_eq!(place(&l, MODELS), new(&l, MODELS), "the models moved");
        assert_eq!(
            place(&l, COMPONENTS),
            old(&l, COMPONENTS),
            "the components didn't"
        );
        assert!(read(&dll).is_none(), "still held");
        drop(held);
        assert_eq!(read(&dll).as_deref(), Some("code"));
        move_in(&l); // the next start
        assert_eq!(place(&l, COMPONENTS), new(&l, COMPONENTS));
        let _ = std::fs::remove_dir_all(&l);
    }

    #[test]
    fn only_velopacks_name_for_a_set_aside_install_counts() {
        assert!(is_set_aside("BlazeViewer.aB3dE5gH7jK9mN1p"));
        for name in [
            "BlazeViewer",
            "BlazeViewer Data",
            "BlazeViewer.aB3dE5gH7jK9mN1",   // 15
            "BlazeViewer.aB3dE5gH7jK9mN1pq", // 17
            "BlazeViewer.aB3dE5gH7jK9mN1-",
            "BlazeViewerXaB3dE5gH7jK9mN1p",
            "Other.aB3dE5gH7jK9mN1pq1",
        ] {
            assert!(!is_set_aside(name), "{name}");
        }
    }

    /// Setup run over 0.11.1: the old install folder is set aside with everything in it, and the new version's
    /// install hook takes the models and components from it before Setup deletes it.
    #[test]
    fn the_install_hook_rescues_them_from_the_install_set_aside() {
        let l = local("rescue");
        let aside = l.join("BlazeViewer.Q1w2E3r4T5y6U7i8");
        file(&aside.join(MODELS).join("m.bin"), "model");
        file(&aside.join(COMPONENTS).join("installed.json"), "{}");
        file(&aside.join("packages").join("x.nupkg"), "pkg");
        // Something else's, with a name that only looks alike: left alone.
        let other = l.join("BlazeViewer.notsixteenchars");
        file(&other.join(MODELS).join("theirs.bin"), "theirs");
        std::fs::create_dir_all(l.join("BlazeViewer")).unwrap(); // the fresh install
        rescue(&l);
        assert_eq!(
            read(&new(&l, MODELS).join("m.bin")).as_deref(),
            Some("model")
        );
        assert_eq!(
            read(&new(&l, COMPONENTS).join("installed.json")).as_deref(),
            Some("{}")
        );
        assert!(
            aside.join("packages").exists(),
            "Velopack's own stays for Velopack"
        );
        assert!(other.join(MODELS).join("theirs.bin").exists());
        let _ = std::fs::remove_dir_all(&l);
    }

    #[test]
    fn the_rescue_never_replaces_whats_in_the_new_place() {
        let l = local("rescue-kept");
        file(&new(&l, MODELS).join("m.bin"), "new");
        let aside = l.join("BlazeViewer.Q1w2E3r4T5y6U7i8");
        file(&aside.join(MODELS).join("m.bin"), "old");
        file(&aside.join(COMPONENTS).join("c.dll"), "code");
        rescue(&l);
        assert_eq!(read(&new(&l, MODELS).join("m.bin")).as_deref(), Some("new"));
        assert_eq!(
            read(&new(&l, COMPONENTS).join("c.dll")).as_deref(),
            Some("code")
        );
        let _ = std::fs::remove_dir_all(&l);
    }

    /// Uninstall takes the models and the components, and leaves a stranger's file, and with it the folder.
    #[test]
    fn uninstalling_removes_ours_by_name_and_leaves_a_strangers_file() {
        let l = local("uninstall");
        file(&new(&l, MODELS).join("m.bin"), "model");
        file(&new(&l, COMPONENTS).join("c.dll"), "code");
        file(&l.join(DATA).join("notes.txt"), "someone's");
        remove(&l);
        assert!(!new(&l, MODELS).exists());
        assert!(!new(&l, COMPONENTS).exists());
        assert_eq!(
            read(&l.join(DATA).join("notes.txt")).as_deref(),
            Some("someone's")
        );
        // Without the stranger's file, the folder goes too.
        std::fs::remove_file(l.join(DATA).join("notes.txt")).unwrap();
        file(&new(&l, MODELS).join("m.bin"), "model");
        remove(&l);
        assert!(!l.join(DATA).exists());
        let _ = std::fs::remove_dir_all(&l);
    }
}
