//! Browse: folders and files by name, filtered and in an order of their own (task #260). The `AppCore` half is
//! `app_core_impl/browse.rs`, and [`crate::browse_folder`] is what's listed: the viewer's deck, or a folder that Browse
//! went to by itself.
//!
//! Four things that are easy to mix up are kept apart here:
//!
//! - **what's on screen** or playing, which is the viewer's, and only opening something changes it. Going from folder
//!   to folder doesn't (the owner, 2026-12-28),
//! - **the focus**, the row the arrow keys are at,
//! - **the rows**, which are the folders and files whose name matches, in the order Browse shows them,
//! - **what's checked**, which is [`crate::selection`]'s and stays checked when its row is filtered out.
//!
//! The deck and its order aren't touched, so Next goes where it always went. A grid and a list are two ways to draw the
//! same rows. In memory only, like everything about viewing.
//!
//! A thread of its own does the looking ([`arrange`]), and it's only there while Browse is open. Whatever it finds for
//! an earlier question than the last one is thrown away. Until the answer is there, the old rows stay, together with the
//! listing they were made from: a row's number then may mean another file in the one there is now.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Weak};

use blaze_source::ItemSource;
use unicode_normalization::UnicodeNormalization;

use crate::browse_folder::{Listing, Parts, Reading, Trouble};
use crate::browse_picks::{carry, Many};
use crate::media::{Counts, Media, Types};
use crate::text_file::beside::{in_their_folders, Here};

/// How the rows are ordered. By size and by date need to know about every file, which macOS and Windows say together with
/// the names. Elsewhere the rows stay as they were until all of them have been asked about.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Sort {
    pub by: SortBy,
    pub reversed: bool,
}

impl Sort {
    /// The order that the settings have, by its name there. A name nobody knows is the usual order.
    pub fn kept(settings: &crate::settings::Settings) -> Sort {
        let by = SortBy::ALL
            .into_iter()
            .find(|by| by.name() == settings.browse_sort);
        Sort {
            by: by.unwrap_or_default(),
            reversed: settings.browse_sort_reversed,
        }
    }
}

impl SortBy {
    const ALL: [SortBy; 5] = [
        SortBy::Folder,
        SortBy::Name,
        SortBy::Size,
        SortBy::Modified,
        SortBy::Kind,
    ];

    /// What it's called in the settings. The usual order has no name there, so its line isn't written.
    pub fn name(self) -> &'static str {
        match self {
            SortBy::Folder => "",
            SortBy::Name => "name",
            SortBy::Size => "size",
            SortBy::Modified => "modified",
            SortBy::Kind => "kind",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SortBy {
    /// As Next goes: folder by folder.
    #[default]
    Folder,
    /// By the file's own name, whatever folder it's in.
    Name,
    /// The smallest first, or the largest with `reversed`. Folders go by name: their size isn't known.
    Size,
    /// The oldest first, or the newest with `reversed`.
    Modified,
    /// Photos together, then videos, and so on, and among those the JPEGs together. Folders go by name.
    Kind,
}

impl SortBy {
    pub(crate) fn needs_facts(self) -> bool {
        matches!(self, SortBy::Size | SortBy::Modified)
    }
}

/// How the host draws the rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Layout {
    #[default]
    List,
    Grid,
}

impl Layout {
    /// How large the pictures can be, in points: the height of a row's in the list, and the longer side in the grid. No
    /// larger than tiles are made for a screen with two pixels to a point.
    pub fn sizes(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Layout::List => 16.0..=64.0,
            Layout::Grid => 48.0..=(crate::thumbs::THUMB_EDGE / 2) as f32,
        }
    }

    /// The size until somebody chooses another. Every system's own file browser has another idea of it.
    pub fn usual_size(self) -> f32 {
        match (self, cfg!(target_os = "macos")) {
            (Layout::List, true) => 30.0,
            (Layout::Grid, true) => 92.0,
            (Layout::List, false) => 16.0,
            (Layout::Grid, false) => 128.0,
        }
    }

    /// The next size for the keys, larger or smaller, from any size there is. The usual ones are among them.
    pub(crate) fn next_size(self, from: f32, larger: bool) -> f32 {
        let steps: &[f32] = match self {
            Layout::List => &[16.0, 20.0, 24.0, 30.0, 40.0, 52.0, 64.0],
            Layout::Grid => &[48.0, 64.0, 92.0, 128.0, 160.0, 192.0, 224.0, 256.0],
        };
        let next = match larger {
            true => steps.iter().find(|&&s| s > from),
            false => steps.iter().rev().find(|&&s| s < from),
        };
        next.copied().unwrap_or(from)
    }

    /// The nearest size there is, in whole points. `None` for what isn't a number.
    pub(crate) fn nearest_size(self, size: f32) -> Option<f32> {
        let sizes = self.sizes();
        (!size.is_nan()).then(|| size.round().clamp(*sizes.start(), *sizes.end()))
    }
}

/// A row as it was drawn. After the rows have changed, it's nobody's any more.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct At {
    pub version: u64,
    pub row: usize,
}

/// A file or folder whose name somebody is typing ([`browse_named`](crate::app_core::AppCore::browse_named)).
#[derive(Clone, Debug)]
pub struct Named {
    pub(crate) path: PathBuf,
    pub(crate) folder: bool,
    /// What it was when the field opened. Another file can take its place while somebody types, and that one keeps its name.
    pub(crate) asked: crate::file_stamp::Asked,
}

impl PartialEq for Named {
    fn eq(&self, other: &Self) -> bool {
        (&self.path, self.folder) == (&other.path, other.folder)
    }
}

impl Eq for Named {}

impl std::hash::Hash for Named {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (&self.path, self.folder).hash(state);
    }
}

impl Named {
    pub fn is_folder(&self) -> bool {
        self.folder
    }

    /// The name it has.
    pub fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
    }
}

