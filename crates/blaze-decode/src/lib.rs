//! `blaze-decode` — the decode abstraction.
//!
//! Two ideas are first-class here because they are the biggest decode-speed
//! levers (see `.taskmaster/docs/architecture.md`):
//!
//! 1. **Decode-to-fit.** Never decode more pixels than the display can show.
//!    A 24MP JPEG shown on a 7680×3840 screen should be decoded at a reduced
//!    scale (libjpeg-turbo DCT scaling, etc.), often cutting decode time several-
//!    fold. Every [`ImageDecoder`] receives the target [`FitBox`].
//!
//! 2. **Preview-first.** Many files embed a small thumbnail / preview (EXIF, HEIC,
//!    RAW). Surfacing that instantly, then refining to the scaled full decode,
//!    is what makes fast scrubbing feel instant.
//!
//! Backends implement [`ImageDecoder`] and are swappable, so we can A/B (e.g.)
//! `turbojpeg` vs `zune-jpeg` purely through this seam.

pub mod animation;
mod animation_share;
#[cfg(test)]
mod claimed_sizes;
mod color;
mod common;
pub mod export;
pub mod pdf;
// What an export may copy (export-plan.md § 3.7): the source's EXIF block and PNG generation
// text, read beside the pixel decode.
mod export_meta;
#[cfg(test)]
mod hdr_audit;
mod image_backend;
#[cfg(target_os = "macos")]
mod imageio;
// Apple Live Photo motion (.mov) decode via AVFoundation's AVAssetReader — macOS only,
// streaming (tasks #38 / #69: frames emit as they decode, so playback starts immediately).
#[cfg(target_os = "macos")]
mod livephoto;
// macOS video poster (task 79.9 phase 4): the first non-black frame, via the Live-Photo
// streaming reader (poster ≡ playback rotation/color/fit). Pure Rust; no objc of its own.
#[cfg(target_os = "macos")]
mod av_poster;
// The Windows mirror: the same .mov decode via Media Foundation, streaming (tasks #39 / #69:
// frames emit as they decode, so playback starts immediately).
#[cfg(windows)]
mod mf_video;
// Video poster + metadata probes via Media Foundation (task #79 phase 2): the clip's
// first non-black frame and its reader-sourced stream facts, no RAM reads.
#[cfg(windows)]
mod mf_poster;
// Media Foundation audio/subtitle track enumeration (task #98, subtask 98.5): the
// Windows media-track catalog backend, over the same reader the poster probe opens.
#[cfg(windows)]
mod mf_tracks;
// The Windows video playback producer (task #79 phase 4): a demand-driven MF reader
// thread speaking the VideoProducerEvent/Msg protocol to the VideoSession.
#[cfg(windows)]
mod mf_video_producer;
// Hardware decode support (task 79.10): the D3D11/DXGI device manager, NV12
// negotiation, and the pixel-rate policy picking hw vs the software path.
#[cfg(windows)]
mod mf_hw;
// In-RAM IStream/IMFByteStream over shared bytes — archive video playback's
// input: the MF readers (and the WinRT audio player) read an archive entry's
// decompressed bytes without a file ever touching disk.
#[cfg(windows)]
mod mf_stream;
// MF Source Reader audio decode → interleaved f32: the Windows twin of
// FfAudioDecoder, feeding the shell's WASAPI render engine. Decodes legacy
// MJPEG-in-AVI / PCM audio the WinRT MediaPlayer refuses to play.
#[cfg(windows)]
mod mf_audio;
// The Linux mirror: .mov motion + audio decode via FFmpeg, behind the `livephoto` feature.
#[cfg(all(unix, not(target_os = "macos"), feature = "livephoto"))]
mod ff_live;
// The shared FFmpeg media backend (task #84 plan §3): `init`/`io`/`probe`/`color` are
// the foundation `ff_live` (Live Photo) and the `ffvideo` modules both build on — so
// stream-selection/timing/rotation/color policy can't drift between them — and
// `video_producer`/`poster` (gated on `ffvideo` inside) are the cross-platform
// streaming producer + poster: ALL video on Linux, the containers/codecs AVFoundation
// refuses on macOS (MKV/WebM/VP8/VP9/AV1). The producer speaks the same
// VideoProducerEvent/Msg protocol as the Windows MF producer, against the same
// unit-tested VideoSession.
#[cfg(feature = "ffmpeg")]
mod ffmpeg;
// The dav1d AV1 backend for animated AVIF (avis) playback — Windows-only, task #76.
// `av1_dav1d` is set by build.rs when the `dav1d` feature is on for a Windows target
// (macOS plays avis via Image I/O, Linux via FFmpeg; elsewhere the feature is a no-op).
#[cfg(av1_dav1d)]
mod dav1d;
// The avis (animated AVIF) demuxer + probe + dav1d decode pipeline (task #76).
// The demux half is pure Rust and deliberately self-contained, so it compiles
// under `test` on every platform (demux unit tests need no decoder) and under
// the hidden `fuzz-internals` feature for the fuzz harness; only the decode
// section inside is gated on the linked dav1d.
#[cfg(any(av1_dav1d, test, feature = "fuzz-internals"))]
// In the fuzz-only build the probe's outputs are intentionally unread.
#[cfg_attr(
    all(feature = "fuzz-internals", not(any(av1_dav1d, test))),
    allow(dead_code)
)]
mod avis;
// Planar YUV→RGBA8 for the avis backend — pure math; the fuzz harness never
// reaches it (the probe is demux-only), so it isn't compiled there.
#[cfg(any(av1_dav1d, test))]
mod yuv;

/// Fuzz-harness hook (hidden; `fuzz/fuzz_targets/probe_avis.rs`): drives the
/// pure-Rust avis demuxer on arbitrary bytes. Never part of a real build.
#[cfg(feature = "fuzz-internals")]
#[doc(hidden)]
pub fn fuzz_probe_avis(bytes: &[u8]) {
    let _ = avis::probe_avis(bytes);
}

/// Fuzz-harness hook (hidden; `fuzz/fuzz_targets/drawing_open.rs`): reads arbitrary bytes as a
/// DXF and as a DWG (acadrust, then our DXF reader) and draws whatever opens, small, outside the
/// decoders' `catch_panics`, so a panic in either reader is a finding. Never part of a real build.
#[cfg(feature = "fuzz-internals")]
#[doc(hidden)]
pub fn fuzz_drawing(bytes: &[u8]) {
    dxf::fuzz(bytes);
}
/// Fuzz-harness hook (hidden; `fuzz/fuzz_targets/vui.rs`): reads arbitrary bytes as an HEVC and
/// an H.264 Annex B stream and parses the first SPS's colour tags. Never part of a real build.
#[cfg(feature = "fuzz-internals")]
#[doc(hidden)]
pub fn fuzz_vui(bytes: &[u8]) {
    let _ = vui::from_annex_b(vui::Codec::Hevc, bytes);
    let _ = vui::from_annex_b(vui::Codec::H264, bytes);
}
// Colour tags from a video stream's SPS, which Media Foundation's Matroska source ignores.
#[cfg(any(
    feature = "ffvideo",
    all(windows, feature = "ffprobe"),
    test,
    feature = "fuzz-internals"
))]
mod dovi_nal;
#[cfg(any(windows, test, feature = "fuzz-internals"))]
mod vui;

#[cfg(feature = "fuzz-internals")]
#[doc(hidden)]
pub fn fuzz_dovi_nal(data: &[u8]) {
    let mut out = Vec::new();
    for n in 1..=4 {
        if dovi_nal::unpack(data, n, &mut out).is_some() {
            assert!(out.starts_with(&[0, 0, 0, 1]));
            assert!(out.len() <= data.len().saturating_mul(2));
        }
    }
}
// Shared ISOBMFF/`colr` parsing for the HEVC/AV1 container backends (WIC, Image I/O,
// libheif). Only compiled where one of them is — keeps non-HEIC targets (e.g. a
// libheif-less Linux bench build) dead-code-free.
mod date_taken;
#[cfg(any(windows, target_os = "macos", heic_libheif))]
mod isobmff;
mod jxl;

