//! Films in Flash and RealMedia as Blaze opens them (tasks #456 and #458): made-up and damaged files from memory,
//! for the poster, for what the header says, and for the first pictures of playing. FFmpeg reads these formats for
//! us, so this is about how we call it: nothing may crash, hang, or take memory without end.
//!
//! It needs FFmpeg, so the crate has it behind a feature:
//! `FUZZ_FEATURES=films scripts/fuzz.sh film_open 60 FOLDER-OF-SEEDS`.
//!
//! FFmpeg's own code has no counters for the fuzzer to go by unless it was built with them, so it can't tell
//! which change got further inside a reader. Files that are nearly right are the best to begin with: small films
//! made with `ffmpeg` from a test pattern and a tone, one for each codec it can write into `.flv` and `.rm`.
//!
//! **With a sanitizer in FFmpeg**, a read or a write outside of its bounds inside FFmpeg's C code ends the run
//! instead of going unseen. Build the pinned FFmpeg a second time, into a folder of its own, with the flags of
//! `scripts/build-ffmpeg-macos.sh` and `--toolchain=clang-asan` (and never into the folder that the app links).
//! Then, with `ASAN` as that folder and `RT` as the folder of clang's `libclang_rt.asan_osx_dynamic.dylib`:
//!
//! ```sh
//! PKG_CONFIG_LIBDIR=$ASAN/lib/pkgconfig FUZZ_FEATURES=films \
//!   FUZZ_RUSTFLAGS="-Clink-arg=-Wl,-rpath,$ASAN/lib -Clink-arg=-Wl,-rpath,$RT" \
//!   scripts/fuzz.sh film_open 3600 FOLDER-OF-SEEDS
//! ```
//!
//! To find which part a file is about, `FILM_STEP` is `poster`, `facts` or `play`, and the others are left out.
//!
//! This program needs no sanitizer of its own for that. The libraries are found by the paths linked in, as a
//! `DYLD_…` variable doesn't get through the script to the program. `ASAN_OPTIONS=verbosity=1` with `-runs=1`
//! says whether the sanitizer started.
#![no_main]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;

use blaze_decode::{
    FitBox, SeekGeneration, VideoInput, VideoProducerEvent, VideoProducerMsg, VideoProducerOptions,
    VideoSessionId,
};
use libfuzzer_sys::fuzz_target;

/// The most pictures that playing is asked for.
const PICTURES: usize = 8;

/// The one part that's wanted, if `FILM_STEP` names one.
fn only_step() -> Option<&'static str> {
    static ONLY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ONLY.get_or_init(|| std::env::var("FILM_STEP").ok())
        .as_deref()
}

fuzz_target!(|data: &[u8]| {
    // RealMedia begins with a dot, and everything else is called Flash here. FFmpeg goes by what's inside, among
    // the formats that a film may be.
    let name = match data.first() {
        Some(b'.') => "a.rm",
        _ => "a.flv",
    };
    let input = VideoInput::Bytes {
        data: Arc::new(data.to_vec()),
        name: name.into(),
    };
    let step = |name: &str| only_step().is_none_or(|only| only == name);
    // The poster, as a tile asks for it, and what the header says.
    let small = Some(FitBox {
        max_width: 256,
        max_height: 256,
    });
    if step("poster") {
        let _ = blaze_decode::ff_decode_video_poster(&input, small, &AtomicBool::new(false));
    }
    if step("facts") {
        let _ = blaze_decode::ff_clip_facts(&input);
    }
    if !step("play") {
        return;
    }
    // Playing: credit for the first pictures, and whatever comes is taken and dropped. Both ways a renderer can ask
    // for its pictures, by turns.
    let mut options = VideoProducerOptions::default();
    (options.planar, options.supports_p010) = (data.len() % 2 == 1, data.len() % 2 == 1);
    let ((events, all), (msgs, asked)) = (channel(), channel());
    for _ in 0..PICTURES {
        let _ = msgs.send(VideoProducerMsg::Credit);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let producer = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let (id, first) = (VideoSessionId(1), SeekGeneration::FIRST);
            blaze_decode::run_ff_video_producer(
                &input, None, id, first, events, asked, stop, options,
            )
        }
    });
    let mut pictures = 0;
    while let Ok(event) = all.recv_timeout(Duration::from_secs(4)) {
        match event {
            VideoProducerEvent::EndOfStream { .. } | VideoProducerEvent::Failed { .. } => break,
            VideoProducerEvent::Frame(_) => {
                pictures += 1;
                if pictures == PICTURES {
                    break;
                }
            }
            _ => {}
        }
    }
    // As when somebody goes on to the next item.
    stop.store(true, Ordering::Relaxed);
    drop((msgs, all));
    let _ = producer.join();
});
