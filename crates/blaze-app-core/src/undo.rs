//! The undo model — reversible user edits recorded on [`AppCore`](crate::AppCore)'s undo stack.
//!
//! **Invariant for every variant (and every future one — metadata edits, etc.):** an entry is
//! keyed by the file's **stable identity (its path)**, never by a playlist *index*. Playlist
//! indices are reassigned on every rebuild (a delete-advance, a recursive toggle, an undo-restore
//! reinsert), so an index-keyed entry silently rots the moment any *other* action reshapes the
//! deck. Path-keyed entries survive a same-deck rebuild untouched, and any transient index an
//! action needs (e.g. which cached decode to drop) is re-resolved from the path at *apply* time
//! (`AppCore::undo`).
//!
//! **Opening another folder doesn't forget anything** (the owner, 2026-12-29: as in Finder). The entries
//! only lose the place in the deck that a file comes back to ([`UndoStack::leave_deck`]), so it comes back
//! on disk, and into the deck only if that's the folder it's in (`AppCore::files_came_back`).
//!
//! This is what lets undo entries of *different kinds* coexist: you can Save Rotation, then delete
//! two photos, then `Ctrl+Z` three times (undelete, undelete, undo-rotate) and every entry is
//! still valid — none was collateral damage of the deletes' rebuilds.

use crate::trashed::Key;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;

/// What Undo takes back, the latest command last. Some commands are only done a while after they
/// were given, when others have been given and done since. So each reserves its place first
/// ([`reserve`](Self::reserve)).
#[derive(Default)]
pub struct UndoStack {
    done: Vec<UndoAction>,
    /// Commands still at work, in the order they were given: a number, and how many of `done` go
    /// below it.
    places: Vec<(u64, usize)>,
    next: u64,
}

impl UndoStack {
    /// A place for the command being given now.
    pub fn reserve(&mut self) -> u64 {
        self.next += 1;
        self.places.push((self.next, self.done.len()));
        self.next
    }

    /// Whether that command still has its place. Not after [`clear`](Self::clear): then someone has
    /// left the folder or library it was about.
    pub fn awaits(&self, place: u64) -> bool {
        self.places.iter().any(|p| p.0 == place)
    }

    /// Whether the last command that was given is still at work, so that Undo would take back the one
    /// before it.
    pub fn newest_is_at_work(&self) -> bool {
        self.places.last().is_some_and(|p| p.1 == self.done.len())
    }

    /// That command is done. `None`: there's nothing to undo.
    pub fn settle(&mut self, place: u64, undo: Option<UndoAction>) {
        let mut at = self.done.len();
        if let Some(i) = self.places.iter().position(|p| p.0 == place) {
            at = self.places.remove(i).1;
        }
        if let Some(undo) = undo {
            self.done.insert(at, undo);
            for later in self.places.iter_mut().filter(|p| p.0 > place) {
                later.1 += 1;
            }
        }
    }

    pub fn pop(&mut self) -> Option<UndoAction> {
        let last = self.done.pop();
        for place in &mut self.places {
            place.1 = place.1.min(self.done.len());
        }
        last
    }

    /// The latest of the kind `which` is after, wherever it is.
    pub fn take(&mut self, which: impl Fn(&UndoAction) -> bool) -> Option<UndoAction> {
        let at = self.done.iter().rposition(which)?;
        for place in self.places.iter_mut().filter(|p| p.1 > at) {
            place.1 -= 1;
        }
        Some(self.done.remove(at))
    }

    /// These entries of the Trash are gone for good. What Undo would have done with them goes, and the rest stays.
    pub(crate) fn forget(&mut self, gone: &HashSet<Key>) {
        self.done.iter_mut().for_each(|a| a.forget(gone));
        while self.take(|a| a.is_nothing(gone)).is_some() {}
    }

    /// The deck is another one now, so no place in it means anything to what was done before.
    pub(crate) fn leave_deck(&mut self) {
        self.done.iter_mut().for_each(UndoAction::leave_deck);
    }

    /// Everything, for good: Blaze is closing.
    pub fn clear(&mut self) {
        self.done.clear();
        self.places.clear();
    }
}

impl Deref for UndoStack {
    type Target = Vec<UndoAction>;
    fn deref(&self) -> &Vec<UndoAction> {
        &self.done
    }
}

