//! Changing someone's photo library (task #258): the `AppCore` half of [`crate::library_change`].
//!
//! Nothing on screen waits for the library. Its answer may take a while, because macOS asks about some
//! changes, and it may never come. So a photo leaves the deck the way any photo does that's gone
//! (`poll_library_changes`), and the answer only brings the message and the way back.

use super::*;
use crate::library_change::{AlbumChoice, AlbumChosen, Answer, Change, Changed, Choosing, PhotoId};
use crate::library_tree::{title, LibraryTree};
use crate::library_view::{Again, Asked, Loaded, PhotoLibrary, Rest, Turned};
use blaze_source::library::CollectionId;
use std::collections::HashSet;
use std::sync::mpsc::TryRecvError;

/// Undo waits for a change that's under way, or something older would be undone instead. Not for
/// longer than this: the library may never answer.
const UNDO_WAITS: Duration = Duration::from_secs(10);

/// Quitting waits this long for the library, and no longer. The owner, 2026-12-28: "close in a few seconds, not wait
/// for a very long time. We'd only lose rotation (for now) generally." Before, a change that waited behind another
/// had no limit at all, and with the window closed nobody could ask to quit a second time (task #355).
const QUIT_WAITS: Duration = Duration::from_secs(5);

pub(super) const SAVING_ROTATION: &str = "Saving rotation…";

impl Asked {
    /// These are no longer in the album on screen. When this was to delete them, that may be done,
    /// or someone has only taken them out of the album. Ask the library which.
    pub(super) fn note_gone(
        &mut self,
        left: &HashSet<Arc<str>>,
        wake: &Arc<dyn Fn() + Send + Sync>,
    ) {
        let Change::Delete { photos } = &self.change else {
            return; // the others say more than that, such as the places for Undo
        };
        if self.gone.is_none() && photos.iter().all(|id| left.contains(id)) {
            let (tx, gone) = std::sync::mpsc::channel();
            let (library, photos, wake) = (self.library.clone(), photos.clone(), wake.clone());
            self.gone = Some(gone);
            std::thread::spawn(move || {
                if tx.send(!library.has_any(&photos)).is_ok() {
                    wake();
                }
            });
        }
    }

