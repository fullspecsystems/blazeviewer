//! One command for everything that's selected (task #259): the `AppCore` half of [`crate::batch`].
//!
//! The photos leave the deck at once, as with one photo, and the worker does the rest. One that
//! couldn't be moved comes back, still selected. The whole command is one entry for Undo. The one
//! exception: a Delete that would delete for good on a drive without a Trash asks first, and
//! nothing leaves until the answer.

use super::compare::{item_id, path_id};
use super::*;
use crate::batch::{count, Batch, Placed, Refused, What};
use crate::file_stamp::FileStamp;
use crate::quick_sort::{SortDone, SortJob, SortMode, SortWork, TrashJob, NO_TRASH};
use std::collections::{HashMap, HashSet};

/// How long a command may take before it says that it's at work.
const SAY_AFTER: Duration = Duration::from_millis(500);

impl AppCore {
    /// The selected files that a command can work on, with their places in the deck. Things without
    /// a file of their own (photos in an archive, PDF pages) and photo libraries aren't among them.
    fn selected_files(&self) -> Vec<Placed> {
        let files = self.selection.items();
        let files = files.iter().filter_map(|&i| {
            let path = self.source.path(i)?;
            (blaze_source::photo_library_of(path).is_none()).then(|| (i, path.to_path_buf()))
        });
        files.collect()
    }

    /// Whether the commands for the selection have anything to work on.
    pub fn can_act_on_selected(&self) -> bool {
        // Discs, which have no file of their own, come before all files. So the last one tells.
        let last = self.selection.items().last().copied();
        last.is_some_and(|i| self.source.path(i).is_some())
    }

    /// Everything that's selected goes to the Trash.
    pub fn trash_selected(&mut self) {
        self.flush_pending_delete();
        let files = self.selected_files();
        // A drive that deletes for good instead (Windows says so beforehand): ask first, as `Del`
        // does for one photo, and let nothing leave or move until the answer.
        let (bin, nobin): (Vec<Placed>, Vec<Placed>) = files
            .into_iter()
            .partition(|(_, path)| crate::delete::will_recycle(path));
        if nobin.is_empty() || self.dialog_open || self.quitting() {
            return self.start_batch(
                What::Trash,
                None,
                bin.into_iter().chain(nobin).collect(),
                HashMap::new(),
            );
        }
        let photos = nobin.iter().all(|&(i, _)| self.is_picture(i));
        let refused: Vec<Refused> = nobin
            .into_iter()
            .map(|(_, path)| Refused {
                seen: FileStamp::of(&path),
                movie: crate::live_pair::live_photo_movie(&path),
                path,
            })
            .collect();
        let (many, name) = match &refused[..] {
            [one] => (false, refused_name(one)),
            all => (true, count(all.len(), photos)),
        };
        self.selection.refused = refused;
        self.selection.recycle_after = bin.into_iter().map(|(_, path)| path).collect();
        self.pending_confirm_delete = None;
        self.dialog_open = true;
        self.effects
            .push(contract::CoreEffect::ShowDeleteConfirm { name, many });
    }

    /// Everything that's selected goes to the folder of Quick Sort slot `index` (from 0).
    pub fn sort_selected(&mut self, index: u8) {
        // Files may be checked in Browse as well, and these aren't those.
        if self.browse_keeps_it() {
            return;
        }
        if self.library_can_change() {
            return self.add_to_album_slot(index, true);
        }
        let slot = self.settings.quick_sort.get(index as usize).cloned();
        let Some((slot, folder)) = slot
            .and_then(|s| Some((s.display_label(), s.folder?, s.mode)))
            .map(|(label, folder, mode)| ((label, mode), folder))
        else {
            self.show_toast(&format!(
                "No folder set for Quick Sort {}",
                index as usize + 1
            ));
            return;
        };
        let (to, mode) = slot;
        self.flush_pending_delete();
        let files = self.selected_files();
        self.start_batch(What::File { to, mode }, Some(folder), files, HashMap::new());
    }

