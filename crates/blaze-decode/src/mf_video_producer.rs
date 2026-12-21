//! The Windows **video playback producer** (task #79 phase 4): a Media Foundation
//! reader thread speaking the [`VideoProducerEvent`]/[`VideoProducerMsg`] protocol.
//!
//! Demand-driven: the only blocking point is `recv()` on the session's message
//! channel — one [`Credit`](VideoProducerMsg::Credit) buys one decoded frame, and a
//! [`Stop`](VideoProducerMsg::Stop) (or channel disconnect: the session was dropped)
//! gets through even when zero credits are outstanding, so backpressure can never
//! deafen control. The reader is configured identically to the poster/metadata
//! probes (`mf_poster`): advanced video processing (rotation + YUV→RGB), all streams
//! deselected but video, color from the native media type, fitted RGB32 output —
//! poster ≡ playback in geometry, rotation, and color by construction.
//!
//! PTS discipline: timestamps are the reader's real sample times, normalized so the
//! first decoded frame is 0 (nonzero container start offsets exist in the wild —
//! MPEG-TS starts at ~766 ms in the phase-0 spike). Reads only, RAM-only: the
//! no-trace guarantee holds on the playback path exactly as it does for stills.

use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};

use crate::mf_poster::{
    fit_dims, mf_open_msg, negotiate_rgb32, open_video_reader, retire_reader, stream_info,
};
use crate::mf_video::{ensure_mf, sample_to_rgba};
use crate::video::{
    SeekGeneration, VideoColorInfo, VideoFrame, VideoInput, VideoProducerEvent, VideoProducerMsg,
    VideoProducerOptions, VideoSessionId,
};
use crate::video_producer_loop::{Opened, VideoProducerBackend};
use crate::{FitBox, PixelFormat};

/// HDR tone-map peak in scene-linear scRGB (1.0 = 203-nit BT.2408 graphics white).
/// MF mastering / content-light metadata isn't read yet, so the P010 path uses the
/// 1000-nit default the FFmpeg planar path falls back to when a container carries
/// none (`resolve_hdr_peak`); reading `MF_MT_MAX_LUMINANCE_LEVEL` is a follow-up.
const HDR_DEFAULT_PEAK: f32 = 1000.0 / 203.0;

/// A forward seek no larger than this decodes forward from the **live** reader
/// instead of recreating it (task #4, the "short-forward-hop"). Two costs vanish:
/// the SMB container re-open (measured ~222 ms on a 1080p corpus film) and the
/// keyframe backtrack — a `+2 s` tap otherwise seeks to a keyframe up to a whole
/// GOP *behind* the target and re-decodes it (measured 536 ms vs 161 ms for the
/// hop). Capped so a hop never re-runs more than a GOP or so: past this a keyframe
/// seek is competitive, and held/coarse scrubbing (`Shift`+arrow = ±10 s) falls
/// through to the recreate/in-place path below. In 100 ns units.
const FORWARD_HOP_MAX_HNS: i64 = 5 * 10_000_000; // 5 s

/// Whether a seek to `abs_target` (container time base) should **hop** — decode
/// forward from the live reader at `reader_pos` — rather than recreate the reader
/// (task #4). True only for a forward move within [`FORWARD_HOP_MAX_HNS`] of a
/// *known* live position: backward, too-far, or unknown-position seeks recreate,
/// which always lands correctly. Pure so the decision is unit-tested without MF.
fn should_hop(reader_pos: Option<i64>, abs_target: i64) -> bool {
    // Strictly ahead: at `p` the frame there was already decoded, so a hop would land
    // on the one after it.
    reader_pos.is_some_and(|p| abs_target > p && abs_target - p <= FORWARD_HOP_MAX_HNS)
}

/// How far back each fallback positioning steps, and how many it tries. Media
/// Foundation's transport-stream source over SMB lands on a coarse grid: on a 1:50
/// Blu-ray clip, positions 1 to 20 s before the end gave end-of-stream with no frame,
/// 0.5 s before was refused, and 30 s before landed 25 s early. Stepping back finds the
/// last landing that still has frames; the run-up then decodes forward to the target.
const FALLBACK_STEP_HNS: i64 = 10 * 10_000_000;
const FALLBACK_STEPS: u32 = 6;
/// A refused position this close to the start reads forward from the start instead.
/// A one-second Blu-ray tail clip refuses every position, even zero.
const FALLBACK_FROM_START_HNS: i64 = 10 * 10_000_000;

/// The position for fallback `step` (1-based) before `target`, or `None` when there
/// is nothing earlier left to try.
fn fallback_position(target: i64, step: u32) -> Option<i64> {
    if step == 0 || step > FALLBACK_STEPS || target <= 0 {
        return None;
    }
    let previous = target.saturating_sub(FALLBACK_STEP_HNS * i64::from(step - 1));
    (previous > 0).then(|| {
        target
            .saturating_sub(FALLBACK_STEP_HNS * i64::from(step))
            .max(0)
    })
}

/// `PB_VIDEO_DIAG=1` — the Windows seek path had no instrumentation (the "measure,
/// never guess" gap task #4 called out). One line per seek: hop-vs-recreate, run-up
/// frame count, and wall time — so a slow SMB seek is a measurement, not a guess.
/// Matches the FFmpeg producer's env var.
fn video_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("PB_VIDEO_DIAG").is_ok_and(|v| v != "0"))
}

/// Run the producer to completion on the **current thread** (the app spawns a
/// dedicated thread for it — never the event loop). Returns when the stream ends,
/// the session says stop, the session is dropped, or decoding fails; every exit
/// path retires the reader off-thread (HEVC teardown blocks ~1 s). Both platform
/// producers now drive the one shared credit/seek loop
/// ([`crate::video_producer_loop::run`]) behind the [`VideoProducerBackend`] seam
/// (task #130); this wrapper opens the backend on the producer thread (MF readers
/// are `!Send`) and hands it off.
///
/// `input` is the container: a filesystem path, or an archive entry's in-RAM
/// bytes (`Arc`-shared, so the seek reopens below cost a refcount, not a copy).
pub fn run_video_producer(
    input: &VideoInput,
    fit: Option<FitBox>,
    session_id: VideoSessionId,
    generation: SeekGeneration,
    events: Sender<VideoProducerEvent>,
    msgs: Receiver<VideoProducerMsg>,
    options: VideoProducerOptions,
) {
    ensure_mf();
    match MfBackend::open(input, fit, options) {
        Ok((backend, opened)) => {
            crate::video_producer_loop::run(backend, opened, session_id, generation, events, msgs)
        }
        Err(error) => {
            let _ = events.send(VideoProducerEvent::Failed { session_id, error });
        }
    }
}

/// The Windows Media Foundation backend on the shared credit/seek loop (task #130).
/// One live reader (`active`) — recreated on a keyframe seek, retired off-thread at
/// EOS and on teardown — plus the negotiated output kind/geometry/color and the DXGI
/// manager for the hardware planar path. "Parked after EOS" is `active == None`:
/// there is no `parked` flag because the live reader *is* the liveness (the MF
/// producer retires the reader at EOS, where the FFmpeg backend only sets a bool).
struct MfBackend {
    /// The container, owned so a seek can reopen over the same shared bytes.
    input: VideoInput,
    /// The live reader, or `None` when parked after EOS (a seek recreates it).
    active: Option<IMFSourceReader>,
    /// The negotiated output; a mid-stream media-type change can move its stride,
    /// so the read functions take `&mut` to it.
    kind: OutKind,
    w: u32,
    h: u32,
    format: PixelFormat,
    color: VideoColorInfo,
    /// The DXGI device manager for a hardware planar session (`None` = software).
    manager: Option<windows::Win32::Media::MediaFoundation::IMFDXGIDeviceManager>,
    /// First-published-frame ts (container units) — the session-relative zero.
    origin: Option<i64>,
    /// The live reader's position (abs ts of its last read frame), driving the
    /// short-forward-hop; `None` whenever there is no live reader.
    reader_pos: Option<i64>,
    /// An HDR stream's colour for a hardware reader's output type, so a seek's fresh
    /// reader gets the same as the first ([`crate::mf_hw::HdrTags`]). Only under
    /// `PB_MF_HDR_PROCESSOR`; HDR otherwise never meets a video processor.
    tags: Option<crate::mf_hw::HdrTags>,
    /// Degrees to turn each planar HDR frame clockwise as it is published: HDR is read
    /// unrotated at its native size ([`turn_planar`]). `w`/`h` stay the reader's size.
    turn: u32,
    /// A planar session's first frame (timestamp, pixels), decoded during
    /// [`open`](MfBackend::open) to prove the path works, and served by the first read.
    primed: Option<(i64, Vec<u8>)>,
    /// A keyframe seek's target and the fallback steps tried, until its first frame.
    /// End of stream before any frame means Media Foundation positioned past the
    /// frames it can deliver ([`fallback_position`]).
    fresh_seek: Option<(i64, u32)>,
}

impl MfBackend {
    /// A keyframe seek reached end of stream before its first frame: open a reader at
    /// the next fallback position, so the run-up can decode forward to the target.
    /// False once the steps run out, or the seek has already delivered a frame.
    fn reposition_earlier(&mut self) -> bool {
        while let Some((target, step)) = self.fresh_seek.take() {
            let Some(earlier) = fallback_position(target, step + 1) else {
                return false;
            };
            self.fresh_seek = Some((target, step + 1));
            let reopened = unsafe {
                reopen_at(
                    &self.input,
                    (self.w, self.h),
                    earlier,
                    self.manager.as_ref(),
                    self.kind,
                    self.tags,
                )
            };
            if video_diag() {
                eprintln!(
                    "[blaze-video] seek to {:.1}s found no frame; retrying from {:.1}s",
                    target as f64 / 1e7,
                    earlier as f64 / 1e7
                );
            }
            if let Ok((reader, k)) = reopened {
                self.kind = k;
                self.active = Some(reader);
                return true;
            }
        }
        false
    }

    /// Open + negotiate on the **producer thread** (MF readers are `!Send`). Returns
    /// the backend and the [`Opened`] facts the shared loop publishes; every error
    /// path retires any reader it opened before returning.
    fn open(
        input: &VideoInput,
        fit: Option<FitBox>,
        options: VideoProducerOptions,
    ) -> Result<(MfBackend, Opened), String> {
        Self::open_with(input, fit, options, crate::mf_hw::hw_override())
    }

