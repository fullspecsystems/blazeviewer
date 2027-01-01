//! One command for everything that's selected (task #259): the `AppCore` half of [`crate::batch`].
//!
//! The photos leave the deck at once, as with one photo, and the worker does the rest. One that
//! couldn't be moved comes back, still selected. The whole command is one entry for Undo. The one
//! exception: a Delete that would delete for good on a drive without a Trash asks first, and
//! nothing leaves until the answer.

use super::compare::{item_id, path_id};
use super::*;
use crate::batch::{count, is_picture, Batch, Placed, Refused, Show, What};
use crate::copying::Command;
use crate::file_stamp::{Asked, Was};
use crate::folder_work::{outermost, FolderBack, FolderJob, FolderWork};
use crate::quick_sort::{SortDone, SortJob, SortMode, SortWork, TrashJob, UndoError, NO_TRASH};
use crate::selection::Then;
use std::collections::HashSet;

/// How long a command may take before it says that it's at work.
pub(super) const SAY_AFTER: Duration = Duration::from_millis(500);

impl AppCore {
    /// The selected files that a command can work on, with their places in the deck. Things without
    /// a file of their own (photos in an archive, PDF pages) and photo libraries aren't among them.
    pub(super) fn selected_files(&self) -> Vec<Placed> {
        let files = self.selection.items();
        let files = files.iter().filter_map(|&i| {
            let path = self.source.path(i)?;
            (blaze_source::photo_library_of(path).is_none()).then(|| (Some(i), path.to_path_buf()))
        });
        let others = self.checked_elsewhere();
        let others = others.iter().map(|path| (None, path.clone()));
        files.chain(others).collect()
    }

    /// Whether the commands for the selection have anything to work on.
    pub fn can_act_on_selected(&self) -> bool {
        // Discs, which have no file of their own, come before all files. So the last one tells.
        let last = self.selection.items().last().copied();
        last.is_some_and(|i| self.source.path(i).is_some()) || !self.checked_elsewhere().is_empty()
    }

    /// Somebody may not think of all of the checked files, so it says how many there are, and in how many folders (the owner said yes to all of them, 2026-12-30). One
    /// that isn't in sight is named with its folder.
    pub(super) fn ask_about_checked(&mut self, files: Vec<Placed>) {
        let files: Vec<PathBuf> = files.into_iter().map(|(_, path)| path).collect();
        let mut name = how_many(&files, true);
        if let ([_], Some(folder)) = (&files[..], files[0].parent()) {
            let folder = crate::fs_tree::display_name(folder);
            name += &format!(" in “{}”", crate::browse_picks::short(&folder));
        }
        self.forget_delete_question();
        let many = files.len() > 1;
        let asked = self.about_to_trash(&files, None);
        self.selection.to_trash = Some((files, asked.clone()));
        let question = contract::CoreEffect::ShowDeleteConfirm {
            name,
            many,
            to_trash: true,
            no_trash: false,
        };
        self.ask_once_known(asked, Then::Ask(question));
    }

    /// The question comes up when somebody has looked which files these are, which takes a moment, or longer on a slow drive. Without that, another program could put
    /// something else in their place meanwhile, and the Yes would be about that.
    pub(super) fn ask_once_known(&mut self, asked: Asked, then: Then) {
        self.selection.question = Some(crate::selection::Question {
            asked,
            then,
            looked: 0,
            since: self.now,
            told: self.now,
        });
        self.tick_delete_question();
    }

    pub(super) fn tick_delete_question(&mut self) {
        const TOO_LONG: Duration = Duration::from_secs(10);
        /// After that somebody wonders whether their key did anything.
        const A_WHILE: Duration = Duration::from_secs(1);
        let Some(q) = &mut self.selection.question else {
            return;
        };
        let known = q.asked.is_known();
        // Thousands of files on a share take a while. It's only too long when nothing moves any more.
        let looked = q.asked.looked_at();
        if looked != q.looked {
            (q.looked, q.since) = (looked, self.now);
        }
        if !known && self.now.saturating_duration_since(q.since) < TOO_LONG {
            if self.now.saturating_duration_since(q.told) >= A_WHILE {
                q.told = self.now;
                let (looked, of) = (looked, q.asked.how_many());
                let number = crate::words::number;
                self.show_toast(&format!("Checking {} of {}…", number(looked), number(of)));
            }
            return;
        }
        let Some(q) = self.selection.question.take() else {
            return;
        };
        if !known {
            self.forget_delete_question();
            return self.show_toast("That drive isn't answering. Nothing was deleted.");
        }
        if let Then::Trash { files, for_rows } = q.then {
            self.selection.for_rows = for_rows;
            return self.trash_known(files, q.asked);
        }
        if self.dialog_open || self.quitting() {
            return self.forget_delete_question(); // something else came first
        }
        match q.then {
            Then::Ask(question) => {
                let Some(question) = self.only_with_a_bin(question, &q.asked) else {
                    // The honest question comes at once: they'd be gone for good.
                    let _ = self.answer_browse_trash(true) || self.answer_trash_checked(true);
                    return;
                };
                self.dialog_open = true;
                self.effects.push(question);
            }
            Then::AskAboutPhoto(path) => {
                let was = q.asked.was(&path);
                if was.in_library {
                    return self.show_toast(crate::delete::IN_PHOTO_LIBRARY);
                }
                self.ask_about_photo(path, was.seen, was.movie, false);
            }
            Then::Trash { .. } => {}
        }
    }

    /// Before several are asked about: what they are, and on Windows which of them have a Recycle Bin. `first`: somebody has looked at them already.
    pub(super) fn about_to_trash(&self, files: &[PathBuf], first: Option<Asked>) -> Asked {
        let exact = first.as_ref().map(Asked::is_exact);
        let asked = match cfg!(any(windows, test)) {
            true => Asked::about_bins(files.to_vec(), first, self.listed()),
            false => first.unwrap_or_else(|| Asked::about(files.to_vec(), false, self.listed())),
        };
        asked.exactly(exact.unwrap_or_else(|| files.iter().all(|f| self.is_meant_alone(f))))
    }

