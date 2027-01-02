//! The cross-platform FFmpeg **video playback producer** (task #84, plan §5):
//! a demuxer+decoder thread speaking the [`VideoProducerEvent`]/[`VideoProducerMsg`]
//! protocol — the same observable contract as the Windows `mf_video_producer`,
//! against the same unit-tested `VideoSession` — with FFmpeg-idiomatic internals.
//!
//! Where the MF producer **recreates its reader** to seek (repositioning a warm
//! HEVC MF reader blocks ~1 s — spike-locked), FFmpeg seeks **in place**:
//! `avformat_seek_file` to a keyframe at/before the target, flush the decoder,
//! decode forward discarding to the landing frame (polling for a superseding
//! `SeekTo` between frames, latest-value-wins). After end-of-stream the
//! producer **parks** — the demuxer stays open — so `P`-replay is a seek to 0,
//! never a rebuild.
//!
//! Demand-driven: the only blocking point is `recv()` on the session's message
//! channel — one `Credit` buys one decoded frame, and a `Stop` (or channel
//! disconnect) gets through even with zero credits outstanding. *Inside* a
//! blocking libav call the AVIO interrupt watchdog (`io.rs`) bounds hostile
//! input; between calls the packet/error budgets below bound corrupt input
//! ("can't spin forever hunting one credited frame", plan §5).
//!
//! PTS discipline: `best_effort_timestamp` × stream time base, normalized so
//! the session clock starts at 0 (container start offsets subtracted via the
//! origin); missing timestamps synthesize deterministically from the frame
//! rate. B-frame reorder/delay is drained at EOF (`send_eof` + drain).
//!
//! Reads only, RAM-only: the no-trace guarantee holds on this path exactly as
//! it does for stills. Audio is a **separate subsystem** (plan §7): a second
//! FFmpeg instance (`audio_decoder.rs`) feeds the platform sink; `Opened`
//! reports the track's real presence, and a shell without a sink reports a
//! Failed clock so playback degrades to silent immediately.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ffmpeg_next as ff;

use super::convert::FrameConverter;
use super::io::FfInput;
use super::picture_decoder::PictureDecoder;
use super::probe::{fit_dims, video_facts, VideoFacts};
use crate::video::{
    SeekGeneration, VideoColorInfo, VideoFrame, VideoInput, VideoProducerEvent, VideoProducerMsg,
    VideoSessionId,
};
use crate::video_producer_loop::{Opened, VideoProducerBackend};
use crate::{FitBox, PixelFormat};

/// Watchdog budget for one read/decode burst (one credited frame). Local
/// files/RAM resolve in milliseconds; only hostile input hits this.
const OP_DEADLINE: Duration = Duration::from_secs(10);

/// How far ahead we'll **decode forward** from the current position instead of
/// re-seeking to a keyframe. A short *forward* hop (arrow-key ±2 s) lands far
/// faster by just decoding the few frames to the target than by seeking back to
/// the previous keyframe and running up the whole GOP — which on long-GOP 4K/HDR
/// can be many seconds of frames. Beyond this a keyframe seek is the better bet.
const FORWARD_DECODE_MAX: Duration = Duration::from_secs(4);

/// Temporary perf diagnostics (task #84 follow-up): `PB_VIDEO_DIAG=1` prints the
/// decode backend (VideoToolbox vs software), the decode resolution, and per-seek
/// timing to stderr so we can measure the 4K-HDR seek stall instead of guessing.
fn diag() -> bool {
    std::env::var_os("PB_VIDEO_DIAG").is_some()
}
/// Packets fed without producing one frame before declaring the input stuck.
const MAX_PACKETS_PER_FRAME: usize = 4096;
/// Consecutive rejected packets (decoder said no) before giving up.
const MAX_BAD_PACKETS: usize = 512;

/// Run the producer to completion on the **current thread** (the app spawns a
/// dedicated thread for it — never the event loop). Returns when the stream
/// ends and the session stops it, the session is dropped, or decoding fails.
/// The FFmpeg mirror of `run_video_producer` (Windows MF): both now drive the
/// **one** shared credit/seek loop ([`crate::video_producer_loop::run`]) behind
/// the [`VideoProducerBackend`] seam (task #130) — this wrapper only opens the
/// backend (on this producer thread, since libav handles are `!Send`) and hands
/// it off. `input` is a filesystem path or an archive entry's in-RAM bytes.
#[allow(clippy::too_many_arguments)]
pub fn run_ff_video_producer(
    input: &VideoInput,
    fit: Option<FitBox>,
    session_id: VideoSessionId,
    generation: SeekGeneration,
    events: Sender<VideoProducerEvent>,
    msgs: Receiver<VideoProducerMsg>,
    cancel: Arc<AtomicBool>,
    options: crate::VideoProducerOptions,
) {
    // The session sets `cancel` on stop/teardown; the interrupt callback then
    // aborts a blocking read *inside* libav (plan 1F) — so a stuck network read
    // retires this thread promptly instead of lingering on the per-op watchdog.
    match Reader::open(input, fit, cancel, options) {
        Ok((backend, opened)) => {
            crate::video_producer_loop::run(backend, opened, session_id, generation, events, msgs)
        }
        Err(error) => {
            let _ = events.send(VideoProducerEvent::Failed { session_id, error });
        }
    }
}

/// The FFmpeg planar-prime state ([`Reader::initial`]). FFmpeg must decode the
/// first frame *before* it can pick NV12/P010/fp16 (the format isn't reliably
/// known until the actual decoded pixel format after HW transfer — Codex P0), so
/// when the planar path is a candidate `open` primes that frame and stashes it
/// here to serve on the first credit. This keeps the shared loop unaware of
/// pixel-format probing: `read_frame` serves the primed frame first, then decodes
/// normally (task #130, plan §5.1). A seek before the first credit invalidates it
/// (`invalidate_primed` / `seek` reset to `NeedRead`).
enum InitialState {
    /// No primed frame — decode normally. The state for a non-planar clip and for
    /// every read after the primed frame is served or invalidated.
    NeedRead,
    /// The negotiation-primed first frame, served on the first credit.
    Ready { ts: i64, pixels: Vec<u8> },
    /// The prime hit end-of-stream before any frame (a zero-frame clip): the first
    /// `read_frame` reports EOS. Deferred to the first credit rather than emitted
    /// eagerly after `Opened`, so the shared loop needs no empty-clip special case.
    Eos,
}

/// The open demuxer + decoder + converter and the state a session's worth of
/// reads/seeks mutates. One per producer run; never rebuilt (seeks are
/// in-place — the whole point of the FFmpeg-native internals).
struct Reader {
    input: FfInput<'static>,
    facts: VideoFacts,
    /// Internal playback ticks per demuxer timestamp unit.
    ticks_per_unit: i64,
    needs_seek_lead: bool,
    decoder: PictureDecoder,
    deinterlace: bool,
    fields: Option<super::deinterlace::Fields>,
    /// The first picture of another size. It waits for the last fields of the size before.
    resized: Option<(i64, ff::frame::Video)>,
    conv: FrameConverter,
    /// Retained only until make_frame consumes the converted picture.
    dovi: Option<Arc<blaze_color::dovi::Picture>>,
    allow_dovi: bool,
    layer: Option<super::dovi::layer::Layer>,
    /// HDR tone-map peak (scene-linear scRGB) from container metadata, resolved
    /// once at open (task #91 Phase 2 §2D). `≥ 1.0`; drives HDR frames' `peak`.
    hdr_peak: f32,
    packet: ff::Packet,
    /// `send_eof` delivered — the decoder is draining its B-frame tail.
    eof_sent: bool,
    damage: super::Damage,
    /// EndOfStream published; only a SeekTo revives reads.
    parked: bool,
    /// First-published-frame PTS (stream units) — the session-relative zero.
    origin: Option<i64>,
    /// Deterministic PTS synthesis for frames with no timestamp.
    last_ts: i64,
    /// Per-frame color, cached once the first frame resolves it.
    color: Option<VideoColorInfo>,
    /// The negotiation-primed first frame, if any (task #91 Phase 2 / #130 §5.1) —
    /// served on the first credit, invalidated by a seek. See [`InitialState`].
    initial: InitialState,
    /// Hardware decode device (VideoToolbox/VAAPI), kept alive for the decoder's
    /// lifetime; `None` when decoding in software. Declared after `decoder` so
    /// it drops after it (both hold refcounted device refs — order-independent —
    /// this is for tidiness).
    _hw: Option<super::hw::HwSession>,
    /// `PB_VIDEO_DIAG` demux-stall windows (task #133 slice 1): wall time of each
    /// `packet.read` — what the session *feels* (one call may hide zero or many
    /// source reads; the ring's `src read diag` is the true I/O-latency signal).
    /// `None` (zero cost) when diagnostics are off.
    stall_stats: Option<super::read_stats::ReadStats>,
}