/// What a host needs to draw Browse, apart from the rows themselves.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct View {
    /// The checked files are listed ([`AppCore::browse_checked`]).
    pub is_checked_list: bool,
    /// Another number whenever the rows are others, or in another order.
    pub version: u64,
    pub filter: String,
    /// The types of files that are listed, or none for all of them. Folders always are, or nobody could go on from here.
    pub types: Types,
    /// How many files of each type there'd be without any filter.
    pub counts: Counts,
    pub sort: Sort,
    pub layout: Layout,
    /// How large the pictures are in each layout, in points.
    pub list_size: f32,
    pub grid_size: f32,
    pub rows: usize,
    /// How many of them are folders. They're before the files next to them, in every order.
    pub folders: usize,
    /// How many rows there would be without the filter.
    pub of: usize,
    /// All files are listed, also those that Blaze can't show ([`browse_set_all_files`](crate::AppCore::browse_set_all_files)). `None`: what's listed is only what the
    /// viewer has, so there are no others.
    pub all_files: Option<bool>,
    /// What to say in place of the rows when there are none, or "".
    pub empty: String,
    /// And with it a button that lists all files: there are some.
    pub offers_all_files: bool,
    /// The folder on disk that's listed. `None`: everything the viewer has open.
    pub folder: Option<PathBuf>,
    /// What that's called, for a heading: the folder, the archive, or the album.
    pub title: String,
    /// Another number whenever a check may have come or gone, for a host that keeps a list of them.
    pub checks: u64,
    /// The folder hasn't been read yet, so there's nothing to show at all.
    pub reading: bool,
    /// Why there's nothing to show, in words for people.
    pub trouble: Option<String>,
    /// It's on a network drive that isn't connected, and this address brings it back, folder and all.
    pub connect: Option<String>,
    /// It's because the system, or the person, doesn't let Blaze look in there. On the Mac that can be changed in the
    /// settings.
    pub not_allowed: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub can_go_up: bool,
    /// The rows are still those from before the last change.
    pub pending: bool,
    /// The row the arrow keys are at. `None` when nothing matches. It's the one that's selected, unless there are several.
    pub focus: Option<usize>,
    /// How many rows are selected, and another number with every change of which ([`Row::selected`]).
    pub selected: usize,
    pub selection: u64,
    /// What the button says that opens the selected folder or files, or the listed folder, and whether it can.
    pub opens: String,
    pub can_view: bool,
    /// What to say in the line below the list instead of the numbers: the name that's being typed. "" for nothing.
    pub typed: String,
    /// The row at the top of the view, for coming back to it.
    pub top: Option<usize>,
    /// The keys are Browse's: the arrows move the focus, and Return opens it.
    pub has_keys: bool,
    /// How many of the rows are checked, and how many checked files of what's listed the filter hides.
    pub checked: usize,
    pub checked_hidden: usize,
    /// What's on screen isn't among the rows. [`browse_show_current`](crate::AppCore::browse_show_current) goes there.
    pub viewer_is_elsewhere: bool,
}

/// One row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub name: String,
    /// A folder to go into, which can't be checked.
    pub is_folder: bool,
    /// The folder it's in, from the open one on. Empty for a file right in it. Two files can have the same name.
    pub folder: String,
    /// It's what the next command is about. There can be several.
    pub selected: bool,
    pub checked: bool,
    /// It's the one on screen, or the one playing.
    pub here: bool,
    /// How many open folders it's in, for a list that shows what's in a folder below it.
    pub depth: usize,
    /// A folder that's open like that.
    pub is_open: bool,
    /// A file that others are packed in. It has no picture of its own, only an icon.
    pub is_archive: bool,
    /// A file that Blaze can't show. It has the system's icon, and the viewer leaves it out.
    pub is_other: bool,
}

/// What's listed. Another folder, archive or album starts without a filter: one that nobody remembers would hide most
/// of it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) enum Place {
    /// Everything the viewer has open: an archive, an album, a list of files, or a folder with all that's below it.
    #[default]
    Deck,
    /// A folder on disk, with its subfolders.
    Folder(PathBuf),
    /// A folder in the archive that's open, by its made-up path ([`packed_folder`](crate::packed_folder)). It's a kind of its own, so that whatever is done with folders on
    /// a disk leaves it alone without having to think of it (task #422).
    Packed(PathBuf),
    /// All checked files on disk, from whichever folders (the owner, 2026-12-29). It has an entry of its own in the sidebar.
    Checked,
}

impl Place {
    /// For what's done with files on disk, each in its own folder: the one that's listed. The checked ones have none in common, so it's empty.
    pub(crate) fn on_disk(&self) -> Option<&Path> {
        match self {
            Place::Folder(folder) => Some(folder),
            Place::Checked => Some(Path::new("")),
            Place::Deck | Place::Packed(_) => None,
        }
    }
}

/// What the viewer has open.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Viewing {
    pub root: PathBuf,
    /// The archive, and the folder in it.
    pub archive: Option<(PathBuf, String)>,
    pub album: Option<blaze_source::library::CollectionId>,
}

/// Where somebody was: a file or a folder. `entry` is its number in the listing the rows are from, `id` what it's found
/// by in another one.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Spot {
    pub entry: usize,
    pub id: String,
}

/// A place somebody has been to, as they left it, for Back and Forward.
#[derive(Clone, Default)]
pub(crate) struct Stop {
    pub place: Place,
    pub filter: String,
    pub focus: Option<Spot>,
    pub top: Option<Spot>,
    /// The folders that were open in the list.
    pub open: BTreeSet<PathBuf>,
    /// The selected rows, by what they're known by, if there were several.
    pub picks: Vec<String>,
}

/// How far back Back goes.
const STOPS: usize = 100;

/// The rows on screen, and which listing their numbers are about.
#[derive(Clone)]
pub(crate) struct Rows {
    pub entries: Arc<[usize]>,
    /// How many of them are folders.
    pub folders: usize,
    /// How many are files that Blaze can't show.
    pub others: usize,
    /// The first one that the filter is about, and that isn't only there for what's in it.
    first: Option<usize>,
    /// The row of each entry, or [`NO_ROW`]. Somebody who holds an arrow asks with every photo.
    places: Arc<[u32]>,
    /// Which entries are among them, a bit for each.
    has: Arc<[u64]>,
    /// The listing they're from. Only held on to while Browse is open: an archive can be gigabytes.
    held: Option<Listing>,
    from: Weak<dyn ItemSource>,
    /// The filter they're the answer to.
    filter: String,
    types: Types,
    pub counts: Counts,
}

impl Rows {
    pub fn has(&self, entry: usize) -> bool {
        let bits = self.has.get(entry / 64).copied().unwrap_or(0);
        bits >> (entry % 64) & 1 == 1
    }

    pub fn row_of(&self, entry: usize) -> Option<usize> {
        let row = self.places.get(entry).filter(|&&row| row != NO_ROW)?;
        Some(*row as usize)
    }

    /// The row to begin at.
    pub fn first(&self) -> usize {
        self.first.and_then(|e| self.row_of(e)).unwrap_or(0)
    }

    /// Whether they're from the listing with these files.
    pub fn from(&self, files: &Arc<dyn ItemSource>) -> bool {
        same_deck(self.from.as_ptr(), files)
    }

    pub fn listing(&self) -> Option<&Listing> {
        self.held.as_ref()
    }
}

/// Whether it's the very same deck. A deck that somebody still points at keeps its address to itself.
fn same_deck(one: *const dyn ItemSource, other: &Arc<dyn ItemSource>) -> bool {
    std::ptr::addr_eq(one, Arc::as_ptr(other))
}

/// Which rows there were, and which item was on screen.
pub(crate) type Seen = (u64, u64, Option<usize>);

/// The files of a listing, and what's known about each of its entries.
pub(crate) type Known = (Weak<dyn ItemSource>, Arc<[crate::browse_tiles::Facts]>);