    /// "Move 3 photos to the Recycle Bin? Undo brings them back" is only true for those whose drive has one (Armin, 2026-12-31: a share has none). The others are asked
    /// about after that. `None`: none of them has one.
    fn only_with_a_bin(
        &self,
        question: contract::CoreEffect,
        asked: &Asked,
    ) -> Option<contract::CoreEffect> {
        let here = self.browse.to_trash.as_ref();
        let here = here.map(|(files, folders, _)| (files, folders.is_empty(), false));
        let elsewhere = self.selection.to_trash.as_ref().map(|t| (&t.0, true, true));
        let Some((files, true, folders)) = here.or(elsewhere) else {
            return Some(question);
        };
        let contract::CoreEffect::ShowDeleteConfirm { to_trash: true, .. } = question else {
            return Some(question);
        };
        let bin: Vec<PathBuf> = files
            .iter()
            .filter(|f| !asked.was(f).no_bin)
            .cloned()
            .collect();
        if bin.len() == files.len() {
            return Some(question);
        }
        (!bin.is_empty()).then(|| contract::CoreEffect::ShowDeleteConfirm {
            name: how_many(&bin, folders),
            many: bin.len() > 1,
            to_trash: true,
            no_trash: false,
        })
    }

    /// The answer to that. Returns false when the question was another one.
    pub(super) fn answer_trash_checked(&mut self, yes: bool) -> bool {
        let Some((files, asked)) = self.selection.to_trash.take() else {
            return false;
        };
        if yes {
            self.selection.for_rows = false;
            // Where they are in the deck may have changed meanwhile.
            self.trash_these(self.placed(files), Some(asked));
        }
        true
    }

    /// These files go to the Trash (task #360): the ones somebody has picked in Browse, whether the viewer has them or not.
    /// Whoever calls this has asked, if there was anything to ask.
    pub fn trash_files(&mut self, files: Vec<PathBuf>) {
        self.trash_all(files, Vec::new());
    }

    /// The same with whole folders. Those go there as they are, or not at all: nobody is offered to delete one for good.
    pub fn trash_all(&mut self, files: Vec<PathBuf>, folders: Vec<PathBuf>) {
        self.trash_asked(files, folders, None);
    }

    /// `asked`: what they were when somebody said yes to it.
    pub(super) fn trash_asked(
        &mut self,
        mut files: Vec<PathBuf>,
        mut folders: Vec<PathBuf>,
        asked: Option<Asked>,
    ) {
        outermost(&mut files, &mut folders);
        self.selection.for_rows = true;
        self.flush_pending_delete();
        if folders.is_empty() {
            return self.trash_these(self.placed(files), asked);
        }
        if self.folders_may_go(&folders) {
            let files = self.placed(files);
            self.start_batch(What::Trash, None, files, folders, asked);
        }
    }

    /// Before folders are moved or deleted: whether they all can be, and nothing else is going on that has their paths. Says why not.
    fn folders_may_go(&mut self, folders: &[PathBuf]) -> bool {
        let mut why = folders.iter().find_map(|f| self.folder_stays(f));
        if why.is_none() && (self.batch_running() || self.quick_sort_queue().busy()) {
            why = Some("Still working on the last command".into());
        }
        if let Some(why) = &why {
            self.show_toast(why);
            return false;
        }
        folders.iter().for_each(|f| self.let_go_of(f));
        true
    }

    /// These files are moved or copied to a folder.
    pub fn sort_files(&mut self, files: Vec<PathBuf>, folder: PathBuf, mode: SortMode) {
        self.sort_all(files, Vec::new(), folder, mode);
    }

    /// The same with whole folders.
    pub fn sort_all(
        &mut self,
        mut files: Vec<PathBuf>,
        mut folders: Vec<PathBuf>,
        folder: PathBuf,
        mode: SortMode,
    ) {
        outermost(&mut files, &mut folders);
        if mode == SortMode::Move && !folders.is_empty() && !self.folders_may_go(&folders) {
            return;
        }
        self.selection.for_rows = true;
        self.flush_pending_delete();
        let to = crate::fs_tree::display_name(&folder);
        let files = self.placed(files);
        let shown = true;
        self.start_batch(
            What::File { to, mode, shown },
            Some(folder),
            files,
            folders,
            None,
        );
    }

    /// Files with their places in the deck, those first. Each once, and none from inside a photo library.
    pub(super) fn placed(&self, files: Vec<PathBuf>) -> Vec<Placed> {
        let mut wanted: HashSet<PathBuf> = HashSet::with_capacity(files.len());
        let mut order = files;
        order.retain(|p| {
            blaze_source::photo_library_of(p).is_none() && wanted.insert(p.to_path_buf())
        });
        let here = (0..self.source.len()).filter_map(|i| {
            let path = wanted.take(self.source.path(i)?)?;
            Some((Some(i), path))
        });
        let mut placed: Vec<Placed> = here.collect();
        order.retain(|p| wanted.contains(p));
        placed.extend(order.into_iter().map(|p| (None, p)));
        placed
    }

    /// Windows says beforehand which drives delete for good instead. That's asked on a thread, as one that has stopped answering would keep the window waiting, and
    /// nothing leaves or moves until the answer is there.
    pub(super) fn trash_these(&mut self, files: Vec<Placed>, asked: Option<Asked>) {
        if cfg!(not(any(windows, test))) || files.is_empty() {
            return self.start_batch(What::Trash, None, files, Vec::new(), asked);
        }
        let files: Vec<PathBuf> = files.into_iter().map(|(_, path)| path).collect();
        let asked = self.about_to_trash(&files, asked);
        let for_rows = self.selection.for_rows;
        self.ask_once_known(asked, Then::Trash { files, for_rows });
    }