    /// [`open`](Self::open) with the hardware choice given: `Some` forces it either way
    /// (tests, which can't share the `PB_VIDEO_FORCE_HW` variable), `None` is the policy.
    fn open_with(
        input: &VideoInput,
        fit: Option<FitBox>,
        options: VideoProducerOptions,
        force_hw: Option<bool>,
    ) -> Result<(MfBackend, Opened), String> {
        let reader = match unsafe { open_video_reader(input) } {
            Ok(r) => r,
            Err(e) => return Err(e.to_string()),
        };
        let info = match unsafe { stream_info(&reader) }
            .and_then(|i| crate::mf_poster::mf_hidden_codec(i.codec).map(|()| i))
        {
            Ok(i) => i,
            Err(e) => {
                retire_reader(reader);
                return Err(e.to_string());
            }
        };
        let (disp_w, disp_h) = info.display_dims();
        let fitted = fit.map(|f| fit_dims(disp_w, disp_h, f));

        // Pick the output format from the source colorimetry and the decode-load
        // policy (79.10 + Track B):
        //   HDR (PQ/HLG) + a 10-bit-capable renderer → P010 — hardware when the clip is
        //     heavy enough for NVDEC, else software (the video processor emits P010
        //     without a D3D device). The shader applies the EOTF, so HDR survives
        //     instead of being SDR-clamped.
        //   heavy SDR → NV12 via NVDEC (unchanged).
        //   everything else (light SDR, or HDR with no 10-bit renderer / planar off) →
        //     software RGB32, byte-for-byte unchanged (MF SDR-clamps HDR here).
        // `PB_VIDEO_FORCE_HW` overrides the decode-load policy; `PB_VIDEO_NO_PLANAR`
        // (via `options.planar`) forces HDR back to the RGB32 path.
        let nc = unsafe { crate::mf_hw::native_color(&reader, info.height) };
        let is_hdr = matches!(
            nc.transfer,
            crate::VideoTransfer::Pq | crate::VideoTransfer::Hlg
        );
        // An 8-bit HDR stream (HEVC Main) decodes as NV12: it is the decoder's own
        // output, still PQ/HLG-encoded. Converting it to P010 empties the chroma.
        let hdr_nv12 = is_hdr && nc.eight_bit && options.planar;
        let use_p010 = is_hdr && !nc.eight_bit && options.planar && options.supports_p010;
        let planar_hdr = use_p010 || hdr_nv12;
        let planar_kind = if use_p010 {
            OutKind::P010
        } else {
            OutKind::Nv12
        };
        let rotated = info.rotation % 360 != 0;
        // Always name the output size. Without one the reader may hand over the
        // decoder's own surface: the GPU AV1 decoder returns 10-bit P010 padded to
        // 1088 rows whatever was asked for, and nothing rotates the picture.
        let target = fitted.unwrap_or((disp_w, disp_h));
        // HDR never meets a video processor (#218). The CPU one empties the chroma
        // (green), and AMD's GPU one rolls off highlights when it scales or rotates
        // (the 4K card's 636/723/855 came back 593/599/599), whatever colour the output
        // type names. So planar HDR is read unrotated at its native size, the renderer
        // scales it, and `turn_planar` rotates it as it is published.
        // `PB_MF_HDR_PROCESSOR=1` restores the processor path, colour named on its
        // output type (`HdrTags`), for A/B.
        let processor_hdr = std::env::var_os("PB_MF_HDR_PROCESSOR").is_some();
        let native = (info.width, info.height);
        let tags = if planar_hdr && processor_hdr && (rotated || target != native) {
            nc.hdr_tags()
        } else {
            None
        };
        let hw_size = if planar_hdr && !processor_hdr {
            native
        } else {
            target
        };
        let want_hw = options.planar
            && force_hw.unwrap_or_else(|| {
                crate::mf_hw::pixel_rate_wants_hw(info.width, info.height, info.fps)
                    || (planar_hdr && rotated && processor_hdr)
            });

        // NV12/P010 subsample chroma 2×2 — odd output dims fall back to software.
        let even = |w: u32, h: u32| w > 0 && h > 0 && w.is_multiple_of(2) && h.is_multiple_of(2);
        let refused = |path: &str, e: &str| {
            if video_diag() {
                eprintln!("[blaze-video] {path} failed its first frame ({e}); falling back");
            }
        };

        // Each planar attempt decodes its first frame before it is chosen ([`prove`]),
        // and that frame is served by the first read. The probe reader stays unread
        // until software planar or RGB32 takes it.
        let mut probe = Some(reader);
        let mut manager = None;
        let mut primed = None;
        let mut chosen: Option<(IMFSourceReader, OutKind, u32, u32)> = None;
        if want_hw {
            if let Some(mgr) = unsafe { crate::mf_hw::dxgi_manager() } {
                // A 10-bit SDR stream may come back as the GPU decoder's own P010 surface
                // whatever was asked for (AV1 at 4K, where no processor is needed to crop),
                // so SDR that can't have NV12 asks for P010 before leaving the GPU.
                let mut kinds = vec![planar_kind];
                if !is_hdr && options.supports_p010 {
                    kinds.push(OutKind::P010);
                }
                for kind in kinds {
                    let open = if matches!(kind, OutKind::P010) {
                        crate::mf_hw::open_p010_reader
                    } else {
                        crate::mf_hw::open_nv12_reader
                    };
                    let Ok((r, w, h)) = (unsafe { open(input, &mgr, Some(hw_size), tags) }) else {
                        continue;
                    };
                    let proved = if even(w, h) {
                        unsafe { prove(&r, w, h, kind, true) }
                    } else {
                        Err(format!("odd output size {w}x{h}"))
                    };
                    match proved {
                        Ok(frame) => {
                            primed = Some(frame);
                            chosen = Some((r, kind, w, h));
                            break;
                        }
                        Err(e) => {
                            refused("hardware decode", &e);
                            retire_reader(r);
                        }
                    }
                }
                if chosen.is_some() {
                    manager = Some(mgr);
                }
            }
        }
        if chosen.is_none() && planar_hdr {
            let reader = probe.take().expect("the probe reader is still unread");
            let negotiate = if use_p010 {
                crate::mf_hw::negotiate_p010
            } else {
                crate::mf_hw::negotiate_nv12
            };
            // The native size needs no processor. Under `PB_MF_HDR_PROCESSOR` a rotated
            // stream has one, and `prove` catches a CPU processor that empties the chroma.
            let size = if rotated && processor_hdr {
                target
            } else {
                native
            };
            match unsafe { negotiate(&reader, Some(size)) } {
                Ok((w, h)) if even(w, h) => {
                    match unsafe { prove(&reader, w, h, planar_kind, false) } {
                        Ok(frame) => {
                            primed = Some(frame);
                            chosen = Some((reader, planar_kind, w, h));
                        }
                        Err(e) => {
                            refused("software HDR decode", &e);
                            retire_reader(reader);
                        }
                    }
                }
                // Not negotiated: the reader is untouched, so RGB32 can still use it.
                _ => probe = Some(reader),
            }
        }

        let (active_reader, kind, w, h) = match chosen {
            Some(chosen) => {
                if let Some(r) = probe.take() {
                    retire_reader(r);
                }
                chosen
            }
            None => {
                // Software RGB32 (MF SDR-clamps HDR here), on the probe reader unless a
                // planar attempt read from it.
                let reader = match probe.take() {
                    Some(r) => r,
                    None => unsafe { open_video_reader(input) }.map_err(|e| e.to_string())?,
                };
                let negotiated = unsafe {
                    match fitted {
                        Some(dims) => negotiate_rgb32(&reader, Some(dims))
                            .or_else(|_| negotiate_rgb32(&reader, None)),
                        None => negotiate_rgb32(&reader, None),
                    }
                };
                match negotiated {
                    Ok((w, h, stride)) => (reader, OutKind::Rgb32 { stride }, w, h),
                    Err(e) => {
                        retire_reader(reader);
                        return Err(crate::mf_poster::mf_codec_msg(e, info.codec));
                    }
                }
            }
        };
        if w == 0 || h == 0 {
            retire_reader(active_reader);
            return Err("video has no frames".into());
        }
        let mut kind = kind;
        // The first frame fixes the session's zero, so read it now even for RGB32 (a
        // planar session already has it). Left to the first publish, a seek that beat
        // it anchored zero to Media Foundation's own clock instead, which on a
        // transport stream starts at the first PCR: 0.94 s before the first frame on
        // a Blu-ray clip, so picture, audio and subtitles disagreed by that much.
        // Normal playback serves this frame first, so it costs nothing there.
        if primed.is_none() {
            primed = unsafe {
                first_frame(&active_reader, w, h, &mut kind)
                    .and_then(|(ts, sample)| Ok((ts, convert_sample(&sample, w, h, kind)?)))
                    .ok()
            };
        }
        let format = kind.format();
        // The single-application contract, per output kind.
        // P010: pixels arrive raw (PQ/HLG-encoded BT.2020 10-bit YUV) — the renderer
        // applies matrix + range + EOTF + primaries in-shader exactly once (mirrors
        // the FFmpeg planar path's `video_color_info_planar`). An 8-bit HDR stream's
        // NV12 is just as raw, so it gets the same treatment.
        let raw_hdr = || VideoColorInfo {
            dovi: None,
            transform: crate::ColorTransform::from_cicp(nc.primaries, 8, 0, true),
            cicp: None,
            full_range: nc.full_range,
            yuv_matrix: nc.yuv_matrix,
            transfer: nc.transfer,
            peak: HDR_DEFAULT_PEAK,
        };
        let color = match kind {
            OutKind::P010 if is_hdr => raw_hdr(),
            OutKind::Nv12 if hdr_nv12 => raw_hdr(),
            // NV12 (or a 10-bit SDR stream's P010): raw YUV, the renderer applies matrix +
            // range once (SDR).
            OutKind::Nv12 | OutKind::P010 => VideoColorInfo {
                dovi: None,
                transform: info.color,
                cicp: None,
                full_range: nc.full_range,
                yuv_matrix: nc.yuv_matrix,
                transfer: crate::VideoTransfer::SrgbLike,
                peak: 1.0,
            },
            // RGB32: MF already applied matrix + range (fields inert); SDR-clamped.
            OutKind::Rgb32 { .. } => VideoColorInfo {
                dovi: None,
                transform: info.color,
                cicp: None,
                full_range: true,
                yuv_matrix: nc.yuv_matrix,
                transfer: crate::VideoTransfer::SrgbLike,
                peak: 1.0,
            },
        };
        // A planar HDR reader at the native size has not rotated anything.
        let turn =
            if planar_hdr && !processor_hdr && rotated && !matches!(kind, OutKind::Rgb32 { .. }) {
                info.rotation % 360
            } else {
                0
            };
        let (shown_w, shown_h) = turned_dims(w, h, turn);
        if video_diag() {
            eprintln!(
                "[blaze-video] mf open {}x{} -> {w}x{h} {kind:?} turn={turn} hdr={planar_hdr} gpu={} processor_hdr={processor_hdr}",
                info.width,
                info.height,
                manager.is_some(),
            );
        }
        let opened = Opened {
            duration: info.duration,
            width: shown_w,
            height: shown_h,
            has_audio: info.has_audio,
            frame_bytes: format.frame_bytes(shown_w, shown_h) as u64,
        };
        let backend = MfBackend {
            input: input.clone(),
            active: Some(active_reader),
            kind,
            w,
            h,
            format,
            color,
            manager,
            origin: primed.as_ref().map(|&(ts, _)| ts),
            reader_pos: primed.as_ref().map(|&(ts, _)| ts),
            tags,
            turn,
            primed,
            fresh_seek: None,
        };
        Ok((backend, opened))
    }
}

