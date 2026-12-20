//! Length-prefixed HEVC with embedded Dolby Vision enhancement NALs.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_decode::fuzz_dovi_nal(data);
});
