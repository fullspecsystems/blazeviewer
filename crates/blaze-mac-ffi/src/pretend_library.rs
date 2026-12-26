//! A folder that plays a photo library (task #88), for trying the app's windows without touching
//! anyone's photos. Only in debug builds or with the `pretend-library` feature, and only when `BLAZE_PRETEND_LIBRARY` names
//! the folder: its pictures and videos are All Photos, and each subfolder is an album. A picture with
//! a `.mov` of the same name is a Live Photo. Pictures take
//! `BLAZE_PRETEND_MS` to come from "iCloud" (300).
//!
//! It can be changed (task #258), in memory only: the folder on disk stays as it is. With
//! `BLAZE_PRETEND_ANSWER=no` it refuses every change, and with `never` it does them without a word.

use blaze_app_core::library_change::{Answer, Change, PhotoId, Reply};
use blaze_app_core::library_fetch::{Event, Known, PhotoProvider, Reach, Sink, Want};
use blaze_app_core::library_model::{Album, LibraryModel};
use blaze_app_core::library_view::{Opening, PhotoLibrary};
use blaze_decode::FitBox;
use blaze_source::library::{
    Collection, CollectionId, HeldFile, LibraryItem, LibraryKind, LibraryOrder, MediaKind,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub(crate) struct PretendLibrary(PathBuf, OnceLock<Arc<Mutex<LibraryModel>>>);

impl PretendLibrary {
    pub(crate) fn from_env() -> Option<Self> {
        std::env::var_os("BLAZE_PRETEND_LIBRARY").map(|dir| Self(dir.into(), OnceLock::new()))
    }
}

fn inside(dir: &Path, folders: bool) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    all.retain(|p| p.is_dir() == folders && !p.file_name().is_some_and(|n| n == ".DS_Store"));
    all.sort();
    all
}

fn is_film(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "mov" || e == "mp4")
}

/// The file to play for `id`: the video itself, or the film beside a picture.
pub(crate) fn film(id: &str, motion: bool) -> String {
    let path = PathBuf::from(id);
    let path = if motion {
        path.with_extension("mov")
    } else {
        path
    };
    path.to_string_lossy().into()
}

fn picture(path: &Path, edge: Option<u32>) -> Option<Event> {
    let bytes = std::fs::read(path).ok()?;
    let name = path.file_name()?.to_str()?.to_owned();
    let Some(edge) = edge else {
        let ext = path.extension()?.to_str()?.into();
        let bytes = Arc::new(bytes);
        return Some(Event::File(HeldFile { bytes, ext }));
    };
    let fit = FitBox {
        max_width: edge,
        max_height: edge,
    };
    let image = blaze_decode::decode_named_bytes(&name, &bytes, Some(fit), false).ok()?;
    Some(Event::Picture(Box::new(image)))
}

impl PhotoProvider for PretendLibrary {
    fn start(&self, token: u64, id: &str, want: Want, reach: Reach, sink: &Sink) {
        // One in a burst has a number behind it.
        let file = id.split('#').next().unwrap_or(id);
        let (path, sink) = (PathBuf::from(file), sink.clone());
        if matches!(want, Want::Middle | Want::Full)
            && std::env::var_os("BLAZE_PRETEND_LOG").is_some()
        {
            eprintln!(
                "[pretend] {want:?} {}",
                path.file_name().unwrap_or_default().display()
            );
        }
        std::thread::spawn(move || {
            let edge = match want {
                Want::Quick | Want::Tile => Some(256),
                Want::Middle => Some(1024),
                Want::Full => None,
                // Everything is "in iCloud".
                Want::Here | Want::Local => return sink.send(token, Event::Failed),
                Want::Format => {
                    let ext = path.extension().and_then(|e| e.to_str());
                    let known = ext.map(|e| Known {
                        ext: e.to_lowercase().into(),
                        name: path.file_name().and_then(|n| n.to_str()).map(Into::into),
                    });
                    return sink.send(token, known.map_or(Event::Failed, Event::Format));
                }
            };
            if want.uses_network() {
                if reach == Reach::Here {
                    return sink.send(token, Event::Failed);
                }
                let ms = std::env::var("BLAZE_PRETEND_MS").ok();
                let ms = ms.and_then(|ms| ms.parse().ok()).unwrap_or(300);
                sink.send(token, Event::Progress);
                std::thread::sleep(Duration::from_millis(ms));
            }
            sink.send(token, picture(&path, edge).unwrap_or(Event::Failed));
        });
    }

    fn cancel(&self, _: u64) {}
}

fn list_takes() -> Option<Duration> {
    let ms = std::env::var("BLAZE_PRETEND_LIST_MS").ok()?;
    Some(Duration::from_millis(ms.parse().ok()?))
}

