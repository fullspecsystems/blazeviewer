//! Windows video **poster + metadata** probes via Media Foundation (task #79 phase 2).
//!
//! Two read-only entry points over an `IMFSourceReader`, built exactly the way the
//! future playback producer will be (advanced video processing on, all streams
//! deselected except video, color read from the *native* media type) — so the poster
//! is bit-identical in rotation + color policy to playback by construction:
//!
//! * [`probe_video_stream`] — open the container and report what's in it (codec,
//!   dimensions, frame rate, duration, audio presence, color). ~15–25 ms (spike-
//!   measured); never decodes a frame, never reads the file into RAM.
//! * [`decode_video_poster`] — decode a genuinely-visible poster frame (a **scored
//!   best-so-far walk**: a head pass over the first [`crate::video::POSTER_HEAD_FRAMES`]
//!   frames, then, for a clip whose intro is black/logo/fade, a **deep seek past the
//!   intro** at [`crate::video::POSTER_SEEK_OFFSETS`] — recreating the reader per offset,
//!   since a warm HEVC reposition blocks ~1 s while a fresh open is ~86 ms even over SMB),
//!   fitted by MF for SDR or from native planes in linear light for HDR. Fallback is the best-scoring frame
//!   seen, never the last. That **policy is not written here**: it is the one shared walk
//!   in [`crate::poster_walk`], which this module drives as a [`PosterBackend`] — the same
//!   driver the FFmpeg and AVFoundation backends use (task #121).
//!
//! Failure is graceful and *diagnostic*: a container MF can't open reports a
//! different error than a missing codec (`MF_E_UNSUPPORTED_BYTESTREAM_TYPE` vs
//! `MF_E_TOPO_CODEC_NOT_FOUND`) — the caller shows the placeholder tile and the
//! panel/error copy can name the fix (the Store codec extensions), the same pattern
//! as WIC HEIC stills.
//!
//! Teardown: dropping a mid-stream reader blocks ~1 s on HEVC (Store MFT; spike D).
//! Posters stop mid-stream by design, so the reader is retired on a detached thread
//! (bounded — beyond a small cap we drop inline rather than grow threads), keeping
//! pool workers decoding instead of waiting on MFT shutdown.

#[cfg(test)]
thread_local! { static READER_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFSourceReader, IMFSourceReaderEx, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFCreateSourceReaderFromURL, MFMediaType_Video,
    MFVideoFormat_AV1, MFVideoFormat_H263, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoFormat_HEVC_ES, MFVideoFormat_MJPG, MFVideoFormat_MP43, MFVideoFormat_MP4V,
    MFVideoFormat_MPEG2, MFVideoFormat_RGB32, MFVideoFormat_VP80, MFVideoFormat_VP90,
    MFVideoFormat_WMV1, MFVideoFormat_WMV2, MFVideoFormat_WMV3, MFVideoFormat_WVC1,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_VIDEO_ROTATION, MF_PD_DURATION, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_XVP_DISABLE_FRC,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::{VT_I8, VT_UI8};

use crate::mf_hw::NativeColor;
use crate::mf_video::{ensure_mf, native_color, sample_to_rgba};
use crate::poster_walk::{walk_poster, Best, PosterBackend, ScanOutcome, SeekError};
use crate::video::POSTER_DEADLINE;
use crate::{common, DecodeError, DecodedImage, FitBox, PixelFormat};

// `VideoStreamInfo` is the platform-neutral probe result (`crate::video`); both this
// Media Foundation probe and the macOS AVFoundation one construct the same type.
pub use crate::video::VideoStreamInfo;

/// Open the container and report the video stream's facts. Read-only, no frame
/// decode, no RAM read of the file. ~15–25 ms; the panel caches the result.
pub fn probe_video_stream(path: &Path) -> Result<VideoStreamInfo, DecodeError> {
    probe_video_input(&crate::VideoInput::Path(path.to_path_buf()))
}

/// [`probe_video_stream`] over any [`VideoInput`](crate::VideoInput) — the archive
/// case probes the entry's in-RAM bytes (already fetched; no disk involved).
pub fn probe_video_input(input: &crate::VideoInput) -> Result<VideoStreamInfo, DecodeError> {
    ensure_mf();
    unsafe {
        let reader = open_video_reader(input)?;
        let info = stream_info(&reader);
        retire_reader(reader);
        info
    }
}

/// The **Details** probe (task #98): basic facts + the audio/subtitle track catalog.
/// Off-thread only — never on the poster path, which runs for every prefetched video
/// whether the Inspector opens or not.
///
/// The catalog comes from [`crate::mf_tracks`], whose module docs carry what MF was
/// measured to actually expose (audio: fully; subtitles: not at all; dispositions:
/// none). Audio lands `Complete` — including the `Complete` + zero that lets Details say
/// "Audio: No" about a silent clip — while subtitles stay
/// [`Unavailable`](crate::TrackCompleteness::Unavailable), because MF's silence about
/// them is not evidence of their absence.
pub fn probe_video_details(
    path: &Path,
    generation: u64,
) -> Result<crate::video::VideoDetailsProbe, DecodeError> {
    probe_video_details_input(&crate::VideoInput::Path(path.to_path_buf()), generation)
}

/// [`probe_video_details`] over any [`VideoInput`](crate::VideoInput) — an archive entry
/// probes its in-RAM bytes through the same reader, so archived videos get the same
/// catalog as filesystem ones.
///
/// One container open serves both reads: the track enumeration borrows the reader the
/// stream facts were just read from, rather than opening the file a second time.
pub fn probe_video_details_input(
    input: &crate::VideoInput,
    generation: u64,
) -> Result<crate::video::VideoDetailsProbe, DecodeError> {
    ensure_mf();
    unsafe {
        let reader = open_video_reader(input)?;
        let result = stream_info(&reader).map(|video| crate::video::VideoDetailsProbe {
            tracks: crate::mf_tracks::catalog_from_reader(&reader, generation),
            video,
        });
        retire_reader(reader);
        result
    }
}

/// Decode the clip's poster frame — the first non-black frame within the capped
/// walk — fitted to `fit`. `cancel` stops the walk between samples (the pool's
/// per-job flag). The frame is display-oriented (processor-rotated) and carries
/// the native color transform, identical to the future playback path.
pub fn decode_video_poster(
    path: &Path,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    decode_video_poster_input(&crate::VideoInput::Path(path.to_path_buf()), fit, cancel)
}

/// [`decode_video_poster`] over any [`VideoInput`](crate::VideoInput) — how an
/// archived video (in-RAM bytes, no path) gets its poster.
pub fn decode_video_poster_input(
    input: &crate::VideoInput,
    fit: Option<FitBox>,
    cancel: &AtomicBool,
) -> Result<DecodedImage, DecodeError> {
    poster_selected_input(input, fit, false, cancel).map(|(img, _)| img)
}

/// The walk plus its choice — shared plumbing for the legacy poster entry
/// points and the task-#114 selection. `native_walk` (phase-2 variant A)
/// negotiates within the [`POSTER_NATIVE_CAP_EDGE`] box instead of the display
/// fit and returns the winner at that size (the caller cuts the artifacts).
fn poster_selected_input(
    input: &crate::VideoInput,
    fit: Option<FitBox>,
    native_walk: bool,
    cancel: &AtomicBool,
) -> Result<(DecodedImage, crate::PosterChoice), DecodeError> {
    ensure_mf();
    unsafe {
        let reader = open_video_reader(input)?;
        let info = stream_info(&reader);
        let raw = info
            .as_ref()
            .ok()
            .and_then(|i| hdr_color(&reader, i.height));
        let result = info
            .and_then(|info| poster_inner(&reader, input, &info, fit, native_walk, cancel, raw));
        // Mid-stream reader teardown blocks ~1 s on HEVC — retire off-thread so the
        // decode worker moves on to the next item immediately.
        retire_reader(reader);
        // A driver can reject raw output even on a tagged stream. Keep
        // the previous SDR fallback, never retry a cancelled request.
        if raw.is_some() && result.is_err() && !cancel.load(Ordering::Relaxed) {
            let reader = open_video_reader(input)?;
            let fallback = stream_info(&reader).and_then(|info| {
                poster_inner(&reader, input, &info, fit, native_walk, cancel, None)
            });
            retire_reader(reader);
            return fallback;
        }
        result
    }
}

/// The ONE scored walk per movie (task #114): choose the poster frame, remember
/// WHERE it lives (`PosterChoice`, absolute locator), and cut every consumer's
/// artifact from the same winner on this worker thread — the display-fit poster
/// and the thumbnail tile. `fit` is the display fit (or the thumb fit for a
/// thumb-only selection); the thumb is always cut so poster == thumb by
/// construction.
pub fn decode_video_poster_select(
    input: &crate::VideoInput,
    fit: Option<FitBox>,
    thumb_fit: FitBox,
    native_walk: bool,
    want_native: bool,
    cancel: &AtomicBool,
) -> Result<crate::PosterSelection, DecodeError> {
    let (img, choice) = poster_selected_input(input, fit, native_walk, cancel)?;
    cut_selection(img, choice, fit, thumb_fit, native_walk, want_native)
}

/// Windows HEVC (Dolby Vision or not, [`HevcRoute`](crate::HevcRoute)) uses the
/// bundled HEVC decoder for both walks and recuts.
/// Only retain the Original when the scheduler granted a native slot.
/// The fitted and thumbnail walks stay within their requested bounds.
#[cfg(feature = "ffprobe")]
pub fn ff_dovi_poster_select(
    input: &crate::VideoInput,
    fit: Option<FitBox>,
    thumb_fit: FitBox,
    want_native: bool,
    cancel: &AtomicBool,
) -> Result<crate::PosterSelection, DecodeError> {
    let cap = crate::video::POSTER_NATIVE_CAP_EDGE;
    let size = if want_native {
        Some(FitBox {
            max_width: cap,
            max_height: cap,
        })
    } else {
        fit
    };
    let img = crate::ff_decode_video_poster(input, size, cancel)?;
    let choice = crate::PosterChoice {
        origin_hns: 0,
        relative_hns: 0,
        native_w: img.orig_width,
        native_h: img.orig_height,
        content_hdr: img.format == PixelFormat::Rgba16F,
    };
    cut_selection(img, choice, fit, thumb_fit, want_native, want_native)
}

/// Cut every consumer's artifact from one winning frame (`img` is at walk size:
/// the fitted poster in the fitted variant, native-capped in the native variant
/// and in a replay). Resize failures are REAL failures (phase-1 review f9) —
/// a success-with-no-tile reads as an eviction later and re-walks. Transient
/// clones (thumb cut, native-mode fit cut) are what the phase-2 native permit
/// bounds.
fn cut_selection(
    img: DecodedImage,
    choice: crate::PosterChoice,
    fit: Option<FitBox>,
    thumb_fit: FitBox,
    native_walk: bool,
    want_native: bool,
) -> Result<crate::PosterSelection, DecodeError> {
    let cut = |src: &DecodedImage, to: FitBox| -> Result<DecodedImage, DecodeError> {
        if src.format == PixelFormat::Rgba16F {
            // An HDR poster: cut in linear light, as an HDR still is fitted.
            let floats = src
                .pixels
                .chunks_exact(2)
                .map(|b| half::f16::from_le_bytes([b[0], b[1]]).to_f32())
                .collect();
            let mut img =
                common::finalize_hdr_scrgb(floats, src.width, src.height, src.codec, Some(to))?;
            (img.orig_width, img.orig_height) = (src.orig_width, src.orig_height);
            return Ok(img);
        }
        let (px, w, h) = common::downscale_to_fit(src.pixels.clone(), src.width, src.height, to)?;
        Ok(DecodedImage {
            width: w,
            height: h,
            orig_width: src.orig_width,
            orig_height: src.orig_height,
            codec: src.codec,
            format: PixelFormat::Rgba8,
            pixels: px,
            is_preview: false,
            color: src.color,
            peak: src.peak,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        })
    };
    let thumb_img = Some(cut(&img, thumb_fit)?);
    if !native_walk {
        // Fitted variant: the winner IS the display Fit; no native retained.
        return Ok(crate::PosterSelection {
            choice,
            fit_img: Some(img),
            thumb_img,
            native: None,
        });
    }
    // Native variant / replay: the winner is native-capped. Cut the display Fit
    // from it; keep the native only when the consumer union wants it (a
    // thumb-only selection drops it — plan §3, demand-gated admission).
    let (fit_img, native) = match fit {
        Some(f) => {
            let fitted = Some(cut(&img, f)?);
            (fitted, want_native.then_some(img))
        }
        // Fill/Original mode: the native IS the display artifact and installs
        // as the display's Original rep directly — a second copy in `native`
        // would be redundant bytes (phases-2/3 review f1b).
        None => (Some(img), None),
    };
    Ok(crate::PosterSelection {
        choice,
        fit_img,
        thumb_img,
        native,
    })
}

/// Decode-forward REPLAY of an already-chosen poster frame (task #114 phase 3):
/// fresh reader, absolute seek to `origin + relative` (which lands on the
/// preceding keyframe), then decode forward until the target timestamp — the
/// playback seek algorithm, reproducing the SAME frame by timestamp match,
/// never "first frame after seek". One GOP of decode at most in practice;
/// deadline-capped for hostile indexes. The frame is negotiated native-capped
/// so it can serve every artifact, including the Original install.
pub fn decode_video_poster_replay(
    input: &crate::VideoInput,
    origin_hns: i64,
    relative_hns: i64,
    fit: Option<FitBox>,
    thumb_fit: FitBox,
    want_native: bool,
    cancel: &AtomicBool,
) -> Result<crate::PosterSelection, DecodeError> {
    ensure_mf();
    let deadline = Instant::now() + REPLAY_DEADLINE;
    let target = origin_hns.saturating_add(relative_hns);
    unsafe {
        let reader = open_video_reader(input)?;
        let result = (|| {
            let info = stream_info(&reader)?;
            mf_hidden_codec(info.codec)?;
            let (disp_w, disp_h) = info.display_dims();
            let cap = FitBox {
                max_width: crate::video::POSTER_NATIVE_CAP_EDGE,
                max_height: crate::video::POSTER_NATIVE_CAP_EDGE,
            };
            // The raw reader already checks the timestamp against the same
            // tolerance. Negotiate it here, before any RGB32 conversion.
            // A miss goes to the caller's fresh walk like any other replay.
            if let Some(nc) = hdr_color(&reader, info.height) {
                let (scene, w, h) = read_hdr_frame(&reader, &info, nc, target, cancel, deadline)?;
                let cut = |to| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(DecodeError::Corrupt("cancelled".into()));
                    }
                    let mut img = common::pack_hdr_scrgb(&scene, w, h, info.codec, Some(to))?;
                    (img.orig_width, img.orig_height) = (disp_w, disp_h);
                    Ok(img)
                };
                let limit = |f: FitBox| FitBox {
                    max_width: f.max_width.min(cap.max_width),
                    max_height: f.max_height.min(cap.max_height),
                };
                return Ok(crate::PosterSelection {
                    choice: crate::PosterChoice {
                        origin_hns,
                        relative_hns,
                        native_w: disp_w,
                        native_h: disp_h,
                        content_hdr: true,
                    },
                    fit_img: Some(cut(limit(fit.unwrap_or(cap)))?),
                    thumb_img: Some(cut(limit(thumb_fit))?),
                    native: if want_native && fit.is_some() {
                        Some(cut(cap)?)
                    } else {
                        None
                    },
                });
            }
            let dims = fit_dims(disp_w, disp_h, cap);
            let (w, h, stride) = negotiate_rgb32(&reader, Some(dims))
                .or_else(|_| negotiate_rgb32(&reader, None))
                .map_err(|e| DecodeError::Corrupt(mf_codec_msg(e, info.codec)))?;
            seek_for_replay(&reader, &info, target)?;
            let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let mut last: Option<(Vec<u8>, i64)> = None;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DecodeError::Corrupt("cancelled".into()));
                }
                if Instant::now() >= deadline {
                    break; // hostile index: settle for the closest frame seen
                }
                let mut flags = 0u32;
                let mut ts_hns = 0i64;
                let mut sample = None;
                reader
                    .ReadSample(
                        video,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts_hns),
                        Some(&mut sample),
                    )
                    .map_err(map_read_err)?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                let rgba = sample_to_rgba(&sample, w, h, stride)
                    .map_err(|e| DecodeError::Corrupt(format!("Media Foundation: {e}")))?;
                let reached = ts_hns >= target;
                last = Some((rgba, ts_hns));
                if reached {
                    break;
                }
            }
            // Replay IDENTITY (phases-2/3 review f2): only a frame that actually
            // reached the stored timestamp — within a small tolerance for
            // container rounding — may claim the locator. Deadline/EOF short of
            // the target, or a sparse stream overshooting far past it, is an
            // ERROR: the caller falls back to a fresh scored walk rather than
            // silently attaching the choice to different pixels.
            let (rgba, ts) =
                last.ok_or_else(|| DecodeError::Corrupt("replay decoded no frames".into()))?;
            if ts < target || ts.saturating_sub(target) > REPLAY_TOLERANCE_HNS {
                return Err(DecodeError::Corrupt(
                    "replay missed the chosen frame".into(),
                ));
            }
            let img = DecodedImage {
                width: w,
                height: h,
                orig_width: disp_w,
                orig_height: disp_h,
                codec: info.codec,
                format: PixelFormat::Rgba8,
                pixels: rgba,
                is_preview: false,
                color: info.color,
                peak: 1.0,
                animated: None,
                pages: None,
                model: None,
                recovered: None,
                taken: None,
                facts: None,
                song: None,
                karaoke: false,
            };
            let choice = crate::PosterChoice {
                origin_hns,
                relative_hns,
                native_w: disp_w,
                native_h: disp_h,
                content_hdr: false,
            };
            cut_selection(img, choice, fit, thumb_fit, true, want_native)
        })();
        retire_reader(reader);
        result
    }
}

