//! Renaming many files (task #369): the `AppCore` half. The dialog's plan is the desk's ([`crate::rename_desk`]), and the work is done by a thread of its
//! own ([`crate::rename_work`]). For everything else it's a command like any other: one at a time, one entry for Undo, and quitting waits for it.

use std::sync::mpsc::Receiver;

use super::*;
use crate::batch::What;
use crate::file_stamp::Asked;
use crate::folder_work::{outermost, Moved};
use crate::quick_sort::Along;
use crate::rename_batch::{Answer, Outcome, Question, Unit};
use crate::rename_desk::{Desk, Plan};
use crate::rename_list::Left;
use crate::rename_many::{Extras, Spot, Way};
use crate::rename_words as words;
use crate::rename_work::{Job, News, Renaming};

#[derive(Default)]
pub struct RenameMany {
    /// The host has the dialog. Without it several files can't be renamed at once.
    pub has_dialog: bool,
    /// And it's a window beside the viewer that holds nothing up: somebody looks at the files, or deletes one, while it's open (the owner,
    /// 2026-12-29). It goes when there's no [`AppCore::rename_view`] any more, without a `CloseDialog`.
    pub has_window: bool,
    /// The file on screen that somebody types another name for in the small dialog.
    naming: Option<(PathBuf, Asked)>,
    desk: Option<Desk>,
    /// The files and folders it's about, and what was asked last, for when something has happened to them.
    of: (Vec<PathBuf>, Vec<PathBuf>),
    /// What gets a new name with them ([`AppCore::along`] when the command was given).
    pub(super) along: Along,
    asked: Option<(Way, Extras)>,
    /// The last plan that the host was told about.
    seen: u64,
    work: Option<Work>,
    /// What an earlier Blaze didn't come to the end of.
    left: Option<Left>,
    /// There are older ones. They're looked at again after this one, which may be about the same files.
    older: Option<PathBuf>,
    lists: PathBuf,
    looking: Option<Receiver<(Option<Left>, bool)>>,
    looked: bool,
    /// Somebody is to be asked about `left` as soon as no other dialog is up.
    to_ask: bool,
    /// The question about a file that can't be renamed is open, and the thread waits for its answer.
    asks: bool,
}

struct Work {
    renaming: Renaming,
    batch: u64,
    all: usize,
    why: Why,
    /// When it began, and when somebody was last told how far it is.
    since: Instant,
    told: Option<Instant>,
    /// To try the Undo once more, if nothing came of it.
    units: Vec<Unit>,
    asked: Option<Asked>,
    made: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    Rename,
    Undo {
        /// It has failed once already.
        again: bool,
    },
}

/// What the dialog shows around its list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameView {
    /// Grows with every change.
    pub version: u64,
    pub title: String,
    pub place: String,
    pub rows: usize,
    pub marked: usize,
    /// The box that hides the others.
    pub only_marked: String,
    /// What's wrong with what was typed.
    pub trouble: String,
    /// What will happen, or that files are still being read.
    pub status: String,
    pub button: String,
    pub can_go: bool,
    /// The rows are about what was typed last, and nothing more is being read for them.
    pub settled: bool,
}

/// One row of it. A name with an added number is in three parts, so that the number can stand out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameRow {
    pub old: String,
    pub folders: Vec<String>,
    pub head: String,
    pub number: String,
    pub tail: String,
    /// One word, and the sentence for the tooltip and whoever can't see it.
    pub word: String,
    pub sentence: String,
    /// It keeps its name because of that.
    pub stays: bool,
    pub changes: bool,
    /// What Find has found in the old name, and where that is in the new one (head, number and tail as one text), to colour both alike.
    pub found: Vec<Spot>,
    pub placed: Vec<Spot>,
}

/// How the list is sorted. It only changes how somebody looks at it: the numbers go by the files as they were listed, and no name is another because of
/// a click on a heading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortRows {
    #[default]
    AsListed,
    Current,
    New,
    /// Those with a mark first, and the same ones together.
    Mark,
}

