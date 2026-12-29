//! Rename (task #360): one file gets another name in its folder, and what belongs to it goes along. The work itself is a Quick
//! Sort's ([`crate::quick_sort::file_photo`]) into the folder it's in, and so is the Undo. The tests are with those of the other
//! commands, in `batch_tests.rs`.

use super::compare::path_id;
use super::*;
use crate::batch::{is_picture, What};
use crate::browse::{Place, Spot};
use crate::folder_work::{FolderJob, FolderWork, Moved, UNTITLED};
use crate::quick_sort::{SortJob, SortMode, SortWork};
use crate::rename::name_trouble;

impl AppCore {
    /// Give a file another name, whether the viewer has it or not. `Err`: why it can't have that one, in words for the person.
    /// Whether the name is taken turns out on the way, and is said then: this asks no drive.
    pub fn rename_file(&mut self, path: &Path, name: &str) -> Result<(), String> {
        if path.file_name().is_some_and(|n| n == name) {
            return Ok(()); // as it was
        }
        if let Some(trouble) = name_trouble(name) {
            return Err(trouble.into());
        }
        if self.batch_running() {
            return Err("Still working on the last command".into());
        }
        let Some(folder) = path.parent().map(Path::to_path_buf) else {
            return Err("That can't be renamed.".into());
        };
        if blaze_source::photo_library_of(path).is_some() {
            return Err("What's in a photo library can't be renamed.".into());
        }
        self.flush_pending_delete();
        let index = self.index_of_path(path);
        // On Windows nobody can rename what somebody plays.
        let playing = self.video.as_ref().map(|v| v.item());
        if let Some(item) = playing.filter(|_| playing == index) {
            self.drop_prepared_live();
            if self.video.as_ref().is_some_and(|v| v.is_live_photo()) {
                self.end_live_session(item);
            } else {
                self.stop_video();
            }
        }
        let id = self.next_batch();
        self.open_batch(id, What::Rename, 1, is_picture(path));
        let job = SortJob {
            index,
            src: path.to_path_buf(),
            dest_dir: folder,
            mode: SortMode::Move,
            makes_folder: false,
            name: Some(name.to_string()),
            slot_label: String::new(),
            seen: None,
            batch: Some(id),
            undo_place: 0,
        };
        self.submit_for(id, SortWork::File(job));
        self.batch_ended(id); // when it couldn't be handed over
        Ok(())
    }

    /// The same file under another name. It keeps its place in the viewer until the folder is read again, and its check.
    pub(super) fn file_was_renamed(&mut self, old: &Path, new: &Path) {
        let (was, is) = (path_id(old), path_id(new));
        let folder = old.parent().unwrap_or(Path::new(""));
        self.selection.rename(folder, &was, &is);
        self.video_resume
            .follow(|key| (key == was).then(|| is.clone()));
        self.browse.rename(&was, &is);
        if self.scanning {
            // The next batch of what was found still has the old name.
            self.deleted.insert(old.to_path_buf());
            self.deleted.remove(new);
        }
        let Some(at) = self.index_of_path(old) else {
            return;
        };
        let all = (0..self.source.len()).filter_map(|i| Some((i, self.source.path(i)?)));
        let name = |(i, path): (usize, &Path)| if i == at { new } else { path }.to_path_buf();
        let paths: Vec<PathBuf> = all.map(name).collect();
        let deck: Arc<dyn ItemSource> =
            Arc::new(FsSource::with_discs_of(self.source.as_ref(), paths));
        let (root, scan_root) = (self.root.clone(), self.scan_root.clone());
        let start = self.playlist.current().unwrap_or(0);
        self.install_playlist(deck, root, scan_root, self.recursive, start, false);
        self.deck_reordered = self.scanning;
    }

    // ── Folders ──