impl DerefMut for UndoStack {
    fn deref_mut(&mut self) -> &mut Vec<UndoAction> {
        &mut self.done
    }
}

/// A reversible user edit, recorded on the undo stack (Edit ▸ Undo / `Ctrl+Z`). RAM-only,
/// dropped on exit — no on-disk undo journal (privacy #2). Every variant is path-keyed so it
/// survives a same-deck rebuild (see the module invariant).
pub enum UndoAction {
    /// Undo a saved EXIF rotation: restore `path`'s Orientation tag to `prev` — the value it
    /// held *before* the save. The photo's current playlist index (to refresh its cached decode
    /// after the restore) is re-resolved from `path` at apply time, so this stays valid across an
    /// intervening delete that reshaped the deck.
    SaveRotation {
        path: PathBuf,
        prev: u8,
        /// The file just before the save, and as the save left it.
        was: Option<crate::file_stamp::FileStamp>,
        saved: Option<crate::file_stamp::FileStamp>,
    },
    /// Undo a delete-to-Recycle-Bin: restore the file from the bin via `handle` and re-insert it
    /// into the playlist at `index` (its position when deleted, clamped to the current length).
    /// `None` once another folder has been open.
    /// `name` is the file name, for the "Restored {name}" confirmation. Only recorded when the
    /// delete genuinely recycled to a restorable bin (every platform now — see
    /// [`crate::delete::recycle`]).
    Deletion {
        index: Option<usize>,
        path: PathBuf,
        name: String,
        handle: crate::delete::RestoreHandle,
        /// A Live Photo's movie, deleted with it.
        movie: Option<crate::delete::RestoreHandle>,
        /// It was checked, and is again when it's back. For a command about one photo: among many, [`Batch`](Self::Batch) knows.
        checked: bool,
    },
    /// Undo a Quick Sort (task #136): put the file back where it came from and re-insert it
    /// into the playlist at `index`.
    ///
    /// Recorded only once the worker reports the sort **finished**, mirroring how
    /// `finish_delete` records only a delete that genuinely reached a restorable bin — so
    /// there is never an entry describing a move that is still in flight or that failed.
    ///
    /// The two modes reverse differently, which is why `mode` is carried:
    /// [`SortMode::Move`](crate::quick_sort::SortMode::Move) renames `to` back to `from`;
    /// [`Copy`](crate::quick_sort::SortMode::Copy) takes the `files` back, unless they were
    /// edited since (the original never left, so restoring it would be a no-op).
    Sorted {
        index: Option<usize>,
        /// Where the file came from — where undo puts it back.
        from: PathBuf,
        /// Where it landed. Not simply `dest_dir + from.file_name()`: a destination collision
        /// may have suffixed it (`IMG_1234-1.jpg`).
        to: PathBuf,
        /// `(from, to)` for every sidecar that actually travelled, so undo returns the whole
        /// set. A sidecar that failed to move is absent here and needs no reversing.
        sidecars: Vec<(PathBuf, PathBuf)>,
        /// The files a Copy made. Empty for a Move.
        files: Vec<crate::quick_sort::SortedFile>,
        name: String,
        mode: crate::quick_sort::SortMode,
        /// As for [`Deletion`](Self::Deletion).
        checked: bool,
    },
    /// Undo one command for many files ([`crate::batch`]): each entry is one of the above.
    Batch {
        /// "Move 12 Photos"
        title: String,
        photos: bool,
        /// The ones that were checked when the command was given, and are again once they're back.
        checked: std::collections::HashSet<PathBuf>,
        show: crate::batch::Show,
        /// Those that went along with another one, and had places of their own in the viewer.
        rows: std::collections::HashMap<PathBuf, usize>,
        entries: Vec<UndoAction>,
    },
    /// Undo a renaming of many files (task #369), by renaming them back. Afterwards the folders that were `made` for it go, if they're empty.
    Renames {
        units: Vec<crate::rename_batch::Unit>,
        made: Vec<PathBuf>,
        /// How many files somebody has renamed.
        all: usize,
        /// What they were when they got their new names.
        are: crate::file_stamp::Asked,
        /// It has failed once already.
        again: bool,
    },
    /// Undo what was done with a folder, by doing this. Only ever in a [`Batch`](Self::Batch).
    Folder(crate::folder_work::FolderBack),
    /// Undo a change to a photo library (task #258), by asking it for the opposite.
    Library {
        library: std::sync::Arc<dyn crate::library_view::PhotoLibrary>,
        /// "Add to Puffins"
        title: String,
        change: crate::library_change::Change,
        album: String,
        photos: bool,
        /// It has failed once already.
        again: bool,
        /// Calls the host when the library has answered. It may not be the one on screen any more.
        wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    },
    /// It has failed once, because the folder wasn't there: its drive may have been pulled out. What's in that drive's Trash
    /// is still there when it's back, so this is tried once more. Not more often, or nobody could undo anything older.
    Again(Box<UndoAction>),
    /// Undo Deselect All (task #283): nothing happened to the files, but going through a folder again to
    /// select them takes long.
    Deselected {
        /// The folder, archive or library they're in, and which of these it is.
        place: (crate::selection::Deck, PathBuf),
        ids: std::collections::HashSet<String>,
        /// "12 photos"
        words: String,
    },
    /// So many photos were deleted from a photo library. Only its own app can bring them back. This is
    /// here to say so: without it, Undo right after deleting would take back something older.
    LibraryDelete(usize),
}

