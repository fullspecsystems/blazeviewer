//! Fuzz SAUCE (task #173): the record at the end of a scene file and its comment block. Any
//! bytes must give a record or none, never a panic, and the artwork must end inside the file.
//! The bytes are also put behind a real record's first bytes, so that the fields are reached.
#![no_main]

use blaze_ansi::sauce;
use libfuzzer_sys::fuzz_target;

fn check(bytes: &[u8]) {
    let (record, end) = sauce::find(bytes);
    assert!(end <= bytes.len());
    let Some(record) = record else {
        assert_eq!(end, bytes.len());
        return;
    };
    assert!(end + 128 <= bytes.len());
    assert!(record.comments.len() <= 255);
    assert!(record
        .comments
        .iter()
        .all(|line| line.chars().count() <= 64));
    assert!(record.title.chars().count() <= 35);
    assert!(record.font.chars().count() <= 22);
    // What it says about the picture is asked for, whatever kind it claims to be.
    let _ = (record.columns(), record.rows(), record.ice());
    let _ = (record.nine(), record.dos_aspect());
    if let Some(date) = record.date {
        assert!(date.year >= 1 && date.month <= 12 && date.day <= 31);
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
    // The same bytes as a record's fields: the last 121 of them after `SAUCE00`, and what's
    // before as the file, where a comment block may be.
    if data.len() >= 121 {
        let (before, fields) = data.split_at(data.len() - 121);
        let mut file = before.to_vec();
        file.extend(b"SAUCE00");
        file.extend(fields);
        check(&file);
        // And with a comment block where the count says, so that it's believed.
        let lines = fields[104 - 7] as usize;
        let mut file = before.to_vec();
        file.extend(b"COMNT");
        file.extend(
            before
                .iter()
                .cycle()
                .take(lines * 64)
                .chain(b"SAUCE00")
                .chain(fields),
        );
        if !before.is_empty() || lines == 0 {
            check(&file);
        }
    }
});
