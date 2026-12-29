//! Browse: the open folder's files by name, filtered and in an order of their own (task #260). The `AppCore` half is
//! `app_core_impl/browse.rs`.
//!
//! Four things that are easy to mix up are kept apart here:
//!
//! - **what's on screen** or playing, which is the viewer's, and only [`AppCore::browse_open`] changes it,
//! - **the focus**, the row the arrow keys are at,
//! - **the rows**, which are the files whose name matches, in the order Browse shows them,
//! - **what's checked**, which is [`crate::selection`]'s and stays checked when its row is filtered out.
//!
//! The deck and its order aren't touched, so Next goes where it always went. A grid and a list are two ways to draw the
//! same rows. Only names the deck has already are looked at. In memory only, like everything about viewing.
//!
//! A thread of its own does the looking ([`arrange`]), and it's only there while Browse is open. Whatever it finds for
//! an earlier question than the last one is thrown away. Until the answer is there, the old rows stay, together with the
//! deck they were made from: a row's number then may mean another file in the deck there is now.
//!
//! [`AppCore::browse_open`]: crate::AppCore::browse_open

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Weak};

use blaze_source::ItemSource;
use unicode_normalization::UnicodeNormalization;

use crate::app_core_impl::compare::item_id;

/// How the rows are ordered. Only what the names say: a size or a date would ask the disk about each file (#243).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Sort {
    pub by: SortBy,
    pub reversed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SortBy {
    /// As Next goes: folder by folder.
    #[default]
    Folder,
    /// By the file's own name, whatever folder it's in.
    Name,
}

/// How the host draws the rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Layout {
    #[default]
    List,
    Grid,
}

/// A row as it was drawn. After the rows have changed, it's nobody's any more.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct At {
    pub version: u64,
    pub row: usize,
}

/// What a host needs to draw Browse, apart from the rows themselves.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct View {
    /// Another number whenever the rows are others, or in another order.
    pub version: u64,
    pub filter: String,
    pub sort: Sort,
    pub layout: Layout,
    pub rows: usize,
    /// How many there would be without the filter.
    pub of: usize,
    /// The rows are still those from before the last change.
    pub pending: bool,
    /// The row the arrow keys are at. `None` when nothing matches.
    pub focus: Option<usize>,
    /// The row at the top of the view, for coming back to it.
    pub top: Option<usize>,
    /// How many of the rows are checked, and how many checked files the filter hides.
    pub checked: usize,
    pub checked_hidden: usize,
}

/// One row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub name: String,
    /// The folder it's in, from the open one on. Empty for a file right in it. Two files can have the same name.
    pub folder: String,
    pub checked: bool,
    /// It's the one on screen, or the one playing.
    pub here: bool,
}

/// What the filter is about. Another folder, archive or album starts without one: a filter that nobody remembers would
/// hide most of it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Place {
    pub root: PathBuf,
    /// The archive, and the folder in it.
    pub archive: Option<(PathBuf, String)>,
    pub album: Option<blaze_source::library::CollectionId>,
}

/// A file somebody was at. `item` is its number in the deck the rows are from, `id` what it's found by in another one.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Spot {
    pub item: usize,
    pub id: String,
}

/// The rows on screen, and which deck their numbers are about.
#[derive(Clone)]
pub(crate) struct Rows {
    pub items: Arc<[usize]>,
    /// Which items are among them, a bit for each.
    has: Arc<[u64]>,
    /// The deck they're from. Only held on to while Browse is open: an archive can be gigabytes.
    held: Option<Arc<dyn ItemSource>>,
    from: Weak<dyn ItemSource>,
    /// The filter they're the answer to.
    filter: String,
}

impl Rows {
    pub fn has(&self, item: usize) -> bool {
        let bits = self.has.get(item / 64).copied().unwrap_or(0);
        bits >> (item % 64) & 1 == 1
    }

    pub fn row_of(&self, item: usize) -> Option<usize> {
        self.has(item)
            .then(|| self.items.iter().position(|&i| i == item))?
    }

    pub fn from(&self, deck: &Arc<dyn ItemSource>) -> bool {
        same_deck(self.from.as_ptr(), deck)
    }

    pub fn deck(&self) -> Option<&Arc<dyn ItemSource>> {
        self.held.as_ref()
    }
}

/// Whether it's the very same deck. A deck that somebody still points at keeps its address to itself.
fn same_deck(one: *const dyn ItemSource, other: &Arc<dyn ItemSource>) -> bool {
    std::ptr::addr_eq(one, Arc::as_ptr(other))
}