#[cfg(test)]
pub(crate) type ReadFolder = Arc<
    dyn Fn(
            &std::path::Path,
            crate::scan::Shown,
            &std::sync::atomic::AtomicBool,
        ) -> crate::browse_folder::Read
        + Send
        + Sync,
>;

impl Browse {
    /// As somebody left it: the layout and the order are from the settings. Everything else begins anew with every start.
    pub fn kept(settings: &crate::settings::Settings) -> Browse {
        Browse {
            layout: match settings.browse_grid {
                true => Layout::Grid,
                false => Layout::List,
            },
            sort: Sort::kept(settings),
            comes_back: settings.browse_open,
            ..Browse::default()
        }
    }
}

#[derive(Default)]
pub struct Browse {
    pub(crate) visible: bool,
    /// It was open at the end of the last time, and nobody has opened a folder yet.
    pub(crate) comes_back: bool,
    /// What the viewer had open when Browse last looked.
    pub(crate) viewing: Viewing,
    pub(crate) place: Place,
    /// Somebody has gone to another folder than the viewer's. Then Browse stays there, whatever the viewer opens.
    pub(crate) strayed: bool,
    /// What's in `place`, for a folder on disk. Names only, so it's kept while Browse is closed.
    pub(crate) listing: Option<Listing>,
    pub(crate) reading: Option<Reading>,
    /// All names in the archive that's listed.
    pub(crate) names: Option<crate::packed_folder::Names>,
    /// The folders that are open in the list, and what's in each folder that was read.
    pub(crate) open: BTreeSet<PathBuf>,
    pub(crate) parts: Parts,
    /// One was opened or closed since the folder was read.
    pub(crate) opened: bool,
    pub(crate) trouble: Option<Trouble>,
    /// What was wrong the last time, while the folder is read again ([`Self::says_trouble`]).
    pub(crate) trouble_before: Option<Trouble>,
    /// Sizes and dates of all files of a listing that came without them, and which that is.
    pub(crate) known: Option<Known>,
    /// Those on their way, and the files they're about.
    pub(crate) asking: Option<crate::browse_tiles::Asking>,
    pub(crate) asking_about: Option<Weak<dyn ItemSource>>,
    /// The folders beside the rows.
    pub(crate) tree: Option<crate::app_core_impl::browse_tree::BrowseTree>,
    /// The folder may have changed since it was read.
    pub(crate) stale: bool,
    /// The viewer is still reading the folder that Browse went to together with it. What it finds isn't news.
    pub(crate) arriving: bool,
    pub(crate) back: Vec<Stop>,
    pub(crate) forward: Vec<Stop>,
    /// How a folder is read, for a test about one that never answers.
    #[cfg(test)]
    pub(crate) read: Option<ReadFolder>,
    pub(crate) filter: String,
    /// Which types are listed. It stays from folder to folder, as the order does.
    pub(crate) types: Types,
    pub(crate) sort: Sort,
    pub(crate) layout: Layout,
    pub(crate) rows: Option<Rows>,
    pub(crate) version: u64,
    /// The row the arrow keys are at. Kept while nothing matches, to come back to.
    pub(crate) focus: Option<Spot>,
    /// The selected row has gone, and nobody has chosen another: a filter hides it, or another program has taken the file away. Then nothing is selected, because a
    /// command like Delete would be about something that nobody has chosen, a whole folder perhaps. It's selected again as soon as it's back.
    pub(crate) left: Option<Left>,
    /// What was selected went by a command of Blaze's own, which is done. Then the next row is selected, so that somebody can go on. Only until the rows are
    /// without it, or it's back, or something else is selected: what happens to a file of that name later isn't ours.
    pub(crate) ours: Option<Ours>,
    /// What was last copied or cut here, to tell it from another program's files at a Paste.
    pub(crate) copied: Vec<PathBuf>,
    /// With All Files on, it's exactly those, also when the list shows something else at the Paste.
    pub(crate) copied_along: crate::quick_sort::Along,
    pub(crate) picks: crate::browse_picks::Picks,
    /// The viewer still shows what's in this archive, and it has been deleted from here. It has no row in the tree any more.
    pub(crate) lost_archive: Option<PathBuf>,
    /// The question on screen is whether these files go to the Trash.
    pub(crate) to_trash: Option<(Vec<PathBuf>, Vec<PathBuf>, crate::file_stamp::Asked)>,
    /// An arrow was pressed while the rows were still those from before the last letter. The file it leads to is shown when
    /// the new ones are there.
    pub(crate) looks_soon: bool,
    /// The same for Return in the filter, which opens what was found.
    pub(crate) opens_soon: bool,
    /// The name somebody is typing, to go to it.
    pub(crate) typing: crate::app_core_impl::browse_type::Typing,
    /// The last key press meant something here, so nobody else may take it for theirs.
    pub(crate) took_key: bool,
    /// Where Browse begins with nothing open, when the folder before it isn't there. Nobody has chosen any of them.
    pub(crate) else_begins: Vec<PathBuf>,
    /// A file that was opened and plays once it's on screen, and what was there before.
    pub(crate) plays: Option<(String, Option<usize>)>,
    /// What the photo is found by that was on screen when Browse last looked.
    pub(crate) on_screen_id: Option<String>,
    /// The focus was on the photo on screen, and that has gone to one that isn't listed. It's still at this row, and goes
    /// on from there.
    pub(crate) waits_at: Option<String>,
    /// Whether the photo on screen isn't among the rows, and what that was found out for.
    pub(crate) away: std::cell::Cell<Option<(Seen, bool)>>,
    pub(crate) top: Option<Spot>,
    /// Several files are being opened together, and Browse goes to them. Where somebody was when they did that.
    pub(crate) viewed: bool,
    pub(crate) viewed_from: Option<Stop>,
    /// The folders, or folders and files, that somebody has opened together, in their order. Empty for anything else that's in the viewer.
    pub(crate) together: Vec<PathBuf>,
    /// For which of those the list has its folders open ([`is_nested`](Self::is_nested)).
    pub(crate) nested_for: Vec<PathBuf>,
    /// How many of them weren't there any more when the list was read last.
    pub(crate) nested_gone: usize,
    /// Those that were viewed together when somebody left their list, and which folders were open in it then.
    pub(crate) nested_left: Option<(Vec<PathBuf>, BTreeSet<PathBuf>)>,
    /// Where the viewer's files are from, for that deck.
    pub(crate) deck_from:
        std::cell::RefCell<Option<crate::app_core_impl::browse_viewing::DeckFrom>>,
    /// What was selected here, once the rows are there.
    pub(crate) picks_wanted: Option<Vec<String>>,
    /// What somebody wants to type a name for. The host asks for its row ([`crate::AppCore::browse_name_now`]).
    pub(crate) name_wanted: Option<String>,
    /// What the host moves with every photo that goes by, and that it has moved something since it last had a whole view.
    pub(crate) follow: Follow,
    pub(crate) eye: crate::app_core_impl::browse_tree::Eye,
    pub(crate) followed: bool,
    /// For which of the selection's `changes` the checked files were listed last, and the folder that all of them are below.
    pub(crate) checked_at: Option<u64>,
    pub(crate) checked_below: PathBuf,
    pub(crate) checked_folders: usize,
    /// Shift-V has opened Browse for them, so it puts it away again.
    pub(crate) for_checked: bool,
    /// Where the photo on screen was found last. The next one is mostly beside it.
    pub(crate) near: std::cell::Cell<usize>,
    /// The row of the folder around the photo on screen: for which rows, for photos of which folder, and which one it is.
    #[allow(clippy::type_complexity)]
    pub(crate) around: std::cell::RefCell<Option<(u64, std::path::PathBuf, Option<usize>)>>,
    /// The item that the host last marked as the one on screen.
    pub(crate) on_screen: (u64, Option<usize>),
    /// The last check that was clicked, for Shift.
    pub(crate) check_from: Option<Spot>,
    /// How many files and folders are selected, for the menus, and what that was counted for.
    pub(crate) picked_rows: std::cell::Cell<Option<PickedRows>>,
    /// How many files are checked, and what that was counted for.
    pub(crate) counted: std::cell::Cell<Option<((u64, u64), Checked)>>,
    desk: Option<Desk>,
    asked: u64,
    /// The question that `rows` answers.
    answered: u64,
    /// The files that were asked about last.
    asked_about: Option<Weak<dyn ItemSource>>,
    /// The viewer's deck, when Browse last looked.
    seen: Option<Weak<dyn ItemSource>>,
    pub(crate) tiles: crate::browse_tiles::Tiles,
    pub(crate) counts: crate::browse_counts::FolderCounts,
    pub(crate) sizes: crate::folder_size::FolderSizes,
    pub(crate) address: crate::address::Bar,
    /// A file that somebody opened, and that may be a text whatever its name is.
    pub(crate) looking: Option<crate::text_file::proven::Looking>,
    /// Somebody has just come to a file whose name says nothing, and since when. It's looked into if they stay.
    pub(crate) lands: Option<(PathBuf, std::time::Instant)>,
    /// What Space comes to next.
    pub(crate) ahead: Option<crate::app_core_impl::browse_ahead::Ahead>,
    /// Backspace was pressed last, and not Space.
    pub(crate) goes_back: bool,
    /// Its last press was taken by the list. If it's held, the viewer goes on.
    pub(crate) step_key: Option<crate::blaze_key::BlazeKey>,
    pub(crate) watch: crate::app_core_impl::browse_watch::Watch,
    pub(crate) has_keys: bool,
    /// How many tiles there are side by side in the grid.
    pub(crate) columns: usize,
    /// What was to be listed when the folder was read, such as archives.
    pub(crate) shown: Option<crate::scan::Shown>,
}

