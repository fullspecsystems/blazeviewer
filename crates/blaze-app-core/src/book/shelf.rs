//! A book that stays open while somebody reads in it. Everything here asks a drive or unpacks something, so it runs on a worker and never on the window's thread.

use std::collections::HashMap;
use std::io::{BufReader, Cursor, Read, Seek};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use super::epub::{Epub, Zipped};
use super::html::Place;
use super::{Book, Trouble};
use crate::text_file::markdown::Page;
use crate::text_file::session::{Input, MOST_INSIDE};

/// A picture that's larger stays away.
const MOST_IN_A_PICTURE: usize = 64 << 20;

trait File: Read + Seek + Send {}
impl<T: Read + Seek + Send> File for T {}
type Opened = Epub<Zipped<Box<dyn File>>>;

#[derive(Default)]
pub struct Shelf(Mutex<Option<Opened>>);

/// What a worker brings from a book.
pub struct Came {
    /// Only with the first chapter.
    pub book: Option<Book>,
    pub part: usize,
    pub pages: Vec<Arc<Page>>,
    pub places: HashMap<String, Place>,
}

fn open(input: &Input, off: &AtomicBool) -> Option<Box<dyn File>> {
    Some(match input {
        Input::File(path) | Input::Passing(path, _) => {
            input.wait_for_somebody(off).ok()?;
            Box::new(BufReader::new(std::fs::File::open(path).ok()?))
        }
        Input::Inside(source, item, _) => {
            let small = |n: u64| n <= MOST_INSIDE;
            if !source.size_hint(*item).is_none_or(small) {
                return None;
            }
            let bytes = source.shared_bytes(*item).ok()?;
            Box::new(Cursor::new(Shared(bytes)))
        }
        Input::Made(_) => return None,
    })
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

    pub fn picture(&self, link: &str) -> Option<Vec<u8>> {
        self.lock().as_mut()?.picture(link, MOST_IN_A_PICTURE)
    }

    /// The book, if it isn't open yet, and one of its parts.
    pub fn read(&self, input: &Input, part: usize, off: &AtomicBool) -> Result<Came, Trouble> {
        let mut shelf = self.lock();
        let mut book = None;
        if shelf.is_none() {
            let file = open(input, off).ok_or(Trouble::Damaged)?;
            let epub = Epub::open(Zipped::open(file)?)?;
            book = Some(epub.book.clone());
            *shelf = Some(epub);
        }
        let epub = shelf.as_mut().ok_or(Trouble::Damaged)?;
        // One that can't be read has nothing in it, and the book goes on after it.
        let (chapter, _) = epub.chapter(part).unwrap_or_default();
        Ok(Came {
            book,
            part,
            pages: chapter.pages.into_iter().map(Arc::new).collect(),
            places: chapter.places,
        })
    }
}
