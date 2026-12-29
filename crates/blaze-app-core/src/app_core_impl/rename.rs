//! Rename (task #360): one file gets another name in its folder, and what belongs to it goes along. The work itself is a Quick
//! Sort's ([`crate::quick_sort::file_photo`]) into the folder it's in, and so is the Undo. The tests are with those of the other
//! commands, in `batch_tests.rs`.

use super::compare::path_id;
use super::*;
use crate::batch::{is_picture, What};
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
}