/// What moves while somebody holds a key and photos go by (the owner, 2026-12-29). Small enough to ask for with every frame, so
/// that nothing else has to be made anew: no rows, no panels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Follow {
    /// Of which rows. A host that has others shown does nothing with it.
    pub version: u64,
    /// The row of the photo on screen. `None`: it isn't listed.
    pub here: Option<usize>,
    /// The row that's selected, if it's one. It goes along with the photo when it was on that.
    pub focus: Option<usize>,
}

/// An entry that isn't listed.
const NO_ROW: u32 = u32::MAX;

/// How many of the listed files are checked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Checked {
    pub rows: usize,
    pub hidden: usize,
}

impl Browse {
    /// Folders that are viewed together are the rows of the list, with what's in them below (the owner, 2026-12-30: "showing all the files nested in their folders kind
    /// of makes sense"). Side by side there's no room for that, so the grid has all of their pictures.
    pub(crate) fn is_nested(&self) -> bool {
        self.place == Place::Deck && !self.together.is_empty() && self.layout == Layout::List
    }

    /// The folder that's read for the list, and "" where it's put together from several: then each file is in its own.
    pub(crate) fn reads(&self) -> Option<&Path> {
        match &self.place {
            Place::Folder(folder) => Some(folder),
            Place::Deck if self.is_nested() => Some(Path::new("")),
            Place::Deck | Place::Packed(_) | Place::Checked => None,
        }
    }

    /// The folder in the open archive that's listed, by its made-up path.
    pub(crate) fn packed(&self) -> Option<&Path> {
        match &self.place {
            Place::Packed(folder) => Some(folder),
            _ => None,
        }
    }

    /// As [`Place::on_disk`], for what's listed now.
    pub(crate) fn on_disk(&self) -> Option<&Path> {
        self.reads().or_else(|| self.place.on_disk())
    }

    pub fn pending(&self) -> bool {
        self.arranging() || self.reading.is_some() || self.asking.is_some()
    }

    /// Why there's nothing to list. While the folder is read again, that's what was wrong before: a press on the button under the words gives the window the focus,
    /// the folder is read again for that, and the button has to be there still when the mouse lets go (Armin, 2027-01-02).
    pub(crate) fn says_trouble(&self) -> Option<Trouble> {
        let before = self.trouble_before.filter(|_| self.reading.is_some());
        self.trouble.or(before)
    }

    /// Whether the rows are being made.
    pub(crate) fn arranging(&self) -> bool {
        self.asked != self.answered
    }

    /// Whether the rows are for the filter as it is now. In the moment after a letter was typed they aren't, and then
    /// nothing may be done to all of them, or to one that nobody has pointed at.
    pub(crate) fn rows_match(&self) -> bool {
        let now = (self.filter.as_str(), self.types);
        (self.rows.as_ref()).is_some_and(|r| (r.filter.as_str(), r.types) == now)
    }

    /// The sizes and dates that were asked for, if they're about these files.
    pub(crate) fn known_about(
        &self,
        files: &Arc<dyn ItemSource>,
    ) -> Option<Arc<[crate::browse_tiles::Facts]>> {
        let (of, facts) = self.known.as_ref()?;
        same_deck(of.as_ptr(), files).then(|| facts.clone())
    }

    /// Whether the sizes and dates on their way are about these files. There may be others by now.
    pub(crate) fn asks_about(&self, files: &Arc<dyn ItemSource>) -> bool {
        let about = self.asking_about.as_ref();
        self.asking.is_some() && about.is_some_and(|a| same_deck(a.as_ptr(), files))
    }

    /// Whether nobody has asked about these files yet.
    pub(crate) fn is_new(&self, deck: &Arc<dyn ItemSource>) -> bool {
        let about = self.asked_about.as_ref();
        !about.is_some_and(|d| same_deck(d.as_ptr(), deck))
    }

    /// Whether the viewer has another deck than the last time. Asked once for each.
    pub(crate) fn viewer_has_news(&mut self, deck: &Arc<dyn ItemSource>) -> bool {
        let seen = self.seen.as_ref();
        let new = !seen.is_some_and(|d| same_deck(d.as_ptr(), deck));
        if new {
            self.seen = Some(Arc::downgrade(deck));
        }
        new
    }