/// Seek a replay's `reader` to `target_hns`, on Media Foundation's timeline. Media Foundation
/// refuses a position past the duration it reports (`MF_E_INVALID_POSITION`), yet a stream
/// whose first frame comes late (an H.264 B-frame delay: the origin) has its last frames
/// there, so a capture of a video that has played to its end was refused (task #297). Then
/// seek just inside the end instead: that lands on the keyframe before it, and the replay
/// decodes forward to `target_hns` as usual. Any other refusal is the error it always was.
unsafe fn seek_for_replay(
    reader: &IMFSourceReader,
    info: &crate::video::VideoStreamInfo,
    target_hns: i64,
) -> Result<(), DecodeError> {
    let seek = |at: i64| {
        reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &propvariant_i8(at.max(0)))
    };
    let end = info.duration.map(|d| (d.as_nanos() / 100) as i64);
    match (seek(target_hns), end) {
        (Ok(()), _) => Ok(()),
        (Err(e), Some(end)) if e.code().0 as u32 == 0xC00D_36E5 && target_hns >= end => {
            seek(end - 1).map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))
        }
        (Err(e), _) => Err(DecodeError::Corrupt(mf_open_msg(e))),
    }
}

/// Native P010 (NV12 for known 8-bit streams) avoids the CPU video
/// processor's broken chroma when scaling and rotating. A replay
/// verifies the actual timestamp before any color conversion.
unsafe fn read_hdr_frame(
    reader: &IMFSourceReader,
    info: &VideoStreamInfo,
    nc: NativeColor,
    target_hns: i64,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(Vec<f32>, u32, u32), DecodeError> {
    let (w, h, _) = negotiate_hdr(reader, (info.width, info.height), nc)?;
    seek_for_replay(reader, info, target_hns)?;
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut last = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DecodeError::Corrupt("cancelled".into()));
        }
        if Instant::now() >= deadline {
            break;
        }
        let (mut flags, mut ts_hns) = (0u32, 0i64);
        let mut sample = None;
        reader
            .ReadSample(
                video,
                0,
                None,
                Some(&mut flags),
                Some(&mut ts_hns),
                Some(&mut sample),
            )
            .map_err(map_read_err)?;
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            break;
        }
        let Some(sample) = sample else { continue };
        let reached = ts_hns >= target_hns;
        last = Some((sample, ts_hns));
        if reached {
            break;
        }
    }
    let (sample, ts) = last.ok_or_else(|| DecodeError::Corrupt("HDR poster: no frames".into()))?;
    if ts < target_hns || ts.saturating_sub(target_hns) > REPLAY_TOLERANCE_HNS {
        return Err(DecodeError::Corrupt(
            "HDR poster: missed the chosen frame".into(),
        ));
    }
    let planes = hdr_planes(&sample, w, h, nc)?;
    Ok(rotate_cw(
        planes_to_scene(&planes, w, h, &nc),
        w,
        h,
        info.rotation,
    ))
}