impl Reader {
    fn open(
        input: &VideoInput,
        fit: Option<FitBox>,
        cancel: Arc<AtomicBool>,
        options: crate::VideoProducerOptions,
    ) -> Result<(Reader, Opened), String> {
        // Playback open (task #133): a Path input gets the RAM read-ahead ring,
        // so SMB latency spikes are absorbed instead of starving the session.
        let mut opened = FfInput::open_playback(input, None)?;
        // Arm the interrupt cancel flag (plan 1F): the session flips this shared
        // `Arc` on stop/teardown, and the interrupt callback aborts a blocking read
        // inside libav — so a stuck network read retires this thread promptly
        // instead of pinning it to the per-op watchdog.
        opened.set_cancel(cancel);
        let mut facts = video_facts(opened.ctx())?;
        // Some AVIs have just one timestamp tick per *picture*. Rounding
        // field PTS back to that clock collapses successive fields. Give
        // coarse clocks a half-tick, keeping ordinary ms and 90 kHz clocks
        // unchanged. Only the decoder and demuxer see the original units.
        let (num, den) = facts.time_base;
        let ticks_per_unit = if options.deinterlace
            && num > 0
            && den > 0
            && i64::from(den) < i64::from(num) * 1000
            && den <= i32::MAX / 4
        {
            facts.time_base.1 *= 2;
            facts.start_time = facts.start_time.map(|ts| ts.saturating_mul(2));
            2
        } else {
            1
        };
        if facts.width == 0 || facts.height == 0 {
            let codec = opened
                .ctx()
                .stream(facts.index)
                .map(|s| s.parameters().id());
            let why = codec.and_then(|id| super::probe::why_no_decoder(opened.ctx(), id));
            return Err(why.unwrap_or_else(|| "video has no frames".into()));
        }
        // Task #133 slice 3 (video-kept only — see the helper's scope guard):
        // skip demuxing the streams this reader ignores.
        let layer = if options.planar
            && options.supports_p010
            && super::dovi::enabled()
            && facts.rotation == 0
        {
            super::dovi::layer::Layer::open(opened.ctx(), &facts)
        } else {
            None
        };
        if let Some(index) = layer.as_ref().and_then(|el| el.index) {
            super::probe::keep_streams(opened.ctx(), &[facts.index, index]);
        } else {
            super::probe::discard_all_except(opened.ctx(), facts.index);
        }
        // Build the decoder context from stream parameters, then try to attach
        // a hardware decode device (VideoToolbox/VAAPI) before opening. The
        // parameters are copied into the context, so no borrow of `opened`
        // outlives this block.
        let (mut ctx, codec_id) = {
            let stream = opened
                .ctx()
                .streams()
                .find(|s| s.index() == facts.index)
                .ok_or("video stream vanished")?;
            let params = stream.parameters();
            let id = params.id();
            let ctx = ff::codec::context::Context::from_parameters(params)
                .map_err(|e| format!("FFmpeg decoder: {e}"))?;
            (ctx, id)
        };
        // Software frame threads only where they win: HEVC up to 1920x1440 coded pixels
        // (a Live Photo). Anything else keeps the ordinary hardware-first choice.
        let software = match options.decoder {
            crate::DecoderPreference::SoftwareFrameThreads(n)
                if codec_id == ff::codec::Id::HEVC
                    && u64::from(facts.width) * u64::from(facts.height) <= 1920 * 1440 =>
            {
                Some(usize::from(n.max(1)))
            }
            _ => None,
        };
        let found = ff::decoder::find(codec_id).is_some();
        let mut hw = match software {
            Some(n) => {
                super::hw::bounded_software_threads(&mut ctx, n);
                None
            }
            None if !found => None,
            None => super::hw::try_enable(&mut ctx, codec_id),
        };
        if hw.is_none() && software.is_none() {
            super::hw::software_threads(&mut ctx);
        }
        let decoder = match ctx.decoder().video() {
            Ok(d) => PictureDecoder::ffmpeg(d),
            Err(_) if !found => PictureDecoder::without_ffmpeg(opened.ctx(), facts.index)?,
            // A rare open failure with hardware attached: drop the device and
            // retry pure software (libavcodec normally degrades internally, so
            // this is belt-and-suspenders rather than the expected path).
            Err(_) if hw.is_some() => {
                hw = None;
                let stream = opened
                    .ctx()
                    .streams()
                    .find(|s| s.index() == facts.index)
                    .ok_or("video stream vanished")?;
                ff::codec::context::Context::from_parameters(stream.parameters())
                    .and_then(|mut c| {
                        super::hw::software_threads(&mut c);
                        c.decoder().video()
                    })
                    .map(PictureDecoder::ffmpeg)
                    .map_err(|e| format!("FFmpeg decoder: {e}"))?
            }
            Err(e) => return Err(format!("FFmpeg decoder: {e}")),
        };
        // Output geometry: fit the SAR-corrected display dims, mapped back to
        // pre-rotation axes for the scaler (the converter rotates after).
        let (disp_w, disp_h) = facts.display_dims();
        let (fw, fh) = match fit {
            Some(f) => fit_dims(disp_w, disp_h, f),
            None => (disp_w, disp_h),
        };
        let pre_rot = if facts.rotation % 180 == 90 {
            (fh, fw)
        } else {
            (fw, fh)
        };
        let conv = FrameConverter::new(
            (facts.width, facts.height),
            pre_rot,
            facts.rotation,
            &decoder,
            options.planar,
            options.supports_p010,
        );
        // HDR tone-map peak from container metadata (task #91 Phase 2 §2D): the
        // MaxCLL / mastering-display max-luminance, resolved once at open — this
        // replaces the per-frame running-max pixel scan (R11) that lived in the CPU
        // convert. Static per clip; harmless for SDR (SDR frames present at peak 1).
        let hdr_peak = {
            let (cll, mastering) = opened
                .ctx()
                .streams()
                .find(|s| s.index() == facts.index)
                .map(|s| super::color::hdr_metadata_nits(&s))
                .unwrap_or((None, None));
            super::color::resolve_hdr_peak(cll, mastering)
        };
        let mut reader = Reader {
            needs_seek_lead: super::probe::needs_seek_lead(input, opened.ctx()),
            input: opened,
            facts,
            ticks_per_unit,
            decoder,
            deinterlace: options.deinterlace,
            fields: None,
            resized: None,
            conv,
            dovi: None,
            layer,
            allow_dovi: super::dovi::enabled() && codec_id == ff::codec::Id::HEVC,
            hdr_peak,
            packet: ff::Packet::empty(),
            eof_sent: false,
            damage: super::Damage::default(),
            parked: false,
            origin: None,
            last_ts: 0,
            color: None,
            initial: InitialState::NeedRead,
            _hw: hw,
            stall_stats: diag().then(|| super::read_stats::ReadStats::new(Instant::now())),
        };
        // Negotiate the output format (task #91 Phase 2, Codex P0): the planar-vs-RGBA
        // decision needs the ACTUAL first decoded frame (pixel format after HW
        // transfer). HEVC reshaping can likewise promote a CPU fallback to fp16.
        // Retain the first converted frame in `initial` for the first credit.
        // Runs here, on the producer thread, so the shared loop never sees
        // pixel-format probing (task #130, plan §5.1).
        if options.planar || reader.allow_dovi {
            match reader.next_frame() {
                Ok(Some((ts, px))) => {
                    reader.origin.get_or_insert(ts);
                    reader.initial = InitialState::Ready { ts, pixels: px };
                }
                // A zero-frame clip: report EOS on the first `read_frame` rather than
                // eagerly (deferred so the shared loop needs no empty-clip case).
                Ok(None) => reader.initial = InitialState::Eos,
                Err(e) => return Err(e),
            }
        }
        let (out_w, out_h) = reader.conv.display_dims();
        if diag() {
            let fit_desc = match fit {
                Some(f) => format!("fit {}x{}", f.max_width, f.max_height),
                None => "NATIVE".to_string(),
            };
            eprintln!(
                "[blaze-video] open codec={} coded={}x{} display={}x{} decode={} hwaccel={} out_fmt={:?} rot={}",
                reader.facts.codec,
                reader.facts.width,
                reader.facts.height,
                out_w,
                out_h,
                fit_desc,
                if matches!(reader.initial, InitialState::Ready { .. }) {
                    super::hw::hardware_backend(reader.decoder.format()).unwrap_or("SOFTWARE")
                } else {
                    "unknown"
                },
                reader.conv.output_format(),
                reader.facts.rotation,
            );
        }
        let opened_info = Opened {
            duration: reader.facts.playback_duration(input),
            width: out_w,
            height: out_h,
            // Honest track presence (plan §7 — the muted interim ended when the
            // FFmpeg audio decoder + platform sinks landed): the session starts the
            // shell audio player for real tracks; a shell with no sink reports a
            // Failed clock immediately and playback degrades to silent.
            has_audio: reader.facts.has_audio,
            // Format-aware (task 79.10 / #91): an fp16 HDR clip charges 8 bytes/px, a
            // P010 clip 3 bytes/px — the negotiated (post-prime) format, so the
            // session's byte budget matches the frames it will receive.
            frame_bytes: reader.conv.output_format().frame_bytes(out_w, out_h) as u64
                + if reader.layer.is_some() {
                    1920 * 1080 * 3
                } else {
                    0
                },
        };
        Ok((reader, opened_info))
    }

    /// Decode the next frame: `Ok(Some((pts_units, rgba)))`, `Ok(None)` at
    /// end-of-stream (B-frame tail drained), `Err` on unrecoverable input.
    /// Bounded: the watchdog covers blocking libav calls; the packet/error
    /// budgets cover corrupt streams that never yield a frame.
    fn next_frame(&mut self) -> Result<Option<(i64, Vec<u8>)>, String> {
        self.input.set_op_deadline(Some(OP_DEADLINE));
        let result = self.next_frame_inner();
        self.input.set_op_deadline(None);
        result
    }

    fn next_frame_inner(&mut self) -> Result<Option<(i64, Vec<u8>)>, String> {
        match self.decode_next_raw_inner()? {
            Some((ts, frame)) => Ok(Some((ts, self.convert_frame(&frame)?))),
            None => Ok(None),
        }
    }

    /// Decode the next frame **without converting it**: returns its stamped PTS
    /// and the raw decoded frame (a hardware surface when hwaccel is on). The seek
    /// run-up uses this to advance to the target without paying the readback +
    /// downscale + tone-map (`convert_frame`) on frames it will discard — the
    /// dominant cost of a long-GOP 4K/HDR seek (measured ~25 ms/frame). Bounded by
    /// the same watchdog as [`Reader::next_frame`].
    fn decode_next_raw(&mut self) -> Result<Option<(i64, ff::frame::Video)>, String> {
        self.input.set_op_deadline(Some(OP_DEADLINE));
        let result = self.decode_next_raw_inner();
        self.input.set_op_deadline(None);
        result
    }

