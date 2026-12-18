//! Fuzz the PDF object reader (task #180.7): arbitrary bytes, read by lopdf for the Details facts
//! and the page labels, and decrypted, must never panic, hang, overflow the stack or
//! over-allocate. A folder's PDFs reach `decrypt` just by being browsed past, when they claim
//! an encryption Windows can't read.
//!
//! `pdf/objects.rs` catches panics, and this target still reports them: a panic is a bug to send
//! upstream. Seed the corpus with `crates/blaze-decode/tests/fixtures/*.pdf`, so the fuzzer starts
//! from documents that parse, encrypted ones included.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_decode::pdf::fuzz_objects(data);
});
