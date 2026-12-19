//! Fuzz the SPS colour reader (`crates/blaze-decode/src/vui.rs`): arbitrary bytes, read as an
//! HEVC and an H.264 Annex B stream, must never panic, hang or over-allocate. Windows reaches it
//! for every HEVC or H.264 video it opens, from the parameter sets Media Foundation hands over.
//!
//! Seed the corpus with the parameter sets in `vui.rs`'s tests, behind `00 00 00 01`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_decode::fuzz_vui(data);
});
