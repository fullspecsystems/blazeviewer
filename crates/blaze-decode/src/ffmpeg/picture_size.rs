//! How large a film's picture may be (2027-01-02).
//!
//! A header of a few bytes names any size, and FFmpeg decodes what it names unless its caller says otherwise. A Flash
//! file of 394 bytes whose picture said 18,976 by 8,200 took 2.3 GB for its poster and its first pictures. Found by
//! fuzzing (`film_open`).
//!
//! So a film has a limit by its codec, in two places:
//! - the size that the probe found is checked before any decoder is opened ([`check`], from
//!   [`super::probe::video_facts`], which everything that decodes goes through);
//! - every decoder for pictures is made by [`context`], which tells FFmpeg the same limit. It holds for a size that
//!   changes on the way, too: such a picture isn't decoded.
//!
//! Nobody makes a decoder's context for pictures any other way: a test looks through this folder for it.
//!
//! **What's left, and why.** Before any of this, FFmpeg's own look at a file (`avformat_find_stream_info`) decodes the
//! first picture with a decoder of its own where the container doesn't say the size, as in Flash. That decoder takes
//! what the picture says, up to FFmpeg's own 268 million pixels: 250 to 450 MB for some hundredths of a second, from
//! a file of 300 bytes (measured with FFmpeg 8.1.4). Our limit can't be handed to it: the options of that call go by
//! the streams that are there when it begins, and Flash, MPEG and transport streams make theirs while they're read.
//! It's bounded and soon over, and every way around it adds code to the door that every film goes through, so it
//! stays as it is (the team lead's decision, 2027-01-02).

use ffmpeg_next as ff;

/// What the card of such a film says. US English.
pub const TOO_LARGE: &str = "This video's picture is too large for Blaze.";

/// For what films are made with today. It leaves room for 12K (12,288 by 6,480 is 80 million) and for large 360°
/// films.
const MOST_TODAY: u64 = 100_000_000;

/// For every other codec, such as Sorenson, VP6, the screen codecs, RealVideo, MPEG-1, 2 and 4, and WMV. Nothing real
/// in those is larger than 4K, which is 9 million.
const MOST_OTHERWISE: u64 = 16_000_000;

/// The most pixels that one picture of a film in this codec may have.
pub(crate) fn most_pixels(codec: ff::codec::Id) -> u64 {
    use ff::codec::Id;
    match codec {
        Id::H264 | Id::HEVC | Id::VVC | Id::AV1 | Id::VP8 | Id::VP9 => MOST_TODAY,
        // What cameras and editing programs write.
        Id::PRORES | Id::DNXHD | Id::CFHD | Id::MJPEG | Id::JPEG2000 | Id::FFV1 => MOST_TODAY,
        _ => MOST_OTHERWISE,
    }
}

/// Whether a picture of this size is within what its codec may have. Otherwise the sentence for the person watching.
pub(crate) fn check(codec: ff::codec::Id, width: u32, height: u32) -> Result<(), String> {
    match u64::from(width) * u64::from(height) <= most_pixels(codec) {
        true => Ok(()),
        false => Err(TOO_LARGE.into()),
    }
}

/// A decoder's context for a stream of pictures, not yet opened, and held to the most that its codec may have:
/// FFmpeg then refuses a picture that says more, at the start or on the way, before it takes memory for it.
pub(crate) fn context(of: ff::codec::Parameters) -> Result<ff::codec::context::Context, ff::Error> {
    let codec = of.id();
    let mut context = ff::codec::context::Context::from_parameters(of)?;
    hold(&mut context, codec);
    Ok(context)
}

/// The same for a context that wasn't made from a stream's parameters. Before it's opened.
pub(crate) fn hold(context: &mut ff::codec::context::Context, codec: ff::codec::Id) {
    // SAFETY: the caller's own context. `max_pixels` is an option of FFmpeg's for its callers, read whenever a
    // decoder sets a picture's size.
    unsafe { (*context.as_mut_ptr()).max_pixels = most_pixels(codec) as i64 };
}