    /// Readback (if the frame is a hardware surface) + color-convert to the output
    /// RGBA8/fp16 buffer. Split out of the decode so the seek run-up can skip it.
    fn convert_frame(&mut self, frame: &ff::frame::Video) -> Result<Vec<u8>, String> {
        // A hardware decode leaves the frame on the GPU (VideoToolbox / VAAPI
        // surface) — pull it to a CPU NV12/P010 frame before conversion; software
        // frames pass straight through.
        let (rgba, _, _) = match super::hw::transfer_if_hw(frame)? {
            Some(sw) => self.conv.convert(&sw)?,
            None => self.conv.convert(frame)?,
        };
        self.dovi = if self.allow_dovi && self.conv.output_format() == PixelFormat::P010 {
            if let Some(el) = &mut self.layer {
                el.pair(frame).map(Arc::new)
            } else {
                super::dovi::mapping(frame)
                    .filter(|m| !m.has_residual())
                    .map(|mapping| {
                        Arc::new(blaze_color::dovi::Picture {
                            mapping,
                            enhancement: None,
                        })
                    })
            }
        } else {
            self.conv.mapped.take()
        };
        Ok(rgba)
    }

    fn decode_next_raw_inner(&mut self) -> Result<Option<(i64, ff::frame::Video)>, String> {
        let mut decoded = ff::frame::Video::empty();
        loop {
            let mut resized = None;
            if let Some(fields) = &mut self.fields {
                if let Some(ts) = fields
                    .pull(&mut decoded)
                    .map_err(|e| format!("BWDIF output: {e}"))?
                {
                    return Ok(Some((ts, decoded)));
                }
                if fields.draining {
                    resized = self.resized.take();
                    if resized.is_none() {
                        return Ok(None);
                    }
                    self.fields = None;
                }
            }
            let ts = if let Some((ts, picture)) = resized {
                decoded = picture;
                ts
            } else if let Some(ts) = self.decode_picture(&mut decoded)? {
                ts
            } else if let Some(fields) = &mut self.fields {
                fields.finish().map_err(|e| format!("BWDIF drain: {e}"))?;
                continue;
            } else {
                return Ok(None);
            };
            // Progressive playback keeps its original path, including
            // hardware surfaces skipped without readback during seek run-up.
            if !self.deinterlace || (self.fields.is_none() && !decoded.is_interlaced()) {
                return Ok(Some((ts, decoded)));
            }
            if let Some(sw) = super::hw::transfer_if_hw(&decoded)? {
                decoded = sw;
            }
            if self.fields.is_none() {
                match super::deinterlace::Fields::new(&decoded, self.facts.time_base) {
                    Ok(filter) => self.fields = Some(filter),
                    Err(e) => {
                        // Unsupported pixel format or an incomplete system
                        // FFmpeg installation. Keep the original playable.
                        if diag() {
                            eprintln!("[blaze-video] BWDIF unavailable: {e}");
                        }
                        self.deinterlace = false;
                        return Ok(Some((ts, decoded)));
                    }
                }
            }
            if let Some(fields) = &mut self.fields {
                if !fields.takes(&decoded) {
                    fields.finish().map_err(|e| format!("BWDIF drain: {e}"))?;
                    let waits = std::mem::replace(&mut decoded, ff::frame::Video::empty());
                    self.resized = Some((ts, waits));
                    continue;
                }
                fields
                    .push(&mut decoded, ts)
                    .map_err(|e| format!("BWDIF input: {e}"))?;
            }
        }
    }

    fn decode_picture(&mut self, decoded: &mut ff::frame::Video) -> Result<Option<i64>, String> {
        let mut fed = 0usize;
        let mut bad = 0usize;
        loop {
            if self.decoder.receive_frame(decoded).is_ok() {
                return Ok(Some(self.stamp(decoded.timestamp())));
            }
            if self.eof_sent {
                return Ok(None); // tail fully drained
            }
            if fed >= MAX_PACKETS_PER_FRAME {
                return Err("video stream produced no frame (corrupt input?)".into());
            }
            let read_result = if let Some(stats) = self.stall_stats.as_mut() {
                let t0 = Instant::now();
                let r = super::read_into_reused(&mut self.packet, self.input.ctx());
                let now = Instant::now();
                if let Some(w) = stats.fold(now - t0, now) {
                    eprintln!(
                        "[blaze-video] demux stall diag: {:.1}s — {} reads, avg {:.1}ms max {:.1}ms, >20ms={} >40ms={}",
                        w.secs, w.reads, w.avg_ms, w.max_ms, w.over_20, w.over_40
                    );
                }
                r
            } else {
                super::read_into_reused(&mut self.packet, self.input.ctx())
            };
            let read_result = match read_result {
                Err(e) => match self.damage.ends(&e) {
                    Some(false) => continue,
                    Some(true) => Err(ff::Error::Eof),
                    None => Err(e),
                },
                ok => ok,
            };
            match read_result {
                Ok(()) => {
                    self.damage.misses = 0;
                    if let Some(el) = &mut self.layer {
                        if Some(self.packet.stream()) == el.index {
                            el.feed(Some(&self.packet));
                            fed += 1;
                            continue;
                        }
                        if self.packet.stream() == self.facts.index {
                            if el.index.is_none() {
                                el.embedded(&self.packet);
                            }
                            el.delayed.push_back(std::mem::replace(
                                &mut self.packet,
                                ff::Packet::empty(),
                            ));
                            if el.delayed.len() <= super::dovi::layer::LOOKAHEAD {
                                continue;
                            }
                            self.packet = el.delayed.pop_front().unwrap();
                        }
                    }
                    if self.packet.stream() == self.facts.index {
                        fed += 1;
                        if self.decoder.send_packet(&self.packet).is_err() {
                            // A damaged packet is skipped, not fatal — but a
                            // stream that's ALL damage is.
                            bad += 1;
                            if bad >= MAX_BAD_PACKETS {
                                return Err("video stream is unreadable (corrupt input)".into());
                            }
                        }
                    }
                }
                Err(ff::Error::Eof) => {
                    if let Some(el) = &mut self.layer {
                        if let Some(last) = el.delayed.pop_front() {
                            let _ = self.decoder.send_packet(&last);
                            continue;
                        }
                        el.feed(None);
                    }
                    let _ = self.decoder.send_eof();
                    self.eof_sent = true;
                }
                Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => {}
                Err(e) => return Err(format!("FFmpeg read: {e}")),
            }
        }
    }

    /// A frame's PTS in stream units, synthesized deterministically (previous +
    /// one frame interval) when the container carries none.
    fn stamp(&mut self, ts: Option<i64>) -> i64 {
        let v = ts
            .map(|ts| ts.saturating_mul(self.ticks_per_unit))
            .unwrap_or_else(|| {
                let step = if self.facts.fps > 0.0 {
                    self.facts
                        .duration_to_pts(Duration::from_secs_f64(1.0 / self.facts.fps))
                        .max(1)
                } else {
                    1
                };
                self.last_ts.saturating_add(step)
            });
        self.last_ts = v;
        self.damage.came = true;
        v
    }

    /// The forward-decode budget ([`FORWARD_DECODE_MAX`]) in stream units.
    fn forward_decode_max_units(&self) -> i64 {
        self.facts.duration_to_pts(FORWARD_DECODE_MAX)
    }

    /// In-place keyframe seek to `target_units`: demuxer to a keyframe ≤ target,
    /// decoder flushed, EOS/parked state cleared.
    fn seek_to_keyframe(&mut self, target_units: i64) -> Result<(), String> {
        let rc = self.input.seek_playback(
            self.facts.index as i32,
            target_units.div_euclid(self.ticks_per_unit),
            OP_DEADLINE,
        );
        if rc < 0 {
            eprintln!("[blaze-video] seek failed: {}", ff::Error::from(rc));
            return Err("Blaze can't jump to that place in this video".into());
        }
        super::hw::flush_video(&mut self.decoder);
        if let Some(el) = &mut self.layer {
            el.flush();
        }
        self.dovi = None;
        self.fields = None;
        self.resized = None;
        self.eof_sent = false;
        self.parked = false;
        Ok(())
    }
}

/// The FFmpeg backend on the shared credit/seek loop (task #130, plan §4). The
/// `Reader`'s free functions and fields become the trait's ~9-operation seam; the
/// loop machinery lives once in [`crate::video_producer_loop`].
impl VideoProducerBackend for Reader {
    /// An owned libav frame — a hardware surface when hwaccel is on, pulled to CPU
    /// in [`convert`](Self::convert).
    type Raw = ff::frame::Video;

    fn read_frame(&mut self) -> Result<Option<(i64, Vec<u8>)>, String> {
        // Serve the negotiation-primed first frame ahead of any fresh decode (task
        // #91 Phase 2); a seek already reset this to `NeedRead`.
        match std::mem::replace(&mut self.initial, InitialState::NeedRead) {
            InitialState::Ready { ts, pixels } => return Ok(Some((ts, pixels))),
            InitialState::Eos => {
                self.parked = true;
                return Ok(None);
            }
            InitialState::NeedRead => {}
        }
        match self.next_frame()? {
            Some(frame) => Ok(Some(frame)),
            None => {
                // Park (don't exit): a later SeekTo replays/rewinds in place.
                self.parked = true;
                Ok(None)
            }
        }
    }

    fn decode_raw(&mut self) -> Result<Option<(i64, ff::frame::Video)>, String> {
        match self.decode_next_raw()? {
            Some(frame) => Ok(Some(frame)),
            None => {
                self.parked = true;
                Ok(None)
            }
        }
    }

    fn convert(&mut self, raw: ff::frame::Video) -> Result<Vec<u8>, String> {
        self.convert_frame(&raw)
    }

    /// A seek target `Duration` in this stream's PTS units (the landing bar),
    /// relative to the same origin/start-time base `last_ts` uses — so the two are
    /// directly comparable for the forward-hop decision.
    fn target_units(&self, target: Duration) -> i64 {
        let base = self.origin.or(self.facts.start_time).unwrap_or(0);
        base.saturating_add(self.facts.duration_to_pts(target))
    }

