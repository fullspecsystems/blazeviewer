//! A photo library in memory that behaves like Apple's when it's changed (task #258): for tests, and for
//! the pretend library that people can click through. Nobody's real photos are ever in here.

use crate::library_change::{places_back, Answer, Cant, Change, Changed, PhotoId};
use blaze_source::library::{CollectionId, LibraryItem};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: Arc<str>,
    pub title: String,
    pub photos: Vec<PhotoId>,
    /// Shared albums and others that take no changes.
    pub locked: bool,
}

#[derive(Default)]
pub struct LibraryModel {
    /// Newest first.
    pub photos: Vec<LibraryItem>,
    pub albums: Vec<Album>,
    pub deleted: Vec<PhotoId>,
    /// The photos of a burst that aren't shown, each with the one that is.
    pub behind: Vec<(PhotoId, LibraryItem)>,
    /// The photos somebody has picked in a burst, each with the one that stands for it. They're shown as
    /// well. `false`: not picked any more.
    pub picks: Vec<(PhotoId, PhotoId, bool)>,
    /// Photos someone has edited in Photos.
    pub edited: HashSet<PhotoId>,
    /// How far each photo has been turned here, in quarters.
    pub turned: HashMap<PhotoId, u8>,
    /// What each collection held when it was last read, for telling what's new.
    read: HashMap<CollectionId, Vec<PhotoId>>,
    /// What any reading found there. A deck from an earlier one may still be on screen, so it has to hear
    /// what has left since that one.
    ever: HashMap<CollectionId, HashSet<PhotoId>>,
    changes: u64,
    made: usize,
}

