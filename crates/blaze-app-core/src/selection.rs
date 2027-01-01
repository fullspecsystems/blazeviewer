//! What's selected: the photos with a checkmark (task #259). The `AppCore` half is
//! `app_core_impl/selection.rs`, and acting on them all is [`crate::batch`].
//!
//! A selection knows its photos by identity, not by their place in the deck. Sorting, rescanning or
//! deleting others doesn't change what's selected. **In memory only**: nothing of it is ever written
//! down.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the viewer has open, as far as checks go.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Deck {
    /// An archive, a disc or a library. What's in there is only known in there.
    #[default]
    Packed,
    /// Files that somebody has picked, wherever they are. There may be others beside them.
    Files,
    /// A folder on disk, with all that's below it or without.
    Folder { recursive: bool },
}

impl Deck {
    /// Where a check is kept. A file on disk is in its own folder, however the viewer got to it: with the folder above, by
    /// itself, or in Browse. Everything else is in the place it was found in.
    fn home<'a>(self, place: &'a Path, id: &'a str) -> &'a Path {
        let file = Path::new(id);
        let on_disk = self != Deck::Packed && file.is_absolute() && !id.contains('\0');
        file.parent().filter(|_| on_disk).unwrap_or(place)
    }

    /// Whether a file of `folder` that's there is in the deck, once that has been read to its end.
    fn covers(self, place: &Path, folder: &Path) -> bool {
        match self {
            Deck::Packed | Deck::Folder { recursive: false } => folder == place,
            Deck::Files => false,
            Deck::Folder { recursive: true } => folder.starts_with(place),
        }
    }
}

/// What happens once somebody has looked at the files.
pub(crate) enum Then {
    Ask(crate::contract::CoreEffect),
    /// Whether the photo on screen may go for good.
    AskAboutPhoto(PathBuf),
    /// They go to the Recycle Bin, and somebody is asked first about those whose drive has none. `for_rows`: [`Selection::for_rows`] as it was for this command.
    Trash {
        files: Vec<PathBuf>,
        for_rows: bool,
    },
}

/// A command for deleting that waits until somebody has looked at its files.
pub(crate) struct Question {
    pub asked: crate::file_stamp::Asked,
    pub then: Then,
    /// How many files somebody has looked at, and since when it's that many.
    pub looked: usize,
    pub since: std::time::Instant,
    /// When somebody was last told how far that is.
    pub told: std::time::Instant,
}