/// Turn an RGBA f32 frame `degrees` clockwise (0, 90, 180 or 270), as Media Foundation's
/// video processor does for `MF_MT_VIDEO_ROTATION` (a clip ffprobe calls rotated 90 reports
/// 270 and comes out turned a quarter counter-clockwise).
fn rotate_cw(px: Vec<f32>, w: u32, h: u32, degrees: u32) -> (Vec<f32>, u32, u32) {
    let (wu, hu) = (w as usize, h as usize);
    let (ow, oh) = match degrees {
        90 | 270 => (h, w),
        180 => (w, h),
        _ => return (px, w, h),
    };
    let mut out = vec![0.0; px.len()];
    for dy in 0..oh as usize {
        for dx in 0..ow as usize {
            let (x, y) = match degrees {
                90 => (dy, hu - 1 - dx),
                180 => (wu - 1 - dx, hu - 1 - dy),
                _ => (wu - 1 - dy, dx),
            };
            let (s, d) = ((y * wu + x) * 4, (dy * ow as usize + dx) * 4);
            out[d..d + 4].copy_from_slice(&px[s..s + 4]);
        }
    }
    (out, ow, oh)
}

/// Raw 4:2:0 planes (Y, then interleaved UV; P010's high-aligned u16 unless the stream
/// is 8-bit NV12) → scene-linear scRGB f32 RGBA. The CPU twin of
/// `blaze_render::yuv::planar_to_scene`, which this crate can't depend on: the same
/// range constants, matrix coefficients, encoded clamp, per-channel curve, primaries
/// matrix and, for HLG, the luminance OOTF. The curve runs through a table, since a
/// native-size poster has millions of pixels.
fn planes_to_scene(planes: &[u8], w: u32, h: u32, nc: &crate::mf_hw::NativeColor) -> Vec<f32> {
    let (w, h) = (w as usize, h as usize);
    let ten = !nc.eight_bit;
    const S: f32 = 65535.0 / 64.0; // P010 sample → 10-bit code
    let (y_black, y_scale, c_center, c_scale) = match (ten, nc.full_range) {
        (true, true) => (0.0, S / 1023.0, 32768.0 / 65535.0, S / 1023.0),
        (true, false) => (4096.0 / 65535.0, S / 876.0, 32768.0 / 65535.0, S / 896.0),
        (false, true) => (0.0, 1.0, 128.0 / 255.0, 1.0),
        (false, false) => (16.0 / 255.0, 255.0 / 219.0, 128.0 / 255.0, 255.0 / 224.0),
    };
    let (a, bq, cq, d) = match nc.yuv_matrix {
        crate::YuvMatrix::Bt601 => blaze_color::YuvMatrix::Bt601,
        crate::YuvMatrix::Bt709 => blaze_color::YuvMatrix::Bt709,
        crate::YuvMatrix::Bt2020 => blaze_color::YuvMatrix::Bt2020,
    }
    .coeffs();
    let m = crate::ColorTransform::from_cicp(nc.primaries, 8, 0, true).matrix;
    const STEPS: usize = 16384;
    let hlg = nc.transfer == crate::VideoTransfer::Hlg;
    let lut: Vec<f32> = (0..=STEPS)
        .map(|i| {
            let e = i as f32 / STEPS as f32;
            if hlg {
                blaze_color::hlg::scene(e)
            } else {
                crate::color::pq_to_scrgb(e)
            }
        })
        .collect();
    let eotf = |e: f32| lut[(e.clamp(0.0, 1.0) * STEPS as f32).round() as usize];
    let bytes = if ten { 2 } else { 1 };
    let (luma, uv) = planes.split_at((w * h * bytes).min(planes.len()));
    let read = |plane: &[u8], i: usize| -> f32 {
        if ten {
            u16::from_le_bytes([plane[i * 2], plane[i * 2 + 1]]) as f32 / 65535.0
        } else {
            plane[i] as f32 / 255.0
        }
    };
    let mut out = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        let uv_base = (row / 2) * w; // interleaved samples per chroma row
        for col in 0..w {
            let yn = (read(luma, row * w + col) - y_black) * y_scale;
            let i = uv_base + (col & !1);
            let un = (read(uv, i) - c_center) * c_scale;
            let vn = (read(uv, i + 1) - c_center) * c_scale;
            let (r, g, b) = (
                eotf(yn + a * vn),
                eotf(yn - bq * un - cq * vn),
                eotf(yn + d * un),
            );
            let mut rgb = [
                m[0][0] * r + m[0][1] * g + m[0][2] * b,
                m[1][0] * r + m[1][1] * g + m[1][2] * b,
                m[2][0] * r + m[2][1] * g + m[2][2] * b,
            ];
            if hlg {
                rgb = blaze_color::hlg::ootf(rgb);
            }
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 1.0]);
        }
    }
    out
}

unsafe fn hdr_color(reader: &IMFSourceReader, height: u32) -> Option<NativeColor> {
    let nc = crate::mf_hw::native_color(reader, height);
    matches!(
        nc.transfer,
        crate::VideoTransfer::Pq | crate::VideoTransfer::Hlg
    )
    .then_some(nc)
}

unsafe fn negotiate_hdr(
    reader: &IMFSourceReader,
    size: (u32, u32),
    nc: NativeColor,
) -> Result<(u32, u32, i32), DecodeError> {
    let negotiate = if nc.eight_bit {
        crate::mf_hw::negotiate_nv12
    } else {
        crate::mf_hw::negotiate_p010
    };
    let (w, h) = negotiate(reader, Some(size)).map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))?;
    if (w, h) != size || w == 0 || h == 0 || w % 2 != 0 || h % 2 != 0 {
        return Err(DecodeError::Corrupt(
            "HDR poster: unexpected frame size".into(),
        ));
    }
    Ok((w, h, 0)) // the sample helper handles the planar stride
}

unsafe fn hdr_planes(
    sample: &windows::Win32::Media::MediaFoundation::IMFSample,
    w: u32,
    h: u32,
    nc: NativeColor,
) -> Result<Vec<u8>, DecodeError> {
    if nc.eight_bit {
        crate::mf_hw::sample_to_nv12(sample, w, h)
    } else {
        crate::mf_hw::sample_to_p010(sample, w, h)
    }
    .map_err(|e| DecodeError::Corrupt(format!("Media Foundation: {e}")))
}

/// For the walk only, sample luma at the shared judge scale. Both NV12 and
/// P010 put the top eight luma bits in the last byte of each Y sample.
/// The original planes, including chroma, supply the winning picture.
fn judge_hdr(planes: &[u8], w: u32, h: u32, nc: NativeColor) -> (bool, f32) {
    let bytes = if nc.eight_bit { 1 } else { 2 };
    let tw = w.min(crate::video::POSTER_JUDGE_WIDTH);
    let th = (u64::from(h) * u64::from(tw) / u64::from(w)).clamp(1, 512) as u32;
    let mut rgba = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        let row = ((2 * y + 1) as usize * h as usize / (2 * th) as usize) * w as usize;
        for x in 0..tw {
            let col = (2 * x + 1) as usize * w as usize / (2 * tw) as usize;
            let v = planes[(row + col + 1) * bytes - 1];
            let v = if nc.full_range {
                v
            } else {
                ((v.saturating_sub(16) as u16 * 255 / 219).min(255)) as u8
            };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    crate::video::poster_judge_at_scale(&rgba, tw)
}

/// The stream's first decoded video sample timestamp (hns): the origin the playback
/// producer subtracts from every frame it stamps (`mf_video_producer`, "first frame ts"),
/// and the one the poster walk records as `PosterChoice::origin_hns`. A time on the
/// playback timeline is `origin + time` on Media Foundation's (task #81).
///
/// It is not always 0: an H.264 MP4 with B-frames whose edit list makes the presentation
/// start at 0 (FFmpeg's view) can reach MF with its first sample two frames in, so a frame
/// capture replayed at `0 + time` came back that many frames early.
pub fn video_stream_origin(
    input: &crate::VideoInput,
    cancel: &AtomicBool,
) -> Result<i64, DecodeError> {
    ensure_mf();
    let deadline = Instant::now() + REPLAY_DEADLINE;
    unsafe {
        let reader = open_video_reader(input)?;
        let result = (|| {
            // Decoded output, as the producer reads it: presentation order, so the first
            // sample is the earliest frame (compressed samples come in decode order). A
            // tiny output keeps the one decode cheap.
            negotiate_rgb32(&reader, Some((64, 64)))
                .or_else(|_| negotiate_rgb32(&reader, None))
                .map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))?;
            let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DecodeError::Corrupt("cancelled".into()));
                }
                if Instant::now() >= deadline {
                    return Err(DecodeError::Corrupt("video decoded no frames".into()));
                }
                let mut flags = 0u32;
                let mut ts_hns = 0i64;
                let mut sample = None;
                reader
                    .ReadSample(
                        video,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts_hns),
                        Some(&mut sample),
                    )
                    .map_err(map_read_err)?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    return Err(DecodeError::Corrupt("video decoded no frames".into()));
                }
                if sample.is_some() {
                    return Ok(ts_hns);
                }
            }
        })();
        retire_reader(reader);
        result
    }
}

/// The marker message for `MF_E_INVALID_POSITION` (0xC00D36E5) — MF refusing a
/// positioned read on a raw stream (`BDMV\STREAM\*.m2ts`). Classified at the
/// COM layer, where the HRESULT still exists (task #114 phase 4): the deep walk
/// degrades to its accumulated head best on exactly this code, and NO other
/// (masking real corruption behind a fallback poster is worse than no poster).
const INVALID_POSITION_MSG: &str = "positioned reads not permitted (raw stream)";

/// Map an MF read/seek error, preserving the invalid-position class.
fn map_read_err(e: windows::core::Error) -> DecodeError {
    if e.code().0 as u32 == 0xC00D_36E5 {
        DecodeError::Corrupt(INVALID_POSITION_MSG.into())
    } else {
        DecodeError::Corrupt(mf_open_msg(e))
    }
}

/// Whether a walk error is the typed invalid-position class.
fn is_invalid_position(e: &DecodeError) -> bool {
    matches!(e, DecodeError::Corrupt(m) if m == INVALID_POSITION_MSG)
}

/// Replay watchdog: a healthy replay decodes one GOP (well under a second);
/// this only bounds hostile/corrupt indexes.
const REPLAY_DEADLINE: Duration = Duration::from_secs(10);

/// How far past the stored timestamp a replayed frame may land and still count
/// as THE chosen frame (container timestamp rounding; half a second is far
/// beyond any real rounding and far below any visually different scene cut
/// being silently substituted).
const REPLAY_TOLERANCE_HNS: i64 = 5_000_000;