    /// `asked` = what the question was about, by place in the deck. Only for good.
    fn start_batch(
        &mut self,
        what: What,
        folder: Option<PathBuf>,
        mut files: Vec<Placed>,
        asked: HashMap<usize, Refused>,
    ) {
        if files.is_empty() {
            if !self.selection.is_empty() {
                self.show_toast("Only files can be moved or deleted");
            }
            return;
        }
        if let (Some(folder), What::File { to, .. }) = (&folder, &what) {
            files.retain(|(_, path)| path.parent() != Some(folder));
            if files.is_empty() {
                self.show_toast(&format!("Already in “{to}”"));
                return;
            }
        }
        if self.undoing() {
            // The photos that are on their way back would lose their places.
            self.show_toast("Still working on the last command");
            return;
        }
        let leaves = !matches!(
            &what,
            What::File {
                mode: SortMode::Copy,
                ..
            }
        );
        let playing = self.video.as_ref().map(|v| v.item());
        let held = playing.filter(|i| leaves && files.iter().any(|(at, _)| at == i));
        if let Some(item) = held {
            self.drop_prepared_live();
            if self.video.as_ref().is_some_and(|v| v.is_live_photo()) {
                self.end_live_session(item);
            } else {
                self.stop_video();
            }
        }
        let photos = files.iter().all(|&(i, _)| self.is_picture(i));
        let id = self.next_batch();
        self.open_batch(id, what.clone(), files.len(), photos);
        if let Some(b) = self.selection.batches.last_mut().filter(|_| leaves) {
            b.taken = files.iter().map(|&(i, _)| i).collect();
        }
        for (index, path) in &files {
            let (index, path) = (*index, path.clone());
            let work = match (&what, &folder) {
                (What::File { to, mode }, Some(folder)) => SortWork::File(SortJob {
                    index,
                    src: path,
                    dest_dir: folder.clone(),
                    mode: *mode,
                    slot_label: to.clone(),
                    seen: None,
                    batch: Some(id),
                    undo_place: 0,
                }),
                _ => SortWork::Trash(TrashJob {
                    index,
                    path,
                    permanent: what == What::Delete,
                    held: held == Some(index),
                    seen: asked.get(&index).and_then(|r| r.seen),
                    movie: asked.get(&index).and_then(|r| r.movie.clone()),
                    batch: id,
                }),
            };
            self.submit_for(id, work);
        }
        let source = self.source.clone();
        let ids = files.iter().map(|&(i, _)| (i, item_id(source.as_ref(), i)));
        self.selection.set(ids, false);
        if self.selection.is_empty() {
            self.selection.only = false;
        }
        if leaves {
            self.stop_playback();
            self.take_out(files.into_iter().map(|(i, _)| i).collect());
        }
        self.selection_changed();
        self.batch_ended(id); // when nothing could be handed over
    }

    fn is_picture(&self, item: usize) -> bool {
        let kind = crate::video::item_kind(self.source.as_ref(), item);
        kind == crate::video::LibraryItemKind::Image
            && !blaze_decode::pdf::is_pdf(self.source.name(item))
    }

    fn next_batch(&mut self) -> u64 {
        self.selection.next_batch += 1;
        self.selection.next_batch
    }

    fn open_batch(&mut self, id: u64, what: What, total: usize, photos: bool) {
        self.selection.batches.push(Batch {
            id,
            what,
            total,
            left: total,
            photos,
            taken: Vec::new(),
            undo: Vec::new(),
            later: Vec::new(),
            again: false,
            withdrawn: Vec::new(),
            one: false,
            touched: Vec::new(),
            returned: Vec::new(),
            failed: Vec::new(),
            refused: Vec::new(),
            movies_left: 0,
            copies_left: 0,
            companions_left: 0,
            kept: Vec::new(),
            undo_place: self.undo_stack.reserve(),
            elsewhere: false,
            since: self.now,
            said: false,
        });
    }

    fn submit_for(&mut self, id: u64, work: SortWork) {
        if !self.quick_sort_queue().submit(work) {
            // The worker is gone, which only a crash of its thread can do.
            if let Some(b) = self.selection.batches.iter_mut().find(|b| b.id == id) {
                b.left -= 1;
            }
        }
    }

    /// Take these photos out of the deck. The one on screen stays there if it isn't one of them.
    fn take_out(&mut self, gone: HashSet<usize>) {
        let at = self.playlist.current().unwrap_or(0);
        let stays = |i: &usize| !gone.contains(i);
        let near = (at..self.source.len()).chain((0..at).rev()).find(stays);
        let start = near.map(|to| (0..to).filter(stays).count());
        self.leave_deck(&gone, start);
    }