#[derive(Default)]
pub struct Selection {
    /// The folder, archive or library this is about.
    place: PathBuf,
    deck: Deck,
    ids: HashSet<String>,
    /// Those a command took away. An undo brings them back selected. Another file that turns up
    /// under such a name is not.
    left: HashSet<String>,
    /// What was selected in the places left behind, for coming back. By folder, for files on disk ([`Deck::home`]).
    elsewhere: HashMap<PathBuf, HashSet<String>>,
    /// Places where nothing can be done with a selection yet, such as archives.
    idle: HashSet<PathBuf>,
    /// Someone has said that this selection may be lost: the `changes` it had then.
    pub(crate) may_go: Option<u64>,
    /// Where the selected photos are in the deck, in rising order. One that isn't in the deck
    /// (deleted, or not listed yet) stays selected without counting.
    items: Arc<[usize]>,
    /// The Thumbnails panel shows only these, and Next goes from one to the next.
    pub only: bool,
    /// Someone has selected them all while the deck was still being read. The rest joins, but for
    /// those that were taken out since.
    pub(crate) all: Option<HashSet<String>>,
    /// The last one that was clicked, for Shift.
    anchor: Option<usize>,
    changes: u64,
    /// Some of them aren't in the deck, or not yet.
    missing: bool,
    /// Commands for many files that are still at it.
    pub(crate) batches: Vec<crate::batch::Batch>,
    pub(crate) next_batch: u64,
    /// What to call them, and which `changes` that was for.
    pub(crate) words: std::cell::RefCell<Option<(u64, String)>>,
    /// Those in other folders ([`not_in_the_deck`](Self::not_in_the_deck)), and which `changes` that was for.
    pub(crate) others: std::cell::RefCell<Option<(u64, Arc<[PathBuf]>)>>,
    /// How many of them are files on disk, wherever, and which `changes` that was for.
    pub(crate) on_disk_count: std::cell::Cell<Option<(u64, usize)>>,
    /// The bar with their buttons in Browse, and which `changes` and folder that was for.
    pub(crate) bar: std::cell::RefCell<Option<BarFor>>,
    /// The pointer is on the small count in the corner.
    pub(crate) pointed: bool,
    /// What couldn't go to the Trash. The question on screen is whether to delete it for good.
    pub(crate) refused: Vec<PathBuf>,
    /// The photo whose file is getting its rotation right now, and which one.
    pub(crate) turning: Option<(PathBuf, blaze_render::Rotation)>,
    /// A question about deleting that comes up as soon as somebody has looked which files it's about.
    pub(crate) question: Option<Question>,
    /// What those and the ones below were when the question was asked.
    pub(crate) asked: Option<crate::file_stamp::Asked>,
    /// With that question asked before anything left (a drive that deletes for good, known
    /// beforehand): the others, which go to the Trash only if the answer is yes.
    pub(crate) recycle_after: Vec<std::path::PathBuf>,
    /// The question on screen is whether these checked files go to the Trash, some of which are in other folders.
    pub(crate) to_trash: Option<(Vec<PathBuf>, crate::file_stamp::Asked)>,
    /// The command being given, or asked about, is for rows of Browse and not for the selection.
    pub(crate) for_rows: bool,
    /// It's a Paste, so a file that's copied into its own folder gets a second one beside it.
    pub(crate) twins: bool,
    /// The files come from another program, so it's about exactly those. Nothing else goes along that nobody has chosen there, such as a Live Photo's movie: that
    /// would be a surprise (the owner, 2026-12-30). `None`: it goes by what the list shows now.
    pub(crate) exact: Option<bool>,
    /// What goes along with the files of this command, if that was decided before.
    pub(crate) along: Option<crate::quick_sort::Along>,
    /// Single files that a command or an Undo is about right now, and that were checked: they are again when they're where they were.
    pub(crate) check_again: HashSet<std::path::PathBuf>,
    /// With one file checked: its row in the list, and for which rows and checks that is.
    pub(crate) one_row: std::cell::Cell<Option<OneRow>>,
    /// The checked files on disk, until a check changes.
    pub(crate) checked_on_disk:
        std::cell::RefCell<Option<crate::app_core_impl::command_target::CheckedOnDisk>>,
    /// The File menu's commands, and what they went by.
    pub(crate) commands: std::cell::RefCell<
        Option<(
            crate::command_target::Facts,
            Arc<crate::command_target::FileCommands>,
        )>,
    >,
}

type OneRow = ((u64, u64), Option<usize>);

type BarFor = (
    (u64, Option<PathBuf>),
    Option<crate::app_core_impl::browse_checked::CheckedBar>,
);