/// Source reader with the playback-identical configuration: advanced video
/// processing (YUV→RGB + rotation), all streams deselected, video selected.
/// A path opens by URL; in-RAM bytes (an archive entry) through a fresh tagged
/// byte stream (`mf_stream`) — everything downstream is identical.
pub(crate) unsafe fn open_video_reader(
    input: &crate::VideoInput,
) -> Result<IMFSourceReader, DecodeError> {
    #[cfg(test)]
    READER_OPENS.set(READER_OPENS.get() + 1);
    let inner = || -> windows::core::Result<IMFSourceReader> {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.expect("MFCreateAttributes succeeded");
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader: IMFSourceReader = match crate::mf_stream::ReaderSource::new(input)? {
            crate::mf_stream::ReaderSource::Url(url) => MFCreateSourceReaderFromURL(&url, &attrs)?,
            crate::mf_stream::ReaderSource::Stream(bs) => {
                MFCreateSourceReaderFromByteStream(&bs, &attrs)?
            }
        };
        // Deselect everything, then select only video: a selected-but-unread stream
        // queues samples indefinitely (MF documented behavior; audio is played by a
        // separate player in later phases, never read from this reader).
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)?;
        Ok(reader)
    };
    inner().map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))
}

/// Diagnostic open/negotiate error text: name the fix when one exists (the same
/// Store-extension pattern as HEIC stills / Live Photo HEVC).
pub(crate) fn mf_open_msg(e: windows::core::Error) -> String {
    match e.code().0 as u32 {
        // MF_E_TOPO_CODEC_NOT_FOUND — container opened, codec missing.
        0xC00D_5212 => crate::video::missing_codec_error("Video"),
        // MF_E_UNSUPPORTED_BYTESTREAM_TYPE — no container handler at all.
        0xC00D_36C4 => {
            "this video container is not supported by Windows Media Foundation".to_string()
        }
        _ => format!("Media Foundation: {e}"),
    }
}

/// Test switch: `BLAZE_MF_HIDE=HEVC` (codec names as Details shows them,
/// comma-separated) makes Media Foundation decode as if that codec's Store
/// extension were missing, so a PC that has it can show what one without it
/// does. Opening and the Details facts still work, as they do on such a PC; the
/// decode fails with the missing-codec error that names the extension.
pub(crate) fn mf_hidden_codec(codec: &str) -> Result<(), DecodeError> {
    static HIDDEN: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let hidden = HIDDEN.get_or_init(|| {
        std::env::var("BLAZE_MF_HIDE")
            .map(|v| v.split(',').map(|c| c.trim().to_string()).collect())
            .unwrap_or_default()
    });
    if hidden.iter().any(|c| c.eq_ignore_ascii_case(codec)) {
        return Err(DecodeError::Corrupt(crate::video::missing_codec_error(
            codec,
        )));
    }
    Ok(())
}

/// [`mf_open_msg`] for a stream whose codec is known (`VideoStreamInfo::codec`): a
/// missing decoder names the Store extension that adds it.
pub(crate) fn mf_codec_msg(e: windows::core::Error, codec: &str) -> String {
    if e.code().0 as u32 == 0xC00D_5212 {
        crate::video::missing_codec_error(codec)
    } else {
        mf_open_msg(e)
    }
}

pub(crate) unsafe fn stream_info(reader: &IMFSourceReader) -> Result<VideoStreamInfo, DecodeError> {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let native = reader
        .GetNativeMediaType(video, 0)
        .map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))?;
    let codec = native
        .GetGUID(&MF_MT_SUBTYPE)
        .map(|sub| codec_name(&sub))
        .unwrap_or("Video");
    let packed = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
    let (width, height) = ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32);
    let fps = native
        .GetUINT64(&MF_MT_FRAME_RATE)
        .map(|fr| {
            let (n, d) = ((fr >> 32) as u32, (fr & 0xFFFF_FFFF) as u32);
            if d == 0 {
                0.0
            } else {
                n as f64 / d as f64
            }
        })
        .unwrap_or(0.0);
    let rotation = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) % 360;
    let duration = reader
        .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        .ok()
        .and_then(|pv| propvariant_u64(&pv))
        .filter(|&hns| hns > 0)
        .map(|hns| Duration::from_nanos(hns * 100));
    let has_audio = reader
        .GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0)
        .is_ok();
    let color = native_color(reader, video);
    Ok(VideoStreamInfo {
        codec,
        width,
        height,
        rotation,
        fps,
        duration,
        has_audio,
        color,
        // MF doesn't surface the DoVi record; the Windows FFmpeg build is
        // demuxers-only for tracks, so the summary stays unprobed there.
        dovi: None,
    })
}

/// The Media Foundation half of the shared poster walk (task #121).
///
/// The *policy* — which offsets, in what order, when a deadline ends the walk, what
/// survives a refusal — lives once in [`crate::poster_walk`]. This supplies only the
/// Windows *mechanics*: recreate-to-seek, pixel format negotiation, the typed
/// invalid-position refusal, and off-thread reader retirement.
struct MfPosterBackend<'a> {
    /// The caller-owned head reader, already negotiated. **Never retired here** —
    /// [`poster_selected_input`] owns it and retires it once `poster_inner` returns.
    /// Holding an owned clone would create a second COM reference that later drops
    /// *inline*, which is exactly the ~1 s HEVC teardown this module exists to keep
    /// off the decode worker.
    head: &'a IMFSourceReader,
    raw: Option<NativeColor>,
    /// The reader created by the most recent deep seek, if any. Owned, and retired
    /// off-thread on replacement (top of [`PosterBackend::seek`]) and on `Drop`.
    positioned: Option<IMFSourceReader>,
    input: &'a crate::VideoInput,
    /// Negotiated `(w, h, stride)` of whichever reader is current — a reopened reader
    /// can in principle negotiate a different size, so each burst reads its own.
    dims: (u32, u32, i32),
    /// The size each reopen *asks* for: the head negotiation's dims.
    want: (u32, u32),
    duration: Option<Duration>,
    /// The stream's first-sample timestamp — the ABSOLUTE origin every seek and the
    /// stored choice are anchored to (MPEG-TS files start nonzero; a bare relative
    /// offset seeks the wrong place there — task #114 / playback's `origin + relative`
    /// lesson). Set by the head burst's first sample.
    origin: Option<i64>,
    cancel: &'a AtomicBool,
}

impl MfPosterBackend<'_> {
    /// The reader the next burst reads from: the deep-seek reader once one exists,
    /// the caller's head reader before that.
    fn reader(&self) -> &IMFSourceReader {
        self.positioned.as_ref().unwrap_or(self.head)
    }

    /// Retire the deep-seek reader, if one is held. Every path that can lose a
    /// reader funnels through here — `seek` before it opens a replacement, and
    /// `Drop` — so no early return can leak one into an inline teardown.
    fn retire_positioned(&mut self) {
        if let Some(reader) = self.positioned.take() {
            retire_reader(reader);
        }
    }
}

impl Drop for MfPosterBackend<'_> {
    fn drop(&mut self) {
        self.retire_positioned();
    }
}

impl PosterBackend for MfPosterBackend<'_> {
    /// Owned RGBA or HDR planes plus the dims it was decoded at (a deep-seek reader could
    /// negotiate a different size, so the winner carries its own for the final fit).
    type Frame = (Vec<u8>, u32, u32);

    fn duration(&self) -> Option<Duration> {
        self.duration
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// **Recreate** the reader positioned at `target` rather than repositioning the
    /// warm one: a warm HEVC reposition blocks ~1 s (spike-measured) while a fresh
    /// open is ~86 ms even over SMB.
    fn seek(&mut self, target: Duration) -> Result<(), SeekError> {
        // Retire the previous burst's reader BEFORE opening its replacement — the
        // same ordering the old `deep_scan` had (retire immediately after each
        // burst), so at most one deep reader is ever held.
        self.retire_positioned();
        let origin = self.origin.unwrap_or(0);
        match unsafe { reopen_for_walk(self.input, self.want, target, origin, self.raw) } {
            Ok((reader, w, h, stride)) => {
                self.positioned = Some(reader);
                self.dims = (w, h, stride);
                Ok(())
            }
            // A raw BDMV stream refusing positioned reads: no deeper offset can ever
            // succeed, so the walk stops and the accumulated head best becomes the
            // poster (task #114 phase 4). `reopen_for_walk` already retired the
            // reader it opened.
            Err(e) if is_invalid_position(&e) => Err(SeekError::Refused),
            // Any other failure is just this offset — try the next one.
            Err(_) => Err(SeekError::Failed),
        }
    }

    fn scan(
        &mut self,
        limit: usize,
        best: &mut Best<Self::Frame>,
        deadline: Instant,
    ) -> Result<ScanOutcome, DecodeError> {
        let dims = self.dims;
        // Only a POSITIONED reader can legitimately answer "positioned reads not
        // permitted", and only there does that refusal mean "stop, keep the head
        // best". Read from the head reader the same error is a genuine failure and
        // must propagate — exactly as it did before task #121.
        let positioned = self.positioned.is_some();
        // `origin` rides a local so the burst can borrow the reader out of `self`
        // immutably; it is written back below, before any caller can observe it.
        let mut origin = self.origin;
        let outcome = unsafe {
            burst(
                self.reader(),
                dims,
                self.raw,
                positioned,
                limit,
                best,
                &mut origin,
                self.cancel,
                deadline,
            )
        };
        // Only the HEAD burst defines the origin: it is the stream's FIRST sample
        // timestamp, and a deep burst starts mid-stream by construction. The old
        // `deep_scan` enforced this by handing each deep burst a pre-set value it
        // could not overwrite; the rule is stated directly here instead. It matters
        // only in the corner where the head decoded nothing at all — there the
        // origin must stay unset (falling back to 0) rather than be redefined by a
        // deep sample, or `PosterChoice` would split the same absolute timestamp
        // differently than it does today.
        if !positioned {
            self.origin = origin;
        }
        outcome
    }
}