    /// These files aren't there any more, so the deck shouldn't show them.
    pub(super) fn take_out_paths(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        self.flush_pending_delete();
        let gone: HashSet<&Path> = gone.iter().map(PathBuf::as_path).collect();
        let is_gone = |i: &usize| self.source.path(*i).is_some_and(|p| gone.contains(p));
        let items: HashSet<usize> = (0..self.source.len()).filter(is_gone).collect();
        if !items.is_empty() {
            self.take_out(items);
        }
    }

    pub(super) fn batch_running(&self) -> bool {
        !self.selection.batches.is_empty()
    }

    fn undoing(&self) -> bool {
        self.selection.batches.iter().any(|b| b.what == What::Undo)
    }

    /// Something came back from the worker. Takes it when it belongs to a batch.
    pub(super) fn batch_took(&mut self, current: bool, done: SortDone) -> Option<SortDone> {
        let id = match &done {
            SortDone::Filed(job, _) => job.batch,
            SortDone::Undone { batch, .. } => *batch,
            SortDone::Trashed(job, _) => Some(job.batch),
            SortDone::Restored { batch, .. } => Some(*batch),
        };
        let Some(id) = id else {
            return Some(done);
        };
        let b = self.selection.batches.iter_mut().find(|b| b.id == id)?;
        b.left = b.left.saturating_sub(1);
        b.elsewhere |= !current;
        if let SortDone::Undone { index: None, .. } | SortDone::Restored { index: None, .. } = &done
        {
            b.elsewhere = true; // another folder was opened before that was asked for
        }
        match &done {
            SortDone::Filed(job, Ok(outcome)) => {
                b.touches(&job.src);
                b.touches(&outcome.dest);
            }
            SortDone::Undone { from, to, .. } => {
                b.touches(from);
                b.touches(to);
            }
            SortDone::Trashed(job, _) => b.touches(&job.path),
            SortDone::Restored { path, .. } => b.touches(path),
            SortDone::Filed(_, Err(_)) => {}
        }
        let name = |p: &Path| crate::engine::file_name_of(&p.to_string_lossy());
        match done {
            SortDone::Filed(job, Ok(outcome)) => {
                b.companions_left += outcome.sidecar_failures;
                // Copied, but the original couldn't be removed: it's still here, and so is the copy.
                if job.mode == SortMode::Move && outcome.mode == SortMode::Copy {
                    let why = "copied, but the original couldn't be removed".to_string();
                    b.failed.push(((job.index, job.src.clone()), why));
                }
                b.undo.push(UndoAction::Sorted {
                    index: Some(job.index),
                    name: name(&job.src),
                    from: job.src,
                    to: outcome.dest,
                    sidecars: outcome.sidecars,
                    files: outcome.files,
                    mode: outcome.mode,
                });
            }
            SortDone::Filed(job, Err(e)) => b.failed.push(((job.index, job.src), e)),
            SortDone::Trashed(job, Ok(trashed)) => {
                b.movies_left += usize::from(trashed.movie_stayed);
                if let Some(handle) = trashed.handle {
                    b.undo.push(UndoAction::Deletion {
                        index: Some(job.index),
                        name: name(&job.path),
                        path: job.path,
                        handle,
                        movie: trashed.movie,
                    });
                }
            }
            SortDone::Trashed(job, Err(e)) => {
                if e.starts_with(NO_TRASH) {
                    b.refused.push(Refused {
                        path: job.path.clone(),
                        seen: job.seen,
                        movie: job.movie,
                    });
                }
                b.failed.push(((job.index, job.path), e));
            }
            SortDone::Undone {
                index,
                from,
                to,
                mode,
                result,
                again,
                ..
            } => match result {
                // A copy went away again. The photo never left.
                Ok(_) if mode == SortMode::Copy => {
                    b.kept.push(from);
                    b.withdrawn.push(to);
                }
                Ok(how) => {
                    if how == mode {
                        b.withdrawn.push(to);
                    }
                    b.copies_left += usize::from(how != mode);
                    b.returned.push((index.unwrap_or_default(), from));
                }
                Err(e) => {
                    let file = (index.unwrap_or_default(), from);
                    b.failed.push((file, format!("{e:?}")));
                    b.later.extend(again.filter(|_| !b.again).map(|a| *a));
                }
            },
            SortDone::Restored {
                index,
                path,
                movie_stayed,
                result,
                again,
                ..
            } => match result {
                Ok(()) => {
                    b.movies_left += usize::from(movie_stayed);
                    b.returned.push((index.unwrap_or_default(), path));
                }
                Err(e) => {
                    b.failed.push(((index.unwrap_or_default(), path), e));
                    b.later.extend(again.filter(|_| !b.again).map(|a| *a));
                }
            },
        }
        self.batch_ended(id);
        None
    }