    /// The answer, or what the photos that are gone say in its place.
    fn heard(&mut self) -> Option<Answer> {
        match self.answer.try_recv() {
            Ok(answer) => return Some(answer),
            Err(TryRecvError::Disconnected) => return Some(Answer::Failed("no answer".into())),
            Err(TryRecvError::Empty) => {}
        }
        let gone = match self.gone.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            gone => gone == Ok(true),
        };
        self.gone = None;
        gone.then(|| {
            Answer::Done(Changed {
                photos: self.change.photos(),
                ..Changed::default()
            })
        })
    }

    /// When nobody waits for it any more. `None`: not given to the library yet.
    fn patience(&self) -> Option<Instant> {
        // This one may have to fetch the original from iCloud first.
        let long = match self.change {
            Change::Turn { .. } => 3 * UNDO_WAITS,
            _ => UNDO_WAITS,
        };
        self.unsent.is_none().then(|| self.since + long)
    }

    fn keeps_others_waiting(&self, now: Instant) -> bool {
        self.patience().is_none_or(|until| now < until)
    }

    /// When quitting stops waiting for it. `None`: nobody has asked to quit.
    fn quit_tires(&self) -> Option<Instant> {
        self.quit_asked.map(|asked| asked + QUIT_WAITS)
    }

    /// Whether Undo and quitting still wait for it.
    fn waited_for(&self, now: Instant) -> bool {
        self.keeps_others_waiting(now) && self.quit_tires().is_none_or(|until| now < until)
    }

    /// When that ends.
    fn waited_until(&self) -> Option<Instant> {
        match (self.patience(), self.quit_tires()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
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
            // Another photo may be on screen still.
            false => self.displayed_item_for_file_action().into_iter().collect(),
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
        let key = choosing.slot.map(|slot| (slot, self.album_key(slot)));
        self.ask_library(library, change, album, choosing.plain, place, None);
        if let Some(asked) = self.library_changes.last_mut() {
            asked.slot = key;
        }
    }

    /// From now on, that number key adds to `album`. No other key does.
    /// The album of that number key, or nothing.
    fn album_key(&self, slot: u8) -> String {
        let album = self.settings.album_slots.get(usize::from(slot));
        album.cloned().unwrap_or_default()
    }

    fn set_album_slot(&mut self, slot: u8, album: &str) {
        self.settings.give_album_key(usize::from(slot), album);
        self.emit_panels_changed();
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
            None,
        );
    }

    /// Ask for a name: `album` gets another one, or `None` = there will be a new one (tasks #285 and
    /// #286).
    pub fn name_album(&mut self, album: Option<Arc<str>>) {
        let known = |id: &Arc<str>| self.album_takes_photos(&CollectionId::Album(id.clone()));
        if !self.library_can_change() || !album.as_ref().is_none_or(known) {
            return;
        }
        if let Some(view) = &mut self.library_view {
            view.naming = Some(album);
            let kind = contract::DialogKind::NameAlbum;
            self.effects.push(contract::CoreEffect::ShowDialog(kind));
        }
    }

    /// The album on screen.
    pub(super) fn rename_album_here(&mut self) {
        let here = self.library_view.as_ref().and_then(|v| v.current.clone());
        if let Some(CollectionId::Album(id)) = here {
            self.name_album(Some(id));
        }
    }

    /// The name of the album that gets another one. `None`: it's for a new one.
    pub fn naming(&self) -> Option<String> {
        let album = self.library_view.as_ref()?.naming.clone()??;
        Some(self.album_name(&CollectionId::Album(album)))
    }

    pub(super) fn album_named(&mut self, title: &str) {
        self.effects.push(contract::CoreEffect::CloseDialog);
        let Some(view) = &mut self.library_view else {
            return;
        };
        let (Some(naming), library) = (view.naming.take(), view.library.clone()) else {
            return;
        };
        let Some(album) = naming else {
            let asked = self.library_changes.len();
            self.new_album(title, false, false);
            if let Some(asked) = self.library_changes.get_mut(asked) {
                asked.reveal = true;
            }
            return;
        };
        let was = self.album_name(&CollectionId::Album(album.clone()));
        let title = title.trim().to_string();
        if title.is_empty() || title == was {
            return;
        }
        let place = Some(self.undo_stack.reserve());
        let name = was.clone();
        let change = Change::Rename { album, title, was };
        self.ask_library(library, change, name, true, place, None);
    }

    /// The row the panel should scroll to, among these. Said once.
    pub fn take_album_to_reveal(
        &mut self,
        rows: impl Iterator<Item = Option<CollectionId>>,
    ) -> Option<usize> {
        let view = self.library_view.as_mut()?;
        let which = view.reveal.as_ref()?;
        let row = rows.into_iter().position(|id| id.as_ref() == Some(which))?;
        view.reveal = None;
        Some(row)
    }

    /// An empty album, which that number key adds to once it's there.
    pub fn new_album_for_key(&mut self, slot: u8, title: &str) {
        let asked = self.library_changes.len();
        let now = self.album_key(slot);
        self.new_album(title, false, false);
        if let Some(asked) = self.library_changes.get_mut(asked) {
            asked.slot = Some((slot, now));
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
            true => !self.selected_are_favorites(),
            false => !self.displayed_item.is_some_and(|i| self.is_favorite(i)),
        };
        let (photos, plain) = self.library_photos(selected);
        self.change_library(Change::Favorite { photos, on }, String::new(), plain);
    }

    /// They all are, so the command for the selected photos takes them out.
    pub fn selected_are_favorites(&self) -> bool {
        let items = self.selection.items();
        !items.is_empty() && items.iter().all(|&i| self.is_favorite(i))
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
        const SELECTED: &str = "Delete Checked from Library…";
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

    /// How far that photo is turned by us and not in the library, with what's on its way there. On screen
    /// it may still be the picture from before a save.
    pub(super) fn unsaved_rotation(&self, item: usize) -> Rotation {
        let ours = self.rotations.get(&item).copied().unwrap_or_default();
        let Some((view, id)) = self.library_view.as_ref().zip(self.source.stable_id(item)) else {
            // What's just being written into the file counts as saved.
            let coming = self.selection.turning.as_ref();
            let coming = coming.filter(|t| self.source.path(item) == Some(&t.0));
            return coming.map_or(ours, |t| ours.without(t.1));
        };
        let saved = view.turned.iter().filter(|t| *t.photo == *id);
        let coming = self.library_changes.iter().filter(|a| a.undoing.is_none());
        let coming = coming.filter_map(|a| match &a.change {
            Change::Turn { photo, turns, .. } if **photo == *id => Some(*turns),
            _ => None,
        });
        let saved = saved.map(|t| t.turns).chain(coming);
        let saved = saved.map(u32::from).sum::<u32>() % 4;
        (0..saved).fold(ours, |r, _| r.ccw())
    }

    /// Resting on a Live Photo brings its picture. Saving it turned needs its film as well, and that can
    /// take seconds, so it starts with the first turn (the owner, 2026-12-24). Not when nothing may be
    /// downloaded for browsing: then it waits until someone saves.
    pub(super) fn get_ready_to_turn(&mut self, item: usize) {
        let may = self.library.as_ref().is_some_and(|l| l.may_download());
        if !may || !self.library_live_photo(item) || !self.can_turn_in_library(item) {
            return;
        }
        let id = self.source.stable_id(item);
        let Some((view, id)) = self.library_view.as_mut().zip(id) else {
            return;
        };
        if view.turning.as_deref() != Some(id) {
            view.turning = Some(id.into());
            view.library.may_be_turned(id);
        }
    }

    /// How long "Saving rotation…" stays, for the photo on screen: until the library answers, and not
    /// for ever if it never does.
    pub(super) fn saving_rotation_until(&self) -> Option<Instant> {
        let id = self.source.stable_id(self.displayed_item?)?;
        let about = |a: &&Asked| matches!(&a.change, Change::Turn { photo, .. } if **photo == *id);
        let asked = self.library_changes.iter().filter(about);
        asked.filter_map(Asked::patience).max()
    }

    /// Save Rotation for a photo in the open library.
    pub(super) fn can_turn_in_library(&self, item: usize) -> bool {
        self.library_can_change() && !self.library_video(item)
    }

    pub(super) fn turn_in_library(&mut self, item: usize, rotation: Rotation) {
        if self.library_video(item) {
            self.show_toast("Can't save rotation for video");
            return;
        }
        let Some(id) = self
            .source
            .stable_id(item)
            .filter(|_| self.library_can_change())
        else {
            self.show_toast("Can't save rotation here");
            return;
        };
        let photo = id.into();
        let turns = match rotation {
            Rotation::R0 => return,
            Rotation::R90 => 1,
            Rotation::R180 => 2,
            Rotation::R270 => 3,
        };
        self.show_toast(SAVING_ROTATION);
        let from = None;
        self.change_library(Change::Turn { photo, turns, from }, String::new(), true);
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
        self.ask_library(library, change, album, photos, place, None);
    }

    /// `wake` calls the host when the answer is there, for a library that isn't on screen any more. The one that is
    /// has its own.
    pub(super) fn ask_library(
        &mut self,
        library: Arc<dyn PhotoLibrary>,
        change: Change,
        album: String,
        photos: bool,
        undo_place: Option<u64>,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        if let (Change::TakeOut { photos, .. } | Change::Delete { photos }, Some(view)) =
            (&change, &mut self.library_view)
        {
            view.leaving.extend(photos.iter().cloned());
        }
        let (tx, answer) = std::sync::mpsc::channel();
        let wake = wake.or_else(|| self.library_view.as_ref().map(|v| v.wake.clone()));
        let call = wake.clone();
        let reply = move |answer| {
            if let (Ok(()), Some(wake)) = (tx.send(answer), call) {
                wake();
            }
        };
        self.library_changes.push(Asked {
            library,
            change,
            album,
            photos,
            unsent: Some(Box::new(reply)),
            answer,
            gone: None,
            since: self.now,
            quit_asked: None,
            slot: None,
            reveal: false,
            undo_place,
            undoing: None,
            wake,
        });
        self.send_library_changes();
    }

    /// Give the library what it can do now: one change at a time for each album, in the order they
    /// were asked for. One without an answer holds up the others for a while only.
    fn send_library_changes(&mut self) {
        for at in 0..self.library_changes.len() {
            let (before, rest) = self.library_changes.split_at_mut(at);
            let asked = &mut rest[0];
            let what = asked.change.touches();
            // A rotation builds on the one before it, so that one has to be through, however long it
            // takes: a Live Photo may have to come from iCloud first.
            let holds = |b: &Asked| {
                let turn = matches!(b.change, Change::Turn { .. });
                b.change.touches() == what && (turn || b.keeps_others_waiting(self.now))
            };
            let waits = what.is_some() && before.iter().any(holds);
            if waits {
                continue;
            }
            if let Some(reply) = asked.unsent.take() {
                asked.since = self.now;
                asked.library.change(asked.change.clone(), reply);
            }
        }
    }

    /// The changes under way that Undo would be about, and that quitting waits for. Not deleting: it
    /// can't be undone, and macOS may be asking about it for as long as nobody answers.
    fn library_changes_due(&self) -> impl Iterator<Item = &Asked> {
        self.library_changes.iter().filter(|asked| {
            !matches!(asked.change, Change::Delete { .. }) && asked.waited_for(self.now)
        })
    }

    /// Somebody asked to quit, and was told to wait for these. They have [`QUIT_WAITS`] from now.
    pub(super) fn library_quit_asked(&mut self) {
        let now = self.now;
        for asked in &mut self.library_changes {
            asked.quit_asked.get_or_insert(now);
        }
    }

    /// For a host that is about to quit, after [`may_quit`](Self::may_quit) said it may: what to tell the person
    /// about changes that the library hasn't answered, a line each for those it never got and those it has
    /// ([`unsaved`](crate::library_change::unsaved)). Not deleting, which macOS may still be asking about, and
    /// which quitting never waited for.
    pub fn library_changes_unsaved(&mut self) -> Vec<String> {
        use crate::library_change::Unanswered;
        // An answer that has come since `may_quit` isn't one that's missing.
        self.poll_library_answers();
        let source = &self.source;
        let name = |photo: &PhotoId| {
            let at = (0..source.len()).find(|&i| source.stable_id(i) == Some(&**photo))?;
            let name = source.name(at);
            name.rsplit(['/', '\\']).next()
        };
        let (mut unsent, mut sent) = (Vec::new(), Vec::new());
        for asked in &self.library_changes {
            let unanswered = match &asked.change {
                Change::Delete { .. } => continue,
                Change::Turn { photo, .. } => Unanswered {
                    rotation: true,
                    name: name(photo),
                },
                _ => Unanswered {
                    rotation: false,
                    name: None,
                },
            };
            if asked.unsent.is_some() {
                unsent.push(unanswered);
            } else {
                sent.push(unanswered);
            }
        }
        crate::library_change::unsaved(&unsent, &sent)
    }

    pub(super) fn library_change_due(&self) -> bool {
        self.library_changes_due().next().is_some()
    }

    pub(super) fn library_changes_waiting(&self) -> usize {
        self.library_changes_due().count()
    }

    /// When the next of those isn't waited for any more.
    pub(super) fn library_change_wake(&self) -> Option<Instant> {
        self.library_changes_due()
            .filter_map(Asked::waited_until)
            .min()
    }

    /// What the library has said about the changes it was asked for.
    pub(super) fn poll_library_answers(&mut self) {
        let mut at = 0;
        while at < self.library_changes.len() {
            let Some(answer) = self.library_changes[at].heard() else {
                at += 1;
                continue;
            };
            let asked = self.library_changes.remove(at);
            self.library_answered(asked, answer);
        }
        self.send_library_changes();
    }

    fn library_answered(&mut self, asked: Asked, answer: Answer) {
        let Asked {
            library,
            change,
            album,
            photos,
            undo_place,
            undoing,
            slot,
            reveal,
            since,
            wake,
            ..
        } = asked;
        let turned = matches!(change, Change::Turn { .. });
        if turned && self.perf.enabled() {
            let took = self.now.saturating_duration_since(since).as_millis();
            let how = match &answer {
                Answer::Done(_) => "saved".into(),
                other => format!("NOT saved, {other:?}"),
            };
            eprintln!("[perf] save rotation: {how}, {took} ms from the command to the message");
        }
        let icon = match undo_place {
            Some(_) if turned => ToastIcon::Save,
            Some(_) => ToastIcon::None,
            None => ToastIcon::Undo,
        };
        let undone = undoing.is_some();
        let Answer::Done(did) = answer else {
            if let Some(place) = undo_place {
                self.undo_stack.settle(place, None);
            }
            // It can still be undone: someone said no to macOS, or it may work the second time. Not
            // for ever, for it would stand in the way of the commands before it.
            let keep = undoing.as_ref().is_some_and(|u| match &answer {
                Answer::Refused => true,
                Answer::Failed(_) => !u.again,
                _ => false,
            });
            if let Some(undoing) = undoing.filter(|u| self.undo_stack.awaits(u.place)) {
                let action = keep.then(|| UndoAction::Library {
                    library,
                    title: undoing.title,
                    change: change.clone(),
                    album: album.clone(),
                    photos,
                    again: undoing.again || answer != Answer::Refused,
                    wake,
                });
                self.undo_stack.settle(undoing.place, action);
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
        if let Some(place) = undo_place.filter(|&p| self.undo_stack.awaits(p)) {
            let title = change.undo_title(&album, &did, photos);
            let undo = change.undone_by(&did).zip(title);
            let undo = undo.map(|(change, title)| UndoAction::Library {
                library: library.clone(),
                title,
                change,
                album: album.clone(),
                photos,
                again: false,
                wake,
            });
            let undo = match (&change, did.photos.len() + did.with_it.len()) {
                (Change::Delete { .. }, n) if n > 0 => Some(UndoAction::LibraryDelete(n)),
                _ => undo,
            };
            self.undo_stack.settle(place, undo);
        }
        if let Some(undoing) = undoing {
            self.undo_stack.settle(undoing.place, None);
        }
        if let (Some((slot, was)), Some(album)) = (slot, &did.album) {
            // Somebody may have given that key another album since.
            if self.album_key(slot) == was {
                self.set_album_slot(slot, album);
            }
        }
        let reveal = reveal && self.tree_panel_visible();
        if let (true, Some(new), Some(view)) = (reveal, &did.album, &mut self.library_view) {
            let new = CollectionId::Album(new.clone());
            view.tree.reveal(&new); // the list may have it already
            view.reveal = Some(new);
        }
        let view = self.library_view.as_ref();
        let asked = change.photos();
        let size = asked.first().and_then(|id| view?.bursts.size(id));
        let burst = matches!(change, Change::Delete { .. });
        let burst = burst.then(|| crate::bursts::deleted(&did, size, photos));
        let said = match burst.flatten() {
            Some(burst) => burst,
            None if undone && turned => "Rotation undone".into(),
            None => change.said(&album, &did, photos),
        };
        self.show_toast_icon(&said, icon);
        if let (true, Change::Turn { photo, turns, .. }) = (undone, &change) {
            // Before anyone's eyes, and the new picture then looks the same.
            let there = |&i: &usize| self.source.stable_id(i) == Some(&**photo);
            if let Some(item) = (0..self.source.len()).find(there) {
                self.turn_item(item, *turns);
            }
        }
        self.library_has_changed(&change, &did);
        self.effects.push(contract::CoreEffect::RequestRender);
        self.emit_panels_changed();
    }

    /// Bring what's on screen up to date with a change that's done. Photos that left are seen to by
    /// [`poll_library_changes`](Self::poll_library_changes).
    fn library_has_changed(&mut self, change: &Change, did: &Changed) {
        let here = self.library_view.as_ref().and_then(|v| v.current.as_ref());
        match change {
            // In the other albums they're still there, and still selected.
            Change::TakeOut { from, .. } if here != Some(&CollectionId::Album(from.clone())) => {}
            Change::TakeOut { .. } | Change::Delete { .. } => {
                let left = did.photos.iter().chain(&did.with_it);
                let left: HashSet<&str> = left.map(|id| &**id).collect();
                let source = self.source.clone();
                let there = (0..source.len()).filter_map(|i| Some((i, source.stable_id(i)?)));
                let gone = there.filter(|(_, id)| left.contains(id));
                self.selection.leave_at(gone.map(|(i, id)| (i, id.into())));
                // The deck may have closed up already.
                let ids = did.photos.iter().chain(&did.with_it);
                self.selection.leave(ids.map(|id| id.to_string()));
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
        if let Change::Turn { photo, turns, .. } = change {
            // Its new pictures come with the album read again: at once when it's on screen, and
            // otherwise with the next step. Until then the old ones do, turned by us.
            view.turns += 1;
            view.turned.push(Turned {
                photo: photo.clone(),
                turns: *turns,
                number: view.turns,
            });
            view.news.photos.set();
            return;
        }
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
        if matches!(change, Change::Delete { .. }) {
            view.bursts.forget(); // there may be as many as before, and one of them smaller
            for id in &did.stayed {
                view.leaving.remove(id);
            }
        }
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
