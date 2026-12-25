//! A photo library's albums and folders, as one list in the order they're shown (task #88).
//!
//! Pure: no library, no threads. A disk folder is known by its path and an archive's by the slashes
//! in its entries' names. An album has neither. Two can have one title, a title can hold a slash or
//! nothing at all, and an empty album is still an album. So the tree goes by [`CollectionId`].

use blaze_source::library::{Collection, CollectionId};
use std::collections::HashSet;

/// How deep the tree goes, and how much of it there is, whatever a library says.
pub const MAX_DEPTH: usize = 32;
pub const MAX_ENTRIES: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    collection: Collection,
    depth: usize,
}

/// One line of the tree, as a panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRow {
    pub id: CollectionId,
    pub title: String,
    pub depth: usize,
    pub count: Option<usize>,
    /// The one that's open.
    pub current: bool,
    /// A folder, open or closed. `None` for what holds photos.
    pub expanded: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryTree {
    /// Every place, each one right before what's in it.
    entries: Vec<Entry>,
    closed: HashSet<CollectionId>,
}

impl LibraryTree {
    /// Ask `inside` for everything, from the top down: `None` = the top. It may take a moment, so
    /// this belongs on a worker. Folders start closed, and so does everything but someone's own
    /// albums.
    pub fn read(mut inside: impl FnMut(Option<&CollectionId>) -> Vec<Collection>) -> Self {
        let mut tree = Self::default();
        let mut seen = HashSet::new();
        tree.add(None, 0, &mut inside, &mut seen);
        tree.closed = tree
            .entries
            .iter()
            .map(|e| e.collection.id.clone())
            .filter(|id| !id.holds_photos() && *id != CollectionId::Albums)
            .collect();
        tree
    }

    fn add(
        &mut self,
        parent: Option<&CollectionId>,
        depth: usize,
        inside: &mut impl FnMut(Option<&CollectionId>) -> Vec<Collection>,
        seen: &mut HashSet<CollectionId>,
    ) {
        for collection in inside(parent) {
            // One place each, also if a library says a folder is inside itself.
            if self.entries.len() >= MAX_ENTRIES || !seen.insert(collection.id.clone()) {
                continue;
            }
            let id = collection.id.clone();
            self.entries.push(Entry { collection, depth });
            if !id.holds_photos() && depth + 1 < MAX_DEPTH {
                self.add(Some(&id), depth + 1, inside, seen);
            }
        }
    }

    fn position(&self, id: &CollectionId) -> Option<usize> {
        self.entries.iter().position(|e| &e.collection.id == id)
    }

    /// Everything in it, each with the names of the folders it's in.
    pub fn all(&self) -> impl Iterator<Item = (&Collection, Vec<String>)> {
        let mut folders: Vec<(usize, String)> = Vec::new();
        self.entries.iter().map(move |e| {
            folders.retain(|(depth, _)| *depth < e.depth);
            let inside = folders.iter().map(|(_, name)| name.clone()).collect();
            if matches!(e.collection.id, CollectionId::Folder(_)) {
                folders.push((e.depth, title(&e.collection)));
            }
            (&e.collection, inside)
        })
    }

    pub fn get(&self, id: &CollectionId) -> Option<&Collection> {
        self.position(id).map(|i| &self.entries[i].collection)
    }

    /// The folder `id` is in. `None` at the top.
    pub fn parent(&self, id: &CollectionId) -> Option<&CollectionId> {
        let at = self.position(id)?;
        let depth = self.entries[at].depth;
        self.entries[..at]
            .iter()
            .rfind(|e| e.depth < depth)
            .map(|e| &e.collection.id)
    }

    /// The next place with photos after `from`, or before it: into folders and out of them again,
    /// the way Next Folder goes through a disk. Albums known to be empty are passed over.
    pub fn step(&self, from: &CollectionId, dir: i32) -> Option<&CollectionId> {
        let at = self.position(from)?;
        let fits = |e: &&Entry| e.collection.id.holds_photos() && e.collection.count != Some(0);
        let found = if dir > 0 {
            self.entries[at + 1..].iter().find(fits)
        } else {
            self.entries[..at].iter().rfind(fits)
        };
        found.map(|e| &e.collection.id)
    }

    /// Open or close a folder.
    pub fn toggle(&mut self, id: &CollectionId) {
        if !id.holds_photos() && !self.closed.remove(id) {
            self.closed.insert(id.clone());
        }
    }

    /// What was open in `before`, an earlier reading, stays open, and what was closed stays closed.
    pub fn keep_open(&mut self, before: &Self) {
        for e in &before.entries {
            let id = &e.collection.id;
            if !before.closed.contains(id) {
                self.closed.remove(id);
            } else {
                self.closed.insert(id.clone());
            }
        }
    }