/// The Windows Media Foundation backend on the shared credit/seek loop (task #130).
/// The old free functions (`read_one`/`read_raw`/`reopen_at`/`convert_sample`) and
/// the loop-locals (`active`/`kind`/`reader_pos`/`origin`) become the ~9-operation
/// seam; the credit/generation/seek machinery lives once in
/// [`crate::video_producer_loop`]. The MF warts the loop used to see — the `Gap`
/// tick and the `&mut kind` stride threading — are absorbed **inside** the backend
/// here, so the trait only ever surfaces Frame/EOS (plan §5.2/§5.3).
impl VideoProducerBackend for MfBackend {
    /// An owned MF sample — the run-up discards most without the readback/swizzle
    /// [`convert`](Self::convert) pays.
    type Raw = IMFSample;

    fn read_frame(&mut self) -> Result<Option<(i64, Vec<u8>)>, String> {
        if let Some(frame) = self.primed.take() {
            return Ok(Some(frame));
        }
        // Gap ticks are retried internally now (the old loop re-looped on them); the
        // shared loop guards `is_parked`, so `active` is Some on entry.
        loop {
            let reader = match self.active.as_ref() {
                Some(r) => r,
                None => return Ok(None), // defensive: a parked read is EOS
            };
            match unsafe { read_one(reader, self.w, self.h, &mut self.kind) }? {
                Read1::Frame { ts, pixels } => {
                    self.reader_pos = Some(ts); // the live reader advanced (hop reference)
                    self.fresh_seek = None;
                    return Ok(Some((ts, pixels)));
                }
                Read1::Gap => continue,
                Read1::Eos => {
                    // Park (don't exit): retire the spent reader off-thread; a later
                    // SeekTo recreates it. `is_parked` is now true (`active` is None).
                    if let Some(r) = self.active.take() {
                        retire_reader(r);
                    }
                    self.reader_pos = None;
                    return Ok(None);
                }
            }
        }
    }

    fn decode_raw(&mut self) -> Result<Option<(i64, IMFSample)>, String> {
        // The run-up: the shared loop only calls this with a live reader (a forward
        // hop needs `active`, a keyframe seek just set it), so `expect` holds.
        loop {
            let reader = self
                .active
                .as_ref()
                .expect("a live reader during the run-up");
            match unsafe { read_raw(reader, self.w, self.h, &mut self.kind) }? {
                Read1Raw::Frame { ts, sample } => {
                    // Track position even for discarded run-up frames, so a supersede
                    // mid-run-up leaves `reader_pos` truthful for the next hop.
                    self.reader_pos = Some(ts);
                    self.fresh_seek = None;
                    return Ok(Some((ts, sample)));
                }
                Read1Raw::Gap => continue,
                Read1Raw::Eos => {
                    // Sought at/near the end: the reader is spent; park.
                    if let Some(r) = self.active.take() {
                        retire_reader(r);
                    }
                    self.reader_pos = None;
                    if self.reposition_earlier() {
                        continue;
                    }
                    return Ok(None);
                }
            }
        }
    }

    fn convert(&mut self, raw: IMFSample) -> Result<Vec<u8>, String> {
        unsafe { convert_sample(&raw, self.w, self.h, self.kind) }
    }

    fn target_units(&self, target: Duration) -> i64 {
        self.origin
            .unwrap_or(0)
            .saturating_add((target.as_nanos() / 100) as i64)
    }

    fn can_decode_forward(&self, target_units: i64) -> bool {
        // A small forward move from a KNOWN live position hops; everything else
        // (backward, too far, no live reader, parked at EOS) recreates.
        self.active.is_some() && should_hop(self.reader_pos, target_units)
    }

    fn seek(&mut self, target_units: i64) -> Result<(), String> {
        // Recreate: retire the old reader (repositioning a warm HEVC reader blocks
        // ~1 s; a fresh one positions before its first read in ~0 ms — spike E), open
        // at the target in the SAME output kind.
        self.primed = None;
        if let Some(r) = self.active.take() {
            retire_reader(r);
        }
        let (reader, k) = unsafe {
            reopen_at(
                &self.input,
                (self.w, self.h),
                target_units,
                self.manager.as_ref(),
                self.kind,
                self.tags,
            )
        }?;
        self.kind = k;
        self.active = Some(reader);
        // The fresh reader sits on a keyframe ≤ target; its exact ts isn't known until
        // the first read, so a subsequent hop must not trust a stale position.
        self.reader_pos = None;
        self.fresh_seek = Some((target_units, 0));
        Ok(())
    }

    fn invalidate_primed(&mut self) {
        // A planar session's proving frame. The reader is already past it, and
        // `reader_pos` says so, so a forward hop stays correct without it.
        self.primed = None;
    }

    fn is_parked(&self) -> bool {
        self.active.is_none()
    }

    fn anchor_origin_seek(&mut self, target_units: i64, target: Duration) {
        self.origin
            .get_or_insert(target_units - (target.as_nanos() / 100) as i64);
    }

    fn anchor_origin_seq(&mut self, ts: i64) {
        self.origin.get_or_insert(ts);
    }

    fn make_frame(
        &mut self,
        session_id: VideoSessionId,
        gen: SeekGeneration,
        ts: i64,
        pixels: Vec<u8>,
    ) -> VideoFrame {
        let origin = self.origin.unwrap_or(0);
        let pts_hns = (ts - origin).max(0) as u64;
        let (width, height) = turned_dims(self.w, self.h, self.turn);
        let pixels = if self.turn == 0 {
            pixels
        } else {
            let sample = if matches!(self.kind, OutKind::P010) {
                2
            } else {
                1
            };
            turn_planar(&pixels, self.w, self.h, sample, self.turn)
        };
        VideoFrame {
            session_id,
            seek_generation: gen,
            pts: Duration::from_nanos(pts_hns * 100),
            width,
            height,
            format: self.format,
            pixels,
            color: self.color.clone(),
        }
    }

    fn seek_diag(
        &self,
        forward: bool,
        runup: u32,
        _demux: Duration,
        total: Duration,
        target: Duration,
    ) {
        if video_diag() {
            eprintln!(
                "[blaze-video] seek {} to {:.1}s: {} run-up frames in {:?}",
                if forward { "HOP" } else { "recreate" },
                target.as_secs_f64(),
                runup,
                total,
            );
        }
    }
}

impl Drop for MfBackend {
    /// Mandatory teardown: the final live reader retires off-thread (HEVC teardown
    /// blocks ~1 s). In `Drop` (not a `close(self)` the loop must remember to call)
    /// so no early return / superseded landing / error path can skip it — this is
    /// where the old loop's tail retire lived (task #130, plan §4).
    fn drop(&mut self) {
        if let Some(r) = self.active.take() {
            retire_reader(r);
        }
    }
}

/// Which decoded output this producer negotiated (task 79.10) — fixed for the
/// session; a seek recreates the reader in the same kind.
#[derive(Clone, Copy, Debug)]
enum OutKind {
    /// Software decode, RGB32 output, BGRX→RGBA swizzle (the shipping path).
    Rgb32 { stride: i32 },
    /// NV12 planes via `Lock2DSize` — SDR, hardware decode (DXGI manager).
    Nv12,
    /// P010 (10-bit) planes via `Lock2DSize` — HDR (PQ/HLG). Hardware when the clip
    /// is heavy, else software (the video processor emits P010 with no D3D device).
    P010,
}

impl OutKind {
    fn format(self) -> PixelFormat {
        match self {
            OutKind::Rgb32 { .. } => PixelFormat::Rgba8,
            OutKind::Nv12 => PixelFormat::Nv12,
            OutKind::P010 => PixelFormat::P010,
        }
    }
}

/// One `ReadSample` step, handling gap ticks, mid-stream stride requery, and the
/// size-change failure. `Frame`'s `ts` is the reader's raw (container) timestamp;
/// `pixels` is packed per `OutKind` (RGBA8, or Y+UV planes).
enum Read1 {
    Frame { ts: i64, pixels: Vec<u8> },
    Eos,
    Gap,
}

/// The **un-converted** result of one `ReadSample` — the raw MF sample plus its
/// timestamp, with the readback/swizzle deliberately *not* done yet. The seek
/// run-up decodes forward through these and drops the discarded ones without ever
/// touching their pixels: on the software path that skips the ~12 ms/frame BGRX→
/// RGBA swizzle, on the hw path the ~5 ms/frame `Lock2DSize` readback — the whole
/// recreate-seek stall (measured 347 ms → the landing frame alone at 4K60; the
/// FFmpeg producer's convert-skip, mirrored here for task #4). Only the landing
/// frame is converted via [`convert_sample`].
enum Read1Raw {
    Frame { ts: i64, sample: IMFSample },
    Eos,
    Gap,
}

/// `ReadSample` + the gap/EOS/size-change handling, returning the raw sample
/// unconverted (see [`Read1Raw`]). Updates `kind`'s stride on a mid-stream
/// media-type change so a later [`convert_sample`] uses the right pitch.
unsafe fn read_raw(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
    w: u32,
    h: u32,
    kind: &mut OutKind,
) -> Result<Read1Raw, String> {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut flags = 0u32;
    let mut ts = 0i64;
    let mut sample: Option<IMFSample> = None;
    reader
        .ReadSample(
            video,
            0,
            None,
            Some(&mut flags),
            Some(&mut ts),
            Some(&mut sample),
        )
        .map_err(mf_open_msg)?;
    if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
        return Ok(Read1Raw::Eos);
    }
    // A mid-stream media-type change can move the stride (the size is fixed by
    // our negotiated output type); re-query it. NV12 reads its pitch per sample
    // (`Lock2DSize`), so only the size check applies there.
    if flags != 0 {
        if let Ok((nw, nh, ns)) = negotiate_current(reader) {
            if (nw, nh) != (w, h) {
                return Err("video changed size mid-stream".into());
            }
            if let OutKind::Rgb32 { stride } = kind {
                *stride = ns;
            }
        }
    }
    let Some(sample) = sample else {
        return Ok(Read1Raw::Gap);
    };
    Ok(Read1Raw::Frame { ts, sample })
}

