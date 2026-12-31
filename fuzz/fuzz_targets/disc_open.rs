#![no_main]
//! The listing of a disc image over raw bytes (task #421). Any input gives an answer or an error.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_source::disc_fuzz::disc_listing(data);
});