    /// Another place, as it was left or for the first time. Only how the rows are shown and ordered stays.
    pub(crate) fn go(&mut self, stop: Stop) {
        if self.is_nested() && self.nested_for == self.together {
            self.nested_left = Some((self.together.clone(), self.open.clone()));
        }
        self.place = stop.place;
        self.filter = stop.filter;
        (self.focus, self.top, self.check_from) = (stop.focus, stop.top, None);
        self.left = None;
        self.picks.one(None);
        self.picks_wanted = Some(stop.picks).filter(|p| !p.is_empty());
        (self.rows, self.listing, self.reading, self.trouble) = (None, None, None, None);
        self.trouble_before = None;
        (self.known, self.asking, self.waits_at) = (None, None, None);
        (self.open, self.parts, self.opened) = (stop.open, Parts::new(), false);
        self.nested_for.clear();
        self.stale = matches!(self.place, Place::Folder(_) | Place::Packed(_));
        self.version += 1;
        (self.looks_soon, self.opens_soon) = (false, false);
        self.else_begins.clear();
        self.never_mind_the_rows();
    }

    /// Nobody wants the rows any more that were asked for: they're of the last place, or of a folder that's gone. The same
    /// files are asked about again when they come back.
    pub(crate) fn never_mind_the_rows(&mut self) {
        self.asked += 1;
        self.answered = self.asked;
        self.asked_about = None;
    }

    /// Files have other names, by their old ids. Whoever is at one stays at it.
    pub(crate) fn rename(&mut self, new: &HashMap<String, String>) {
        let spots = [
            &mut self.focus,
            &mut self.top,
            &mut self.check_from,
            &mut self.picks.anchor,
        ];
        let spots = spots.into_iter().flatten().map(|s| &mut s.id);
        let ids = [&mut self.on_screen_id, &mut self.waits_at]
            .into_iter()
            .flatten();
        let stops = self.back.iter_mut().chain(&mut self.forward);
        let stops = stops
            .flat_map(|s| [&mut s.focus, &mut s.top])
            .flatten()
            .map(|s| &mut s.id);
        for id in spots.chain(ids).chain(stops) {
            if let Some(is) = new.get(id) {
                *id = is.clone();
            }
        }
        let stops = self.back.iter_mut().chain(&mut self.forward);
        let stops = stops.chain(&mut self.viewed_from);
        for id in stops.flat_map(|s| &mut s.picks) {
            if let Some(is) = new.get(id) {
                *id = is.clone();
            }
        }
    }