impl LibraryModel {
    pub fn new(photos: Vec<LibraryItem>, albums: Vec<Album>) -> Self {
        Self {
            photos,
            albums,
            ..Self::default()
        }
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Everything that changes anything here may change what an album holds.
    pub fn albums_changed(&self) -> u64 {
        self.changes
    }

    /// A photo that comes from somewhere else, such as a phone. The newest.
    pub fn arrive(&mut self, photo: LibraryItem, into: Option<&str>) {
        for album in &mut self.albums {
            if into == Some(&*album.id) {
                album.photos.push(photo.id.clone());
            }
        }
        self.photos.insert(0, photo);
        self.changes += 1;
    }

    /// Hidden, or shown again at the place it had. Returns what to give back for that.
    pub fn hide(&mut self, id: &str) -> Option<(usize, LibraryItem)> {
        let at = self.photos.iter().position(|p| *p.id == *id)?;
        self.changes += 1;
        Some((at, self.photos.remove(at)))
    }

    pub fn show(&mut self, (at, photo): (usize, LibraryItem)) {
        self.photos.insert(at, photo);
        self.changes += 1;
    }

    /// See [`PhotoLibrary::came`](crate::library_view::PhotoLibrary::came).
    pub fn came(&self, which: &CollectionId) -> bool {
        let Some(read) = self.read.get(which) else {
            return false;
        };
        let now: Vec<_> = self.list(which).into_iter().map(|i| i.id).collect();
        let there: HashSet<_> = now.iter().collect();
        let mut left = read.clone();
        left.retain(|id| there.contains(id));
        left != now
    }

    /// Also what isn't shown.
    fn everyone(&self) -> impl Iterator<Item = &LibraryItem> {
        self.photos.iter().chain(self.behind.iter().map(|(_, p)| p))
    }

    fn everyone_mut(&mut self) -> impl Iterator<Item = &mut LibraryItem> {
        let behind = self.behind.iter_mut().map(|(_, p)| p);
        self.photos.iter_mut().chain(behind)
    }

    /// The bursts that are still there.
    pub fn bursts(&self) -> crate::bursts::BurstSizes {
        let mut sizes = crate::bursts::BurstSizes::new();
        let behind = self.behind.iter().map(|(shown, _)| shown);
        for shown in behind.chain(self.picks.iter().map(|(shown, ..)| shown)) {
            *sizes.entry(shown.clone()).or_insert(1) += 1;
        }
        sizes
    }

    pub fn has_any(&self, photos: &[PhotoId]) -> bool {
        self.everyone().any(|p| photos.contains(&p.id))
    }

    fn album(&self, id: &str) -> Option<&Album> {
        self.albums.iter().find(|a| *a.id == *id)
    }

    /// The photos of a collection now.
    pub fn list(&self, which: &CollectionId) -> Vec<LibraryItem> {
        let find = |id: &PhotoId| self.everyone().find(|p| p.id == *id).cloned();
        match which {
            CollectionId::Burst(shown) => {
                let behind = self.behind.iter().filter(|(of, _)| of == shown);
                let picks = self.picks.iter().filter(|(of, ..)| of == shown);
                let picks = picks.filter_map(|(_, id, _)| find(id));
                let shown = find(shown).into_iter();
                let all = shown.chain(behind.map(|(_, p)| p.clone())).chain(picks);
                let mut all: Vec<_> = all.collect();
                all.sort_by_key(|p| p.taken);
                all
            }
            CollectionId::All => self.photos.clone(),
            CollectionId::Favorites => {
                let favorite = self.photos.iter().filter(|p| p.favorite);
                favorite.cloned().collect()
            }
            CollectionId::Album(id) => {
                let photos = self.album(id).map(|a| a.photos.iter());
                photos.into_iter().flatten().filter_map(find).collect()
            }
            _ => Vec::new(),
        }
    }

    pub fn read(&mut self, which: &CollectionId) -> Vec<LibraryItem> {
        let items = self.list(which);
        let ids: Vec<_> = items.iter().map(|i| i.id.clone()).collect();
        let ever = self.ever.entry(which.clone()).or_default();
        ever.extend(ids.iter().cloned());
        self.read.insert(which.clone(), ids);
        items
    }

    pub fn gone(&self, which: &CollectionId) -> Vec<PhotoId> {
        let now: HashSet<_> = self.list(which).into_iter().map(|i| i.id).collect();
        let ever = self.ever.get(which).into_iter().flatten();
        ever.filter(|id| !now.contains(*id)).cloned().collect()
    }

    /// The whole change, or nothing.
    pub fn apply(&mut self, change: &Change) -> Answer {
        // A photo that has left the library is passed over, as in Photos.
        let known: HashSet<_> = self.everyone().map(|p| p.id.clone()).collect();
        let mut did = Changed::default();
        match change {
            Change::Add { photos, to } => {
                let Some(album) = self.albums.iter_mut().find(|a| a.id == *to) else {
                    return Answer::Failed("no such album".into());
                };
                if album.locked {
                    return Answer::NotAllowed;
                }
                did.missing = photos.iter().filter(|id| !known.contains(*id)).count() as u32;
                for id in photos {
                    if known.contains(id) && !album.photos.contains(id) {
                        did.photos.push(id.clone());
                        album.photos.push(id.clone());
                    }
                }
            }
            Change::PutBack { photos, to, order } => {
                let Some(album) = self.albums.iter_mut().find(|a| a.id == *to) else {
                    return Answer::Failed("no such album".into());
                };
                let mut back = photos.clone();
                back.retain(|id| known.contains(id));
                for (at, id) in places_back(&album.photos, order, &back) {
                    album.photos.insert(at, id.clone());
                    did.photos.push(id);
                }
            }
            Change::TakeOut { photos, from } => {
                let Some(album) = self.albums.iter_mut().find(|a| a.id == *from) else {
                    return Answer::Failed("no such album".into());
                };
                if album.locked {
                    return Answer::NotAllowed;
                }
                let there = |id: &&PhotoId| album.photos.contains(*id);
                did.photos = photos.iter().filter(there).cloned().collect();
                did.order = album.photos.clone();
                album.photos.retain(|id| !photos.contains(id));
            }
            Change::NewAlbum { title, photos } => {
                let photos = photos.iter().filter(|id| known.contains(*id)).cloned();
                let photos: Vec<_> = photos.collect();
                self.made += 1;
                let id: Arc<str> = format!("made {}", self.made).into();
                self.albums.push(Album {
                    id: id.clone(),
                    title: title.clone(),
                    photos: photos.clone(),
                    locked: false,
                });
                did.photos = photos;
                did.album = Some(id);
            }
            Change::Rename { album, title, was } => {
                let Some(there) = self.albums.iter_mut().find(|a| a.id == *album) else {
                    return Answer::NotAllowed;
                };
                if there.locked {
                    return Answer::NotAllowed;
                }
                if there.title != *was {
                    return Answer::Cant(Cant::Changed);
                }
                there.title = title.clone();
                did.album = Some(album.clone());
            }
            Change::DropAlbum {
                album,
                title,
                photos,
            } => {
                let Some(at) = self.albums.iter().position(|a| a.id == *album) else {
                    return Answer::Failed("no such album".into());
                };
                let there = &self.albums[at];
                if there.title != *title || there.photos.iter().any(|id| !photos.contains(id)) {
                    return Answer::NotAllowed;
                }
                self.albums.remove(at);
            }
            Change::Favorite { photos, on } => {
                for p in self.everyone_mut() {
                    if photos.contains(&p.id) && p.favorite != *on {
                        p.favorite = *on;
                        did.photos.push(p.id.clone());
                    }
                }
            }
            Change::Turn { photo, .. } if self.edited.contains(photo) => {
                return Answer::Cant(Cant::Edited);
            }
            Change::Turn { photo, turns, from } => {
                let has = self.turned.get(photo).copied().unwrap_or(0);
                if from.is_some_and(|from| from != has) {
                    return Answer::Cant(Cant::Changed);
                }
                let Some(p) = self.everyone_mut().find(|p| p.id == *photo) else {
                    return Answer::Failed("no such photo".into());
                };
                if turns % 2 == 1 {
                    (p.width, p.height) = (p.height, p.width);
                }
                let now = self.turned.remove(photo).unwrap_or(0) + turns;
                if !now.is_multiple_of(4) {
                    self.turned.insert(photo.clone(), now % 4);
                }
                did.turned = Some(now % 4);
                did.photos.push(photo.clone());
            }
            Change::Delete { photos } => {
                // One that's picked only loses that, the first time.
                let mut photos = photos.clone();
                for (_, id, picked) in &mut self.picks {
                    if *picked && photos.contains(id) {
                        *picked = false;
                        photos.retain(|p| p != id);
                        did.stayed.push(id.clone());
                    }
                }
                // With the one that stands for a burst goes what isn't picked, and the burst is no more.
                for (of, id, picked) in &self.picks {
                    if photos.contains(of) && !picked && !did.stayed.contains(id) {
                        did.with_it.push(id.clone());
                    }
                }
                self.picks
                    .retain(|(of, id, _)| !photos.contains(of) && !photos.contains(id));
                self.photos.retain(|p| !did.with_it.contains(&p.id));
                self.deleted.extend(did.with_it.iter().cloned());
                self.photos.retain(|p| !photos.contains(&p.id));
                // The whole burst goes with the one that's shown.
                let behind = self.behind.iter().filter(|(of, _)| photos.contains(of));
                let behind: Vec<_> = behind.map(|(_, p)| p.id.clone()).collect();
                self.deleted.extend(behind.iter().cloned());
                did.with_it.extend(behind);
                did.with_it.retain(|id| !photos.contains(id));
                let goes = |id: &PhotoId| photos.contains(id);
                self.behind.retain(|(of, p)| !goes(of) && !goes(&p.id));
                for album in &mut self.albums {
                    album.photos.retain(|id| !photos.contains(id));
                }
                let gone = photos.iter().filter(|id| known.contains(*id)).cloned();
                did.photos = gone.collect();
                self.deleted.extend(did.photos.iter().cloned());
            }
        }
        self.changes += 1;
        Answer::Done(did)
    }
}
