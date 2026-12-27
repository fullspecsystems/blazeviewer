//! A photo library's pictures as a deck (task #88).
//!
//! Unlike a folder or an archive, nothing here can be read on demand: the pictures come from the
//! library's own service, in several sizes, sometimes from the internet, and sometimes not at all.
//! So [`LibrarySource`] only knows *what* there is. `blaze-app-core`'s library fetcher brings the
//! pictures, and leaves a photo's whole file in [`HeldFiles`] once it has it. From then on that one
//! photo can be read like any other.

use crate::ItemSource;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryKind {
    #[default]
    Photo,
    /// A photo with a moment of video around it.
    LivePhoto,
    /// A GIF and the like. The pictures it's made of are in its file.
    Animated,
    Video {
        seconds: u32,
    },
}

/// One photo or video, as the library lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryItem {
    /// The library's own name for it, good for as long as the library is open.
    pub id: Arc<str>,
    /// Its size as it's shown, turned upright.
    pub width: u32,
    pub height: u32,
    /// When it was taken, in seconds since 1970. The library may not know.
    pub taken: Option<i64>,
    pub kind: LibraryKind,
    pub favorite: bool,
    /// Its file name, when the library gives it for free. It's only for people to read: nothing
    /// may tell what an item is, or which one, by its name.
    pub name: Option<Arc<str>>,
}

impl LibraryItem {
    /// `false` for a place in the list whose photo the library hasn't named yet, which is what
    /// [`Default`] makes.
    pub fn is_known(&self) -> bool {
        !self.id.is_empty()
    }
}

/// A place in the library: what its tree is made of and what opens as a deck. Known by its id,
/// never by its title. Two albums can have one name, and a name can be empty or hold a slash.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CollectionId {
    All,
    Favorites,
    Album(Arc<str>),
    /// Holds albums and other folders, no photos of its own.
    Folder(Arc<str>),
    /// Holds what someone has made: albums, and folders of them.
    Albums,
    /// Holds the library's own albums by [`MediaKind`].
    MediaTypes,
    Media(MediaKind),
    /// All photos of a burst, by the one that's shown for it. It's in no list: people go in at that
    /// photo.
    Burst(Arc<str>),
}

/// The albums a library fills by itself, by what kind of photo or video it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Videos,
    Selfies,
    LivePhotos,
    Portrait,
    Spatial,
    LongExposure,
    Panoramas,
    TimeLapse,
    SloMo,
    Cinematic,
    Bursts,
    Screenshots,
    ScreenRecordings,
    Animated,
    Raw,
}

impl MediaKind {
    /// In the order Apple's Photos has them.
    pub const ALL: [Self; 15] = [
        Self::Videos,
        Self::Selfies,
        Self::LivePhotos,
        Self::Portrait,
        Self::Spatial,
        Self::LongExposure,
        Self::Panoramas,
        Self::TimeLapse,
        Self::SloMo,
        Self::Cinematic,
        Self::Bursts,
        Self::Screenshots,
        Self::ScreenRecordings,
        Self::Animated,
        Self::Raw,
    ];

    /// What Apple's Photos calls it. US English.
    pub fn title(self) -> &'static str {
        match self {
            Self::Videos => "Videos",
            Self::Selfies => "Selfies",
            Self::LivePhotos => "Live Photos",
            Self::Portrait => "Portrait",
            Self::Spatial => "Spatial",
            Self::LongExposure => "Long Exposure",
            Self::Panoramas => "Panoramas",
            Self::TimeLapse => "Time-lapse",
            Self::SloMo => "Slo-mo",
            Self::Cinematic => "Cinematic",
            Self::Bursts => "Bursts",
            Self::Screenshots => "Screenshots",
            Self::ScreenRecordings => "Screen Recordings",
            Self::Animated => "Animated",
            Self::Raw => "RAW",
        }
    }
}

impl CollectionId {
    /// The library's own lists. An album is as someone arranged it, and a burst as it was taken.
    pub fn goes_by_date(&self) -> bool {
        matches!(
            self,
            CollectionId::All | CollectionId::Favorites | CollectionId::Media(_)
        )
    }

    pub fn holds_photos(&self) -> bool {
        !matches!(self, CollectionId::Folder(_)) && !self.is_heading()
    }

