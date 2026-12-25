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
        ] {
            assert_eq!(
                identify(&fixture(f), None).identity,
                Identity::RealVideo,
                "{f}"
            );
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
        for f in ["fields-bff.avi", "fields.mpg", "disc-still.m2ts"] {
            assert_eq!(
                identify(&fixture(f), None).identity,
                Identity::Inconclusive,
                "{f}"
            );
        }
        let missing = identify(&fixture("no-such-file.mp4"), None);
        assert_eq!(missing.identity, Identity::Inconclusive);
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