    /// Now somebody knows which of them have a Recycle Bin. The others are asked about first, as `Del` does for one photo.
    fn trash_known(&mut self, files: Vec<PathBuf>, asked: Asked) {
        // Where they are in the deck may have changed meanwhile.
        let files = self.placed(files);
        let (nobin, bin): (Vec<Placed>, Vec<Placed>) = files
            .into_iter()
            .partition(|(_, path)| asked.was(path).no_bin);
        if nobin.is_empty() || self.dialog_open || self.quitting() {
            let all = bin.into_iter().chain(nobin).collect();
            return self.start_batch(What::Trash, None, all, Vec::new(), Some(asked));
        }
        let photos = nobin.iter().all(|(_, path)| is_picture(path));
        let refused: Vec<PathBuf> = nobin.into_iter().map(|(_, path)| path).collect();
        let (many, name) = match &refused[..] {
            [one] => {
                let movie = asked.was(one).movie.filter(|_| !asked.is_exact());
                (false, refused_name(one, movie.as_ref().map(|m| &*m.0)))
            }
            all => (true, count(all.len(), photos)),
        };
        self.forget_delete_question();
        self.selection.asked = Some(asked.clone());
        self.selection.refused = refused;
        self.selection.recycle_after = bin.into_iter().map(|(_, path)| path).collect();
        let question = contract::CoreEffect::ShowDeleteConfirm {
            name,
            many,
            to_trash: false,
            no_trash: true,
        };
        self.ask_once_known(asked, Then::Ask(question));
    }

    /// Whether exactly this file is meant, and nothing that belongs to it: somebody sees all of them beside it. Checked files can be in several folders, and
    /// the list may show another one.
    fn is_meant_alone(&self, path: &Path) -> bool {
        match self.selection.for_rows {
            true => self.sees_all_files(),
            false => self.sees_all_beside(path),
        }
    }

    /// Every checked file goes to the folder of Quick Sort slot `index` (from 0).
    pub fn sort_selected(&mut self, index: u8) {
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
        self.selection.for_rows = false;
        let (to, mode) = slot;
        self.flush_pending_delete();
        let files = self.checked_files();
        let shown = false;
        self.start_batch(
            What::File { to, mode, shown },
            Some(folder),
            files,
            Vec::new(),
            None,
        );
    }