/// What somebody chooses after a renaming that was interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterCrash {
    PutBack,
    Finish,
    Leave,
}

impl RenameMany {
    /// Whether there's something to look at with the next tick.
    pub(super) fn busy(&self) -> bool {
        let desk = self.desk.as_ref().is_some_and(|d| {
            let (version, plan) = d.plan();
            version != self.seen || !d.is_settled(&plan) && plan.trouble.is_none()
        });
        desk || self.work.is_some() || self.looking.is_some()
    }
}

impl AppCore {
    /// The dialog for these files and folders. The host shows it as long as there's a [`rename_plan`](Self::rename_plan).
    pub fn rename_many(&mut self, files: Vec<PathBuf>, folders: Vec<PathBuf>) {
        let along = self.along(&files);
        self.rename_these(files, folders, along);
    }

    /// `along`: what else gets such a name with them. It's decided when the command is given, and stays.
    fn rename_these(&mut self, mut files: Vec<PathBuf>, mut folders: Vec<PathBuf>, along: Along) {
        outermost(&mut files, &mut folders);
        files.retain(|f| blaze_source::photo_library_of(f).is_none());
        let why = match folders.iter().find_map(|f| self.folder_stays(f)) {
            Some(why) => Some(why),
            None if self.batch_running() => Some("Still working on the last command".into()),
            None if files.is_empty() && folders.is_empty() => {
                Some("Nothing here can be renamed".into())
            }
            None => None,
        };
        if let Some(why) = why {
            return self.show_toast(&why);
        }
        let offset = std::sync::Arc::new(crate::dates::local_offset);
        let of = (files.clone(), folders.clone());
        // In its window there may be other files, and now it's about these.
        let last = self.rename_many.desk.as_ref().map(|d| d.plan().0);
        let desk = match last {
            Some(last) => Desk::again(files, folders, along.clone(), offset, last),
            None => Desk::open(
                files,
                folders,
                along.clone(),
                offset,
                std::sync::Arc::new(|| {}),
            ),
        };
        match desk {
            Ok(desk) => {
                self.rename_many.desk = Some(desk);
                (self.rename_many.of, self.rename_many.along) = (of, along);
                self.rename_many.asked = None;
                self.rename_many.seen = 0;
                self.dialog_open = !self.rename_many.has_window;
                let kind = contract::DialogKind::RenameMany;
                self.effects.push(contract::CoreEffect::ShowDialog(kind));
            }
            Err(e) => self.show_toast(&format!("Renaming can't begin: {e}")),
        }
        self.emit_panels_changed();
    }

    /// The file on screen, if it can have another name. `None` says why, in a message.
    fn shown_to_rename(&mut self) -> Option<PathBuf> {
        if self.dialog_open || self.quitting() {
            return None;
        }
        let item = self.displayed_item_for_file_action()?;
        let path = self.source.path(item).map(Path::to_path_buf);
        let Some(path) = path.filter(|_| self.can_modify_file()) else {
            self.show_toast("This can't be renamed"); // it's in an archive, a page, or a photo library's
            return None;
        };
        if self.batch_running() {
            self.show_toast("Still working on the last command");
            return None;
        }
        Some(path)
    }

    /// Rename for the file on screen: a small dialog with its name (the owner, 2026-12-29). In Browse the row has the field.
    /// The dialog is about this file, whatever a slideshow shows meanwhile.
    pub(super) fn rename_shown(&mut self) {
        if let Some(path) = self.shown_to_rename() {
            let asked = Asked::about(vec![path.clone()], false, self.listed());
            let asked = asked.with(self.along_from_the_viewer(&path));
            self.rename_many.naming = Some((path, asked));
            self.dialog_open = true;
            let kind = contract::DialogKind::NameFile;
            self.effects.push(contract::CoreEffect::ShowDialog(kind));
        }
    }

