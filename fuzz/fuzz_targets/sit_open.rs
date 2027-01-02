//! Fuzz StuffIt's door into the viewer (task #423): any bytes as an archive, a MacBinary file or BinHex, opened as the app
//! opens one, and every item read whole and by its beginning. Nothing may panic, no item is larger than the budget, and no
//! name is one that could leave its folder. (`sit` fuzzes the reader below this door.)
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    blaze_source::stuffit_fuzz::sit_open(data);
});