    /// Close the books on a batch, once its last file is done.
    fn batch_ended(&mut self, id: u64) {
        let batches = &mut self.selection.batches;
        let Some(at) = batches.iter().position(|b| b.id == id && b.left == 0) else {
            return;
        };
        let mut b = batches.remove(at);
        for ((_, path), why) in &b.failed {
            let (file, why) = (crate::console::file(path), crate::console::reason(why));
            eprintln!("{}: {file}: {why}", b.working());
        }
        let undoing = b.what == What::Undo;
        let (problem, failed) = (b.problem(), b.failed.len()); // before it's taken apart
        let mut undo = (!b.undo.is_empty()).then(|| UndoAction::Batch {
            title: b.title(),
            photos: b.photos,
            entries: std::mem::take(&mut b.undo),
        });
        undo = undo.or_else(|| b.take_later());
        if let Some(undo) = undo.as_mut().filter(|_| b.elsewhere) {
            undo.leave_deck();
        }
        self.undo_stack.settle(b.undo_place, undo);
        self.browse_hears_of(&b.touched);
        // After an undo the ones that came back are in the deck again. Otherwise it's the ones
        // that never left their folder.
        let back = match undoing {
            true => std::mem::take(&mut b.returned),
            false => b.stayed(),
        };
        // The folder that's open now may be the one they had been sorted into, or have that below it.
        self.take_out_paths(&b.withdrawn);
        // One file that's back in a folder nobody is looking at: which one, and where.
        let mut one = None;
        if let ([(_, file)], true) = (&back[..], b.one) {
            one = Some(format!(
                "Restored {}",
                crate::engine::file_name_of(&file.to_string_lossy())
            ));
        }
        if b.elsewhere {
            let back: Vec<PathBuf> = back.into_iter().map(|(_, path)| path).collect();
            self.files_came_back(&back);
            if let ([file], true) = (&back[..], undoing) {
                one = Some(format!("Restored {}", crate::undo::back_in(file)));
            }
        } else {
            let back: Vec<Placed> = back.into_iter().filter(|(_, p)| p.is_file()).collect();
            let kept = std::mem::take(&mut b.kept);
            if !back.is_empty() || !kept.is_empty() {
                let paths = back.iter().map(|(_, p)| p).chain(&kept);
                // Those a command was about are selected again, as they were. One file by itself never was, for that.
                let ids: Vec<_> = paths.map(|p| path_id(p)).collect();
                self.selection.expect(ids.into_iter().filter(|_| !b.one));
                if !back.is_empty() && (undoing || !b.taken.is_empty()) {
                    let first = back.iter().min().map(|(_, p)| p.clone());
                    self.reinsert(back, first.as_deref().filter(|_| undoing));
                }
                self.selection_arrives();
                self.selection_changed();
            }
        }
        if !b.refused.is_empty() && !b.elsewhere && !self.dialog_open && !self.quitting() {
            // As for one photo: offer the only thing that's left. It can come a while after the
            // command, so never on top of something else.
            let (many, name) = match &b.refused[..] {
                [one] => (false, refused_name(one)),
                all => (true, count(all.len(), b.photos)),
            };
            self.selection.refused = std::mem::take(&mut b.refused);
            self.pending_confirm_delete = None;
            self.dialog_open = true;
            self.effects
                .push(contract::CoreEffect::ShowDeleteConfirm { name, many });
            let all = b.failed.len();
            b.failed.retain(|(_, why)| !why.starts_with(NO_TRASH));
            if b.failed.is_empty() {
                // The question speaks for those. What else there is to say is about the others.
                b.total -= all;
                if b.movies_left == 0 {
                    return;
                }
            }
        }
        let problem = if b.failed.len() < failed {
            b.problem()
        } else {
            problem
        };
        match problem {
            Some(problem) => self.file_failed(&problem),
            None => {
                let icon = match b.what {
                    What::Trash => ToastIcon::Recycle,
                    What::Delete => ToastIcon::Delete,
                    What::File { .. } => ToastIcon::Sorted,
                    What::Undo => ToastIcon::Undo,
                };
                self.show_toast_icon(&one.unwrap_or_else(|| b.finished()), icon);
            }
        }
    }

