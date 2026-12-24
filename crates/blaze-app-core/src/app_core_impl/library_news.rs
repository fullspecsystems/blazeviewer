//! The `AppCore` half of [`library_news`](crate::library_news): what's new in the open library joins
//! by itself.

use super::*;
use crate::library_news::Fresh;
use std::sync::mpsc::TryRecvError;

impl AppCore {
    pub(super) fn poll_library_news(&mut self) {
        let now = self.now;
        // Whoever holds a key gets all of the library's attention.
        let busy = self.held_nav().is_some();
        let remote = self.source.remote();
        let Some(view) = &mut self.library_view else {
            return;
        };
        let Some(here) = view.current.clone().filter(|_| remote) else {
            return;
        };
        let news = &mut view.news;
        if let Some(reading) = news.reading.take() {
            match reading.what.try_recv() {
                // The latest counts, also when it says there's nothing new after all.
                Ok(items) => {
                    news.here = items.map(|items| Fresh {
                        of: reading.of,
                        turns: reading.turns,
                        what: items,
                    });
                    // It also says which photos are back.
                    view.changes_seen = None;
                }
                Err(TryRecvError::Empty) => news.reading = Some(reading),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        let changes = Some(view.library.changes());
        if std::mem::replace(&mut news.seen, changes) != changes {
            if view.library.came(&here) {
                news.photos.set();
            }
            let albums = view.library.albums_changed();
            if std::mem::replace(&mut news.albums_seen, albums) != albums {
                news.albums.set();
            }
        }
        if busy {
            return;
        }
        let free = view.loading.is_none() && view.rest.is_none();
        if free && news.reading.is_none() && news.photos.take(now) {
            let (tx, answer) = std::sync::mpsc::channel();
            let (library, wake) = (view.library.clone(), view.wake.clone());
            let (of, order) = (here.clone(), view.read_as);
            let reader = self.library_readers.clone();
            let deck = self.source.clone();
            news.reading = Some(Fresh {
                of: here,
                turns: view.turns,
                what: answer,
            });
            let turned = !view.turned.is_empty();
            std::thread::spawn(move || {
                let _reader = reader;
                let items = library.items(&of, order);
                // It may be in the deck already: someone here did it, or it was read a moment ago.
                let same = items.len() == deck.len()
                    && (0..deck.len()).all(|i| deck.stable_id(i) == Some(&*items[i].id));
                if tx.send((turned || !same).then_some(items)).is_ok() {
                    wake();
                }
            });
        }
        if free && news.albums.take(now) {
            view.tree_due = true;
            self.read_tree_again();
        }
        // Nothing on screen to disturb and no step to wait for, or it's the photo on screen that has
        // changed: someone here has saved its rotation, and it goes on looking the same.
        let turned = self.turned_photo_is_here();
        let sharp = turned && self.target_caught_up();
        if (turned || self.source.is_empty()) && self.join_new(None) && sharp {
            // It stays up until there's a new one as good.
            self.resize_hold = self.displayed_item;
        }
    }

    /// Nothing is read again while an album or the list of albums is on its way. That ends with a
    /// wake-up as well.
    pub(super) fn library_news_wake(&self) -> Option<Instant> {
        let view = self.library_view.as_ref()?;
        let free = view.loading.is_none() && view.rest.is_none();
        view.news.wake().filter(|_| free)
    }

    /// The new picture of a photo whose rotation was saved can be had, and that photo is on screen.
    fn turned_photo_is_here(&self) -> bool {
        let id = self.displayed_item.and_then(|i| self.source.stable_id(i));
        let Some((view, id)) = self.library_view.as_ref().zip(id) else {
            return false;
        };
        let turns = view.news.here.as_ref().map(|h| h.turns);
        let here = |t: &crate::library_view::Turned| Some(t.number) <= turns && *t.photo == *id;
        turns.is_some() && view.turned.iter().any(here)
    }

    /// The moment to put in what's new: someone moves on. `step` is where from and which way.
    /// Without it, it's to where the playlist is already. Returns true when that has put a photo up.
    pub(super) fn join_new(&mut self, step: Option<(Nav, Option<usize>)>) -> bool {
        let holding = self.held_nav().is_some()
            && timing::elapsed_since(self.hold_start, self.now, self.initial_delay);
        let Some(view) = self.library_view.as_mut().filter(|v| v.loading.is_none()) else {
            return false;
        };
        let current = view.current.as_ref();
        if holding || view.news.here.as_ref().map(|h| &h.of) != current {
            return false;
        }
        let Some((turns, mut items)) = view.news.here.take().map(|h| (h.turns, h.what)) else {
            return false;
        };
        view.turns_here = turns;
        if let Some(of) = &view.current {
            // They may have left since.
            let gone: HashSet<_> = view.library.gone(of).into_iter().collect();
            items.retain(|i| !gone.contains(&i.id));
        }
        let Some(mut view) = self.library_view.take() else {
            return false;
        };
        let source = self.source.clone();
        let find = |i: usize| {
            let id = source.stable_id(i)?;
            items.iter().position(|item| *item.id == *id)
        };
        let last = items.len().saturating_sub(1);
        let wraps = self.playlist.wraps();
        let step = step.filter(|_| !self.among_selected());
        let next = step.and_then(|(nav, from)| {
            let from = find(from?)?;
            match nav {
                Nav::Forward if from < last => Some(from + 1),
                Nav::Forward => Some(if wraps { 0 } else { last }),
                Nav::Backward if from > 0 => Some(from - 1),
                Nav::Backward => Some(if wraps { last } else { 0 }),
                Nav::Random | Nav::RandomPrev => None,
            }
        });
        let there = self.playlist.current();
        let to = next.or_else(|| find(there?));
        // It has left in the meantime. Whatever is in its place now is near enough.
        let to = to.unwrap_or_else(|| there.unwrap_or(0).min(last));
        let errands = self
            .library
            .as_mut()
            .map(|l| std::mem::take(&mut l.errands));
        let errands = errands.into_iter().flatten();
        let (stay, lost): (Vec<_>, Vec<_>) = errands
            .map(|(i, errand)| (find(i), errand))
            .partition(|(at, _)| at.is_some());
        let errands = stay.into_iter().filter_map(|(at, e)| Some((at?, e)));
        let errands = errands.collect();
        let back = self.compare_return.and_then(find);
        view.news.seen = None;
        self.put_up_again(view, items, to, errands, back);
        self.give_up_errands(lost.len());
        true
    }
}

#[cfg(test)]
#[path = "library_news_tests.rs"]
mod tests;
