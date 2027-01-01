//! Rename (task #360): one file gets another name in its folder, and what belongs to it goes along. The work itself is a Quick
//! Sort's ([`crate::quick_sort::file_photo`]) into the folder it's in, and so is the Undo. The tests are with those of the other
//! commands, in `batch_tests.rs`.

use super::compare::path_id;
use super::*;
use crate::batch::{is_picture, What};
use crate::browse::{Place, Spot};
use crate::file_stamp::Asked;
use crate::folder_work::{FolderJob, FolderWork, Moved, UNTITLED};
use crate::quick_sort::{SortJob, SortMode, SortWork};
use crate::rename::name_trouble;

impl AppCore {
    /// Give a file another name, whether the viewer has it or not. `Err`: why it can't have that one, in words for the person.
    /// Whether the name is taken turns out on the way, and is said then: this asks no drive.
    pub fn rename_file(&mut self, path: &Path, name: &str) -> Result<(), String> {
        self.rename_the_file(path, name, None)
    }

    /// `asked`: what it was when somebody began to type.
    pub(super) fn rename_the_file(
        &mut self,
        path: &Path,
        name: &str,
        asked: Option<Asked>,
    ) -> Result<(), String> {
        let old = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = match name.trim().is_empty() {
            true => name.to_string(), // that's said below
            false => crate::rename::with_ending(&old.unwrap_or_default(), name),
        };
        let name = name.as_str();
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
            along: match &asked {
                Some(asked) => asked.along().clone(),
                None => self.along_from_the_viewer(path),
            },
            index,
            src: path.to_path_buf(),
            dest_dir: folder,
            mode: SortMode::Move,
            makes_folder: false,
            name: Some(name.to_string()),
            slot_label: String::new(),
            seen: None,
            asked,
            batch: Some(id),
            undo_place: 0,
        };
        self.submit_for(id, SortWork::File(job));
        self.batch_ended(id); // when it couldn't be handed over
        Ok(())
    }

    /// The same files under other names. They keep their places in the viewer until the folder is read again, and their checks.
    pub(super) fn files_were_renamed(&mut self, renamed: &[(PathBuf, PathBuf)]) {
        if renamed.is_empty() {
            return;
        }
        let ids: std::collections::HashMap<String, String> = renamed
            .iter()
            .map(|(old, new)| (path_id(old), path_id(new)))
            .collect();
        crate::text_file::proven::follow(renamed);
        self.selection.rename(renamed, &ids);
        self.rename_window_follows(|p| {
            let new = renamed.iter().find(|(old, _)| old == p);
            new.map(|(_, new)| new.clone())
        });
        self.browse.rename(&ids);
        self.video_resume.follow(|key| ids.get(key).cloned());
        if self.scanning {
            // The next batch of what was found still has the old names. Two may have changed places.
            self.deleted
                .extend(renamed.iter().map(|(old, _)| old.clone()));
            renamed
                .iter()
                .for_each(|(_, new)| _ = self.deleted.remove(new));
        }
        let to: std::collections::HashMap<&Path, &Path> = renamed
            .iter()
            .map(|(old, new)| (old.as_path(), new.as_path()))
            .collect();
        let mut some = false;
        let mut one = |path: &Path| {
            let new = to.get(path);
            some |= new.is_some();
            new.map_or(path, |p| *p).to_path_buf()
        };
        let all = (0..self.source.len()).filter_map(|i| self.source.path(i));
        let paths: Vec<PathBuf> = all.map(&mut one).collect();
        if !some {
            return;
        }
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
        self.rename_the_folder(folder, name, None)
    }

    pub(super) fn rename_the_folder(
        &mut self,
        folder: &Path,
        name: &str,
        asked: Option<Asked>,
    ) -> Result<(), String> {
        if folder.file_name().is_some_and(|n| n == name) {
            return Ok(());
        }
        if let Some(trouble) = name_trouble(name) {
            return Err(trouble.into());
        }
        let (Some(parent), Some(_)) = (folder.parent(), folder.file_name()) else {
            return Err("That can't be renamed.".into()); // a drive
        };
        if let Some(why) = self.folder_stays(folder) {
            return Err(why);
        }
        let to = parent.join(name);
        self.flush_pending_delete();
        self.let_go_of(folder);
        let from = folder.to_path_buf();
        self.folder_command(What::Rename, FolderWork::Rename { from, to }, asked)
    }

    /// A new folder in this one, called as the system calls one without a name. Browse has it selected once it's there.
    pub fn new_folder(&mut self, parent: &Path) -> Result<(), String> {
        let (parent, name) = (parent.to_path_buf(), UNTITLED.to_string());
        self.folder_command(What::NewFolder, FolderWork::New { parent, name }, None)
    }

    fn folder_command(
        &mut self,
        what: What,
        work: FolderWork,
        asked: Option<Asked>,
    ) -> Result<(), String> {
        if self.batch_running() || self.quick_sort_queue().busy() {
            return Err("Still working on the last command".into());
        }
        let batch = self.next_batch();
        self.open_batch(batch, what, 1, false);
        let mut job = FolderJob::new(work, batch);
        job.asked = asked;
        self.submit_for(batch, SortWork::Folder(job));
        self.batch_ended(batch); // when it couldn't be handed over
        Ok(())
    }

    /// Browse shows the new folder, and it's the one that's selected.
    pub(super) fn browse_folder_made(&mut self, folder: &Path) {
        let listed = |f: &Path| match &self.browse.place {
            Place::Folder(place) => f == place || self.browse.open.contains(f),
            Place::Deck => self.browse.is_nested() && self.browse.open.contains(f),
            Place::Packed(_) | Place::Checked => false,
        };
        if folder.parent().is_some_and(listed) {
            let spot = Spot {
                entry: crate::browse::NOT_YET,
                id: path_id(folder),
            };
            self.browse.name_wanted = Some(spot.id.clone());
            self.browse_focus_spot(Some(spot));
            // Behind a filter nobody could see it, nor type its name. Whoever sorts the rows now has to know already what's selected.
            if !self.browse.filter.is_empty() {
                self.browse_set_filter("");
            }
            self.browse.stale = true;
        }
    }

    /// Every path below it begins with another name now, wherever Blaze has one. Undo's entries have followed already.
    pub(super) fn folder_was_renamed(&mut self, m: &Moved) {
        crate::text_file::proven::moved(|p| m.path(p), m.pairs().map(|(_, to)| to));
        self.selection.follow(m);
        self.rename_window_follows(|p| m.path(p));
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
