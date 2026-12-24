//! Changing someone's photo library (task #258): the `AppCore` half of [`crate::library_change`].
//!
//! Nothing on screen waits for the library. Its answer may take a while, because macOS asks about some
//! changes, and it may never come. So a photo leaves the deck the way any photo does that's gone
//! (`poll_library_changes`), and the answer only brings the message and the way back.

use super::*;
use crate::library_change::{AlbumChoice, AlbumChosen, Answer, Change, Changed, Choosing, PhotoId};
use crate::library_tree::{title, LibraryTree};
use crate::library_view::{Again, Asked, Loaded, PhotoLibrary, Rest};
use blaze_source::library::CollectionId;
use std::collections::HashSet;

/// Undo waits for a change that's under way, or something older would be undone instead. Not for
/// longer than this: the library may never answer.
const UNDO_WAITS: Duration = Duration::from_secs(10);

impl Asked {
    /// These are no longer in the album on screen. When that's all this was to do, it's done.
    pub(super) fn note_gone(&mut self, left: &HashSet<Arc<str>>) {
        let Change::Delete { photos } = &self.change else {
            return; // the others say more than that, such as the places for Undo
        };
        if photos.iter().all(|id| left.contains(id)) {
            let (tx, answer) = std::sync::mpsc::channel();
            let photos = photos.clone();
            let _ = tx.send(Answer::Done(Changed {
                photos,
                ..Changed::default()
            }));
            self.answer = answer;
        }
    }
}

impl AppCore {
    /// A photo library is on screen, and it can be changed.
    pub fn library_can_change(&self) -> bool {
        let view = self.library_view.as_ref();
        self.source.remote() && view.is_some_and(|v| v.library.can_change())
    }

    /// The photos a command is about: the selected ones, or the one on screen, and whether they can
    /// all be called photos.
    fn library_photos(&self, selected: bool) -> (Vec<PhotoId>, bool) {
        let items = match selected {
            true => self.selection.items().to_vec(),
            // What's on screen may have left the deck already.
            false if self.next_not_shown_yet() => Vec::new(),
            false => self.displayed_item.into_iter().collect(),
        };
        let gone = self.library_view.as_ref().map(|v| &v.gone);
        let there = |i: &usize| !gone.is_some_and(|g| g.contains(i));
        let items: Vec<_> = items.into_iter().filter(there).collect();
        let photos = items.iter().all(|&i| !self.item_is_video(i));
        let ids = items.iter().filter_map(|&i| self.source.stable_id(i));
        match self.library_can_change() {
            true => (ids.map(Into::into).collect(), photos),
            false => (Vec::new(), true),
        }
    }

    /// Whether photos can be put into `album` and taken out again.
    pub fn album_takes_photos(&self, album: &CollectionId) -> bool {
        let tree = self.library_view.as_ref().map(|v| &v.tree);
        tree.and_then(|t| t.get(album))
            .is_some_and(|c| c.takes_photos)
    }

    /// Whether [`remove_from_album`](Self::remove_from_album) means anything here.
    pub fn in_an_album_that_can_change(&self) -> bool {
        let here = self.library_view.as_ref().and_then(|v| v.current.as_ref());
        self.library_can_change() && here.is_some_and(|c| self.album_takes_photos(c))
    }

    /// What people call it.
    pub fn album_name(&self, album: &CollectionId) -> String {
        let tree = self.library_view.as_ref().map(|v| &v.tree);
        tree.and_then(|t| t.get(album)).map_or(String::new(), title)
    }

    pub fn add_to_album(&mut self, album: &CollectionId, selected: bool) {
        let CollectionId::Album(to) = album else {
            return;
        };
        let (photos, plain) = self.library_photos(selected);
        let to = to.clone();
        self.change_library(Change::Add { photos, to }, self.album_name(album), plain);
    }

    /// The album that number key stands for, if the library still has it.
    pub fn album_of_slot(&self, slot: u8) -> Option<CollectionId> {
        let id = self.settings.album_slots.get(usize::from(slot))?;
        let album = CollectionId::Album(id.as_str().into());
        self.album_takes_photos(&album).then_some(album)
    }

    /// A number key, in a library. Without an album yet, it asks for one.
    pub(super) fn add_to_album_slot(&mut self, slot: u8, selected: bool) {
        match self.album_of_slot(slot) {
            Some(album) => self.add_to_album(&album, selected),
            None => self.choose_album(Some(slot), selected),
        }
    }