    /// Whether a seek to `target_units` should **decode forward** from the current
    /// position instead of seeking to a keyframe: only a *forward* hop within the
    /// budget, and not while parked/drained (where there's nothing to decode
    /// forward from). Backward and far seeks return `false` → keyframe seek.
    fn can_decode_forward(&self, target_units: i64) -> bool {
        !self.parked
            && !self.eof_sent
            && target_units > self.last_ts
            && target_units - self.last_ts <= self.forward_decode_max_units()
    }

    fn seek_starts(&self, target: i64) -> (i64, Option<i64>) {
        if !self.needs_seek_lead {
            return (target, None);
        }
        // Retry once for longer GOPs only when the first decoded frame was late.
        let base = self.target_units(Duration::ZERO);
        let start = self.facts.mpeg_seek_start(base, target, 1250);
        let retry = self.facts.mpeg_seek_start(base, target, 5250);
        (start, (retry < start).then_some(retry))
    }

    fn seek(&mut self, target_units: i64) -> Result<(), String> {
        // `seek_to_keyframe` clears EOS/parked; also drop any primed frame (a seek
        // before the first credit invalidates it — plan §5.1).
        self.initial = InitialState::NeedRead;
        self.seek_to_keyframe(target_units)
    }

    fn invalidate_primed(&mut self) {
        self.initial = InitialState::NeedRead;
    }

    fn hurry(&mut self, on: bool) {
        // An enhancement layer's pictures belong to its own frames: all or none.
        let skip = on && self.layer.is_none();
        self.decoder.skip_frame(if skip {
            ff::Discard::NonReference
        } else {
            ff::Discard::Default
        });
    }

    fn is_parked(&self) -> bool {
        self.parked
    }

    fn anchor_origin_seek(&mut self, target_units: i64, target: Duration) {
        self.origin
            .get_or_insert(target_units - self.facts.duration_to_pts(target));
    }

    fn anchor_origin_seq(&mut self, ts: i64) {
        self.origin.get_or_insert(ts);
    }

    /// Assemble the protocol frame for a converted pixel buffer at `ts`.
    fn make_frame(
        &mut self,
        session_id: VideoSessionId,
        gen: SeekGeneration,
        ts: i64,
        pixels: Vec<u8>,
    ) -> VideoFrame {
        let (w, h) = self.conv.display_dims();
        let format = self.conv.output_format();
        let mut color = match format {
            // Planar NV12/P010 (task #91 Phase 2): pixels are raw YUV — the renderer
            // applies matrix + range + transfer + primaries in-shader exactly once.
            PixelFormat::Nv12 | PixelFormat::P010 => {
                super::color::video_color_info_planar(&self.conv.source_color(), self.hdr_peak)
            }
            // fp16 scene-linear scRGB (plan §9): the transform is passthrough
            // (linearization + primaries already applied); `peak` rides the
            // running max so SDR presentation tone-maps like HDR stills do.
            PixelFormat::Rgba16F => {
                let sc = self.conv.source_color();
                VideoColorInfo {
                    dovi: None,
                    transform: crate::ColorTransform::srgb(),
                    cicp: Some((sc.primaries, sc.transfer, sc.matrix)),
                    full_range: true,
                    yuv_matrix: super::color::yuv_matrix(sc.matrix),
                    // fp16 path: pixels are already scene-linear scRGB; transfer inert.
                    transfer: crate::VideoTransfer::SrgbLike,
                    // Metadata-driven peak (task #91 Phase 2 §2D) — no longer the
                    // per-frame running-max (`conv.peak()`, R11).
                    peak: self.hdr_peak,
                }
            }
            _ => self
                .color
                .get_or_insert_with(|| {
                    super::color::video_color_info_rgb(&self.conv.source_color())
                })
                .clone(),
        };
        if let Some(picture) = self.dovi.take() {
            if format == PixelFormat::P010 {
                color.transfer = crate::VideoTransfer::Pq;
                color.transform = crate::ColorTransform::from_cicp(9, 8, 0, true);
            }
            let peak = crate::color::pq_to_scrgb(picture.mapping.rows[6][3]);
            color.peak = if peak > 1. { peak } else { self.hdr_peak };
            color.dovi = Some(picture);
        }
        let origin = self.origin.unwrap_or(0);
        VideoFrame {
            session_id,
            seek_generation: gen,
            pts: self.facts.pts_to_duration(ts.saturating_sub(origin)),
            width: w,
            height: h,
            format,
            pixels,
            color,
        }
    }

    fn seek_diag(
        &self,
        forward: bool,
        runup: u32,
        demux: Duration,
        total: Duration,
        target: Duration,
    ) {
        if diag() {
            eprintln!(
                "[blaze-video] seek target={:.2}s mode={} demux={}ms runup={} frames total={}ms",
                target.as_secs_f64(),
                if forward { "forward" } else { "keyframe" },
                demux.as_millis(),
                runup,
                total.as_millis(),
            );
        }
    }
}