impl Selection {
    pub fn contains(&self, item: usize) -> bool {
        self.items.binary_search(&item).is_ok()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Another number whenever `items` may have changed: for views that keep a copy.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> Arc<[usize]> {
        self.items.clone()
    }

    /// The checked files on disk, wherever they are: what the viewer has, and what's in folders it isn't in. What's in an archive or a library is only
    /// known in there.
    pub(crate) fn on_disk(&self) -> impl Iterator<Item = &str> {
        let file = |id: &&String| Path::new(id.as_str()).is_absolute() && !id.contains('\0');
        let here = self.ids.iter().filter(|_| self.deck != Deck::Packed);
        let elsewhere = self.elsewhere.iter().flat_map(|(place, ids)| {
            let at_home = move |id: &&String| Path::new(id.as_str()).parent() == Some(place);
            ids.iter().filter(at_home)
        });
        here.chain(elsewhere).filter(file).map(String::as_str)
    }

    /// The checked files on disk that the viewer doesn't have, in the order of their paths. None while it has an archive or a library: the commands are about
    /// what's checked in there then. `id`: of an item in the deck.
    pub(crate) fn not_in_the_deck(&self, id: impl Fn(usize) -> String) -> Vec<PathBuf> {
        if self.deck == Deck::Packed || !self.missing && self.elsewhere.is_empty() {
            return Vec::new();
        }
        let there: HashSet<String> = self.items.iter().map(|&i| id(i)).collect();
        let others = self.on_disk().filter(|id| !there.contains(*id));
        let mut others: Vec<PathBuf> = others.map(PathBuf::from).collect();
        others.sort();
        others
    }

    /// Take the checks away from all of those. Which they were. `id`: of an item in the deck.
    pub(crate) fn uncheck_on_disk(&mut self, id: impl Fn(usize) -> String) -> HashSet<String> {
        let gone: HashSet<String> = self.on_disk().map(String::from).collect();
        if gone.is_empty() {
            return gone;
        }
        let items = self.items.iter().copied();
        let items = items.filter(|&i| !gone.contains(&id(i))).collect();
        self.ids.retain(|id| !gone.contains(id));
        self.elsewhere
            .values_mut()
            .for_each(|ids| ids.retain(|id| !gone.contains(id)));
        self.elsewhere.retain(|_, ids| !ids.is_empty());
        self.all = None;
        self.changes += 1;
        self.place_at(items);
        gone
    }

    /// Select these, or take them out.
    pub(crate) fn set(&mut self, items: impl Iterator<Item = (usize, String)>, on: bool) {
        let mut now: HashSet<usize> = self.items.iter().copied().collect();
        // A photo that isn't known yet has no id. It joins when it is.
        for (item, id) in items.filter(|(_, id)| !id.is_empty()) {
            self.take_from_elsewhere(&id);
            if on {
                now.insert(item);
                self.ids.insert(id);
            } else {
                now.remove(&item);
                self.ids.remove(&id);
                if let Some(but) = &mut self.all {
                    but.insert(id);
                }
            }
        }
        self.place_at(now);
    }

    /// The viewer has this file now, or somebody has decided about it anew. Whether it was checked.
    fn take_from_elsewhere(&mut self, id: &str) -> bool {
        if self.elsewhere.is_empty() {
            return false;
        }
        let home = self.deck.home(&self.place, id);
        let Some(ids) = self.elsewhere.get_mut(home) else {
            return false;
        };
        let was = ids.remove(id);
        if ids.is_empty() {
            self.elsewhere.remove(home);
        }
        was
    }

    /// These wait until the viewer comes to their folders. `deck`: what it had open when they were checked.
    fn put_elsewhere(&mut self, deck: Deck, place: &Path, ids: impl Iterator<Item = String>) {
        for id in ids {
            let home = deck.home(place, &id);
            match self.elsewhere.get_mut(home) {
                Some(there) => _ = there.insert(id),
                None => {
                    _ = self
                        .elsewhere
                        .insert(home.to_path_buf(), HashSet::from([id]))
                }
            }
        }
    }

    /// Whoever takes all checks away in these folders doesn't want what the viewer still finds there, either.
    pub(crate) fn stop_all(&mut self, in_these: impl Fn(&Path) -> bool) {
        if in_these(&self.place) {
            self.all = None;
        }
    }

    /// A folder has been read to its end, and of the checked files `there` are in it. The others are gone, and another file may
    /// turn up under the name of one of them. The deck may have them for a while yet. `id`: of a file in there.
    pub(crate) fn keep_only(
        &mut self,
        folder: &Path,
        there: &HashSet<String>,
        id: impl Fn(usize) -> String,
    ) {
        if let Some(ids) = self.elsewhere.get_mut(folder) {
            let before = ids.len();
            ids.retain(|id| there.contains(id));
            self.changes += u64::from(ids.len() < before);
            if ids.is_empty() {
                self.elsewhere.remove(folder);
            }
        }
        let (deck, place) = (self.deck, self.place.clone());
        let gone = |id: &String| deck.home(&place, id) == folder && !there.contains(id);
        if self.ids.iter().any(gone) {
            let items = self.items.iter().copied().filter(|&i| !gone(&id(i)));
            let items = items.collect();
            self.ids.retain(|id| !gone(id));
            self.place_at(items);
        }
    }

    /// Whether a file of `place` is selected, be it in the deck or in a place the viewer isn't in.
    pub(crate) fn knows(&self, place: &Path, id: &str) -> bool {
        self.ids.contains(id) || (self.elsewhere.get(place)).is_some_and(|ids| ids.contains(id))
    }

    /// Whether anything can be selected in `place` at all, before asking about each file.
    pub(crate) fn knows_any(&self, place: &Path) -> bool {
        !self.ids.is_empty() || self.elsewhere.contains_key(place)
    }

    /// Select files of a place the viewer isn't in, or take them out. They're selected when it comes there.
    pub(crate) fn set_elsewhere(
        &mut self,
        place: &Path,
        ids: impl Iterator<Item = String>,
        on: bool,
    ) {
        self.changes += 1;
        // Here, but not in the deck: the folder has more than when the viewer read it.
        let here = self.deck.covers(&self.place, place);
        let there = match here {
            true => &mut self.ids,
            false => self.elsewhere.entry(place.to_path_buf()).or_default(),
        };
        if on {
            there.extend(ids);
        } else {
            ids.for_each(|id| {
                there.remove(&id);
            });
        }
        if here {
            self.missing = self.items.len() < self.ids.len();
        } else if there.is_empty() {
            self.elsewhere.remove(place);
        }
    }

    /// Files have other names, `(old, new)` and with their ids. The ones that were selected are. Two may have changed places, so all of them are
    /// taken out before any is put in.
    pub(crate) fn rename(&mut self, renamed: &[(PathBuf, PathBuf)], ids: &HashMap<String, String>) {
        let mut some = false;
        for set in [&mut self.ids, &mut self.left] {
            let new: Vec<String> = ids
                .iter()
                .filter(|(was, _)| set.remove(*was))
                .map(|(_, is)| is.clone())
                .collect();
            some |= !new.is_empty();
            set.extend(new);
        }
        let folder = |p: &Path| p.parent().unwrap_or(Path::new("")).to_path_buf();
        let mut new: Vec<(PathBuf, String)> = Vec::new();
        for (old, to) in renamed {
            let was = crate::app_core_impl::compare::path_id(old);
            let there = self.elsewhere.get_mut(&folder(old));
            if there.is_some_and(|set| set.remove(&was)) {
                new.extend(ids.get(&was).map(|is| (folder(to), is.clone())));
            }
        }
        some |= !new.is_empty();
        for (folder, is) in new {
            self.elsewhere.entry(folder).or_default().insert(is);
        }
        self.elsewhere.retain(|_, set| !set.is_empty());
        self.changes += u64::from(some);
    }

    /// A folder is gone, and with it the checks of files that the viewer doesn't have. Which those were.
    pub(crate) fn take_below(&mut self, folder: &Path) -> Vec<PathBuf> {
        let below = |f: &PathBuf| f.starts_with(folder);
        let places: Vec<PathBuf> = self
            .elsewhere
            .keys()
            .filter(|f| below(f))
            .cloned()
            .collect();
        let ids = places.iter().filter_map(|p| self.elsewhere.remove(p));
        // A page of a PDF isn't checked again when that comes back.
        let files = ids.flatten().filter(|id| !id.contains('\0'));
        let files: Vec<PathBuf> = files.map(PathBuf::from).collect();
        if !files.is_empty() {
            self.changes += 1;
        }
        files
    }

    /// A folder has another name, and so have the files in it.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        let ids = |ids: &mut HashSet<String>| {
            *ids = ids.drain().map(|id| m.id(&id).unwrap_or(id)).collect();
        };
        m.follow(&mut self.place);
        [&mut self.ids, &mut self.left].into_iter().for_each(ids);
        self.all.iter_mut().for_each(ids);
        for (mut folder, mut files) in std::mem::take(&mut self.elsewhere) {
            m.follow(&mut folder);
            ids(&mut files);
            self.elsewhere.entry(folder).or_default().extend(files);
        }
        self.changes += 1;
    }

    /// Select what will be in the deck in a moment.
    pub(crate) fn expect(&mut self, ids: impl Iterator<Item = String>) {
        self.ids.extend(ids);
    }

    /// These leave the deck by a command.
    pub(crate) fn leave(&mut self, ids: impl Iterator<Item = String>) {
        for id in ids {
            if self.ids.remove(&id) {
                self.left.insert(id);
            }
        }
    }

    /// The same, while the deck still has them for a moment: they don't count any more.
    pub(crate) fn leave_at(&mut self, gone: impl Iterator<Item = (usize, String)>) {
        let mut now: HashSet<usize> = self.items.iter().copied().collect();
        for (item, id) in gone {
            now.remove(&item);
            self.leave(std::iter::once(id));
        }
        self.place_at(now);
    }

    /// These come back by an undo, or because the command failed.
    pub(crate) fn come_back(&mut self, ids: impl Iterator<Item = String>) {
        for id in ids {
            if self.left.remove(&id) {
                self.ids.insert(id);
            }
        }
    }

    /// The deck is complete. What isn't in it is gone, and its name may come back on another file. A check in a folder that
    /// the deck doesn't cover stays there: the viewer may only have stopped showing what's below its own.
    pub(crate) fn settle(&mut self, id: impl Fn(usize) -> String) {
        if self.missing {
            let here = self.items.iter().map(|&i| id(i)).collect();
            let all = std::mem::replace(&mut self.ids, here);
            let (deck, place) = (self.deck, self.place.clone());
            let others = |id: &String| {
                let home = deck.home(&place, id);
                home != place && !deck.covers(&place, home)
            };
            let others: Vec<_> = all.into_iter().filter(others).collect();
            let others = others.into_iter().filter(|id| !self.ids.contains(id));
            let others: Vec<_> = others.collect();
            self.put_elsewhere(deck, &place, others.into_iter());
            self.missing = false;
        }
    }

    /// Everything that's selected in this place, in other albums of a library too, and where that is.
    pub(crate) fn all_ids(&self) -> (Deck, &Path, &HashSet<String>) {
        (self.deck, &self.place, &self.ids)
    }

    /// Selected as they were. `deck` = the ids of what's open now, for when that's the place.
    pub(crate) fn select_again<I: Iterator<Item = String>>(
        &mut self,
        (was, place): (Deck, PathBuf),
        ids: HashSet<String>,
        deck: impl FnOnce() -> I,
    ) {
        if place == self.place {
            self.ids.extend(ids);
            self.find(0, HashSet::new(), deck);
        } else {
            self.put_elsewhere(was, &place, ids.into_iter());
            // The viewer may be in one of their folders now.
            self.bring_here();
            self.find(0, self.items.iter().copied().collect(), deck);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.left.clear();
        self.ids.clear();
        self.place_at(HashSet::new());
        self.only = false;
        self.all = None;
        self.anchor = None;
    }

    /// The photos a Shift-click on `item` is about, and whether they become selected: from the last
    /// click to this one, the way that click went. Also remembers this click.
    pub(crate) fn click(
        &mut self,
        item: usize,
        through: bool,
    ) -> (std::ops::RangeInclusive<usize>, bool) {
        let from = self.anchor.filter(|_| through);
        let on = match from {
            Some(from) => self.contains(from),
            None => !self.contains(item),
        };
        self.anchor = Some(item);
        let from = from.unwrap_or(item);
        (from.min(item)..=from.max(item), on)
    }

    /// Another deck, or the same one in another order. `ids` are its photos', in order: only asked
    /// for when something is selected.
    pub(crate) fn arrive<I: Iterator<Item = String>>(
        &mut self,
        deck: Deck,
        place: &Path,
        ids: impl FnOnce() -> I,
    ) {
        if self.place == place && self.deck != deck {
            // The same folder, with what's below it now, or without. Or only some files of it.
            self.deck = deck;
            self.missing = true;
            self.bring_here();
        }
        if self.place != place {
            let left = std::mem::take(&mut self.ids);
            let was = self.place.clone();
            self.put_elsewhere(self.deck, &was, left.into_iter());
            (self.place, self.deck) = (place.to_path_buf(), deck);
            self.left.clear();
            self.bring_here();
            self.only = false;
            self.all = None;
        }
        self.anchor = None;
        if let Some(but) = &self.all {
            // The same folder or album, listed anew while it was still being read.
            let all = ids().enumerate();
            let all = all.filter(|(_, id)| !id.is_empty() && !but.contains(id));
            let (at, ids): (HashSet<_>, Vec<_>) = all.unzip();
            ids.iter().for_each(|id| _ = self.take_from_elsewhere(id));
            self.ids.extend(ids);
            self.place_at(at);
        } else {
            self.find(0, HashSet::new(), ids);
        }
    }

    /// Which of them are in the deck now. One without an id isn't.
    pub(crate) fn look_again<I: Iterator<Item = String>>(&mut self, ids: impl FnOnce() -> I) {
        self.find(0, HashSet::new(), ids);
    }

    /// Whether this place is one where nothing can be done with a selection.
    pub(crate) fn note_idle(&mut self, idle: bool) {
        if idle {
            self.idle.insert(self.place.clone());
        } else {
            self.idle.remove(&self.place);
        }
    }

    /// How many are selected here, in other albums of this library too, and in the places left
    /// behind.
    pub(crate) fn at_stake(&self) -> (usize, usize) {
        let counts = |place: &PathBuf| !self.idle.contains(place);
        let here = if counts(&self.place) {
            self.ids.len()
        } else {
            0
        };
        let elsewhere = self.elsewhere.iter().filter(|(place, _)| counts(place));
        (here, elsewhere.map(|(_, ids)| ids.len()).sum())
    }

    /// The deck has grown at its end. `ids` are the new photos', from `first` on.
    pub(crate) fn grow<I: Iterator<Item = String>>(
        &mut self,
        first: usize,
        ids: impl FnOnce() -> I,
    ) {
        if self.all.is_some() {
            let new = ids().enumerate().map(|(i, id)| (first + i, id));
            self.set(new, true);
        } else if self.missing || self.picked() {
            self.find(first, self.items.iter().copied().collect(), ids);
        }
    }

    /// The viewer has files that somebody picked, and any of them may be checked in its folder.
    fn picked(&self) -> bool {
        self.deck == Deck::Files && !self.elsewhere.is_empty()
    }

    /// The checks of all folders that the deck covers. Where they are in it turns out when it's read.
    fn bring_here(&mut self) {
        let covered = |f: &&PathBuf| self.deck.covers(&self.place, f);
        let folders: Vec<PathBuf> = self.elsewhere.keys().filter(covered).cloned().collect();
        for folder in folders {
            self.ids
                .extend(self.elsewhere.remove(&folder).into_iter().flatten());
        }
    }

    fn find<I: Iterator<Item = String>>(
        &mut self,
        first: usize,
        mut now: HashSet<usize>,
        ids: impl FnOnce() -> I,
    ) {
        let picked = self.picked();
        if picked || !self.ids.is_empty() {
            for (i, id) in ids().enumerate() {
                if picked && self.take_from_elsewhere(&id) {
                    now.insert(first + i);
                    self.ids.insert(id);
                } else if self.ids.contains(&id) {
                    now.insert(first + i);
                }
            }
        }
        self.place_at(now);
    }

    fn place_at(&mut self, now: HashSet<usize>) {
        let mut items: Vec<usize> = now.into_iter().collect();
        items.sort_unstable();
        self.missing = items.len() < self.ids.len();
        self.items = items.into();
        self.changes += 1;
    }

    /// The next selected photo from `at`, or the one before, around the ends. `None` when there's no
    /// other.
    pub fn step(&self, at: usize, back: bool) -> Option<usize> {
        let (items, n) = (&self.items, self.items.len());
        let next = if back {
            items
                .partition_point(|&i| i < at)
                .checked_sub(1)
                .unwrap_or(n.wrapping_sub(1))
        } else {
            items.partition_point(|&i| i <= at) % n.max(1)
        };
        items.get(next).copied().filter(|&i| i != at)
    }

    /// Another selected photo, in an order of its own that `seed` mixes. Going back retraces it.
    pub fn random(&self, at: usize, back: bool, seed: u64) -> Option<usize> {
        // SplitMix64: every item gets a place that has nothing to do with its number.
        let place = |item: usize| {
            let mut z = (item as u64 ^ seed).wrapping_add(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let here = place(at);
        // The nearest in that direction, around the ends.
        let far = |item: usize| match back {
            false => place(item).wrapping_sub(here),
            true => here.wrapping_sub(place(item)),
        };
        let others = self.items.iter().copied().filter(|&i| i != at);
        others.min_by_key(|&i| far(i))
    }

    /// The photos to have ready while going from one selected photo to the next: this one, `ahead`
    /// in the direction of travel, and `behind` the other way. `step` = the next one or the one
    /// before (`true`).
    pub(crate) fn window(
        &self,
        at: usize,
        ahead: usize,
        behind: usize,
        step: impl Fn(usize, bool) -> Option<usize>,
    ) -> Vec<usize> {
        let mut out = vec![at];
        for (back, count) in [(false, ahead), (true, behind)] {
            let mut here = at;
            for _ in 0..count.min(self.items.len()) {
                match step(here, back) {
                    Some(next) if !out.contains(&next) => out.push(next),
                    _ => break,
                }
                here = *out.last().expect("just pushed");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &str) -> impl Iterator<Item = String> + '_ {
        names.chars().map(String::from)
    }

    fn deck(s: &mut Selection, place: &str, names: &str) {
        s.arrive(Deck::Packed, Path::new(place), || ids(names));
    }

    fn click(s: &mut Selection, names: &str, item: usize, through: bool) {
        let (range, on) = s.click(item, through);
        let all: Vec<_> = ids(names)
            .enumerate()
            .filter(|(i, _)| range.contains(i))
            .collect();
        s.set(all.into_iter(), on);
    }

    #[test]
    fn a_selection_follows_its_photos() {
        let mut s = Selection::default();
        deck(&mut s, "a", "vwxyz");
        for item in [3, 1, 4, 3] {
            click(&mut s, "vwxyz", item, false);
        }
        assert_eq!(*s.items(), [1, 4], "w and z; y was clicked twice");
        // Sorted the other way, with w gone and something new.
        deck(&mut s, "a", "zyxqv");
        assert_eq!(*s.items(), [0]);
        assert!(s.contains(0) && !s.contains(1));
        // It comes back later, as when a folder is still loading.
        s.grow(5, || ids("rw"));
        assert_eq!(*s.items(), [0, 6]);
        s.grow(7, || -> std::iter::Empty<String> {
            panic!("nothing is missing any more")
        });
    }

    #[test]
    fn each_place_keeps_its_own() {
        let mut s = Selection::default();
        deck(&mut s, "a", "xyz");
        click(&mut s, "xyz", 1, false);
        s.only = true;
        deck(&mut s, "b", "xyz");
        assert!(
            s.is_empty() && !s.only,
            "the same names are other photos there"
        );
        click(&mut s, "xyz", 2, false);
        deck(&mut s, "a", "xyz");
        assert_eq!(*s.items(), [1]);
        s.clear();
        deck(&mut s, "b", "xyz");
        assert_eq!(*s.items(), [2]);
        deck(&mut s, "a", "xyz");
        assert!(s.is_empty(), "that one was given up");
    }

    #[test]
    fn shift_goes_on_the_way_the_last_click_went() {
        let mut s = Selection::default();
        let names = "abcdefgh";
        deck(&mut s, "a", names);
        click(&mut s, names, 5, false);
        click(&mut s, names, 2, true);
        assert_eq!(*s.items(), [2, 3, 4, 5]);
        click(&mut s, names, 3, false);
        click(&mut s, names, 4, true);
        assert_eq!(*s.items(), [2, 5], "it took 3 out, so 4 goes too");
        // Without an earlier click it's an ordinary one.
        deck(&mut s, "a", names);
        click(&mut s, names, 7, true);
        assert_eq!(*s.items(), [2, 5, 7]);
    }

    #[test]
    fn stepping_goes_around_and_starts_from_anywhere() {
        let mut s = Selection::default();
        deck(&mut s, "a", "abcdefgh");
        assert_eq!(s.step(3, false), None);
        s.set(
            [(1, "b".into()), (4, "e".into()), (6, "g".into())].into_iter(),
            true,
        );
        let next = |at| s.step(at, false).unwrap();
        let back = |at| s.step(at, true).unwrap();
        assert_eq!([next(1), next(2), next(6), next(7)], [4, 4, 1, 1]);
        assert_eq!([back(4), back(5), back(1), back(0)], [1, 4, 6, 6]);
        assert_eq!(s.window(4, 5, 2, |i, back| s.step(i, back)), [4, 6, 1]);
        assert_eq!(s.window(3, 1, 1, |i, back| s.step(i, !back)), [3, 1, 4]);
        s.set([(1, "b".into()), (6, "g".into())].into_iter(), false);
        assert_eq!(s.step(4, false), None, "the only one");
        assert_eq!(s.window(4, 5, 2, |i, back| s.step(i, back)), [4]);
        assert_eq!(s.random(4, false, 1), None);
    }

    #[test]
    fn random_goes_through_all_of_them_and_back() {
        let mut s = Selection::default();
        deck(&mut s, "a", "");
        let items: Vec<usize> = (0..40).map(|i| i * 7).collect();
        s.set(items.iter().map(|&i| (i, i.to_string())), true);
        for seed in 0..20 {
            let mut walk = vec![items[3]];
            while walk.len() < 40 {
                walk.push(s.random(*walk.last().unwrap(), false, seed).unwrap());
            }
            for pair in walk.windows(2) {
                assert_eq!(s.random(pair[1], true, seed), Some(pair[0]));
            }
            assert_ne!(walk[..5], items[3..8], "it isn't just the next one");
            walk.sort();
            assert_eq!(walk, items, "each one once");
        }
        assert!(
            s.random(5, false, 1).is_some(),
            "from one that isn't selected"
        );
        let first = |seed| s.random(items[3], false, seed);
        let varies = (1..20).any(|seed| first(seed) != first(0));
        assert!(varies, "not the same every time");
    }

    #[test]
    fn a_name_that_comes_back_on_another_file_isnt_selected() {
        let mut s = Selection::default();
        let id = |names: &'static str| move |i: usize| names[i..=i].to_string();
        deck(&mut s, "a", "xyz");
        s.set(
            [(0, "x".into()), (1, "y".into()), (2, "z".into())].into_iter(),
            true,
        );
        // x is deleted, and y disappears by itself.
        s.leave(ids("x"));
        deck(&mut s, "a", "yz");
        assert_eq!(*s.items(), [0, 1]);
        deck(&mut s, "a", "z");
        s.settle(id("z"));
        deck(&mut s, "a", "xyz");
        assert_eq!(*s.items(), [2]);
        // An undo is another matter.
        s.come_back(ids("x"));
        deck(&mut s, "a", "xyz");
        assert_eq!(*s.items(), [0, 2]);
    }
}
