//! Fuzz StuffIt (task #423): an archive's first bytes, the older container's or StuffIt 5's, and anything after them, by itself or inside MacBinary, and BinHex
//! letters of any kind. Listing has to end, every fork it lists has to be read to an end, and what comes out is never longer than the limit or than the header
//! said. Nothing may panic.
#![no_main]

use std::io::Cursor;

use blaze_sit::{from_binhex, list, read, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let [first, rest @ ..] = data else {
        return;
    };
    let limits = Limits {
        max_entries: 500,
        max_depth: 16,
        max_packed: 1 << 20,
        max_unpacked: 1 << 20,
    };
    // As BinHex letters: whatever they are, unwrapping ends, and gives no more than it may.
    if first & 4 != 0 {
        let mut letters = b"(This file must be converted with BinHex 4.0)\r:".to_vec();
        letters.extend(rest);
        if let Ok(inside) = from_binhex(&letters, 1 << 16) {
            assert!(inside.data.len() <= 1 << 16);
        }
        return;
    }
    // The archive's own first bytes, so that every header after them is reached at once: the classic container's, or
    // StuffIt 5's with its first entry right after them.
    let mut archive = Vec::new();
    if first & 8 != 0 {
        archive.extend(b"StuffIt (c)1997-2001 Aladdin Systems, Inc., http://www.aladdinsys.com/StuffIt/\r\n");
        archive.extend([0x1A, 0, 5, 0]);
        archive.extend((100 + rest.len() as u32).to_be_bytes());
        archive.extend(100u32.to_be_bytes());
        archive.extend([0, 1, 0, 0, 0, 100, 0, 0]);
    } else {
        archive.extend(b"SIT!\0\x01\0\0\0\0rLau");
        archive.push(1 + (first & 1));
        archive.extend([0u8; 7]);
    }
    archive.extend(rest);
    let mut file = Vec::new();
    if first & 2 != 0 {
        // Inside the oldest kind of MacBinary, which has no sum to get right.
        file.extend([0, 1, b'a']);
        file.resize(83, 0);
        file.extend((archive.len() as u32).to_be_bytes());
        file.resize(128, 0);
    }
    file.extend(&archive);
    let Ok(listed) = list(&mut Cursor::new(&file), &limits) else {
        return;
    };
    assert!(listed.entries.len() <= limits.max_entries);
    for (i, entry) in listed.entries.iter().enumerate() {
        assert!(listed.folders_of(i).len() <= limits.max_depth);
        for fork in [&entry.data, &entry.resource] {
            if let Ok(unpacked) = read(&mut Cursor::new(&file), &listed, fork, &limits) {
                assert_eq!(unpacked.bytes.len() as u64, fork.unpacked);
                assert!(fork.unpacked <= limits.max_unpacked);
            }
        }
    }
});