/// A Blu-ray menu still can consist of one picture and one dedicated
/// program clock reference (PCR). Media Foundation can report EOF before
/// delivering even a compressed sample for these. Repeating the clock-only
/// packet gives its demuxer a second clock boundary without adding a picture.
/// Only the temporary poster reader sees these bytes.
fn disc_still_input(input: &crate::VideoInput) -> Option<crate::VideoInput> {
    use crate::VideoInput;
    use std::io::Read;
    const LIMIT: usize = 2 * 1024 * 1024;
    const PACKET: usize = 192;
    let mut bytes = match input {
        VideoInput::Path(path) => {
            if !path.extension()?.eq_ignore_ascii_case("m2ts") {
                return None;
            }
            let file = std::fs::File::open(path).ok()?;
            let size = file.metadata().ok()?;
            if !size.is_file() || size.len() > LIMIT as u64 {
                return None;
            }
            let mut bytes = Vec::with_capacity(size.len() as usize + PACKET);
            file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
            bytes
        }
        VideoInput::Bytes { data, name }
            if data.len() <= LIMIT && Path::new(name).extension()?.eq_ignore_ascii_case("m2ts") =>
        {
            data.as_ref().clone()
        }
        _ => return None,
    };
    if bytes.len() > LIMIT || !bytes.len().is_multiple_of(PACKET) {
        return None;
    }
    let mut clock = None;
    let mut video_starts = 0;
    for (i, packet) in bytes.chunks_exact(PACKET).enumerate() {
        // Four-byte arrival timestamp, then a 188-byte transport packet.
        if packet[4] != 0x47 {
            return None;
        }
        let pid = u16::from_be_bytes([packet[5] & 0x1f, packet[6]]);
        match pid {
            0x1001 => {
                // Dedicated PCR, adaptation field only, no payload.
                if clock.is_some()
                    || packet[7] & 0x30 != 0x20
                    || packet[8] != 183
                    || packet[9] & 0x10 == 0
                {
                    return None;
                }
                clock = Some(i * PACKET);
            }
            0x1011 if packet[5] & 0x40 != 0 => video_starts += 1,
            _ => {}
        }
    }
    if video_starts != 1 {
        return None;
    }
    let start = clock?;
    bytes.extend_from_within(start..start + PACKET);
    Some(VideoInput::Bytes {
        data: std::sync::Arc::new(bytes),
        name: "still.m2ts".into(),
    })
}

unsafe fn poster_inner(
    reader: &IMFSourceReader,
    input: &crate::VideoInput,
    info: &VideoStreamInfo,
    fit: Option<FitBox>,
    native_walk: bool,
    cancel: &AtomicBool,
    raw: Option<NativeColor>,
) -> Result<(DecodedImage, crate::PosterChoice), DecodeError> {
    let deadline = Instant::now() + POSTER_DEADLINE;
    mf_hidden_codec(info.codec)?;
    let (disp_w, disp_h) = info.display_dims();

    // Ask the MF video processor for fitted output (spike-verified). If the fitted
    // negotiation is rejected, fall back to native size and downscale ourselves.
    // The native-variant walk (phase 2, task #114) negotiates within the
    // POSTER_NATIVE_CAP_EDGE box instead: the winner comes out ready to BE the
    // parked Original, and the caller cuts the display/thumb artifacts from it.
    let fitted = if native_walk {
        Some(fit_dims(
            disp_w,
            disp_h,
            FitBox {
                max_width: crate::video::POSTER_NATIVE_CAP_EDGE,
                max_height: crate::video::POSTER_NATIVE_CAP_EDGE,
            },
        ))
    } else {
        fit.map(|f| fit_dims(disp_w, disp_h, f))
    };
    let (w, h, stride) = if let Some(nc) = raw {
        negotiate_hdr(reader, (info.width, info.height), nc)?
    } else {
        match fitted {
            Some(dims) => match negotiate_rgb32(reader, Some(dims)) {
                Ok(n) => n,
                Err(_) => negotiate_rgb32(reader, None)
                    .map_err(|e| DecodeError::Corrupt(mf_codec_msg(e, info.codec)))?,
            },
            None => negotiate_rgb32(reader, None)
                .map_err(|e| DecodeError::Corrupt(mf_codec_msg(e, info.codec)))?,
        }
    };
    if w == 0 || h == 0 {
        return Err(DecodeError::Corrupt("video has no frames".into()));
    }

    let mut best = Best::new();
    // The cheap head walk, then — only if it found nothing good — the shallow→deep
    // seeks past the intro (the feature-film case). That policy is SHARED (task
    // #121, `poster_walk::walk_poster`); this module supplies only the mechanics.
    // Either outcome assembles from `best`: the fallback is the least-black frame.
    let mut origin = {
        let mut backend = MfPosterBackend {
            head: reader,
            raw,
            positioned: None,
            input,
            dims: (w, h, stride),
            want: (w, h),
            duration: info.duration,
            origin: None,
            cancel,
        };
        let _good = walk_poster(&mut backend, &mut best, deadline)?;
        backend.origin
        // `backend` drops HERE, retiring the last deep-seek reader off-thread
        // before the fit below — as prompt as the old per-burst `retire_reader`.
    };

    if best.is_empty()
        && raw.is_none()
        && info.codec == "MPEG-2"
        && !cancel.load(Ordering::Relaxed)
        && Instant::now() < deadline
    {
        if let Some(still) = disc_still_input(input) {
            let retry = open_video_reader(&still)?;
            let result = negotiate_rgb32(&retry, Some((w, h)))
                .map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))
                .and_then(|size| {
                    burst(
                        &retry,
                        size,
                        None,
                        false,
                        8,
                        &mut best,
                        &mut origin,
                        cancel,
                        deadline,
                    )
                });
            retire_reader(retry);
            result?;
        }
    }
    let ((pixels, bw, bh), best_ts) = best
        .take()
        .ok_or_else(|| DecodeError::Corrupt("video decoded no frames".into()))?;
    let origin = origin.unwrap_or(0);
    if let Some(nc) = raw {
        let (scene, w, h) = rotate_cw(planes_to_scene(&pixels, bw, bh, &nc), bw, bh, info.rotation);
        let size = if native_walk {
            let edge = crate::video::POSTER_NATIVE_CAP_EDGE;
            Some(FitBox {
                max_width: edge,
                max_height: edge,
            })
        } else {
            fit
        };
        let img = common::finalize_hdr_scrgb(scene, w, h, info.codec, size)?;
        let choice = crate::PosterChoice {
            origin_hns: origin,
            relative_hns: (best_ts - origin).max(0),
            native_w: disp_w,
            native_h: disp_h,
            content_hdr: true,
        };
        return Ok((img, choice));
    }

    let rgba = pixels;
    // If the processor already scaled, this fit is a no-op; the native-size
    // fallback path pays one Lanczos here (posters are off the hot path). The
    // native walk returns the winner AT WALK SIZE — the caller cuts artifacts.
    let (rgba, fw, fh) = if native_walk {
        (rgba, bw, bh)
    } else {
        match fit {
            Some(f) => common::downscale_to_fit(rgba, bw, bh, f)?,
            None => (rgba, bw, bh),
        }
    };
    let choice = crate::PosterChoice {
        origin_hns: origin,
        relative_hns: (best_ts - origin).max(0),
        native_w: disp_w,
        native_h: disp_h,
        // RGB32: an SDR clip, or an HDR one whose raw negotiation failed. MF SDR-clamps
        // PQ/HLG here, so these pixels are never HDR scene values.
        content_hdr: false,
    };
    Ok((
        DecodedImage {
            width: fw,
            height: fh,
            orig_width: disp_w,
            orig_height: disp_h,
            codec: info.codec,
            format: PixelFormat::Rgba8,
            pixels: rgba,
            is_preview: false,
            color: info.color,
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        },
        choice,
    ))
}

/// How a burst's `ReadSample` failure concludes.
///
/// The post-seek `ReadSample` refusing positioned reads is the **second**
/// invalid-position site (the first is the seek itself), and the reason a burst
/// reports three outcomes rather than a `bool`: collapsing this into "found nothing"
/// would march the walk on through every deeper offset that cannot possibly succeed,
/// regressing the task-#114 phase-4 BDMV degrade.
///
/// `positioned` is load-bearing. Only a reader created by a deep seek can meaningfully
/// answer "positioned reads not permitted", and only there does the refusal mean *stop
/// and keep the head best*. From the un-positioned head reader the very same HRESULT is
/// a genuine failure and must propagate — which is what it did before task #121, when
/// the head walk's `?` carried it straight out of `poster_inner`.
fn classify_burst_read(e: DecodeError, positioned: bool) -> Result<ScanOutcome, DecodeError> {
    if positioned && is_invalid_position(&e) {
        Ok(ScanOutcome::Stop)
    } else {
        Err(e)
    }
}

/// One burst: decode up to `limit` frames from `reader`'s current position, judging
/// each into `best`.
///
/// This is the mechanics half of [`PosterBackend::scan`] — the shared driver
/// ([`crate::poster_walk::walk_poster`]) owns which position a burst starts from and
/// what each conclusion means. `positioned` says whether `reader` was created by a
/// deep seek, which is what makes an invalid-position refusal degrade rather than
/// fail.
#[allow(clippy::too_many_arguments)]
unsafe fn burst(
    reader: &IMFSourceReader,
    size: (u32, u32, i32),
    raw: Option<NativeColor>,
    positioned: bool,
    limit: usize,
    best: &mut Best<(Vec<u8>, u32, u32)>,
    origin: &mut Option<i64>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<ScanOutcome, DecodeError> {
    let (w, h, stride) = size;
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    for _ in 0..limit {
        if cancel.load(Ordering::Relaxed) {
            return Err(DecodeError::Corrupt("poster walk cancelled".into()));
        }
        // The driver only checks BETWEEN bursts, so the per-sample check is this
        // backend's half of the contract: without it a single burst on hostile input
        // could overrun the watchdog. Expiry keeps the best so far — never an error
        // (a poster is a background nicety).
        if Instant::now() >= deadline {
            return Ok(ScanOutcome::Stop);
        }
        let mut flags = 0u32;
        let mut ts_hns = 0i64;
        let mut sample = None;
        if let Err(e) = reader.ReadSample(
            video,
            0,
            None,
            Some(&mut flags),
            Some(&mut ts_hns),
            Some(&mut sample),
        ) {
            return classify_burst_read(map_read_err(e), positioned);
        }
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            break;
        }
        let Some(sample) = sample else { continue };
        // The head burst's first sample defines the stream origin (deep bursts
        // arrive with it already set — get_or_insert keeps the first).
        origin.get_or_insert(ts_hns);
        let (pixels, (good, score)) = if let Some(nc) = raw {
            let planes = hdr_planes(&sample, w, h, nc)?;
            let judgement = judge_hdr(&planes, w, h, nc);
            (planes, judgement)
        } else {
            let rgba = sample_to_rgba(&sample, w, h, stride)
                .map_err(|e| DecodeError::Corrupt(format!("Media Foundation: {e}")))?;
            let judgement = crate::video::poster_judge(&rgba, w, h);
            (rgba, judgement)
        };
        if good {
            best.win((pixels, w, h), ts_hns);
            return Ok(ScanOutcome::Good);
        }
        best.consider_with(score, ts_hns, || (pixels, w, h));
    }
    Ok(ScanOutcome::Exhausted)
}