/// Pack one raw sample into `pixels` per `OutKind` (RGBA8 swizzle, or the NV12
/// `Lock2DSize` plane readback) — the per-frame cost the run-up avoids for every
/// frame it discards.
/// A `w`×`h` frame's size once turned `degrees` clockwise.
fn turned_dims(w: u32, h: u32, degrees: u32) -> (u32, u32) {
    if degrees == 90 || degrees == 270 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Turn a 4:2:0 planar frame (the Y plane, then interleaved UV) `degrees` clockwise,
/// as `mf_poster::rotate_cw` turns an HDR poster and Media Foundation's processor
/// applies `MF_MT_VIDEO_ROTATION`. `sample` is 2 bytes for P010, 1 for NV12. Chroma
/// pairs move whole, so U and V stay together. Only rotated HDR pays this (#218).
fn turn_planar(px: &[u8], w: u32, h: u32, sample: usize, degrees: u32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let luma = w * h * sample;
    let mut out = vec![0u8; px.len()];
    turn_plane(&px[..luma], w, h, sample, degrees, &mut out[..luma]);
    turn_plane(
        &px[luma..],
        w / 2,
        h / 2,
        sample * 2,
        degrees,
        &mut out[luma..],
    );
    out
}

/// One plane of [`turn_planar`]: `e`-byte elements, `w`×`h` of them.
fn turn_plane(src: &[u8], w: usize, h: usize, e: usize, degrees: u32, dst: &mut [u8]) {
    match e {
        1 => turn_elems::<1>(src, w, h, degrees, dst),
        2 => turn_elems::<2>(src, w, h, degrees, dst),
        4 => turn_elems::<4>(src, w, h, degrees, dst),
        _ => unreachable!("4:2:0 planes have 1, 2 or 4-byte elements"),
    }
}

/// [`turn_plane`] for `E`-byte elements, in 64×64 tiles, on up to four threads.
/// Walking a whole source column per output row missed the cache on every read; tiled
/// on one thread a 4K P010 frame still took about 12 ms in release, most of a 60 fps
/// frame, so bands of output rows run in parallel.
fn turn_elems<const E: usize>(src: &[u8], w: usize, h: usize, degrees: u32, dst: &mut [u8]) {
    const TILE: usize = 64;
    const THREADS: usize = 4;
    let (ow, oh) = if degrees == 180 { (w, h) } else { (h, w) };
    if ow == 0 || oh == 0 {
        return;
    }
    let band = oh.div_ceil(THREADS).div_ceil(TILE) * TILE;
    let turn_band = |first: usize, out: &mut [u8]| {
        let rows = out.len() / (ow * E);
        for ty in (0..rows).step_by(TILE) {
            for tx in (0..ow).step_by(TILE) {
                for r in ty..(ty + TILE).min(rows) {
                    let dy = first + r;
                    let row = &mut out[r * ow * E..(r + 1) * ow * E];
                    for dx in tx..(tx + TILE).min(ow) {
                        let (x, y) = match degrees {
                            90 => (dy, h - 1 - dx),
                            180 => (w - 1 - dx, h - 1 - dy),
                            _ => (w - 1 - dy, dx),
                        };
                        let s = (y * w + x) * E;
                        let v: [u8; E] = src[s..s + E].try_into().expect("E bytes");
                        row[dx * E..dx * E + E].copy_from_slice(&v);
                    }
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for (i, out) in dst[..ow * oh * E].chunks_mut(band * ow * E).enumerate() {
            let turn_band = &turn_band;
            scope.spawn(move || turn_band(i * band, out));
        }
    });
}

unsafe fn convert_sample(
    sample: &IMFSample,
    w: u32,
    h: u32,
    kind: OutKind,
) -> Result<Vec<u8>, String> {
    match kind {
        OutKind::Rgb32 { stride } => {
            sample_to_rgba(sample, w, h, stride).map_err(|e| format!("Media Foundation: {e}"))
        }
        OutKind::Nv12 => {
            crate::mf_hw::sample_to_nv12(sample, w, h).map_err(|e| format!("Media Foundation: {e}"))
        }
        OutKind::P010 => {
            crate::mf_hw::sample_to_p010(sample, w, h).map_err(|e| format!("Media Foundation: {e}"))
        }
    }
}

unsafe fn read_one(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
    w: u32,
    h: u32,
    kind: &mut OutKind,
) -> Result<Read1, String> {
    match read_raw(reader, w, h, kind)? {
        Read1Raw::Eos => Ok(Read1::Eos),
        Read1Raw::Gap => Ok(Read1::Gap),
        Read1Raw::Frame { ts, sample } => {
            let pixels = convert_sample(&sample, w, h, *kind)?;
            Ok(Read1::Frame { ts, pixels })
        }
    }
}

/// The first decoded sample of a fresh reader, unconverted. Gap ticks are skipped (a few
/// at most); end of stream is an error, because the caller is proving the decoder works.
unsafe fn first_frame(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
    w: u32,
    h: u32,
    kind: &mut OutKind,
) -> Result<(i64, IMFSample), String> {
    for _ in 0..64 {
        match read_raw(reader, w, h, kind)? {
            Read1Raw::Frame { ts, sample } => return Ok((ts, sample)),
            Read1Raw::Eos => return Err("no frames".into()),
            Read1Raw::Gap => {}
        }
    }
    Err("no frame after 64 stream ticks".into())
}

/// Decode a fresh planar reader's first frame and check it before committing to the
/// reader; the first read then serves it. A hardware decoder can open and still
/// refuse the stream at its first frame (NVDEC fails HEVC under 144 rows with
/// E_OUTOFMEMORY), or hand back a surface in a format other than the one negotiated,
/// and Media Foundation's CPU video processor returns P010 and NV12 with an all-zero
/// chroma plane (green) when it scales. Real video never has an empty chroma plane.
unsafe fn prove(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
    w: u32,
    h: u32,
    kind: OutKind,
    hardware: bool,
) -> Result<(i64, Vec<u8>), String> {
    let mut k = kind;
    let (ts, sample) = first_frame(reader, w, h, &mut k)?;
    if hardware {
        crate::mf_hw::check_surface_format(&sample, matches!(kind, OutKind::P010))?;
    }
    let pixels = convert_sample(&sample, w, h, k)?;
    let luma = w as usize * h as usize * if matches!(kind, OutKind::P010) { 2 } else { 1 };
    if pixels
        .get(luma..)
        .is_some_and(|c| c.iter().all(|&b| b == 0))
    {
        return Err("the video processor returned no colour".into());
    }
    Ok((ts, pixels))
}

/// Fresh reader for a seek landing: open + negotiate the SAME output kind and
/// geometry the session fixed at start, then position **before the first read**
/// (~0 ms; spike E). `kind` picks the format (a P010 seek reopens P010, etc.);
/// `manager` (present only for a hardware session) picks hardware vs software for
/// the planar formats. An in-RAM input reopens over the same shared bytes (a fresh
/// stream instance — no re-read, no copy).
unsafe fn reopen_at(
    input: &VideoInput,
    dims: (u32, u32),
    position_hns: i64,
    manager: Option<&windows::Win32::Media::MediaFoundation::IMFDXGIDeviceManager>,
    kind: OutKind,
    tags: Option<crate::mf_hw::HdrTags>,
) -> Result<
    (
        windows::Win32::Media::MediaFoundation::IMFSourceReader,
        OutKind,
    ),
    String,
> {
    let size_changed = || "video output size changed across a seek".to_string();
    let (reader, new_kind) = match kind {
        OutKind::Nv12 => {
            let mgr = manager.ok_or_else(|| "NV12 seek without a device manager".to_string())?;
            let (reader, nw, nh) = crate::mf_hw::open_nv12_reader(input, mgr, Some(dims), tags)
                .map_err(mf_open_msg)?;
            if (nw, nh) != dims {
                retire_reader(reader);
                return Err(size_changed());
            }
            (reader, OutKind::Nv12)
        }
        OutKind::P010 => {
            // Hardware P010 reuses the manager; a software P010 session (a light HDR
            // clip) reopens a plain reader and negotiates P010 on it.
            let (reader, nw, nh) = match manager {
                Some(mgr) => crate::mf_hw::open_p010_reader(input, mgr, Some(dims), tags)
                    .map_err(mf_open_msg)?,
                None => {
                    let reader = open_video_reader(input).map_err(|e| e.to_string())?;
                    let (nw, nh) = crate::mf_hw::negotiate_p010(&reader, Some(dims))
                        .or_else(|_| crate::mf_hw::negotiate_p010(&reader, None))
                        .map_err(mf_open_msg)?;
                    (reader, nw, nh)
                }
            };
            if (nw, nh) != dims {
                retire_reader(reader);
                return Err(size_changed());
            }
            (reader, OutKind::P010)
        }
        OutKind::Rgb32 { .. } => {
            let reader = open_video_reader(input).map_err(|e| e.to_string())?;
            let (nw, nh, stride) = negotiate_rgb32(&reader, Some(dims))
                .or_else(|_| negotiate_rgb32(&reader, None))
                .map_err(mf_open_msg)?;
            if (nw, nh) != dims {
                retire_reader(reader);
                return Err(size_changed());
            }
            (reader, OutKind::Rgb32 { stride })
        }
    };
    let pos = crate::mf_poster::propvariant_i8(position_hns.max(0));
    let Err(mut error) = reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos) else {
        return Ok((reader, new_kind));
    };
    // A refused position. The fresh reader still sits at its start, so near the start
    // the run-up can decode forward from there: a one-second Blu-ray tail clip refuses
    // every position, even zero. Elsewhere, step back as for end of stream (the last
    // half second of a long clip is refused too).
    let mut step = 0;
    while is_invalid_position(&error) {
        if position_hns <= FALLBACK_FROM_START_HNS {
            if video_diag() {
                eprintln!(
                    "[blaze-video] seek to {:.1}s refused; decoding forward from the start",
                    position_hns as f64 / 1e7
                );
            }
            return Ok((reader, new_kind));
        }
        step += 1;
        let Some(earlier) = fallback_position(position_hns, step) else {
            break;
        };
        if video_diag() {
            eprintln!(
                "[blaze-video] seek to {:.1}s refused; retrying from {:.1}s",
                position_hns as f64 / 1e7,
                earlier as f64 / 1e7
            );
        }
        let pos = crate::mf_poster::propvariant_i8(earlier);
        match reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos) {
            Ok(()) => return Ok((reader, new_kind)),
            Err(e) => error = e,
        }
    }
    retire_reader(reader);
    Err(mf_open_msg(error))
}

/// `MF_E_INVALID_POSITION`: Media Foundation refused the position itself.
fn is_invalid_position(e: &windows::core::Error) -> bool {
    e.code().0 as u32 == 0xC00D_36E5
}

/// Re-read the negotiated output geometry/stride after a media-type-change tick.
unsafe fn negotiate_current(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
) -> windows::core::Result<(u32, u32, i32)> {
    use windows::Win32::Media::MediaFoundation::{MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE};
    let cur = reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)?;
    let packed = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (w, h) = ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32);
    let stride = cur
        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
        .map(|s| s as i32)
        .unwrap_or((w * 4) as i32);
    Ok((w, h, stride))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    const SID: VideoSessionId = VideoSessionId(42);
    const GEN: SeekGeneration = SeekGeneration::FIRST;

    #[test]
    fn only_an_invalid_position_falls_back() {
        let code = |c: u32| windows::core::Error::from_hresult(windows::core::HRESULT(c as i32));
        assert!(is_invalid_position(&code(0xC00D_36E5)));
        // Any other refusal still fails the seek (E_FAIL, MF_E_INVALIDREQUEST).
        assert!(!is_invalid_position(&code(0x8000_4005)));
        assert!(!is_invalid_position(&code(0xC00D_36B2)));
    }

    #[test]
    fn fallback_positions_step_back_to_the_start_and_stop() {
        let s = 10_000_000i64;
        let steps: Vec<_> = (1..=7).map(|n| fallback_position(6612 * s, n)).collect();
        assert_eq!(steps[0], Some(6602 * s));
        assert_eq!(steps[5], Some(6552 * s));
        assert_eq!(steps[6], None, "six steps at most");
        // Near the start: one step clamps to zero, then nothing earlier is left.
        assert_eq!(fallback_position(4 * s, 1), Some(0));
        assert_eq!(fallback_position(4 * s, 2), None);
        assert_eq!(fallback_position(0, 1), None);
        assert_eq!(fallback_position(9 * s, 0), None);
    }

    fn fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/black_then_color.mp4")
    }

    fn spawn(path: std::path::PathBuf) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        spawn_input(VideoInput::Path(path))
    }

    fn spawn_input(input: VideoInput) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        let (events_tx, events_rx) = channel();
        let (msgs_tx, msgs_rx) = channel();
        std::thread::spawn(move || {
            run_video_producer(
                &input,
                None,
                SID,
                GEN,
                events_tx,
                msgs_rx,
                VideoProducerOptions::default(),
            );
        });
        (msgs_tx, events_rx)
    }

    /// Diagnostic (opt-in): where does a Windows seek's wall-clock go **over SMB**?
    /// The spike measured the reader open at ~4-20 ms *locally*; this measures it plus
    /// the decode-forward run-up against a real (network) file, and A/B's the current
    /// recreate-the-reader strategy vs. an in-place `SetCurrentPosition` and a
    /// decode-forward hop — the two candidate optimizations (task #4).
    /// `PB_SEEK_CLIP=\\server\share\film.mkv cargo test -p blaze-decode --release seek_cost_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "diagnostic — needs PB_SEEK_CLIP (ideally over SMB)"]
    fn seek_cost_probe() {
        use std::time::Instant;
        let Ok(clip) = std::env::var("PB_SEEK_CLIP") else {
            eprintln!("PB_SEEK_CLIP not set — skipping");
            return;
        };
        let input = VideoInput::Path(clip.clone().into());
        ensure_mf();
        unsafe {
            // Establish geometry, duration, codec, and the origin (first frame ts) —
            // the software RGB32 path (H.264 corpus decodes fine in software; the
            // hardware NV12 path needs a DXGI manager the producer owns).
            let t = Instant::now();
            let reader0 = open_video_reader(&input).expect("open");
            let info = stream_info(&reader0).expect("stream info");
            let (w, h, _stride) = negotiate_rgb32(&reader0, None).expect("negotiate");
            let mut kind = OutKind::Rgb32 {
                stride: (w * 4) as i32,
            };
            eprintln!(
                "clip: {} {}x{} {:?} dur={:?} | cold open+negotiate {:?}",
                info.codec,
                w,
                h,
                info.color,
                info.duration,
                t.elapsed()
            );
            // First frame → origin (container time base).
            let origin = loop {
                match read_one(&reader0, w, h, &mut kind).expect("read") {
                    Read1::Frame { ts, .. } => break ts,
                    Read1::Gap => {}
                    Read1::Eos => panic!("no frames"),
                }
            };
            let dur_hns = info.duration.map_or(0, |d| (d.as_nanos() / 100) as i64);

            // Decode-forward from a reader until a frame's ts >= `abs_target`;
            // returns (frames_discarded, wall, landed_ts).
            let run_up = |reader: &IMFSourceReader, kind: &mut OutKind, abs_target: i64| {
                let t = Instant::now();
                let mut n = 0u32;
                loop {
                    match read_one(reader, w, h, kind).expect("read") {
                        Read1::Frame { ts, .. } => {
                            if ts >= abs_target {
                                break (n, t.elapsed(), ts);
                            }
                            n += 1;
                        }
                        Read1::Gap => {}
                        Read1::Eos => break (n, t.elapsed(), -1),
                    }
                }
            };

            // ── A. The CURRENT strategy: recreate the reader at ~40%, then run up.
            let mid = origin + dur_hns * 2 / 5;
            let t = Instant::now();
            let (reader_a, mut kind_a) = reopen_at(
                &input,
                (w, h),
                mid,
                None,
                OutKind::Rgb32 { stride: 0 },
                None,
            )
            .expect("reopen_at");
            let reopen_wall = t.elapsed();
            let (fa, run_a, land_a) = run_up(&reader_a, &mut kind_a, mid);
            eprintln!(
                "\n[A] RECREATE seek to 40%: reopen(open+negotiate+setpos) {:?} + run-up {} frames {:?} = TOTAL {:?}  (landed {:.1}s past target)",
                reopen_wall,
                fa,
                run_a,
                reopen_wall + run_a,
                (land_a - mid) as f64 / 1e7,
            );

            // ── B. IN-PLACE on the now-WARM reader to ~60% (SetCurrentPosition +
            //       run-up). For H.264 the warm reposition is cheap (spike); for HEVC
            //       it's the ~1 s MFT penalty. This is the number that decides whether
            //       in-place beats recreate for THIS clip's codec over SMB.
            let mid2 = origin + dur_hns * 3 / 5;
            let t = Instant::now();
            let pv = crate::mf_poster::propvariant_i8(mid2.max(0));
            reader_a
                .SetCurrentPosition(&windows::core::GUID::zeroed(), &pv)
                .expect("in-place seek");
            let setpos_wall = t.elapsed();
            let (fb, run_b, land_b) = run_up(&reader_a, &mut kind_a, mid2);
            eprintln!(
                "[B] IN-PLACE seek to 60% (warm reader): SetCurrentPosition {:?} + run-up {} frames {:?} = TOTAL {:?}  (landed {:.1}s past target)",
                setpos_wall,
                fb,
                run_b,
                setpos_wall + run_b,
                (land_b - mid2) as f64 / 1e7,
            );

            // ── C. A small +2 s FORWARD tap, two ways from the same warm position.
            //       C1 = in-place seek +2 s; C2 = decode-forward-only (no seek at all,
            //       the "short-forward-hop" — mirrors the FFmpeg backend).
            let here = land_b; // where B left the reader
            let plus2 = here + 2 * 10_000_000;
            let t = Instant::now();
            let pv = crate::mf_poster::propvariant_i8(plus2.max(0));
            reader_a
                .SetCurrentPosition(&windows::core::GUID::zeroed(), &pv)
                .expect("seek +2s");
            let setpos2 = t.elapsed();
            let (fc1, run_c1, _) = run_up(&reader_a, &mut kind_a, plus2);
            eprintln!(
                "\n[C1] +2s tap via IN-PLACE seek: SetCurrentPosition {:?} + run-up {} frames {:?} = TOTAL {:?}",
                setpos2,
                fc1,
                run_c1,
                setpos2 + run_c1,
            );
            // C2: a fresh warm reader positioned at `here`, then decode-forward 2 s
            // WITHOUT seeking (what a short-forward-hop would do from the live reader).
            let (reader_c, mut kind_c) = reopen_at(
                &input,
                (w, h),
                here,
                None,
                OutKind::Rgb32 { stride: 0 },
                None,
            )
            .expect("reopen at here");
            let _ = run_up(&reader_c, &mut kind_c, here); // land at `here`
            let (fc2, run_c2, _) = run_up(&reader_c, &mut kind_c, here + 2 * 10_000_000);
            eprintln!(
                "[C2] +2s tap via DECODE-FORWARD only (no seek): {} frames {:?}  <-- the short-forward-hop",
                fc2, run_c2,
            );
            retire_reader(reader0);
            retire_reader(reader_a);
            retire_reader(reader_c);
            eprintln!("\nreopen_wall is the SMB re-open cost the local spike never saw; compare [A] vs [B] for recreate-vs-in-place, and [C1] vs [C2] for the forward-hop.");
        }
    }

    /// The short-forward-hop decision (task #4). The hop must fire ONLY for a forward
    /// move within the cap from a known live position — everything else recreates,
    /// which always lands correctly. The stale/backward cases are the ones that would
    /// silently break (decode-forward can never reach a target behind the reader).
    #[test]
    fn hop_only_on_a_small_forward_move_from_a_known_position() {
        let s = 10_000_000i64; // 1 s in hns
        assert!(should_hop(Some(10 * s), 12 * s), "a +2 s tap hops");
        assert!(
            !should_hop(Some(10 * s), 10 * s),
            "the frame where we sit was already decoded, so a hop would land past it"
        );
        assert!(
            should_hop(Some(10 * s), 10 * s + FORWARD_HOP_MAX_HNS),
            "exactly at the cap still hops"
        );
        assert!(
            !should_hop(Some(10 * s), 10 * s + FORWARD_HOP_MAX_HNS + 1),
            "one tick past the cap recreates"
        );
        assert!(
            !should_hop(Some(10 * s), 8 * s),
            "a backward seek recreates"
        );
        assert!(
            !should_hop(None, 12 * s),
            "unknown position (fresh/parked reader) recreates"
        );
    }

    /// Diagnostic (opt-in): drive the REAL producer over SMB and watch the hop fire.
    /// Unlike `seek_cost_probe` (raw MF ops), this exercises the producer's seek
    /// path — the code the app runs — so `PB_VIDEO_DIAG` prints HOP vs recreate.
    /// `PB_SEEK_CLIP=\\server\share\film.mkv PB_VIDEO_DIAG=1 cargo test -p blaze-decode --release producer_seek_diag -- --ignored --nocapture`
    #[test]
    #[ignore = "diagnostic — needs PB_SEEK_CLIP + PB_VIDEO_DIAG=1"]
    fn producer_seek_diag() {
        let Ok(clip) = std::env::var("PB_SEEK_CLIP") else {
            eprintln!("PB_SEEK_CLIP not set — skipping");
            return;
        };
        let (msgs, events) = spawn_input(VideoInput::Path(clip.into()));
        let _ = events
            .recv_timeout(Duration::from_secs(20))
            .expect("opened");
        // Land somewhere mid-film (recreate), then probe: +2 s (hop), +10 s (recreate,
        // past the cap), backward (recreate). Each diag line names which path ran.
        let seek = |ms: u64, g: u64| {
            msgs.send(VideoProducerMsg::SeekTo {
                preview_window: Duration::ZERO,
                target: Duration::from_millis(ms),
                generation: SeekGeneration(g),
            })
            .unwrap();
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events
                .recv_timeout(Duration::from_secs(30))
                .expect("landing")
            {
                VideoProducerEvent::Frame(f) => eprintln!("  landed at {:?}", f.pts),
                other => panic!("expected a landing, got {other:?}"),
            }
        };
        eprintln!("-- initial seek to 30 s (recreate expected):");
        seek(30_000, 1);
        eprintln!("-- +2 s tap to 32 s (HOP expected):");
        seek(32_000, 2);
        eprintln!("-- +2 s tap to 34 s (HOP expected):");
        seek(34_000, 3);
        eprintln!("-- +10 s Shift-tap to 44 s (recreate expected — past the 5 s cap):");
        seek(44_000, 4);
        eprintln!("-- backward to 20 s (recreate expected):");
        seek(20_000, 5);
        let _ = msgs.send(VideoProducerMsg::Stop);
    }

    #[test]
    fn producer_streams_the_fixture_on_credits_and_reports_eos() {
        let (msgs, events) = spawn(fixture());
        // Opened arrives unprompted with the stream facts.
        let opened = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        match opened {
            VideoProducerEvent::Opened {
                session_id,
                duration,
                width,
                height,
                has_audio,
                frame_bytes,
            } => {
                assert_eq!(session_id, SID);
                assert_eq!((width, height), (64, 64));
                assert!(duration.expect("mp4 duration") > Duration::from_millis(800));
                assert!(!has_audio, "the black/color fixture is silent");
                assert_eq!(frame_bytes, 64 * 64 * 4, "credit size = negotiated output");
            }
            other => panic!("expected Opened, got {other:?}"),
        }

        // Credits pull frames one at a time, PTS normalized + monotonic.
        let mut last_pts = None;
        let mut frames = 0usize;
        loop {
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Frame(f) => {
                    assert_eq!(f.session_id, SID);
                    assert!(f.is_well_formed());
                    if frames == 0 {
                        assert_eq!(f.pts, Duration::ZERO, "first PTS normalized to 0");
                    }
                    if let Some(prev) = last_pts {
                        assert!(f.pts > prev, "PTS must be monotonic");
                    }
                    last_pts = Some(f.pts);
                    frames += 1;
                }
                VideoProducerEvent::EndOfStream {
                    session_id,
                    seek_generation,
                } => {
                    assert_eq!(session_id, SID);
                    assert_eq!(seek_generation, GEN);
                    break;
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        // ~30 frames (1 s @ 30 fps).
        assert!(
            (25..=35).contains(&frames),
            "expected ~30 fixture frames, got {frames}"
        );
    }

    /// A transport stream's Media Foundation clock starts at its first PCR, before the
    /// first frame. A seek that arrived before any frame was published used to make
    /// that clock the session's zero, so it landed on an earlier picture than the same
    /// seek after playback had started. Frame k of the fixture is a flat grey of
    /// 16 + 8k (limited range), so the landed frame is identifiable.
    #[test]
    fn a_seek_before_the_first_frame_lands_where_a_later_seek_does() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/frame_index.ts");
        let landed = |seek_first: bool| {
            let (msgs, events) = spawn(path.clone());
            let _ = events
                .recv_timeout(Duration::from_secs(10))
                .expect("opened");
            if !seek_first {
                msgs.send(VideoProducerMsg::Credit).unwrap();
                match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
                    VideoProducerEvent::Frame(f) => assert_eq!(f.pts, Duration::ZERO),
                    other => panic!("expected a frame, got {other:?}"),
                }
            }
            msgs.send(VideoProducerMsg::SeekTo {
                preview_window: Duration::ZERO,
                target: Duration::from_millis(500),
                generation: SeekGeneration(1),
            })
            .unwrap();
            msgs.send(VideoProducerMsg::Credit).unwrap();
            let f = loop {
                match events
                    .recv_timeout(Duration::from_secs(10))
                    .expect("landing")
                {
                    VideoProducerEvent::Frame(f) if f.seek_generation == SeekGeneration(1) => {
                        break f
                    }
                    VideoProducerEvent::Frame(_) => {}
                    other => panic!("expected a landing, got {other:?}"),
                }
            };
            let _ = msgs.send(VideoProducerMsg::Stop);
            assert_eq!(
                f.format,
                PixelFormat::Rgba8,
                "a 64x48 clip decodes in software"
            );
            let level = f
                .pixels
                .chunks_exact(4)
                .map(|p| f64::from(p[1]))
                .sum::<f64>()
                / (f.pixels.len() / 4) as f64;
            // RGB of limited-range luma 16 + 8k is 8k × 255/219.
            ((level / (8.0 * 255.0 / 219.0)).round() as u32, f.pts)
        };
        let after_playback = landed(false);
        assert_eq!(after_playback, (15, Duration::from_millis(500)));
        assert_eq!(
            landed(true),
            after_playback,
            "the same picture at the same time"
        );
    }

    /// Media Foundation floors MP4 sample times to 100 ns. At 24 fps the frame at 0.25 s
    /// arrives 100 ns early, and a strict `ts >= target` landed a whole frame late. The
    /// fixture's frame k is a flat grey of 16 + 8k, so the landed frame is identifiable.
    #[test]
    fn a_seek_lands_on_a_frame_whose_time_was_rounded_down() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/frame_index_24.mp4");
        let (msgs, events) = spawn(path);
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => assert_eq!(f.pts, Duration::ZERO),
            other => panic!("expected a frame, got {other:?}"),
        }
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(250),
            generation: SeekGeneration(1),
        })
        .unwrap();
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("landing")
        {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.pts, Duration::from_millis(250), "stamped at the mark");
                // Luma 64 (frame 6) is RGB ~56; frame 7 would be ~65.
                let level = match f.format {
                    PixelFormat::Rgba8 => {
                        f.pixels
                            .chunks_exact(4)
                            .map(|p| f64::from(p[0]))
                            .sum::<f64>()
                            / (f.pixels.len() / 4) as f64
                    }
                    _ => {
                        let n = (f.width * f.height) as usize;
                        f.pixels[..n].iter().map(|&y| f64::from(y)).sum::<f64>() / n as f64
                    }
                };
                let want = if f.format == PixelFormat::Rgba8 {
                    56.0
                } else {
                    64.0
                };
                assert!(
                    (level - want).abs() < 4.0,
                    "landed on level {level}, want ~{want}"
                );
            }
            other => panic!("expected the landing frame, got {other:?}"),
        }
    }

    /// Phase 6: a SeekTo recreates the reader at the target and the next published
    /// frame carries the new generation with pts ≥ the target; a superseding
    /// SeekTo sent before the credit means the older landing never publishes.
    #[test]
    fn seek_lands_at_the_target_with_the_new_generation() {
        let (msgs, events) = spawn(fixture());
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        // Pull one normal frame first (establishes the PTS origin).
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => assert_eq!(f.pts, Duration::ZERO),
            other => panic!("expected a frame, got {other:?}"),
        }

        // Seek to 0.5 s (fixture is ~1 s @ 30 fps).
        let g1 = SeekGeneration(1);
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(500),
            generation: g1,
        })
        .unwrap();
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("landing")
        {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.seek_generation, g1, "landing carries the new generation");
                assert!(
                    f.pts >= Duration::from_millis(500) && f.pts < Duration::from_millis(700),
                    "landed at {:?}",
                    f.pts
                );
            }
            other => panic!("expected the landing frame, got {other:?}"),
        }

        // Supersede: two seeks, credits only after — the first must never flash.
        let g2 = SeekGeneration(2);
        let g3 = SeekGeneration(3);
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(100),
            generation: g2,
        })
        .unwrap();
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(700),
            generation: g3,
        })
        .unwrap();
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("landing")
        {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.seek_generation, g3, "only the newest seek publishes");
                assert!(f.pts >= Duration::from_millis(700), "landed at {:?}", f.pts);
            }
            other => panic!("expected the superseding landing, got {other:?}"),
        }
    }

    /// Phase 6: after EOS the producer parks (doesn't exit) so a replay/rewind
    /// SeekTo still works on the same session.
    #[test]
    fn seek_after_eos_replays_from_the_target() {
        let (msgs, events) = spawn(fixture());
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        // Drain the whole stream.
        loop {
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Frame(_) => {}
                VideoProducerEvent::EndOfStream { .. } => break,
                other => panic!("unexpected {other:?}"),
            }
        }
        // Replay: seek to 0 on the parked producer.
        let g1 = SeekGeneration(1);
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::ZERO,
            generation: g1,
        })
        .unwrap();
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("replay")
        {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.seek_generation, g1);
                assert_eq!(f.pts, Duration::ZERO, "replay starts at zero");
            }
            other => panic!("expected the replay frame, got {other:?}"),
        }
    }

    #[test]
    fn stop_interrupts_a_credit_starved_producer_quickly() {
        let (msgs, events) = spawn(fixture());
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        // No credits outstanding: the producer is blocked on recv. Stop must
        // reach it and the channel must close promptly.
        let t0 = Instant::now();
        msgs.send(VideoProducerMsg::Stop).unwrap();
        // Drain any in-flight events; a receive error = disconnect = producer exited.
        while events.recv_timeout(Duration::from_secs(10)).is_ok() {}
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "stop must not hang behind backpressure"
        );
    }

    /// Phase 5: `Opened` reports the audio track's presence — the signal that
    /// starts the shell audio player (silent clips never get one).
    #[test]
    fn opened_reports_an_audio_track_when_one_exists() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/color_with_tone.mp4");
        let (_msgs, events) = spawn(path);
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { has_audio, .. } => {
                assert!(has_audio, "the tone fixture has an AAC track");
            }
            other => panic!("expected Opened, got {other:?}"),
        }
    }

    /// Task 79.10: the hardware reader plumbing decodes the committed fixture to
    /// well-formed NV12 planes (even dims, packed Y+UV). Skips gracefully where
    /// no D3D11 hardware device exists (CI VM without a GPU) — the producer's
    /// fallback covers that case in production.
    #[test]
    fn hw_reader_decodes_the_fixture_to_nv12() {
        ensure_mf();
        unsafe {
            let Some(mgr) = crate::mf_hw::dxgi_manager() else {
                eprintln!("no D3D11 hardware device — skipping");
                return;
            };
            let input = VideoInput::Path(fixture());
            let (reader, w, h) = match crate::mf_hw::open_nv12_reader(&input, &mgr, None, None) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("hw NV12 open failed ({e}) — skipping (fallback covers this)");
                    return;
                }
            };
            assert!(w > 0 && h > 0 && w % 2 == 0 && h % 2 == 0, "{w}x{h}");
            let mut kind = OutKind::Nv12;
            let mut frames = 0usize;
            for _ in 0..40 {
                match read_one(&reader, w, h, &mut kind) {
                    Ok(Read1::Frame { pixels, .. }) => {
                        assert_eq!(
                            pixels.len(),
                            PixelFormat::Nv12.frame_bytes(w, h),
                            "packed NV12 planes"
                        );
                        frames += 1;
                        if frames >= 5 {
                            break;
                        }
                    }
                    Ok(Read1::Eos) => break,
                    Ok(Read1::Gap) => {}
                    Err(e) => panic!("hw read failed: {e}"),
                }
            }
            assert!(frames >= 1, "the hw path produced NV12 frames");
            retire_reader(reader);
        }
    }

    fn hdr_fixture(name: &str) -> VideoInput {
        VideoInput::Path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/hdr")
                .join(name),
        )
    }

    /// What a renderer with P010 support asks for (the app's normal options).
    const PLANAR: VideoProducerOptions = VideoProducerOptions {
        planar: true,
        supports_p010: true,
        deinterlace: true,
        decoder: crate::DecoderPreference::Auto,
    };

    /// Open `input` as playback would, with the hardware choice forced or (`None`) left
    /// to the policy, and read its first frame.
    fn open_and_read(
        input: &VideoInput,
        fit: Option<FitBox>,
        hw: Option<bool>,
    ) -> (MfBackend, Vec<u8>) {
        ensure_mf();
        let (mut backend, _) =
            MfBackend::open_with(input, fit, PLANAR, hw).unwrap_or_else(|e| panic!("open: {e}"));
        let (_, pixels) = backend
            .read_frame()
            .unwrap_or_else(|e| panic!("first frame: {e}"))
            .expect("a first frame");
        (backend, pixels)
    }

    /// The chroma plane of a planar frame: P010 samples high-aligned, NV12 bytes.
    fn chroma(b: &MfBackend, pixels: &[u8]) -> Vec<u16> {
        let luma = (b.w * b.h) as usize;
        match b.kind {
            OutKind::P010 => pixels[luma * 2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]) >> 6)
                .collect(),
            OutKind::Nv12 => pixels[luma..].iter().map(|&v| v as u16).collect(),
            OutKind::Rgb32 { .. } => panic!("not a planar frame"),
        }
    }

    /// 10-bit luma at `(x, y)` of a P010 frame.
    fn p010_y(b: &MfBackend, pixels: &[u8], x: u32, y: u32) -> u16 {
        let i = ((y * b.w + x) * 2) as usize;
        u16::from_le_bytes([pixels[i], pixels[i + 1]]) >> 6
    }

    /// An HDR10 MKV with no colour description in the container, like most of them: Media
    /// Foundation's Matroska source reports no transfer, so before `vui` it played as SDR
    /// (RGB32, washed out). The HEVC VUI says PQ / HLG, BT.2020.
    #[test]
    fn an_hdr_mkv_without_container_tags_plays_as_hdr() {
        for (name, transfer) in [
            ("pq-card.mkv", crate::VideoTransfer::Pq),
            ("hlg-card.mkv", crate::VideoTransfer::Hlg),
        ] {
            let (b, pixels) = open_and_read(&hdr_fixture(name), None, Some(false));
            assert!(matches!(b.kind, OutKind::P010), "{name}: not P010");
            assert_eq!(b.color.transfer, transfer, "{name}");
            assert_eq!(
                b.color.yuv_matrix,
                crate::video::YuvMatrix::Bt2020,
                "{name}"
            );
            assert!(
                chroma(&b, &pixels).iter().all(|&c| c == 512),
                "{name}: grey"
            );
        }
    }

    /// Every frame of an MKV, at its own timestamps. Media Foundation's Matroska source
    /// reports half the real frame rate, and the video processor dropped frames to match:
    /// this 30 fps clip came out as 15 frames 67 ms apart (`keep_source_timing`).
    #[test]
    fn an_mkv_plays_every_frame() {
        let (msgs, events) = spawn(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/video/black_then_color.mkv"),
        );
        let mut pts = Vec::new();
        loop {
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Opened { .. } => {}
                VideoProducerEvent::Frame(f) => pts.push(f.pts),
                VideoProducerEvent::EndOfStream { .. } => break,
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert!(
            (28..=32).contains(&pts.len()),
            "a 1 s, 30 fps clip gave {} frames",
            pts.len()
        );
        let longest = pts.windows(2).map(|w| w[1] - w[0]).max().unwrap();
        assert!(longest < Duration::from_millis(40), "a {longest:?} gap");
    }

    /// Software HDR decodes at its native size even when the fit is smaller: Media
    /// Foundation's CPU video processor returns scaled P010 with an all-zero chroma plane,
    /// which shows green. The renderer scales instead.
    #[test]
    fn software_hdr_keeps_its_colour_when_the_window_is_smaller() {
        let fit = FitBox {
            max_width: 256,
            max_height: 48,
        };
        let (b, pixels) = open_and_read(&hdr_fixture("pq-card.mp4"), Some(fit), Some(false));
        assert!(matches!(b.kind, OutKind::P010), "not P010");
        assert_eq!((b.w, b.h), (384, 64), "native size");
        assert!(
            chroma(&b, &pixels).iter().all(|&c| c == 512),
            "grey, not green"
        );
    }

    /// A GPU decoder that opens and then refuses the first frame hands over to software
    /// instead of ending playback: NVDEC fails HEVC under 144 rows with E_OUTOFMEMORY. Any
    /// machine decodes this card one way or the other.
    #[test]
    fn a_refused_hardware_decode_falls_back_to_software() {
        let (b, pixels) = open_and_read(&hdr_fixture("pq-card.mp4"), None, Some(true));
        assert!(matches!(b.kind, OutKind::P010), "not P010");
        assert!(chroma(&b, &pixels).iter().all(|&c| c == 512), "grey");
        eprintln!(
            "decoded on the {}",
            if b.manager.is_some() { "GPU" } else { "CPU" }
        );
    }

    /// What a level mismatch needs to be told apart: the session, the adapter that
    /// decoded the frame and the colour both sides of the reader declare. AMD's video
    /// processor once rolled off scaled HDR on the CI service's default adapter while
    /// the desktop's RTX kept it exact (#218), so a mismatch names the adapter.
    fn level_diag(b: &MfBackend) -> String {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct3D11::ID3D11Device;
        use windows::Win32::Graphics::Dxgi::IDXGIDevice;
        use windows::Win32::Media::MediaFoundation::{
            IMFMediaType, MF_MT_MAX_LUMINANCE_LEVEL, MF_MT_MAX_MASTERING_LUMINANCE,
            MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
            MF_MT_YUV_MATRIX, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        };
        let colour = |t: &IMFMediaType| {
            let get = |k| unsafe { t.GetUINT32(k).map_or("-".to_string(), |v| v.to_string()) };
            format!(
                "transfer {} primaries {} matrix {} range {} maxcll {} mastering {}",
                get(&MF_MT_TRANSFER_FUNCTION),
                get(&MF_MT_VIDEO_PRIMARIES),
                get(&MF_MT_YUV_MATRIX),
                get(&MF_MT_VIDEO_NOMINAL_RANGE),
                get(&MF_MT_MAX_LUMINANCE_LEVEL),
                get(&MF_MT_MAX_MASTERING_LUMINANCE),
            )
        };
        let adapter = b.manager.as_ref().and_then(|m| unsafe {
            let handle = m.OpenDeviceHandle().ok()?;
            let mut raw = std::ptr::null_mut();
            let got = m.GetVideoService(handle, &ID3D11Device::IID, &mut raw);
            let _ = m.CloseDeviceHandle(handle);
            got.ok()?;
            let device = ID3D11Device::from_raw(raw);
            let desc = device
                .cast::<IDXGIDevice>()
                .ok()?
                .GetAdapter()
                .ok()?
                .GetDesc()
                .ok()?;
            let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(128);
            Some(String::from_utf16_lossy(&desc.Description[..end]))
        });
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let (out, native) = match b.active.as_ref() {
            Some(r) => unsafe {
                (
                    r.GetCurrentMediaType(stream)
                        .map_or("-".into(), |t| colour(&t)),
                    r.GetNativeMediaType(stream, 0)
                        .map_or("-".into(), |t| colour(&t)),
                )
            },
            None => ("no reader".into(), "no reader".into()),
        };
        format!(
            "user {:?} session {:?} adapter {:?}\n  output: {out}\n  native: {native}",
            std::env::var("USERNAME").ok(),
            std::env::var("SESSIONNAME").ok(),
            adapter,
        )
    }

    /// The patch centres of the 4K card (`generate-hdr-cards.sh`): six 640-pixel patches in
    /// a strip from row 760 to 1400, exact limited-range PQ codes.
    const CARD_4K_CODES: [u16; 6] = [64, 509, 573, 636, 723, 855];

    /// 4K60 HDR10 is decoded on the GPU by policy, and the GPU's P010 is the software
    /// decoder's bit for bit, with the card's exact code values. Skips where there is no
    /// D3D11 hardware device or the GPU won't take the stream (CI on the ARM64 VM).
    #[test]
    fn gpu_hdr10_decode_matches_software_bit_for_bit() {
        let input = hdr_fixture("pq-card-4k.mp4");
        let (gpu, gpu_pixels) = open_and_read(&input, None, None);
        if gpu.manager.is_none() {
            eprintln!("decoded in software (no GPU decode here) — skipping");
            return;
        }
        assert!(matches!(gpu.kind, OutKind::P010), "not P010");
        assert_eq!((gpu.w, gpu.h), (3840, 2160));
        let codes: Vec<u16> = (0..6)
            .map(|k| p010_y(&gpu, &gpu_pixels, 320 + 640 * k, 1080))
            .collect();
        assert_eq!(codes, CARD_4K_CODES);
        let (cpu, cpu_pixels) = open_and_read(&input, None, Some(false));
        assert!(cpu.manager.is_none() && matches!(cpu.kind, OutKind::P010));
        assert!(gpu_pixels == cpu_pixels, "GPU and software frames differ");
    }

    /// GPU HDR for a small window keeps its code values: it is read at the native size
    /// for the renderer to scale, never through a video processor, which either took
    /// an untagged output as SDR (the 100-nit patch went from 509 to 770) or, on AMD,
    /// rolled off the highlights (#218).
    #[test]
    fn gpu_hdr_for_a_window_keeps_its_levels() {
        let fit = FitBox {
            max_width: 1280,
            max_height: 775,
        };
        let (b, pixels) = open_and_read(&hdr_fixture("pq-card-4k.mp4"), Some(fit), None);
        if b.manager.is_none() {
            eprintln!("decoded in software (no GPU decode here) — skipping");
            return;
        }
        assert_eq!((b.w, b.h, b.turn), (3840, 2160, 0), "native, unprocessed");
        assert_card_levels(&b, &pixels);
    }

    /// A rotated HDR clip comes out upright and in colour, on the GPU or in software:
    /// read unrotated at its native size and turned as it is published.
    #[test]
    fn rotated_hdr_is_upright_and_in_colour() {
        let fit = FitBox {
            max_width: 540,
            max_height: 960,
        };
        for hw in [None, Some(false)] {
            let (mut b, pixels) =
                open_and_read(&hdr_fixture("pq-card-4k-rot90.mp4"), Some(fit), hw);
            assert!(matches!(b.kind, OutKind::P010), "planar, not RGB32");
            assert_rotated_card(&mut b, pixels);
        }
    }

    /// The 4K card's six patches, read across the middle row of an upright frame of
    /// any size (each patch is a sixth of the width).
    fn assert_card_levels(b: &MfBackend, pixels: &[u8]) {
        let codes: Vec<u16> = (0..6)
            .map(|k| p010_y(b, pixels, b.w * (2 * k + 1) / 12, b.h / 2))
            .collect();
        assert_eq!(codes, CARD_4K_CODES, "{}", level_diag(b));
    }

    /// A rotated card as published: turned by `make_frame`, upright and in colour, the
    /// strip down the middle with its brightest patch at the top.
    fn assert_rotated_card(b: &mut MfBackend, pixels: Vec<u8>) {
        let f = b.make_frame(VideoSessionId(1), SeekGeneration::FIRST, 0, pixels);
        assert!(f.width < f.height, "upright: {}x{}", f.width, f.height);
        assert!(f.is_well_formed());
        let luma = (f.width * f.height) as usize;
        assert!(
            f.pixels[luma * 2..]
                .chunks_exact(2)
                .all(|c| (u16::from_le_bytes([c[0], c[1]]) >> 6).abs_diff(512) <= 2),
            "grey, not green"
        );
        let y = |x: u32, row: u32| {
            let i = ((row * f.width + x) * 2) as usize;
            u16::from_le_bytes([f.pixels[i], f.pixels[i + 1]]) >> 6
        };
        let pitch = f.height / 6;
        let codes: Vec<u16> = (0..6)
            .map(|k| y(f.width / 2, f.height - pitch * k - pitch / 2))
            .collect();
        assert_eq!(codes, CARD_4K_CODES, "{}", level_diag(b));
    }

    /// #218's regression test: every hardware adapter here, not only the default,
    /// decodes the 4K card for a window and its rotated twin with exact levels. AMD's
    /// video processor rolled them off (636/723/855 became 593/599/599) and went
    /// unnoticed because the desktop's default adapter is the RTX; only the CI
    /// service, whose default is the Radeon iGPU, saw it.
    #[test]
    fn hdr_levels_hold_on_every_adapter() {
        let adapters = crate::mf_hw::hardware_adapters();
        let window = FitBox {
            max_width: 1280,
            max_height: 775,
        };
        let portrait = FitBox {
            max_width: 540,
            max_height: 960,
        };
        let mut checked = 0;
        for name in &adapters {
            crate::mf_hw::TEST_ADAPTER.with(|a| *a.borrow_mut() = Some(name.clone()));
            let (b, pixels) =
                open_and_read(&hdr_fixture("pq-card-4k.mp4"), Some(window), Some(true));
            if b.manager.is_none() {
                eprintln!("{name}: no HEVC decode on this adapter, skipping it");
                continue;
            }
            assert!(level_diag(&b).contains(name.as_str()), "{}", level_diag(&b));
            assert_card_levels(&b, &pixels);
            let (mut b, pixels) = open_and_read(
                &hdr_fixture("pq-card-4k-rot90.mp4"),
                Some(portrait),
                Some(true),
            );
            assert!(
                b.manager.is_some(),
                "{name}: the rotated card fell to software"
            );
            assert_rotated_card(&mut b, pixels);
            eprintln!("{name}: exact levels for a window and rotated");
            checked += 1;
        }
        crate::mf_hw::TEST_ADAPTER.with(|a| *a.borrow_mut() = None);
        eprintln!("checked {checked} of {} hardware adapters", adapters.len());
    }

    /// Per-frame cost of reading HDR for a window, the A/B for #218: run once as is
    /// (native size, scaled by the renderer) and once with `PB_MF_HDR_PROCESSOR=1` (the
    /// GPU processor scales). `PB_PROBE_FILE` names the clip; `PB_MF_ADAPTER` the GPU.
    #[test]
    #[ignore = "set PB_PROBE_FILE to an HDR clip"]
    fn hdr_read_rate() {
        let Some(f) = std::env::var_os("PB_PROBE_FILE") else {
            return;
        };
        ensure_mf();
        let fit = FitBox {
            max_width: 1280,
            max_height: 775,
        };
        let (mut b, _) =
            MfBackend::open_with(&VideoInput::Path(f.into()), Some(fit), PLANAR, Some(true))
                .expect("open");
        let mut times = Vec::new();
        for _ in 0..600 {
            let t = std::time::Instant::now();
            let Some((ts, px)) = b.read_frame().expect("read") else {
                break;
            };
            let frame = b.make_frame(VideoSessionId(1), SeekGeneration::FIRST, ts, px);
            times.push(t.elapsed().as_secs_f64() * 1e3);
            std::hint::black_box(frame);
        }
        times.sort_by(f64::total_cmp);
        let at = |q: usize| times[(times.len() - 1) * q / 100];
        eprintln!(
            "{} frames {}x{} turn {}: p50 {:.2} ms p95 {:.2} p99 {:.2}",
            times.len(),
            b.w,
            b.h,
            b.turn,
            at(50),
            at(95),
            at(99)
        );
    }

    /// Four quarter turns, two half turns, or a quarter turn and its inverse give a
    /// planar frame back, and a quarter turn moves samples where `mf_poster::rotate_cw`
    /// moves pixels, chroma pairs whole.
    #[test]
    fn planar_turns_compose_and_keep_chroma_pairs() {
        // 4×2 P010: luma 0..8, then the 2×1 chroma plane's two UV pairs.
        let mut px = Vec::new();
        for v in [0u16, 1, 2, 3, 4, 5, 6, 7, 100, 101, 200, 201] {
            px.extend_from_slice(&v.to_le_bytes());
        }
        let samples = |f: &[u8]| {
            f.chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>()
        };
        let q = turn_planar(&px, 4, 2, 2, 90);
        // Clockwise: the bottom-left sample (4) leads the first row; pairs stay whole.
        assert_eq!(samples(&q), [4, 0, 5, 1, 6, 2, 7, 3, 100, 101, 200, 201]);
        assert_eq!(turned_dims(4, 2, 90), (2, 4));
        assert_eq!(turned_dims(4, 2, 180), (4, 2));
        let mut turned = px.clone();
        for k in 0..4 {
            let (w, h) = if k % 2 == 0 { (4, 2) } else { (2, 4) };
            turned = turn_planar(&turned, w, h, 2, 90);
        }
        assert_eq!(turned, px, "four quarter turns");
        assert_eq!(turn_planar(&q, 2, 4, 2, 270), px, "a quarter turn back");
        assert_eq!(
            turn_planar(&turn_planar(&px, 4, 2, 2, 180), 4, 2, 2, 180),
            px
        );
    }

    #[test]
    fn a_bad_path_fails_cleanly() {
        let (_msgs, events) = spawn(std::path::PathBuf::from(r"C:\nope\missing.mp4"));
        match events.recv_timeout(Duration::from_secs(10)).expect("event") {
            VideoProducerEvent::Failed { session_id, .. } => assert_eq!(session_id, SID),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    /// Archive playback's core claim: the producer streams, seeks (a reopen over the
    /// SAME shared bytes — no path anywhere), and reports EOS from an in-RAM
    /// container exactly like a file.
    #[test]
    fn producer_streams_and_seeks_from_in_ram_bytes() {
        let data = std::sync::Arc::new(std::fs::read(fixture()).expect("fixture bytes"));
        let (msgs, events) = spawn_input(VideoInput::Bytes {
            data,
            name: "sub/clip.mp4".into(),
        });
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { width, height, .. } => {
                assert_eq!((width, height), (64, 64), "bytes open ≡ path open");
            }
            other => panic!("expected Opened, got {other:?}"),
        }
        // One sequential frame…
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => {
                assert!(f.is_well_formed());
                assert_eq!(f.pts, Duration::ZERO);
            }
            other => panic!("expected a frame, got {other:?}"),
        }
        // …then a seek, which exercises the fresh-reader reopen from the bytes.
        let g1 = SeekGeneration(1);
        msgs.send(VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(500),
            generation: g1,
        })
        .unwrap();
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("landing")
        {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.seek_generation, g1);
                assert!(f.pts >= Duration::from_millis(500), "landed at {:?}", f.pts);
            }
            other => panic!("expected the landing frame, got {other:?}"),
        }
    }

    /// Hostile in-RAM bytes fail with a structured error, never a hang or crash.
    #[test]
    fn garbage_bytes_fail_cleanly() {
        let (_msgs, events) = spawn_input(VideoInput::Bytes {
            data: std::sync::Arc::new(vec![0x55u8; 4096]),
            name: "junk.mp4".into(),
        });
        match events.recv_timeout(Duration::from_secs(10)).expect("event") {
            VideoProducerEvent::Failed { session_id, .. } => assert_eq!(session_id, SID),
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}