// The CPU libheif HEVC backend: Windows (vcpkg static) and Linux (system shared
// lib). `heic_libheif` is set by build.rs when the `libheif` feature is on for a
// supported target — a single flag so the gates below don't repeat the cfg.
#[cfg(heic_libheif)]
mod libheif;
pub mod metadata;
pub mod orientation;
mod png_hdr;
pub mod png_text;
/// The one poster walk policy (task #115), shared by the MF / FFmpeg /
/// AVFoundation backends. Pure: no unsafe, no cfg, no I/O.
pub mod poster_walk;
mod saved_by;
// 2D CAD drawings (task #169): DXF read and drawn to a still, like an SVG.
mod dxf;
mod label;
// Vector pictures (SVG, DXF) kept parsed so a zoomed view redraws sharp (task #169.5).
mod vector;
pub use label::{is_label, label_text, LabelInfo, LabelText};
pub use vector::{is_vector_extension, VectorPicture, MAX_REGION_PIXELS};
// Scene art (task #173): ANSI, BinaryText and XBIN files drawn in the DOS font through blaze-ansi.
mod scene;
// Apple PICT (task #457), through blaze-pict.
mod pict;
/// The DOS font and character set, for whoever draws text in them: `blaze_ansi::Font::vga16()`
/// has the glyphs, `blaze_ansi::cp437::from_char` the way from a letter to its code.
pub use blaze_ansi;
pub use pict::{begins_as_pict, PictInfo};
pub use scene::{
    force_scene_look, is_scene_extension, is_scene_file, record_says_art, scene_export_size,
    scene_info, scene_look, scene_playback, scene_text, scene_text_and_words, set_scene_look,
    text_is_art, ForcedSceneLook, SceneIce, SceneInfo, SceneLook, ScenePicture, MAX_SCENE_BYTES,
    SCENE_TOO_LARGE,
};
// 3D models (task #151): STL / OBJ / 3MF rendered to a still through blaze-mesh.
mod model;
// Stills for an OS preview surface (task #172, Quick Look): an allow-list, preview-sized limits,
// premultiplied sRGB out.
pub mod preview;
pub use model::{
    decode_model_view, load_model, look_generation, model_color, set_model_color,
    set_model_cut_color, ModelGeometry, ModelInfo,
};
// OpenSCAD designs (task #171): built by the user's own OpenSCAD, then drawn as a model.
mod scad;
pub use scad::{
    deps_of as openscad_deps, forget_builds_reading as openscad_forget_builds_reading,
    forget_renders as forget_openscad_renders, openscad, ScadDeps,
};
// Video playback frame contract (task #79 phase 0): the VideoFrame/VideoColorInfo
// types every platform video producer emits. Pure data — producers come later.
mod cover;
pub use cover::decode_cover;
mod psd;
mod raw;
mod svg;
mod thumb;
// The container-neutral timed-text cue (task #90.2): what an embedded subtitle
// stream produces, plus the ASS envelope rules. Pure — no FFmpeg — so the wire
// format is testable in a build with none linked.
pub mod text_cue;
// The media-track catalog (task #98): the platform-neutral audio/subtitle track
// description every backend produces. Pure data + pure maps.
pub mod audio_input;
pub use audio_input::{AudioFacts, AudioInput};
pub mod chapters;
pub mod movie_audio;
#[cfg(any(feature = "ffprobe", test, feature = "fuzz-internals"))]
pub mod pgs;
// Playback speed with the pitch kept (task #201). Pure, so every system's sound path can use it.
mod speed;
pub use speed::Stretch;
mod paced;
pub use paced::{Paced, Places, Turn};
pub mod tracks;
pub mod video;
// The shared credit/seek/select loop behind the `VideoProducerBackend` seam
// (task #130): one `run<B>` both the Media Foundation (`mf_video_producer`) and
// FFmpeg (`ffmpeg::video_producer`) producers drive, so the ~180-line
// credit/generation/seek machinery lives once instead of twice. Cfg-neutral (the
// protocol types are); compiled wherever a backend exists, plus under `test` so
// the deterministic mock-backend loop test runs on every platform. The FFmpeg
// backend is `ffvideo`, NOT `ffmpeg`: `livephoto` and `ffprobe` also enable
// `ffmpeg` but have no producer, so gating on `ffmpeg` left the loop dead on a
// Linux (`livephoto`) or `ffprobe`-only build — a -D warnings failure in the
// Linux gate from #130 (2026-07-20) until it was caught on 2026-11-12.
#[cfg(any(windows, feature = "ffvideo", test))]
mod video_producer_loop;
#[cfg(windows)]
mod wic;
mod zune;

use std::path::Path;

pub use animation::{
    decode_animation, decode_animation_cancellable, detect_animation, AnimFrame, Animation,
    AnimationKind, MotionChunk, MotionHeader,
};
pub use animation_share::animation_to_share;
#[cfg(target_os = "macos")]
pub use av_poster::decode_video_poster;
pub use color::ColorTransform;
#[cfg(all(unix, not(target_os = "macos"), feature = "livephoto"))]
pub use ff_live::{
    decode_image_sequence, decode_image_sequence_cancellable, decode_live_motion,
    decode_live_motion_cancellable, decode_live_motion_streaming, decode_motion_audio, MotionAudio,
};
// The FFmpeg producer/poster/probe (task #84). `ff_`-prefixed everywhere so the macOS
// dual-backend dispatcher can hold both (AVFoundation poster + FFmpeg poster) at once;
// Linux integration routes these under its own cfg (there is no competing backend there).
#[cfg(any(feature = "ffvideo", feature = "ffprobe"))]
pub use ffmpeg::audio_decoder::{AudioError, FfAudioDecoder};
#[cfg(feature = "ffprobe")]
mod song;
#[cfg(feature = "ffprobe")]
pub use ffmpeg::fft::Spectrum;
#[cfg(feature = "ffprobe")]
pub use ffmpeg::identify::{
    identified as ff_identified, identify as ff_identify, identify_once as ff_identify_once,
    Identified, Identity,
};
#[cfg(feature = "ffprobe")]
pub use ffmpeg::restricted::{
    open_restricted, open_restricted_streams, Opened, Purpose as RestrictedPurpose, RestrictedError,
};
#[cfg(feature = "ffprobe")]
pub use song::{audio_facts, SoundDecoder};
// The catalog-only probe comes with `ffprobe` — Windows takes it *without* the decode
// path, because MF cannot enumerate subtitle tracks (task #100). It is the only FFmpeg
// entry point that needs no decoder, which is what makes the demuxers-only build viable.
#[cfg(feature = "ffprobe")]
pub use ffmpeg::details::ff_probe_tracks;
#[cfg(all(windows, feature = "ffprobe"))]
pub use ffmpeg::details::ff_probe_tracks_dovi;
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::dovi::{
    header_summary as ff_dovi_header_summary, playback_available as ff_dovi_playback_available,
};
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::probe::{clip_facts as ff_clip_facts, ClipFacts};
#[cfg(all(windows, feature = "ffprobe"))]
pub use ffmpeg::{
    dovi::{header_route as ff_header_route, HevcRoute},
    probe::is_old_codec,
};
// Embedded subtitle cues (task #90.2) ride with `ffprobe` for the same reason the
// catalog does: reading a subtitle stream needs a demuxer and a *subtitle* decoder,
// never a video one — so the trimmed Windows build serves it.
#[cfg(feature = "ffprobe")]
pub use ffmpeg::cues::{ff_read_subtitle_cues, ff_stream_subtitle_cues};
#[cfg(feature = "ffprobe")]
pub use ffmpeg::pictures::{ff_stream_pictures, PictureEvent};
// The stream-facts probes read the video codec's colour metadata through a decoder, so
// they belong to the builds that have one. Windows deliberately uses Media Foundation
// for these instead — same reader that decodes its posters.
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::details::{
    ff_probe_video_details, ff_probe_video_details_within, ff_probe_video_input,
};
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::frame_at::ff_decode_frame_at;
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::poster::{ff_decode_video_poster, ff_decode_video_poster_within};
#[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
pub use ffmpeg::video_producer::run_ff_video_producer;
// The demux-only compressed packet source (video-overhaul Phase 3): feeds the
// macOS AVSampleBufferDisplayLayer presenter compressed access units + the
// hvcC/avcC/DoVi config a CMVideoFormatDescription needs.
pub use common::exif_orientation;
pub use date_taken::{date_taken, local_time};
pub use export::{
    decode_named_bytes_for_export, decode_named_bytes_for_export_at, export_source_from_decoded,
    read_export_metadata, ExportDecodeError,
};
#[cfg(feature = "ffvideo")]
pub use ffmpeg::demux::{DemuxPacket, DemuxStreamInfo, DoviConfig, VideoCodec, VideoDemuxer};
pub use image_backend::ImageCrateDecoder;
#[cfg(target_os = "macos")]
pub use imageio::{picture_from_cgimage, ImageIoDecoder};