/// Open a fresh reader with the same RGB32 or native planar format and position it at
/// `target` — the poster deep-seek's "recreate, don't reposition-warm" step. Mirrors
/// the playback producer's `reopen_at` (RGB32 branch); the fresh reader's seek is the
/// cheap ~86 ms open, not the ~1 s warm HEVC reposition.
unsafe fn reopen_for_walk(
    input: &crate::VideoInput,
    dims: (u32, u32),
    target: Duration,
    origin_hns: i64,
    raw: Option<NativeColor>,
) -> Result<(IMFSourceReader, u32, u32, i32), DecodeError> {
    let reader = open_video_reader(input)?;
    let r = (|| {
        let (w, h, stride) = if let Some(nc) = raw {
            negotiate_hdr(&reader, dims, nc)?
        } else {
            negotiate_rgb32(&reader, Some(dims))
                .or_else(|_| negotiate_rgb32(&reader, None))
                .map_err(|e| DecodeError::Corrupt(mf_open_msg(e)))?
        };
        // ABSOLUTE seek: origin + offset, exactly as playback seeks (task #114 —
        // MPEG-TS streams start nonzero; a bare relative offset lands short).
        let hns = origin_hns.saturating_add((target.as_nanos() / 100) as i64);
        let pos = propvariant_i8(hns.max(0));
        reader
            .SetCurrentPosition(&windows::core::GUID::zeroed(), &pos)
            .map_err(map_read_err)?;
        Ok((w, h, stride))
    })();
    match r {
        Ok((w, h, stride)) => Ok((reader, w, h, stride)),
        Err(e) => {
            // Every reader retires off-thread — including the seek-refusal path
            // (an HEVC teardown blocks ~1 s; review f5).
            retire_reader(reader);
            Err(e)
        }
    }
}

pub(crate) unsafe fn negotiate_rgb32(
    reader: &IMFSourceReader,
    size: Option<(u32, u32)>,
) -> windows::core::Result<(u32, u32, i32)> {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let out = MFCreateMediaType()?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    if let Some((w, h)) = size {
        out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
    }
    reader.SetCurrentMediaType(video, None, &out)?;
    keep_source_timing(reader);
    let cur = reader.GetCurrentMediaType(video)?;
    let packed = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (w, h) = ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32);
    let stride = cur
        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
        .map(|s| s as i32)
        .unwrap_or((w * 4) as i32);
    Ok((w, h, stride))
}

/// Turn off the video processor's frame-rate conversion, so every decoded frame comes
/// out with its own timestamp. Call after setting the output type, which builds the
/// chain. With advanced video processing on, the processor resamples to the output
/// type's frame rate, which the reader copies from the native type, and Media
/// Foundation's Matroska source reports half the real rate (15 fps for a 30 fps file):
/// every MKV played at half its frame rate. Passing frames through is also right for
/// variable-rate phone video. Best effort: a chain without a processor has nothing to set.
pub(crate) unsafe fn keep_source_timing(reader: &IMFSourceReader) {
    let Ok(ex) = reader.cast::<IMFSourceReaderEx>() else {
        return;
    };
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    // A decoder and a processor, at most a few more; the index ends the walk.
    for index in 0..8 {
        let mut transform = None;
        if ex
            .GetTransformForStream(video, index, None, &mut transform)
            .is_err()
        {
            break;
        }
        if let Some(attrs) = transform.and_then(|t| t.GetAttributes().ok()) {
            let _ = attrs.SetUINT32(&MF_XVP_DISABLE_FRC, 1);
        }
    }
}

/// Aspect-preserving fit of `(w, h)` into `fit`, never upscaling, even dims (keeps
/// YUV-derived pipelines happy — same rule the phase-0 spike used).
pub(crate) fn fit_dims(w: u32, h: u32, fit: FitBox) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (fit.max_width.max(2), fit.max_height.max(2));
    }
    let scale = (fit.max_width as f64 / w as f64)
        .min(fit.max_height as f64 / h as f64)
        .min(1.0);
    let fw = ((w as f64 * scale).round() as u32).max(2) & !1;
    let fh = ((h as f64 * scale).round() as u32).max(2) & !1;
    (fw, fh)
}

pub(crate) fn codec_name(sub: &windows::core::GUID) -> &'static str {
    let named = [
        (MFVideoFormat_H264, "H.264"),
        (MFVideoFormat_HEVC, "HEVC"),
        (MFVideoFormat_HEVC_ES, "HEVC"),
        (MFVideoFormat_VP80, "VP8"),
        (MFVideoFormat_VP90, "VP9"),
        (MFVideoFormat_AV1, "AV1"),
        (MFVideoFormat_WMV1, "WMV"),
        (MFVideoFormat_WMV2, "WMV"),
        (MFVideoFormat_WMV3, "WMV"),
        (MFVideoFormat_WVC1, "VC-1"),
        (MFVideoFormat_MPEG2, "MPEG-2"),
        (MFVideoFormat_MP4V, "MPEG-4"),
        (MFVideoFormat_MP43, "MPEG-4"),
        (MFVideoFormat_MJPG, "MJPEG"),
        (MFVideoFormat_H263, "H.263"),
    ];
    for (g, n) in named {
        if *sub == g {
            return n;
        }
    }
    "Video"
}

/// A `VT_I8` PROPVARIANT holding a 100 ns media position — what
/// `IMFSourceReader::SetCurrentPosition` takes (the video seek, task #79).
pub(crate) fn propvariant_i8(value: i64) -> PROPVARIANT {
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_I8,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { hVal: value },
            }),
        },
    }
}

fn propvariant_u64(pv: &PROPVARIANT) -> Option<u64> {
    unsafe {
        let inner = &pv.Anonymous.Anonymous;
        match inner.vt {
            VT_UI8 => Some(inner.Anonymous.uhVal),
            VT_I8 => u64::try_from(inner.Anonymous.hVal).ok(),
            _ => None,
        }
    }
}

/// Bound on readers being torn down concurrently on detached threads. Beyond it we
/// drop inline (backpressure) rather than grow threads without limit under a fast
/// blaze-through of a video-heavy folder.
const MAX_PENDING_RETIREMENTS: usize = 8;
static PENDING_RETIREMENTS: AtomicUsize = AtomicUsize::new(0);

