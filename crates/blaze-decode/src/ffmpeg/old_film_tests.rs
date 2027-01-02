//! Old films that only FFmpeg reads on Windows (tasks #456 and #458), with Flash files made here.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::sync::Arc;

use super::dovi::header_route;
use super::poster::ff_decode_video_poster;
use super::video_producer::run_ff_video_producer;
use crate::video::{
    SeekGeneration, VideoInput, VideoProducerEvent, VideoProducerMsg, VideoSessionId,
};

/// Bits, the first one on the left.
#[derive(Default)]
struct Bits(Vec<u8>, u32);

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        for n in (0..count).rev() {
            if self.1.is_multiple_of(8) {
                self.0.push(0);
            }
            *self.0.last_mut().unwrap() |= ((value >> n & 1) as u8) << (7 - self.1 % 8);
            self.1 += 1;
        }
    }
}

/// A picture in one color as Sorenson has it, 32 pixels wide and high: every block has its mean value and nothing else.
fn sorenson(number: u32, [y, u, v]: [u32; 3]) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(1, 17); // a picture begins
    bits.put(0, 5);
    bits.put(number, 8);
    bits.put(0, 3); // its size follows
    bits.put(32, 8);
    bits.put(32, 8);
    bits.put(0, 2); // it needs no other picture
    bits.put(0, 1);
    bits.put(8, 5);
    bits.put(0, 1);
    for _ in 0..4 {
        bits.put(0b1, 1);
        bits.put(0b0011, 4);
        for level in [y, y, y, y, u, v] {
            bits.put(level, 8);
        }
    }
    bits.0
}

/// A Flash file with a picture every 100 ms. `kind`: the first byte of each one, what it is and how it's packed.
fn flash(kind: u8, pictures: &[Vec<u8>]) -> Vec<u8> {
    let mut file = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
    for (n, picture) in pictures.iter().enumerate() {
        let (long, at) = (picture.len() as u32 + 1, n as u32 * 100);
        file.push(9);
        file.extend(&long.to_be_bytes()[1..]);
        file.extend(&at.to_be_bytes()[1..]);
        file.extend([0; 4]);
        file.push(kind);
        file.extend(picture);
        file.extend((long + 11).to_be_bytes());
    }
    file
}

fn red_film() -> Vec<u8> {
    let pictures: Vec<_> = (0..20).map(|n| sorenson(n, [81, 90, 240])).collect();
    flash(0x12, &pictures)
}

/// What a newer one holds. Nothing here can decode it, so there's only what says what it is.
fn film_with_h264() -> Vec<u8> {
    let begin = [
        &[0, 0, 0, 0, 1, 66, 0, 10, 0xff, 0xe1, 0, 9][..],
        &[0x67, 66, 0, 10, 0xf8, 0x41, 0xa2, 0, 0],
        &[1, 0, 4, 0x68, 0xce, 0x38, 0x80],
    ]
    .concat();
    let picture = vec![1, 0, 0, 0, 0, 0, 0, 4, 0x65, 0x88, 0x84, 0];
    flash(0x17, &[begin, picture.clone(), picture])
}

struct File(PathBuf);

impl File {
    fn new(name: &str, bytes: &[u8]) -> File {
        let path = std::env::temp_dir().join(format!("blaze-old-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        File(path)
    }

    fn input(&self) -> VideoInput {
        VideoInput::Path(self.0.clone())
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn packed(name: &str, data: Vec<u8>) -> VideoInput {
    VideoInput::Bytes {
        data: Arc::new(data),
        name: name.into(),
    }
}

/// What comes until the film ends or fails.
fn played(input: VideoInput) -> Vec<VideoProducerEvent> {
    let ((events, all), (msgs, from_us)) = (channel(), channel());
    for _ in 0..40 {
        msgs.send(VideoProducerMsg::Credit).unwrap();
    }
    std::thread::spawn(move || {
        let options = crate::VideoProducerOptions::default();
        let (id, first) = (VideoSessionId(1), SeekGeneration::FIRST);
        run_ff_video_producer(
            &input,
            None,
            id,
            first,
            events,
            from_us,
            Default::default(),
            options,
        );
    });
    let over = |e: &VideoProducerEvent| {
        use VideoProducerEvent::*;
        matches!(e, EndOfStream { .. } | Failed { .. })
    };
    let mut seen = Vec::new();
    while let Ok(event) = all.recv_timeout(std::time::Duration::from_secs(20)) {
        seen.push(event);
        if over(seen.last().unwrap()) {
            break;
        }
    }
    drop(msgs);
    seen
}

/// `red.flv` is for the shared core's tests, which can't reach what makes it. With `WRITE_FIXTURES=1` it's written anew.
#[test]
fn the_fixture_is_what_this_makes() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/video/red.flv");
    if std::env::var_os("WRITE_FIXTURES").is_some() {
        std::fs::write(file, red_film()).unwrap();
    }
    assert!(std::fs::read(file).unwrap() == red_film());
}

#[test]
fn an_old_film_is_ffmpegs_whatever_its_name() {
    let film = File::new("red.flv", &red_film());
    assert!(header_route(&film.input()));
    assert!(header_route(&packed("old/red.flv", red_film())));
    assert!(header_route(&packed("red.mp4", red_film())));
    assert!(header_route(&packed("new.flv", film_with_h264())));
    // Nor once it has been looked at, which comes first in the app.
    super::identify::identify_once(&film.0, None);
    assert!(header_route(&film.input()));
    // And an MP4 that somebody has called a Flash file is Windows' own.
    let mp4 = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/video/black_then_color.mp4"
    );
    let mp4 = std::fs::read(mp4).unwrap();
    assert!(!header_route(&File::new("film.flv", &mp4).input()));
}

#[test]
fn a_flash_film_has_a_poster_and_plays() {
    let film = File::new("play.flv", &red_film());
    for input in [film.input(), packed("play.flv", red_film())] {
        let poster = ff_decode_video_poster(&input, None, &AtomicBool::new(false)).unwrap();
        assert_eq!((poster.width, poster.height), (32, 32));
        let [r, g, b, _] = poster.pixels[..4] else {
            panic!()
        };
        assert!(r > 220 && g < 40 && b < 40, "red: {r} {g} {b}");
        let events = played(input);
        let frames = events.iter().filter_map(|e| match e {
            VideoProducerEvent::Frame(frame) => Some(frame.pts.as_millis() as u64),
            _ => None,
        });
        let frames: Vec<u64> = frames.collect();
        assert_eq!(frames, (0..20).map(|n| n * 100).collect::<Vec<_>>());
        let end = events.last();
        assert!(
            matches!(end, Some(VideoProducerEvent::EndOfStream { .. })),
            "{end:?}"
        );
    }
}

/// Our FFmpeg for Windows has no H.264. Somebody with a newer film gets that in words, and not "Decoder not found".
#[test]
fn a_newer_flash_film_says_why_it_doesnt_play() {
    if ffmpeg_next::decoder::find(ffmpeg_next::codec::Id::H264).is_some() {
        return;
    }
    let says = "Blaze can't play Flash videos with H.264 on Windows yet.";
    let input = packed("new.flv", film_with_h264());
    let poster = ff_decode_video_poster(&input, None, &AtomicBool::new(false));
    let Err(crate::DecodeError::Corrupt(why)) = poster else {
        panic!("it can't be decoded");
    };
    assert_eq!(why, says);
    let events = played(input);
    assert!(
        matches!(events.last(), Some(VideoProducerEvent::Failed { error, .. }) if error == says),
        "{events:?}"
    );
}