/// Every folder in `dir` without folders of its own: the albums.
fn album_folders(dir: &Path) -> Vec<PathBuf> {
    let folders = inside(dir, true).into_iter();
    let each = |f: PathBuf| match inside(&f, true).is_empty() {
        true => vec![f],
        false => album_folders(&f),
    };
    folders.flat_map(each).collect()
}

fn name_of(dir: &Path) -> String {
    dir.file_name().unwrap_or_default().to_string_lossy().into()
}

impl PretendLibrary {
    /// What's in the folder, read once.
    fn model(&self) -> &Arc<Mutex<LibraryModel>> {
        self.1.get_or_init(|| {
            let mut files = inside(&self.0, false);
            let albums = album_folders(&self.0).into_iter().map(|dir| {
                let photos = inside(&dir, false);
                let ids = photos.iter().filter(|p| !beside_a_picture(p));
                let ids = ids.map(|p| p.to_string_lossy().into()).collect();
                files.extend(photos);
                Album {
                    id: dir.to_string_lossy().into(),
                    title: name_of(&dir),
                    photos: ids,
                    locked: name_of(&dir).starts_with("Shared"),
                }
            });
            let albums = albums.collect();
            let photos = files.iter().enumerate().filter_map(|(i, p)| item(i, p));
            let mut photos: Vec<LibraryItem> = photos.collect();
            blaze_source::library::sort_by_date(&mut photos, LibraryOrder::NewestFirst);
            let mut model = LibraryModel::new(photos, albums);
            // The others in a burst are the library's photos all over again.
            let still = |p: &&LibraryItem| p.kind == LibraryKind::Photo;
            let stills: Vec<_> = model.photos.iter().filter(still).cloned().collect();
            for shown in &stills {
                let more = 1..burst_of(&shown.id).unwrap_or(1);
                let one = |(n, p): (usize, &LibraryItem)| {
                    let id = format!("{}#{n}", p.id).into();
                    let taken = shown.taken.map(|t| t + n as i64 / 10);
                    (
                        shown.id.clone(),
                        LibraryItem {
                            id,
                            taken,
                            ..p.clone()
                        },
                    )
                };
                let others = more.zip(stills.iter().cycle()).map(one);
                model.behind.extend(others);
            }
            Arc::new(Mutex::new(model))
        })
    }

    fn list(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        let mut model = self.model().lock().unwrap();
        let mut items = match which {
            CollectionId::Media(_) => model.list(&CollectionId::All),
            _ => model.read(which),
        };
        items.retain(|item| match which {
            CollectionId::Media(MediaKind::Videos) => {
                matches!(item.kind, LibraryKind::Video { .. })
            }
            CollectionId::Media(MediaKind::Bursts) => burst_of(&item.id).is_some(),
            CollectionId::Media(_) => item.kind == LibraryKind::LivePhoto,
            _ => true,
        });
        if !matches!(which, CollectionId::Album(_) | CollectionId::Burst(_)) {
            blaze_source::library::sort_by_date(&mut items, order);
        }
        items
    }
}

/// `puffins burst 30.jpg` stands for thirty photos.
fn burst_of(id: &str) -> Option<usize> {
    let name = Path::new(id).file_stem()?.to_str()?;
    name.rsplit_once(" burst ")?.1.parse().ok()
}

/// The film of a Live Photo.
fn beside_a_picture(path: &Path) -> bool {
    is_film(path) && path.with_extension("jpg").exists()
}

fn item(i: usize, path: &Path) -> Option<LibraryItem> {
    if beside_a_picture(path) {
        return None;
    }
    let size = |path: &Path| {
        let bytes = std::fs::read(path).ok()?;
        let name = path.file_name()?.to_str()?;
        let image = blaze_decode::decode_named_bytes(name, &bytes, None, true).ok()?;
        Some((image.orig_width, image.orig_height))
    };
    let kind = match () {
        () if is_film(path) => LibraryKind::Video { seconds: 5 },
        () if path.with_extension("mov").exists() => LibraryKind::LivePhoto,
        () if path.extension().is_some_and(|e| e == "gif") => LibraryKind::Animated,
        () => LibraryKind::Photo,
    };
    let known = is_film(path).then_some((1280, 720));
    let (width, height) = known.or_else(|| size(path))?;
    Some(LibraryItem {
        id: path.to_string_lossy().into(),
        width,
        height,
        taken: Some(1_752_000_000 + i as i64 * 90_000),
        kind,
        favorite: i.is_multiple_of(3),
        name: None,
    })
}