impl UndoAction {
    /// A folder has another name, and what's to be undone may be about files in there.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        match self {
            Self::SaveRotation { path, .. } => _ = m.follow(path),
            Self::Deletion {
                path,
                handle,
                movie,
                ..
            } => {
                m.follow(path);
                handle.follow(m);
                movie.iter_mut().for_each(|h| h.follow(m));
            }
            Self::Sorted {
                from,
                to,
                sidecars,
                files,
                ..
            } => {
                let pairs = sidecars.iter_mut().flat_map(|(from, to)| [from, to]);
                [from, to]
                    .into_iter()
                    .chain(pairs)
                    .for_each(|p| _ = m.follow(p));
                files.iter_mut().for_each(|f| f.follow(m));
            }
            Self::Batch {
                checked,
                show,
                rows,
                entries,
                ..
            } => {
                let old = std::mem::take(rows).into_iter();
                *rows = old.map(|(p, at)| (m.path(&p).unwrap_or(p), at)).collect();
                *checked = checked
                    .iter()
                    .map(|p| m.path(p).unwrap_or(p.clone()))
                    .collect();
                if let crate::batch::Show::OnScreen(Some(photo)) = show {
                    m.follow(photo);
                }
                entries.iter_mut().for_each(|e| e.follow(m));
            }
            Self::Folder(back) => back.work.follow(m),
            Self::Renames {
                units, made, are, ..
            } => {
                are.follow(m);
                let files = units.iter_mut().flat_map(|u| &mut u.files);
                files
                    .flat_map(|f| [&mut f.from, &mut f.to])
                    .chain(made)
                    .for_each(|p| _ = m.follow(p));
            }
            Self::Again(action) => action.follow(m),
            Self::Deselected { place, ids, .. } => {
                m.follow(&mut place.1);
                *ids = ids
                    .iter()
                    .map(|id| m.id(id).unwrap_or(id.clone()))
                    .collect();
            }
            Self::Library { .. } | Self::LibraryDelete(_) => {}
        }
    }

    /// Blaze has taken back an edit of its own in this file, which put a new one in its place. What was to be undone before that edit finds the file it left, only
    /// that it's `now` and not `was`.
    pub(crate) fn restamp(
        &mut self,
        path: &std::path::Path,
        was: Option<crate::file_stamp::FileStamp>,
        now: Option<crate::file_stamp::FileStamp>,
    ) {
        match self {
            Self::SaveRotation { path: p, saved, .. } if p == path && *saved == was => *saved = now,
            Self::Sorted { files, .. } => files.iter_mut().for_each(|f| f.restamp(path, was, now)),
            Self::Batch { entries, .. } => {
                (entries.iter_mut()).for_each(|e| e.restamp(path, was, now));
            }
            Self::Renames { are, .. } => are.restamp(path, was, now),
            Self::Again(action) => action.restamp(path, was, now),
            _ => {}
        }
    }

    /// Forget where in the deck it was.
    pub(crate) fn leave_deck(&mut self) {
        match self {
            Self::Deletion { index, .. } | Self::Sorted { index, .. } => *index = None,
            Self::Batch { entries, rows, .. } => {
                rows.clear();
                entries.iter_mut().for_each(Self::leave_deck);
            }
            Self::Again(action) => action.leave_deck(),
            // These never had a place in it.
            Self::SaveRotation { .. }
            | Self::Renames { .. }
            | Self::Folder(_)
            | Self::Library { .. }
            | Self::Deselected { .. }
            | Self::LibraryDelete(_) => {}
        }
    }

    /// Whether all of it was about entries of the Trash that are gone.
    fn is_nothing(&self, gone: &HashSet<Key>) -> bool {
        use crate::folder_work::FolderWork;
        match self {
            UndoAction::Deletion { handle, .. } => gone.contains(&handle.key()),
            UndoAction::Folder(back) => match &back.work {
                FolderWork::Restore { handle, .. } => gone.contains(&handle.key()),
                _ => false,
            },
            UndoAction::Batch { entries, .. } => entries.is_empty(),
            UndoAction::Again(action) => action.is_nothing(gone),
            _ => false,
        }
    }

    /// Take those out of it. What's left of a command for many says how many that is.
    fn forget(&mut self, gone: &HashSet<Key>) {
        match self {
            UndoAction::Deletion { movie, .. } => {
                movie.take_if(|m| gone.contains(&m.key()));
            }
            UndoAction::Batch {
                title,
                photos,
                entries,
                ..
            } => {
                let before = entries.len();
                entries.iter_mut().for_each(|e| e.forget(gone));
                entries.retain(|e| !e.is_nothing(gone));
                let deleted = entries
                    .iter()
                    .all(|e| matches!(e, UndoAction::Deletion { .. }));
                if entries.len() < before && deleted {
                    *title = format!("Delete {}", crate::batch::titled(entries.len(), *photos));
                }
            }
            UndoAction::Again(action) => action.forget(gone),
            _ => {}
        }
    }

    /// The dynamic Edit-menu title for this action, naming the specific file so the menu shows
    /// *exactly* what the next undo will reverse (e.g. "Undo Delete a.jpg"). A long file name is
    /// middle-elided (`elide_name`) so the menu item stays a sane width on both shells; both the
    /// winit menu (muda) and the macOS `NSMenuItem` take an arbitrary title string, so this is
    /// portable. Returns an owned `String` because the file name is per-entry, not static.
    pub fn menu_label(&self) -> String {
        match self {
            UndoAction::SaveRotation { path, .. } => {
                let name = crate::engine::file_name_of(&path.to_string_lossy());
                format!("Undo Rotate {}", elide_name(&name))
            }
            UndoAction::Deletion { name, .. } => format!("Undo Delete {}", elide_name(name)),
            UndoAction::Sorted { name, .. } => format!("Undo Sort {}", elide_name(name)),
            UndoAction::Batch { title, .. } | UndoAction::Library { title, .. } => {
                format!("Undo {title}")
            }
            // It was one of a command for many, or one that somebody has pasted, so nobody has sorted anything.
            UndoAction::Again(action) => match &**action {
                UndoAction::Sorted { name, mode, .. } => {
                    let what = match mode {
                        crate::quick_sort::SortMode::Move => "Move",
                        crate::quick_sort::SortMode::Copy => "Copy",
                    };
                    format!("Undo {what} {}", elide_name(name))
                }
                action => action.menu_label(),
            },
            UndoAction::Folder(back) => back.work.undo_label(),
            UndoAction::Renames { all, units, .. } => {
                let folders = units.iter().any(|u| u.is_folder());
                format!("Undo {}", crate::rename_words::rename(*all, folders))
            }
            UndoAction::Deselected { .. } => "Undo Uncheck All".into(),
            UndoAction::LibraryDelete(_) => "Undo Delete…".into(),
        }
    }
}