    /// A folder has another name. Whoever is in it, at it, or could go back to it, still is and can.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        let inside = matches!(&self.place, Place::Folder(f) if m.path(f).is_some());
        let place = |p: &mut Place| {
            if let Place::Folder(folder) = p {
                m.follow(folder);
            }
        };
        let folders = |open: &mut BTreeSet<PathBuf>| {
            *open = std::mem::take(open)
                .into_iter()
                .map(|f| m.path(&f).unwrap_or(f))
                .collect();
        };
        place(&mut self.place);
        folders(&mut self.open);
        let together = self.together.iter_mut().chain(&mut self.nested_for);
        let mut moved = false;
        together.for_each(|f| moved |= m.follow(f));
        if let Some((left, open)) = &mut self.nested_left {
            left.iter_mut().for_each(|f| _ = m.follow(f));
            folders(open);
        }
        let stops = self.back.iter_mut().chain(&mut self.forward);
        for stop in stops.chain(&mut self.viewed_from) {
            place(&mut stop.place);
            folders(&mut stop.open);
            [&mut stop.focus, &mut stop.top]
                .into_iter()
                .flatten()
                .for_each(|s| m.follow_id(&mut s.id));
            stop.picks.iter_mut().for_each(|id| m.follow_id(id));
        }
        let spots = [
            &mut self.focus,
            &mut self.top,
            &mut self.check_from,
            &mut self.picks.anchor,
        ];
        spots
            .into_iter()
            .flatten()
            .for_each(|s| m.follow_id(&mut s.id));
        let ids = [&mut self.on_screen_id, &mut self.waits_at]
            .into_iter()
            .flatten();
        ids.for_each(|id| m.follow_id(id));
        self.lost_archive.iter_mut().for_each(|a| _ = m.follow(a));
        if inside || moved && self.is_nested() {
            // What's listed has the old paths, and a click on one would lead nowhere.
            let stop = self.stop();
            self.go(stop);
        }
        self.stale = self.reads().is_some();
    }

    /// Where somebody is now, for coming back.
    pub(crate) fn stop(&self) -> Stop {
        Stop {
            place: self.place.clone(),
            filter: self.filter.clone(),
            focus: self.focus.clone(),
            top: self.top.clone(),
            open: self.open.clone(),
            picks: self.picked_ids(),
        }
    }

    fn picked_ids(&self) -> Vec<String> {
        let listing = self.rows.as_ref().and_then(|r| r.listing());
        let many = self.picks.many.as_ref();
        let ids = many
            .zip(listing)
            .map(|(many, listing)| many.set.iter().map(|&e| listing.id(e)));
        // Those that were to be selected as soon as they're there.
        let wanted = || self.picks_wanted.iter().flatten().cloned().collect();
        ids.map_or_else(wanted, Iterator::collect)
    }

    /// Leave this place for another one. Back comes back here.
    pub(crate) fn leave_a_trail(&mut self) {
        if self.back.len() == STOPS {
            self.back.remove(0);
        }
        self.back.push(self.stop());
        self.forward.clear();
    }

    /// Have the rows made anew. `here` is the entry on screen, where the focus begins.
    pub(crate) fn ask(&mut self, listing: &Listing, here: Option<usize>) {
        let ask = self.question(listing, here);
        self.desk.get_or_insert_with(Desk::open).ask(ask);
    }

    fn question(&mut self, listing: &Listing, here: Option<usize>) -> Ask {
        self.asked += 1;
        self.asked_about = Some(Arc::downgrade(&listing.files));
        let start = || {
            let entry = here.filter(|&e| e < listing.len())?;
            let id = listing.id(entry);
            Some(Spot { entry, id })
        };
        Ask {
            number: self.asked,
            listing: listing.clone(),
            filter: self.filter.clone(),
            types: self.types,
            sort: self.sort,
            folder_sizes: match self.sort.by {
                SortBy::Size => self.sizes.all(),
                _ => HashMap::new(),
            },
            before: self.rows.clone(),
            spots: Spots {
                many: self.picks.many.clone(),
                picks: self.picks.changes,
                focus: (self.focus.clone()).or_else(|| start().filter(|_| !self.picks.none)),
                left: self.left.clone().filter(|_| self.focus.is_none()),
                ours: self.ours.clone(),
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
        let ask = self.question(&Listing::of_deck(deck), here);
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
        self.left = answer.found.left.filter(|_| self.focus.is_none());
        self.picks.none |= self.left.is_some(); // nor is it the photo on screen
        self.top = keep(self.top.take(), answer.asked.top, answer.found.top);
        self.check_from = keep(
            self.check_from.take(),
            answer.asked.check_from,
            answer.found.check_from,
        );
        // Somebody may have selected others meanwhile.
        let many = match self.picks.changes == answer.asked.picks {
            true => answer.found.many,
            false => (self.picks.many.as_ref()).map(|m| {
                let set = carry(&m.set, self.rows.as_ref(), rows, |_| true);
                Arc::new(Many::of(set, rows))
            }),
        };
        // Somebody has come back here, and several were selected when they left.
        let wanted = self.picks_wanted.take().filter(|_| many.is_none());
        let again = wanted.zip(rows.listing()).map(|(ids, listing)| {
            let ids: std::collections::HashSet<String> = ids.into_iter().collect();
            let there = rows
                .entries
                .iter()
                .copied()
                .filter(|&e| ids.contains(&listing.id(e)));
            Arc::new(Many::of(there.collect(), rows))
        });
        let many = many.or(again);
        self.picks.anchor = self.picks.anchor.take().and_then(|a| rows.find(&a));
        self.picks.base = many.as_ref().map(|m| m.set.clone()).unwrap_or_default();
        if let Some(many) = &many {
            let is = |e: usize| many.set.contains(&e);
            if !self.focus.as_ref().is_some_and(|f| is(f.entry)) {
                let first = rows.entries.iter().copied().find(|&e| is(e));
                let id = |entry| Some(rows.held.as_ref()?.id(entry));
                let first = first.and_then(|entry| {
                    Some(Spot {
                        entry,
                        id: id(entry)?,
                    })
                });
                self.focus = first.or(self.focus.take());
            }
        }
        // None of several is left. The row that the arrows go on from isn't what somebody has chosen, not even when it was one of them, and it doesn't come back alone when
        // they're all listed again (task #414).
        let same = self.picks.changes == answer.asked.picks;
        let several = answer.asked.many.is_some() && many.as_ref().is_none_or(|m| m.set.is_empty());
        let ours = answer.asked.ours.as_ref().is_some_and(|o| o.all);
        if same && several && !ours {
            let near = self.focus.take();
            let near = near.or_else(|| Some(self.left.take()?.near));
            let was = Spot {
                entry: 0,
                id: "\0".into(), // it isn't waited for
            };
            self.left = near.map(|near| Left {
                was,
                folder: None,
                near,
            });
            self.picks.none = true;
        }
        let selected = self.focus.as_ref().map(|f| &f.id);
        // Good for the one time that it isn't listed any more. If it's still there after the folder was read again, something has its name, and whatever happens to that
        // isn't Blaze's doing.
        let read = !self.stale && self.reading.is_none() && answer.asked.ours.is_some();
        self.ours.take_if(|o| read || Some(&o.id) != selected);
        // Down to one, that's the focus.
        self.picks.many = many.filter(|m| m.set.len() > 1);
        self.picks.changes += 1;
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
        (self.reading, self.asking) = (None, None);
        if self.packed().is_some() {
            // Those hold on to the archive, which can be gigabytes, and the viewer may open something else meanwhile.
            (self.listing, self.parts, self.stale) = (None, Parts::new(), true);
            self.names = None;
        }
        if let Some(rows) = &mut self.rows {
            rows.held = None;
        }
        if self.pending() {
            // Nobody answers that any more. It's asked again on coming back.
            self.outdated();
            self.answered = self.asked;
        }
    }

    /// Open again, with the same files as before.
    pub(crate) fn wake(&mut self, listing: &Listing) {
        if let Some(rows) = self.rows.as_mut().filter(|r| r.from(&listing.files)) {
            rows.held = Some(listing.clone());
        }
    }
}

impl Rows {
    /// Where somebody was, in the listing of these rows, if it's among them.
    pub(crate) fn find(&self, spot: &Spot) -> Option<Spot> {
        let entry = find(self.held.as_ref()?, spot)?;
        let id = spot.id.clone();
        self.has(entry).then_some(Spot { entry, id })
    }
}

/// Where a file or folder is in `listing`. Mostly where it was.
pub(crate) fn find(listing: &Listing, spot: &Spot) -> Option<usize> {
    if spot.id.is_empty() {
        return None;
    }
    let is = |e: &usize| listing.has_id(*e, &spot.id);
    let there = Some(spot.entry).filter(|&e| e < listing.len()).filter(is);
    there.or_else(|| (0..listing.len()).find(is))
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
    listing: Listing,
    filter: String,
    types: Types,
    sort: Sort,
    /// How large the folders are, as far as that's known. Only for sorting by it.
    folder_sizes: HashMap<PathBuf, u64>,
    /// What's on screen now, for finding the nearest one when a file is no longer there.
    before: Option<Rows>,
    spots: Spots,
}

/// Where somebody is, which has to be found again among other rows.
#[derive(Clone, Default)]
pub(crate) struct Spots {
    /// The selected rows, if there are several, and which change of them that was.
    many: Option<Arc<Many>>,
    picks: u64,
    focus: Option<Spot>,
    left: Option<Left>,
    ours: Option<Ours>,
    top: Option<Spot>,
    check_from: Option<Spot>,
}

/// What a command of Blaze's own has taken away: the row that the arrows go on from, or all the selected ones.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Ours {
    pub id: String,
    pub all: bool,
}

/// What's selected, and for which rows, selection and checks.
type PickedRows = ((u64, u64, u64), crate::command_target::Rows);

/// A selected row that has gone.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Left {
    pub was: Spot,
    /// Whether it was a folder. A file that gets its name later isn't it.
    pub folder: Option<bool>,
    /// What's at its place now, for the arrow keys to go on from.
    pub near: Spot,
}

pub(crate) struct Answer {
    number: u64,
    rows: Rows,
    asked: Spots,
    found: Spots,
}

/// The names of a listing as they're compared, one after the other, so that a letter more in the filter is a matter of
/// looking through one piece of text.
#[derive(Default)]
struct Names {
    of: Option<Weak<dyn ItemSource>>,
    text: String,
    ends: Vec<usize>,
    /// The type of each entry, `None` for a folder.
    media: Vec<Option<Media>>,
    counts: Counts,
    /// The entries by name, folders first. Only made when somebody wants that order.
    by_name: Vec<usize>,
}

/// How many names go by before the thread looks whether it's still wanted.
const LOOK_UP: usize = 2048;

