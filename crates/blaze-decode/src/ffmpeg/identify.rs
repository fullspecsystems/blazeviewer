//! **Restricted identification** of an ambiguous container (task #179, audio plan §4): is this
//! `.mp4`, `.mkv`, `.webm` or `.mov` a video, or only sound?
//!
//! One header read on the restricted input (`restricted.rs`): the tags hidden, no secondary
//! opens, no stream discovery (so no picture is decoded), within §5.3's identification budget
//! (2 MB plus a `moov` at the end up to 8 MB, and 1 s). The answer is typed and only ever made
//! from positive evidence: a container the restricted input won't open, a budget run out, or a
//! header that lists no streams is *inconclusive*, and the item stays a video. On Windows the
//! same open gives the HEVC routing facts that `dovi::header_route` read on its own before, so
//! identification costs no extra open there.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ffmpeg_next as ff;

use super::restricted::{open_restricted, Purpose};
use crate::audio_input::AudioInput;

/// §5.3: identification's budget.
const IDENTIFY: Purpose = Purpose::Probe {
    bytes: (2 + 8) << 20,
    deadline: Duration::from_secs(1),
};

/// What an ambiguous container holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identity {
    /// At least one audio stream with a decoder we have, and no video but attached pictures.
    AudioOnly,
    /// A real video stream: today's video paths.
    RealVideo,
    /// Streams, but no decoder for any of them.
    Undecodable,
    /// Budget out, a failed or refused read, or a header that names no streams.
    Inconclusive,
}

/// The answer, with the routing facts the same open gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Identified {
    pub identity: Identity,
    /// The main video stream is HEVC.
    pub hevc: bool,
    /// The Dolby Vision configuration the header declares, if any.
    pub dovi: Option<crate::DoviSummary>,
    /// Windows itself can't play it, and FFmpeg does: an old film, such as RealMedia (task #456).
    #[cfg(all(windows, feature = "ffprobe"))]
    pub old: bool,
}

impl Identified {
    fn inconclusive() -> Identified {
        Identified {
            identity: Identity::Inconclusive,
            hevc: false,
            dovi: None,
            #[cfg(all(windows, feature = "ffprobe"))]
            old: false,
        }
    }
}

/// Answers so far, by path: RAM only, never written anywhere (the privacy rule for derived
/// facts). A file changed under the same name keeps its first answer until the process ends,
/// which at worst shows a re-encoded file as what it was.
static KNOWN: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Identified>>,
> = std::sync::LazyLock::new(Default::default);
/// More than any folder holds; past it the answers start over rather than grow.
const KNOWN_MAX: usize = 1 << 16;

/// The answer for `path` if it has been identified: what every consumer asks first, O(1),
/// no I/O, safe on the event loop.
pub fn identified(path: &Path) -> Option<Identified> {
    KNOWN.lock().ok()?.get(path).copied()
}

/// [`identify`], once per path: the answer is kept and shared by every later consumer. A
/// cancelled identification proves nothing and isn't kept, so the next consumer tries again.
pub fn identify_once(path: &Path, cancel: Option<&AtomicBool>) -> Identified {
    if let Some(known) = identified(path) {
        return known;
    }
    let id = identify(path, cancel);
    let cancelled = cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
    if !cancelled {
        if let Ok(mut known) = KNOWN.lock() {
            if known.len() >= KNOWN_MAX {
                known.clear();
            }
            known.insert(path.to_path_buf(), id);
        }
    }
    id
}

/// Flash's header only promises, and its streams begin with their first packets. So the packets' heads are read: sound, and no picture among this many.
const FLASH_PACKETS: usize = 2_000;

