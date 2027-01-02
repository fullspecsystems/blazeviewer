//! A book that stays open while somebody reads in it. Everything here asks a drive or unpacks something, so it runs on a worker and never on the window's thread.

use std::collections::HashMap;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use blaze_source::ItemSource;

use super::epub::{Epub, Zipped};
use super::fb2::{self, Fb2};
use super::html::{Chapter, Place};
use super::kindle::Kindle;
use super::photo::Photo;
use super::{decode, Book, Container, Got, Trouble, Volume};
use crate::text_file::markdown::{Block, Kind, Page, Run};
use crate::text_file::session::{Input, MOST_INSIDE};

/// A picture that's larger stays away.
pub(super) const MOST_IN_A_PICTURE: usize = 64 << 20;

pub trait File: Read + Seek + Send {}
impl<T: Read + Seek + Send> File for T {}
pub(super) type Opened = Box<dyn Volume>;

/// Opens it by what's in it. What it's called says only that it's a book.
pub(super) fn open_book(mut file: Box<dyn File>) -> Result<Opened, Trouble> {
    let size = file.seek(SeekFrom::End(0)).map_err(|_| Trouble::Damaged)?;
    file.rewind().map_err(|_| Trouble::Damaged)?;
    let mut head = Vec::new();
    let read = file.by_ref().take(68).read_to_end(&mut head);
    read.and_then(|_| file.rewind())
        .map_err(|_| Trouble::Damaged)?;
    if head.starts_with(b"PK") {
        let mut zip = Zipped::open(file)?;
        let names = zip.names();
        // One that somebody has packed to pass it on.
        let packed = names.iter().find(|n| n.to_lowercase().ends_with(".fb2"));
        return match packed.filter(|_| !names.iter().any(|n| n == "META-INF/container.xml")) {
            // Text and letters for pictures get a few times smaller in a ZIP, and not a thousand times.
            Some(name) => {
                let most = (50 * size as usize).clamp(8 << 20, fb2::MOST);
                fictionbook(zip.read(name, most).ok_or(Trouble::Damaged)?)
            }
            None => Ok(Box::new(Epub::open(zip)?)),
        };
    }
    // A Palm database says what it holds, and every other one than a book is refused there.
    let palm = [&b"BOOKMOBI"[..], b"TEXtREAd", b"appl"];
    if head
        .get(60..)
        .is_some_and(|kind| palm.iter().any(|p| kind.starts_with(p)))
    {
        return Ok(Box::new(Kindle::open(file)?));
    }
    let mut bytes = Vec::new();
    let read = file.take(fb2::MOST as u64 + 1).read_to_end(&mut bytes);
    read.map_err(|_| Trouble::Damaged)?;
    let cut = bytes.len() > fb2::MOST;
    fictionbook(Got { bytes, cut })
}

/// A longer one is read alone: a folder of them has several workers, and each takes some hundred megabytes for a moment.
const ALONE: usize = 8 << 20;

fn fictionbook(got: Got) -> Result<Opened, Trouble> {
    static ONE: Mutex<()> = Mutex::new(());
    let long = got.bytes.len() > ALONE;
    let _one = long.then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()));
    match got.cut {
        true => Err(Trouble::TooLarge),
        false => Ok(Box::new(Fb2::open(&decode(&got.bytes))?)),
    }
}

#[derive(Default)]
pub struct Shelf(Mutex<Option<Opened>>);

/// What a worker brings from a book.
pub struct Came {
    /// Only with the first chapter.
    pub book: Option<Book>,
    pub part: usize,
    pub pages: Vec<Arc<Page>>,
    pub places: HashMap<String, Place>,
    /// It's only a picture, and that's shown as a photo.
    pub photo: Option<Photo>,
}

fn open(input: &Input, off: &AtomicBool) -> Option<Box<dyn File>> {
    match input {
        Input::File(path) | Input::Passing(path, _) => {
            input.wait_for_somebody(off).ok()?;
            open_file(path)
        }
        Input::Inside(source, item, _) => open_item(source.as_ref(), *item),
        Input::Made(_) => None,
    }
}

fn open_file(path: &Path) -> Option<Box<dyn File>> {
    Some(Box::new(BufReader::new(std::fs::File::open(path).ok()?)))
}

/// A file, or one in an archive, which is unpacked into memory if it isn't too large.
pub(super) fn open_item(source: &dyn ItemSource, item: usize) -> Option<Box<dyn File>> {
    if let Some(path) = source.path(item) {
        return open_file(path);
    }
    if source.size_hint(item).is_some_and(|n| n > MOST_INSIDE) {
        return None;
    }
    let bytes = source.shared_bytes(item).ok()?;
    Some(Box::new(Cursor::new(Shared(bytes))))
}

/// A page of one sentence by Blaze.
pub(crate) fn note(words: &str) -> Chapter {
    let words = vec![Run {
        text: words.into(),
        italic: true,
        ..Run::default()
    }];
    let block = Block {
        kind: Kind::Paragraph,
        words,
        ..Block::default()
    };
    let pages = vec![Page {
        blocks: vec![block],
    }];
    Chapter {
        pages,
        ..Chapter::default()
    }
}

struct Shared(Arc<Vec<u8>>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Shelf {
    fn lock(&self) -> MutexGuard<'_, Option<Opened>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `off`: another page is on the screen by now, and a chapter may be waiting for the book.
    pub fn picture(&self, link: &str, off: &AtomicBool) -> Option<Vec<u8>> {
        let mut shelf = self.lock();
        if off.load(Ordering::Relaxed) {
            return None;
        }
        shelf.as_mut()?.picture(link, MOST_IN_A_PICTURE)
    }

    /// The book, if it isn't open yet, and one of its parts.
    pub fn read(&self, input: &Input, part: usize, off: &AtomicBool) -> Result<Came, Trouble> {
        let mut shelf = self.lock();
        // Somebody has gone on while this waited for the book.
        if off.load(Ordering::Relaxed) {
            return Err(Trouble::Damaged);
        }
        let mut book = None;
        if shelf.is_none() {
            let file = open(input, off).ok_or(Trouble::Damaged)?;
            let mut volume = open_book(file)?;
            let comic = super::comic::is_one(volume.as_mut(), off);
            if off.load(Ordering::Relaxed) {
                return Err(Trouble::Damaged);
            }
            book = Some(Book {
                comic,
                ..volume.book().clone()
            });
            *shelf = Some(volume);
        }
        let volume = shelf.as_mut().ok_or(Trouble::Damaged)?;
        // A part that can't be read says so in its place, and one that's cut at its end.
        let (mut chapter, cut) = match volume.chapter(part) {
            Some(read) => read,
            None => (note("Blaze can't read this part of the book."), false),
        };
        if cut {
            let more = note("This part is too long to be shown whole.").pages;
            match chapter.pages.last_mut() {
                Some(last) => last.blocks.extend(more.into_iter().flat_map(|p| p.blocks)),
                None => chapter.pages = more,
            }
        }
        super::headings::from_contents(&mut chapter, &volume.book().contents, part);
        let photo = super::photo::only_picture(&chapter).and_then(|link| {
            Some(Photo {
                name: super::decode_name(link),
                bytes: Arc::new(volume.picture(link, MOST_IN_A_PICTURE)?),
            })
        });
        Ok(Came {
            book,
            part,
            pages: chapter.pages.into_iter().map(Arc::new).collect(),
            places: chapter.places,
            photo,
        })
    }
}