impl Names {
    /// Learn the names of `listing`, all of them again when it's another one. That's cheaper than finding out what's new.
    fn learn(&mut self, listing: &Listing, stop: &impl Fn() -> bool) -> Option<()> {
        if self
            .of
            .as_ref()
            .is_some_and(|d| same_deck(d.as_ptr(), &listing.files))
        {
            return Some(());
        }
        self.of = None;
        self.text.clear();
        self.ends.clear();
        self.by_name.clear();
        self.media.clear();
        self.counts = Counts::default();
        // A caption in the list is there as one of the other files, whatever its ending.
        let files = || (0..listing.len()).filter(|&e| listing.item(e).is_some());
        // Whoever read the folder has said whose they are, with all of it in view. Where nobody has, it's by the names that are listed.
        let texts = match listing.others && listing.theirs.is_none() {
            true => {
                let folder = |e: usize| listing.above.as_ref().and_then(|above| above[e]);
                in_their_folders(files().map(|e| (e, folder(e), listing.name(e))))
            }
            false => HashMap::new(),
        };
        for entry in 0..listing.len() {
            let item = listing.item(entry);
            let by_names = || texts.get(&entry) == Some(&Here::Sidecar);
            let aside = listing.is_theirs(entry).unwrap_or_else(by_names);
            let media = item.map(|i| match aside || listing.is_other(entry) {
                true => Media::Other,
                false => Media::of(listing.files.as_ref(), i),
            });
            if let Some(media) = media {
                self.counts[media as usize] += 1;
            }
            self.media.push(media);
            fold(&listing.shown_name(entry), &mut self.text);
            self.ends.push(self.text.len());
            if entry % LOOK_UP == 0 && stop() {
                return None;
            }
        }
        self.of = Some(Arc::downgrade(&listing.files));
        Some(())
    }

    fn name(&self, entry: usize) -> &str {
        let from = entry.checked_sub(1).map_or(0, |e| self.ends[e]);
        &self.text[from..self.ends[entry]]
    }

    fn sort(&mut self, listing: &Listing) {
        if self.by_name.len() != self.ends.len() {
            self.by_name = (0..self.ends.len()).collect();
            if listing.has_pages() {
                return; // "Page iv" is where it is in the document
            }
            let name = |entry: usize| file_name(listing.name(entry));
            // The folders of a listing are in this order already. Files with the same name stay in the order of their
            // folders.
            let files = &mut self.by_name[listing.folders.len()..];
            files.sort_by(|&a, &b| blaze_source::order::name_cmp(name(a), name(b)));
        }
    }
}

/// The file's own name, without the folders in an archive.
pub(crate) fn file_name(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Append `name` as it's compared: capitals and accents don't count. Macs and some shares store "é" as an "e" and an
/// accent after it, and a keyboard types one letter.
pub(crate) fn fold(name: &str, into: &mut String) {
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
    let listing = &ask.listing;
    names.learn(listing, &stop)?;
    let mut filter = String::new();
    fold(&ask.filter, &mut filter);
    // Every word has to be in the name, wherever it is.
    let words: Vec<&str> = filter.split_whitespace().collect();

    let count = names.ends.len();
    let mut has = vec![0u64; count.div_ceil(64)];
    for entry in 0..count {
        let name = names.name(entry);
        let wanted = ask.types.is_empty() || names.media[entry].is_none_or(|m| ask.types.has(m));
        if wanted && words.iter().all(|w| name.contains(w)) {
            has[entry / 64] |= 1 << (entry % 64);
        }
        if entry % LOOK_UP == 0 && stop() {
            return None;
        }
    }
    // A file in an open folder needs that folder above it, whatever it's called.
    let by_itself = has.clone();
    if listing.above.is_some() {
        for entry in 0..count {
            let mut at = Some(entry).filter(|e| has[e / 64] >> (e % 64) & 1 == 1);
            while let Some(folder) = at.and_then(|e| listing.above(e)) {
                has[folder / 64] |= 1 << (folder % 64);
                at = Some(folder);
            }
        }
    }
    let matches = |e: &usize| has[e / 64] >> (e % 64) & 1 == 1;
    let mut entries: Vec<usize> = match ask.sort.by {
        SortBy::Folder => (0..count).filter(matches).collect(),
        _ => {
            names.sort(listing);
            names.by_name.iter().copied().filter(matches).collect()
        }
    };
    // Folders stay on top, whichever way the names go.
    let folders = entries.partition_point(|&e| e < listing.folders.len());
    let (of_folders, of_files) = entries.split_at_mut(folders);
    let known = |e: usize| listing.facts_of(e).unwrap_or_default();
    match ask.sort.by {
        SortBy::Folder | SortBy::Name if ask.sort.reversed => {
            of_folders.reverse();
            of_files.reverse();
        }
        SortBy::Folder | SortBy::Name => {}
        SortBy::Size => {
            let size = |e: usize| {
                let folder = listing.folder(e)?;
                folder.size.or(ask.folder_sizes.get(folder.at()).copied())
            };
            by_fact(of_folders, ask.sort.reversed, size);
            by_fact(of_files, ask.sort.reversed, |e| known(e).size);
        }
        SortBy::Modified => {
            by_fact(of_folders, ask.sort.reversed, |e| known(e).modified);
            by_fact(of_files, ask.sort.reversed, |e| known(e).modified);
        }
        SortBy::Kind => {
            let kind = |e: usize| Some((names.media[e], alike(listing.name(e))));
            by_fact(of_files, ask.sort.reversed, kind);
        }
    }
    if listing.above.is_some() {
        entries = below_their_folders(listing, &entries);
    }
    let fits = |e: usize| by_itself[e / 64] >> (e % 64) & 1 == 1;
    let first = entries.iter().copied().find(|&e| fits(e));
    let mut places = vec![NO_ROW; count];
    for (row, &entry) in entries.iter().enumerate() {
        places[entry] = row as u32;
    }
    let rows = Rows {
        first,
        places: places.into(),
        others: (entries.iter())
            .filter(|&&e| names.media[e] == Some(Media::Other))
            .count(),
        entries: entries.into(),
        folders,
        has: has.into(),
        held: Some(listing.clone()),
        from: Arc::downgrade(&listing.files),
        filter: ask.filter.clone(),
        types: ask.types,
        counts: names.counts,
    };
    if stop() {
        return None;
    }
    let (spots, before) = (&ask.spots, ask.before.as_ref());
    let near = |spot: &Option<Spot>| settle(&rows, spot.as_ref()?, before);
    // Somebody is looking for something else now. If what was selected isn't that, the rows begin at the top.
    let asked = |b: &Rows| b.filter == ask.filter && b.types == ask.types;
    let new = !(ask.filter.is_empty() && ask.types.is_empty()) && !before.is_some_and(asked);
    let known = |s: &Spot| before.is_some_and(|b| b.from(&listing.files) && b.has(s.entry));
    let place = |s: &Spot| known(s).then_some(s.entry).or_else(|| find(listing, s));
    let strayed = |s: &Spot| new && !place(s).is_some_and(fits);
    let (focus, left) = selected_after(&rows, spots, before, fits);
    let was = spots.focus.as_ref();
    let begins = was.is_some_and(strayed) && first.is_some();
    let found = Spots {
        top: near(&spots.top).filter(|_| !begins),
        focus,
        left,
        ours: None,
        many: (spots.many.as_ref())
            .map(|m| Arc::new(Many::of(carry(&m.set, before, &rows, fits), &rows))),
        picks: spots.picks,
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

/// The same entries, but what's in an open folder comes right after it. Among those of one folder the order stays.
fn below_their_folders(listing: &Listing, entries: &[usize]) -> Vec<usize> {
    let mut inside: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for &entry in entries {
        inside.entry(listing.above(entry)).or_default().push(entry);
    }
    let mut rows = Vec::with_capacity(entries.len());
    // Those still to come, the next one last.
    let mut next = inside.remove(&None).unwrap_or_default();
    next.reverse();
    while let Some(entry) = next.pop() {
        rows.push(entry);
        next.extend(inside.remove(&Some(entry)).into_iter().flatten().rev());
    }
    rows
}

/// A file's ending, the same for two that mean the same.
fn alike(name: &str) -> String {
    let ending = crate::media::ending(name).to_ascii_lowercase();
    match ending.as_str() {
        "jpeg" | "jpe" => "jpg".into(),
        "tiff" => "tif".into(),
        "heif" | "hif" => "heic".into(),
        "stp" => "step".into(),
        _ => ending,
    }
}

/// Put what's in the order of names in the order of something else. The same size or date leaves two in the order of their
/// names, either way round, and those that nothing is known about come last.
fn by_fact<T: Ord>(entries: &mut [usize], reversed: bool, fact: impl Fn(usize) -> Option<T>) {
    use std::cmp::Ordering;
    let mut known: Vec<_> = entries.iter().map(|&e| (fact(e), e)).collect();
    known.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) if reversed => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
    });
    for (entry, (_, there)) in entries.iter_mut().zip(known) {
        *entry = there;
    }
}