    /// Give a folder another name. What's in it, and all that Blaze knows about that, goes along.
    pub fn rename_folder(&mut self, folder: &Path, name: &str) -> Result<(), String> {
        if folder.file_name().is_some_and(|n| n == name) {
            return Ok(());
        }
        if let Some(trouble) = name_trouble(name) {
            return Err(trouble.into());
        }
        let (Some(parent), Some(_)) = (folder.parent(), folder.file_name()) else {
            return Err("That can't be renamed.".into()); // a drive
        };
        if blaze_source::photo_library_of(folder).is_some() {
            return Err("What's in a photo library can't be renamed.".into());
        }
        // An archive, a PDF or a disc is read by its path again and again.
        let packed = self.disk_container().or(self
            .scan_root
            .as_deref()
            .filter(|_| self.disc_title_count() > 0));
        if packed.is_some_and(|p| p.starts_with(folder)) {
            return Err("Something in that folder is open. Go to another folder first.".into());
        }
        let to = parent.join(name);
        self.flush_pending_delete();
        // A film that's read holds its folder on Windows.
        let playing = self.video.as_ref().map(|v| v.item());
        let inside = playing
            .and_then(|i| self.source.path(i))
            .is_some_and(|p| p.starts_with(folder));
        if inside {
            self.drop_prepared_live();
            self.stop_video();
        }
        let from = folder.to_path_buf();
        self.folder_command(What::Rename, FolderWork::Rename { from, to })
    }

    /// A new folder in this one, called as the system calls one without a name. Browse has it selected once it's there.
    pub fn new_folder(&mut self, parent: &Path) -> Result<(), String> {
        let (parent, name) = (parent.to_path_buf(), UNTITLED.to_string());
        self.folder_command(What::NewFolder, FolderWork::New { parent, name })
    }

    fn folder_command(&mut self, what: What, work: FolderWork) -> Result<(), String> {
        if self.batch_running() || self.quick_sort_queue().busy() {
            return Err("Still working on the last command".into());
        }
        let batch = self.next_batch();
        self.open_batch(batch, what, 1, false);
        self.submit_for(batch, SortWork::Folder(FolderJob { work, batch }));
        self.batch_ended(batch); // when it couldn't be handed over
        Ok(())
    }

    /// Browse shows the new folder, and it's the one that's selected.
    pub(super) fn browse_folder_made(&mut self, folder: &Path) {
        let listed = |f: &Path| match &self.browse.place {
            Place::Folder(place) => f == place || self.browse.open.contains(f),
            Place::Deck => false,
        };
        if folder.parent().is_some_and(listed) {
            let spot = Spot {
                entry: usize::MAX, // it isn't listed yet
                id: path_id(folder),
            };
            self.browse.name_wanted = Some(spot.id.clone());
            self.browse_focus_spot(Some(spot));
            self.browse.stale = true;
        }
    }

    /// Every path below it begins with another name now, wherever Blaze has one. Undo's entries have followed already.
    pub(super) fn folder_was_renamed(&mut self, m: &Moved) {
        self.selection.follow(m);
        self.video_resume.follow(|key| m.id(key));
        self.browse.follow(m);
        self.trees_follow(m);
        self.climb_anchor.iter_mut().for_each(|a| _ = m.follow(a));
        self.deleted = self
            .deleted
            .drain()
            .map(|p| m.path(&p).unwrap_or(p))
            .collect();
        self.settings_follow(m);
        self.deck_follows(m);
        self.emit_panels_changed();
    }

    /// Folders that somebody has told Blaze about. A Quick Sort would otherwise make the old one again.
    fn settings_follow(&mut self, m: &Moved) {
        let s = &mut self.settings;
        let mut some = false;
        let slots = s.quick_sort.iter_mut().filter_map(|s| s.folder.as_mut());
        let one = [&mut s.picker_dir, &mut s.last_folder]
            .into_iter()
            .flatten();
        for folder in s.pinned_folders.iter_mut().chain(slots).chain(one) {
            some |= m.follow(folder);
        }
        if some && self.persist_prefs {
            self.settings.save();
        }
    }

    fn deck_follows(&mut self, m: &Moved) {
        let within = m.follow(&mut self.root);
        let scanned = self.scan_root.as_mut().is_some_and(|r| m.follow(r));
        let paths = (0..self.source.len()).filter_map(|i| self.source.path(i));
        let mut some = false;
        let paths: Vec<PathBuf> = paths
            .map(|p| {
                let new = m.path(p);
                some |= new.is_some();
                new.unwrap_or_else(|| p.to_path_buf())
            })
            .collect();
        if some {
            let deck: Arc<dyn ItemSource> =
                Arc::new(FsSource::with_discs_of(self.source.as_ref(), paths));
            let (root, scan_root) = (self.root.clone(), self.scan_root.clone());
            let start = self.playlist.current().unwrap_or(0);
            self.install_playlist(deck, root, scan_root, self.recursive, start, false);
        }
        if some || within || scanned {
            // It may be in another place among the others, and a search that's still on goes by the old name.
            self.rescan_current_folder();
        }
    }
}