/// `None`: it isn't Flash, or its packets make no sense.
fn flash(path: &Path, cancel: Option<&AtomicBool>) -> Option<Identity> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::io::BufReader::with_capacity(4 << 10, std::fs::File::open(path).ok()?);
    let mut head = [0; 9];
    file.read_exact(&mut head).ok()?;
    if !head.starts_with(b"FLV") {
        return None;
    }
    let first = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
    file.seek(SeekFrom::Start(u64::from(first) + 4)).ok()?;
    let (begun, mut sound) = (std::time::Instant::now(), None);
    for _ in 0..FLASH_PACKETS {
        let stopped = cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
        if stopped || begun.elapsed() > Duration::from_secs(1) {
            return Some(Identity::Inconclusive);
        }
        // Its kind, its size in three bytes, its time, a number, and its first byte.
        let mut packet = [0; 12];
        if file.read_exact(&mut packet).is_err() {
            break;
        }
        let size = i64::from(u32::from_be_bytes([0, packet[1], packet[2], packet[3]]));
        match packet[0] & 0x1F {
            9 => return Some(Identity::RealVideo),
            8 if size > 0 => sound = sound.or(Some(packet[11] >> 4)),
            8 | 18 => {}
            _ => return Some(Identity::Inconclusive),
        }
        // The rest of it, and its size once more.
        file.seek_relative(size - 1 + 4).ok()?;
    }
    use ff::codec::Id;
    let id = match sound? {
        0 | 3 => Id::PCM_S16LE,
        1 => Id::ADPCM_SWF,
        2 | 14 => Id::MP3,
        4..=6 => Id::NELLYMOSER,
        7 => Id::PCM_ALAW,
        8 => Id::PCM_MULAW,
        10 => Id::AAC,
        11 => Id::SPEEX,
        _ => return Some(Identity::Undecodable),
    };
    Some(match ff::codec::decoder::find(id) {
        Some(_) => Identity::AudioOnly,
        None => Identity::Undecodable,
    })
}