    /// What kind of place it is. Never which one: that's for a line of measurements.
    pub fn kind(&self) -> &'static str {
        match self {
            CollectionId::All => "All Photos",
            CollectionId::Favorites => "Favorites",
            CollectionId::Album(_) => "an album",
            CollectionId::Media(kind) => kind.title(),
            CollectionId::Burst(_) => "a burst",
            CollectionId::Folder(_) | CollectionId::Albums | CollectionId::MediaTypes => "a list",
        }
    }

    /// A part of the library with a heading over it, not a place someone made.
    pub fn is_heading(&self) -> bool {
        matches!(self, CollectionId::Albums | CollectionId::MediaTypes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: CollectionId,
    /// As the person named it. Empty for the ones that have no name of their own.
    pub title: String,
    /// How many photos, when the library knows without counting.
    pub count: Option<usize>,
    /// Someone made it, so photos can be put in and taken out.
    pub takes_photos: bool,
}

/// Which end of the library's own lists comes first. Albums always keep their own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryOrder {
    NewestFirst,
    /// The owner's choice (2026-12-24), as in Apple's Photos: Next goes forward in time. People come
    /// for the newest ones, so a list opens at its end.
    #[default]
    OldestFirst,
}

/// Sort by when each was taken. A library hands the whole lot over in no useful order, and many
/// photos share a second, so the id settles ties and the deck comes out the same every time.
/// Photos without a date go to the end where the oldest are, or a list would open at one of those.
pub fn sort_by_date(items: &mut [LibraryItem], order: LibraryOrder) {
    items.sort_unstable_by(|a, b| {
        let dates = match (a.taken, b.taken) {
            (Some(x), Some(y)) if order == LibraryOrder::NewestFirst => y.cmp(&x),
            (Some(x), Some(y)) => x.cmp(&y),
            (x, y) if order == LibraryOrder::NewestFirst => y.is_some().cmp(&x.is_some()),
            (x, y) => x.is_some().cmp(&y.is_some()),
        };
        dates.then_with(|| a.id.cmp(&b.id))
    });
}

/// A photo's whole file, with its edits, in memory.
#[derive(Debug, Clone)]
pub struct HeldFile {
    pub bytes: Arc<Vec<u8>>,
    /// The extension its format goes by. Not the one in the photo's name: an edited HEIC can come
    /// as a JPEG.
    pub ext: Arc<str>,
}

/// The whole files in memory, shared by a deck and what fetches for it. Few and short-lived: the
/// library keeps its own copy, so getting one again is cheap.
#[derive(Debug, Default)]
pub struct HeldFiles(Mutex<HashMap<usize, HeldFile>>);

impl HeldFiles {
    pub fn get(&self, item: usize) -> Option<HeldFile> {
        self.0.lock().unwrap().get(&item).cloned()
    }

    pub fn has(&self, item: usize) -> bool {
        self.0.lock().unwrap().contains_key(&item)
    }

    pub fn put(&self, item: usize, file: HeldFile) {
        self.0.lock().unwrap().insert(item, file);
    }

    /// Let go of every file but these.
    pub fn keep(&self, wanted: impl Fn(usize) -> bool) {
        self.0.lock().unwrap().retain(|&i, _| wanted(i));
    }
}

/// An album, or all of a library.
pub struct LibrarySource {
    items: Vec<LibraryItem>,
    files: Arc<HeldFiles>,
}

impl LibrarySource {
    pub fn new(items: Vec<LibraryItem>, files: Arc<HeldFiles>) -> Self {
        Self { items, files }
    }

    /// A deck of one photo that brings its own file.
    pub fn just(file: HeldFile) -> Self {
        let files = HeldFiles::default();
        files.put(0, file);
        let photo = LibraryItem {
            id: "file".into(),
            ..Default::default()
        };
        Self::new(vec![photo], Arc::new(files))
    }

    /// The photo at `i`, once the library has said which one that is.
    fn known(&self, i: usize) -> Option<&LibraryItem> {
        self.items.get(i).filter(|item| item.is_known())
    }

    fn file(&self, i: usize) -> io::Result<HeldFile> {
        self.files.get(i).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "the photo's file hasn't been fetched",
            )
        })
    }
}

impl ItemSource for LibrarySource {
    fn remote(&self) -> bool {
        true
    }

    fn library_item(&self, i: usize) -> Option<&LibraryItem> {
        self.known(i)
    }

    fn stable_id(&self, i: usize) -> Option<&str> {
        self.known(i).map(|x| &*x.id)
    }

