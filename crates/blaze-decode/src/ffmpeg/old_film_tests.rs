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

/// A Flash file. Of each picture: its time in ms, the first byte (what it is and how it's packed), and the rest.
fn flash(pictures: &[(u32, u8, Vec<u8>)]) -> Vec<u8> {
    let mut file = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
    for (at, kind, picture) in pictures {
        let long = picture.len() as u32 + 1;
        file.push(9);
        file.extend(&long.to_be_bytes()[1..]);
        file.extend(&at.to_be_bytes()[1..]);
        file.extend([0; 4]);
        file.push(*kind);
        file.extend(picture);
        file.extend((long + 11).to_be_bytes());
    }
    file
}

fn red_film() -> Vec<u8> {
    let red = |n| (n * 100, 0x12, sorenson(n, [81, 90, 240]));
    flash(&(0..20).map(red).collect::<Vec<_>>())
}

/// What most of them have held since about 2008, made from an MP4 of ours: the same H.264, packed as Flash packs it.
fn film_with_h264(mp4: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/video");
    let input = VideoInput::Path(path.join(mp4));
    let mut opened = super::io::FfInput::open(&input, None).unwrap();
    let index = super::probe::video_facts(opened.ctx()).unwrap().index;
    let stream = opened.ctx().stream(index).unwrap();
    let (parameters, unit) = (stream.parameters(), f64::from(stream.time_base()));
    let begin = unsafe {
        let p = &*parameters.as_ptr();
        std::slice::from_raw_parts(p.extradata, p.extradata_size as usize)
    };
    let mut all = vec![(0, 0x17, [&[0, 0, 0, 0], begin].concat())];
    let (mut packet, mut first) = (ffmpeg_next::Packet::empty(), None);
    while super::read_into_reused(&mut packet, opened.ctx()).is_ok() {
        if packet.stream() != index {
            continue;
        }
        let ms = |t: i64| (t as f64 * unit * 1000.0).round() as i64;
        let (dts, pts) = (ms(packet.dts().unwrap()), ms(packet.pts().unwrap()));
        let first = *first.get_or_insert(dts);
        let (kind, wait) = (
            if packet.is_key() { 0x17 } else { 0x27 },
            (pts - dts) as u32,
        );
        let data = [&[1], &wait.to_be_bytes()[1..], packet.data().unwrap()].concat();
        all.push(((dts - first) as u32, kind, data));
    }
    flash(&all)
}

/// The header of a film in H.264 whose pictures have so many blocks of 16 pixels, as Flash and MP4 keep it.
fn h264_header(across: u32, down: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    // A number in the form that H.264 writes most of them: as many zeros as it has digits after the first.
    let number = |bits: &mut Bits, n: u32| bits.put(n + 1, 63 - 2 * (n + 1).leading_zeros());
    bits.put(0x67, 8);
    bits.put(66, 8); // Baseline
    bits.put(0, 8);
    bits.put(62, 8); // the highest level there is
    for n in [0, 0, 2, 1] {
        number(&mut bits, n);
    }
    bits.put(0, 1);
    number(&mut bits, across - 1);
    number(&mut bits, down - 1);
    bits.put(0b11001, 5); // no fields, nothing cut off, and the end
    let pictures = [0x68, 0xce, 0x38, 0x80];
    let mut header = vec![1, 66, 0, 62, 0xff, 0xe1, 0, bits.0.len() as u8];
    header.extend(bits.0);
    header.extend([1, 0, pictures.len() as u8]);
    header.extend(pictures);
    header
}

/// Flash can hold codecs that came after it, which neither our FFmpeg nor what we ask of Windows covers.
fn film_with_vp9() -> Vec<u8> {
    let begin = b"vp09\x01\x00\x00\x00\x00\x0a\x80\x01\x01\x01\x00\x00".to_vec();
    flash(&[
        (0, 0x90, begin),
        (0, 0x91, b"vp09\x00\x00\x00\x82\x49\x83\x42".to_vec()),
    ])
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
    played_with(input, Default::default())
}