    /// `asked` = what they were when somebody was asked about them. For good always.
    fn start_batch(
        &mut self,
        what: What,
        folder: Option<PathBuf>,
        mut files: Vec<Placed>,
        mut folders: Vec<PathBuf>,
        asked: Option<Asked>,
    ) {
        if files.is_empty() && folders.is_empty() {
            if !self.selection.is_empty() || self.browse_view().focus.is_some() {
                self.show_toast("Only files can be moved or deleted");
            }
            return;
        }
        // An archive whose card is on screen from memory may be another file by now (`archive_look`): nothing takes it until a worker has asked.
        if files
            .iter()
            .any(|(_, path)| self.card_is_unconfirmed_for(path))
        {
            return;
        }
        let copies = |what: &What| {
            let copy = SortMode::Copy;
            matches!(what, What::File { mode, .. } if *mode == copy)
        };
        let twins = self.selection.twins && copies(&what);
        if let (Some(folder), What::File { to, .. }, false) = (&folder, &what, twins) {
            files.retain(|(_, path)| path.parent() != Some(folder));
            folders.retain(|path| path.parent() != Some(folder));
            if files.is_empty() && folders.is_empty() {
                self.show_toast(&format!("Already in “{to}”"));
                return;
            }
        }
        if self.undoing() || self.renaming() {
            // The photos that are on their way back would lose their places, and a file that gets another name would be moved
            // by the old one: most disks take that for the same, if only the letters are others, but the viewer doesn't.
            self.show_toast("Still working on the last command");
            return;
        }
        // A Live Photo's movie goes along with its photo. If both are selected, the photo is filed first and takes it along, so that they
        // keep one name. In the Trash each has its own place, so there the movie goes first.
        let last = matches!(what, What::File { .. });
        // The same with a caption or data of the same name: filed first, it would be found once more beside its photo.
        files.sort_by_key(|(_, path)| {
            let turn = crate::quick_sort::turn(path);
            if last {
                turn
            } else {
                2 - turn
            }
        });
        let leaves = !matches!(
            &what,
            What::File {
                mode: SortMode::Copy,
                ..
            }
        );
        let playing = self.video.as_ref().map(|v| v.item());
        let held = playing.filter(|i| leaves && files.iter().any(|(at, _)| *at == Some(*i)));
        if let Some(item) = held {
            self.drop_prepared_live();
            if self.video.as_ref().is_some_and(|v| v.is_live_photo()) {
                self.end_live_session(item);
            } else {
                self.stop_video();
            }
        }
        let photos = folders.is_empty() && files.iter().all(|(_, path)| is_picture(path));
        let id = self.next_batch();
        self.open_batch(id, what.clone(), files.len() + folders.len(), photos);
        let checked = files.iter().map(|(_, path)| path);
        let checked = checked.filter(|p| self.is_checked(p)).cloned().collect();
        let on_screen = self.playlist.current().and_then(|i| self.source.path(i));
        let on_screen = on_screen.filter(|p| files.iter().any(|f| f.1 == *p));
        // As it was when the command was given: the list can show something else by now.
        let given = asked.as_ref().map(Asked::is_exact).or(self.selection.exact);
        let alone = |path: &Path| given.unwrap_or_else(|| self.is_meant_alone(path));
        let (alone, others): (HashSet<&Path>, HashSet<&Path>) =
            (files.iter().map(|f| f.1.as_path())).partition(|path| alone(path));
        let on_screen = on_screen.map(Path::to_path_buf);
        let show = match self.selection.for_rows {
            true => Show::OnScreen(on_screen.clone()),
            false => Show::First,
        };
        if let Some(b) = self.selection.batches.last_mut() {
            b.show = show;
            b.checked = checked;
            b.exactly = others.is_empty();
            // Nothing else starts while paths change that it would go by.
            b.names |= leaves && !folders.is_empty();
            if leaves {
                b.taken = files.iter().filter_map(|&(i, _)| i).collect();
            }
        }
        let chosen: Vec<&Path> = files.iter().map(|f| f.1.as_path()).collect();
        let copied = self.selection.along.clone();
        let along = |exactly: bool| match &copied {
            Some(along) => along.clone(),
            None => self.along(exactly, &chosen),
        };
        let exactly = (!alone.is_empty()).then(|| along(true));
        let with_theirs = (!others.is_empty()).then(|| along(false));
        for (index, path) in &files {
            let (index, path) = (*index, path.clone());
            let alone = alone.contains(path.as_path());
            let along = if alone { &exactly } else { &with_theirs };
            let work = match (&what, &folder) {
                (What::File { to, mode, .. }, Some(folder)) => SortWork::File(SortJob {
                    along: along.clone().unwrap_or_default(),
                    index,
                    src: path,
                    dest_dir: folder.clone(),
                    mode: *mode,
                    makes_folder: !self.selection.for_rows,
                    name: None,
                    slot_label: to.clone(),
                    seen: None,
                    asked: asked.clone(),
                    batch: Some(id),
                    undo_place: 0,
                }),
                _ => SortWork::Trash(TrashJob {
                    index,
                    permanent: what == What::Delete,
                    held: held.is_some() && held == index,
                    seen: None,
                    movie: None,
                    alone,
                    asked: asked.clone(),
                    path,
                    batch: id,
                }),
            };
            self.submit_for(id, work);
        }
        for from in folders {
            let work = match (&what, &folder) {
                (What::File { mode, .. }, Some(folder)) => {
                    let to = folder.join(from.file_name().unwrap_or_default());
                    match mode {
                        SortMode::Move => FolderWork::Move { from, to },
                        SortMode::Copy => FolderWork::Copy { from, to },
                    }
                }
                _ => FolderWork::Trash { at: from },
            };
            let mut job = FolderJob::new(work, id);
            job.asked = asked.clone();
            self.submit_for(id, SortWork::Folder(job));
        }
        // Those that stay where they are stay checked, too: somebody may want them for something else as well (the owner, 2026-12-30).
        let going = files.iter().filter(|_| leaves);
        // Those the viewer doesn't have may be checked in their folders.
        for path in going.clone().filter(|f| f.0.is_none()).map(|f| &f.1) {
            self.check_file(path, false);
        }
        let source = self.source.clone();
        let here = going.filter_map(|f| f.0);
        self.selection
            .set(here.map(|i| (i, item_id(source.as_ref(), i))), false);
        if self.selection.is_empty() {
            self.selection.only = false;
        }
        if leaves {
            if self.scanning {
                // The viewer may be about to find them, further down in its folder.
                let outside = files.iter().filter(|f| f.0.is_none());
                self.deleted.extend(outside.map(|f| f.1.clone()));
            }
            let here: HashSet<usize> = files.into_iter().filter_map(|f| f.0).collect();
            if !here.is_empty() {
                self.stop_playback();
                self.take_out(here);
                let now = self.path_on_screen();
                let batch = self.selection.batches.iter_mut().find(|b| b.id == id);
                if let (Some(b), Some(was)) = (batch, on_screen) {
                    b.left_screen = Some((was, now));
                }
            }
        }
        self.selection_changed();
        self.batch_ended(id); // when nothing could be handed over
    }

    fn path_on_screen(&self) -> Option<PathBuf> {
        let here = self.playlist.current().and_then(|i| self.source.path(i));
        here.map(Path::to_path_buf)
    }

    /// Whether a file on disk is checked, be it in the viewer or in a folder that this isn't in.
    pub(super) fn is_checked(&self, path: &Path) -> bool {
        let folder = path.parent();
        folder.is_some_and(|f| self.selection.knows(f, &path_id(path)))
    }

    /// Check a file that the viewer doesn't have, or take its check away.
    pub(super) fn check_file(&mut self, path: &Path, on: bool) {
        if let Some(folder) = path.parent() {
            let id = std::iter::once(path_id(path));
            self.selection.set_elsewhere(folder, id, on);
        }
    }

    pub(super) fn next_batch(&mut self) -> u64 {
        self.selection.next_batch += 1;
        self.selection.next_batch
    }

    pub(super) fn open_batch(&mut self, id: u64, what: What, total: usize, photos: bool) {
        self.selection.batches.push(Batch {
            rows: Default::default(),
            along: Vec::new(),
            id,
            show: Show::First,
            names: matches!(what, What::Rename | What::NewFolder),
            photo: false,
            purged: None,
            what,
            total,
            left: total,
            photos,
            taken: Vec::new(),
            left_screen: None,
            undo: Vec::new(),
            later: Vec::new(),
            again: false,
            withdrawn: Vec::new(),
            one: false,
            touched: Vec::new(),
            returned: Vec::new(),
            gone: Vec::new(),
            renamed: Vec::new(),
            folders: Vec::new(),
            made: None,
            renames: None,
            trouble: false,
            folders_gone: Vec::new(),
            folders_there: Vec::new(),
            says: None,
            arrived: Vec::new(),
            checked: HashSet::new(),
            failed: Vec::new(),
            refused: Vec::new(),
            movies_left: 0,
            copies_gone: 0,
            for_good: 0,
            copies_left: 0,
            companions_left: 0,
            kept: Vec::new(),
            undo_place: self.undo_stack.reserve(),
            exactly: false,
            from_trash: false,
            elsewhere: false,
            since: self.now,
            said: None,
            stopping: false,
        });
    }

