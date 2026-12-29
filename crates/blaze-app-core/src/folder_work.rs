//! What Blaze does with whole folders (task #360): make one, give one another name, and take a new one away again. The work is
//! done by the Quick Sort worker, in line with the commands for files, so they can't get in each other's way.
//!
//! [`Moved`] is what follows from another name: every path that begins with the old one begins with the new one now.

use crate::app_core_impl::compare::path_id;
use crate::delete::not_in_a_photo_library;
use crate::quick_sort::TAKEN;
use crate::rename::{rename_no_replace, respelled};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderWork {
    /// A new one in `parent`, called that, or that with a number if the name is taken.
    New {
        parent: PathBuf,
        name: String,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// The undo of a new one. Only while there's nothing in it.
    Remove {
        at: PathBuf,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct FolderJob {
    pub work: FolderWork,
    pub batch: u64,
}

pub(crate) const NOT_EMPTY: &str = "There's something in that folder now, so it stays.";

/// What this system calls a folder that has no name yet.
pub(crate) const UNTITLED: &str = if cfg!(target_os = "macos") {
    "untitled folder"
} else if cfg!(target_os = "windows") {
    "New folder"
} else {
    "New Folder"
};

/// The next name to try: Finder counts "untitled folder 2", and Explorer "New folder (2)".
fn numbered(name: &str, n: usize) -> String {
    match n {
        1 => name.to_string(),
        n if cfg!(target_os = "macos") => format!("{name} {n}"),
        n => format!("{name} ({n})"),
    }
}

impl FolderWork {
    /// Where the folder is now, or was. **Runs on the worker.**
    pub(crate) fn run(&self) -> Result<PathBuf, String> {
        match self {
            Self::New { parent, name } => {
                not_in_a_photo_library(&parent.join(name))?;
                for n in 1..10_000 {
                    let at = parent.join(numbered(name, n));
                    match std::fs::create_dir(&at) {
                        Ok(()) => return Ok(at),
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e.to_string()),
                    }
                }
                Err(TAKEN.into())
            }
            Self::Rename { from, to } => {
                not_in_a_photo_library(from)?;
                not_in_a_photo_library(to)?;
                // A folder, and not a link to one or what has come to its place.
                if !std::fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) {
                    return Err("It's no longer there.".into());
                }
                let done = match respelled(from, to) {
                    true => std::fs::rename(from, to),
                    false => rename_no_replace(from, to),
                };
                done.map(|()| to.clone()).map_err(|e| match e.kind() {
                    ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => TAKEN.into(),
                    _ => e.to_string(),
                })
            }
            Self::Remove { at } => {
                let gone = std::fs::remove_dir(at).map(|()| at.clone());
                gone.map_err(|e| {
                    match std::fs::read_dir(at).is_ok_and(|mut d| d.next().is_some()) {
                        true => NOT_EMPTY.into(),
                        false => e.to_string(),
                    }
                })
            }
        }
    }

    /// The folder it's about, as it's called before that.
    pub(crate) fn path(&self) -> PathBuf {
        match self {
            Self::New { parent, name } => parent.join(name),
            Self::Rename { from, .. } => from.clone(),
            Self::Remove { at } => at.clone(),
        }
    }
}

/// A folder has another name, or is in another place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
}

impl Moved {
    /// Where that path is now. `None`: it isn't the folder, nor anything in it.
    pub fn path(&self, path: &Path) -> Option<PathBuf> {
        let rest = path.strip_prefix(&self.from).ok()?;
        Some(match rest.as_os_str().is_empty() {
            true => self.to.clone(),
            false => self.to.join(rest),
        })
    }

    pub fn follow(&self, path: &mut PathBuf) -> bool {
        let new = self.path(path);
        let moved = new.is_some();
        if let Some(new) = new {
            *path = new;
        }
        moved
    }

    /// The same for what a file is known by ([`crate::browse`], the selection). A page has the number of the page after a zero.
    pub fn id(&self, id: &str) -> Option<String> {
        let (path, page) = id
            .split_once('\0')
            .map_or((id, None), |(p, n)| (p, Some(n)));
        let new = self.path(Path::new(path))?;
        let new = path_id(&new);
        Some(match page {
            Some(n) => format!("{new}\0{n}"),
            None => new,
        })
    }

    pub fn follow_id(&self, id: &mut String) {
        if let Some(new) = self.id(id) {
            *id = new;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_in_the_folder_follows() {
        let m = Moved {
            from: "/trips/Rome".into(),
            to: "/trips/Roma".into(),
        };
        let to = |p: &str| m.path(Path::new(p));
        let inside = to("/trips/Rome/in/a.jpg").unwrap();
        assert_eq!(inside, Path::new("/trips/Roma/in/a.jpg"));
        let itself = to("/trips/Rome").unwrap();
        assert!(
            !itself.to_str().unwrap().ends_with(['/', '\\']),
            "{itself:?}"
        );
        assert_eq!(itself, Path::new("/trips/Roma"));
        for other in [
            "/trips/Rome 2/a.jpg",
            "/trips",
            "/other/Rome/a.jpg",
            "trips/Rome",
        ] {
            assert_eq!(to(other), None, "{other}");
        }
        let page = |p: &str| format!("{}\u{0}5", path_id(Path::new(p)));
        let new = m.id(&page("/trips/Rome/b.pdf")).unwrap();
        assert_eq!(new, page("/trips/Roma/b.pdf"));
        assert_eq!(m.id("cloud-photo-17"), None);
    }

    #[test]
    fn a_new_folder_takes_the_next_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().to_path_buf();
        let new = || {
            FolderWork::New {
                parent: parent.clone(),
                name: "Trip".into(),
            }
            .run()
            .unwrap()
        };
        let names = [new(), new(), new()].map(|p| crate::fs_tree::display_name(&p));
        let mac = cfg!(target_os = "macos");
        assert_eq!(
            names,
            if mac {
                ["Trip", "Trip 2", "Trip 3"]
            } else {
                ["Trip", "Trip (2)", "Trip (3)"]
            }
        );
        // One with something in it stays.
        std::fs::write(parent.join("Trip/a.jpg"), "a").unwrap();
        let remove = |name: &str| {
            FolderWork::Remove {
                at: parent.join(name),
            }
            .run()
        };
        assert_eq!(remove("Trip").unwrap_err(), NOT_EMPTY);
        assert!(parent.join("Trip/a.jpg").is_file());
        assert!(remove(&names[1]).is_ok() && !parent.join(&names[1]).exists());
        // No folder is ever replaced, not even an empty one, which a plain rename does.
        let rename = |to: &str| {
            FolderWork::Rename {
                from: parent.join("Trip"),
                to: parent.join(to),
            }
            .run()
        };
        assert_eq!(rename(&names[2]).unwrap_err(), TAKEN);
        assert!(parent.join(&names[2]).is_dir());
        rename("TRIP").unwrap();
        let there: Vec<_> = std::fs::read_dir(&parent)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(there.contains(&"TRIP".into()), "{there:?}");
    }
}
