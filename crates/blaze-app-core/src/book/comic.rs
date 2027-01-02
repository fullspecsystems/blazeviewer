//! A comic in an ebook file: nearly every page is one picture with hardly any words. P goes into it as into a `.cbz`, in the book's order, and then its pages are
//! photos like any others. Nothing is unpacked to the disk.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use blaze_source::{ItemSource, OpenProgress};

use super::html::Chapter;
use super::shelf::{self, Opened, MOST_IN_A_PICTURE};
use super::{Trouble, Volume, INSIDE};
use crate::archive::ArchiveOpenError as Error;
use crate::scan::Resolved;

/// A page with more words than this isn't a picture.
const FEW: usize = 12;
/// So many parts tell a comic from a book with a cover and some plates, and so many of them may be something else, such as a page with the publisher's address.
const LOOKS_AT: usize = 8;
const OTHERS: usize = 1;
/// A comic has at least so many pages.
const FEWEST: usize = 3;
const MOST_PAGES: usize = 20_000;

/// The pictures of a part, and whether it's hardly anything else.
fn pictures(chapter: &Chapter) -> (Vec<&str>, bool) {
    let blocks = chapter.pages.iter().flat_map(|p| &p.blocks);
    let cells = |b: &'_ crate::text_file::markdown::Block| !b.rows.is_empty();
    let (mut links, mut words) = (Vec::new(), 0);
    for block in blocks {
        words += usize::from(cells(block)) * (FEW + 1);
        for run in &block.words {
            match run.picture.starts_with(INSIDE) {
                true => links.push(&*run.picture),
                false => words += run.text.split_whitespace().count(),
            }
        }
    }
    let only = !links.is_empty() && words <= FEW;
    (links, only)
}

/// A comic's page is one picture, in a few hundred letters of HTML.
const LOOKS_INTO: usize = 256 << 10;

/// By its first parts, and without unpacking a picture. A novel is through after three small files. `off`: somebody has gone on, and the answer counts for nothing.
pub fn is_one(volume: &mut dyn Volume, off: &AtomicBool) -> bool {
    let parts = volume.book().parts.len();
    if parts < FEWEST {
        return false;
    }
    let (mut others, mut pages) = (0, 0);
    for part in 0..parts.min(LOOKS_AT) {
        if off.load(Ordering::Relaxed) {
            return false;
        }
        let chapter = volume.begins(part, LOOKS_INTO);
        match chapter.is_some_and(|(c, _)| pictures(&c).1) {
            true => pages += 1,
            false => others += 1,
        }
        if others > OTHERS {
            return false;
        }
    }
    pages + 1 >= FEWEST
}

/// The pages of a comic, as an archive of pictures.
pub struct Comic {
    path: PathBuf,
    volume: Mutex<Opened>,
    /// How each page is called, and the picture's link.
    pages: Vec<(String, String)>,
}

impl ItemSource for Comic {
    fn len(&self) -> usize {
        self.pages.len()
    }

    fn name(&self, i: usize) -> &str {
        self.pages.get(i).map_or("", |(name, _)| name)
    }

    fn container(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        let (_, link) = self.pages.get(i).ok_or(io::ErrorKind::NotFound)?;
        let mut volume = self.volume.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = volume.picture(link, MOST_IN_A_PICTURE);
        bytes.ok_or_else(|| io::Error::other("this page can't be read"))
    }

    /// Any page is as quick to read as any other.
    fn random_access(&self) -> bool {
        true
    }
}

/// Reads which pictures there are. Called on a worker.
pub fn open(path: &Path, progress: &OpenProgress) -> crate::archive_open::ArchiveResult {
    (pages_of(path, progress), None)
}

fn pages_of(path: &Path, progress: &OpenProgress) -> Result<Resolved, Error> {
    let file = std::fs::File::open(path).map_err(|e| Error::Unsupported(e.to_string()))?;
    let volume = shelf::open_book(Box::new(io::BufReader::new(file)));
    let mut volume = volume.map_err(|why| match why {
        Trouble::Locked => {
            Error::Unsupported("This book is locked by the store it came from.".into())
        }
        _ => Error::Unsupported("Blaze can't read this book.".into()),
    })?;
    let parts = volume.book().parts.len();
    progress.set_total(parts as u64);
    let (mut pages, mut endings) = (Vec::new(), HashMap::<String, String>::new());
    for part in 0..parts {
        if progress.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let Some((chapter, _)) = volume.chapter(part) else {
            continue;
        };
        for link in pictures(&chapter).0 {
            if pages.len() >= MOST_PAGES {
                break;
            }
            let ending = endings.entry(link.to_string()).or_insert_with(|| {
                let name = super::decode_name(link);
                // A Kindle's picture has only a number, and its bytes say what it is.
                let ending = name.rsplit_once('.').map(|(_, e)| e.to_string());
                ending.unwrap_or_else(|| "jpg".into())
            });
            let name = format!("Page {}.{ending}", pages.len() + 1);
            pages.push((name, link.to_string()));
        }
        progress.add_done(1);
    }
    if pages.is_empty() {
        return Err(Error::Empty);
    }
    let comic = Comic {
        path: path.into(),
        volume: Mutex::new(volume),
        pages,
    };
    Ok(Resolved {
        source: Arc::new(comic),
        root: path.to_owned(),
        scan_root: None,
        recursive: false,
        start: 0,
    })
}