#[derive(Default)]
pub struct Browse {
    pub(crate) visible: bool,
    pub(crate) place: Place,
    pub(crate) filter: String,
    pub(crate) sort: Sort,
    pub(crate) layout: Layout,
    pub(crate) rows: Option<Rows>,
    pub(crate) version: u64,
    /// The row the arrow keys are at. Kept while nothing matches, to come back to.
    pub(crate) focus: Option<Spot>,
    pub(crate) top: Option<Spot>,
    /// The last check that was clicked, for Shift.
    pub(crate) check_from: Option<Spot>,
    /// How many of the rows are checked, and what that was counted for.
    pub(crate) counted: std::cell::Cell<Option<((u64, u64), usize)>>,
    desk: Option<Desk>,
    asked: u64,
    /// The question that `rows` answers.
    answered: u64,
    /// The deck that was asked about last.
    asked_about: Option<Weak<dyn ItemSource>>,
}

impl Browse {
    pub fn pending(&self) -> bool {
        self.asked != self.answered
    }

    /// Whether the rows are for the filter as it is now. In the moment after a letter was typed they aren't, and then
    /// nothing may be done to all of them, or to one that nobody has pointed at.
    pub(crate) fn rows_match(&self) -> bool {
        self.rows.as_ref().is_some_and(|r| r.filter == self.filter)
    }

    /// Whether nobody has asked about this deck yet.
    pub(crate) fn is_new(&self, deck: &Arc<dyn ItemSource>) -> bool {
        let about = self.asked_about.as_ref();
        !about.is_some_and(|d| same_deck(d.as_ptr(), deck))
    }

    /// Another folder: only how it's shown stays.
    pub(crate) fn start_over(&mut self, place: Place) {
        self.place = place;
        self.filter.clear();
        (self.focus, self.top, self.check_from) = (None, None, None);
        self.rows = None;
        self.version += 1;
    }

    /// Have the rows made anew. `here` is the item on screen, where the focus begins.
    pub(crate) fn ask(&mut self, deck: &Arc<dyn ItemSource>, here: Option<usize>) {
        let ask = self.question(deck, here);
        self.desk.get_or_insert_with(Desk::open).ask(ask);
    }

    fn question(&mut self, deck: &Arc<dyn ItemSource>, here: Option<usize>) -> Ask {
        self.asked += 1;
        self.asked_about = Some(Arc::downgrade(deck));
        let start = || {
            let item = here.filter(|&i| i < deck.len())?;
            let id = item_id(deck.as_ref(), item);
            Some(Spot { item, id })
        };
        Ask {
            number: self.asked,
            deck: deck.clone(),
            filter: self.filter.clone(),
            sort: self.sort,
            before: self.rows.clone(),
            spots: Spots {
                focus: self.focus.clone().or_else(start),
                top: self.top.clone(),
                check_from: self.check_from.clone(),
            },
        }
    }

    /// Take the answer, if there's one to the last question. Whether the rows are others now.
    pub(crate) fn poll(&mut self) -> bool {
        let mut new = false;
        while let Some(desk) = &self.desk {
            match desk.answers.try_recv() {
                Ok(answer) => new |= self.take(answer),
                Err(TryRecvError::Empty) => break,
                // The thread has died. Nobody waits for it then, and the next question gets another one.
                Err(TryRecvError::Disconnected) => {
                    self.desk = None;
                    self.answered = self.asked;
                }
            }
        }
        new
    }

    /// The answer to a new question, for a test that wants to say when it comes.
    #[cfg(test)]
    pub(crate) fn answer_by_hand(
        &mut self,
        deck: &Arc<dyn ItemSource>,
        here: Option<usize>,
    ) -> Answer {
        let ask = self.question(deck, here);
        arrange(&mut Names::default(), &ask, || false).expect("nobody stops it")
    }

    pub(crate) fn take(&mut self, answer: Answer) -> bool {
        if answer.number != self.asked {
            return false;
        }
        self.answered = answer.number;
        // Somebody has moved meanwhile. Where they are now counts, as long as it's still there.
        let rows = &answer.rows;
        let keep = |now: Option<Spot>, asked: Option<Spot>, found: Option<Spot>| {
            let theirs = now.filter(|now| Some(now) != asked.as_ref());
            theirs.and_then(|spot| rows.find(&spot)).or(found)
        };
        self.focus = keep(self.focus.take(), answer.asked.focus, answer.found.focus);
        self.top = keep(self.top.take(), answer.asked.top, answer.found.top);
        self.check_from = keep(
            self.check_from.take(),
            answer.asked.check_from,
            answer.found.check_from,
        );
        self.rows = Some(answer.rows);
        self.version += 1;
        true
    }

    /// Something has changed while Browse is closed: the rows are made anew on coming back.
    pub(crate) fn outdated(&mut self) {
        self.asked_about = None;
    }

