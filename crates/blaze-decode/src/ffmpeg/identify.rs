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
}

impl Identified {
    fn inconclusive() -> Identified {
        Identified {
            identity: Identity::Inconclusive,
            hevc: false,
            dovi: None,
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

/// Identify the file at `path` (an item on disk) from its header, on the restricted input.
pub fn identify(path: &Path, cancel: Option<&AtomicBool>) -> Identified {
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