fn played_with(input: VideoInput, options: crate::VideoProducerOptions) -> Vec<VideoProducerEvent> {
    let ((events, all), (msgs, from_us)) = (channel(), channel());
    for _ in 0..40 {
        msgs.send(VideoProducerMsg::Credit).unwrap();
    }
    std::thread::spawn(move || {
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
    assert!(header_route(&packed(
        "new.flv",
        film_with_h264("frame_index.mp4")
    )));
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

/// `frame_index.mp4` has 30 pictures in a second, each a grey of its own: the one numbered `n` is 16 + 8 `n`. Only the first is a key picture.
#[test]
fn a_flash_film_with_h264_plays_and_every_picture_is_the_right_one() {
    let number = |grey: u8| (f64::from(grey) - 16.0) / 8.0;
    let input = packed("new.flv", film_with_h264("frame_index.mp4"));
    let events = played(input.clone());
    let mut frames = Vec::new();
    for event in &events {
        if let VideoProducerEvent::Frame(f) = event {
            assert_eq!((f.width, f.height), (64, 48));
            frames.push((f.pts.as_millis() as i64, number(f.pixels[0])));
        }
    }
    assert_eq!(frames.len(), 30, "{events:?}");
    for (n, (at, grey)) in frames.iter().enumerate() {
        assert!((at - n as i64 * 1000 / 30).abs() <= 1, "{n} at {at} ms");
        assert!((grey - n as f64).abs() < 0.5, "{n} is {grey}");
    }
    let end = events.last();
    assert!(
        matches!(end, Some(VideoProducerEvent::EndOfStream { .. })),
        "{end:?}"
    );
    // Copy Frame, in any order.
    for n in [15, 29, 2] {
        let at = std::time::Duration::from_millis(n * 1000 / 30 + 5);
        let one = super::frame_at::ff_decode_frame_at(&input, at, true, &AtomicBool::new(false));
        let grey = number(one.unwrap().pixels[0]);
        assert!((grey - n as f64).abs() < 0.5, "{n} is {grey}");
    }
}

/// Goes to these times one after the other. Of each: the time in ms and how many pictures are asked for there, of which the first comes back.
fn jumps(input: VideoInput, to: &[(u64, usize)]) -> Vec<crate::VideoFrame> {
    let ((events, all), (msgs, from_us)) = (channel(), channel());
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
    let mut now = SeekGeneration::FIRST;
    let mut go = |&(to, pictures): &(u64, usize)| {
        now = now.next();
        msgs.send(VideoProducerMsg::SeekTo {
            target: std::time::Duration::from_millis(to),
            generation: now,
            preview_window: Default::default(),
        })
        .unwrap();
        for _ in 0..pictures {
            msgs.send(VideoProducerMsg::Credit).unwrap();
        }
        loop {
            match all.recv_timeout(std::time::Duration::from_secs(20)) {
                Ok(VideoProducerEvent::Frame(f)) if f.seek_generation == now => break f,
                Ok(VideoProducerEvent::Failed { error, .. }) => panic!("{error}"),
                Ok(_) => {}
                Err(e) => panic!("{to} ms: {e}"),
            }
        }
    };
    to.iter().map(&mut go).collect()
}

/// The time line, while it plays and after the end: the picture is the one of that time.
#[test]
fn a_flash_film_with_h264_goes_where_the_time_line_says() {
    let input = packed("new.flv", film_with_h264("frame_index.mp4"));
    let numbers = [20, 3, 29, 0, 11];
    // After the first jump so many that the film is over when the next one comes.
    let to = numbers.map(|n| (n * 1000 / 30, if n == 20 { 15 } else { 2 }));
    for (n, frame) in numbers.into_iter().zip(jumps(input, &to)) {
        let grey = (f64::from(frame.pixels[0]) - 16.0) / 8.0;
        assert!((grey - n as f64).abs() < 0.5, "{n} is {grey}");
    }
}

/// The size, the edge that's cut off and the colors are those of Windows' own player for the same film.
#[test]
fn a_flash_film_with_h264_looks_as_it_does_in_an_mp4() {
    for name in ["black_then_color.mp4", "multitrack.mp4", "two-track.m2ts"] {
        let never = AtomicBool::new(false);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/video");
        let Ok(mp4) = crate::mf_poster::decode_video_poster(&path.join(name), None, &never) else {
            panic!("{name}");
        };
        let input = packed("new.flv", film_with_h264(name));
        let flash = ff_decode_video_poster(&input, None, &never).unwrap();
        assert_eq!((flash.width, flash.height), (mp4.width, mp4.height));
        let off = flash.pixels.iter().zip(&mp4.pixels);
        let off = off.map(|(a, b)| a.abs_diff(*b)).max();
        eprintln!("{name}: {} x {}, {off:?} off", mp4.width, mp4.height);
        assert!(off.unwrap() <= 6, "{name}: {off:?}");
    }
}

/// H.264 of Windows' own decoder is held to the same size as FFmpeg's ([`super::picture_size`]), and the person watching gets the same words.
#[test]
fn a_flash_film_with_h264_can_be_too_large() {
    let says = super::picture_size::TOO_LARGE;
    let header = [&[0, 0, 0, 0][..], &h264_header(1_186, 513)].concat(); // 18,976 by 8,208
    let input = packed("huge.flv", flash(&[(0, 0x17, header)]));
    let poster = ff_decode_video_poster(&input, None, &AtomicBool::new(false));
    let Err(crate::DecodeError::Corrupt(why)) = poster else {
        panic!("it's too large");
    };
    assert_eq!(why, says);
    let events = played(input);
    assert!(
        matches!(events.last(), Some(VideoProducerEvent::Failed { error, .. }) if error == says),
        "{events:?}"
    );
}

/// Our FFmpeg for Windows doesn't have every decoder. Somebody with such a film gets that in words, and not "Decoder not found".
#[test]
fn a_flash_film_that_nothing_decodes_says_so() {
    let says = "Blaze can't play Flash videos with VP9 on Windows yet.";
    let input = packed("new.flv", film_with_vp9());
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

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/video");
    std::fs::read(path.join(name)).unwrap()
}

/// An MPEG program stream with the pictures of these films of ours, one after the other.
fn program_stream(films: &[&str]) -> Vec<u8> {
    let stamp = |kind: u8, t: i64| {
        let part = |by: u32| (t >> by) as u8;
        let ends = |by: u32| part(by) << 1 | 1;
        [
            kind << 4 | (part(30) & 7) << 1 | 1,
            part(22),
            ends(15),
            part(7),
            ends(0),
        ]
    };
    let (mut file, mut begins) = (Vec::new(), 90_000);
    for film in films {
        let mut opened = super::io::FfInput::open(&packed(film, fixture(film)), None).unwrap();
        let index = super::probe::video_facts(opened.ctx()).unwrap().index;
        let (mut first, mut long) = (None, 0);
        for (stream, packet) in opened.ctx().packets() {
            if stream.index() != index {
                continue;
            }
            let shown = packet.pts().unwrap();
            let read = packet.dts().unwrap_or(shown);
            let first = *first.get_or_insert(read);
            long = long.max(shown - first);
            for (n, part) in packet.data().unwrap().chunks(60_000).enumerate() {
                let (shown, read) = (shown - first + begins, read - first + begins);
                let times = [stamp(3, shown), stamp(1, read)].concat();
                let times = if n == 0 { &times[..] } else { &[] };
                file.extend([0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8]);
                file.extend([0, 0, 1, 0xE0]);
                file.extend(((part.len() + times.len() + 3) as u16).to_be_bytes());
                file.extend([0x80, if n == 0 { 0xC0 } else { 0 }, times.len() as u8]);
                file.extend(times);
                file.extend(part);
            }
        }
        begins += long + 3003;
    }
    file
}

/// Windows' own reader never comes back from some DVD files, and has nothing for MPEG in an AVI. FFmpeg plays them for the DVDs anyway.
#[test]
fn mpeg_films_are_ffmpegs_except_in_a_transport_stream() {
    for name in ["fields.mpg", "fields-bff.avi"] {
        let film = File::new(name, &fixture(name));
        assert!(header_route(&film.input()), "{name}");
        assert!(header_route(&packed(name, fixture(name))), "{name}, packed");
        super::identify::identify_once(&film.0, None);
        assert!(header_route(&film.input()), "{name}, looked at before");
    }
    let name = "disc-still.m2ts";
    assert!(!header_route(&packed(name, fixture(name))));
    // Some recorders put H.264 into an .mpg, and that's for Windows.
    let recorded = |of| packed("recorded.mpg", program_stream(&[of]));
    assert!(header_route(&recorded("fields.mpg")));
    assert!(!header_route(&recorded("frame_index.ts")));
}

/// A recording of television goes from a film to an advertisement with another size. Everything stays in the size it began with, and nothing is
/// stretched.
#[test]
fn a_film_that_changes_its_size_plays_on() {
    let film = program_stream(&["disc-still.m2ts", "fields.mpg", "disc-still.m2ts"]);
    let all = played(packed("recorded.mpg", film));
    let frames: Vec<_> = all
        .iter()
        .filter_map(|event| match event {
            VideoProducerEvent::Frame(frame) => Some(frame),
            VideoProducerEvent::Failed { error, .. } => panic!("{error}"),
            _ => None,
        })
        .collect();
    assert!(frames.len() > 20, "{}", frames.len());
    assert!(frames.iter().all(|f| (f.width, f.height) == (1920, 1080)));
    // 160×96 is narrower than 16:9: 1800×1080, with 60 at each side.
    let small = &frames[10];
    let bright = |x: usize| {
        let at = (540 * 1920 + x) * 4;
        small.pixels[at..at + 3].iter().any(|&v| v > 60)
    };
    assert!(!bright(10) && !bright(50) && !bright(1870) && !bright(1910));
    assert!(bright(80) && bright(1840));
}

/// An interlaced picture consists of two moments. The first picture and a copied one show one of them, as playback does at that time.
#[test]
fn single_pictures_of_an_interlaced_film_are_those_of_playback() {
    let no = AtomicBool::new(false);
    for name in ["fields.mpg", "fields-bff.avi"] {
        let input = || packed(name, fixture(name));
        let all = played(input());
        let all = all.iter().filter_map(|event| match event {
            VideoProducerEvent::Frame(frame) => Some(frame),
            _ => None,
        });
        let all: Vec<_> = all.collect();
        assert_eq!(all.len(), 24);
        let poster = ff_decode_video_poster(&input(), None, &no).unwrap();
        assert!(all.iter().any(|f| f.pixels == poster.pixels), "{name}");
        for (n, frame) in all.iter().enumerate() {
            let at = frame.pts + std::time::Duration::from_millis(2);
            let copied = super::frame_at::ff_decode_frame_at(&input(), at, true, &no).unwrap();
            let off = |f: &crate::VideoFrame| -> u64 {
                let pairs = f.pixels.iter().zip(&copied.pixels);
                pairs.map(|(a, b)| u64::from(a.abs_diff(*b))).sum()
            };
            let nearest = (0..all.len()).min_by_key(|&n| off(all[n]));
            assert_eq!(nearest, Some(n), "{name}");
            // A jump to the seventh picture in the AVI lands on it, and the one before it would fill in a few lines.
            if name != "fields-bff.avi" || n / 2 != 6 {
                assert_eq!(off(frame), 0, "{name}, {n}");
            }
        }
    }
}

/// A copy is what somebody looks at. With deinterlacing off, both moments are on screen in each picture, and so they are in the copy.
#[test]
fn a_copied_frame_has_its_combs_when_playback_has_them() {
    let no = AtomicBool::new(false);
    for name in ["fields.mpg", "fields-bff.avi"] {
        let input = || packed(name, fixture(name));
        let options = crate::VideoProducerOptions {
            deinterlace: false,
            ..Default::default()
        };
        let all = played_with(input(), options);
        let all = all.iter().filter_map(|event| match event {
            VideoProducerEvent::Frame(frame) => Some(frame),
            _ => None,
        });
        let all: Vec<_> = all.collect();
        assert_eq!(all.len(), 12);
        for (n, frame) in all.iter().enumerate() {
            let at = frame.pts + std::time::Duration::from_millis(2);
            let copied = super::frame_at::ff_decode_frame_at(&input(), at, false, &no).unwrap();
            assert!(copied.pixels == frame.pixels, "{name}, {n}");
        }
    }
}

/// The packets of a program stream say when they're due, and not which ones have a whole picture. A jump that goes to the right packet has
/// nothing to show until the next whole one, 0.4 s later in this film and often more.
#[test]
fn an_mpeg_film_goes_where_the_time_line_says() {
    let film = program_stream(&["fields.mpg"; 6]);
    let input = || packed("recorded.mpg", film.clone());
    let to = [1100, 300, 2200, 0, 1500, 600].map(|ms| (ms, 2));
    for ((ms, _), frame) in to.into_iter().zip(jumps(input(), &to)) {
        let off = frame.pts.as_millis() as i64 - ms as i64;
        assert!(off.abs() <= 17, "{ms} ms: {off} ms off");
        let at = std::time::Duration::from_millis(ms);
        let no = AtomicBool::new(false);
        let copied = super::frame_at::ff_decode_frame_at(&input(), at, true, &no);
        let copied = copied.unwrap_or_else(|e| panic!("{ms} ms: {e}"));
        assert_eq!((copied.width, copied.height), (frame.width, frame.height));
    }
}
