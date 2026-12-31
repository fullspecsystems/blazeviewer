//! **Permanently delete what was trashed in this session** (task #412): the `AppCore` half of [`crate::trashed`], which has the list, the words and the reasons.
//!
//! The command first has them all looked at, on a thread, and only then asks, with how many there are and how large. Whatever is thrown away while the question is up
//! isn't in it. After Yes the queue's thread deletes one after the other, so it never runs beside an Undo, and Esc stops it between two.

use super::*;
use crate::quick_sort::{PurgeJob, SortWork};
use crate::trashed::{look, question, Discard, Key, Looked, Looking, Noted, Noting, Stays};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::TryRecvError;

/// How it went for one of them: its number, which entries are gone, and why the rest isn't.
pub(crate) type Purged = (u64, Vec<Key>, Result<(), Stays>);

impl AppCore {
    /// Somebody has thrown this away, and it's in the Trash.
    pub(super) fn note_discard(&mut self, path: &Path, noted: Vec<Noted>, key: Option<Key>) {
        if noted.is_empty() {
            let unsure = key.filter(|_| crate::delete::deletes_from_trash());
            return unsure
                .into_iter()
                .for_each(|key| self.trashed.add_unsure(key));
        }
        let folder = noted.first().is_some_and(|n| n.stamp.is_folder());
        let (from, when) = (path.to_path_buf(), std::time::SystemTime::now());
        if !folder {
            return self.trashed.add(from, when, noted);
        }
        // What's in a folder is noted as well, on a thread. Until then it isn't on the list.
        let (tell, answer) = std::sync::mpsc::channel();
        let place = crate::readers::Place::to_list(path);
        self.tree_readers.run(place, Default::default(), move || {
            let never = Default::default();
            let all = noted
                .into_iter()
                .map(|n| crate::delete::note_contents(n, &never));
            let _ = tell.send(all.collect::<Option<Vec<Noted>>>().unwrap_or_default());
        });
        self.trashed.noting.push(Noting {
            from,
            when,
            key,
            answer,
        });
    }

    /// `File > Permanently Delete 37 Trashed Items…`
    pub(super) fn delete_trashed(&mut self) {
        if self.dialog_open || self.quitting() || self.trashed.looking.is_some() {
            return;
        }
        if self.batch_running() {
            return self.show_toast("Still working on the last command");
        }
        let all = self.trashed.all();
        if all.is_empty() {
            let unsure = self.trashed.unsure();
            return self.show_toast(&crate::trashed::nothing(unsure));
        }
        let stop = Arc::<AtomicBool>::default();
        let (tell, answer) = std::sync::mpsc::channel();
        let its = Arc::clone(&stop);
        let thread = std::thread::Builder::new().name("blaze-trashed".into());
        let begun = thread.spawn(move || {
            let _ = tell.send(look(all, &its));
        });
        if begun.is_ok() {
            self.trashed.looking = Some(Looking {
                answer,
                stop,
                since: self.now,
                told: false,
            });
        }
    }

    pub(super) fn tick_trashed(&mut self) {
        for n in std::mem::take(&mut self.trashed.noting) {
            match n.answer.try_recv() {
                Err(TryRecvError::Empty) => self.trashed.noting.push(n),
                Ok(parts) if !parts.is_empty() => self.trashed.add(n.from, n.when, parts),
                // Not all of it could be looked at.
                _ => n.key.into_iter().for_each(|k| self.trashed.add_unsure(k)),
            }
        }
        let Some(looking) = &mut self.trashed.looking else {
            return;
        };
        match looking.answer.try_recv() {
            Err(TryRecvError::Empty) => {
                if !looking.told
                    && self.now.saturating_duration_since(looking.since) >= Duration::from_secs(1)
                {
                    looking.told = true;
                    self.show_toast(&crate::trashed::checking());
                }
            }
            Err(TryRecvError::Disconnected) => self.trashed.looking = None,
            Ok(looked) => {
                self.trashed.looking = None;
                self.ask_about_trashed(looked);
            }
        }
    }

    fn ask_about_trashed(&mut self, looked: Looked) {
        self.trashed.drop_numbers(&looked.leave);
        if self.dialog_open || self.quitting() {
            return; // something else came first
        }
        if looked.there.is_empty() {
            return self.show_toast(&crate::trashed::done(0, &looked.stay));
        }
        self.forget_delete_question();
        let (title, text) = question(&looked.there, &looked.stay, self.trashed.unsure());
        self.trashed.asked = Some(looked.there);
        self.dialog_open = true;
        self.effects
            .push(contract::CoreEffect::ShowDeleteTrashed { title, text });
    }

    /// The answer to that. Returns false when the question was another one.
    pub(super) fn answer_trashed(&mut self, yes: bool) -> bool {
        let Some(all) = self.trashed.asked.take() else {
            return false;
        };
        if yes {
            self.delete_these(all);
        }
        true
    }

    fn delete_these(&mut self, all: Vec<Discard>) {
        let id = self.next_batch();
        self.open_batch(id, crate::batch::What::Delete, all.len(), false);
        if let Some(b) = self.selection.batches.last_mut() {
            b.purged = Some(Vec::new());
        }
        for what in all {
            self.submit_for(id, SortWork::Purge(Box::new(PurgeJob { what, batch: id })));
        }
        self.batch_ended(id); // when nothing could be handed over
    }

    /// They're gone, or some of them are.
    pub(super) fn trashed_went(&mut self, undo_place: u64, all: Vec<Purged>) {
        self.undo_stack.settle(undo_place, None);
        // What's gone can't come back, so Undo goes on with what can.
        let gone: std::collections::HashSet<Key> =
            all.iter().flat_map(|p| p.1.iter().cloned()).collect();
        self.undo_stack.forget(&gone);
        let keep = |p: &&Purged| {
            p.1.is_empty()
                && matches!(
                    p.2,
                    Err(Stays::Away | Stays::Failed | Stays::Stopped | Stays::Locked)
                )
        };
        let leave: Vec<u64> = all.iter().filter(|p| !keep(p)).map(|p| p.0).collect();
        self.trashed.drop_numbers(&leave);
        let went = all.iter().filter(|p| p.2.is_ok()).count();
        let stay: Vec<Stays> = all.iter().filter_map(|p| p.2.err()).collect();
        let icon = if went > 0 {
            ToastIcon::Delete
        } else {
            ToastIcon::None
        };
        self.show_toast_icon(&crate::trashed::done(went, &stay), icon);
    }

    /// Somebody looks, or notes what's in a folder: the host comes back.
    pub(super) fn trashed_busy(&self) -> bool {
        self.trashed.looking.is_some() || !self.trashed.noting.is_empty()
    }

    /// For the menu: what the command says. `None`: there's nothing, so it's gray.
    pub fn delete_trashed_words(&self) -> Option<String> {
        self.trashed.menu_words()
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

// The Mac and Windows say where in the tests' own Trash something is.
#[cfg(all(test, any(target_os = "macos", windows)))]
#[path = "trashed_tests.rs"]
mod tests;
