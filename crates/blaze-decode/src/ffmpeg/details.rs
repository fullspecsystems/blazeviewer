//! The FFmpeg **read-only probes**: one open's stream facts, and the Inspector's
//! richer facts-plus-track-catalog read.
//!
//! The track catalog can be read without a video decoder. The stream
//! details probe opens the decoder for color metadata. On Windows, use
//! this probe for DVDs only. Media Foundation inspects ordinary video.
//!
//! Read-only and RAM-only on every path: the no-trace guarantee (privacy task #2) holds.

use ffmpeg_next as ff;

use super::io::FfInput;
use super::probe::video_facts;
use crate::video::{VideoDetailsProbe, VideoInput};
use crate::{DecodeError, VideoStreamInfo};

/// One read-only open's stream facts (inspector parity with the Windows
/// `probe_video_input` / macOS `probe_video_stream`).
///
/// **This is the poster/prefetch path** — it runs for every prefetched video, opened or
/// not, so it stays exactly as cheap as it was: no track enumeration happens here. The
/// Inspector's richer read is [`ff_probe_video_details`].
pub fn ff_probe_video_input(input: &VideoInput) -> Result<VideoStreamInfo, DecodeError> {
    let mut opened = FfInput::open(input, None).map_err(DecodeError::Corrupt)?;
    let facts = video_facts(opened.ctx()).map_err(DecodeError::Corrupt)?;
    stream_info(&mut opened, &facts, input)
}

/// **The track catalog alone** (task #100) — the only thing Windows wants from FFmpeg.
///
/// Deliberately *not* [`ff_probe_video_details`], and the difference is load-bearing
/// rather than tidiness: that one also builds a [`VideoStreamInfo`], which needs
/// [`decoder_for`] to read the video codec's colour metadata. A demuxers-only FFmpeg
/// (`--disable-everything`, no video decoders — the +3.06 MB Windows build) **has no
/// H.264 decoder**, so it fails there and takes the catalog down with it. Reading the
/// stream table needs no decoder at all.
///
/// On Windows the facts come from Media Foundation's reader anyway — the same one that
/// decodes the poster, which is what keeps rotation/colour identical to it. So this asks
/// FFmpeg for exactly the part MF cannot answer, and nothing else.
///
/// Off-thread only.
pub fn ff_probe_tracks(
    input: &VideoInput,
    generation: u64,
) -> Result<crate::tracks::MediaTrackCatalog, DecodeError> {
    // `FfInput::open` already ran avformat_find_stream_info, so the stream table is
    // parsed and the catalog is a pure read over it.
    let mut opened = FfInput::open(input, None).map_err(DecodeError::Corrupt)?;
    Ok(catalog(opened.ctx(), generation, input))
}

/// [`ff_probe_tracks`] plus the stream's Dolby Vision summary, from one open. Windows
/// reads both here: Media Foundation reports no Dolby Vision configuration, and the
/// summary feeds [`HevcRoute`](super::dovi::HevcRoute), which picks the decoder.
#[cfg(all(windows, feature = "ffprobe"))]
pub fn ff_probe_tracks_dovi(
    input: &VideoInput,
    generation: u64,
) -> Result<(crate::tracks::MediaTrackCatalog, Option<crate::DoviSummary>), DecodeError> {
    let mut opened = FfInput::open(input, None).map_err(DecodeError::Corrupt)?;
    let mut tracks = catalog(opened.ctx(), generation, input);
    let dovi = video_facts(opened.ctx()).ok().and_then(|facts| {
        // The Windows Matroska source can report half the actual rate.
        // Reuse the already-open demuxer for frame-based subtitle timing.
        tracks.set_video_fps(facts.fps);
        dovi_of(opened.ctx(), &facts)
    });
    Ok((tracks, dovi))
}

/// The selected video stream's Dolby Vision configuration. A dual-track UHD
/// transport has no MP4 configuration record, so its PID pair stands in for one.
fn dovi_of(
    ctx: &ff::format::context::Input,
    facts: &super::probe::VideoFacts,
) -> Option<crate::DoviSummary> {
    ctx.streams()
        .find(|s| s.index() == facts.index)
        .and_then(|s| super::probe::dovi_summary(&s))
        .or_else(|| {
            super::dovi::uhd_stream(ctx, facts).map(|_| crate::DoviSummary {
                profile: 7,
                bl_compat_id: 6,
            })
        })
}

/// The **Details** probe (task #98): basic facts + the full track catalog, from one
/// open. Off-thread only — never call this from the event loop or the poster path.
///
/// ⚠ Needs a **video decoder** (via [`stream_info`] → [`decoder_for`]) for the colour
/// metadata, so it is not usable on a demuxers-only build — see [`ff_probe_tracks`],
/// which is what Windows calls.
pub fn ff_probe_video_details(
    input: &VideoInput,
    generation: u64,
) -> Result<VideoDetailsProbe, DecodeError> {
    let mut opened = FfInput::open(input, None).map_err(DecodeError::Corrupt)?;
    details_of(&mut opened, generation, input)
}

/// [`ff_probe_video_details`] within `budget`, counted from this call, the open included (a
/// Quick Look preview's facts, task #172): a container that stalls gives up instead of holding
/// the caller for the 20 s open watchdog.
pub fn ff_probe_video_details_within(
    input: &VideoInput,
    generation: u64,
    budget: std::time::Duration,
) -> Result<VideoDetailsProbe, DecodeError> {
    let mut opened = FfInput::open_within(input, None, budget).map_err(DecodeError::Corrupt)?;
    // The deadline stays armed through the reads below.
    details_of(&mut opened, generation, input)
}