/// Whether there's a folder for this file at the moment. Asks its drive.
pub(crate) fn folder_is_there(file: &std::path::Path) -> bool {
    file.parent().is_some_and(std::path::Path::is_dir)
}

/// `a.jpg to “trip”`, for a file that's back in a folder nobody is looking at.
pub(crate) fn back_in(path: &std::path::Path) -> String {
    let name = |p: &std::path::Path| crate::engine::file_name_of(&p.to_string_lossy());
    match path.parent().map(name).filter(|folder| !folder.is_empty()) {
        Some(folder) => format!("{} to “{folder}”", name(path)),
        None => name(path),
    }
}

/// Cap a file name for the Edit ▸ Undo menu label. Names within [`MENU_NAME_MAX`] pass through;
/// longer ones are **middle-elided** — head + `…` + tail — so both the start and the extension
/// stay visible ("my_very_long_photo_na…3821.jpg"). Counts by `char` (Unicode scalar) so it never
/// splits mid-codepoint on a non-ASCII name.
fn elide_name(name: &str) -> String {
    /// Longest file name shown in full; longer names elide to exactly this many chars.
    const MENU_NAME_MAX: usize = 32;
    /// Tail kept past the ellipsis — enough for a short suffix + a 3–4 char extension.
    const TAIL: usize = 8;
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= MENU_NAME_MAX {
        return name.to_string();
    }
    let head: String = chars[..MENU_NAME_MAX - TAIL - 1].iter().collect();
    let tail: String = chars[chars.len() - TAIL..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_thats_done_late_goes_where_it_was_given() {
        let mut s = UndoStack::default();
        let undo = |name: &str| UndoAction::SaveRotation {
            path: PathBuf::from(name),
            prev: 1,
            was: None,
            saved: None,
        };
        let names = |s: &UndoStack| -> String {
            let last = |u: &UndoAction| u.menu_label().chars().last().unwrap();
            s.iter().map(last).collect()
        };
        s.push(undo("a"));
        let b = s.reserve();
        s.push(undo("c"));
        let d = s.reserve();
        let e = s.reserve();
        s.push(undo("f"));
        s.settle(b, Some(undo("b")));
        s.settle(d, None); // it failed
        s.settle(e, Some(undo("e")));
        assert_eq!(names(&s), "abcef");
        // Undone meanwhile, and something else done after that.
        let g = s.reserve();
        s.pop();
        s.pop();
        s.push(undo("h"));
        s.settle(g, Some(undo("g")));
        assert_eq!(names(&s), "abcgh");
        let i = s.reserve();
        s.clear();
        s.settle(i, Some(undo("i")));
        assert_eq!(names(&s), "i");
    }

    #[test]
    fn one_can_be_taken_out_of_the_middle() {
        let mut s = UndoStack::default();
        let deselected = |words: &str| UndoAction::Deselected {
            place: Default::default(),
            ids: Default::default(),
            words: words.into(),
        };
        let names = |s: &UndoStack| -> String {
            let word = |u: &UndoAction| match u {
                UndoAction::Deselected { words, .. } => words.clone(),
                _ => "?".into(),
            };
            s.iter().map(word).collect()
        };
        s.push(deselected("a"));
        let b = s.reserve();
        s.push(deselected("c"));
        let d = s.reserve();
        s.push(deselected("e"));
        let is = |name: &'static str| move |u: &UndoAction| matches!(u, UndoAction::Deselected { words, .. } if words == name);
        assert!(s.take(is("c")).is_some() && s.take(is("c")).is_none());
        s.settle(b, Some(deselected("b")));
        s.settle(d, Some(deselected("d")));
        assert_eq!(names(&s), "abde");
    }

    #[test]
    fn save_rotation_labels_itself_with_the_file_name() {
        let a = UndoAction::SaveRotation {
            path: PathBuf::from("photos/a.jpg"),
            prev: 1,
            was: None,
            saved: None,
        };
        assert_eq!(a.menu_label(), "Undo Rotate a.jpg");
    }

    #[test]
    fn a_short_name_passes_through_a_long_one_middle_elides() {
        assert_eq!(elide_name("a.jpg"), "a.jpg");
        assert_eq!(elide_name("IMG_1234.jpg"), "IMG_1234.jpg");
        let long = "my_very_long_vacation_photo_from_2026.jpeg";
        let out = elide_name(long);
        assert!(out.contains('…'), "long name elides: {out}");
        assert_eq!(out.chars().count(), 32, "elides to exactly the cap: {out}");
        assert!(out.starts_with("my_very_long"), "keeps the head: {out}");
        assert!(out.ends_with(".jpeg"), "keeps the extension: {out}");
    }
    // A `Deletion` can't be constructed in a unit test (its `RestoreHandle` wraps a private
    // trash handle with no public constructor), so its "Undo Delete <name>" label and
    // cross-rebuild survival are exercised by the reinsertion + round-trip paths instead.
}