    /// Open every folder `id` is in, so its line can be seen.
    pub fn reveal(&mut self, id: &CollectionId) {
        let mut at = id.clone();
        while let Some(up) = self.parent(&at).cloned() {
            self.closed.remove(&up);
            at = up;
        }
    }

    /// The lines to show, without what's inside closed folders.
    pub fn rows(&self, current: Option<&CollectionId>) -> Vec<LibraryRow> {
        let mut rows = Vec::new();
        let mut hidden_below: Option<usize> = None;
        let mut under_heading = false;
        for Entry { collection, depth } in &self.entries {
            if *depth == 0 {
                under_heading = collection.id.is_heading();
            }
            if hidden_below.is_some_and(|d| *depth > d) {
                continue;
            }
            let folder = !collection.id.holds_photos();
            let open = !self.closed.contains(&collection.id);
            hidden_below = (folder && !open).then_some(*depth);
            rows.push(LibraryRow {
                id: collection.id.clone(),
                title: title(collection),
                // What's under a heading lines up with what's above it.
                depth: depth.saturating_sub(usize::from(under_heading)),
                count: collection.count,
                current: current == Some(&collection.id),
                expanded: folder.then_some(open),
            });
        }
        rows
    }
}

/// An album without a name.
pub const UNTITLED_ALBUM: &str = "Untitled Album";

