#![no_main]
//! An audio file's tags and what FFmpeg gets to see of it (task #179). Seeds: the audio corpus'
//! small files.
use blaze_tags::{rate_control, tags, view, ReadAt};
use libfuzzer_sys::fuzz_target;

/// Counts what's read: a small file must never cost a lot.
struct Counted<'a>(&'a [u8], u64);

impl ReadAt for Counted<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = ReadAt::read_at(&mut self.0, at, buf)?;
        self.1 += n as u64;
        Ok(n)
    }
}

fuzz_target!(|bytes: &[u8]| {
    let mut src = Counted(bytes, 0);
    let found = tags(&mut src);
    for picture in &found.pictures {
        if let Ok(all) = picture.load(&mut src, 1 << 20) {
            assert_eq!(all.len() as u64, picture.len());
        }
    }
    let mut src = Counted(bytes, 0);
    rate_control(&mut src);
    assert!(src.1 <= 64 * 1024 + 40);
    let mut src = Counted(bytes, 0);
    if let Ok(v) = view(&mut src) {
        assert!(v.len <= bytes.len() as u64);
        let mut whole = bytes[..v.len as usize].to_vec();
        v.apply(0, &mut whole);
        let mut halves = bytes[..v.len as usize].to_vec();
        let (a, b) = halves.split_at_mut(v.len as usize / 2);
        v.apply(0, a);
        v.apply(v.len / 2, b);
        assert_eq!(whole, halves);
    }
});