/// The number of a file or folder that will be listed soon. The thread that sorts once counted down from it, one by one, looking for a neighbour: it never came
/// to an end, and Browse couldn't sort, filter or go anywhere any more (Armin, 2026-12-30).
pub(crate) const NOT_YET: usize = usize::MAX;

/// What's selected after the rows have changed, or what was. The same file or folder, if it's still listed for itself and not only for what's in it. Another one only
/// when Blaze itself has taken this one away: whoever deletes one after the other goes on with the next.
fn selected_after(
    rows: &Rows,
    spots: &Spots,
    before: Option<&Rows>,
    fits: impl Fn(usize) -> bool,
) -> (Option<Spot>, Option<Left>) {
    let Some(was) = (spots.focus.as_ref()).or(spots.left.as_ref().map(|l| &l.was)) else {
        return (None, None);
    };
    let near = spots.left.as_ref().map_or(was, |l| &l.near);
    let (Some(listing), Some(near)) = (rows.listing(), settle(rows, near, before)) else {
        return (None, None);
    };
    // Nothing is listed, or it isn't yet, and then it's waited for.
    if spots.focus.is_some() && (rows.entries.is_empty() || was.entry == NOT_YET) {
        return (rows.find(was).or(Some(was.clone())), None);
    }
    let same = before.is_some_and(|b| b.from(&listing.files) && b.has(was.entry));
    // A folder with the name that a file had is something else, and Delete would take all that's in it.
    let folder = match (&spots.focus, &spots.left) {
        (None, Some(left)) => left.folder,
        _ => before.and_then(|b| b.listing()).and_then(|l| {
            let known = was.entry < l.len() && l.has_id(was.entry, &was.id);
            known.then(|| l.folder(was.entry).is_some())
        }),
    };
    let same_kind = |s: &Spot| folder.is_none_or(|f| f == listing.folder(s.entry).is_some());
    let there = match same && spots.focus.is_some() && rows.has(was.entry) {
        true => Some(was.clone()),
        false => rows.find(was).filter(same_kind),
    };
    if let Some(there) = there.filter(|s| fits(s.entry)) {
        return (Some(there), None);
    }
    // What isn't a file on disk can't be told apart like this: a photo that has left the library has done so in the library.
    let on_disk = Path::new(&was.id).is_absolute();
    let found = find(listing, was).map(|entry| Spot {
        entry,
        id: was.id.clone(),
    });
    let gone = !found.as_ref().is_some_and(same_kind);
    let ours = spots.ours.as_ref().is_some_and(|o| o.id == was.id);
    if spots.focus.is_some() && gone && (!on_disk || ours) {
        return (Some(near), None);
    }
    let was = was.clone();
    (None, Some(Left { was, folder, near }))
}

/// Where somebody is after the rows have changed: at the same file or folder, or at the nearest one that's still there.
fn settle(rows: &Rows, was: &Spot, before: Option<&Rows>) -> Option<Spot> {
    let listing = rows.listing()?;
    if rows.entries.is_empty() {
        return Some(was.clone()); // to come back to
    }
    // In the same listing a number is enough. A photo library may not have said yet which photo that is.
    let same = before.is_some_and(|b| b.from(&listing.files) && b.has(was.entry));
    if same && rows.has(was.entry) {
        return Some(was.clone());
    }
    if let Some(there) = rows.find(was) {
        return Some(there);
    }
    // A folder that was made a moment ago isn't listed yet. It's waited for, and nothing beside it takes its place.
    if was.entry == NOT_YET {
        return Some(was.clone());
    }
    let entry = before
        .and_then(|before| neighbour(rows, was, before))
        .unwrap_or_else(|| {
            // It isn't known what was beside it. In the folder, this one comes next.
            let next = (was.entry..listing.len()).find(|&e| rows.has(e));
            let before = 0..was.entry.min(listing.len());
            next.or_else(|| before.rev().find(|&e| rows.has(e)))
                .unwrap_or(rows.entries[0])
        });
    let id = listing.id(entry);
    Some(Spot { entry, id })
}

/// The next row after `was`, as they were `before`, that's still there, or else the one before it.
fn neighbour(rows: &Rows, was: &Spot, before: &Rows) -> Option<usize> {
    let at = before.row_of(was.entry)?;
    let (back, on) = (
        before.entries[..at].iter().rev(),
        before.entries[at + 1..].iter(),
    );
    let mut near = on.chain(back);
    let (old, new) = (before.listing()?, rows.listing()?);
    if before.from(&new.files) {
        return near.copied().find(|&e| rows.has(e));
    }
    let ids: HashMap<String, usize> = rows
        .entries
        .iter()
        .map(|&e| (new.id(e), e))
        .filter(|(id, _)| !id.is_empty())
        .collect();
    near.find_map(|&e| ids.get(&old.id(e)).copied())
}

/// The rows from one to another, whichever comes first.
pub(crate) fn between(one: usize, other: usize) -> Range<usize> {
    one.min(other)..one.max(other) + 1
}
