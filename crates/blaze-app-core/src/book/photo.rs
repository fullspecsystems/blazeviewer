//! A page of a book that's only a picture is shown as a photo: it fits the window, and every key for zooming and moving works on it (the owner, 2027-01-01). For as long as
//! such a page is on the screen, the book's item is that picture for the viewer ([`crate::video::item_kind`]). For the file browser, the filters and the small pictures it
//! stays the book that it is, as with a drawing whose source is shown.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use super::html::Chapter;
use super::INSIDE;

#[derive(Clone, Debug)]
pub struct Photo {
    /// For the decoder, and never the book's own ([`super::decode_name`]).
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
}

static ALL: LazyLock<RwLock<HashMap<PathBuf, Photo>>> = LazyLock::new(Default::default);
/// How many there are. Everybody asks for every file, and hardly ever is there one.
static COUNT: AtomicUsize = AtomicUsize::new(0);

pub fn set(path: &Path, photo: Option<Photo>) {
    let mut all = ALL.write().unwrap_or_else(|e| e.into_inner());
    match photo {
        Some(photo) => _ = all.insert(path.to_path_buf(), photo),
        None => _ = all.remove(path),
    }
    COUNT.store(all.len(), Ordering::Release);
}

/// The page of this file that's on the screen, if it's only a picture.
pub fn of(path: &Path) -> Option<Photo> {
    if COUNT.load(Ordering::Acquire) == 0 {
        return None;
    }
    let all = ALL.read().unwrap_or_else(|e| e.into_inner());
    all.get(path).cloned()
}

pub fn is_on(path: &Path) -> bool {
    COUNT.load(Ordering::Acquire) > 0 && of(path).is_some()
}

/// The link of the only thing on this page, if that's a picture.
pub(super) fn only_picture(chapter: &Chapter) -> Option<&str> {
    let [page] = &chapter.pages[..] else {
        return None;
    };
    let runs = || page.blocks.iter().flat_map(|b| &b.words);
    let bare = page
        .blocks
        .iter()
        .all(|b| b.rows.is_empty() && b.marker.is_empty());
    let words =
        |r: &crate::text_file::markdown::Run| r.picture.is_empty() && !r.text.trim().is_empty();
    let mut pictures = runs().filter(|r| !r.picture.is_empty());
    let first = pictures.next().filter(|r| r.picture.starts_with(INSIDE))?;
    (bare && pictures.next().is_none() && !runs().any(words)).then_some(&*first.picture)
}