/// The `codec` of a picture that a photo library made for us (task #88). The photo's own file can be
/// anything.
pub const LIBRARY_PICTURE: &str = "Photo";

pub use jxl::JxlDecoder;
#[cfg(heic_libheif)]
pub use libheif::LibHeifDecoder;
#[cfg(target_os = "macos")]
pub use livephoto::{
    decode_live_motion, decode_live_motion_streaming, probe_video_details, probe_video_stream,
};
pub use metadata::{read_exif_facts, read_exif_fields, read_exif_user_comment};
#[cfg(windows)]
pub use mf_audio::{MfAudioDecoder, MfAudioFormat};
#[cfg(all(windows, feature = "ffprobe"))]
pub use mf_poster::ff_dovi_poster_select;
#[cfg(windows)]
pub use mf_poster::{
    decode_video_poster, decode_video_poster_input, decode_video_poster_replay,
    decode_video_poster_select, probe_video_details, probe_video_details_input, probe_video_input,
    probe_video_stream, video_stream_origin,
};
#[cfg(windows)]
pub use mf_stream::mem_istream;
pub use png_text::read_png_text;
pub use saved_by::saved_by;
pub use thumb::{bake_color, derive_thumbnail, exif_thumbnail, jpeg_preview_first, jpeg_sof_dims};
// Platform-neutral (defined in `video`); both platform probes construct it.
#[cfg(windows)]
pub use mf_video::{decode_live_motion, decode_live_motion_streaming};
#[cfg(windows)]
pub use mf_video_producer::run_video_producer;
pub use psd::PsdDecoder;
pub use raw::{
    develop_ourselves, force_raw_look, is_raw_extension, raw_look, set_raw_look, RawDecoder,
    RawLook, RAW_PREVIEW,
};
pub use svg::SvgDecoder;
pub use tracks::{
    AudioFormat, AvGroup, MediaBackend, MediaTrack, MediaTrackCatalog, SidecarOrigin,
    TrackCapability, TrackCompleteness, TrackFlags, TrackId, TrackKind, TrackLocator, TrackSet,
};
pub use video::{
    DecoderPreference, Pace, SeekGeneration, VideoColorInfo, VideoFrame, VideoInput,
    VideoProducerEvent, VideoProducerMsg, VideoProducerOptions, VideoSessionId, VideoTransfer,
    YuvMatrix,
};
pub use video::{DoviSummary, VideoDetailsProbe, VideoStreamInfo};
#[cfg(windows)]
pub use wic::WicDecoder;
pub use zune::ZuneJpegDecoder;

/// Pixel layout of a decoded buffer. Kept explicit so the uploader can pick the
/// matching GPU texture format with no guesswork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// 8 bits per channel, R,G,B,A order, straight (non-premultiplied) alpha.
    /// sRGB-encoded (source-encoded); the renderer linearizes per `ColorTransform`.
    Rgba8,
    /// 16-bit **half-float** per channel, R,G,B,A. Carries HDR / wide-gamut sources
    /// as **scene-linear scRGB** (linear, BT.709 primaries, extended range), ready
    /// to present to an fp16 scRGB swapchain.
    Rgba16F,
    /// 4:2:0 planar YUV (task 79.10): a full-res Y plane followed by a half-res
    /// interleaved UV plane — 12 bits/px, even dimensions required. **Video
    /// frames only** (the hardware-decode producer); stills never produce it.
    /// The consumer applies the YUV matrix + range from `VideoColorInfo`
    /// exactly once (nothing upstream has).
    Nv12,
    /// 4:2:0 planar YUV, **16-bit little-endian per sample with 10 valid bits
    /// high-aligned** (FFmpeg `P010LE`, task #91 Phase 2): a full-res Y plane
    /// (`w·h·2` bytes) followed by a half-res interleaved UV plane
    /// (`(w/2)·(h/2)·2·2` bytes) — 24 bits/px, even dimensions required. Carries
    /// 10/12-bit SDR and PQ/HLG HDR video for the in-shader color path (the
    /// transfer is selected by [`VideoTransfer`](crate::video::VideoTransfer),
    /// independent of this storage precision). **Video frames only**; the
    /// consumer applies YUV matrix + range + transfer from `VideoColorInfo`
    /// exactly once. A `u16` sample recovers its 10-bit code as `sample >> 6`.
    P010,
}

impl PixelFormat {
    /// True for the subsampled planar video formats ([`Nv12`](Self::Nv12) /
    /// [`P010`](Self::P010)) — the ones with a Y plane + interleaved UV plane and
    /// no whole per-pixel byte count. Centralizes the "is this a planar video
    /// frame?" test so still-only branches don't each special-case the variants.
    pub fn is_planar_video(self) -> bool {
        matches!(self, PixelFormat::Nv12 | PixelFormat::P010)
    }

    /// Bytes per sample of a planar video format's Y/UV planes (NV12 = 1, P010 =
    /// 2). `None` for the non-planar RGBA formats.
    fn planar_bytes_per_sample(self) -> Option<usize> {
        match self {
            PixelFormat::Nv12 => Some(1),
            PixelFormat::P010 => Some(2),
            _ => None,
        }
    }