/// Identify the file at `path` (an item on disk) from its header, on the restricted input.
pub fn identify(path: &Path, cancel: Option<&AtomicBool>) -> Identified {
    let ending = path.extension().and_then(|e| e.to_str());
    if ending.is_some_and(|e| e.eq_ignore_ascii_case("flv")) {
        super::init::ff_init();
        let identity = flash(path, cancel).unwrap_or(Identity::Inconclusive);
        return Identified {
            identity,
            #[cfg(all(windows, feature = "ffprobe"))]
            old: identity == Identity::RealVideo,
            ..Identified::inconclusive()
        };
    }
    let Ok(mut opened) = open_restricted(&AudioInput::file(path), IDENTIFY, cancel) else {
        return Identified::inconclusive();
    };
    let ctx = opened.input.ctx();
    let attached = ff::format::stream::Disposition::ATTACHED_PIC;
    let (mut video, mut audio, mut decodable, mut any) = (false, false, false, false);
    for s in ctx.streams() {
        any = true;
        let par = s.parameters();
        match par.medium() {
            ff::media::Type::Video if !s.disposition().contains(attached) => video = true,
            ff::media::Type::Audio => {
                audio = true;
                decodable |= ff::codec::decoder::find(par.id()).is_some();
            }
            _ => {}
        }
    }
    let identity = match () {
        _ if video => Identity::RealVideo,
        _ if audio && decodable => Identity::AudioOnly,
        _ if any => Identity::Undecodable,
        _ => Identity::Inconclusive,
    };
    let hevc = super::probe::select_video_stream(ctx)
        .is_some_and(|s| s.parameters().id() == ff::codec::Id::HEVC);
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    let dovi = super::dovi::header_dovi_in(ctx);
    #[cfg(not(any(feature = "ffvideo", all(windows, feature = "ffprobe"))))]
    let dovi = None;
    Identified {
        identity,
        hevc,
        dovi,
        #[cfg(all(windows, feature = "ffprobe"))]
        old: super::probe::is_old_film(ctx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name)
    }

    #[test]
    fn videos_are_videos() {
        for f in [
            "black_then_color.mp4",
            "black_then_color.mkv",
            "color_vp9.webm",
            "tone_vp9_opus.webm",
            "rotated90.mp4",
            "fields-bff.avi",
        ] {
            assert_eq!(
                identify(&fixture(f), None).identity,
                Identity::RealVideo,
                "{f}"
            );
        }
    }

    /// A Flash file of these packets: their kind and their first byte.
    fn flash_of(name: &str, packets: &[(u8, u8)]) -> std::path::PathBuf {
        let mut bytes = b"FLV\x01\x05\0\0\0\x09\0\0\0\0".to_vec();
        for (kind, first) in packets {
            bytes.extend([*kind, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, *first]);
            bytes.extend([0; 19 + 4]);
        }
        let path = std::env::temp_dir().join(format!("blaze-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn flash_goes_by_its_packets() {
        // The header says sound and pictures in all of them.
        let is = |name: &str, packets: &[(u8, u8)]| {
            let path = flash_of(name, packets);
            let got = identify(&path, None).identity;
            std::fs::remove_file(path).unwrap();
            got
        };
        let (about, mp3, film) = ((18, 2), (8, 0x2F), (9, 0x22));
        assert_eq!(is("song.flv", &[about, mp3, mp3, mp3]), Identity::AudioOnly);
        let late: Vec<_> = std::iter::repeat_n(mp3, 500).chain([film]).collect();
        assert_eq!(is("late.flv", &late), Identity::RealVideo);
        assert_eq!(is("film.flv", &[film, mp3]), Identity::RealVideo);
        assert_eq!(is("nothing.flv", &[about]), Identity::Inconclusive);
        assert_eq!(is("nonsense.flv", &[mp3, (3, 0)]), Identity::Inconclusive);
        let path = flash_of("no.flv", &[]);
        std::fs::write(&path, b"something else").unwrap();
        assert_eq!(identify(&path, None).identity, Identity::Inconclusive);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_sound_only_mp4_or_avi_is_audio() {
        for f in ["sound_only.mp4", "sound_only.avi"] {
            assert_eq!(
                identify(&fixture(f), None).identity,
                Identity::AudioOnly,
                "{f}"
            );
        }
    }

    /// The Windows HEVC route is the same whether or not identification read the header first.
    #[cfg(windows)]
    #[test]
    fn identification_leaves_the_hevc_route_as_it_was() {
        let dir = std::env::temp_dir().join(format!("blaze-route-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "black_then_color.mp4",
            "black_then_color.mkv",
            "dovi_p5.mp4",
            "hdr_pq.mkv",
            "hdr_pq.mp4",
            "color_vp9.webm",
            "rotated90.mp4",
        ] {
            let p = dir.join(f);
            std::fs::copy(fixture(f), &p).unwrap();
            let input = crate::video::VideoInput::Path(p.clone());
            let before = super::super::dovi::header_route(&input);
            assert_eq!(identify_once(&p, None).identity, Identity::RealVideo, "{f}");
            assert_eq!(super::super::dovi::header_route(&input), before, "{f}");
        }
    }

    #[test]
    fn hevc_and_dolby_vision_come_from_the_same_open() {
        let id = identify(&fixture("dovi_p5.mp4"), None);
        assert_eq!(id.identity, Identity::RealVideo);
        assert!(id.hevc);
        #[cfg(any(feature = "ffvideo", windows))]
        assert_eq!(id.dovi.map(|d| d.profile), Some(5));
    }

    /// Containers the restricted input doesn't open stay videos: no evidence, no audio.
    #[test]
    fn what_the_restricted_input_refuses_is_inconclusive() {
        for f in ["fields.mpg", "disc-still.m2ts"] {
            assert_eq!(
                identify(&fixture(f), None).identity,
                Identity::Inconclusive,
                "{f}"
            );
        }
        let missing = identify(&fixture("no-such-file.mp4"), None);
        assert_eq!(missing.identity, Identity::Inconclusive);
    }

    /// The first answer is kept and given to everyone after; a cancelled one isn't kept.
    #[test]
    fn an_answer_is_kept_once_it_is_real() {
        let dir = std::env::temp_dir().join(format!("blaze-identify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("copy.mp4");
        std::fs::copy(fixture("black_then_color.mp4"), &p).unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(
            identify_once(&p, Some(&cancel)).identity,
            Identity::Inconclusive
        );
        assert_eq!(identified(&p), None, "a cancelled answer isn't kept");
        assert_eq!(identify_once(&p, None).identity, Identity::RealVideo);
        assert_eq!(
            identified(&p).map(|i| i.identity),
            Some(Identity::RealVideo)
        );
        // Kept: the file can go and the answer stays (RAM only).
        std::fs::remove_file(&p).unwrap();
        assert_eq!(identify_once(&p, None).identity, Identity::RealVideo);
    }

    /// A cancelled job proves nothing.
    #[test]
    fn a_cancelled_identification_is_inconclusive() {
        let cancel = AtomicBool::new(true);
        let id = identify(&fixture("black_then_color.mp4"), Some(&cancel));
        assert_eq!(id.identity, Identity::Inconclusive);
    }

    /// The corpus's sound-only MP4, MOV, WebM and MKA, and its broken files:
    /// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-decode --features ffprobe -- --ignored
    /// identify_corpus --nocapture`.
    #[test]
    #[ignore = "needs the audio corpus"]
    fn identify_corpus() {
        let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
        for f in [
            "lossy/aac_audio_only.mp4",
            "lossy/aac_audio_only.mov",
            "lossy/opus_audio_only.webm",
            "lossy/vorbis_audio_only.webm",
            "lossy/opus_in.mka",
            "lossy/mp3_in.avi",
            "broken/m4a_moov_at_end.m4a",
            "broken/m4a_moov_missing.m4a",
            "broken/lie_mkv_attachment_200mb.mka",
        ] {
            let t = std::time::Instant::now();
            let id = identify(&Path::new(&root).join(f), None);
            println!("{f:40} {:?} {} ms", id.identity, t.elapsed().as_millis());
        }
    }
}
