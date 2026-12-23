//! A folder that plays a photo library (task #88), for trying the app's windows without touching
//! anyone's photos. Only in debug builds or with the `pretend-library` feature, and only when `BLAZE_PRETEND_LIBRARY` names
//! the folder: its pictures and videos are All Photos, and each subfolder is an album. A picture with
//! a `.mov` of the same name is a Live Photo. Pictures take
//! `BLAZE_PRETEND_MS` to come from "iCloud" (300).

use blaze_app_core::library_fetch::{Event, Known, PhotoProvider, Sink, Want};
use blaze_app_core::library_view::PhotoLibrary;
use blaze_decode::FitBox;
use blaze_source::library::{
    Collection, CollectionId, HeldFile, LibraryItem, LibraryKind, LibraryOrder, MediaKind,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct PretendLibrary(PathBuf);

impl PretendLibrary {
    pub(crate) fn from_env() -> Option<Self> {
        std::env::var_os("BLAZE_PRETEND_LIBRARY").map(|dir| Self(dir.into()))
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
    fn start(&self, token: u64, id: &str, want: Want, network: bool, sink: &Sink) {
        let (path, sink) = (PathBuf::from(id), sink.clone());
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
                if !network {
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

impl PretendLibrary {
    fn list(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        let mut files = match which {
            CollectionId::Album(dir) => inside(Path::new(&**dir), false),
            _ => inside(&self.0, false),
        };
        if *which == CollectionId::Favorites {
            files = files.into_iter().step_by(3).collect();
        }
        let size = |path: &Path| {
            let bytes = std::fs::read(path).ok()?;
            let name = path.file_name()?.to_str()?;
            let image = blaze_decode::decode_named_bytes(name, &bytes, None, true).ok()?;
            Some((image.orig_width, image.orig_height))
        };
        let mut items: Vec<LibraryItem> = files
            .iter()
            .enumerate()
            .filter_map(|(i, path)| {
                if is_film(path) && path.with_extension("jpg").exists() {
                    return None; // part of a Live Photo
                }
                let kind = match () {
                    () if is_film(path) => LibraryKind::Video { seconds: 5 },
                    () if path.with_extension("mov").exists() => LibraryKind::LivePhoto,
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
                    favorite: i % 3 == 0,
                    name: None,
                })
            })
            .collect();
        items.retain(|item| match which {
            CollectionId::Media(MediaKind::Videos) => {
                matches!(item.kind, LibraryKind::Video { .. })
            }
            CollectionId::Media(_) => item.kind == LibraryKind::LivePhoto,
            _ => true,
        });
        if !matches!(which, CollectionId::Album(_)) {
            blaze_source::library::sort_by_date(&mut items, order);
        }
        items
    }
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
                let mut kinds = [MediaKind::Videos, MediaKind::LivePhotos]
                    .map(count)
                    .to_vec();
                kinds.retain(|c| c.count != Some(0));
                return kinds;
            }
            Some(_) => return Vec::new(),
        };
        if parent.is_none() {
            let albums = !inside(&dir, true).is_empty();
            let mut top = vec![CollectionId::All, CollectionId::Favorites];
            top.extend(albums.then_some(CollectionId::Albums));
            top.push(CollectionId::MediaTypes);
            return top.into_iter().map(own).collect();
        }
        let mut all = Vec::new();
        all.extend(inside(&dir, true).into_iter().map(|dir| {
            let id: Arc<str> = dir.to_string_lossy().into();
            let folder = !inside(&dir, true).is_empty();
            let title = dir.file_name().unwrap_or_default().to_string_lossy().into();
            Collection {
                count: (!folder).then(|| inside(&dir, false).len()),
                takes_photos: false,
                id: match folder {
                    true => CollectionId::Folder(id),
                    false => CollectionId::Album(id),
                },
                title,
            }
        }));
        all
    }

    /// With `BLAZE_PRETEND_LIST_MS`, three photos come at once and the whole list only then.
    fn first_items(
        &self,
        which: &CollectionId,
        order: LibraryOrder,
        _: usize,
    ) -> Option<Vec<LibraryItem>> {
        list_takes()?;
        let mut items = self.list(which, order);
        items.truncate(3);
        Some(items)
    }

    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        std::thread::sleep(list_takes().unwrap_or_default());
        self.list(which, order)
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

    fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}

    fn changes(&self) -> u64 {
        0
    }

    fn gone(&self, _: &CollectionId) -> Vec<Arc<str>> {
        Vec::new()
    }
}