    /// Bytes per pixel of the packed RGBA formats. The planar video formats are
    /// subsampled and have no whole per-pixel byte count — use
    /// [`PixelFormat::frame_bytes`]; calling this on one is a programming error.
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Rgba8 => 4,
            PixelFormat::Rgba16F => 8,
            PixelFormat::Nv12 | PixelFormat::P010 => {
                panic!("{self:?} is subsampled; use PixelFormat::frame_bytes")
            }
        }
    }

    /// Total tightly-packed byte length of a `width × height` frame in this
    /// format. Convenience over [`checked_frame_bytes`](Self::checked_frame_bytes)
    /// for trusted (non-media) geometry; **panics on overflow** rather than
    /// silently wrapping. Prefer the checked form on any hostile-media boundary.
    pub fn frame_bytes(self, width: u32, height: u32) -> usize {
        self.checked_frame_bytes(width, height)
            .expect("frame_bytes overflow")
    }

    /// Total tightly-packed byte length of a `width × height` frame, using
    /// checked arithmetic throughout — `None` on overflow. The planar formats
    /// round the half-res UV plane on even dimensions (odd dims are rejected by
    /// [`VideoFrame::is_well_formed`](crate::video::VideoFrame::is_well_formed)).
    pub fn checked_frame_bytes(self, width: u32, height: u32) -> Option<usize> {
        let (w, h) = (width as usize, height as usize);
        let px = w.checked_mul(h)?;
        match self {
            PixelFormat::Rgba8 => px.checked_mul(4),
            PixelFormat::Rgba16F => px.checked_mul(8),
            // Y plane (w·h·bps) + interleaved UV (⌊w/2⌋·⌊h/2⌋·2·bps).
            PixelFormat::Nv12 | PixelFormat::P010 => {
                let bps = self.planar_bytes_per_sample()?;
                let y = px.checked_mul(bps)?;
                let uv = (w / 2)
                    .checked_mul(h / 2)?
                    .checked_mul(2)?
                    .checked_mul(bps)?;
                y.checked_add(uv)
            }
        }
    }

    /// For a planar video format, the `(y_len, uv_offset, uv_len)` byte spans of
    /// the two planes in a tightly-packed frame — checked, `None` on overflow or
    /// a non-planar format. The uploader/presenter splits the buffer here instead
    /// of open-coding `split_at` (which panics on a short/hostile buffer).
    pub fn planar_plane_spans(self, width: u32, height: u32) -> Option<(usize, usize, usize)> {
        let bps = self.planar_bytes_per_sample()?;
        let (w, h) = (width as usize, height as usize);
        let y_len = w.checked_mul(h)?.checked_mul(bps)?;
        let uv_len = (w / 2)
            .checked_mul(h / 2)?
            .checked_mul(2)?
            .checked_mul(bps)?;
        Some((y_len, y_len, uv_len))
    }
}

/// What a card says about a song (task #179).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SongCard {
    /// Short enough for an icon: "FLAC", "MPC".
    pub format: String,
    pub title: String,
    /// Empty if the file doesn't say.
    pub artist: String,
    /// "Album" and "Night Drive".
    pub rows: Vec<(&'static str, String)>,
    /// A tracker module's first notes, which are shown with it (task #294).
    pub opening: Option<std::sync::Arc<blaze_modules::Opening>>,
    /// The file couldn't be opened, so this is only its name. Whoever knows more keeps that.
    pub unread: bool,
}

impl SongCard {
    /// Take in what came with another picture of the same song. A cover comes without a card, and a card stays with a picture that has none, unless nobody had
    /// read the file for it.
    pub fn renew(known: &mut Option<std::sync::Arc<Self>>, new: &Option<std::sync::Arc<Self>>) {
        let is_unread =
            |card: &Option<std::sync::Arc<Self>>| card.as_ref().is_some_and(|c| c.unread);
        let better = known.is_none() || is_unread(known);
        if better || new.is_some() && !is_unread(new) {
            known.clone_from(new);
        }
    }
}

/// A decoded image in CPU memory, ready to upload to a GPU texture.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Original file dimensions (before decode-to-fit downscaling, after EXIF
    /// orientation) — what the info panel reports as the photo's resolution.
    pub orig_width: u32,
    pub orig_height: u32,
    /// Content-derived codec name (e.g. "JPEG"), not the file extension.
    pub codec: &'static str,
    pub format: PixelFormat,
    /// Tightly packed pixel data, `width * height * format.bytes_per_pixel()`.
    pub pixels: Vec<u8>,
    /// True if this is a fast preview/thumbnail to be refined later.
    pub is_preview: bool,
    /// Source→sRGB color conversion for the renderer (in-shader matrix + TRC).
    /// Defaults to sRGB passthrough; backends override it when the source carries
    /// a wide-gamut ICC profile (Display-P3 HEIC, Adobe RGB JPEG, …).
    pub color: ColorTransform,
    /// Peak scene-linear value, for HDR (`Rgba16F`) images — the tone-map white
    /// point used when presenting to an SDR display. 1.0 for SDR sources.
    pub peak: f32,
    /// If the source container is animated (GIF/APNG/animated-WebP, or an AVIF/HEIC
    /// sequence on macOS), which kind — set by the caller from a cheap header sniff
    /// ([`detect_animation`]). `None` for a still. The decoded pixels are always just
    /// the first frame (the canonical still everywhere); this only flags that an
    /// on-demand multi-frame [`decode_animation`] playback is available (task #37).
    pub animated: Option<AnimationKind>,
    /// Page count of a PDF, carried from the decoder so the HUD never reads the document.
    pub pages: Option<u32>,
    /// Model measurements at source scale, independent of the rendered still.
    pub model: Option<std::sync::Arc<ModelInfo>>,
    /// `Some(reason)` when the source was **malformed but recovered** — the primary
    /// (strict) decode rejected it and a lenient/fallback rung on the recovery ladder
    /// produced these pixels anyway (task #127). `reason` is the original strict-mode
    /// error (e.g. `"Extra bytes between headers"`), human-readable, for the
    /// details-panel notice so a user digging into a file learns the full story. `None`
    /// for a clean decode. RAM-only, never persisted (privacy).
    pub recovered: Option<String>,
    /// When the photo was taken, on the camera's clock (see [`date_taken`]). Or, for a file that
    /// doesn't say, when it was last changed, on this computer's.
    pub taken: Option<i64>,
    /// What else the caller found in the same file, so that nobody has to read it a second time (task #312). Only the
    /// caller knows what it is, and no decoder sets it.
    pub facts: Option<std::sync::Arc<dyn std::any::Any + Send + Sync>>,
    /// A song without a cover (task #179). There's no picture then, only a clear pixel, and the
    /// shell draws this instead.
    pub song: Option<std::sync::Arc<SongCard>>,
    /// It's from a song's karaoke graphics (task #418), and moves with the music. It gets the whole window, as a film does.
    pub karaoke: bool,
}

impl DecodedImage {
    pub fn expected_len(width: u32, height: u32, format: PixelFormat) -> usize {
        width as usize * height as usize * format.bytes_per_pixel()
    }

    /// Cheap invariant check used by tests and debug assertions.
    pub fn is_well_formed(&self) -> bool {
        self.pixels.len() == Self::expected_len(self.width, self.height, self.format)
    }
}

/// The maximum size we want decoded — the fit-to-screen box. A decoder should
/// return the largest scale that still covers this without exceeding it where it
/// can (e.g. JPEG 1/2, 1/4, 1/8). `None` means "full resolution".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FitBox {
    pub max_width: u32,
    pub max_height: u32,
}

/// Downscale a tightly-packed RGBA8 buffer to fit within `fit` (aspect preserved,
/// Lanczos3; never upscales — the input comes back unchanged when it already fits).
/// The decode paths use this internally via `finalize`; it's public for consumers
/// that post-process already-decoded pixels, e.g. capping OCR input to the engine's
/// max dimension (task #45).
pub fn downscale_rgba8(
    pixels: Vec<u8>,
    w: u32,
    h: u32,
    fit: FitBox,
) -> Result<(Vec<u8>, u32, u32), DecodeError> {
    common::downscale_to_fit(pixels, w, h, fit)
}

/// A unit of decode work.
#[derive(Debug, Clone, Copy)]
pub struct DecodeRequest<'a> {
    pub bytes: &'a [u8],
    /// Decode-to-fit target; `None` decodes at full resolution.
    pub fit: Option<FitBox>,
    /// If set, the decoder may return an embedded preview first.
    pub allow_preview: bool,
}

/// Where a chosen poster frame lives in its clip, plus the facts the residency
/// layer needs before any pixels move (task #114). The locator is **absolute**:
/// `origin_hns + relative_hns` is what a replay reader seeks (`SetCurrentPosition`
/// / FFmpeg equivalent) — MPEG-TS files have nonzero origins, so the relative
/// timestamp alone is not a seek coordinate. RAM-only, never serialized (a poster
/// choice is a viewing-derived datum — the no-trace charter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PosterChoice {
    /// The clip's first-sample timestamp in 100 ns units (the MPEG-TS origin; 0
    /// for most containers).
    pub origin_hns: i64,
    /// The chosen frame's timestamp relative to `origin_hns`, in 100 ns units.
    pub relative_hns: i64,
    /// The clip's display dimensions (rotation applied) — the ceiling check and
    /// byte accounting run on these before any native decode is attempted.
    pub native_w: u32,
    pub native_h: u32,
    /// Whether the chosen frame's pixels carry HDR *content* (PQ/HLG scene
    /// values). Distinct from fp16 *storage*: an SDR wide-gamut poster is baked
    /// to fp16 scRGB but must present at SDR brightness (`content_hdr = false`).
    pub content_hdr: bool,
}