/// What a place is called. The library's own have no name of theirs, and an album's can be
/// empty.
pub fn title(c: &Collection) -> String {
    match &c.id {
        CollectionId::All => "All Photos".into(),
        CollectionId::Favorites => "Favorites".into(),
        CollectionId::Albums => "Albums".into(),
        CollectionId::MediaTypes => "Media Types".into(),
        CollectionId::Media(kind) => kind.title().into(),
        CollectionId::Burst(_) => "Burst".into(),
        CollectionId::Album(_) if c.title.trim().is_empty() => UNTITLED_ALBUM.into(),
        CollectionId::Folder(_) if c.title.trim().is_empty() => "Untitled Folder".into(),
        _ => c.title.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, title: &str, count: Option<usize>) -> Collection {
        Collection {
            id: CollectionId::Album(id.into()),
            title: title.into(),
            count,
            takes_photos: false,
        }
    }

    fn folder(id: &str, title: &str) -> Collection {
        Collection {
            id: CollectionId::Folder(id.into()),
            title: title.into(),
            count: None,
            takes_photos: false,
        }
    }

    fn plain(id: CollectionId) -> Collection {
        Collection {
            id,
            title: String::new(),
            count: None,
            takes_photos: false,
        }
    }

    /// All, Favorites, "2025/26", Trips { Trips { Rome }, empty, Oslo }, an unnamed one.
    fn tree() -> LibraryTree {
        LibraryTree::read(|parent| match parent {
            None => vec![
                plain(CollectionId::All),
                plain(CollectionId::Favorites),
                album("a1", "2025/26", Some(3)),
                folder("f1", "Trips"),
                album("a9", " ", None),
            ],
            Some(CollectionId::Folder(id)) if &**id == "f1" => vec![
                folder("f2", "Trips"),
                album("a3", "Nothing yet", Some(0)),
                album("a4", "Oslo", Some(1)),
                folder("f1", "inside itself"),
            ],
            Some(CollectionId::Folder(id)) if &**id == "f2" => vec![album("a2", "Rome", None)],
            _ => panic!("asked what's in {parent:?}"),
        })
    }

    fn a(id: &str) -> CollectionId {
        CollectionId::Album(id.into())
    }

    #[test]
    fn stepping_goes_in_and_out_of_folders_and_past_empty_albums() {
        let t = tree();
        let mut at = CollectionId::All;
        let mut seen = Vec::new();
        while let Some(next) = t.step(&at, 1) {
            at = next.clone();
            seen.push(at.clone());
        }
        let expected = [CollectionId::Favorites, a("a1"), a("a2"), a("a4"), a("a9")];
        assert_eq!(seen, expected);
        for back in expected.iter().rev().skip(1) {
            at = t.step(&at, -1).unwrap().clone();
            assert_eq!(&at, back);
        }
        assert_eq!(t.step(&at, -1), Some(&CollectionId::All));
        assert_eq!(t.step(&CollectionId::All, -1), None);
        // From an album that has gone, there's no next one.
        assert_eq!(t.step(&a("gone"), 1), None);
    }

    /// As in Photos: someone's own albums under a heading that starts open, and all of it at the
    /// same depth as what's above. What they fold up stays that way after a Refresh.
    #[test]
    fn headings_dont_indent_and_remember_being_folded_up() {
        let read = || {
            LibraryTree::read(|parent| match parent {
                None => vec![
                    plain(CollectionId::All),
                    plain(CollectionId::Albums),
                    plain(CollectionId::MediaTypes),
                ],
                Some(CollectionId::Albums) => {
                    vec![album("a1", "Garden", Some(3)), folder("f1", "Trips")]
                }
                Some(CollectionId::Folder(_)) => vec![album("a2", "Rome", None)],
                Some(CollectionId::MediaTypes) => vec![],
                _ => panic!("asked what's in {parent:?}"),
            })
        };
        let lines = |t: &LibraryTree| {
            let rows = t.rows(None).into_iter();
            rows.map(|r| (r.depth, r.title)).collect::<Vec<_>>()
        };
        let line = |depth, title: &str| (depth, title.to_string());
        let mut t = read();
        let mut open = vec![
            line(0, "All Photos"),
            line(0, "Albums"),
            line(0, "Garden"),
            line(0, "Trips"),
            line(0, "Media Types"),
        ];
        assert_eq!(lines(&t), open);
        t.reveal(&a("a2"));
        open.insert(4, line(1, "Rome"));
        assert_eq!(lines(&t), open);
        t.toggle(&CollectionId::Albums);
        let folded = [open[0].clone(), open[1].clone(), open[5].clone()];
        assert_eq!(lines(&t), folded);
        let mut again = read();
        again.keep_open(&t);
        assert_eq!(lines(&again), folded);
        // Going to an album opens it again.
        again.reveal(&a("a1"));
        assert_eq!(lines(&again), open);
        assert_eq!(again.step(&CollectionId::All, 1), Some(&a("a1")));
    }

    /// One closed line at the end. Next Album goes on into it, as into any folder.
    #[test]
    fn media_types_are_a_folder_of_the_librarys_own_albums() {
        use blaze_source::library::MediaKind;
        let videos = CollectionId::Media(MediaKind::Videos);
        let raw = CollectionId::Media(MediaKind::Raw);
        let mut t = LibraryTree::read(|parent| match parent {
            None => vec![plain(CollectionId::All), plain(CollectionId::MediaTypes)],
            Some(CollectionId::MediaTypes) => vec![plain(videos.clone()), plain(raw.clone())],
            _ => panic!("asked what's in {parent:?}"),
        });
        let titles = |t: &LibraryTree| {
            let rows = t.rows(None);
            rows.into_iter().map(|r| r.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(&t), ["All Photos", "Media Types"]);
        assert_eq!(t.step(&CollectionId::All, 1), Some(&videos));
        assert_eq!(t.parent(&raw), Some(&CollectionId::MediaTypes));
        t.reveal(&videos);
        assert_eq!(titles(&t), ["All Photos", "Media Types", "Videos", "RAW"]);
    }

    #[test]
    fn folders_open_and_close_and_names_dont_matter() {
        let mut t = tree();
        let lines = |t: &LibraryTree| {
            t.rows(Some(&a("a2")))
                .iter()
                .map(|r| {
                    format!(
                        "{}{}{}",
                        " ".repeat(r.depth),
                        r.title,
                        if r.current { " *" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
        };
        let closed = [
            "All Photos",
            "Favorites",
            "2025/26",
            "Trips",
            "Untitled Album",
        ];
        assert_eq!(lines(&t), closed);
        t.reveal(&a("a2"));
        let open = [
            "All Photos",
            "Favorites",
            "2025/26",
            "Trips",
            " Trips",
            "  Rome *",
            " Nothing yet",
            " Oslo",
            "Untitled Album",
        ];
        assert_eq!(lines(&t), open);
        t.toggle(&CollectionId::Folder("f1".into()));
        assert_eq!(lines(&t), closed);
        // An album has nothing to open.
        t.toggle(&a("a1"));
        assert_eq!(t.rows(None)[2].expanded, None);
        assert_eq!(t.rows(None)[3].expanded, Some(false));
    }

    #[test]
    fn parents_are_known_by_place() {
        let t = tree();
        let f = |id: &str| CollectionId::Folder(id.into());
        assert_eq!(t.parent(&a("a2")), Some(&f("f2")));
        assert_eq!(t.parent(&f("f2")), Some(&f("f1")));
        assert_eq!(t.parent(&a("a4")), Some(&f("f1")));
        assert_eq!(t.parent(&a("a9")), None);
    }

    #[test]
    fn a_library_without_end_is_cut_off() {
        let mut n = 0;
        let t = LibraryTree::read(|_| {
            n += 1;
            vec![folder(&format!("f{n}"), "deeper")]
        });
        assert_eq!(t.entries.len(), MAX_DEPTH);
        let t = LibraryTree::read(|p| match p {
            None => (0..MAX_ENTRIES + 50)
                .map(|i| album(&i.to_string(), "x", None))
                .collect(),
            _ => Vec::new(),
        });
        assert_eq!(t.entries.len(), MAX_ENTRIES);
    }
}
