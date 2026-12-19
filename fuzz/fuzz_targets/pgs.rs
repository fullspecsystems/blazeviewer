//! Seed with the subtitle packets from the synthetic multitrack MKV.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut decoder = blaze_decode::pgs::Decoder::default();
    for (index, bytes) in data.chunks(47).enumerate() {
        decoder.push(index as u64, bytes, false, |d| {
            if let Some(p) = d.picture {
                assert!(p.x + p.w <= p.canvas_w && p.y + p.h <= p.canvas_h);
                assert_eq!(p.rgba.len(), p.w * p.h * 4);
                for px in p.rgba.chunks_exact(4) {
                    assert!(px[..3].iter().all(|c| *c <= px[3]));
                }
            }
        });
    }
});