/// The typed result of ONE poster-selection walk (task #114): the choice plus
/// whatever artifacts the worker cut from the winning frame. Every consumer of a
/// clip's poster (thumb tile, display Fit, the parked Original) is fanned out
/// from this single value — the "one run per movie" contract. Artifacts are cut
/// on the decode worker, never the event loop.
pub struct PosterSelection {
    pub choice: PosterChoice,
    /// The winner scaled to the display fit it was requested at. Tagged by the
    /// pool with the geometry epoch + fit it was cut for (a selection survives a
    /// resize; this artifact alone goes stale).
    pub fit_img: Option<DecodedImage>,
    /// The winner cut to the thumbnail tile size.
    pub thumb_img: Option<DecodedImage>,
    /// The winner at native resolution (capped edge), for the Original install —
    /// only materialized when admission wants it (phase 3).
    pub native: Option<DecodedImage>,
}

impl PosterSelection {
    /// Summed pixel bytes across every carried artifact — the pool's byte budget
    /// must account for ALL of them, not the largest (Codex #114 round 2).
    pub fn pixel_bytes(&self) -> usize {
        [&self.fit_img, &self.thumb_img, &self.native]
            .into_iter()
            .flatten()
            .map(|i| i.pixels.len())
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// This backend does not handle the given bytes.
    Unsupported,
    /// The bytes were recognized but malformed.
    Corrupt(String),
    /// A valid file with nothing to show, and a note on why: an OpenSCAD file that only holds
    /// values or modules for other designs (task #171). The app presents it as information,
    /// not as an error.
    NothingToShow(String),
}

impl DecodeError {
    /// Whether this error is a cooperative-cancellation bail-out rather than a real
    /// decode failure. There is no dedicated `Cancelled` variant (yet): every
    /// cancellable decoder (`mf_poster`, `animation`, `avis`, `av_poster`, `ff_live`)
    /// reports the cancel flag as `Corrupt("…cancelled")`, so this helper is the ONE
    /// place that knows the convention — callers use it to keep cancellations out of
    /// error logs and failure bookkeeping. A decoder adding a new bail-out message
    /// must keep the `cancelled` suffix.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, DecodeError::Corrupt(why) if why.ends_with("cancelled"))
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Unsupported => write!(f, "unsupported format"),
            DecodeError::Corrupt(why) => write!(f, "corrupt image: {why}"),
            DecodeError::NothingToShow(why) => write!(f, "nothing to show: {why}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// A swappable decode backend. Implementors must be cheap to share across the
/// decode thread pool (`Send + Sync`).
pub trait ImageDecoder: Send + Sync {
    /// Quick sniff: can this backend decode these bytes? Should inspect only the
    /// header, never decode.
    fn can_decode(&self, bytes: &[u8]) -> bool;

    /// Decode to an RGBA buffer, honoring `req.fit` where possible.
    fn decode(&self, req: &DecodeRequest) -> Result<DecodedImage, DecodeError>;

    /// Stable name for logs and A/B benchmark labels (e.g. `"turbojpeg"`).
    fn name(&self) -> &'static str;
}

/// A trivial in-memory decoder used to exercise the trait and as a render
/// placeholder before real codecs are wired in. Produces a solid-color image at
/// the requested fit size (or 1×1 at full res).
#[derive(Debug, Clone)]
pub struct SolidColorDecoder {
    pub rgba: [u8; 4],
}

impl SolidColorDecoder {
    pub fn new(rgba: [u8; 4]) -> Self {
        Self { rgba }
    }
}

impl ImageDecoder for SolidColorDecoder {
    fn can_decode(&self, _bytes: &[u8]) -> bool {
        true
    }

    fn decode(&self, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
        let (w, h) = match req.fit {
            Some(f) => (f.max_width.max(1), f.max_height.max(1)),
            None => (1, 1),
        };
        let mut pixels = Vec::with_capacity(DecodedImage::expected_len(w, h, PixelFormat::Rgba8));
        for _ in 0..(w as usize * h as usize) {
            pixels.extend_from_slice(&self.rgba);
        }
        Ok(DecodedImage {
            width: w,
            height: h,
            orig_width: w,
            orig_height: h,
            codec: "solid",
            format: PixelFormat::Rgba8,
            pixels,
            is_preview: false,
            color: ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        })
    }

    fn name(&self) -> &'static str {
        "solid-color"
    }
}

/// Decode in-memory image `bytes` by sniffing the format and routing to the
/// first backend that recognizes it. Backends are tried specific-first (JPEG,
/// then the broad `image` crate); RAW and SVG are *not* sniffable by magic alone
/// (RAW is TIFF-shaped, SVG is text), so [`decode_image_file`] routes those by
/// extension before falling through to here.
pub fn decode_bytes(
    bytes: &[u8],
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    catch_panics(|| decode_bytes_inner(bytes, fit, allow_preview))
}

fn decode_bytes_inner(
    bytes: &[u8],
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    let req = DecodeRequest {
        bytes,
        fit,
        allow_preview,
    };
    // HEIC decodes go to the CPU libheif backend when it's built in. On Windows it's
    // an A/B accelerator over WIC (WIC's HEVC decoder serializes; libheif scales
    // across cores) — AVIF / HDR HEIC / thumbnailed previews fall through to WIC
    // below. On Linux there is no WIC, so libheif is the *only* HEIC path (and it
    // also takes the previews `route_full_heic` would otherwise leave to WIC).
    #[cfg(heic_libheif)]
    if libheif::route_full_heic(bytes, allow_preview) {
        return libheif::LibHeifDecoder.decode(&req);
    }
    // Specific magic-sniffable backends first, the broad `image` crate last.
    let jpeg = ZuneJpegDecoder;
    let jxl = JxlDecoder;
    let psd = PsdDecoder;
    let images = ImageCrateDecoder;
    // PSD is `8BPS`-sniffable, so it routes by content like JPEG/JXL — no
    // extension hint needed (the `image` crate doesn't handle PSD anyway).
    let mut backends: Vec<&dyn ImageDecoder> = vec![&jpeg, &jxl, &psd];
    // AVIF + HEIC via the OS imaging codecs (pure-Rust elsewhere can't do AV1/HEVC):
    // WIC on Windows, Image I/O on macOS. Tried before the `image` crate, which
    // doesn't handle them here.
    #[cfg(windows)]
    let wic = WicDecoder;
    #[cfg(windows)]
    backends.push(&wic);
    #[cfg(target_os = "macos")]
    let imageio = ImageIoDecoder;
    #[cfg(target_os = "macos")]
    backends.push(&imageio);
    backends.push(&images);
    let Some(backend) = backends.into_iter().find(|b| b.can_decode(bytes)) else {
        return Err(DecodeError::Unsupported);
    };
    match backend.decode(&req) {
        Ok(img) => Ok(img),
        // The chosen backend rejected a malformed file. Don't give up — walk the
        // rest of the recovery ladder (task #127). zune already tried strict→lenient
        // internally; this covers the harder cases (e.g. a truncated JPEG that even
        // lenient zune can't finish) by handing the bytes to the tolerant OS codec,
        // then the image crate as a last, best-effort rung.
        Err(primary_err) => recover_via_fallback(&req, primary_err),
    }
}

/// Recovery ladder rungs 2–3 (task #127): the primary backend errored on a
/// malformed file. Try the **OS imaging codec** (macOS Image I/O / Windows WIC) —
/// which is markedly more tolerant of truncation and spec violations than the
/// pure-Rust decoders — then the **image crate** (a different implementation of the
/// same formats; the only extra rung on Linux). The first rung that produces pixels
/// wins and is flagged `recovered` with the *primary* error as the reason; if every
/// rung fails the file is genuinely undecodable and the primary error propagates so
/// the shell can show a real "can't display" state rather than a stuck spinner.
///
/// The OS codecs' `can_decode` is ISOBMFF-only (they exist here for HEIC/AVIF), so
/// we call their `decode` directly rather than routing through the sniff.
fn recover_via_fallback(
    req: &DecodeRequest,
    primary_err: DecodeError,
) -> Result<DecodedImage, DecodeError> {
    if common::is_too_large(&primary_err) {
        return Err(primary_err);
    }
    let reason = primary_err.to_string();
    let finish = |mut img: DecodedImage| -> DecodedImage {
        // A content sniff gives the true codec name — the OS decoders label
        // everything they touch here "HEIF"/from their ISOBMFF path, which would
        // mislabel a recovered JPEG in the details panel.
        if let Some(codec) = sniffed_codec(req.bytes) {
            img.codec = codec;
        }
        img.recovered = Some(reason.clone());
        img
    };
    #[cfg(target_os = "macos")]
    if let Ok(img) = ImageIoDecoder.decode(req) {
        return Ok(finish(img));
    }
    #[cfg(windows)]
    if let Ok(img) = WicDecoder.decode(req) {
        return Ok(finish(img));
    }
    if let Ok(img) = ImageCrateDecoder.decode(req) {
        return Ok(finish(img));
    }
    Err(primary_err)
}

/// The content-sniffed codec name (`"JPEG"`, `"PNG"`, …) for a recovered image, so
/// the OS-codec rung's generic label doesn't mislabel it. `None` when the sniff is
/// inconclusive (keep whatever the decoder reported).
fn sniffed_codec(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Jpeg => Some("JPEG"),
        image::ImageFormat::Png => Some("PNG"),
        image::ImageFormat::WebP => Some("WebP"),
        image::ImageFormat::Gif => Some("GIF"),
        image::ImageFormat::Tiff => Some("TIFF"),
        image::ImageFormat::Bmp => Some("BMP"),
        _ => None,
    }
}

/// Decode in-memory image `bytes` the way [`decode_image_file`] would, but taking
/// `name` (a file name or path — anything carrying an extension) purely as the
/// routing hint for the formats a content-sniff can't identify: RAW (TIFF-shaped),
/// SVG (XML text), DXF and DWG, 3D models, and TGA (no magic number). Everything else falls through to the
/// content-sniffing [`decode_bytes`].
///
/// This is the entry point for sources whose bytes don't live in a standalone file
/// — an image *inside a ZIP archive*, say, where the entry name carries the
/// extension but `std::fs::read` never runs. It is the in-memory twin of
/// [`decode_image_file`]; that function is now just `fs::read` + this.
///
/// **Panic-safe** in the same way as [`decode_image_file`].
pub fn decode_named_bytes(
    name: &str,
    bytes: &[u8],
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    catch_panics(|| decode_named_bytes_inner(name, bytes, fit, allow_preview))
}

fn decode_named_bytes_inner(
    name: &str,
    bytes: &[u8],
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    let ext = ext_of(name);
    let req = DecodeRequest {
        bytes,
        fit,
        allow_preview,
    };
    // What these begin with is nothing else, whatever somebody has called the file (the owner, 2027-01-02). It only leads to the plain decoders. A TIFF isn't among them, as
    // most RAW files begin like one.
    if begins_as_a_plain_picture(bytes) {
        return decode_bytes_inner(bytes, fit, allow_preview);
    }
    // RAW (TIFF-shaped) and SVG (XML text) can't be told apart from a plain TIFF
    // or arbitrary text by a magic sniff, so route them by extension; everything
    // else sniffs by content.
    if raw::is_raw_extension(&ext) {
        return RawDecoder(&ext).decode(&req);
    }
    if ext == "pdf" {
        return pdf::decode(bytes, fit);
    }
    if matches!(ext.as_str(), "svg" | "svgz") {
        return SvgDecoder.decode(&req);
    }
    // Brother P-touch labels: a ZIP like many others, so by name.
    if ext == "lbx" {
        return label::decode(&req);
    }
    // DXF is text (or AutoCAD's binary variant) with no magic number worth sniffing on every
    // file, so it routes by name; the decoder then checks it opens with a section. DWG routes
    // with it: read into DXF, then drawn by the same code.
    if let Some(format) = dxf::Format::of(&ext) {
        return dxf::decode(&req, format);
    }
    // OpenSCAD designs (task #171): a program, built by the user's OpenSCAD into a model.
    // `name` may be the design's path, so its includes resolve in its folder.
    if ext == "scad" {
        return scad::decode(name, &req);
    }
    // Scene art (task #173): an ANSI file is text with codes and a BinaryText has no header, so
    // by name. A `.bin` must also look like one, as the ending names much else.
    if scene::is_scene_extension(&ext) && scene::is_scene_file(name, bytes) {
        return scene::decode(name, &req);
    }
    // Apple PICT (task #457): by name, and never by the system's own reader, which draws many as a white page.
    if pict::is_pict_name(&ext, bytes) {
        return pict::decode(&req);
    }
    // 3D models (task #151): parsed + rendered to a still by `blaze-mesh`. A 3MF is a ZIP and
    // STL/OBJ are arbitrary bytes, so these can only ever be routed by name.
    if let Some(format) = blaze_mesh::ModelFormat::from_extension(&ext) {
        return model::decode_model(format, &req);
    }
    // TGA is headerless (no magic number), so content-sniffing can't find it —
    // route by extension with an explicit format hint.
    if ext == "tga" {
        return image_backend::decode_tga(bytes, fit);
    }
    match decode_bytes_inner(bytes, fit, allow_preview) {
        // Nothing knows these bytes, but a record at their end says they're art for a text
        // screen: a piece saved as `.txt`, or under no ending at all.
        Err(DecodeError::Unsupported) if scene::record_says_art(bytes) => scene::decode(name, &req),
        // A PICT under no ending, as the old Mac left most of them.
        Err(DecodeError::Unsupported) if pict::looks_like_pict(bytes) => pict::decode(&req),
        decoded => decoded,
    }
}

/// A PNG, a JPEG, a GIF or a WebP. No RAW format that we read begins like any of them.
fn begins_as_a_plain_picture(bytes: &[u8]) -> bool {
    let begins = [
        &b"\x89PNG\r\n\x1a\n"[..],
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
    ];
    let webp = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP");
    webp || begins.iter().any(|b| bytes.starts_with(b))
}

/// The lowercased extension (no dot) of a file name or path, or `""` if none.
/// Uses `Path` so only the last path component's extension counts (e.g. a ZIP
/// entry name like `trip/day1/IMG.TGA` → `tga`).
pub(crate) fn ext_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Read a file from disk and decode it to an upright RGBA image, downscaled to
/// fit `fit` (the display size) when provided. The single entry point the app's
/// decode pool calls; it picks the backend (by extension for the ambiguous RAW/
/// SVG cases, otherwise by content sniff via [`decode_bytes`]).
///
/// **Panic-safe:** a decoder that panics on a malformed/hostile file is caught and
/// reported as a [`DecodeError`] rather than unwinding into the decode pool — the
/// viewer skips the bad file instead of dying. (A hard stack overflow is still
/// fatal and is mitigated separately; see the RAW demosaic's big-stack thread.)
pub fn decode_image_file(
    path: &Path,
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    catch_panics(|| decode_image_file_inner(path, fit, allow_preview))
}

fn decode_image_file_inner(
    path: &Path,
    fit: Option<FitBox>,
    allow_preview: bool,
) -> Result<DecodedImage, DecodeError> {
    let bytes =
        std::fs::read(path).map_err(|e| DecodeError::Corrupt(format!("read error: {e}")))?;
    // The path's file name carries the extension the ambiguous formats route on;
    // everything else is content-sniffed. Shared with the archive path via
    // `decode_named_bytes_inner` so the routing has one home.
    decode_named_bytes_inner(&path.to_string_lossy(), &bytes, fit, allow_preview)
}

/// Run a decode, converting a panic into a `DecodeError::Corrupt` instead of
/// letting it unwind. Decoders here parse hostile, third-party bytes and some
/// (jxl-oxide, resvg, the RAW pipeline) can panic on malformed input; a viewer
/// pointed at a large library must never die on one bad file. Requires the
/// release profile to use `panic = "unwind"` (see the workspace Cargo.toml).
pub(crate) fn catch_panics<F>(f: F) -> Result<DecodedImage, DecodeError>
where
    F: FnOnce() -> Result<DecodedImage, DecodeError>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => Err(DecodeError::Corrupt(format!(
            "decoder panicked: {}",
            panic_message(&*payload)
        ))),
    }
}

