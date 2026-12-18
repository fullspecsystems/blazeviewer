//! # pdftext
//!
//! Pure-Rust PDF text extraction that keeps the geometry: every letter with where it sits, the
//! words and lines they form, and the ruling lines drawn on the page. Built for reading tables out of
//! generated reports (statements, invoices, bordereaux), where *where* a figure is matters as much as
//! what it says.
//!
//! - No native code, no unsafe code.
//! - Opens damaged files the way viewers do: a broken index is rebuilt by scanning.
//! - Encrypted files: RC4 40–128, AES-128 and AES-256, with the user or the owner password.
//! - [`Document`] is `Send + Sync`: read pages on as many threads as you like.
//!
//! ```no_run
//! let bytes = std::fs::read("statement.pdf").unwrap();
//! let document = pdftext::Document::open(bytes).unwrap();
//! for page in document.pages() {
//!     let content = page.content();
//!     for line in content.lines() {
//!         println!("{}", line.text);
//!     }
//!     let rules = content.rules(8.0, 2.5);
//!     println!("{} ruling lines", rules.len());
//! }
//! ```

mod cmap;
mod crypt;
mod document;
mod encoding;
mod error;
mod filters;
mod font;
mod geometry;
mod guard;
mod layout;
mod lexer;
mod marks;
mod object;
mod page;
mod text;
mod truetype;
mod unlock;

pub use document::Document;
pub use error::{Error, Result};
pub use geometry::{Matrix, Point, Rect};
pub use guard::{Budget, Spent, metered, trace, traced};
pub use layout::{Line, Word, lines, words};
pub use marks::{Colour, ColourSpace, Image, ImageEncoding, ImageMark, Mark, Paint, PathMark, PathSegment};
pub use object::{Dictionary, Name, Object, ObjectId, Stream};
pub use page::{Letter, Limits, Orientation, Page, PageContent, Rule, Stop};
pub use text::decode_text_string;

#[cfg(test)]
mod tests {
    #[test]
    fn document_is_shareable() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<crate::Document>();
    }
}