impl PhotoLibrary for PretendLibrary {
    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection> {
        let own = |id| Collection {
            id,
            title: String::new(),
            count: None,
            takes_photos: false,
        };
        let dir = match parent {
            None => self.0.clone(),
            Some(CollectionId::Albums) => self.0.clone(),
            Some(CollectionId::Folder(dir)) => PathBuf::from(&**dir),
            Some(CollectionId::MediaTypes) => {
                let count = |kind| {
                    let id = CollectionId::Media(kind);
                    let count = self.list(&id, LibraryOrder::default()).len();
                    Collection {
                        count: Some(count),
                        takes_photos: false,
                        ..own(id)
                    }
                };
                let mut kinds = [MediaKind::Videos, MediaKind::LivePhotos, MediaKind::Bursts]
                    .map(count)
                    .to_vec();
                kinds.retain(|c| c.count != Some(0));
                return kinds;
            }
            Some(_) => return Vec::new(),
        };
        let model = self.model().lock().unwrap();
        if parent.is_none() {
            let albums = !model.albums.is_empty();
            let mut top = vec![CollectionId::All, CollectionId::Favorites];
            top.extend(albums.then_some(CollectionId::Albums));
            top.push(CollectionId::MediaTypes);
            return top.into_iter().map(own).collect();
        }
        let of = |a: &Album| Collection {
            id: CollectionId::Album(a.id.clone()),
            title: a.title.clone(),
            count: Some(a.photos.len()),
            takes_photos: !a.locked,
        };
        let mut all: Vec<Collection> = inside(&dir, true)
            .into_iter()
            .filter_map(|dir| {
                let id: Arc<str> = dir.to_string_lossy().into();
                if inside(&dir, true).is_empty() {
                    return model.albums.iter().find(|a| a.id == id).map(of);
                }
                Some(Collection {
                    title: name_of(&dir),
                    ..own(CollectionId::Folder(id))
                })
            })
            .collect();
        if parent == Some(&CollectionId::Albums) {
            let made = |a: &&Album| !Path::new(&*a.id).is_absolute();
            all.extend(model.albums.iter().filter(made).map(of));
        }
        all
    }

    /// With `BLAZE_PRETEND_LIST_MS`, a few photos come at once and the whole list only then.
    fn opening(&self, which: &CollectionId, order: LibraryOrder, _: usize) -> Option<Opening> {
        list_takes()?;
        let mut items = self.list(which, LibraryOrder::NewestFirst);
        let total = items.len();
        items.truncate(4);
        match which.goes_by_date() {
            true => Opening::newest_of(items, total, order),
            false => Opening::first_of(items, total),
        }
    }

    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        std::thread::sleep(list_takes().unwrap_or_default());
        self.list(which, order)
    }

    fn bursts(&self) -> blaze_app_core::bursts::BurstSizes {
        self.model().lock().unwrap().bursts()
    }

    fn date_text(&self, taken: i64, _: Option<&str>) -> Option<String> {
        Some(format!("Day {}", (taken - 1_752_000_000) / 90_000 + 1))
    }

    /// Whoever pretends is from Vancouver, and it's always summer.
    fn utc_offset(&self, _: i64, zone: Option<&str>) -> i64 {
        let hours = match zone {
            Some("Europe/Paris" | "Europe/Oslo") => 2,
            Some("America/Edmonton") => -6,
            _ => -7,
        };
        hours * 3600
    }

    fn clock_code(&self, _: i64, zone: &str) -> Option<String> {
        let canada = zone == "America/Edmonton";
        Some(if canada { "MDT" } else { "GMT+2" }.into())
    }

    /// A trip around the world. Every fifth photo doesn't know.
    fn taken_at(&self, id: &str) -> Option<(f64, f64)> {
        let sights = [
            (49.3017, -123.1417),
            (51.3217, -116.1860),
            (48.8584, 2.2945),
            (62.1015, 7.0941),
        ];
        let sum = id.bytes().map(usize::from).sum::<usize>();
        sights.get(sum % 5).copied()
    }

    /// Every third one or so.
    fn is_shared(&self, id: &str) -> bool {
        id.bytes().map(usize::from).sum::<usize>() % 3 == 0
    }

    fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}

    fn changes(&self) -> u64 {
        self.model().lock().unwrap().changes()
    }

    fn gone(&self, which: &CollectionId) -> Vec<Arc<str>> {
        self.model().lock().unwrap().gone(which)
    }

    fn came(&self, which: &CollectionId) -> bool {
        self.model().lock().unwrap().came(which)
    }

    fn albums_changed(&self) -> u64 {
        self.model().lock().unwrap().albums_changed()
    }

    fn has_any(&self, photos: &[PhotoId]) -> bool {
        self.model().lock().unwrap().has_any(photos)
    }

    fn can_change(&self) -> bool {
        true
    }

    fn change(&self, change: Change, reply: Reply) {
        let model = self.model().clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let answer = std::env::var("BLAZE_PRETEND_ANSWER").unwrap_or_default();
            if answer == "no" {
                return reply(Answer::Refused);
            }
            let done = model.lock().unwrap().apply(&change);
            match &*answer {
                "never" => std::mem::forget(reply),
                _ => reply(done),
            }
        });
    }
}