/// Best-effort text from a panic payload (`&str` / `String`, else a placeholder).
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Whether a file extension (without the dot, any case) is one we attempt to
/// decode — the single source of truth the directory scanner filters on, kept in
/// sync with the backends above. AVIF/HEIC are advertised only on Windows (where
/// the WIC backend can reach the OS codecs), so the scanner advertises only what
/// the build can actually decode.
pub fn is_supported_extension(ext: &str) -> bool {
    let e = ext.to_ascii_lowercase();
    const BASE: &[&str] = &[
        // JPEG (zune)
        "jpg", "jpeg", "jpe", "jfif", //
        // image crate (pure Rust)
        "png", "gif", "bmp", "dib", "ico", "tif", "tiff", "webp", "tga", "qoi", "pnm", "pbm", "pgm",
        "ppm", "pam", "hdr", "exr", "ff", "dds", //
        // JXL, SVG
        "jxl", "svg", "svgz", //
        // Photoshop (embedded flattened composite). `psb`/Large Document Format
        // is a distinct variant the `psd` crate doesn't parse — excluded for v1.
        "psd", //
        // RAW (embedded-preview path)
        "arw", "nef", "cr2", "cr3", "dng", "raf", "rw2", "orf", "srw", "pef", "raw",
        // 3D models, rendered to a still (task #151; `blaze_mesh::ModelFormat`). STEP is CAD,
        // tessellated on the way in; `.stp` is checked for STEP's first line, since SystemTap
        // scripts share the extension.
        "stl", "obj", "3mf", "step", "stp",
        // 2D CAD drawings, drawn to a still (task #169).
        "dxf", "dwg", //
        // Brother P-touch labels.
        "lbx", //
        // Apple PICT (task #457).
        "pict", "pct",
    ];
    if e == "pdf" {
        return pdf::AVAILABLE;
    }
    if BASE.contains(&e.as_str()) {
        return true;
    }
    // OpenSCAD designs (task #171), only where OpenSCAD is installed to build them: otherwise a
    // folder's designs stay out of the deck instead of showing as errors.
    if e == "scad" {
        return scad::available();
    }
    // AVIF/HEIC are decoded via the OS codecs: WIC on Windows, Image I/O on macOS.
    #[cfg(any(windows, target_os = "macos"))]
    if matches!(e.as_str(), "avif" | "heic" | "heif" | "hif") {
        return true;
    }
    // On Linux, HEIC comes via the system libheif when the `libheif` feature is on — and
    // AVIF too when that libheif carries an AV1 decoder (the usual dav1d build). Without
    // this arm the *scanner* skipped these even though the decoder could open them —
    // folders full of iPhone HEICs / AVIFs appeared empty.
    #[cfg(all(heic_libheif, not(any(windows, target_os = "macos"))))]
    {
        if matches!(e.as_str(), "heic" | "heif" | "hif") {
            return true;
        }
        if e.as_str() == "avif" && libheif::has_av1_decoder() {
            return true;
        }
    }
    false
}