    /// Bring up the list of albums, for these photos.
    pub fn choose_album(&mut self, slot: Option<u8>, selected: bool) {
        let (photos, plain) = self.library_photos(selected);
        if photos.is_empty() {
            return;
        }
        if let Some(view) = &mut self.library_view {
            view.choosing = Some(Choosing {
                photos,
                plain,
                slot,
            });
            let kind = contract::DialogKind::ChooseAlbum;
            self.effects.push(contract::CoreEffect::ShowDialog(kind));
        }
    }

    /// How many photos the list is for, and the number key it's for as well.
    pub fn choosing_for(&self) -> (usize, String) {
        let choosing = self.library_view.as_ref().and_then(|v| v.choosing.as_ref());
        choosing.map_or((0, String::new()), |c| {
            let key = |slot| self.shortcut_for(Action::QuickSort(slot));
            (c.photos.len(), c.slot.map_or(String::new(), key))
        })
    }

    /// The albums photos can go into, in the library's own order.
    pub fn album_choices(&self) -> Vec<AlbumChoice> {
        let Some(tree) = self.library_view.as_ref().map(|v| &v.tree) else {
            return Vec::new();
        };
        let key = |id: &str| {
            let slot = self.settings.album_slots.iter().position(|s| s == id);
            let slot = slot.and_then(|s| u8::try_from(s).ok());
            slot.map_or(String::new(), |s| self.shortcut_for(Action::QuickSort(s)))
        };
        let albums = tree.all().filter(|(c, _)| c.takes_photos);
        let choice = |(c, inside): (&blaze_source::library::Collection, Vec<String>)| {
            let CollectionId::Album(id) = &c.id else {
                return None;
            };
            Some(AlbumChoice {
                id: id.clone(),
                title: title(c),
                inside: inside.join(" / "),
                key: key(id),
            })
        };
        albums.filter_map(choice).collect()
    }

    pub(super) fn album_chosen(&mut self, chosen: AlbumChosen) {
        self.effects.push(contract::CoreEffect::CloseDialog);
        let Some(view) = &mut self.library_view else {
            return;
        };
        let (Some(choosing), library) = (view.choosing.take(), view.library.clone()) else {
            return;
        };
        let (change, album) = match chosen {
            AlbumChosen::Album(to) => {
                let album = self.album_name(&CollectionId::Album(to.clone()));
                if let Some(slot) = choosing.slot {
                    self.set_album_slot(slot, &to);
                }
                let photos = choosing.photos;
                (Change::Add { photos, to }, album)
            }
            AlbumChosen::New(title) => {
                let title = title.trim().to_string();
                if title.is_empty() {
                    return;
                }
                let photos = choosing.photos;
                (
                    Change::NewAlbum {
                        title: title.clone(),
                        photos,
                    },
                    title,
                )
            }
        };
        let place = Some(self.undo_stack.reserve());
        self.ask_library(library, change, album, choosing.plain, place);
        if let Some(asked) = self.library_changes.last_mut() {
            asked.slot = choosing.slot;
        }
    }

    /// From now on, that number key adds to `album`. No other key does.
    fn set_album_slot(&mut self, slot: u8, album: &str) {
        self.settings.give_album_key(usize::from(slot), album);
        if self.persist_prefs {
            self.settings.save();
        }
    }

    /// Without photos it's an empty album.
    pub fn new_album(&mut self, title: &str, with_photos: bool, selected: bool) {
        let title = title.trim().to_string();
        if !self.library_can_change() {
            return;
        }
        let (mut photos, plain) = self.library_photos(selected);
        if !with_photos {
            photos.clear();
        }
        let Some(library) = self.library_view.as_ref().map(|v| v.library.clone()) else {
            return;
        };
        if title.is_empty() {
            return;
        }
        let name = title.clone();
        let place = Some(self.undo_stack.reserve());
        self.ask_library(
            library,
            Change::NewAlbum { title, photos },
            name,
            plain,
            place,
        );
    }

    /// An empty album, which that number key adds to once it's there.
    pub fn new_album_for_key(&mut self, slot: u8, title: &str) {
        let asked = self.library_changes.len();
        self.new_album(title, false, false);
        if let Some(asked) = self.library_changes.get_mut(asked) {
            asked.slot = Some(slot);
        }
    }

    /// Out of the album on screen. The photos stay in the library.
    pub fn remove_from_album(&mut self, selected: bool) {
        let here = self.library_view.as_ref().and_then(|v| v.current.clone());
        let Some(CollectionId::Album(from)) = here else {
            return;
        };
        let album = CollectionId::Album(from.clone());
        if !self.library_can_change() {
            return;
        }
        if !self.album_takes_photos(&album) {
            let name = self.album_name(&album);
            self.show_toast(&format!("{name} can't be changed"));
            return;
        }
        let (photos, plain) = self.library_photos(selected);
        self.change_library(
            Change::TakeOut { photos, from },
            self.album_name(&album),
            plain,
        );
    }

