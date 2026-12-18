//! Fuzz the CAD drawing readers (task #169): arbitrary bytes, read as DXF (our reader) and as
//! DWG (acadrust, written back out as DXF and read by ours), must never panic, hang, or
//! over-allocate. Whatever opens is laid out and drawn small, and a DWG's saved picture is
//! decoded too.
//!
//! `blaze-decode` runs drawings under `catch_panics`, but a panic here is still a bug: acadrust is
//! a young third-party parser of a hostile binary format, and `catch_unwind` is the backstop,
//! not the design. Seed the corpus with real DWGs (spikes/dwg-reader/fetch-corpus.sh) so the
//! fuzzer starts past the header checks.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_decode::fuzz_drawing(data);
});