fn details_of(
    opened: &mut FfInput<'static>,
    generation: u64,
    input: &VideoInput,
) -> Result<VideoDetailsProbe, DecodeError> {
    let facts = video_facts(opened.ctx()).map_err(DecodeError::Corrupt)?;
    // One open serves both reads: the catalog walks the same already-parsed stream
    // table `video_facts` selected from.
    let tracks = catalog(opened.ctx(), generation, input);
    let video = stream_info(opened, &facts, input)?;
    Ok(VideoDetailsProbe { video, tracks })
}

/// The shared `VideoFacts` → [`VideoStreamInfo`] read, so the basic and details probes
/// can never drift on codec/rotation/color policy.
fn stream_info(
    opened: &mut FfInput<'static>,
    facts: &super::probe::VideoFacts,
    input: &VideoInput,
) -> Result<VideoStreamInfo, DecodeError> {
    // Decoder-reported color under the shared fallback policy (no frame decode
    // here — the probe is a ~header-only read, like the Windows one).
    let decoder = decoder_for(opened.ctx(), facts.index)?;
    // Posters are stills → always RGBA (no planar GPU path).
    let conv = super::convert::FrameConverter::new(
        (facts.width, facts.height),
        (1, 1),
        0,
        &decoder,
        false,
        false,
    );
    let sc = conv.source_color();
    // The DoVi summary (macos-video-smoothness §2): a pure side-data read off the
    // already-parsed stream table — feeds the Details row and the Session route's
    // Profile-5 warning.
    let dovi = dovi_of(opened.ctx(), facts);
    Ok(VideoStreamInfo {
        codec: facts.codec,
        width: facts.width,
        height: facts.height,
        rotation: facts.rotation.rem_euclid(360) as u32,
        fps: facts.fps,
        duration: facts.playback_duration(input),
        has_audio: facts.has_audio,
        color: super::color::sdr_transform(&sc),
        dovi,
    })
}

/// Open the software decoder for color metadata. Unlike the poster
/// walk this never needs hardware surfaces or a decoded frame.
fn decoder_for(
    ctx: &mut ff::format::context::Input,
    index: usize,
) -> Result<ff::decoder::Video, DecodeError> {
    let stream = ctx
        .streams()
        .find(|s| s.index() == index)
        .ok_or_else(|| DecodeError::Corrupt("video stream vanished".into()))?;
    // Where pictures are decoded at all, a film can have a decoder besides FFmpeg's.
    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    if ff::decoder::find(stream.parameters().id()).is_none() {
        let film = super::picture_decoder::unopened(stream.parameters());
        return film.map_err(DecodeError::Corrupt);
    }
    ff::codec::context::Context::from_parameters(stream.parameters())
        .and_then(|c| c.decoder().video())
        .map_err(|e| DecodeError::Corrupt(format!("FFmpeg decoder: {e}")))
}

// These tests require non-DVD video decoders absent from the Windows trim.
#[cfg(all(test, feature = "ffvideo"))]
mod tests {
    use super::*;

    /// End-to-end DoVi detection on the probe the app actually uses
    /// (macos-video-smoothness §2): point `PB_DOVI_TEST` at a Dolby Vision
    /// container and the Details probe must carry the summary.
    /// `PB_DOVI_TEST=/path cargo test -p blaze-decode --features ffvideo \
    ///   dovi_summary_from_real_clip -- --nocapture --ignored`
    #[test]
    #[ignore = "needs PB_DOVI_TEST pointing at a Dolby Vision clip"]
    fn dovi_summary_from_real_clip() {
        let Ok(path) = std::env::var("PB_DOVI_TEST") else {
            eprintln!("skipping: set PB_DOVI_TEST to a Dolby Vision container");
            return;
        };
        let input = VideoInput::Path(std::path::PathBuf::from(path));
        let probe = ff_probe_video_details(&input, 1).expect("probe");
        let dovi = probe
            .video
            .dovi
            .expect("the DoVi summary must be extracted");
        eprintln!(
            "DoVi: profile={} bl_compat_id={} incompatible={}",
            dovi.profile,
            dovi.bl_compat_id,
            dovi.base_layer_incompatible()
        );
    }

    /// SDR/HDR10 fixtures carry no DoVi record — the summary must stay `None`
    /// (a false positive here would toast a warning over an ordinary video).
    #[test]
    fn plain_fixtures_have_no_dovi_summary() {
        for name in ["multitrack.mkv", "color_with_tone.mp4"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/video")
                .join(name);
            let probe = ff_probe_video_details(&VideoInput::Path(path), 1).expect("probe");
            assert!(probe.video.dovi.is_none(), "{name} is not DoVi");
        }
    }
}

fn catalog(
    ctx: &ffmpeg_next::format::context::Input,
    generation: u64,
    input: &VideoInput,
) -> crate::tracks::MediaTrackCatalog {
    if let VideoInput::Dvd(t) = input {
        super::tracks::catalog_with_dvd(ctx, generation, Some(&t.languages), Some(t))
    } else {
        super::tracks::catalog_from_input(ctx, generation, input.disc_stream_languages())
    }
}