/// Whether a file extension (no dot, any case) is a **3D model** (task #151). Models decode
/// like images, but are rendered per viewport like an SVG, so there is no fixed "original"
/// to decode at full resolution — `AppCore::full_res_eligible` asks this.
pub fn is_model_extension(ext: &str) -> bool {
    blaze_mesh::ModelFormat::from_extension(ext).is_some() || ext.eq_ignore_ascii_case("scad")
}

/// Whether a file extension is drawn to whatever size is asked: drawings and 3D models. (A PDF
/// page has its paper size.)
pub fn is_drawn_to_fit(ext: &str) -> bool {
    is_vector_extension(ext) || is_model_extension(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_cancelled_matches_the_bail_out_convention_and_nothing_else() {
        // Every cancellable decoder's bail-out message ends in "cancelled".
        assert!(DecodeError::Corrupt("cancelled".into()).is_cancelled());
        assert!(DecodeError::Corrupt("motion decode cancelled".into()).is_cancelled());
        // Real failures stay real — even ones that merely mention the word.
        assert!(!DecodeError::Corrupt("truncated stream".into()).is_cancelled());
        assert!(!DecodeError::Corrupt("cancelled transfer mid-header".into()).is_cancelled());
        assert!(!DecodeError::Unsupported.is_cancelled());
    }

    #[test]
    fn supported_extension_is_case_insensitive_and_covers_formats() {
        assert!(is_supported_extension("jpg"));
        assert!(is_supported_extension("JPG"));
        assert!(is_supported_extension("PNG"));
        assert!(is_supported_extension("qoi"));
        assert!(is_supported_extension("webp"));
        assert!(is_supported_extension("jxl"));
        assert!(is_supported_extension("svg"));
        assert!(is_supported_extension("nef"));
        assert!(is_supported_extension("arw"));
        assert!(is_supported_extension("psd"));
        assert!(is_supported_extension("PSD"));
        // .psb (Large Document Format) is not parsed by the psd crate yet — v1 psd-only.
        assert!(!is_supported_extension("psb"));
        assert!(!is_supported_extension("txt"));
        assert!(!is_supported_extension("mp4"));
    }

    /// Encode a 3x2 solid image to `fmt` in memory (round-trip fodder for the
    /// dispatch tests).
    fn encode(fmt: image::ImageFormat) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            3,
            2,
            image::Rgba([10, 20, 30, 255]),
        ));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, fmt).expect("encode");
        buf.into_inner()
    }

    #[test]
    fn dispatch_routes_formats_to_the_right_backend() {
        // Magic-sniffable formats route purely on content via decode_bytes.
        for (fmt, codec) in [
            (image::ImageFormat::Png, "PNG"),
            (image::ImageFormat::Qoi, "QOI"),
            (image::ImageFormat::Bmp, "BMP"),
        ] {
            let bytes = encode(fmt);
            let img = decode_bytes(&bytes, None, false).unwrap_or_else(|e| panic!("{codec}: {e}"));
            assert_eq!(img.codec, codec, "{codec} routed to wrong backend");
            assert_eq!((img.orig_width, img.orig_height), (3, 2), "{codec} dims");
            assert!(img.is_well_formed(), "{codec} buffer");
        }
    }

    #[test]
    fn a_malformed_jpeg_is_recovered_and_flagged_through_the_full_dispatch() {
        // End-to-end (task #127): a JPEG with stray bytes between headers — which
        // strict zune rejects — must still decode via decode_bytes, arrive upright
        // and correctly sized, keep the JPEG codec label, and carry the recovered
        // flag so the details panel can surface the notice.
        let rgba = vec![200u8; 16 * 16 * 4];
        let good = blaze_encode::encode_jpeg_rgba8(&rgba, 16, 16, 90).expect("encode");
        // Stray bytes between the first two marker segments (FF D8 FF kept intact so
        // the sniff still routes it to JPEG) — strict zune rejects, lenient recovers.
        let seg_len = u16::from_be_bytes([good[4], good[5]]) as usize;
        let boundary = 2 + 2 + seg_len;
        let mut bad = Vec::with_capacity(good.len() + 3);
        bad.extend_from_slice(&good[..boundary]);
        bad.extend_from_slice(&[0x00, 0x00, 0x00]);
        bad.extend_from_slice(&good[boundary..]);

        let img = decode_bytes(&bad, None, false).expect("recovered decode");
        assert_eq!(img.codec, "JPEG");
        assert_eq!((img.orig_width, img.orig_height), (16, 16));
        assert!(img.is_well_formed());
        assert!(
            img.recovered.is_some(),
            "a recovered malformed JPEG must carry the recovered reason"
        );
    }

    #[test]
    fn tga_is_routed_by_extension() {
        // TGA has no magic number, so it can't be content-sniffed — it must be
        // routed by the .tga extension through decode_image_file.
        let bytes = encode(image::ImageFormat::Tga);
        let path = std::env::temp_dir().join(format!("blaze_tga_test_{}.tga", std::process::id()));
        std::fs::write(&path, &bytes).expect("write temp tga");
        let decoded = decode_image_file(&path, None, false);
        let _ = std::fs::remove_file(&path);
        let img = decoded.expect("tga decode");
        assert_eq!(img.codec, "TGA");
        assert_eq!((img.orig_width, img.orig_height), (3, 2));
        assert!(img.is_well_formed());
    }

    #[test]
    fn named_bytes_routes_tga_by_name_hint() {
        // TGA can't be content-sniffed; from a bare byte slice it decodes only when
        // the caller supplies a name carrying the .tga extension — the ZIP-entry
        // case, where there is no file path to route on.
        let bytes = encode(image::ImageFormat::Tga);
        let img = decode_named_bytes("photo.tga", &bytes, None, false).expect("tga decode");
        assert_eq!(img.codec, "TGA");
        assert_eq!((img.orig_width, img.orig_height), (3, 2));
        assert!(img.is_well_formed());
    }

    #[test]
    fn named_bytes_uses_only_the_last_component_extension() {
        // An archive-relative hint may carry directories; only the final
        // component's extension (case-insensitive) decides routing.
        let bytes = encode(image::ImageFormat::Tga);
        let img = decode_named_bytes("trip/day1/IMG.TGA", &bytes, None, false).expect("tga");
        assert_eq!(img.codec, "TGA");
    }

    #[test]
    fn named_bytes_falls_back_to_content_sniff_when_name_is_unhelpful() {
        // A magic-sniffable format still decodes when the name has no extension.
        let bytes = encode(image::ImageFormat::Png);
        let img = decode_named_bytes("noextension", &bytes, None, false).expect("png");
        assert_eq!(img.codec, "PNG");
    }

    #[test]
    fn named_bytes_routes_svg_by_name() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="8"><rect width="10" height="8" fill="red"/></svg>"#;
        let img = decode_named_bytes("logo.svg", svg, None, false).expect("svg");
        assert_eq!(img.codec, "SVG");
        assert_eq!((img.orig_width, img.orig_height), (10, 8));
    }

    #[test]
    fn ext_of_extracts_lowercased_last_extension() {
        assert_eq!(ext_of("a.JPG"), "jpg");
        assert_eq!(ext_of("trip/day1/IMG.tga"), "tga");
        assert_eq!(ext_of("noext"), "");
        assert_eq!(ext_of(".hidden"), "");
    }

    #[test]
    fn svg_decoder_rasterizes_to_image() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="8"><rect width="10" height="8" fill="red"/></svg>"#;
        let req = DecodeRequest {
            bytes: svg,
            fit: None,
            allow_preview: false,
        };
        let img = SvgDecoder.decode(&req).expect("svg decode");
        assert_eq!(img.codec, "SVG");
        assert_eq!((img.orig_width, img.orig_height), (10, 8));
        assert!(img.is_well_formed());
    }

    #[test]
    fn garbage_bytes_are_an_error_not_a_panic() {
        // Unrecognized bytes must come back as an error, never a panic.
        let r = decode_bytes(&[0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], None, false);
        assert!(r.is_err());
    }

    #[test]
    fn catch_panics_converts_a_decoder_panic_to_an_error() {
        // Silence the default panic print so the test output stays clean.
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = catch_panics(|| panic!("boom inside a decoder"));
        std::panic::set_hook(prev);
        match r {
            Err(DecodeError::Corrupt(m)) => {
                assert!(m.contains("panicked"), "msg: {m}");
                assert!(m.contains("boom"), "msg: {m}");
            }
            other => panic!("expected a caught-panic error, got {other:?}"),
        }
    }

    #[test]
    fn bytes_per_pixel_is_correct() {
        assert_eq!(PixelFormat::Rgba8.bytes_per_pixel(), 4);
        assert_eq!(PixelFormat::Rgba16F.bytes_per_pixel(), 8);
    }

    #[test]
    fn planar_frame_bytes_and_spans() {
        // NV12: Y (w·h) + UV (w·h/2) = 12 bits/px.
        assert_eq!(PixelFormat::Nv12.frame_bytes(4, 2), 4 * 2 * 3 / 2);
        assert_eq!(PixelFormat::Nv12.checked_frame_bytes(4, 2), Some(12));
        // P010: everything ×2 (16-bit samples) = 24 bits/px.
        assert_eq!(PixelFormat::P010.frame_bytes(4, 2), 4 * 2 * 3);
        assert_eq!(PixelFormat::P010.checked_frame_bytes(4, 2), Some(24));
        // Plane spans: Y then interleaved UV.
        assert_eq!(PixelFormat::Nv12.planar_plane_spans(4, 2), Some((8, 8, 4)));
        assert_eq!(
            PixelFormat::P010.planar_plane_spans(4, 2),
            Some((16, 16, 8))
        );
        assert!(PixelFormat::Rgba8.planar_plane_spans(4, 2).is_none());
        assert!(!PixelFormat::Rgba8.is_planar_video());
        assert!(PixelFormat::Nv12.is_planar_video());
        assert!(PixelFormat::P010.is_planar_video());
    }

    #[test]
    fn checked_frame_bytes_rejects_overflow() {
        // A hostile geometry that overflows usize returns None instead of wrapping.
        assert_eq!(
            PixelFormat::P010.checked_frame_bytes(u32::MAX, u32::MAX),
            None
        );
        assert_eq!(
            PixelFormat::Rgba16F.checked_frame_bytes(u32::MAX, u32::MAX),
            None
        );
    }

    #[test]
    #[should_panic(expected = "subsampled")]
    fn p010_bytes_per_pixel_panics() {
        let _ = PixelFormat::P010.bytes_per_pixel();
    }

    #[test]
    fn solid_decoder_honors_fit_box() {
        let d = SolidColorDecoder::new([10, 20, 30, 255]);
        let req = DecodeRequest {
            bytes: &[],
            fit: Some(FitBox {
                max_width: 4,
                max_height: 2,
            }),
            allow_preview: false,
        };
        let img = d.decode(&req).unwrap();
        assert_eq!((img.width, img.height), (4, 2));
        assert!(img.is_well_formed());
        assert_eq!(&img.pixels[0..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn solid_decoder_full_res_is_one_by_one() {
        let d = SolidColorDecoder::new([0, 0, 0, 255]);
        let req = DecodeRequest {
            bytes: &[],
            fit: None,
            allow_preview: false,
        };
        let img = d.decode(&req).unwrap();
        assert_eq!((img.width, img.height), (1, 1));
        assert!(img.is_well_formed());
    }

    #[test]
    fn error_displays() {
        assert_eq!(DecodeError::Unsupported.to_string(), "unsupported format");
    }
}