    /// Closed: the thread ends, and the deck may go. What was on screen stays for coming back.
    pub(crate) fn rest(&mut self) {
        self.desk = None;
        if let Some(rows) = &mut self.rows {
            rows.held = None;
        }
        if self.pending() {
            // Nobody answers that any more. It's asked again on coming back.
            self.outdated();
            self.answered = self.asked;
        }
    }

    /// Open again, with the same deck as before.
    pub(crate) fn wake(&mut self, deck: &Arc<dyn ItemSource>) {
        if let Some(rows) = self.rows.as_mut().filter(|r| r.from(deck)) {
            rows.held = Some(deck.clone());
        }
    }
}

impl Rows {
    /// Somebody's file in the deck of these rows, if it's among them.
    fn find(&self, spot: &Spot) -> Option<Spot> {
        let item = find(self.held.as_deref()?, spot)?;
        let id = spot.id.clone();
        self.has(item).then_some(Spot { item, id })
    }
}

/// Where a file is in `deck`. Mostly where it was.
pub(crate) fn find(deck: &dyn ItemSource, spot: &Spot) -> Option<usize> {
    let known = !spot.id.is_empty();
    let is = |i: &usize| item_id(deck, *i) == spot.id;
    let there = Some(spot.item).filter(|&i| i < deck.len());
    let there = there.filter(is).filter(|_| known);
    there.or_else(|| (0..deck.len()).find(is).filter(|_| known))
}

/// The thread that looks.
struct Desk {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
    /// The number of the last question, or 0 when nobody is there any more.
    last: Arc<AtomicU64>,
}

impl Desk {
    fn open() -> Self {
        let (asks, questions) = std::sync::mpsc::channel::<Ask>();
        let (reply, answers) = std::sync::mpsc::channel();
        let last = Arc::new(AtomicU64::new(0));
        let newest = last.clone();
        std::thread::spawn(move || {
            let mut names = Names::default();
            while let Ok(mut ask) = questions.recv() {
                while let Ok(newer) = questions.try_recv() {
                    ask = newer;
                }
                let stop = || newest.load(Ordering::Relaxed) != ask.number;
                let answer = arrange(&mut names, &ask, stop);
                if answer.is_some_and(|a| reply.send(a).is_err()) {
                    break;
                }
            }
        });
        Desk {
            asks,
            answers,
            last,
        }
    }

    fn ask(&self, ask: Ask) {
        self.last.store(ask.number, Ordering::Relaxed);
        let _ = self.asks.send(ask);
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.last.store(0, Ordering::Relaxed);
    }
}

struct Ask {
    number: u64,
    deck: Arc<dyn ItemSource>,
    filter: String,
    sort: Sort,
    /// What's on screen now, for finding the nearest one when a file is no longer there.
    before: Option<Rows>,
    spots: Spots,
}

/// The files somebody is at, which have to be found again among other rows.
#[derive(Clone, Default)]
pub(crate) struct Spots {
    focus: Option<Spot>,
    top: Option<Spot>,
    check_from: Option<Spot>,
}

pub(crate) struct Answer {
    number: u64,
    rows: Rows,
    asked: Spots,
    found: Spots,
}

/// The names of a deck as they're compared, one after the other, so that a letter more in the filter is a matter of
/// looking through one piece of text.
#[derive(Default)]
struct Names {
    of: Option<Weak<dyn ItemSource>>,
    text: String,
    ends: Vec<usize>,
    /// The items by name. Only made when somebody wants that order.
    by_name: Vec<usize>,
}

/// How many names go by before the thread looks whether it's still wanted.
const LOOK_UP: usize = 2048;

impl Names {
    /// Learn the names of `deck`, all of them again when it's another one. That's cheaper than finding out what's new.
    fn learn(&mut self, deck: &Arc<dyn ItemSource>, stop: &impl Fn() -> bool) -> Option<()> {
        if self
            .of
            .as_ref()
            .is_some_and(|d| same_deck(d.as_ptr(), deck))
        {
            return Some(());
        }
        self.of = None;
        self.text.clear();
        self.ends.clear();
        self.by_name.clear();
        for item in 0..deck.len() {
            fold(file_name(deck.name(item)), &mut self.text);
            self.ends.push(self.text.len());
            if item % LOOK_UP == 0 && stop() {
                return None;
            }
        }
        self.of = Some(Arc::downgrade(deck));
        Some(())
    }

    fn name(&self, item: usize) -> &str {
        let from = item.checked_sub(1).map_or(0, |i| self.ends[i]);
        &self.text[from..self.ends[item]]
    }

    fn sort(&mut self, deck: &dyn ItemSource) {
        if self.by_name.len() != self.ends.len() {
            self.by_name = (0..self.ends.len()).collect();
            // Those with the same name stay in the order of their folders.
            self.by_name.sort_by(|&a, &b| {
                let (a, b) = (file_name(deck.name(a)), file_name(deck.name(b)));
                blaze_source::order::name_cmp(a, b)
            });
        }
    }
}

