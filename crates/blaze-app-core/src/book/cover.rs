//! A book's cover, as its small picture in Browse and the Thumbnails panel. Only on a worker, and whoever asks has seen to it that the file isn't in the cloud.

use std::sync::atomic::{AtomicBool, Ordering};

use blaze_decode::{DecodeError, DecodedImage, FitBox};
use blaze_source::ItemSource;

use super::shelf::{open_book, open_item, Opened, MOST_IN_A_PICTURE};
use super::INSIDE;

/// A first page with more words than this isn't a cover with a picture on it.
const FEW: usize = 12;

/// `NothingToShow`: it has none, or the book can't be read. Then its icon stays.
pub fn small(
    source: &dyn ItemSource,
    item: usize,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    let none = || DecodeError::NothingToShow("This book has no cover.".into());
    let goes_on = || match cancel.load(Ordering::Acquire) {
        true => Err(DecodeError::Corrupt("decode cancelled".into())),
        false => Ok(()),
    };
    let file = open_item(source, item).ok_or_else(none)?;
    goes_on()?;
    let mut book = open_book(file).map_err(|_| none())?;
    goes_on()?;
    let named = book.book().cover.as_ref().map(|c| format!("{INSIDE}{c}"));
    let link = named
        .or_else(|| on_the_first_page(&mut book))
        .ok_or_else(none)?;
    let bytes = book.picture(&link, MOST_IN_A_PICTURE).ok_or_else(none)?;
    goes_on()?;
    let name = link.strip_prefix(INSIDE).unwrap_or(&link);
    blaze_decode::decode_named_bytes(name, &bytes, fit, true)
}

/// The only picture there, if there's hardly anything else.
fn on_the_first_page(book: &mut Opened) -> Option<String> {
    let (chapter, _) = book.chapter(0)?;
    let runs = || {
        chapter
            .pages
            .iter()
            .flat_map(|p| &p.blocks)
            .flat_map(|b| &b.words)
    };
    let mut pictures = runs().filter(|r| r.picture.starts_with(INSIDE));
    let first = pictures.next()?.picture.clone();
    let words = runs().filter(|r| r.picture.is_empty());
    let words: usize = words.map(|r| r.text.split_whitespace().count()).sum();
    (pictures.next().is_none() && words <= FEW).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode_pool::Purpose;
    use blaze_source::FsSource;

    fn of(name: &str) -> Result<DecodedImage, DecodeError> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
        let source = FsSource::new(vec![format!("{folder}{name}").into()]);
        let _on = crate::text_file::force(true);
        let fit = Some(crate::thumbs::thumb_fit());
        let never = AtomicBool::new(false);
        crate::engine::decode_item_for(&source, 0, fit, true, Purpose::Thumb, &never)
    }

    #[test]
    fn a_books_small_picture_is_its_cover() {
        for name in [
            "everything.epub",
            "cover-in-svg.epub",
            "epub2-ncx.epub",
            "everything.fb2",
        ] {
            let image = of(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(image.width > 1 && image.height > 1, "{name}");
        }
    }

    /// Nothing that's wrong with a book gives a broken picture, and a picture that says it's huge isn't made.
    #[test]
    fn without_one_its_icon_stays() {
        for name in [
            "mimetype-last.epub",
            "adobe.epub",
            "just-a-zip.epub",
            "cut-off.epub",
            "empty.epub",
            "bad-picture.fb2",
        ] {
            let got = of(name).map(|i| (i.width, i.height));
            assert!(
                matches!(got, Err(DecodeError::NothingToShow(_))),
                "{name}: {got:?}"
            );
        }
        assert!(of("huge-picture.epub").is_err());
    }

    #[test]
    fn a_book_has_a_small_picture_and_a_text_has_none() {
        let _on = crate::text_file::force(true);
        let files = vec!["/a/b.epub".into(), "/a/c.txt".into(), "/a/d.jpg".into()];
        let source = FsSource::new(files);
        let has = |i| crate::video::has_small_picture(&source, i);
        assert_eq!([has(0), has(1), has(2)], [true, false, true]);
    }
}