    fn logical_size(&self, i: usize) -> Option<(u32, u32)> {
        self.items
            .get(i)
            .map(|x| (x.width, x.height))
            .filter(|&(w, h)| w > 0 && h > 0)
    }

    fn decode_name(&self, i: usize) -> Option<String> {
        Some(format!("photo.{}", self.files.get(i)?.ext))
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn name(&self, i: usize) -> &str {
        self.items
            .get(i)
            .and_then(|x| x.name.as_deref())
            .unwrap_or("")
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        self.file(i).map(|f| f.bytes.as_ref().clone())
    }

    fn shared_bytes(&self, i: usize) -> io::Result<Arc<Vec<u8>>> {
        self.file(i).map(|f| f.bytes)
    }

    fn in_ram(&self, _i: usize) -> bool {
        true
    }

    fn bytes_prefix(&self, i: usize, max: usize) -> io::Result<Vec<u8>> {
        let f = self.file(i)?;
        Ok(f.bytes[..f.bytes.len().min(max)].to_vec())
    }

    fn size_hint(&self, i: usize) -> Option<u64> {
        self.files.get(i).map(|f| f.bytes.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: &str) -> LibraryItem {
        LibraryItem {
            id: id.into(),
            width: 4032,
            height: 3024,
            taken: Some(0),
            name: Some("IMG_0001.HEIC".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_photo_can_be_read_only_while_its_file_is_held() {
        let files = Arc::new(HeldFiles::default());
        let deck = LibrarySource::new(vec![photo("a"), photo("b")], files.clone());
        assert!(deck.remote());
        for i in [0, 1, 2] {
            assert!(deck.bytes(i).is_err());
            assert!(deck.bytes_prefix(i, 4).is_err());
            assert!(deck.shared_bytes(i).is_err());
            assert_eq!(deck.size_hint(i), None);
            assert_eq!(deck.decode_name(i), None);
        }
        // An edited HEIC comes as a JPEG, whatever its name says.
        let file = HeldFile {
            bytes: Arc::new(b"\xff\xd8jpeg".to_vec()),
            ext: "jpg".into(),
        };
        files.put(1, file);
        assert_eq!(deck.bytes(1).unwrap(), b"\xff\xd8jpeg");
        assert_eq!(deck.bytes_prefix(1, 2).unwrap(), b"\xff\xd8");
        assert_eq!(deck.decode_name(1).as_deref(), Some("photo.jpg"));
        assert_eq!(deck.size_hint(1), Some(6));
        assert!(deck.bytes(0).is_err(), "only that one");
        files.keep(|i| i == 0);
        assert!(deck.bytes(1).is_err());
    }

    #[test]
    fn the_whole_library_goes_by_date_with_the_undated_among_the_oldest() {
        let at = |id: &str, taken| LibraryItem { taken, ..photo(id) };
        let mut items = vec![
            at("d", None),
            at("b", Some(5)),
            at("e", Some(9)),
            at("a", Some(5)),
            at("c", None),
            at("f", Some(-3)), // before 1970
        ];
        let ids =
            |items: &[LibraryItem]| items.iter().map(|i| i.id.to_string()).collect::<String>();
        sort_by_date(&mut items, LibraryOrder::NewestFirst);
        assert_eq!(ids(&items), "eabfcd");
        sort_by_date(&mut items, LibraryOrder::OldestFirst);
        assert_eq!(ids(&items), "cdfabe");
    }

    /// Listing a large library takes half a second, and people see its newest photos before that.
    #[test]
    fn a_place_whose_photo_isnt_known_yet_is_only_a_place() {
        let deck = LibrarySource::new(vec![LibraryItem::default(), photo("b")], Arc::default());
        assert_eq!(deck.len(), 2);
        assert_eq!((deck.stable_id(0), deck.name(0)), (None, ""));
        assert!(deck.library_item(0).is_none() && deck.logical_size(0).is_none());
        assert!(deck.bytes(0).is_err());
        assert_eq!(deck.stable_id(1), Some("b"));
    }

    #[test]
    fn two_photos_with_one_name_stay_two() {
        let deck = LibrarySource::new(vec![photo("a"), photo("b")], Arc::default());
        assert_eq!(deck.name(0), deck.name(1));
        assert_ne!(deck.stable_id(0), deck.stable_id(1));
        assert_eq!(deck.path(0), None);
        assert_eq!(deck.container(), None);
        assert_eq!(deck.logical_size(0), Some((4032, 3024)));
        assert_eq!((deck.name(9), deck.stable_id(9)), ("", None));
    }
}