/// Retire a source reader without blocking the calling decode worker: HEVC MFT
/// shutdown inside the drop blocks ~1 s (spike D). The thread is detached and
/// counted; at the cap we accept the inline block instead of unbounded threads.
///
/// Soundness of the `Send` wrapper: the reader is created on an MTA-initialized
/// worker (every caller runs [`ensure_mf`], which `CoInitializeEx(MULTITHREADED)`s
/// the thread), MF objects are free-threaded, and the retirement thread joins the
/// MTA before releasing — so cross-thread release is within the COM rules.
pub(crate) fn retire_reader(reader: IMFSourceReader) {
    struct SendReader {
        _reader: IMFSourceReader, // held only for its Drop (the MFT shutdown)
    }
    unsafe impl Send for SendReader {}

    let pending = PENDING_RETIREMENTS.fetch_add(1, Ordering::AcqRel);
    if pending >= MAX_PENDING_RETIREMENTS {
        PENDING_RETIREMENTS.fetch_sub(1, Ordering::AcqRel);
        drop(reader);
        return;
    }
    let carried = SendReader { _reader: reader };
    std::thread::spawn(move || {
        ensure_mf(); // join the MTA on this thread before the release
        drop(carried);
        PENDING_RETIREMENTS.fetch_sub(1, Ordering::AcqRel);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name)
    }

    #[test]
    fn probe_reports_the_fixtures_stream_facts() {
        let info = probe_video_stream(&fixture("black_then_color.mp4")).expect("probe");
        assert_eq!(info.codec, "H.264");
        assert_eq!((info.width, info.height), (64, 64));
        assert!(info.fps > 29.0 && info.fps < 31.0, "fps {}", info.fps);
        let dur = info.duration.expect("mp4 reports duration");
        assert!(dur > Duration::from_millis(800) && dur < Duration::from_millis(1500));
        assert!(!info.has_audio);
    }

    #[test]
    fn disc_still_retry_appends_only_the_clock_and_rejects_other_inputs() {
        let data = std::fs::read(fixture("disc-still.m2ts")).unwrap();
        let from_bytes = |buf: Vec<u8>| crate::VideoInput::Bytes {
            data: std::sync::Arc::new(buf),
            name: "still.M2TS".into(),
        };
        let retry = disc_still_input(&from_bytes(data.clone())).unwrap();
        let crate::VideoInput::Bytes { data: padded, .. } = &retry else {
            panic!()
        };
        assert_eq!(&padded[..data.len()], data);
        assert_eq!(&padded[data.len()..], &data[3 * 192..4 * 192]);
        assert!(disc_still_input(&retry).is_none());
        assert!(disc_still_input(&from_bytes(data[1..].to_vec())).is_none());
        let mut two = data.clone();
        two.extend_from_slice(&data[4 * 192..5 * 192]);
        assert!(disc_still_input(&from_bytes(two)).is_none());
        let mut payload = data;
        payload[3 * 192 + 7] |= 0x10;
        assert!(disc_still_input(&from_bytes(payload)).is_none());
    }

    #[test]
    fn disc_menu_still_with_one_clock_packet_has_a_poster() {
        let input = crate::VideoInput::Path(fixture("disc-still.m2ts"));
        let cancel = AtomicBool::new(false);
        let fit = FitBox {
            max_width: 160,
            max_height: 90,
        };
        let result = match decode_video_poster_select(&input, Some(fit), fit, false, true, &cancel)
        {
            Err(DecodeError::Corrupt(message))
                if message.starts_with("no codec for this video") =>
            {
                eprintln!("MPEG-2 decoder unavailable on this Windows installation");
                return;
            }
            result => result.expect("single-picture M2TS poster"),
        };
        let poster = result.fit_img.unwrap();
        assert_eq!((poster.orig_width, poster.orig_height), (1920, 1080));
        assert_eq!((poster.width, poster.height), (160, 90));
        assert_eq!(poster.codec, "MPEG-2");
        assert!(crate::video::poster_frame_bright_enough(&poster.pixels));
        assert_eq!(poster.pixels, result.thumb_img.unwrap().pixels);
    }

    #[test]
    fn poster_walks_past_the_black_lead_in() {
        let img = decode_video_poster(
            &fixture("black_then_color.mp4"),
            Some(FitBox {
                max_width: 64,
                max_height: 64,
            }),
            &AtomicBool::new(false),
        )
        .expect("poster");
        assert!(img.is_well_formed());
        assert_eq!(img.codec, "H.264");
        // The fixture's first ~10 frames are pure black; the accepted poster must be
        // one of the bright frames after them.
        assert!(
            crate::video::poster_frame_bright_enough(&img.pixels),
            "poster must skip the black lead-in (mean luma {})",
            crate::video::mean_luma_rgba8(&img.pixels, 1),
        );
    }

    /// Phase 2 (deep seek). A 16 s clip that is black for its first 7 s — well past
    /// the head walk (`POSTER_HEAD_FRAMES` ≈ 1 s at 30 fps) — with high-contrast
    /// content after. The head walk finds only black, so a poster that isn't black
    /// PROVES the deep seek ran (offset 8 s, under `poster_deep_cap(16 s)` = 8 s).
    #[test]
    fn poster_deep_seeks_past_a_long_black_intro() {
        let img = decode_video_poster(
            &fixture("deep_seek_black_lead.mp4"),
            Some(FitBox {
                max_width: 64,
                max_height: 64,
            }),
            &AtomicBool::new(false),
        )
        .expect("poster");
        assert!(img.is_well_formed());
        // Only reachable by seeking past the 7 s black intro (the head walk sees
        // black-only and could never produce a bright frame).
        assert!(
            crate::video::poster_frame_bright_enough(&img.pixels),
            "deep seek must land on the content past the black intro (mean luma {})",
            crate::video::mean_luma_rgba8(&img.pixels, 1),
        );
    }

    /// The archive seam: probing + poster-decoding the same fixture from in-RAM
    /// bytes (no path) must agree with the path versions — configuration-identical
    /// readers by construction.
    #[test]
    fn probe_and_poster_from_bytes_match_the_path_versions() {
        let data =
            std::sync::Arc::new(std::fs::read(fixture("black_then_color.mp4")).expect("bytes"));
        let input = crate::VideoInput::Bytes {
            data,
            name: "folder/black_then_color.mp4".into(),
        };
        let info = probe_video_input(&input).expect("probe from bytes");
        assert_eq!(info.codec, "H.264");
        assert_eq!((info.width, info.height), (64, 64));
        let img = decode_video_poster_input(
            &input,
            Some(FitBox {
                max_width: 64,
                max_height: 64,
            }),
            &AtomicBool::new(false),
        )
        .expect("poster from bytes");
        assert!(img.is_well_formed());
        assert!(
            crate::video::poster_frame_bright_enough(&img.pixels),
            "bytes poster must skip the black lead-in too"
        );
    }

    #[test]
    fn a_missing_file_and_garbage_bytes_fail_cleanly() {
        let missing = probe_video_stream(std::path::Path::new(r"C:\nope\missing.mp4"));
        assert!(missing.is_err());
        let dir = std::env::temp_dir().join("blaze_mf_poster_test");
        let _ = std::fs::create_dir_all(&dir);
        let junk = dir.join("junk.mp4");
        std::fs::write(&junk, b"definitely not an mp4").unwrap();
        assert!(probe_video_stream(&junk).is_err());
        assert!(decode_video_poster(&junk, None, &AtomicBool::new(false)).is_err());
        let _ = std::fs::remove_file(&junk);
    }

    /// Opt-in corpus check (codec extensions vary by machine): set
    /// `PB_VIDEO_POSTER_CLIP` to a real clip to run the full poster + probe path
    /// against it. Prints the outcome for eyeballing.
    #[test]
    fn opt_in_real_clip_poster() {
        let Ok(clip) = std::env::var("PB_VIDEO_POSTER_CLIP") else {
            eprintln!("PB_VIDEO_POSTER_CLIP not set — skipping");
            return;
        };
        let path = std::path::PathBuf::from(clip);
        let t0 = std::time::Instant::now();
        let info = probe_video_stream(&path).expect("probe");
        let t_probe = t0.elapsed();
        let t0 = std::time::Instant::now();
        let img = decode_video_poster(
            &path,
            Some(FitBox {
                max_width: 3840,
                max_height: 2160,
            }),
            &AtomicBool::new(false),
        )
        .expect("poster");
        let (mean, std) = crate::video::luma_stats_rgba8(&img.pixels, 8);
        eprintln!(
            "clip: {} {}x{} {:.2}fps dur={:?} audio={} | poster {}x{} mean={:.3} std={:.3} score={:.3} detail={:.3} probe={:?} poster={:?}",
            info.codec,
            info.width,
            info.height,
            info.fps,
            info.duration,
            info.has_audio,
            img.width,
            img.height,
            mean,
            std,
            crate::video::poster_frame_score(&img.pixels, img.width),
            crate::video::luma_detail_rgba8(&img.pixels, img.width),
            t_probe,
            t0.elapsed(),
        );
        assert!(img.is_well_formed());
        assert_eq!((img.orig_width, img.orig_height), info.display_dims());
    }

    #[test]
    fn a_preset_cancel_stops_the_walk() {
        let err = decode_video_poster(
            &fixture("black_then_color.mp4"),
            None,
            &AtomicBool::new(true),
        )
        .expect_err("cancel must abort");
        assert!(err.to_string().contains("cancelled"));
    }

    /// Diagnostic (opt-in): can the low-level `IMFSourceReader` decode a clip's
    /// AUDIO stream to PCM? The WinRT `MediaPlayer` refuses to *play* old
    /// MJPEG-in-AVI camera clips (opens, but the clock never advances → no sound),
    /// while the Source Reader plays their *video* fine. This probes whether the
    /// same permissive API can decode their audio — the deciding fact for an
    /// MF-native audio fix (Source Reader → PCM → WASAPI) vs pulling FFmpeg onto
    /// the Windows build.
    /// `PB_AUDIO_PROBE_CLIP=<path> cargo test -p blaze-decode opt_in_source_reader_audio -- --nocapture`
    #[test]
    fn opt_in_source_reader_audio() {
        use windows::core::HSTRING;
        use windows::Win32::Media::MediaFoundation::{
            IMFSourceReader, MFAudioFormat_PCM, MFCreateMediaType, MFCreateSourceReaderFromURL,
            MFMediaType_Audio, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM,
            MF_SOURCE_READER_ALL_STREAMS,
        };

        let Ok(clip) = std::env::var("PB_AUDIO_PROBE_CLIP") else {
            eprintln!("PB_AUDIO_PROBE_CLIP not set — skipping");
            return;
        };
        ensure_mf();
        unsafe {
            let reader: IMFSourceReader =
                MFCreateSourceReaderFromURL(&HSTRING::from(clip.as_str()), None)
                    .expect("open source reader");
            let audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .unwrap();
            reader.SetStreamSelection(audio, true).unwrap();

            // Ask for uncompressed PCM out (MF inserts the decoder + resampler).
            let out = MFCreateMediaType().unwrap();
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).unwrap();
            out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).unwrap();
            match reader.SetCurrentMediaType(audio, None, &out) {
                Ok(()) => eprintln!("PCM output negotiated ✓"),
                Err(e) => {
                    eprintln!(
                        "PCM negotiation FAILED: {e} — Source Reader can't decode this audio"
                    );
                    return;
                }
            }

            let mut total = 0usize;
            let mut reads = 0;
            while reads < 40 {
                let mut flags = 0u32;
                let mut ts = 0i64;
                let mut sample = None;
                reader
                    .ReadSample(
                        audio,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut ts),
                        Some(&mut sample),
                    )
                    .expect("read audio sample");
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    eprintln!("EOS after {reads} reads");
                    break;
                }
                if let Some(s) = sample {
                    let buf = s.ConvertToContiguousBuffer().unwrap();
                    let mut ptr = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&mut ptr, None, Some(&mut len)).unwrap();
                    total += len as usize;
                    buf.Unlock().unwrap();
                }
                reads += 1;
            }
            eprintln!(
                "Source Reader decoded {total} PCM bytes over {reads} reads — audio decode {}",
                if total > 0 {
                    "WORKS ✓"
                } else {
                    "produced NOTHING ✗"
                }
            );
        }
    }

    #[test]
    fn invalid_position_is_classified_and_nothing_else_is() {
        let e = windows::core::Error::from_hresult(windows::core::HRESULT(0xC00D_36E5u32 as i32));
        assert!(is_invalid_position(&map_read_err(e)));
        let other =
            windows::core::Error::from_hresult(windows::core::HRESULT(0xC00D_36B4u32 as i32));
        assert!(!is_invalid_position(&map_read_err(other)));
        assert!(!is_invalid_position(&DecodeError::Corrupt(
            "positioned reads refused".into()
        )));
    }

    /// The classification above says *what* the error is; this says what the WALK does
    /// with it — the half that had no coverage on either walk site before task #121
    /// (the driver's `FakeBackend` tests pin the policy, but the MF-specific
    /// head-vs-positioned distinction is only decidable here).
    ///
    /// The asymmetry is deliberate and is the behavior-neutrality contract of phase 2:
    /// a deep-seek reader's refusal degrades to the head best (#114 phase 4), while the
    /// identical HRESULT from the head reader stays a hard failure, exactly as the old
    /// `poster_inner` head `?` made it.
    #[test]
    fn only_a_positioned_reader_degrades_on_an_invalid_position_refusal() {
        let refusal = || {
            map_read_err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0xC00D_36E5u32 as i32,
            )))
        };
        // From a deep-seek reader: stop the walk, keep what the head found.
        assert_eq!(
            classify_burst_read(refusal(), true).unwrap(),
            ScanOutcome::Stop
        );
        // From the head reader: a genuine failure, propagated.
        let e = classify_burst_read(refusal(), false).unwrap_err();
        assert!(is_invalid_position(&e));

        // And nothing else degrades — masking real corruption behind a fallback
        // poster is worse than no poster.
        let other = || {
            map_read_err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0xC00D_36B4u32 as i32,
            )))
        };
        assert!(classify_burst_read(other(), true).is_err());
        assert!(classify_burst_read(other(), false).is_err());
    }

    /// Focused one-file probe (owner bug reports): walk at the thumb fit vs the
    /// display fit (do the picks agree?), then replay the thumb walk's choice
    /// at display fit (identity + cost — the re-visit path).
    ///   PB_PROBE_FILE='\\server\media\Movies\<file>.mkv' cargo test -p \
    ///     blaze-decode --release -- --ignored probe_one_file --nocapture
    /// The linear RGB of a half-float poster at `(x, y)`.
    fn rgb16f(img: &DecodedImage, x: u32, y: u32) -> [f32; 3] {
        let i = ((y * img.width + x) * 8) as usize;
        let f = |o: usize| {
            half::f16::from_le_bytes([img.pixels[i + o], img.pixels[i + o + 1]]).to_f32()
        };
        [f(0), f(2), f(4)]
    }

    fn hdr_card(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hdr")
            .join(name)
    }

    /// A direct replay must verify its own timestamp in P010, without
    /// first opening an RGB32 reader just to throw away its frames.
    #[test]
    fn hdr_replay_reads_once_and_keeps_the_selected_frame() {
        let cancel = AtomicBool::new(false);
        let fit = Some(FitBox {
            max_width: 1857,
            max_height: 1116,
        });
        let tile = FitBox {
            max_width: 512,
            max_height: 512,
        };
        for file in ["pq-card-4k.mp4", "hlg-card.mp4"] {
            let input = crate::VideoInput::Path(hdr_card(file));
            READER_OPENS.set(0);
            let selected =
                decode_video_poster_select(&input, fit, tile, false, false, &cancel).unwrap();
            assert_eq!(
                READER_OPENS.get(),
                1,
                "the head winner should not need a second decode"
            );
            let c = selected.choice;
            assert!(c.content_hdr);
            let start = Instant::now();
            READER_OPENS.set(0);
            let replay = decode_video_poster_replay(
                &input,
                c.origin_hns,
                c.relative_hns,
                fit,
                tile,
                true,
                &cancel,
            )
            .unwrap();
            eprintln!("{file} replay {:?}", start.elapsed());
            assert_eq!(READER_OPENS.get(), 1);
            assert!(replay.choice.content_hdr);
            let native = replay.native.unwrap();
            assert_eq!((native.width, native.height), (c.native_w, c.native_h));
            assert_eq!(replay.fit_img.unwrap().format, PixelFormat::Rgba16F);
            assert_eq!(replay.thumb_img.unwrap().format, PixelFormat::Rgba16F);
            assert!(decode_video_poster_replay(
                &input,
                0,
                3600 * 10_000_000,
                fit,
                tile,
                true,
                &cancel
            )
            .is_err());
        }
    }

    /// A scaled HDR poster keeps its colour and its scale. The frame used to be read as P010
    /// at the poster's size, and the CPU video processor returned it with an empty chroma
    /// plane: a 4K card scaled to a window came out green (mean RGB −7, 14, −1).
    #[test]
    fn a_scaled_hdr_poster_keeps_its_colour() {
        let fit = FitBox {
            max_width: 1282,
            max_height: 721,
        };
        let img = decode_video_poster(
            &hdr_card("pq-card-4k.mp4"),
            Some(fit),
            &AtomicBool::new(false),
        )
        .expect("poster");
        assert_eq!(img.format, PixelFormat::Rgba16F);
        assert_eq!((img.width, img.height), (1282, 721));
        for (k, nits) in [0.0f32, 100.0, 203.0, 400.0, 1000.0, 4000.0]
            .into_iter()
            .enumerate()
        {
            let [r, g, b] = rgb16f(&img, 1282 * (2 * k as u32 + 1) / 12, 360);
            let want = nits / 203.0;
            assert!(
                (g - want).abs() <= 0.01 + want * 0.02,
                "patch {k}: {g} for {want}"
            );
            assert!((r - g).abs() <= 0.01 + want * 0.02 && (b - g).abs() <= 0.01 + want * 0.02);
        }
    }

    /// A rotated HDR clip's poster is upright: Media Foundation's rotation is turned in code,
    /// since its CPU processor would empty the chroma. The card's brightest patch ends up at the
    /// top, where the processor puts it for the SDR picture.
    #[test]
    fn a_rotated_hdr_poster_is_upright() {
        let fit = FitBox {
            max_width: 721,
            max_height: 1282,
        };
        let img = decode_video_poster(
            &hdr_card("pq-card-4k-rot90.mp4"),
            Some(fit),
            &AtomicBool::new(false),
        )
        .expect("poster");
        assert_eq!(img.format, PixelFormat::Rgba16F);
        assert!(img.width < img.height, "{}x{}", img.width, img.height);
        let top = rgb16f(&img, img.width / 2, img.height / 12);
        let bottom = rgb16f(&img, img.width / 2, img.height * 11 / 12);
        assert!((top[1] - 4000.0 / 203.0).abs() < 0.5, "top {top:?}");
        assert!(bottom[1].abs() < 0.01, "bottom {bottom:?}");
    }

    /// `rotate_cw` turns clockwise: at 90 the left edge goes to the top, at 270 the right.
    #[test]
    fn rotate_cw_turns_clockwise() {
        // 2x1: left 1, right 2.
        let px = |v: &[f32]| {
            v.iter()
                .flat_map(|&p| [p, 0.0, 0.0, 1.0])
                .collect::<Vec<_>>()
        };
        let firsts = |v: Vec<f32>| v.chunks(4).map(|c| c[0]).collect::<Vec<_>>();
        let (r, w, h) = rotate_cw(px(&[1.0, 2.0]), 2, 1, 90);
        assert_eq!(((w, h), firsts(r)), ((1, 2), vec![1.0, 2.0]));
        let (r, w, h) = rotate_cw(px(&[1.0, 2.0]), 2, 1, 270);
        assert_eq!(((w, h), firsts(r)), ((1, 2), vec![2.0, 1.0]));
        let (r, w, h) = rotate_cw(px(&[1.0, 2.0]), 2, 1, 180);
        assert_eq!(((w, h), firsts(r)), ((2, 1), vec![2.0, 1.0]));
        let (r, _, _) = rotate_cw(px(&[1.0, 2.0]), 2, 1, 0);
        assert_eq!(firsts(r), vec![1.0, 2.0]);
    }

    #[test]
    #[ignore]
    fn probe_one_file() {
        let Some(f) = std::env::var_os("PB_PROBE_FILE") else {
            eprintln!("set PB_PROBE_FILE");
            return;
        };
        let input = crate::VideoInput::Path(f.into());
        let cancel = AtomicBool::new(false);
        let thumb = FitBox {
            max_width: 512,
            max_height: 512,
        };
        let disp = Some(FitBox {
            max_width: 2560,
            max_height: 1440,
        });
        let t0 = Instant::now();
        let a = decode_video_poster_select(&input, Some(thumb), thumb, false, false, &cancel)
            .expect("thumb-fit walk");
        eprintln!(
            "thumb-fit walk:   ts={:.2}s  ({} ms)",
            a.choice.relative_hns as f64 / 1e7,
            t0.elapsed().as_millis()
        );
        let t0 = Instant::now();
        let b = decode_video_poster_select(&input, disp, thumb, false, false, &cancel)
            .expect("display-fit walk");
        eprintln!(
            "display-fit walk: ts={:.2}s  ({} ms){}",
            b.choice.relative_hns as f64 / 1e7,
            t0.elapsed().as_millis(),
            if a.choice.relative_hns != b.choice.relative_hns {
                "  << PICK DIVERGES"
            } else {
                ""
            }
        );
        let t0 = Instant::now();
        match decode_video_poster_replay(
            &input,
            a.choice.origin_hns,
            a.choice.relative_hns,
            disp,
            thumb,
            true,
            &cancel,
        ) {
            Ok(r) => eprintln!(
                "replay:           ts={:.2}s  ({} ms) native={}",
                r.choice.relative_hns as f64 / 1e7,
                t0.elapsed().as_millis(),
                r.native.is_some()
            ),
            Err(e) => eprintln!("replay ERR: {e}  ({} ms)", t0.elapsed().as_millis()),
        }
    }

    /// The phase-2 walk-variant A/B (task #114 plan §2, "measure don't guess"):
    /// run BOTH variants over real clips, print per-file walk latency + the
    /// chosen timestamp (the shared judge should make the pick identical).
    ///
    ///   PB_POSTER_AB_DIR='\\server\media\Movies' cargo test -p blaze-decode \
    ///     --release -- --ignored ab_poster_walk --nocapture
    #[test]
    #[ignore]
    fn ab_poster_walk() {
        let Some(dir) = std::env::var_os("PB_POSTER_AB_DIR") else {
            eprintln!("set PB_POSTER_AB_DIR to the corpus directory");
            return;
        };
        let n: usize = std::env::var("PB_POSTER_AB_N")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);
        let fit = Some(FitBox {
            max_width: 2560,
            max_height: 1440,
        });
        let thumb = FitBox {
            max_width: 512,
            max_height: 512,
        };
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .expect("corpus dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    p.extension().and_then(|e| e.to_str()),
                    Some("mkv" | "mp4" | "m4v" | "avi" | "webm")
                )
            })
            .collect();
        files.sort();
        files.truncate(n);
        let cancel = AtomicBool::new(false);
        let (mut sum_fitted, mut sum_native) = (0u128, 0u128);
        let (mut compared, mut mismatches, mut failures) = (0usize, 0usize, 0usize);
        for (fi, p) in files.iter().enumerate() {
            let input = crate::VideoInput::Path(p.clone());
            let mut ts = [None::<i64>; 2];
            let mut ok = [false; 2];
            let mut row = p.file_name().unwrap().to_string_lossy().to_string();
            // Counterbalanced order (review p2/3 f6): alternate which variant
            // gets the cold cache position, per file.
            let order: [(&str, bool); 2] = if fi % 2 == 0 {
                [("fitted", false), ("native", true)]
            } else {
                [("native", true), ("fitted", false)]
            };
            for (label, native) in order {
                let t0 = Instant::now();
                let r = decode_video_poster_select(&input, fit, thumb, native, native, &cancel);
                let ms = t0.elapsed().as_millis();
                let slot = usize::from(native);
                match r {
                    Ok(sel) => {
                        ok[slot] = true;
                        ts[slot] = Some(sel.choice.relative_hns);
                        // Failures never pollute the totals.
                        if native {
                            sum_native += ms;
                        } else {
                            sum_fitted += ms;
                        }
                        row.push_str(&format!(
                            " | {label}: {ms} ms ts={:.1}s",
                            sel.choice.relative_hns as f64 / 10_000_000.0,
                        ));
                    }
                    Err(e) => {
                        failures += 1;
                        row.push_str(&format!(" | {label}: ERR {e} ({ms} ms)"));
                    }
                }
            }
            // A pick comparison is only meaningful when BOTH variants succeeded.
            if ok[0] && ok[1] {
                compared += 1;
                if ts[0] != ts[1] {
                    mismatches += 1;
                    row.push_str("  << PICK MISMATCH");
                }
            }
            eprintln!("{row}");
        }
        eprintln!(
            "TOTAL fitted={sum_fitted} ms native={sum_native} ms | {compared} compared, {mismatches} pick mismatches, {failures} failed runs"
        );
    }
}