#[cfg(all(test, feature = "ffvideo"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    const SID: VideoSessionId = VideoSessionId(42);
    const GEN: SeekGeneration = SeekGeneration::FIRST;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name)
    }

    fn spawn(path: std::path::PathBuf) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        spawn_input(VideoInput::Path(path))
    }

    fn spawn_input(input: VideoInput) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        spawn_input_opts(input, crate::VideoProducerOptions::default())
    }

    fn spawn_input_opts(
        input: VideoInput,
        options: crate::VideoProducerOptions,
    ) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        spawn_fitted(input, None, options)
    }

    fn spawn_fitted(
        input: VideoInput,
        fit: Option<FitBox>,
        options: crate::VideoProducerOptions,
    ) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        let (events_tx, events_rx) = channel();
        let (msgs_tx, msgs_rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || {
            run_ff_video_producer(&input, fit, SID, GEN, events_tx, msgs_rx, cancel, options);
        });
        (msgs_tx, events_rx)
    }

    /// Drain frames to ~30 s of media at the given producer options and report
    /// `media/wall` (real-time multiple) + fps. The 0D margin metric (task #91:
    /// >~1.5× = comfortable headroom). Returns `(real_time_multiple, first_format)`.
    fn throughput_trace(
        input: VideoInput,
        options: crate::VideoProducerOptions,
        label: &str,
    ) -> (f64, Option<PixelFormat>) {
        let t_open = Instant::now();
        let (msgs, events) = spawn_input_opts(input, options);
        match events
            .recv_timeout(Duration::from_secs(20))
            .expect("opened")
        {
            VideoProducerEvent::Opened { width, height, .. } => {
                eprintln!(
                    "[0d {label}] open+probe {:?} — {width}x{height}",
                    t_open.elapsed()
                );
            }
            other => panic!("expected Opened, got {other:?}"),
        }
        const PIPELINE: usize = 6; // credits outstanding (mimics the session's ring)
        const TARGET: Duration = Duration::from_secs(30);
        for _ in 0..PIPELINE {
            msgs.send(VideoProducerMsg::Credit).unwrap();
        }
        let t = Instant::now();
        let (mut frames, mut last_pts, mut fmt) = (0u64, Duration::ZERO, None);
        loop {
            match events.recv_timeout(Duration::from_secs(20)) {
                Ok(VideoProducerEvent::Frame(f)) => {
                    frames += 1;
                    last_pts = f.pts;
                    fmt.get_or_insert(f.format);
                    let _ = msgs.send(VideoProducerMsg::Credit); // refill the ring
                    if f.pts >= TARGET {
                        break;
                    }
                }
                Ok(VideoProducerEvent::EndOfStream { .. }) => break,
                Ok(_) => {}
                Err(_) => {
                    eprintln!("[0d {label}] STALLED after {frames} frames / {last_pts:?}");
                    break;
                }
            }
        }
        let wall = t.elapsed().as_secs_f64();
        let media = last_pts.as_secs_f64();
        let rt = media / wall.max(1e-6);
        eprintln!(
            "[0d {label}] {frames} frames = {media:.1}s media in {wall:.2}s wall → {rt:.2}x real-time, {:.1} fps ({:?})",
            frames as f64 / wall.max(1e-6),
            fmt,
        );
        let _ = msgs.send(VideoProducerMsg::Stop);
        (rt, fmt)
    }

    /// #133 leak probe: play `PB_LEAK_CLIP` at REALTIME pacing (credits granted
    /// on a media-clock schedule, like the session) with the audio decoder
    /// reading alongside — the shape of a real long watch — and print this
    /// process's RSS every 10 s. A leak proportional to playback shows as a
    /// monotonic climb; the two 64 MiB rings + decode pipeline should plateau.
    /// `PB_LEAK_CLIP=/path PB_LEAK_SECS=90 cargo test -p blaze-decode --features \
    ///   ffvideo leak_probe -- --nocapture --ignored`
    #[test]
    #[ignore = "diagnostic — needs PB_LEAK_CLIP"]
    fn leak_probe_realtime_play_holds_rss_flat() {
        let Ok(clip) = std::env::var("PB_LEAK_CLIP") else {
            eprintln!("skipping: set PB_LEAK_CLIP to a long local/network clip");
            return;
        };
        let secs: u64 = std::env::var("PB_LEAK_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(90);
        let rss_mb = || -> f64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .expect("ps");
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<f64>()
                .unwrap_or(0.0)
                / 1024.0
        };
        let input = VideoInput::Path(clip.clone().into());
        // Audio alongside, reading 4096-frame chunks at its own realtime pace.
        let audio_stop = Arc::new(AtomicBool::new(false));
        let audio_flag = audio_stop.clone();
        let audio_input = input.clone();
        let audio = std::thread::spawn(move || {
            let Ok(mut d) =
                super::super::audio_decoder::FfAudioDecoder::open_capped(&audio_input, 2)
            else {
                eprintln!("[leak] no audio track — video only");
                return;
            };
            let rate = d.rate().max(1) as u64;
            while !audio_flag.load(std::sync::atomic::Ordering::Relaxed) {
                match d.read(4096) {
                    Ok(chunk) if chunk.is_empty() => break,
                    Ok(_) => std::thread::sleep(Duration::from_millis(4096 * 1000 / rate / 2)),
                    Err(_) => break,
                }
            }
        });
        let (msgs, events) = spawn_input_opts(input, crate::VideoProducerOptions::default());
        match events
            .recv_timeout(Duration::from_secs(30))
            .expect("opened")
        {
            VideoProducerEvent::Opened { width, height, .. } => {
                eprintln!("[leak] opened {width}x{height}; RSS {:.0} MB", rss_mb());
            }
            other => panic!("expected Opened, got {other:?}"),
        }
        const PIPELINE: usize = 6;
        for _ in 0..PIPELINE {
            msgs.send(VideoProducerMsg::Credit).unwrap();
        }
        let t0 = Instant::now();
        let mut last_report = Instant::now();
        let mut frames = 0u64;
        let mut baseline: Option<f64> = None;
        while t0.elapsed() < Duration::from_secs(secs) {
            match events.recv_timeout(Duration::from_secs(20)) {
                Ok(VideoProducerEvent::Frame(f)) => {
                    frames += 1;
                    // Realtime pacing: don't out-run the media clock (the
                    // session's credits are demand-driven the same way).
                    let ahead = f.pts.saturating_sub(t0.elapsed());
                    if ahead > Duration::from_millis(250) {
                        std::thread::sleep(ahead - Duration::from_millis(200));
                    }
                    let _ = msgs.send(VideoProducerMsg::Credit);
                }
                Ok(VideoProducerEvent::EndOfStream { .. }) => break,
                Ok(_) => {}
                Err(_) => panic!("producer stalled after {frames} frames"),
            }
            if last_report.elapsed() >= Duration::from_secs(10) {
                last_report = Instant::now();
                let rss = rss_mb();
                let base = *baseline.get_or_insert(rss);
                eprintln!(
                    "[leak] t={:.0}s frames={frames} RSS {:.0} MB (Δ{:+.0} MB)",
                    t0.elapsed().as_secs_f64(),
                    rss,
                    rss - base
                );
            }
        }
        audio_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = msgs.send(VideoProducerMsg::Stop);
        let _ = audio.join();
        let rss = rss_mb();
        eprintln!("[leak] END frames={frames} RSS {:.0} MB", rss);
    }

    /// 0D headless margin trace (plan §6.0D / task #91 Phase 2), **A/B**: the
    /// RGBA/fp16 fallback (pre-Phase-2, CPU convert + R8 threads) vs the planar GPU
    /// color path (P010/NV12, the CPU convert removed). Prints both real-time
    /// multiples so the Phase-2 decode-headroom win is directly visible. Point
    /// `PB_NET_TEST_MKV` at a large clip; run:
    /// `PB_NET_TEST_MKV=/path cargo test -p blaze-decode --features ffvideo \
    ///   net_decode_throughput -- --nocapture --ignored`
    #[test]
    #[ignore = "needs PB_NET_TEST_MKV pointing at a large (network) container"]
    fn net_decode_throughput() {
        let Ok(path) = std::env::var("PB_NET_TEST_MKV") else {
            eprintln!("skipping: set PB_NET_TEST_MKV to a large (network) container");
            return;
        };
        let mk = || VideoInput::Path(std::path::PathBuf::from(&path));
        let (baseline, _) = throughput_trace(mk(), opts(false, false), "RGBA/fp16");
        let (planar, fmt) = throughput_trace(mk(), opts(true, true), "planar");
        eprintln!(
            "[0d] Phase-2 win: {baseline:.2}x → {planar:.2}x real-time ({:.2}× faster) on {fmt:?}",
            planar / baseline.max(1e-6)
        );
    }

    /// The MF producer's flagship protocol test, ported verbatim: Opened facts,
    /// credit-driven frames with normalized monotonic PTS, EOS at the end.
    #[test]
    fn producer_streams_the_fixture_on_credits_and_reports_eos() {
        let (msgs, events) = spawn(fixture("black_then_color.mp4"));
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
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
        assert!(
            (25..=35).contains(&frames),
            "expected ~30 fixture frames, got {frames}"
        );
    }

    /// In-place seek: the landing frame carries the new generation with
    /// pts ≥ the target; a superseding SeekTo means the older landing never
    /// publishes.
    // A transport seek can land between keyframes or beyond the last
    // keyframe. Exercise the real credit loop with no intervening playback.
    #[test]
    fn m2ts_chapter_jumps_land_within_a_frame_including_back_to_zero() {
        check_chapter_jumps(VideoInput::Path(fixture("seek-gop.m2ts")));
    }

    #[test]
    #[ignore = "set DVD_TEST_ROOT to the authored NTSC disc's VIDEO_TS folder"]
    fn dvd_chapter_jumps_land_within_a_frame_including_back_to_zero() {
        let dir = std::path::PathBuf::from(std::env::var_os("DVD_TEST_ROOT").unwrap());
        let title = blaze_dvd::scan(&dir, || false).unwrap().titles.remove(0);
        check_chapter_jumps(VideoInput::Dvd(Arc::new(title)));
    }

    fn check_chapter_jumps(input: VideoInput) {
        let (msgs, events) = spawn_input(input);
        let receive = || events.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(receive(), VideoProducerEvent::Opened { .. }));
        msgs.send(VideoProducerMsg::Credit).unwrap();
        assert!(matches!(receive(), VideoProducerEvent::Frame(_)));
        for (i, ms) in [5850, 0, 10900, 5000, 100, 9500, 11400, 0]
            .into_iter()
            .enumerate()
        {
            let target = Duration::from_millis(ms);
            let generation = SeekGeneration(i as u64 + 1);
            msgs.send(VideoProducerMsg::SeekTo {
                target,
                generation,
                preview_window: Duration::ZERO,
            })
            .unwrap();
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match receive() {
                VideoProducerEvent::Frame(f) => {
                    assert_eq!(f.seek_generation, generation);
                    assert!(
                        f.pts.abs_diff(target) <= Duration::from_millis(42),
                        "target {target:?}, landed {:?}",
                        f.pts
                    );
                }
                other => panic!("expected frame for {target:?}, got {other:?}"),
            }
        }
        let _ = msgs.send(VideoProducerMsg::Stop);
    }

    #[test]
    fn seek_lands_at_the_target_with_the_new_generation() {
        let (msgs, events) = spawn(fixture("black_then_color.mp4"));
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => assert_eq!(f.pts, Duration::ZERO),
            other => panic!("expected a frame, got {other:?}"),
        }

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

    /// After EOS the producer parks (demuxer open) so a replay/rewind SeekTo
    /// works on the same session — in place, no reopen.
    #[test]
    fn seek_after_eos_replays_from_the_target() {
        let (msgs, events) = spawn(fixture("black_then_color.mp4"));
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        loop {
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Frame(_) => {}
                VideoProducerEvent::EndOfStream { .. } => break,
                other => panic!("unexpected {other:?}"),
            }
        }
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

    /// Drive a fixture to EOS, returning (frames, first-frame check ran).
    fn stream_to_eos(name: &str, expect_dims: (u32, u32)) -> usize {
        let (msgs, events) = spawn(fixture(name));
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { width, height, .. } => {
                assert_eq!((width, height), expect_dims, "{name}: display dims");
            }
            other => panic!("{name}: expected Opened, got {other:?}"),
        }
        let mut frames = 0usize;
        loop {
            msgs.send(VideoProducerMsg::Credit).unwrap();
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Frame(f) => {
                    assert!(f.is_well_formed(), "{name}: malformed frame");
                    assert_eq!((f.width, f.height), expect_dims, "{name}: frame dims");
                    frames += 1;
                }
                VideoProducerEvent::EndOfStream { .. } => break,
                other => panic!("{name}: unexpected {other:?}"),
            }
        }
        frames
    }

    /// The macOS-fallback flagship formats — VP9 and VP8 in WebM (AVFoundation
    /// can't demux the container or decode the codecs) — stream end-to-end
    /// through the FFmpeg producer.
    #[test]
    fn vp9_webm_streams_to_eos() {
        let frames = stream_to_eos("color_vp9.webm", (64, 64));
        assert!((25..=35).contains(&frames), "~30 VP9 frames, got {frames}");
    }

    #[test]
    fn vp8_webm_streams_to_eos() {
        let frames = stream_to_eos("color_vp8.webm", (64, 64));
        assert!((25..=35).contains(&frames), "~30 VP8 frames, got {frames}");
    }

    /// The "MKV commonly wraps H.264" case — the container AVFoundation
    /// refuses around a codec it supports.
    #[test]
    fn h264_mkv_streams_to_eos() {
        let frames = stream_to_eos("black_then_color.mkv", (64, 64));
        assert!((25..=35).contains(&frames), "~30 MKV frames, got {frames}");
    }

    /// A 90° display-matrix clip (portrait phone video) emits upright frames:
    /// the 64×32 coded stream presents as 32×64.
    #[test]
    fn rotated_clip_emits_upright_frames() {
        let frames = stream_to_eos("rotated90.mp4", (32, 64));
        assert!(frames >= 25, "rotated clip decoded {frames} frames");
    }

    /// The shared fp16 HDR contract (plan §9, owner decision #1): a PQ/BT.2020
    /// clip emits scene-linear Rgba16F frames — never tone-mapped RGBA8 — with a
    /// format-aware credit size and a real peak for the SDR tone-map.
    fn assert_hdr_pq_contract(name: &str) {
        let (msgs, events) = spawn(fixture(name));
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened {
                width,
                height,
                frame_bytes,
                ..
            } => {
                assert_eq!((width, height), (64, 64), "{name}");
                assert_eq!(frame_bytes, 64 * 64 * 8, "{name}: fp16 charges 8 bytes/px");
            }
            other => panic!("{name}: expected Opened, got {other:?}"),
        }
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.format, PixelFormat::Rgba16F, "{name}");
                assert!(f.is_well_formed(), "{name}: fp16 geometry/buffer contract");
                assert!(
                    !f.color.transform.enabled,
                    "{name}: scene-linear scRGB is a shader passthrough"
                );
                assert!(f.color.peak >= 1.0, "{name}: peak {}", f.color.peak);
                assert_eq!(
                    f.color.cicp,
                    Some((9, 16, 9)),
                    "{name}: BT.2020 PQ kept verbatim"
                );
                // Spot-check a pixel decodes to finite positive linear light.
                let ch = half::f16::from_le_bytes([f.pixels[0], f.pixels[1]]).to_f32();
                assert!(ch.is_finite() && ch >= 0.0, "{name}: linear R = {ch}");
            }
            other => panic!("{name}: expected a frame, got {other:?}"),
        }
    }

    #[test]
    fn hdr_pq_clip_emits_fp16_scene_linear_frames() {
        assert_hdr_pq_contract("hdr_pq.mp4");
    }

    /// Container parity (macos-video-smoothness §4): the SAME HEVC PQ stream in
    /// **Matroska** carries its HDR metadata identically — MKV is what the Session
    /// route plays on macOS now, so the contract needs an MKV witness, not only MP4.
    #[test]
    fn hdr_pq_mkv_carries_the_same_fp16_contract() {
        assert_hdr_pq_contract("hdr_pq.mkv");
    }

    fn opts(planar: bool, p010: bool) -> crate::VideoProducerOptions {
        crate::VideoProducerOptions {
            planar,
            supports_p010: p010,
            deinterlace: true,
            decoder: crate::DecoderPreference::Auto,
        }
    }

    fn spawn_planar(
        name: &str,
        planar: bool,
        p010: bool,
    ) -> (Sender<VideoProducerMsg>, Receiver<VideoProducerEvent>) {
        spawn_input_opts(VideoInput::Path(fixture(name)), opts(planar, p010))
    }

    /// Drain `Opened`, request one credit, return the first `Frame`.
    fn first_frame(
        msgs: &Sender<VideoProducerMsg>,
        events: &Receiver<VideoProducerEvent>,
    ) -> VideoFrame {
        loop {
            match events.recv_timeout(Duration::from_secs(10)).expect("event") {
                VideoProducerEvent::Opened { .. } => msgs.send(VideoProducerMsg::Credit).unwrap(),
                VideoProducerEvent::Frame(f) => return f,
                other => panic!("expected Opened/Frame, got {other:?}"),
            }
        }
    }

    #[test]
    fn ffmpeg_exact_motion_frames() {
        for (kind, transfer, codes) in [
            (
                "pq",
                crate::VideoTransfer::Pq,
                [64, 509, 573, 636, 723, 855],
            ),
            (
                "hlg",
                crate::VideoTransfer::Hlg,
                [64, 499, 616, 721, 816, 940],
            ),
        ] {
            for ext in [".mkv", ".mp4", "-4k.mp4"] {
                let name = format!("{kind}-motion{ext}");
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../scripts/hdr")
                    .join(&name);
                let (msgs, events) = spawn_input_opts(VideoInput::Path(path), opts(true, true));
                let frame = first_frame(&msgs, &events);
                assert_eq!(frame.format, PixelFormat::P010);
                assert_eq!(frame.color.transfer, transfer);
                assert!(!frame.color.full_range);
                let w = frame.width as usize;
                let y = frame.height as usize / 2;
                for (i, code) in codes.iter().enumerate() {
                    let pos = 2 * (y * w + w * (2 * i + 1) / 12);
                    let measured =
                        u16::from_le_bytes(frame.pixels[pos..pos + 2].try_into().unwrap()) >> 6;
                    assert_eq!(measured, *code, "{name}, patch {i}");
                }
            }
        }
    }

    /// Same 4K cards and small windows as the Media Foundation regression (#218).
    /// FFmpeg scales the picture before presenting it. Rotation also takes the
    /// linear RGB path, so check all three channels and the order of the patches.
    #[test]
    fn ffmpeg_exact_motion_scaled_and_rotated_pq() {
        for (file, width, height) in [
            ("pq-card-4k.mp4", 1280, 775),
            ("pq-card-4k-rot90.mp4", 540, 960),
        ] {
            let fit = FitBox {
                max_width: width,
                max_height: height,
            };
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/hdr")
                .join(file);
            let input = VideoInput::Path(path);
            let (msgs, events) = spawn_fitted(input, Some(fit), opts(true, true));
            let frame = first_frame(&msgs, &events);
            assert!(frame.is_well_formed());
            let (w, h) = (frame.width as usize, frame.height as usize);
            let rotated = width < height;
            assert_eq!((w, h), if rotated { (540, 960) } else { (1280, 720) });
            for (i, code) in [64u16, 509, 573, 636, 723, 855].into_iter().enumerate() {
                if rotated {
                    assert_eq!(frame.format, PixelFormat::Rgba16F);
                    let row = h - 1 - h * (2 * i + 1) / 12;
                    let offset = 8 * (row * w + w / 2);
                    let expected = crate::color::pq_to_scrgb(f32::from(code - 64) / 876.0);
                    for channel in frame.pixels[offset..offset + 6].chunks_exact(2) {
                        let value = half::f16::from_le_bytes([channel[0], channel[1]]).to_f32();
                        assert!(
                            (value - expected).abs() <= expected * 0.01 + 0.001,
                            "{file} patch {i}: got {value}, expected {expected}"
                        );
                    }
                } else {
                    assert_eq!(frame.format, PixelFormat::P010);
                    assert_eq!(frame.color.transfer, crate::VideoTransfer::Pq);
                    let offset = 2 * ((h / 2) * w + w * (2 * i + 1) / 12);
                    let y =
                        u16::from_le_bytes(frame.pixels[offset..offset + 2].try_into().unwrap());
                    assert_eq!(y >> 6, code, "{file} patch {i}");
                }
            }
        }
    }

    /// Task #91 Phase 2: with the planar path on and P010 supported, an HDR PQ
    /// clip negotiates to **P010** frames (3 bytes/px) carrying the PQ transfer
    /// and a real peak — the raw YUV the GPU shader converts, not a CPU fp16 pack.
    #[test]
    fn planar_hdr_clip_emits_p010_pq() {
        let (msgs, events) = spawn_planar("hdr_pq.mp4", true, true);
        // Opened must already carry the negotiated P010 budget (3 bytes/px).
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { frame_bytes, .. } => {
                assert_eq!(frame_bytes, 64 * 64 * 3, "P010 charges 3 bytes/px");
            }
            other => panic!("expected Opened, got {other:?}"),
        }
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => {
                assert_eq!(f.format, PixelFormat::P010);
                assert!(f.is_well_formed(), "P010 geometry/buffer contract");
                assert_eq!(f.color.transfer, crate::VideoTransfer::Pq);
                assert!(f.color.peak >= 1.0, "HDR peak {}", f.color.peak);
                assert_eq!(f.color.cicp, Some((9, 16, 9)), "BT.2020 PQ kept");
            }
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    /// An HDR clip on an adapter WITHOUT 16-bit-norm falls back to the fp16 RGBA
    /// path (no P010) — the capability gate (Codex Q3).
    #[test]
    fn planar_hdr_falls_back_to_fp16_without_p010_support() {
        let (msgs, events) = spawn_planar("hdr_pq.mp4", true, false);
        let f = first_frame(&msgs, &events);
        assert_eq!(f.format, PixelFormat::Rgba16F, "no P010 support → fp16");
    }

    /// An SDR clip with the planar path on negotiates to **NV12** (raw 8-bit YUV).
    #[test]
    fn planar_sdr_clip_emits_nv12() {
        let (msgs, events) = spawn_planar("black_then_color.mp4", true, true);
        let f = first_frame(&msgs, &events);
        assert_eq!(f.format, PixelFormat::Nv12);
        assert!(f.is_well_formed());
        assert!(!f.color.transfer.is_hdr(), "SDR transfer");
    }

    /// A rotated clip keeps the RGBA (parallel-convert) path — planar rotation is
    /// handled in geometry as a follow-on; v1 gates it out (Codex P1: the
    /// performant fallback stays, never demoted to serial).
    #[test]
    fn planar_rotated_clip_falls_back_to_rgba() {
        let (msgs, events) = spawn_planar("rotated90.mp4", true, true);
        let f = first_frame(&msgs, &events);
        assert!(
            !f.format.is_planar_video(),
            "rotated clip must not take the planar path, got {:?}",
            f.format
        );
    }

    /// Planar OFF (the default / `PB_VIDEO_NO_PLANAR`) preserves the pre-Phase-2
    /// behavior: the HDR clip still emits fp16, and `Opened` fires without priming.
    #[test]
    fn planar_off_emits_rgba_as_before() {
        let (msgs, events) = spawn_planar("hdr_pq.mp4", false, true);
        let f = first_frame(&msgs, &events);
        assert_eq!(f.format, PixelFormat::Rgba16F);
    }

    #[test]
    fn stop_interrupts_a_credit_starved_producer_quickly() {
        let (msgs, events) = spawn(fixture("black_then_color.mp4"));
        let _ = events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened");
        let t0 = Instant::now();
        msgs.send(VideoProducerMsg::Stop).unwrap();
        while events.recv_timeout(Duration::from_secs(10)).is_ok() {}
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "stop must not hang behind backpressure"
        );
    }

    /// `Opened` reports the audio track's presence honestly (plan §7) — the
    /// signal that starts the shell audio sink; silent clips never get one.
    #[test]
    fn opened_reports_audio_presence_honestly() {
        let (_msgs, events) = spawn(fixture("color_with_tone.mp4"));
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { has_audio, .. } => {
                assert!(has_audio, "the tone fixture has an AAC track");
            }
            other => panic!("expected Opened, got {other:?}"),
        }
        let (_msgs, events) = spawn(fixture("black_then_color.mp4"));
        match events
            .recv_timeout(Duration::from_secs(10))
            .expect("opened")
        {
            VideoProducerEvent::Opened { has_audio, .. } => {
                assert!(!has_audio, "the silent fixture reports none");
            }
            other => panic!("expected Opened, got {other:?}"),
        }
    }

    #[test]
    fn a_bad_path_fails_cleanly() {
        let (_msgs, events) = spawn(std::path::PathBuf::from("/nope/missing.mp4"));
        match events.recv_timeout(Duration::from_secs(10)).expect("event") {
            VideoProducerEvent::Failed { session_id, .. } => assert_eq!(session_id, SID),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    /// Archive playback's core claim, ported from the MF suite: stream, seek
    /// (an in-place demuxer seek over the SAME shared bytes — no path
    /// anywhere), from an in-RAM container exactly like a file.
    #[test]
    fn producer_streams_and_seeks_from_in_ram_bytes() {
        let data =
            std::sync::Arc::new(std::fs::read(fixture("black_then_color.mp4")).expect("bytes"));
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
        msgs.send(VideoProducerMsg::Credit).unwrap();
        match events.recv_timeout(Duration::from_secs(10)).expect("frame") {
            VideoProducerEvent::Frame(f) => {
                assert!(f.is_well_formed());
                assert_eq!(f.pts, Duration::ZERO);
            }
            other => panic!("expected a frame, got {other:?}"),
        }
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

    /// Hostile in-RAM bytes fail with a structured error, never a hang/crash.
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

    /// A truncated container either plays what it has or fails — bounded
    /// either way (the watchdog + packet budgets, plan §5/§6).
    #[test]
    fn truncated_bytes_are_bounded() {
        let full = std::fs::read(fixture("black_then_color.mp4")).expect("bytes");
        let cut = std::sync::Arc::new(full[..full.len() / 3].to_vec());
        let (msgs, events) = spawn_input(VideoInput::Bytes {
            data: cut,
            name: "cut.mp4".into(),
        });
        let t0 = Instant::now();
        // Drive it: whatever arrives, keep feeding credits until it terminates.
        let mut done = false;
        while !done && t0.elapsed() < Duration::from_secs(60) {
            let _ = msgs.send(VideoProducerMsg::Credit);
            match events.recv_timeout(Duration::from_secs(30)) {
                Ok(VideoProducerEvent::Frame(_)) | Ok(VideoProducerEvent::Opened { .. }) => {}
                Ok(VideoProducerEvent::Preview(_)) => panic!("preview outside a drag"),
                Ok(VideoProducerEvent::EndOfStream { .. })
                | Ok(VideoProducerEvent::Failed { .. })
                | Err(_) => done = true,
            }
        }
        assert!(done, "truncated input must terminate, not spin");
    }
}

#[cfg(test)]
mod field_tests {
    use super::*;

    /// One unbroken decode across an interlaced NTSC concert DVD clock reset. Also seek
    /// back and forth on the same readers, as the playing app does.
    #[test]
    #[ignore = "set BLAZE_DVD_FOLDER and BLAZE_DVD_RESET_MS (R30 Disc 1: 3961925)"]
    fn dvd_local_clock_reset() {
        let root = std::path::PathBuf::from(std::env::var_os("BLAZE_DVD_FOLDER").unwrap());
        let at = Duration::from_millis(
            std::env::var("BLAZE_DVD_RESET_MS")
                .unwrap()
                .parse()
                .unwrap(),
        );
        let title = blaze_dvd::scan(&root, || false).unwrap().titles.remove(0);
        let input = VideoInput::Dvd(Arc::new(title));
        let starts = [
            at - Duration::from_secs(1),
            at + Duration::from_secs(3),
            at - Duration::from_secs(2),
        ];
        for deinterlace in [false, true] {
            let (mut r, _) = Reader::open(
                &input,
                None,
                Arc::new(AtomicBool::new(false)),
                crate::VideoProducerOptions {
                    planar: true,
                    supports_p010: true,
                    deinterlace,
                    decoder: crate::DecoderPreference::Auto,
                },
            )
            .unwrap();
            r.read_frame().unwrap().unwrap();
            let step = if deinterlace { 1501.5 } else { 3003. };
            for start in starts {
                let target = r.target_units(start);
                r.seek(r.seek_starts(target).0).unwrap();
                let mut prev = None;
                for _ in 0..500 {
                    let ts = r.read_frame().unwrap().expect("early end at layer break").0;
                    if let Some(old) = prev {
                        assert!(
                            ((ts - old) as f64 - step).abs() <= 1.,
                            "deinterlace={deinterlace}, {old} → {ts}"
                        );
                    } else {
                        assert!(ts <= target + 3003, "missed seek at {start:?}");
                    }
                    prev = Some(ts);
                    if ts >= target + 270_000 {
                        break;
                    }
                }
                assert!(prev.unwrap() >= target + 270_000);
            }
        }
        let details = crate::ff_probe_video_details(&input, 1).unwrap();
        assert!(!details.tracks.audio.tracks.is_empty());
        for track in &details.tracks.audio.tracks {
            let Some(crate::TrackLocator::FfStream(key)) = details.tracks.locator(track.id) else {
                panic!()
            };
            let mut audio = crate::FfAudioDecoder::open_track(&input, 2, Some(*key)).unwrap();
            assert_eq!(audio.stream_index(), *key);
            for start in starts {
                audio.seek(start).unwrap();
                let frames = audio.rate() as usize / 100;
                // The first read after a seek can start at an audio packet
                // boundary. From there, 10 ms of samples must advance the
                // clock by 10 ms, including the packet across the break.
                let mut expected = None;
                for _ in 0..300 {
                    let samples = audio.read(frames).unwrap();
                    assert_eq!(samples.len(), frames * audio.channels() as usize);
                    let actual = audio.position();
                    if let Some(t) = expected {
                        assert!(
                            actual.abs_diff(t) < Duration::from_millis(1),
                            "mix {key:x}, {actual:?} expected {t:?}"
                        );
                    } else {
                        assert!(actual.abs_diff(start) < Duration::from_millis(45));
                    }
                    expected = Some(actual + Duration::from_millis(10));
                }
            }
        }
    }

    fn open() -> Reader {
        fixture_reader("fields.mpg", true)
    }

    fn fixture_reader(name: &str, deinterlace: bool) -> Reader {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video")
            .join(name);
        Reader::open(
            &VideoInput::Path(path),
            None,
            Arc::new(AtomicBool::new(false)),
            crate::VideoProducerOptions {
                deinterlace,
                decoder: crate::DecoderPreference::Auto,
                ..Default::default()
            },
        )
        .unwrap()
        .0
    }

    #[test]
    fn auto_deinterlace_outputs_both_fields_and_drains_the_last_picture() {
        let mut reader = open();
        let mut samples = Vec::new();
        while let Some((stamp, frame)) = reader.decode_raw().unwrap() {
            samples.push((stamp, frame.is_interlaced()));
        }
        assert_eq!(samples.len(), 24);
        for (n, &(stamp, interlaced)) in samples.iter().enumerate() {
            assert!(!interlaced);
            assert!((2 * (stamp - samples[0].0) - n as i64 * 3003).abs() <= 1);
        }
    }

    #[test]
    fn coarse_avi_clock_keeps_both_fields_distinct() {
        let mut reader = fixture_reader("fields-bff.avi", true);
        for _ in 0..2 {
            let mut first = None;
            for n in 0..24 {
                let (ts, _) = reader.read_frame().unwrap().unwrap();
                let delta = ts - *first.get_or_insert(ts);
                let time = reader.facts.pts_to_duration(delta);
                assert_eq!(time, Duration::from_secs_f64(n as f64 * 1001.0 / 60000.0));
            }
            assert!(reader.read_frame().unwrap().is_none());
            reader.seek(0).unwrap();
        }
    }

    #[test]
    fn off_preserves_the_original_pictures() {
        let mut reader = fixture_reader("fields.mpg", false);
        for _ in 0..12 {
            assert!(reader.decode_raw().unwrap().unwrap().1.is_interlaced());
        }
        assert!(reader.decode_raw().unwrap().is_none());
        assert!(reader.fields.is_none());
    }

    #[test]
    fn seek_drops_pending_fields_and_can_replay_after_drain() {
        let mut reader = open();
        let (first, pixels) = reader.read_frame().unwrap().unwrap();
        // The second field of the first picture is still in the graph.
        reader.seek(0).unwrap();
        assert!(reader.fields.is_none());
        let (time, image) = reader.read_frame().unwrap().unwrap();
        assert_eq!(time, first);
        assert!(image == pixels);
        while reader.read_frame().unwrap().is_some() {}
        reader.seek(0).unwrap();
        let (time, image) = reader.read_frame().unwrap().unwrap();
        assert_eq!(time, first);
        assert!(image == pixels);
    }

    /// Exercise the playback reader itself, including its primed planar output
    /// and the seek run-up. Use a DVD with a stable cadence around 90 seconds.
    #[test]
    #[ignore = "set BLAZE_DVD_FOLDER and BLAZE_DVD_SCAN=interlaced or progressive"]
    fn dvd_local_deinterlace() {
        let root = std::path::PathBuf::from(std::env::var_os("BLAZE_DVD_FOLDER").unwrap());
        let interlaced = match std::env::var("BLAZE_DVD_SCAN").unwrap().as_str() {
            "interlaced" => true,
            "progressive" => false,
            _ => panic!("expected interlaced or progressive"),
        };
        let disc = blaze_dvd::scan(&root, || false).unwrap();
        let title = disc.titles.into_iter().max_by_key(|t| t.duration).unwrap();
        let mut parts = title.clock_parts().to_vec();
        if parts.is_empty() {
            parts.push((Duration::ZERO, Arc::new(title)));
        }
        for (start, part) in parts {
            let input = VideoInput::Dvd(part);
            let mut readers = [false, true].map(|deinterlace| {
                let (mut reader, _) = Reader::open(
                    &input,
                    None,
                    Arc::new(AtomicBool::new(false)),
                    crate::VideoProducerOptions {
                        planar: true,
                        supports_p010: true,
                        deinterlace,
                        decoder: crate::DecoderPreference::Auto,
                    },
                )
                .unwrap();
                assert!(reader.read_frame().unwrap().is_some());
                let target = reader.target_units(Duration::from_secs(90));
                reader.seek(reader.seek_starts(target).0).unwrap();

                reader
            });
            let [off, auto] = &mut readers;
            // A seek can land on a second field. Align to the first original
            // picture at/after the target before comparing the two clocks.
            let target = off.target_units(Duration::from_secs(90));
            let mut original = off.read_frame().unwrap().unwrap();
            while original.0 < target {
                original = off.read_frame().unwrap().unwrap();
            }
            let mut output = auto.read_frame().unwrap().unwrap();
            while output.0 < original.0 {
                output = auto.read_frame().unwrap().unwrap();
            }
            let mut timings = [Vec::new(), Vec::new()];
            for _ in 0..180 {
                assert_eq!(output.0, original.0);
                let before = Instant::now();
                let next = off.read_frame().unwrap().unwrap();
                timings[0].push(before.elapsed());
                let before = Instant::now();
                if interlaced {
                    let (second, _) = auto.read_frame().unwrap().unwrap();
                    assert!(((second - output.0) * 2 - (next.0 - output.0)).abs() <= 1);
                } else {
                    assert!(output.1 == original.1, "changed progressive picture");
                }
                output = auto.read_frame().unwrap().unwrap();
                timings[1].push(before.elapsed());
                original = next;
            }
            assert_eq!(auto.fields.is_some(), interlaced);
            assert!(off.fields.is_none());
            for (label, mut samples) in ["Off", "Auto"].into_iter().zip(timings) {
                samples.sort();
                eprintln!(
                    "part {start:?} {label} per source picture p50/p95/p99 {:?}/{:?}/{:?}",
                    samples[90], samples[171], samples[178]
                );
            }
        }
    }
}

/// Windows runs this too: its trimmed FFmpeg carries the HEVC decoder for
/// the Dolby Vision route.
#[cfg(test)]
mod dovi_tests {
    use super::*;

    fn opts(planar: bool, p010: bool) -> crate::VideoProducerOptions {
        crate::VideoProducerOptions {
            planar,
            supports_p010: p010,
            deinterlace: true,
            decoder: crate::DecoderPreference::Auto,
        }
    }

    /// Where pictures and sound land after jumps, in each film of a folder: `OLD_FILMS=folder`.
    #[cfg(feature = "ffvideo")]
    #[test]
    #[ignore = "set OLD_FILMS to a folder with films"]
    fn jumps_in_the_films_of_a_folder() {
        let folder = std::env::var_os("OLD_FILMS").unwrap();
        let mut films: Vec<_> = (std::fs::read_dir(folder).unwrap())
            .map(|f| f.unwrap().path())
            .collect();
        films.sort();
        for film in films {
            let name = film.file_name().unwrap().to_string_lossy().into_owned();
            let input = VideoInput::Path(film);
            let never = Arc::new(AtomicBool::new(false));
            let Ok((mut reader, about)) = Reader::open(&input, None, never, opts(false, false))
            else {
                println!("{name}: not a film");
                continue;
            };
            let long = about.duration.unwrap_or_default().as_secs_f64();
            let mut sound = crate::FfAudioDecoder::open(&input).ok();
            for part in [0.1, 0.9, 0.3, 0.8, 0.5, 0.7, 0.05, 0.95, 0.6] {
                let to = Duration::from_secs_f64(long * part);
                let begun = Instant::now();
                let target = reader.target_units(to);
                let (mut first, mut count, mut at) = (None, 0, None);
                let went = reader.seek(reader.seek_starts(target).0);
                while let Ok(Some((units, _))) = reader.read_frame() {
                    (first, count, at) = (first.or(Some(units)), count + 1, Some(units));
                    if units >= target {
                        break;
                    }
                }
                let (zero, one) = (
                    reader.target_units(Duration::ZERO),
                    reader.facts.duration_to_pts(Duration::from_secs(1)),
                );
                let secs =
                    |units: Option<i64>| units.map_or(-1.0, |u| (u - zero) as f64 / one as f64);
                let heard = sound.as_mut().map(|s| match s.seek(to) {
                    Ok(_) => format!(
                        "{:.2} ({} samples)",
                        s.position().as_secs_f64(),
                        s.read(480).map_or(0, |s| s.len())
                    ),
                    Err(e) => format!("{e:?}"),
                });
                println!(
                    "{name}: to {:.1}: {went:?}, from {:.1} in {count} pictures to {:.1}, {} ms, sound {heard:?}",
                    to.as_secs_f64(),
                    secs(first),
                    secs(at),
                    begun.elapsed().as_millis(),
                );
            }
        }
    }

    /// FFmpeg calls the cut "invalid data". All that came before it is shown, and then it's the end.
    #[cfg(feature = "ffvideo")]
    #[test]
    fn a_film_that_breaks_off_plays_up_to_there() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/breaks-off.rm");
        let input = VideoInput::Path(path);
        let never = Arc::new(AtomicBool::new(false));
        let (mut reader, _) = Reader::open(&input, None, never, opts(false, false)).unwrap();
        let mut pictures = 0;
        while reader.read_frame().unwrap().is_some() {
            pictures += 1;
            assert!(pictures < 100);
        }
        assert!((18..30).contains(&pictures), "{pictures}");
        let mut sound = crate::FfAudioDecoder::open(&input).unwrap();
        let mut count = 0;
        while !sound.at_eof() {
            count += sound.read(4096).unwrap().len();
        }
        let long = count as f32 / f32::from(sound.channels()) / sound.rate() as f32;
        assert!((1.0..2.0).contains(&long), "{long} s");
    }

    // With one picture left in the 30-frame HEVC fixture, VideoToolbox
    // can return frame 30 immediately after a seek to frame 1.
    #[test]
    fn hevc_backward_seek_discards_reordered_pictures() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/video/hdr_pq.mp4");
        let (mut reader, _) = Reader::open(
            &VideoInput::Path(path),
            None,
            Arc::new(AtomicBool::new(false)),
            opts(true, true),
        )
        .unwrap();
        let first = reader.read_frame().unwrap().unwrap().0;
        for _ in 1..29 {
            reader.decode_raw().unwrap().unwrap();
        }
        reader.seek(first).unwrap();
        let landed = reader.read_frame().unwrap().unwrap().0;
        assert_eq!(landed, first);
    }

    /// The real producer, after hardware decode, including reordered frames.
    #[test]
    #[ignore = "set PB_DOVI_TEST to an HEVC DoVi movie and BLAZE_DV_KIND to single or dual"]
    fn dovi_local_playback() {
        let path = std::path::PathBuf::from(std::env::var_os("PB_DOVI_TEST").unwrap());
        let dual = std::env::var("BLAZE_DV_KIND").as_deref() == Ok("dual");
        let input = VideoInput::Path(path);
        #[cfg(windows)]
        {
            // What routing a Dolby Vision file to this reader costs on Windows.
            let t = std::time::Instant::now();
            let found = crate::ff_probe_tracks_dovi(&input, 1).map(|(_, d)| d);
            eprintln!("probe {:?} {found:?}", t.elapsed());
            let t = std::time::Instant::now();
            let header = crate::ff_dovi_header_summary(&input);
            eprintln!("header {:?} {header:?}", t.elapsed());
        }
        let (mut reader, _) = Reader::open(
            &input,
            None,
            Arc::new(AtomicBool::new(false)),
            opts(true, true),
        )
        .unwrap();
        let start = std::time::Instant::now();
        let mut count = 0;
        let mut mapped = 0;
        let n = std::env::var("BLAZE_DV_FRAMES")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(48)
            .clamp(1, 10000);
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let t = std::time::Instant::now();
            let Some((ts, px)) = reader.read_frame().unwrap() else {
                break;
            };
            let f = reader.make_frame(VideoSessionId(1), SeekGeneration::FIRST, ts, px);
            assert_eq!(f.format, PixelFormat::P010);
            times.push(t.elapsed().as_micros());
            count += 1;
            if f.color
                .dovi
                .as_ref()
                .is_some_and(|p| p.enhancement.is_some() == dual)
            {
                mapped += 1;
            }
        }
        eprintln!(
            "mapped {mapped}/{count} dual={dual} after {:?} hw={} threads={}",
            start.elapsed(),
            super::super::hw::is_hw_frame(reader.decoder.format()),
            reader.decoder.threading().count
        );
        assert!(count > 0);
        times.sort_unstable();
        eprintln!(
            "frame µs p50={} p95={} p99={}",
            times[count / 2],
            times[count * 95 / 100],
            times[count * 99 / 100]
        );
        assert_eq!(
            mapped,
            if super::super::dovi::enabled() {
                count
            } else {
                0
            }
        );
    }

    /// A drive that's torn away in the middle. That's an error, and not the end of the film (2026-12-30).
    #[test]
    fn a_film_that_cant_be_read_any_further_isnt_over() {
        let dir = std::env::temp_dir().join(format!("blaze-torn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/video");
        let films = [
            "longgop.mkv",
            "shortgop.mkv",
            "seek-gop.m2ts",
            "disc-still.m2ts",
            "fields.mpg",
            "fields-bff.avi",
            "deep_seek_black_lead.mp4",
        ];
        let ends = films.map(|name| {
            let (stem, ending) = name.rsplit_once('.').unwrap();
            let torn = dir.join(format!("{stem}.torn.{ending}"));
            std::fs::copy(fixtures.join(name), &torn).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let film = Reader::open(&VideoInput::Path(torn), None, stop, Default::default());
            let end = film.and_then(|(mut film, _)| loop {
                if film.read_frame()?.is_none() {
                    break Ok(());
                }
            });
            (name, end)
        });
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ends.iter().all(|(_, end)| end.is_err()), "{ends:#?}");
    }
}