/// The file's own name, without the folders in an archive.
pub(crate) fn file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Append `name` as it's compared: capitals and accents don't count. Macs and some shares store "é" as an "e" and an
/// accent after it, and a keyboard types one letter.
fn fold(name: &str, into: &mut String) {
    if name.is_ascii() {
        into.extend(name.chars().map(|c| c.to_ascii_lowercase()));
    } else {
        let accent = |c: &char| ('\u{300}'..='\u{36f}').contains(c);
        into.extend(
            name.nfd()
                .filter(|c| !accent(c))
                .flat_map(char::to_lowercase),
        );
    }
}

/// Which rows there are for a question, in which order, and where the focus is among them. `None`: nobody wants to know
/// any more.
fn arrange(names: &mut Names, ask: &Ask, stop: impl Fn() -> bool) -> Option<Answer> {
    let deck = &ask.deck;
    names.learn(deck, &stop)?;
    let mut filter = String::new();
    fold(&ask.filter, &mut filter);
    // Every word has to be in the name, wherever it is.
    let words: Vec<&str> = filter.split_whitespace().collect();

    let count = names.ends.len();
    let mut has = vec![0u64; count.div_ceil(64)];
    for item in 0..count {
        let name = names.name(item);
        if words.iter().all(|w| name.contains(w)) {
            has[item / 64] |= 1 << (item % 64);
        }
        if item % LOOK_UP == 0 && stop() {
            return None;
        }
    }
    let matches = |i: &usize| has[i / 64] >> (i % 64) & 1 == 1;
    let mut items: Vec<usize> = match ask.sort.by {
        SortBy::Folder => (0..count).filter(matches).collect(),
        SortBy::Name => {
            names.sort(deck.as_ref());
            names.by_name.iter().copied().filter(matches).collect()
        }
    };
    if ask.sort.reversed {
        items.reverse();
    }
    let rows = Rows {
        items: items.into(),
        has: has.into(),
        held: Some(deck.clone()),
        from: Arc::downgrade(deck),
        filter: ask.filter.clone(),
    };
    if stop() {
        return None;
    }
    let (spots, before) = (&ask.spots, ask.before.as_ref());
    let near = |spot: &Option<Spot>| settle(&rows, spot.as_ref()?, before);
    let found = Spots {
        focus: near(&spots.focus),
        top: near(&spots.top),
        // With Shift that's the end of a range, so only the very file will do.
        check_from: spots.check_from.as_ref().and_then(|c| rows.find(c)),
    };
    Some(Answer {
        number: ask.number,
        asked: spots.clone(),
        found,
        rows,
    })
}

/// Where somebody is after the rows have changed: at the same file, or at the nearest one that's still there.
fn settle(rows: &Rows, was: &Spot, before: Option<&Rows>) -> Option<Spot> {
    let deck = rows.deck()?;
    if rows.items.is_empty() {
        return Some(was.clone()); // to come back to
    }
    // In the same deck a number is enough. A photo library may not have said yet which photo that is.
    let same = before.is_some_and(|b| b.from(deck) && b.has(was.item));
    if same && rows.has(was.item) {
        return Some(was.clone());
    }
    if let Some(there) = rows.find(was) {
        return Some(there);
    }
    let item = before
        .and_then(|before| neighbour(rows, was, before))
        .unwrap_or_else(|| {
            // It isn't known what was beside it. In the folder, this one comes next.
            let next = (was.item..deck.len()).find(|&i| rows.has(i));
            next.or_else(|| (0..was.item).rev().find(|&i| rows.has(i)))
                .unwrap_or(rows.items[0])
        });
    let id = item_id(deck.as_ref(), item);
    Some(Spot { item, id })
}

/// The next row after `was`, as they were `before`, that's still there, or else the one before it.
fn neighbour(rows: &Rows, was: &Spot, before: &Rows) -> Option<usize> {
    let at = before.row_of(was.item)?;
    let (back, on) = (
        before.items[..at].iter().rev(),
        before.items[at + 1..].iter(),
    );
    let mut near = on.chain(back);
    if before.from(rows.deck()?) {
        return near.copied().find(|&i| rows.has(i));
    }
    let (old, new) = (before.deck()?, rows.deck()?);
    let ids: HashMap<String, usize> = rows
        .items
        .iter()
        .map(|&i| (item_id(new.as_ref(), i), i))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    near.find_map(|&i| ids.get(&item_id(old.as_ref(), i)).copied())
}

/// The rows from one to another, whichever comes first.
pub(crate) fn between(one: usize, other: usize) -> Range<usize> {
    one.min(other)..one.max(other) + 1
}
