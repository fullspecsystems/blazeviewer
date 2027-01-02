//! Fuzz PICT (task #457): a picture's frame and any commands after it, cut off or lying about their sizes. The input's first
//! byte chooses the version and whether the 512 bytes of a file come first, so that every command is reached at once. Nothing
//! may panic, the picture is never larger than the limits, and the work one file may ask for is counted.
#![no_main]

use blaze_pict::{read, Decoded, Embedded, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let [first, rest @ ..] = data else {
        return;
    };
    let limits = Limits {
        max_side: 2_000,
        max_pixels: 1_000_000,
        max_ops: 10_000,
        max_work: 4_000_000,
        max_texts: 100,
    };
    let mut file = vec![0u8; if first & 1 == 1 { 512 } else { 0 }];
    // A frame of 64 by 48, then the version.
    file.extend([0, 0, 0, 0, 0, 0, 0, 48, 0, 64]);
    match first & 2 {
        0 => file.extend([0x11, 0x01]),
        _ => file.extend([0x00, 0x11, 0x02, 0xFF]),
    }
    file.extend(rest);
    // A decoder that says yes to every other picture, with one of a size the file chose.
    let mut asked = 0u32;
    let mut decode = |e: &Embedded| {
        asked += 1;
        let (w, h) = (u32::from(e.width).clamp(1, 64), u32::from(e.height).clamp(1, 64));
        (asked % 2 == 1).then(|| Decoded {
            width: w,
            height: h,
            rgba: vec![e.data.len() as u8; (w * h * 4) as usize],
        })
    };
    if let Ok(picture) = read(&file, &limits, &mut decode) {
        assert!(picture.width <= limits.max_side && picture.height <= limits.max_side);
        assert!(u64::from(picture.width) * u64::from(picture.height) <= limits.max_pixels);
        assert_eq!(picture.rgba.len(), picture.width as usize * picture.height as usize * 4);
        let notes = &picture.notes;
        assert!(notes.bitmaps + notes.embedded + notes.drawn_shapes > 0, "a picture has something drawn in it");
    }
});