    pub(super) fn submit_for(&mut self, id: u64, work: SortWork) {
        if !self.quick_sort_queue().submit(work) {
            // The worker is gone, which only a crash of its thread can do.
            if let Some(b) = self.selection.batches.iter_mut().find(|b| b.id == id) {
                b.left -= 1;
            }
        }
    }

    /// Take these photos out of the deck. The one on screen stays there if it isn't one of them.
    pub(super) fn take_out(&mut self, gone: HashSet<usize>) {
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

    /// Whether a file is getting another name right now, or its old one back.
    pub(super) fn renaming(&self) -> bool {
        self.selection.batches.iter().any(|b| b.names)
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
            SortDone::Folder(job, _) => Some(job.batch),
            SortDone::Turned(..) => None,
            SortDone::Purged(job, ..) => Some(job.batch),
        };
        let Some(id) = id else {
            return Some(done);
        };
        // What came back isn't thrown away any more.
        let out = match &done {
            SortDone::Restored { out, .. } => out.clone(),
            SortDone::Folder(job, Ok(_)) => match &job.work {
                FolderWork::Restore { handle, .. } => vec![handle.key()],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        out.iter().for_each(|key| self.trashed.forget(key));
        let b = self.selection.batches.iter_mut().find(|b| b.id == id)?;
        // Only what somebody has asked for by name goes on the list, and not what Blaze tidies up.
        let discard = match &done {
            _ if b.what != What::Trash => None,
            SortDone::Trashed(job, Ok(trashed)) => {
                let key = trashed.handle.as_ref().map(|h| h.key());
                Some((job.path.clone(), trashed.noted.clone(), key))
            }
            SortDone::Folder(job, Ok(done)) => match &job.work {
                FolderWork::Trash { at } => {
                    let key = done.handle.as_ref().map(|h| h.key());
                    let noted = done.noted.clone().map(|n| *n);
                    Some((at.clone(), noted.into_iter().collect(), key))
                }
                _ => None,
            },
            _ => None,
        };
        b.left = b.left.saturating_sub(1);
        b.elsewhere |= !current;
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
            SortDone::Folder(job, _) => b.touches(&job.work.path()),
            SortDone::Filed(_, Err(_)) | SortDone::Turned(..) | SortDone::Purged(..) => {}
        }
        let name = |p: &Path| crate::engine::file_name_of(&p.to_string_lossy());
        match done {
            SortDone::Turned(..) => {}
            SortDone::Purged(job, result, gone) => {
                let went = (job.what.number, gone, result);
                b.purged.get_or_insert_default().push(went);
            }
            SortDone::Filed(job, Ok(outcome)) if outcome.along => {
                if job.mode == SortMode::Move {
                    if let Some(at) = job.index {
                        b.rows.insert(job.src.clone(), at);
                    }
                    b.gone.push(job.src);
                }
            }
            SortDone::Filed(job, Ok(outcome)) => {
                b.companions_left += outcome.sidecar_failures;
                // Copied, but the original couldn't be removed: it's still here, and so is the copy.
                if job.mode == SortMode::Move && outcome.mode == SortMode::Copy {
                    let why = crate::batch::ORIGINAL_STAYS.to_string();
                    b.failed.push(((job.index, job.src.clone()), why));
                } else if job.name.is_some() {
                    b.renamed.push((job.src.clone(), outcome.dest.clone()));
                    b.along.extend(outcome.sidecars.iter().cloned());
                } else if job.mode == SortMode::Move {
                    b.gone.push(job.src.clone());
                    b.along.extend(outcome.sidecars.iter().cloned());
                }
                b.arrived.push(outcome.dest.clone());
                b.undo.push(UndoAction::Sorted {
                    index: job.index,
                    name: name(&job.src),
                    from: job.src,
                    to: outcome.dest,
                    sidecars: outcome.sidecars,
                    files: outcome.files,
                    mode: outcome.mode,
                    checked: false,
                });
            }
            SortDone::Filed(job, Err(e)) => b.failed.push(((job.index, job.src), e)),
            SortDone::Folder(job, Ok(done)) => b.folder_done(job.work, done),
            SortDone::Folder(job, Err(e)) => b.folder_failed(job, e),
            SortDone::Trashed(job, Ok(trashed)) => {
                let song = job.path.to_str().is_some_and(crate::karaoke::is_song);
                match trashed.movie_stayed {
                    true if song => b.companions_left += 1, // its karaoke graphics
                    stayed => b.movies_left += usize::from(stayed),
                }
                b.for_good += usize::from(trashed.for_good);
                b.gone.push(job.path.clone());
                if let Some(handle) = trashed.handle {
                    b.undo.push(UndoAction::Deletion {
                        index: job.index,
                        name: name(&job.path),
                        path: job.path,
                        handle,
                        movie: trashed.movie,
                        checked: false,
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
                stayed,
                came,
                again,
                ..
            } => match result {
                // A copy went away again. The photo never left.
                Ok(_) if mode == SortMode::Copy => {
                    b.copies_gone += 1;
                    b.kept.push((index, from));
                    b.withdrawn.push(to);
                }
                // It never left its folder: that was a Rename.
                Ok(SortMode::Move) if from.parent() == to.parent() => {
                    b.renamed.push((to, from));
                    b.along
                        .extend(came.into_iter().map(|(was, now)| (now, was)));
                }
                Ok(how) => {
                    if how == mode {
                        b.withdrawn.push(to);
                    }
                    b.copies_left += usize::from(how != mode);
                    b.companions_left += stayed;
                    b.along.extend(came);
                    b.returned.push((index, from));
                }
                Err(e) => {
                    let file = (index, from);
                    let why = match (&e, mode) {
                        (UndoError::Changed | UndoError::OnlyOne, SortMode::Copy) => {
                            crate::batch::COPY_KEPT.to_string()
                        }
                        (UndoError::Failed(why), SortMode::Copy) if again.is_some() => {
                            eprintln!("undo: a copy stays: {}", crate::console::reason(why));
                            crate::batch::COPY_STAYS.to_string()
                        }
                        _ => format!("{e:?}"),
                    };
                    b.failed.push((file, why));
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
                    b.returned.push((index, path));
                }
                Err(e) => {
                    b.failed.push(((index, path), e));
                    b.later.extend(again.filter(|_| !b.again).map(|a| *a));
                }
            },
        }
        if let Some((path, noted, key)) = discard {
            self.note_discard(&path, noted, key);
        }
        self.batch_ended(id);
        None
    }

    /// Close the books on a batch, once its last file is done.
    pub(super) fn batch_ended(&mut self, id: u64) {
        let batches = &mut self.selection.batches;
        let Some(at) = batches.iter().position(|b| b.id == id && b.left == 0) else {
            return;
        };
        let mut b = batches.remove(at);
        for ((_, path), why) in b
            .failed
            .iter()
            .filter(|(_, why)| !crate::batch::is_stop(why))
        {
            let (file, why) = (crate::console::file(path), crate::console::reason(why));
            // "Renaming failed: a .png file: …", without the dots of what goes on, which a Windows console can't write, either.
            let doing = b.working();
            let doing = doing.trim_end_matches(['…', '.']);
            eprintln!("{doing} failed: {file}: {why}");
        }
        if let Some(purged) = b.purged.take() {
            return self.trashed_went(b.undo_place, purged);
        }
        if b.photo {
            return self.photo_went(b);
        }
        for folder in &b.folders_gone {
            let checked = self.checked_below(folder);
            b.checked.extend(checked);
        }
        let undoing = b.what == What::Undo;
        // What went along can have a place in the viewer, too, which the command wasn't about: a Live Photo's film that somebody had opened by itself.
        let moved = !undoing && b.renamed.is_empty() && !b.gone.is_empty();
        let along_gone: Vec<PathBuf> = match moved {
            true => b.along.iter().map(|(was, _)| was.clone()).collect(),
            false => Vec::new(),
        };
        let (problem, failed) = (b.problem(), b.failed.len()); // before it's taken apart
        let renames = b.renames.take();
        let mut undo = (!b.undo.is_empty()).then(|| UndoAction::Batch {
            title: b.title(),
            photos: b.photos,
            checked: b.checked.clone(),
            show: b.show.clone(),
            rows: std::mem::take(&mut b.rows),
            entries: std::mem::take(&mut b.undo),
        });
        let trashed = undo.is_some();
        undo = undo.or(renames).or_else(|| b.take_later());
        if let Some(undo) = undo.as_mut().filter(|_| b.elsewhere) {
            undo.leave_deck();
        }
        // What was done before is about files that are somewhere else now. But not the undo of this very rename.
        let folders = crate::folder_work::Moved::together(&b.folders);
        if let Some(all) = &folders {
            self.undo_stack.iter_mut().for_each(|a| a.follow(all));
        }
        self.undo_stack.settle(b.undo_place, undo);
        if undoing {
            self.browse.ours = None; // it may be there again
        }
        let moved = b.folders.iter().map(|m| &m.from);
        let gone = (b.gone.iter().chain(&b.folders_gone)).chain(&b.withdrawn);
        let gone: Vec<PathBuf> = gone.chain(moved).cloned().collect();
        self.ours_went(&gone);
        self.browse_hears_of(&b.touched);
        // After an undo the ones that came back are in the deck again. Otherwise it's the ones
        // that never left their folder.
        let back = match undoing {
            true => {
                let mut back = std::mem::take(&mut b.returned);
                // Those that had gone along with another one of the command had places of their own, and have them again.
                // Only those that came back now: another file can have the name of one that stayed.
                let here: HashSet<&PathBuf> = back.iter().map(|b| &b.1).collect();
                let came = b.along.iter().map(|(was, _)| was);
                let along: Vec<Placed> = came
                    .filter(|p| !here.contains(p))
                    .filter_map(|p| Some((Some(*b.rows.get(p)?), p.clone())))
                    .collect();
                back.extend(along);
                back
            }
            false => b.stayed(),
        };
        let came_back = b.from_trash && (!back.is_empty() || !b.folders_there.is_empty());
        if came_back || b.what == What::Trash && trashed {
            self.trash_sounds(came_back);
        }
        if let Some(all) = &folders {
            self.folder_was_renamed(all);
            let both = all.pairs().flat_map(|(from, to)| [from, to]);
            let both: Vec<PathBuf> = both.map(Path::to_path_buf).collect();
            self.browse_hears_of(&both);
        }
        for folder in &b.folders_gone {
            self.folder_is_gone(folder);
        }
        for folder in &b.folders_there {
            self.folder_is_there(folder, &b.checked);
        }
        if let Some(folder) = &b.made {
            self.browse_folder_made(folder);
        }
        let renames = !b.renamed.is_empty();
        let with_theirs = b.renamed.iter().chain(b.along.iter().filter(|_| renames));
        self.files_were_renamed(&with_theirs.cloned().collect::<Vec<_>>());
        self.rename_window_looks_again();
        // The folder that's open now may be the one they had been sorted into, or have that below it.
        self.take_out_paths(&b.withdrawn);
        let kept = std::mem::take(&mut b.kept);
        // The viewer has a place for these. It never had the others, or it's been somewhere else since.
        let here = |(at, _): &Placed| at.is_some() && !b.elsewhere;
        let (back, others): (Vec<Placed>, Vec<Placed>) = back.into_iter().partition(here);
        let (kept, kept_elsewhere): (Vec<Placed>, Vec<Placed>) = kept.into_iter().partition(here);
        // The viewer may have come to their folder since, and read it before they were gone.
        self.take_out_paths(&b.gone);
        self.take_out_paths(&along_gone);
        let archive = self.archive_on_disk().map(Path::to_path_buf);
        if archive.as_ref().is_some_and(|a| b.gone.contains(a)) {
            self.browse.lost_archive = archive;
        } else if (back.iter().chain(&others))
            .any(|f| self.browse.lost_archive.as_ref() == Some(&f.1))
        {
            self.browse.lost_archive = None;
        }
        if !b.elsewhere && matches!(b.what, What::File { shown: false, .. }) {
            b.arrived.clear();
        }
        // One file that's back in a folder nobody is looking at: which one, and where.
        let mut one = None;
        if let ([(_, file)], true) = (&back[..], b.one) {
            let name = crate::engine::file_name_of(&file.to_string_lossy());
            one = Some(format!("Restored {name}"));
        }
        if let ([(_, file)], [], true) = (&others[..], &back[..], undoing) {
            one = Some(format!("Restored {}", crate::undo::back_in(file)));
        }
        // One of three isn't all of it: then the message with the others counts.
        if let ([(_, new)], true) = (&b.renamed[..], b.total <= 1) {
            let name = crate::engine::file_name_of(&new.to_string_lossy());
            one = Some(format!("Renamed to {name}"));
        }
        let others: Vec<PathBuf> = others.into_iter().map(|(_, path)| path).collect();
        for path in &others {
            self.deleted.remove(path);
        }
        let kept_elsewhere = kept_elsewhere.iter().map(|(_, path)| path);
        let checked = others.iter().chain(kept_elsewhere);
        let checked: Vec<_> = checked.filter(|p| b.checked.contains(*p)).collect();
        checked.iter().for_each(|p| self.check_file(p, true));
        let renamed = b.renamed.iter().map(|(_, new)| new);
        let news = others.iter().chain(&b.arrived).chain(renamed);
        let news: Vec<PathBuf> = news.cloned().collect();
        if !news.is_empty() {
            self.files_came_back(&news);
        }
        if !checked.is_empty() {
            self.selection_looks_again();
            self.selection_changed();
        }
        // Another program may have taken one away meanwhile. A drive that doesn't answer has them all, as far as anybody knows.
        let there = back.first().map(|(_, p)| p.clone()).and_then(|first| {
            let back = back.clone();
            let there = move |_: &Path| back.into_iter().filter(|(_, p)| p.is_file()).collect();
            self.ask_within::<Vec<Placed>>(&first, there)
        });
        let back = there.unwrap_or(back);
        if !back.is_empty() || !kept.is_empty() {
            // Those that were checked are again. A command from Browse may have been about others.
            let paths = back.iter().chain(&kept).map(|(_, p)| p);
            let ids: Vec<_> = paths.filter(|p| b.checked.contains(*p)).collect();
            self.selection.expect(ids.into_iter().map(|p| path_id(p)));
            if !back.is_empty() && (undoing || !b.taken.is_empty()) {
                let back: Vec<(usize, PathBuf)> = back
                    .into_iter()
                    .filter_map(|(at, p)| Some((at?, p)))
                    .collect();
                let first = || back.iter().min().map(|(_, p)| p.clone());
                let show = match b.show.clone() {
                    Show::First => first(),
                    Show::OnScreen(photo) => photo.filter(|p| back.iter().any(|b| b.1 == *p)),
                };
                // It wasn't moved or deleted after all. Whoever hasn't gone on meanwhile is back at it: the next try would have been about the next photo (Fabio, 2026-12-31).
                let now = self.path_on_screen();
                let stayed = b.left_screen.take().filter(|(was, then)| {
                    !undoing && *then == now && back.iter().any(|b| b.1 == *was)
                });
                let show = show.filter(|_| undoing).or(stayed.map(|(was, _)| was));
                self.reinsert(back, show.as_deref());
            }
            self.selection_arrives();
            self.selection_changed();
        }
        if !b.refused.is_empty() && !b.elsewhere && !self.dialog_open && !self.quitting() {
            // As for one photo: offer the only thing that's left. It can come a while after the
            // command, so never on top of something else.
            let (many, name) = match &b.refused[..] {
                [one] => {
                    let movie = one.movie.as_ref().map(|m| &*m.0);
                    (false, refused_name(&one.path, movie))
                }
                all => (true, count(all.len(), b.photos)),
            };
            self.forget_delete_question();
            let refused = std::mem::take(&mut b.refused);
            self.selection.refused = refused.iter().map(|r| r.path.clone()).collect();
            let was = refused.into_iter().map(|r| {
                let (seen, movie) = (r.seen, r.movie);
                let was = Was {
                    seen,
                    movie,
                    ..Default::default()
                };
                (r.path, was)
            });
            self.selection.asked = Some(Asked::known(was).exactly(b.exactly));
            self.dialog_open = true;
            self.effects.push(contract::CoreEffect::ShowDeleteConfirm {
                name,
                many,
                to_trash: false,
                no_trash: true,
            });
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
        let problem = problem.or_else(|| b.says.clone().filter(|_| b.trouble));
        let problem = problem.map(|p| b.says.clone().unwrap_or(p));
        let one = one.or_else(|| b.says.clone());
        match problem {
            Some(problem) => self.file_failed(&problem),
            None => {
                let icon = match b.what {
                    What::Trash => ToastIcon::Recycle,
                    What::Delete => ToastIcon::Delete,
                    What::File { .. } => ToastIcon::Sorted,
                    What::Rename => ToastIcon::Renamed,
                    What::NewFolder => ToastIcon::NewFolder,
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
        let asked = self.selection.asked.take();
        if refused.is_empty() {
            return false;
        }
        if !confirmed {
            // They're in the deck, and still selected. A No to these is a No to the whole command, and whoever has said Yes to a question before this one hears that.
            if !recycle.is_empty() {
                self.show_toast("Nothing was deleted");
            }
            return true;
        }
        if !recycle.is_empty() {
            // Asked before anything left: the others go to the Trash now, with the question's.
            self.recycle_after_answer(recycle, asked.clone());
        }
        // Those, wherever they are in the deck by now. An edited one isn't what the question was about, and nor is another one in its place: the worker
        // looks at each of them right before.
        let mut files = refused;
        files.sort();
        let files = self.placed(files);
        self.start_batch(What::Delete, None, files, Vec::new(), asked);
        true
    }

    /// The files the Trash can take, from a question asked before anything left, wherever they are
    /// in the deck by now.
    fn recycle_after_answer(&mut self, paths: Vec<PathBuf>, asked: Option<Asked>) {
        let files = self.placed(paths);
        if !files.is_empty() {
            self.start_batch(What::Trash, None, files, Vec::new(), asked);
        }
    }

    /// Undo a command for many files.
    /// `again`: it has failed once already.
    pub(super) fn undo_batch(
        &mut self,
        photos: bool,
        checked: HashSet<PathBuf>,
        show: Show,
        rows: std::collections::HashMap<PathBuf, usize>,
        entries: Vec<UndoAction>,
        again: bool,
    ) {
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
                ..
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
            UndoAction::Folder(FolderBack { work, expects }) => {
                let mut job = FolderJob::new(work, id);
                job.expects = Some(expects);
                Some(SortWork::Folder(job))
            }
            // Never in one.
            UndoAction::SaveRotation { .. }
            | UndoAction::Renames { .. }
            | UndoAction::Batch { .. }
            | UndoAction::Again(_)
            | UndoAction::Library { .. }
            | UndoAction::Deselected { .. }
            | UndoAction::LibraryDelete(_) => None,
        };
        let named = |e: &UndoAction| match e {
            UndoAction::Sorted { from, to, .. } => from.parent() == to.parent(),
            UndoAction::Folder(_) => true,
            _ => false,
        };
        let names = entries.iter().any(named);
        let deleted = |e: &UndoAction| {
            use crate::folder_work::FolderWork as F;
            matches!(
                e,
                UndoAction::Deletion { .. }
                    | UndoAction::Folder(FolderBack {
                        work: F::Restore { .. },
                        ..
                    })
            )
        };
        let from_trash = entries.iter().any(deleted);
        let work: Vec<_> = entries.into_iter().filter_map(work).collect();
        self.open_batch(id, What::Undo, work.len(), photos);
        if let Some(b) = self.selection.batches.last_mut() {
            b.names = names;
            b.from_trash = from_trash;
            b.show = show;
            b.again = again;
            b.checked = checked;
            b.rows = rows;
            b.one = again && one;
        }
        for work in work {
            self.submit_for(id, work);
        }
        self.batch_ended(id);
    }

    /// Say what's happening when it takes long enough to wonder, and how far it is every second from then on. Not while somebody is asked something, and
    /// quitting has a message of its own.
    pub(super) fn batch_takes_long(&mut self) {
        let now = self.now;
        if self.dialog_open || self.quitting() || self.one_file_takes_long() {
            return;
        }
        let due = |b: &&mut Batch| match b.said {
            None => now.saturating_duration_since(b.since) > SAY_AFTER,
            Some(said) => b.can_stop() && now >= said + Duration::from_secs(1),
        };
        // One after the other goes through the queue, so the first one is what it's at.
        let mut running = self.selection.batches.iter_mut();
        let first = running.find(|b| b.said.is_none() || b.can_stop());
        if let Some(b) = first.filter(due) {
            b.said = Some(now);
            let far = self
                .quick_sort_queue
                .as_ref()
                .and_then(|q| q.meter.how_far());
            let words = match b.can_stop() {
                true => b.how_far(far),
                false => b.working(),
            };
            self.show_toast(&words);
        }
    }

    /// Esc while files are moved, copied or deleted, once the message says that it stops them. What's done stays done and can be undone, and the others stay
    /// where they are. `true`: there was something to stop.
    pub(super) fn esc_stops_files(&mut self) -> bool {
        if self.quitting() {
            return false;
        }
        let running = self.selection.batches.iter();
        let ids: Vec<u64> = running
            .filter(|b| b.said.is_some() && b.can_stop())
            .map(|b| b.id)
            .collect();
        let mut any = !ids.is_empty();
        if let Some(queue) = &mut self.quick_sort_queue {
            let stop = |&id: &u64| queue.meter.stop(Command::Batch(id));
            ids.iter().for_each(stop);
            // Those that wait behind it, too. Or the next one began, and Esc once more, before its message, would quit.
            if queue.alone.iter().any(|one| one.said.is_some()) {
                any = true;
                for one in &mut queue.alone {
                    queue.meter.stop(one.command);
                    (one.stopping, one.said) = (true, Some(self.now));
                }
            }
        }
        for b in &mut self.selection.batches {
            if ids.contains(&b.id) {
                (b.stopping, b.said) = (true, Some(self.now));
            }
        }
        if any {
            self.show_toast("Stopping…");
        }
        any
    }
}

/// "3 photos in 2 folders", or the name of a single one. `folders`: say how many, if there are several.
fn how_many(files: &[PathBuf], folders: bool) -> String {
    let within: HashSet<&Path> = files.iter().filter_map(|f| f.parent()).collect();
    let photos = files.iter().all(|f| is_picture(f));
    match (files, within.len()) {
        ([one], _) => crate::engine::file_name_of(&one.to_string_lossy()),
        (all, n) if folders && n > 1 => format!(
            "{} in {} folders",
            count(all.len(), photos),
            crate::words::number(n)
        ),
        (all, _) => count(all.len(), photos),
    }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
pub(super) mod tests;

/// How the question names one file: "IMG_1.jpg", or "IMG_1.jpg + IMG_1.mov" for a Live Photo.
pub(super) fn refused_name(one: &Path, movie: Option<&Path>) -> String {
    let name = |p: &Path| crate::engine::file_name_of(&p.to_string_lossy());
    let movie = movie.map_or(String::new(), |m| format!(" + {}", name(m)));
    name(one) + &movie
}
