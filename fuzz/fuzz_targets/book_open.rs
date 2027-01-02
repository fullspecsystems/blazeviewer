//! Fuzz ebooks (task #461): a file as a whole (ZIP, Palm database, FictionBook), or an EPUB's files without the ZIP around them. Every part is
//! read, headings are looked for in the contents, and pictures are fetched. Nothing may panic, and every place that a link leads to is there.
//!
//! Without cargo-fuzz: see `scripts/fuzz.sh`.
#![no_main]

use blaze_app_core::book::fuzz::{unpacked, whole};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    match data {
        [0, rest @ ..] => unpacked(rest),
        _ => whole(data),
    }
});