    /// A favorite, or no longer one. For several: when all of them are, none is afterwards.
    pub fn toggle_favorite(&mut self, selected: bool) {
        let on = match selected {
            true => {
                let items = self.selection.items();
                !items.iter().all(|&i| self.is_favorite(i))
            }
            false => !self.displayed_item.is_some_and(|i| self.is_favorite(i)),
        };
        let (photos, plain) = self.library_photos(selected);
        self.change_library(Change::Favorite { photos, on }, String::new(), plain);
    }

    /// The delete key (task #258, the owner's decision): in an album someone made it only takes the
    /// photo out of that. Anywhere else it's the library's.
    pub(super) fn delete_in_library(&mut self) {
        let here = self.library_view.as_ref().and_then(|v| v.current.as_ref());
        match here {
            Some(CollectionId::Album(_)) => self.remove_from_album(false),
            _ => self.delete_from_library(false),
        }
    }

    /// What the delete commands do in a photo library that can be changed, for the menus: Delete, Delete
    /// Immediately and Delete Selected. Empty where one would only repeat the first. `None` = they're
    /// about files.
    pub fn delete_titles(&self) -> Option<[&'static str; 3]> {
        const ALL: &str = "Delete from Library…";
        const SELECTED: &str = "Delete Selected from Library…";
        if !self.library_can_change() {
            return None;
        }
        let here = self.library_view.as_ref().and_then(|v| v.current.as_ref());
        Some(match here {
            Some(CollectionId::Album(_)) => ["Remove from Album", ALL, SELECTED],
            _ => [ALL, "", SELECTED],
        })
    }

    /// To Recently Deleted. The library asks first.
    pub fn delete_from_library(&mut self, selected: bool) {
        let (photos, plain) = self.library_photos(selected);
        self.change_library(Change::Delete { photos }, String::new(), plain);
    }

    pub fn is_favorite(&self, item: usize) -> bool {
        let Some(known) = self.source.library_item(item) else {
            return false;
        };
        let since = self
            .library_view
            .as_ref()
            .and_then(|v| v.favorites.get(&known.id));
        since.copied().unwrap_or(known.favorite)
    }

    /// A command. It can be undone when it's done, in the order the commands were given.
    fn change_library(&mut self, change: Change, album: String, photos: bool) {
        let library = self.library_view.as_ref().map(|v| v.library.clone());
        let Some(library) = library.filter(|_| !change.photos().is_empty()) else {
            return;
        };
        let place = Some(self.undo_stack.reserve());
        self.ask_library(library, change, album, photos, place);
    }

    pub(super) fn ask_library(
        &mut self,
        library: Arc<dyn PhotoLibrary>,
        change: Change,
        album: String,
        photos: bool,
        undo_place: Option<u64>,
    ) {
        if let (Change::TakeOut { photos, .. } | Change::Delete { photos }, Some(view)) =
            (&change, &mut self.library_view)
        {
            view.leaving.extend(photos.iter().cloned());
        }
        let (tx, answer) = std::sync::mpsc::channel();
        let wake = self.library_view.as_ref().map(|v| v.wake.clone());
        let reply = move |answer| {
            if let (Ok(()), Some(wake)) = (tx.send(answer), wake) {
                wake();
            }
        };
        library.change(change.clone(), Box::new(reply));
        self.library_changes.push(Asked {
            library,
            change,
            album,
            photos,
            answer,
            since: self.now,
            slot: None,
            undo_place,
        });
    }

    /// A change is under way that Undo would be about.
    pub(super) fn library_change_due(&self) -> bool {
        self.library_changes.iter().any(|asked| {
            let waited = self.now.saturating_duration_since(asked.since);
            !matches!(asked.change, Change::Delete { .. }) && waited < UNDO_WAITS
        })
    }