#[cfg(all(test, any(feature = "ffvideo", all(windows, feature = "ffprobe"))))]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::channel;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::video::{
        SeekGeneration, VideoInput, VideoProducerEvent, VideoProducerMsg, VideoSessionId,
    };
    use crate::{DecodeError, FitBox};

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

    /// A picture as Sorenson has it, in one grey, that says it has this size. It holds four blocks of 16 pixels, which
    /// is all of a picture of 32 by 32 and next to nothing of a larger one.
    fn sorenson(number: u32, (width, height): (u32, u32)) -> Vec<u8> {
        let mut bits = Bits::default();
        bits.put(1, 17); // a picture begins
        bits.put(0, 5);
        bits.put(number, 8);
        match width < 256 && height < 256 {
            true => {
                bits.put(0, 3); // its size follows, in 8 bits each
                bits.put(width, 8);
                bits.put(height, 8);
            }
            false => {
                bits.put(1, 3); // in 16 bits each
                bits.put(width, 16);
                bits.put(height, 16);
            }
        }
        bits.put(0, 2); // it needs no other picture
        bits.put(0, 1);
        bits.put(8, 5);
        bits.put(0, 1);
        for _ in 0..4 {
            bits.put(0b1, 1);
            bits.put(0b0011, 4);
            for _ in 0..6 {
                bits.put(128, 8);
            }
        }
        bits.0
    }

    /// A Flash file of such pictures, ten a second, each with the size it says.
    fn flash(sizes: &[(u32, u32)]) -> VideoInput {
        let mut file = b"FLV\x01\x01\x00\x00\x00\x09\x00\x00\x00\x00".to_vec();
        for (n, size) in sizes.iter().enumerate() {
            let picture = sorenson(n as u32, *size);
            let long = picture.len() as u32 + 1;
            file.push(9);
            file.extend(&long.to_be_bytes()[1..]);
            file.extend(&(n as u32 * 100).to_be_bytes()[1..]);
            file.extend([0; 4]);
            file.push(0x12);
            file.extend(picture);
            file.extend((long + 11).to_be_bytes());
        }
        VideoInput::Bytes {
            data: Arc::new(file),
            name: "a.flv".into(),
        }
    }

    /// What playing gives until the film ends or fails: the sizes of its pictures, and why it failed if it did.
    fn played(input: VideoInput) -> (Vec<(u32, u32)>, Option<String>) {
        let ((events, all), (msgs, asked)) = (channel(), channel());
        for _ in 0..40 {
            msgs.send(VideoProducerMsg::Credit).unwrap();
        }
        std::thread::spawn(move || {
            let options = crate::VideoProducerOptions::default();
            let (id, first) = (VideoSessionId(1), SeekGeneration::FIRST);
            let stop = Default::default();
            crate::run_ff_video_producer(&input, None, id, first, events, asked, stop, options);
        });
        let (mut sizes, mut why) = (Vec::new(), None);
        while let Ok(event) = all.recv_timeout(Duration::from_secs(20)) {
            match event {
                VideoProducerEvent::Frame(frame) => sizes.push((frame.width, frame.height)),
                VideoProducerEvent::Failed { error, .. } => {
                    why = Some(error);
                    break;
                }
                VideoProducerEvent::EndOfStream { .. } => break,
                _ => {}
            }
        }
        drop(msgs);
        (sizes, why)
    }

    const SMALL: Option<FitBox> = Some(FitBox {
        max_width: 256,
        max_height: 256,
    });

    /// The file that the fuzzer found, made here: its pictures say 18,976 by 8,200 in a few hundred bytes. The poster
    /// and playing took 2.3 GB and four seconds for it. Now both say at once that its picture is too large.
    #[test]
    fn a_film_whose_picture_says_more_than_its_codec_has_isnt_decoded() {
        let film = || flash(&[(18_976, 8_200); 6]);
        let began = Instant::now();
        let poster = crate::ff_decode_video_poster(&film(), SMALL, &AtomicBool::new(false));
        match poster {
            Err(DecodeError::Corrupt(why)) => assert_eq!(why, TOO_LARGE),
            Err(other) => panic!("the poster failed otherwise: {other}"),
            Ok(picture) => panic!("a poster of {} by {}", picture.width, picture.height),
        }
        let (pictures, why) = played(film());
        assert_eq!((pictures.len(), why.as_deref()), (0, Some(TOO_LARGE)));
        // Refused by what the probe found. (Decoded, it took four seconds.)
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
    }

    /// A film of the same codec and an ordinary size is what it was.
    #[test]
    fn a_film_of_an_ordinary_size_plays() {
        let film = || flash(&[(32, 32); 6]);
        let poster = crate::ff_decode_video_poster(&film(), SMALL, &AtomicBool::new(false));
        let poster = poster.unwrap();
        assert_eq!((poster.orig_width, poster.orig_height), (32, 32));
        let (pictures, why) = played(film());
        assert_eq!((pictures, why), (vec![(32, 32); 6], None));
    }

    /// The largest size that a decoder takes on while it's given all of a film's packets, with its context made
    /// by `make`.
    fn largest_size_taken(
        film: VideoInput,
        make: fn(ff::codec::Parameters) -> Result<ff::codec::context::Context, ff::Error>,
    ) -> (u32, u32) {
        let mut opened = super::super::io::FfInput::open(&film, None).unwrap();
        let index = super::super::probe::video_facts(opened.ctx())
            .unwrap()
            .index;
        let parameters = opened.ctx().stream(index).unwrap().parameters();
        let mut decoder = make(parameters).unwrap().decoder().video().unwrap();
        let (mut packet, mut picture) = (ff::Packet::empty(), ff::frame::Video::empty());
        let mut largest = (decoder.width(), decoder.height());
        while super::super::read_into_reused(&mut packet, opened.ctx()).is_ok() {
            if packet.stream() != index {
                continue;
            }
            let _ = decoder.send_packet(&packet);
            while decoder.receive_frame(&mut picture).is_ok() {}
            let now = (decoder.width(), decoder.height());
            if u64::from(now.0) * u64::from(now.1) > u64::from(largest.0) * u64::from(largest.1) {
                largest = now;
            }
        }
        largest
    }

    /// The size may change on the way, and a film goes on after that. A picture in the middle that says it's huge
    /// isn't decoded: FFmpeg is told the limit, and refuses it before it takes memory for it.
    #[test]
    fn a_picture_in_the_middle_cant_say_more_either() {
        let film = || {
            let mut sizes = vec![(32, 32); 3];
            sizes.extend([(18_976, 8_200); 2]);
            sizes.extend([(32, 32); 3]);
            flash(&sizes)
        };
        // FFmpeg's own context takes whatever size a picture names. This is why ours is needed.
        let plain = ff::codec::context::Context::from_parameters;
        assert_eq!(largest_size_taken(film(), plain), (18_976, 8_200));
        // Ours doesn't.
        assert_eq!(largest_size_taken(film(), context), (32, 32));
        // And playing gives the pictures of the size that the film began with, and no other.
        let (pictures, _) = played(film());
        assert!(!pictures.is_empty());
        assert!(
            pictures.iter().all(|&size| size == (32, 32)),
            "{pictures:?}"
        );
    }

    #[test]
    fn the_limit_goes_by_the_codec() {
        use ff::codec::Id;
        // 12K in what films are made with today, and 4K in what they were made with.
        for codec in [
            Id::H264,
            Id::HEVC,
            Id::VVC,
            Id::AV1,
            Id::VP9,
            Id::PRORES,
            Id::CFHD,
            Id::MJPEG,
        ] {
            assert_eq!(check(codec, 12_288, 6_480), Ok(()));
            assert_eq!(check(codec, 10_000, 10_000), Ok(()));
            assert_eq!(check(codec, 10_001, 10_000), Err(TOO_LARGE.into()));
        }
        for codec in [
            Id::FLV1,
            Id::VP6F,
            Id::RV40,
            Id::MPEG4,
            Id::MPEG2VIDEO,
            Id::WMV3,
        ] {
            assert_eq!(check(codec, 4_096, 2_160), Ok(()));
            assert_eq!(check(codec, 4_000, 4_000), Ok(()));
            assert_eq!(check(codec, 4_001, 4_000), Err(TOO_LARGE.into()));
        }
    }

    /// Every decoder for pictures is made by [`context`]: nothing else in this crate makes a context from a
    /// stream's parameters, apart from the decoders of sound and of subtitles.
    #[test]
    fn nobody_else_makes_a_decoder_for_pictures() {
        let crate_src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![crate_src.join("ff_live.rs")];
        let folder = std::fs::read_dir(crate_src.join("ffmpeg")).unwrap();
        files.extend(folder.flatten().map(|entry| entry.path()));
        let mut elsewhere = Vec::new();
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            // Sound, subtitles, and this file.
            if ["audio_decoder.rs", "cues.rs", "picture_size.rs"].contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            // The sound of a Live Photo is the one other use.
            let sound = usize::from(name == "ff_live.rs");
            let made = text.matches("Context::from_parameters").count();
            if made > sound {
                elsewhere.push(format!("{name}: {made} from parameters"));
            }
            // A context that's made without parameters is held to the limit by hand.
            let (bare, held) = ("Context::new_with_codec", "picture_size::hold(");
            if text.matches(bare).count() > text.matches(held).count() {
                elsewhere.push(format!("{name}: a bare context that isn't held"));
            }
        }
        assert!(elsewhere.is_empty(), "{elsewhere:?}");
    }
}