    /// Advanced Rename for the file on screen.
    pub(super) fn advanced_rename_shown(&mut self) {
        if let Some(path) = self.shown_to_rename() {
            // By the photo it's never about Browse's rows, so what belongs to it goes along, whatever the list shows meanwhile (#414).
            let along = self.along_from_the_viewer(&path);
            self.rename_these(vec![path], Vec::new(), along);
        }
    }

    /// The name in that small dialog, as it is now.
    pub fn file_to_name(&self) -> Option<String> {
        let (path, _) = self.rename_many.naming.as_ref()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    /// And the one that somebody has typed there. `Err`: why it can't be that one, and the dialog stays.
    pub fn name_file(&mut self, name: &str) -> Result<(), String> {
        let Some((path, asked)) = self.rename_many.naming.clone() else {
            return Ok(());
        };
        self.rename_the_file(&path, name, Some(asked))?;
        self.rename_many.naming = None;
        self.close_rename_dialog();
        Ok(())
    }

    /// Advanced Rename: the dialog for whatever is selected in Browse, also for one file.
    pub fn browse_rename_picked(&mut self) {
        if self.dialog_open || self.quitting() || !self.browse.rows_match() {
            return;
        }
        let (files, folders) = self.picked_paths();
        self.rename_many(files, folders);
    }

    /// Somebody has typed or chosen something in the dialog.
    pub fn rename_ask(&mut self, way: Way, extras: impl Into<Extras>) {
        let extras = extras.into();
        if let Some(desk) = &mut self.rename_many.desk {
            desk.ask(way.clone(), extras);
            self.rename_many.asked = Some((way, extras));
        }
    }

    /// Somebody has chosen the `n`th row, or the `n`th of those with a mark: the viewer shows that file, so that they see what they rename.
    pub fn rename_show(&mut self, n: usize, marked: bool) {
        let Some((_, plan)) = self.rename_plan() else {
            return;
        };
        let n = if marked { plan.marked.get(n) } else { Some(&n) };
        let path = n.and_then(|&n| plan.paths.get(n));
        let shows = |p: &&PathBuf| crate::video::classify_library_file(p).is_some();
        let Some(path) = path.filter(shows) else {
            return; // nothing to see, or a folder
        };
        self.flush_pending_delete();
        match self.index_of_path(path) {
            Some(item) if Some(item) == self.displayed_item => {}
            Some(item) => {
                self.stop_what_opens(item);
                self.thumb_jump(item);
            }
            None => self.open_to_look(vec![path.clone()]),
        }
    }

    /// Files that the window is about have other names now.
    pub(super) fn rename_window_follows(&mut self, new: impl Fn(&Path) -> Option<PathBuf>) {
        let (files, folders) = &mut self.rename_many.of;
        for path in files.iter_mut().chain(folders) {
            if let Some(new) = new(path) {
                *path = new;
            }
        }
        self.rename_many.along.follow(new);
    }

    /// Something was renamed, moved or deleted while the window is open. It begins again with what's left of its files, and with what somebody has
    /// typed. Nobody sees that, unless a row is another now.
    pub(super) fn rename_window_looks_again(&mut self) {
        let many = &mut self.rename_many;
        let Some(last) = many.desk.as_ref().map(|d| d.plan().0) else {
            return;
        };
        let offset = std::sync::Arc::new(crate::dates::local_offset);
        let (files, folders) = many.of.clone();
        if let Ok(mut desk) = Desk::again(files, folders, many.along.clone(), offset, last) {
            if let Some((way, extras)) = many.asked.clone() {
                desk.ask(way, extras);
            }
            many.desk = Some(desk);
        }
    }

    /// What the dialog shows, with a number that grows with every change. `None`: there's no dialog.
    pub fn rename_plan(&self) -> Option<(u64, Plan)> {
        self.rename_many.desk.as_ref().map(Desk::plan)
    }

    /// Whether the button works: everything is read, and somebody gets another name.
    pub fn rename_can_go(&self) -> bool {
        let desk = self.rename_many.desk.as_ref();
        desk.is_some_and(|d| {
            let (_, plan) = d.plan();
            d.is_settled(&plan) && !plan.units.is_empty()
        })
    }

    pub fn rename_view(&self) -> Option<RenameView> {
        let (version, plan) = self.rename_plan()?;
        let can_go = self.rename_can_go();
        let desk = self.rename_many.desk.as_ref();
        let settled = desk.is_some_and(|d| d.has_answered(&plan));
        let goes = if can_go { plan.counts.renamed } else { 0 };
        Some(RenameView {
            version,
            title: words::rename(plan.names.len(), plan.folders),
            place: plan.place.clone(),
            rows: plan.rows.len(),
            marked: plan.marked.len(),
            only_marked: words::only_marked(plan.marked.len()),
            // The rows are still those from before the mistake, so nothing is promised about them.
            status: match plan.reading {
                _ if plan.trouble.is_some() => String::new(),
                0 => plan.counts.summary(plan.folders),
                n => words::reading(n),
            },
            button: words::rename(goes, plan.folders),
            trouble: plan.trouble.unwrap_or_default(),
            can_go,
            settled,
        })
    }

    /// The rows in this order, or only those with a mark: their numbers for [`rename_row`](Self::rename_row).
    pub fn rename_order(&self, marked: bool, by: SortRows, down: bool) -> Vec<usize> {
        let Some((_, plan)) = self.rename_plan() else {
            return Vec::new();
        };
        let mut all: Vec<usize> = match marked {
            true => plan.marked.to_vec(),
            false => (0..plan.rows.len().min(plan.names.len())).collect(),
        };
        let cmp = blaze_source::order::name_cmp;
        match by {
            SortRows::AsListed => {}
            SortRows::Current => all.sort_by(|&a, &b| cmp(&plan.names[a], &plan.names[b])),
            SortRows::New => {
                let new = |n: usize| (plan.rows[n].folders.join("/"), &plan.rows[n].name);
                let mut named: Vec<_> = all.iter().map(|&n| (new(n), n)).collect();
                named.sort_by(|((fa, a), _), ((fb, b), _)| cmp(fa, fb).then_with(|| cmp(a, b)));
                all = named.into_iter().map(|(_, n)| n).collect();
            }
            SortRows::Mark => {
                let word = |n: &usize| plan.rows[*n].mark.as_ref().map(|m| m.word());
                all.sort_by_cached_key(|n| word(n).map_or((true, String::new()), |w| (false, w)));
            }
        }
        if down {
            all.reverse();
        }
        all
    }

    /// These rows as text, one line for each: the name it has and the one it gets, with a tab between, or only the new one.
    pub fn rename_copy(&self, rows: &[usize], only_new: bool) -> String {
        let Some((_, plan)) = self.rename_plan() else {
            return String::new();
        };
        let line = |&n: &usize| {
            let (old, row) = (plan.names.get(n)?, plan.rows.get(n)?);
            let folders: String = row.folders.iter().map(|f| format!("{f}/")).collect();
            let new = format!("{folders}{}", row.name);
            Some(match only_new {
                true => new,
                false => format!("{old}\t{new}"),
            })
        };
        rows.iter().filter_map(line).collect::<Vec<_>>().join("\n")
    }

    /// The `n`th row, or the `n`th of those with a mark.
    pub fn rename_row(&self, n: usize, marked: bool) -> Option<RenameRow> {
        let (_, plan) = self.rename_plan()?;
        let n = if marked { *plan.marked.get(n)? } else { n };
        let (old, row) = (plan.names.get(n)?, plan.rows.get(n)?);
        let end = row.name.len();
        let at = row.number.clone().unwrap_or(end..end);
        let mark = row.mark.as_ref();
        Some(RenameRow {
            changes: !row.folders.is_empty() || row.name != *old,
            old: old.clone(),
            folders: row.folders.clone(),
            head: row.name[..at.start].into(),
            number: row.name[at.clone()].into(),
            tail: row.name[at.end..].into(),
            word: mark.map(|m| m.word()).unwrap_or_default(),
            sentence: mark.map(|m| m.sentence()).unwrap_or_default(),
            stays: mark.is_some_and(|m| m.stays()),
            // The names were made from this spelling of it. An old Mac's, with its accents apart, has other places.
            found: match blaze_pattern::composed(old) == *old {
                true => row.found.clone(),
                false => Vec::new(),
            },
            placed: row.placed.clone(),
        })
    }

    /// The fields that somebody may mean, each with what the first file has for it.
    pub fn rename_fields(&self, text: &str) -> Vec<(&'static words::Field, String)> {
        let Some((_, plan)) = self.rename_plan() else {
            return Vec::new();
        };
        let example = |id: &str| plan.example.get(id).cloned().unwrap_or_default();
        let found = words::find(text, plan.kinds).into_iter();
        found.map(|f| (f, example(f.id))).collect()
    }

    pub fn rename_presets(&self) -> Vec<(&'static str, &'static str)> {
        let plan = self.rename_plan();
        plan.map_or(Vec::new(), |(_, plan)| words::presets(plan.kinds))
    }

    /// The window with the list goes, or the dialog that it is elsewhere.
    fn close_rename_list(&mut self) {
        if !self.rename_many.has_window {
            self.close_rename_dialog();
        }
    }

    fn close_rename_dialog(&mut self) {
        self.dialog_open = false;
        self.effects.push(contract::CoreEffect::CloseDialog);
    }

    /// Esc, or the window's own way to close one of these dialogs.
    pub(super) fn rename_dismissed(&mut self, kind: contract::DialogKind) {
        match kind {
            contract::DialogKind::RenameMany => self.rename_cancel(),
            contract::DialogKind::NameFile => {
                self.rename_many.naming = None;
                self.dialog_open = false;
            }
            contract::DialogKind::RenameQuestion => self.rename_answer(Answer::Stop),
            // Nobody has decided anything, so the list stays, and the next start asks again.
            contract::DialogKind::RenameInterrupted => {
                // The lists stay, so the next start asks again.
                self.rename_many.left = None;
                self.rename_many.older = None;
            }
            _ => {}
        }
    }

    pub fn rename_cancel(&mut self) {
        if self.rename_many.desk.take().is_some() {
            // Whoever holds Esc a moment too long doesn't quit Blaze with it.
            self.esc_guard_until = Some(self.now + Duration::from_millis(300));
            self.close_rename_list();
            self.emit_panels_changed();
        }
    }

    /// Rename, as the list shows it.
    pub fn rename_go(&mut self) {
        if !self.rename_can_go() || self.quitting() {
            return;
        }
        if self.batch_running() {
            return self.show_toast("Still working on the last command");
        }
        let Some((_, plan)) = self.rename_many.desk.take().map(|d| d.plan()) else {
            return;
        };
        self.close_rename_list();
        let units = plan.units.to_vec();
        self.start_renaming(units, Some(plan.asked), Vec::new(), None, Why::Rename);
        self.emit_panels_changed();
    }

    fn start_renaming(
        &mut self,
        units: Vec<Unit>,
        asked: Option<Asked>,
        made: Vec<PathBuf>,
        left: Option<Left>,
        why: Why,
    ) {
        self.flush_pending_delete();
        self.let_go_of_files(&units);
        let all = units.iter().map(|u| u.counts).sum();
        let pictures = units
            .iter()
            .flat_map(|u| &u.files)
            .all(|m| crate::batch::is_picture(&m.from));
        let batch = self.next_batch();
        let undoes = why != Why::Rename;
        self.open_batch(
            batch,
            if undoes { What::Undo } else { What::Rename },
            all,
            pictures,
        );
        if let Some(b) = self.selection.batches.last_mut() {
            b.names = true;
            b.said = Some(b.since); // it says more by itself, below
            b.left = 1; // the thread
        }
        let job = Job {
            units: units.clone(),
            asked: asked.clone(),
            undoes: undoes.then(|| made.clone()),
            // Tests keep their settings to themselves, and this as well.
            lists: self.persist_prefs.then(crate::config::config_dir).flatten(),
            left,
        };
        match Renaming::start(job) {
            Ok(renaming) => {
                self.rename_many.work = Some(Work {
                    renaming,
                    batch,
                    all,
                    why,
                    since: self.now,
                    told: None,
                    units,
                    asked,
                    made,
                });
            }
            Err(e) => self.renaming_ended(
                batch,
                why,
                units,
                asked,
                made,
                Err(format!("Renaming can't begin: {e}")),
            ),
        }
    }

    /// On Windows nobody can rename what somebody plays.
    fn let_go_of_files(&mut self, units: &[Unit]) {
        let playing = self.video.as_ref().map(|v| v.item());
        let film = playing
            .and_then(|i| self.source.path(i))
            .map(Path::to_path_buf);
        let goes = |film: &PathBuf| {
            units
                .iter()
                .flat_map(|u| &u.files)
                .any(|m| film.starts_with(&m.from))
        };
        if film.as_ref().is_some_and(goes) {
            self.drop_prepared_live();
            self.stop_video();
        }
    }

    /// The answer to [`ShowRenameQuestion`](contract::CoreEffect::ShowRenameQuestion).
    pub fn rename_answer(&mut self, answer: Answer) {
        self.rename_many.asks = false;
        if let Some(work) = &self.rename_many.work {
            work.renaming.answer(answer);
            self.close_rename_dialog();
        }
    }

    /// Somebody quits instead of answering. Blaze waited for the answer then, and said that it was finishing the files (Armin, 2026-12-30).
    pub(super) fn quitting_answers_renaming(&mut self) {
        if std::mem::take(&mut self.rename_many.asks) {
            if let Some(work) = &self.rename_many.work {
                work.renaming.stop_and_quit();
                self.close_rename_dialog();
            }
        }
    }

    /// With every tick.
    pub(super) fn poll_renaming(&mut self) {
        self.look_for_an_interrupted_one();
        let many = &mut self.rename_many;
        if many.work.is_none() && many.left.is_none() {
            if let Some(folder) = many.older.take() {
                self.look_for_lists_in(folder);
            }
        }
        if self.rename_many.to_ask && !self.dialog_open {
            self.ask_about_an_interrupted_one();
        }
        if let Some(desk) = &self.rename_many.desk {
            let (version, plan) = desk.plan();
            if plan.names.is_empty() {
                self.rename_cancel(); // they're all gone
            } else if std::mem::replace(&mut self.rename_many.seen, version) != version {
                self.emit_panels_changed();
            }
        }
        self.tell_how_far();
        let Some(news) = self
            .rename_many
            .work
            .as_mut()
            .and_then(|w| w.renaming.poll())
        else {
            return;
        };
        match news {
            News::Question(question) => self.ask_about(question),
            News::End(end) => {
                if let Some(w) = self.rename_many.work.take() {
                    self.renaming_ended(w.batch, w.why, w.units, w.asked, w.made, end);
                }
            }
        }
    }

    /// How far it is, every second, when it takes long enough to wonder. Quitting has a message of its own.
    fn tell_how_far(&mut self) {
        let now = self.now;
        if self.dialog_open || self.quitting() {
            return;
        }
        let Some(work) = &mut self.rename_many.work else {
            return;
        };
        let due = match work.told {
            None => work.since + super::batch::SAY_AFTER,
            Some(told) => told + Duration::from_secs(1),
        };
        if now < due {
            return;
        }
        work.told = Some(now);
        let done = work.renaming.done.min(work.all);
        let text = words::working(done, work.all, work.why != Why::Rename);
        self.show_toast(&text);
    }

    /// Esc while many files get their names: no more of them. The ones that have theirs can be undone. An Undo isn't stopped that way, or the
    /// rest of it would have none. `true`: there was something to stop.
    pub(super) fn esc_stops_renaming(&mut self) -> bool {
        let work = self.rename_many.work.as_ref();
        let Some(work) = work.filter(|w| w.why == Why::Rename && !self.quitting()) else {
            return false;
        };
        work.renaming.stop();
        true
    }

    fn ask_about(&mut self, q: Question) {
        let Some(work) = &self.rename_many.work else {
            return;
        };
        // Whoever is leaving wants no questions. What's done is done, and the others keep their names.
        if self.quitting() {
            return work.renaming.stop_and_quit();
        }
        if !self.rename_many.has_dialog {
            return self.rename_answer(Answer::Stop);
        }
        let undoes = work.why != Why::Rename;
        let (title, text) = words::question(&q.name, &q.why, q.done, work.all, undoes);
        self.rename_many.asks = true;
        self.dialog_open = true;
        self.effects
            .push(contract::CoreEffect::ShowRenameQuestion { title, text });
    }

    fn renaming_ended(
        &mut self,
        batch: u64,
        why: Why,
        units: Vec<Unit>,
        asked: Option<Asked>,
        made: Vec<PathBuf>,
        end: Result<Outcome, String>,
    ) {
        let (out, failed) = match end {
            Ok(out) => (out, None),
            Err(why) => (Outcome::default(), Some(why)),
        };
        for (name, why) in &out.skipped {
            eprintln!(
                "not renamed: {}: {why}",
                crate::console::file(Path::new(name))
            );
        }
        let all: usize = units.iter().map(|u| u.counts).sum();
        let some_folders = units.iter().any(|u| u.is_folder());
        let done = out.count();
        let (folders, files): (Vec<&Unit>, Vec<&Unit>) =
            out.renamed.iter().partition(|u| u.is_folder());
        let pairs = |units: Vec<&Unit>| -> Vec<(PathBuf, PathBuf)> {
            let moves = units.into_iter().flat_map(|u| &u.files);
            moves.map(|m| (m.from.clone(), m.to.clone())).collect()
        };
        // A unit is a file somebody has chosen, with what belongs to it.
        let beside = files.iter().map(|u| u.files.len().saturating_sub(u.counts));
        let beside: usize = beside.sum();
        let (folders, renamed) = (pairs(folders), pairs(files));
        let undo = match why {
            Why::Rename if out.renamed.is_empty() => None,
            Why::Rename => Some(UndoAction::Renames {
                units: out.renamed.iter().rev().map(Unit::back).collect(),
                made: out.made.clone(),
                are: out.are.clone(),
                all: done,
                again: false,
            }),
            // Its drive may have been pulled out. That's worth another try, and not more than one.
            Why::Undo { again: false } if out.renamed.is_empty() => Some(UndoAction::Renames {
                units,
                made,
                are: asked.unwrap_or_default(),
                all,
                again: true,
            }),
            // Somebody has stopped it, or left some out. The others are worth one more try, and nobody has to rename them by hand.
            Why::Undo { .. } => {
                let left = units.into_iter().filter(|u| !out.renamed.contains(u));
                let units: Vec<Unit> = left.collect();
                (!units.is_empty()).then(|| UndoAction::Renames {
                    all: units.iter().map(|u| u.counts).sum(),
                    units,
                    made,
                    are: asked.unwrap_or_default(),
                    again: true,
                })
            }
        };
        let undoes = why != Why::Rename;
        let Some(b) = self.selection.batches.iter_mut().find(|b| b.id == batch) else {
            return;
        };
        b.left = 0;
        b.renames = undo;
        b.touched = renamed
            .iter()
            .chain(&folders)
            .flat_map(|(from, to)| [from.clone(), to.clone()])
            .collect();
        b.touched.extend(out.made.iter().cloned());
        b.folders = folders
            .into_iter()
            .map(|(from, to)| Moved::one(from, to))
            .collect();
        b.renamed = renamed;
        b.says = failed.clone().or_else(|| {
            Some(match undoes {
                true => words::put_back(done, all),
                false => words::finished(done, all, out.skipped.len(), some_folders, beside),
            })
        });
        b.trouble = failed.is_some() || done == 0;
        self.batch_ended(batch);
    }

    pub(super) fn undo_renames(
        &mut self,
        units: Vec<Unit>,
        made: Vec<PathBuf>,
        again: bool,
        are: Asked,
    ) {
        self.start_renaming(units, Some(are), made, None, Why::Undo { again });
    }

    /// Quitting: the one it's at is finished.
    pub(super) fn end_renaming(&mut self, timeout: Duration) {
        self.rename_many.desk = None;
        if let Some(mut w) = self.rename_many.work.take() {
            w.renaming.end_now(timeout);
        }
    }

    pub(super) fn renaming_left(&self) -> usize {
        let work = self.rename_many.work.as_ref();
        work.map_or(0, |w| (w.all - w.renaming.done.min(w.all)).max(1))
    }

    // ── After a crash ──

    /// Once after the start, on a worker: the files may be on a drive that's asleep.
    fn look_for_an_interrupted_one(&mut self) {
        let many = &mut self.rename_many;
        if !std::mem::replace(&mut many.looked, true) && self.persist_prefs && many.has_dialog {
            if let Some(folder) = crate::config::config_dir() {
                self.look_for_lists_in(folder);
            }
        }
        let found = self.rename_many.looking.as_ref().map(|l| l.try_recv());
        match found {
            Some(Ok((left, older))) => {
                self.rename_many.looking = None;
                self.rename_many.older = older.then(|| self.rename_many.lists.clone());
                self.rename_many.left = left;
                self.ask_about_an_interrupted_one();
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.rename_many.looking = None
            }
            _ => {}
        }
    }

    pub(super) fn look_for_lists_in(&mut self, folder: PathBuf) {
        self.rename_many.lists = folder.clone();
        let (tell, hear) = std::sync::mpsc::channel();
        let work = move || _ = tell.send(Left::to_ask_about(&folder));
        if std::thread::Builder::new()
            .name("rename-lists".into())
            .spawn(work)
            .is_ok()
        {
            self.rename_many.looking = Some(hear);
        }
    }

    fn ask_about_an_interrupted_one(&mut self) {
        // Not on top of another question. It's asked as soon as that is gone.
        self.rename_many.to_ask = self.dialog_open && self.rename_many.left.is_some();
        if self.dialog_open {
            return;
        }
        if let Some(left) = &self.rename_many.left {
            let count = |units: &[Unit]| units.iter().map(|u| u.counts).sum::<usize>();
            let done = count(&left.renamed);
            let (title, text) = words::interrupted(done, done + count(&left.waiting));
            self.dialog_open = true;
            self.effects
                .push(contract::CoreEffect::ShowRenameInterrupted { title, text });
        }
    }

    /// The answer to [`ShowRenameInterrupted`](contract::CoreEffect::ShowRenameInterrupted).
    pub fn rename_after_crash(&mut self, choice: AfterCrash) {
        if self.rename_many.left.is_none() {
            return;
        }
        self.close_rename_dialog();
        if self.batch_running() && choice != AfterCrash::Leave {
            self.show_toast("Still working on the last command");
            return self.ask_about_an_interrupted_one();
        }
        let Some(left) = self.rename_many.left.take() else {
            return;
        };
        match choice {
            AfterCrash::Leave => left.end(),
            AfterCrash::PutBack => {
                let units = left.renamed.iter().rev().map(Unit::back).collect();
                let made = left.made.clone();
                self.start_renaming(units, None, made, Some(left), Why::Undo { again: true });
            }
            AfterCrash::Finish => {
                let units = left.waiting.clone();
                self.start_renaming(units, None, Vec::new(), Some(left), Why::Rename);
            }
        }
    }
}

#[cfg(test)]
#[path = "rename_many_app_tests.rs"]
mod tests;