    /// What the library has said about the changes it was asked for.
    pub(super) fn poll_library_answers(&mut self) {
        let mut at = 0;
        while at < self.library_changes.len() {
            let answer = match self.library_changes[at].answer.try_recv() {
                Ok(answer) => answer,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    at += 1;
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Answer::Failed("no answer".into())
                }
            };
            let asked = self.library_changes.remove(at);
            self.library_answered(asked, answer);
        }
    }

    fn library_answered(&mut self, asked: Asked, answer: Answer) {
        let Asked {
            library,
            change,
            album,
            photos,
            undo_place,
            slot,
            ..
        } = asked;
        let icon = match undo_place {
            Some(_) => ToastIcon::None,
            None => ToastIcon::Undo,
        };
        let Answer::Done(did) = answer else {
            if let Some(place) = undo_place {
                self.undo_stack.settle(place, None);
            }
            if let Some(view) = &mut self.library_view {
                for id in change.photos() {
                    view.leaving.remove(&id);
                }
            }
            if let Answer::Failed(why) = &answer {
                eprintln!("the photo library couldn't do it: {why}");
            }
            self.show_toast(&change.not_done(&album, &answer));
            return;
        };
        if let Some(place) = undo_place {
            let title = change.undo_title(&album, &did, photos);
            let undo = change.undone_by(&did).zip(title);
            let undo = undo.map(|(change, title)| UndoAction::Library {
                library: library.clone(),
                title,
                change,
                album: album.clone(),
                photos,
            });
            self.undo_stack.settle(place, undo);
        }
        if let (Some(slot), Some(album)) = (slot, &did.album) {
            self.set_album_slot(slot, album);
        }
        self.show_toast_icon(&change.said(&album, &did, photos), icon);
        self.library_has_changed(&change, &did);
        self.effects.push(contract::CoreEffect::RequestRender);
        self.emit_panels_changed();
    }

    /// Bring what's on screen up to date with a change that's done. Photos that left are seen to by
    /// [`poll_library_changes`](Self::poll_library_changes).
    fn library_has_changed(&mut self, change: &Change, did: &Changed) {
        match change {
            Change::TakeOut { .. } | Change::Delete { .. } => {
                let left: HashSet<&str> = did.photos.iter().map(|id| &**id).collect();
                let source = self.source.clone();
                let there = (0..source.len()).filter_map(|i| Some((i, source.stable_id(i)?)));
                let gone = there.filter(|(_, id)| left.contains(id));
                self.selection.leave_at(gone.map(|(i, id)| (i, id.into())));
                self.selection_changed();
            }
            Change::PutBack { .. } => {
                let ids = did.photos.iter().map(|id| id.to_string());
                self.selection.come_back(ids);
            }
            _ => {}
        }
        let Some(view) = &mut self.library_view else {
            return;
        };
        if let Change::Favorite { on, .. } = change {
            let changed = did.photos.iter().map(|id| (id.clone(), *on));
            view.favorites.extend(changed);
        }
        let here = view.current.clone();
        let came_here = match change {
            Change::PutBack { to, .. } | Change::Add { to, .. } => {
                here == Some(CollectionId::Album(to.clone()))
            }
            Change::Favorite { on: true, .. } => here == Some(CollectionId::Favorites),
            _ => false,
        };
        view.tree_due = true;
        if let (true, Some(here)) = (came_here && !did.photos.is_empty(), here) {
            let first = did.photos.first().cloned();
            self.read_album_again(here, first);
        } else {
            self.read_tree_again();
        }
    }

    /// Photos have come into the album on screen. It's read again, and opens at `at`.
    fn read_album_again(&mut self, what: CollectionId, at: Option<PhotoId>) {
        let Some(mut view) = self.library_view.take() else {
            return;
        };
        if view.loading.is_some() || view.rest.is_some() {
            view.again = Some(Again::Album(what, at));
            self.library_view = Some(view);
            return;
        }
        self.remember_place(&mut view);
        self.load_collection(view, what, at);
    }

    /// A list has come. If something changed while it was on its way, there's another to read.
    pub(super) fn read_once_more(&mut self) {
        let Some(view) = &mut self.library_view else {
            return;
        };
        match view.again.take() {
            Some(Again::Album(what, at)) if view.current.as_ref() == Some(&what) => {
                self.read_album_again(what, at);
            }
            Some(_) => self.read_tree_again(),
            None => {}
        }
    }

    /// The names and numbers in the Albums panel.
    pub(super) fn read_tree_again(&mut self) {
        let Some(view) = &mut self.library_view else {
            return;
        };
        if view.rest.is_some() || view.loading.is_some() {
            view.again.get_or_insert(Again::Tree);
            return;
        }
        let (tx, answer) = std::sync::mpsc::channel();
        let (library, wake) = (view.library.clone(), view.wake.clone());
        view.rest = Some(Rest {
            answer,
            items_due: false,
        });
        std::thread::spawn(move || {
            let tree = LibraryTree::read(|p| library.collections(p));
            if tx.send(Loaded::Tree(tree)).is_ok() {
                wake();
            }
        });
    }
}

#[cfg(test)]
#[path = "library_change_tests.rs"]
pub(super) mod tests;