    /// The answer to "Permanently delete 3 photos?". Returns false when the question was about one.
    pub(super) fn answer_batch_confirm(&mut self, confirmed: bool) -> bool {
        let refused = std::mem::take(&mut self.selection.refused);
        let recycle = std::mem::take(&mut self.selection.recycle_after);
        if refused.is_empty() {
            return false;
        }
        if !confirmed {
            return true; // they're in the deck, and still selected
        }
        if !recycle.is_empty() {
            // Asked before anything left: the others go to the Trash now, with the question's.
            self.recycle_after_answer(recycle);
        }
        // Those, wherever they are in the deck by now. An edited one isn't what the question was about.
        // The worker looks at each of them once more right before.
        let same = |r: &Refused| !FileStamp::changed(&r.path, r.seen);
        let same = refused.into_iter().filter(same);
        let mut same: HashMap<PathBuf, Refused> = same.map(|r| (r.path.clone(), r)).collect();
        let place = |i: usize| Some((i, same.remove(self.source.path(i)?)?));
        let asked: HashMap<usize, Refused> = (0..self.source.len()).filter_map(place).collect();
        if asked.is_empty() {
            self.show_toast("Those files have changed. Nothing was deleted.");
            return true;
        }
        let files = asked.iter().map(|(&i, r)| (i, r.path.clone()));
        let mut files: Vec<Placed> = files.collect();
        files.sort();
        self.start_batch(What::Delete, None, files, asked);
        true
    }

    /// The files the Trash can take, from a question asked before anything left, wherever they are
    /// in the deck by now.
    fn recycle_after_answer(&mut self, paths: Vec<PathBuf>) {
        let mut paths: HashSet<PathBuf> = paths.into_iter().collect();
        let place = |i: usize| {
            let path = self.source.path(i)?;
            paths.remove(path).then(|| (i, path.to_path_buf()))
        };
        let files: Vec<Placed> = (0..self.source.len()).filter_map(place).collect();
        if !files.is_empty() {
            self.start_batch(What::Trash, None, files, HashMap::new());
        }
    }

    /// Undo a command for many files.
    /// `again`: it has failed once already.
    pub(super) fn undo_batch(&mut self, photos: bool, entries: Vec<UndoAction>, again: bool) {
        let id = self.next_batch();
        // Many go together as a batch, and that says so by itself.
        let one = entries.len() == 1 && !photos;
        let work = |entry| match entry {
            UndoAction::Sorted {
                index,
                from,
                to,
                sidecars,
                files,
                name,
                mode,
            } => Some(SortWork::Undo {
                index,
                from,
                to,
                sidecars,
                files,
                name,
                mode,
                batch: Some(id),
            }),
            UndoAction::Deletion {
                index,
                path,
                handle,
                movie,
                ..
            } => Some(SortWork::Restore {
                index,
                path,
                handle,
                movie,
                batch: id,
            }),
            // Never in one.
            UndoAction::SaveRotation { .. }
            | UndoAction::Batch { .. }
            | UndoAction::Again(_)
            | UndoAction::Library { .. }
            | UndoAction::Deselected { .. }
            | UndoAction::LibraryDelete(_) => None,
        };
        let work: Vec<_> = entries.into_iter().filter_map(work).collect();
        self.open_batch(id, What::Undo, work.len(), photos);
        if let Some(b) = self.selection.batches.last_mut() {
            b.again = again;
            b.one = again && one;
        }
        for work in work {
            self.submit_for(id, work);
        }
        self.batch_ended(id);
    }

    /// Say that something is happening, when it takes long enough to wonder.
    pub(super) fn batch_takes_long(&mut self) {
        let now = self.now;
        let late = |b: &&mut Batch| !b.said && now.saturating_duration_since(b.since) > SAY_AFTER;
        if let Some(b) = self.selection.batches.iter_mut().find(late) {
            b.said = true;
            let working = b.working();
            self.show_toast(&working);
        }
    }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;

/// How the question names one file: "IMG_1.jpg", or "IMG_1.jpg + IMG_1.mov" for a Live Photo.
fn refused_name(one: &Refused) -> String {
    let name = |p: &Path| crate::engine::file_name_of(&p.to_string_lossy());
    let movie = one.movie.as_ref();
    let movie = movie.map_or(String::new(), |(m, _)| format!(" + {}", name(m)));
    name(&one.path) + &movie
}
