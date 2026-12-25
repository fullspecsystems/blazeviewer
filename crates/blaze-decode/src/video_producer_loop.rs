//! The shared video-producer credit/seek/select loop (task #130, plan §4).
//!
//! Both platform producers — Media Foundation (`mf_video_producer`) and FFmpeg
//! (`ffmpeg::video_producer`) — used to carry their own ~180-line copy of the same
//! hand-rolled loop: absorb messages (block only when idle), land a pending seek
//! (keyframe/recreate ≤ target, then decode forward discarding the run-up, watching
//! for a superseding `SeekTo`), and spend one credit on the next sequential frame.
//! The two copies were character-for-character identical apart from a ~9-operation
//! reader seam. That seam is [`VideoProducerBackend`]; this module owns the one loop.
//!
//! The loop is deliberately unaware of Media Foundation, libav, pixel formats, HDR,
//! and hardware decode — every backend-specific decision lives behind the trait, so
//! the credit/generation/seek-epoch *protocol* (the part the `VideoSession` and the
//! producer integration tests pin) can't drift between platforms. It is monomorphized
//! per backend (`run<B>`, not `dyn`): both backends own `!Send` COM/libav handles on
//! their own thread, and the associated `Raw` type rules out a trait object anyway.
//!
//! **Safety model (plan §3):** this is a behavioural refactor, not a byte-preserving
//! move, so the primary net is the deterministic [`mock`](tests) test in this file —
//! a fake backend drives the loop with no real decoder and no video file, asserting
//! the emitted `VideoProducerEvent` sequence *and* the backend call order. The
//! secondary net is each producer's existing real-video integration suite, which must
//! pass unchanged.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crate::video::{
    Pace, SeekGeneration, VideoFrame, VideoProducerEvent, VideoProducerMsg, VideoSessionId,
};

/// The reader-sourced facts a backend reports at open, turned into
/// [`VideoProducerEvent::Opened`] by the shared loop. A backend computes these
/// *after* any format negotiation/prime, so `frame_bytes` matches the frames it
/// will actually emit (task 79.10: an NV12/P010 producer must not be credited as
/// if it emitted `w·h·4`).
pub(crate) struct Opened {
    pub duration: Option<Duration>,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    pub frame_bytes: u64,
}

/// The per-backend seam the shared [`run`] loop drives. Every method is the *only*
/// thing that differs between the two producers at that point in the loop (plan §4's
/// differing-operation table). The backend owns its reader/decoder handle, PTS
/// origin, tracked position, park/EOS state, any primed frame, geometry, format, and
/// color; the loop owns only `gen`/`credits`/`pending` and the event channel.
///
/// **Construction is not on the trait.** Each backend has its own `open` (the FFmpeg
/// one takes an interrupt `cancel` flag the MF one has no analog for), constructed on
/// the producer thread by the entry wrapper — never moved across `thread::spawn`,
/// since the handles are `!Send`. `open` returns `(Self, Opened)`; the wrapper hands
/// the backend here. Mandatory teardown (MF's off-thread reader retire) lives in
/// `impl Drop`, so no early return / error / superseded landing can skip it.
/// How far below a seek target a frame's timestamp may fall and still be the frame
/// at the target. Covers container rounding (100 ns in Media Foundation's MP4 times,
/// half a tick in Matroska), and stays far below any real frame interval.
const LANDING_SLACK: Duration = Duration::from_millis(1);

pub(crate) trait VideoProducerBackend {
    /// An owned pre-conversion frame — `ff::frame::Video` (FFmpeg) / `IMFSample`
    /// (MF). Owned so no lifetime entangles the loop and so `run<B>` monomorphizes.
    type Raw;

    /// Decode + convert the next sequential frame: `Ok(Some((ts, pixels)))`,
    /// `Ok(None)` at end-of-stream, `Err` on unrecoverable input. Contract:
    /// - serves any primed/initial frame first (the FFmpeg planar prime), then decodes;
    /// - hides gap ticks internally — only Frame/EOS ever surface;
    /// - updates the backend's tracked position (the forward-hop reference);
    /// - on `Ok(None)` the backend **parks itself** ([`is_parked`](Self::is_parked)
    ///   returns true afterward) — the loop emits `EndOfStream`, never a second one.
    fn read_frame(&mut self) -> Result<Option<(i64, Vec<u8>)>, String>;

    /// Decode the next frame **without converting it** (the seek run-up discards most
    /// of what it decodes, so it must not pay readback + downscale + tone-map on
    /// frames it throws away). Same None=EOS / gap-hidden / position-tracking /
    /// self-park contract as [`read_frame`](Self::read_frame), but never serves the
    /// primed frame — a seek [`invalidate`](Self::invalidate_primed)s it first.
    fn decode_raw(&mut self) -> Result<Option<(i64, Self::Raw)>, String>;

    /// Read back (if a hardware surface) + color-convert one raw frame to output
    /// pixels. **By value** — single-use ownership; the run-up drops the ones it
    /// never converts.
    fn convert(&mut self, raw: Self::Raw) -> Result<Vec<u8>, String>;

    /// A seek target `Duration` in this backend's absolute time base — the landing
    /// bar, directly comparable with the timestamps [`decode_raw`](Self::decode_raw)
    /// and [`read_frame`](Self::read_frame) return.
    fn target_units(&self, target: Duration) -> i64;

    /// Whether a seek to `target_units` should **decode forward in place** rather
    /// than [`seek`](Self::seek): only a forward hop within the backend's budget from
    /// a *known* live position. Backward, too-far, no-live-reader, or parked → false
    /// → keyframe seek (which always lands correctly).
    fn can_decode_forward(&self, target_units: i64) -> bool;

    /// Reposition to a keyframe ≤ `target_units` (FFmpeg: an in-place
    /// `avformat_seek_file` then a decoder flush; MF: retire and recreate the reader
    /// positioned at the target). Postconditions the run-up relies on: the decoder is
    /// flushed/fresh, EOS/parked state is cleared, and any primed frame is discarded.
    /// Called only on the non-forward path.
    fn seek(&mut self, target_units: i64) -> Result<(), String>;

    /// Exact seeks normally go straight to the requested timestamp. A
    /// transport stream may need an earlier start and one bounded retry
    /// if the first decodable frame overshoots (or there is none).
    fn seek_starts(&self, target: i64) -> (i64, Option<i64>) {
        (target, None)
    }

    /// Decode as little as possible, for a film that plays so fast that the decoder falls behind:
    /// frames no other frame needs can be left out.
    fn hurry(&mut self, _on: bool) {}

    /// Discard any primed/initial frame not yet delivered. A seek before the first
    /// credit supersedes it — it must never flash after the seek lands. The loop
    /// calls this when a pending seek is taken, on **both** the forward and keyframe
    /// paths (the forward path never calls [`seek`](Self::seek)). Idempotent; a no-op
    /// for backends that never prime (MF).
    fn invalidate_primed(&mut self);

    /// Whether the backend is parked after end-of-stream — no live frames until a
    /// seek revives it. The loop drops stale credits rather than read a parked
    /// backend (which would spuriously re-emit `EndOfStream`).
    fn is_parked(&self) -> bool;

    /// Anchor the PTS origin to a seek landing so the landing frame stamps at exactly
    /// `target`, used only when no normal frame set the origin first. Idempotent.
    fn anchor_origin_seek(&mut self, target_units: i64, target: Duration);

    /// Anchor the PTS origin to the first sequential frame's timestamp. Idempotent.
    fn anchor_origin_seq(&mut self, ts: i64);

    /// Assemble the protocol [`VideoFrame`] for converted `pixels` at `ts`. Stays in
    /// the seam because color is computed per backend (MF: a session constant; FFmpeg:
    /// per-format per-frame) — the one place unifying the frame build would force the
    /// two color models together.
    fn make_frame(
        &mut self,
        session_id: VideoSessionId,
        gen: SeekGeneration,
        ts: i64,
        pixels: Vec<u8>,
    ) -> VideoFrame;

    /// One `PB_VIDEO_DIAG` line per landed seek. Both backends gate on the same env
    /// var; the *format* differs (hop-vs-recreate wording, ms-vs-Duration), so it
    /// stays in the seam to preserve each producer's current diagnostic output.
    fn seek_diag(
        &self,
        forward: bool,
        runup: u32,
        demux: Duration,
        total: Duration,
        target: Duration,
    );
}

/// Run the producer to completion on the **current thread** (the entry wrapper spawns
/// the dedicated producer thread and constructs `backend` on it — never the event
/// loop). Returns when the stream ends and the session stops it, the session is
/// dropped (channel disconnect), or the backend fails. `backend` is dropped on the way
/// out, which is where mandatory teardown runs (`impl Drop`).
pub(crate) fn run<B: VideoProducerBackend>(
    backend: B,
    opened: Opened,
    session_id: VideoSessionId,
    generation: SeekGeneration,
    events: Sender<VideoProducerEvent>,
    msgs: Receiver<VideoProducerMsg>,
) {
    // Give accurate seeks a head start. A fast local clip usually lands in
    // this time, avoiding a flash of an earlier picture on every movement.
    run_with_preview_delay(
        backend,
        opened,
        session_id,
        generation,
        events,
        msgs,
        Duration::from_millis(25),
    );
}

/// Consume the whole burst of credits and keep only its latest seek.
/// When idle, wait for work on the same channel that carries Stop.
/// Returns false on stop/disconnect.
fn drain_commands(
    msgs: &Receiver<VideoProducerMsg>,
    credits: &mut usize,
    pending: &mut Option<VideoProducerMsg>,
    fast: &mut Fast,
    wait: bool,
) -> bool {
    loop {
        let msg = if wait && *credits == 0 && pending.is_none() {
            match msgs.recv() {
                Ok(m) => m,
                Err(_) => return false,
            }
        } else {
            match msgs.try_recv() {
                Ok(m) => m,
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(_) => return false,
            }
        };
        match msg {
            VideoProducerMsg::Stop => return false,
            VideoProducerMsg::Credit => *credits += 1,
            VideoProducerMsg::Pace(pace) => fast.pace(pace),
            seek @ VideoProducerMsg::SeekTo { .. } => {
                *pending = Some(seek);
                *credits = 0;
            }
        }
    }
}

/// Pictures a second for a film at twice the speed or more. Screens show 60 or more, and converting
/// a frame often costs more than decoding it.
const FAST_RATE: f64 = 60.;
/// All in time of watching. People don't notice a picture this much behind its sound, and a decoder that
/// just keeps up can stay there for the whole film.
const SLIGHTLY_LATE: Duration = Duration::from_millis(45);
/// In between, half the pictures give it time to catch up.
const LATE: Duration = Duration::from_millis(125);
/// A film that can't keep up still shows a picture this often.
const LATE_PICTURE: Duration = Duration::from_millis(100);
/// This many late frames in a row, and the decoder has to hurry.
const LATE_FRAMES: u32 = 8;
/// This far behind it's quicker to jump to a later keyframe.
const TOO_LATE: Duration = Duration::from_millis(750);

/// Which frames to leave out above normal speed (task #201).
struct Fast {
    pace: Option<(Pace, Instant)>,
    /// The next frame worth showing.
    next: Option<i64>,
    shown: Instant,
    late: u32,
    /// The decoder has to, and does until the speed changes: it would only fall behind again.
    hurries: bool,
    jump: Jump,
}

/// Jumping ahead in a film that has fallen too far behind.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Jump {
    /// It can, but not all the time.
    After(Instant),
    /// It just did, from this frame.
    From(i64),
    /// It came down no further on: there's no keyframe to go to.
    Never,
}

/// What to do with a decoded frame.
#[derive(Debug, PartialEq)]
enum Fate {
    Show,
    Skip,
    /// Go on at a keyframe near this place in the film.
    Jump(Duration),
}

impl Fast {
    fn new() -> Fast {
        Fast {
            pace: None,
            next: None,
            shown: Instant::now(),
            late: 0,
            hurries: false,
            jump: Jump::After(Instant::now()),
        }
    }

    fn pace(&mut self, pace: Pace) {
        if self.pace.is_some_and(|(p, _)| p.speed != pace.speed) || pace.speed <= 1. {
            *self = Fast::new();
        }
        self.pace = (pace.speed > 1.).then(|| (pace, Instant::now()));
    }

    /// The film goes on somewhere else.
    fn restart(&mut self) {
        let (pace, hurries) = (self.pace, self.hurries);
        *self = Fast::new();
        (self.pace, self.hurries) = (pace, hurries);
    }

    /// `units` turns a place in the film into the timestamps of its frames.
    fn fate(&mut self, ts: i64, now: Instant, units: impl Fn(Duration) -> i64) -> Fate {
        let Some((pace, at)) = self.pace else {
            return Fate::Show;
        };
        if let Jump::From(from) = self.jump {
            self.jump = if ts > from {
                Jump::After(now + 2 * TOO_LATE)
            } else {
                Jump::Never
            };
        }
        let speed = f64::from(pace.speed);
        let since = if pace.running {
            now.saturating_duration_since(at)
        } else {
            Duration::ZERO
        };
        let place = pace.position + since.mul_f64(speed);
        let behind = |by: Duration| ts < units(place.saturating_sub(by.mul_f64(speed)));
        let late = behind(SLIGHTLY_LATE);
        self.late = if late { self.late + 1 } else { 0 };
        self.hurries |= self.late >= LATE_FRAMES;
        if behind(LATE) {
            if behind(TOO_LATE) && matches!(self.jump, Jump::After(when) if now >= when) {
                self.jump = Jump::From(ts);
                // It's a little later by the time it gets there.
                return Fate::Jump(place + (TOO_LATE / 2).mul_f64(speed));
            }
            if now.saturating_duration_since(self.shown) < LATE_PICTURE {
                return Fate::Skip;
            }
        } else if self.next.is_some_and(|next| ts < next) {
            return Fate::Skip;
        }
        self.shown = now;
        let rate = if late { FAST_RATE / 2. } else { FAST_RATE };
        self.next = (late || speed >= 2.).then(|| {
            let gap = units(Duration::from_secs_f64(speed / rate)) - units(Duration::ZERO);
            // On a steady grid, unless something was left out.
            (self.next.unwrap_or(ts) + gap).max(ts + 1)
        });
        Fate::Show
    }
}

fn run_with_preview_delay<B: VideoProducerBackend>(
    mut backend: B,
    opened: Opened,
    session_id: VideoSessionId,
    generation: SeekGeneration,
    events: Sender<VideoProducerEvent>,
    msgs: Receiver<VideoProducerMsg>,
    preview_delay: Duration,
) {
    let fail = |error: String| {
        let _ = events.send(VideoProducerEvent::Failed { session_id, error });
    };
    let _ = events.send(VideoProducerEvent::Opened {
        session_id,
        duration: opened.duration,
        width: opened.width,
        height: opened.height,
        has_audio: opened.has_audio,
        frame_bytes: opened.frame_bytes,
    });

    // The credit/command/seek loop. Blocking recv IS the select: a Stop or a SeekTo
    // (or the session dropping its sender) wakes us regardless of credit starvation. A
    // SeekTo zeroes the credit balance — only credits received after it (which the
    // session sends after flushing) count, which makes the flush + regrant race-free
    // by channel order.
    let mut gen = generation;
    let mut credits: usize = 0;
    let mut pending = None;
    let mut fast = Fast::new();
    let mut hurried = false;
    // The first frame may be waiting in the backend already, and only `read_frame` gives that.
    let mut started = false;

    'outer: loop {
        // 1. Absorb messages; block only when there is nothing to do.
        if !drain_commands(&msgs, &mut credits, &mut pending, &mut fast, true) {
            break;
        }

        // 2. Land a pending seek: keyframe ≤ target (or a short forward hop), decode
        // forward to the first frame ≥ it. A newer SeekTo supersedes every stage; a
        // superseded landing never publishes a frame.
        if let Some(VideoProducerMsg::SeekTo {
            target,
            generation: g,
            preview_window,
        }) = pending.take()
        {
            gen = g;
            // A seek supersedes any negotiation-primed first frame — never flash it.
            backend.invalidate_primed();
            fast.restart();
            started = true;
            let seek_t0 = Instant::now();
            let target_units = backend.target_units(target);
            // Containers round frame times: Media Foundation floors MP4 times to 100 ns,
            // Matroska rounds to its tick. A frame this close below the target is the
            // frame at the target, not one before it.
            let land_units = backend.target_units(target.saturating_sub(LANDING_SLACK));
            // Short forward hop → decode forward from here (no keyframe seek/flush,
            // far less run-up). Backward/far → seek to the keyframe ≤ target.
            // Hop only if the landing frame is still ahead of the reader. Asking with
            // the slackened threshold refuses a hop past a frame it already consumed.
            let forward = backend.can_decode_forward(land_units);
            // A drag's last request may also be its release point. Keep
            // transport stream preroll even when an early picture is allowed,
            // or a paused release can land an entire GOP late.
            let (start, mut retry) = if !forward {
                backend.seek_starts(target_units)
            } else {
                (target_units, None)
            };
            if !forward {
                if let Err(e) = backend.seek(start) {
                    fail(e);
                    break 'outer;
                }
            }
            let demux = seek_t0.elapsed();
            let mut runup = 0u32; // frames decoded then discarded en route to target
            let mut landed: Option<(i64, Vec<u8>)> = None;
            // A drag can spend one credit on an early frame while the
            // exact seek continues. Skip short hops from the old position.
            let mut preview_from = (!forward && !preview_window.is_zero())
                .then(|| backend.target_units(target.saturating_sub(preview_window)));
            loop {
                // Drain the credit burst. Reading one per frame could hide
                // a newer seek behind up to a full queue of old credits.
                let wait = runup == 0 && preview_from.is_some();
                if !drain_commands(&msgs, &mut credits, &mut pending, &mut fast, wait) {
                    break 'outer;
                }
                if pending.is_some() {
                    continue 'outer;
                }
                let decoded = backend.decode_raw();
                if let Some(earlier) = retry.take() {
                    if matches!(&decoded, Ok(None))
                        || matches!(&decoded, Ok(Some((ts,_))) if *ts > target_units)
                    {
                        drop(decoded);
                        if !drain_commands(&msgs, &mut credits, &mut pending, &mut fast, false) {
                            break 'outer;
                        }
                        if pending.is_some() {
                            continue 'outer;
                        }
                        if let Err(e) = backend.seek(earlier) {
                            fail(e);
                            break 'outer;
                        }
                        continue;
                    }
                }
                match decoded {
                    Ok(Some((ts, raw))) => {
                        if ts >= land_units {
                            let pixels = match backend.convert(raw) {
                                Ok(p) => p,
                                Err(e) => {
                                    fail(e);
                                    break 'outer;
                                }
                            };
                            backend.seek_diag(forward, runup, demux, seek_t0.elapsed(), target);
                            landed = Some((ts, pixels));
                            break;
                        }
                        // Far outside one pointer step? Keep this seek precise.
                        // Otherwise use the frame reached when the budget expires.
                        if preview_from.is_some_and(|first| ts < first) {
                            preview_from = None;
                        }
                        if preview_from.is_some() && seek_t0.elapsed() >= preview_delay {
                            preview_from = None;
                            // Best effort only. An unusable preview must not
                            // prevent the ordinary accurate seek from landing.
                            if let Ok(pixels) = backend.convert(raw) {
                                let frame = backend.make_frame(session_id, gen, ts, pixels);
                                if events.send(VideoProducerEvent::Preview(frame)).is_err() {
                                    break 'outer;
                                }
                                credits -= 1;
                            }
                        }
                        // All other run-up frames skip conversion and readback.
                        runup += 1;
                    }
                    Ok(None) => {
                        // Sought at/near the end: the stream is over under the new
                        // generation; the backend parked itself.
                        let _ = events.send(VideoProducerEvent::EndOfStream {
                            session_id,
                            seek_generation: gen,
                        });
                        break;
                    }
                    Err(e) => {
                        fail(e);
                        break 'outer;
                    }
                }
            }
            if let Some((ts, pixels)) = landed {
                // The landing frame consumes a credit like any other (the session
                // granted fresh ones right behind the SeekTo). Block for one if needed
                // — Stop/SeekTo still interrupt.
                if !drain_commands(&msgs, &mut credits, &mut pending, &mut fast, true) {
                    break 'outer;
                }
                if pending.is_some() {
                    continue 'outer; // superseded before publish — never flash it
                }
                // Seek before any normal frame: anchor the origin so the landing
                // stamps exactly `target`.
                backend.anchor_origin_seek(target_units, target);
                let mut frame = backend.make_frame(session_id, gen, ts, pixels);
                // Stamp it at the target, never a hair before (stream units can be
                // coarser than the slack): a chapter jump must read as being in that
                // chapter. A later landing keeps its own time.
                frame.pts = frame.pts.max(target);
                if events.send(VideoProducerEvent::Frame(frame)).is_err() {
                    break 'outer;
                }
                credits -= 1;
            }
            continue 'outer;
        }

        // 3. Spend one credit on the next sequential frame.
        if credits > 0 {
            if backend.is_parked() {
                // Parked after EOS: these credits are stale — a seek resets.
                credits = 0;
                continue;
            }
            if fast.hurries != hurried {
                hurried = fast.hurries;
                backend.hurry(hurried);
            }
            let read = if started && fast.pace.is_some() {
                match backend.decode_raw() {
                    Ok(Some((ts, raw))) => {
                        match fast.fate(ts, Instant::now(), |d| backend.target_units(d)) {
                            Fate::Show => backend.convert(raw).map(|pixels| Some((ts, pixels))),
                            Fate::Skip => continue,
                            Fate::Jump(to) => {
                                let to = backend.target_units(to);
                                if let Err(e) = backend.seek(to) {
                                    fail(e);
                                    break 'outer;
                                }
                                continue;
                            }
                        }
                    }
                    Ok(None) => Ok(None),
                    Err(e) => Err(e),
                }
            } else {
                backend.read_frame()
            };
            started = true;
            match read {
                Ok(Some((ts, pixels))) => {
                    backend.anchor_origin_seq(ts);
                    let frame = backend.make_frame(session_id, gen, ts, pixels);
                    if events.send(VideoProducerEvent::Frame(frame)).is_err() {
                        break 'outer;
                    }
                    credits -= 1;
                }
                Ok(None) => {
                    let _ = events.send(VideoProducerEvent::EndOfStream {
                        session_id,
                        seek_generation: gen,
                    });
                    // The backend parked itself; a later SeekTo revives it, Stop/
                    // disconnect ends the thread.
                }
                Err(e) => {
                    fail(e);
                    break 'outer;
                }
            }
        }
    }
    // `backend` drops here — where mandatory teardown (MF's off-thread retire) runs.
}

#[cfg(test)]
mod tests {
    //! The primary safety net (task #130, plan §3 layer 1): a `MockBackend` drives
    //! the shared loop with **no real decoder and no video file**, so the
    //! credit/generation/seek/park protocol is pinned deterministically and
    //! cross-platform — the thing a green `cargo test` on the flaky real-video suites
    //! could never guarantee.
    //!
    //! Two things the plan (Codex) insists on and that a naive mock would miss:
    //! - **Call order, not just emitted events** — the extracted code is a protocol
    //!   state machine; a regression can emit a plausible event stream while calling
    //!   `seek`/`convert`/`make_frame` in the wrong order. Every test asserts on the
    //!   backend's recorded call log.
    //! - **Timing + non-trivial timestamps** — the two subtlest holes (a one-frame-
    //!   wrong seek landing, and a supersede that races the run-up) only reproduce
    //!   with a superseding `SeekTo` injected *inside* the run-up (the mock self-sends
    //!   via a cloned channel) and with reordered / keyframe-before-target timestamps
    //!   that a clean CFR `0,1,2,3` script would hide.

    use super::*;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Arc, Mutex};

    use crate::video::{VideoColorInfo, VideoSessionId};
    use crate::PixelFormat;

    const SID: VideoSessionId = VideoSessionId(7);

    /// One backend call the loop made, in the order it made them. The *order* is the
    /// contract — a valid event stream produced by the wrong call sequence is still a
    /// regression (Codex).
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        ReadFrame,
        DecodeRaw,
        Convert(i64),
        TargetUnits,
        CanDecodeForward(i64),
        Seek(i64),
        InvalidatePrimed,
        IsParked,
        AnchorSeek(i64),
        AnchorSeq(i64),
        MakeFrame(i64),
        SeekDiag,
    }

    /// A scripted decoded frame, presented in **decode order** (which is not display
    /// order for B-frames — the timestamps can go backwards).
    #[derive(Clone, Copy)]
    struct Frame {
        ts: i64,
        keyframe: bool,
    }

    /// A fake decoder driving the shared loop. Time is in integer "ms" units:
    /// `target_units(d) = origin + d.as_millis()`, and frame `ts` are the same units,
    /// so a target of 500 ms lands on the first decode-order frame with `ts >= 500`.
    struct MockBackend {
        /// Decode-order script; `pos` is the next frame to yield.
        frames: Vec<Frame>,
        pos: usize,
        /// A negotiation-primed first frame (the FFmpeg planar path), served before
        /// any fresh decode; a seek invalidates it.
        primed: Option<i64>,
        /// The prime hit EOS before any frame (a zero-frame clip).
        primed_eos: bool,
        parked: bool,
        origin: Option<i64>,
        last_ts: i64,
        needs_preroll: bool,
        forward_budget: i64,
        log: Arc<Mutex<Vec<Call>>>,
        /// Timing hook: after the Nth (1-based) `decode_raw` call, self-send this
        /// message — how a superseding `SeekTo` is injected *inside* the run-up.
        inject: Vec<(usize, VideoProducerMsg)>,
        decode_calls: usize,
        injector: Sender<VideoProducerMsg>,
    }

    impl MockBackend {
        fn note(&self, c: Call) {
            self.log.lock().unwrap().push(c);
        }
    }

    fn pixels() -> Vec<u8> {
        vec![0u8; 16] // a 2×2 RGBA8 frame — well-formed, contents irrelevant
    }

    impl VideoProducerBackend for MockBackend {
        type Raw = i64; // the frame's ts stands in for an owned decoded frame

        fn read_frame(&mut self) -> Result<Option<(i64, Vec<u8>)>, String> {
            self.note(Call::ReadFrame);
            if self.primed_eos {
                self.primed_eos = false;
                self.parked = true;
                return Ok(None);
            }
            if let Some(ts) = self.primed.take() {
                self.last_ts = ts;
                return Ok(Some((ts, pixels())));
            }
            match self.frames.get(self.pos).copied() {
                Some(f) => {
                    self.pos += 1;
                    self.last_ts = f.ts;
                    Ok(Some((f.ts, pixels())))
                }
                None => {
                    self.parked = true;
                    Ok(None)
                }
            }
        }

        fn decode_raw(&mut self) -> Result<Option<(i64, i64)>, String> {
            self.note(Call::DecodeRaw);
            self.decode_calls += 1;
            for (n, msg) in &self.inject {
                if *n == self.decode_calls {
                    let _ = self.injector.send(*msg);
                }
            }
            match self.frames.get(self.pos).copied() {
                Some(f) => {
                    self.pos += 1;
                    self.last_ts = f.ts;
                    Ok(Some((f.ts, f.ts)))
                }
                None => {
                    self.parked = true;
                    Ok(None)
                }
            }
        }

        fn convert(&mut self, raw: i64) -> Result<Vec<u8>, String> {
            self.note(Call::Convert(raw));
            Ok(pixels())
        }

        fn target_units(&self, target: Duration) -> i64 {
            self.note(Call::TargetUnits);
            self.origin.unwrap_or(0) + target.as_millis() as i64
        }

        fn can_decode_forward(&self, target_units: i64) -> bool {
            self.note(Call::CanDecodeForward(target_units));
            !self.parked
                && target_units > self.last_ts
                && target_units - self.last_ts <= self.forward_budget
        }

        fn seek_starts(&self, target: i64) -> (i64, Option<i64>) {
            if self.needs_preroll {
                (target - 300, None)
            } else {
                (target, None)
            }
        }

        fn seek(&mut self, target_units: i64) -> Result<(), String> {
            self.note(Call::Seek(target_units));
            if self.needs_preroll {
                // A transport stream can only decode from the next keyframe.
                self.pos = self
                    .frames
                    .iter()
                    .position(|f| f.keyframe && f.ts >= target_units)
                    .unwrap_or(self.frames.len());
                return Ok(());
            }
            self.primed = None;
            self.primed_eos = false;
            self.parked = false;
            // Reposition to the last keyframe with ts ≤ target (the run-up decodes
            // forward from there); if none, the start.
            self.pos = self
                .frames
                .iter()
                .enumerate()
                .rfind(|(_, f)| f.keyframe && f.ts <= target_units)
                .map(|(i, _)| i)
                .unwrap_or(0);
            Ok(())
        }

        fn invalidate_primed(&mut self) {
            self.note(Call::InvalidatePrimed);
            self.primed = None;
            self.primed_eos = false;
        }

        fn is_parked(&self) -> bool {
            self.note(Call::IsParked);
            self.parked
        }

        fn anchor_origin_seek(&mut self, target_units: i64, target: Duration) {
            self.note(Call::AnchorSeek(target_units));
            self.origin
                .get_or_insert(target_units - target.as_millis() as i64);
        }

        fn anchor_origin_seq(&mut self, ts: i64) {
            self.note(Call::AnchorSeq(ts));
            self.origin.get_or_insert(ts);
        }

        fn make_frame(
            &mut self,
            session_id: VideoSessionId,
            gen: SeekGeneration,
            ts: i64,
            _pixels: Vec<u8>,
        ) -> VideoFrame {
            self.note(Call::MakeFrame(ts));
            let origin = self.origin.unwrap_or(0);
            VideoFrame {
                session_id,
                seek_generation: gen,
                pts: Duration::from_millis((ts - origin).max(0) as u64),
                width: 2,
                height: 2,
                format: PixelFormat::Rgba8,
                pixels: pixels(),
                color: VideoColorInfo::srgb(),
            }
        }

        fn seek_diag(&self, _f: bool, _r: u32, _d: Duration, _t: Duration, _tg: Duration) {
            self.note(Call::SeekDiag);
        }
    }

    /// A running loop under test: the producer on its own thread (like the real
    /// session drives it), a message sender, an event receiver, and the shared call
    /// log. Messages are sent **incrementally** — pre-loading them all would be wrong,
    /// because the loop's absorb phase greedily drains the channel, so a queued `Stop`
    /// would be consumed before any work runs. The request/response cadence (send a
    /// credit, receive its frame) makes the outcome deterministic; the run-up-supersede
    /// race, which timing alone can't pin, is driven by the mock's injection hook.
    struct Harness {
        tx: Sender<VideoProducerMsg>,
        rx: Receiver<VideoProducerEvent>,
        log: Arc<Mutex<Vec<Call>>>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl Harness {
        fn send(&self, m: VideoProducerMsg) {
            self.tx.send(m).unwrap();
        }
        fn recv(&self) -> VideoProducerEvent {
            self.rx
                .recv_timeout(Duration::from_secs(5))
                .expect("an event within 5s")
        }
        fn recv_frame(&self) -> VideoFrame {
            match self.recv() {
                VideoProducerEvent::Frame(f) => f,
                other => panic!("expected a Frame, got {other:?}"),
            }
        }
        fn expect_opened(&self) {
            match self.recv() {
                VideoProducerEvent::Opened { .. } => {}
                other => panic!("expected Opened, got {other:?}"),
            }
        }
        /// Assert nothing arrives within a short window — a parked/idle producer that
        /// must NOT publish (a dropped stale credit, an invalidated primed frame).
        fn expect_idle(&self) {
            match self.rx.recv_timeout(Duration::from_millis(250)) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                other => panic!("expected the producer to stay idle, got {other:?}"),
            }
        }
        /// Stop, join the producer thread, and return the recorded call log.
        fn finish(mut self) -> Vec<Call> {
            self.send(VideoProducerMsg::Stop);
            self.handle.take().unwrap().join().unwrap();
            Arc::try_unwrap(self.log).unwrap().into_inner().unwrap()
        }
    }

    /// Spawn the shared loop on a thread with a `MockBackend` built from `mock`.
    fn spawn(mock: MockBackendSpec) -> Harness {
        spawn_with_delay(mock, None)
    }

    fn spawn_with_delay(mock: MockBackendSpec, delay: Option<Duration>) -> Harness {
        let (tx, msg_rx) = channel();
        let (ev_tx, rx) = channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        let backend = MockBackend {
            frames: mock.frames,
            pos: 0,
            primed: mock.primed,
            primed_eos: mock.primed_eos,
            parked: false,
            origin: mock.primed, // a primed frame anchors the origin, like FFmpeg
            last_ts: mock.primed.unwrap_or(0),
            needs_preroll: mock.needs_preroll,
            forward_budget: mock.forward_budget,
            log: log.clone(),
            inject: mock.inject,
            decode_calls: 0,
            injector: tx.clone(),
        };
        let opened = Opened {
            duration: None,
            width: 2,
            height: 2,
            has_audio: false,
            frame_bytes: 16,
        };
        let handle = std::thread::spawn(move || {
            if let Some(delay) = delay {
                run_with_preview_delay(
                    backend,
                    opened,
                    SID,
                    SeekGeneration::FIRST,
                    ev_tx,
                    msg_rx,
                    delay,
                );
            } else {
                run(backend, opened, SID, SeekGeneration::FIRST, ev_tx, msg_rx);
            }
        });
        Harness {
            tx,
            rx,
            log,
            handle: Some(handle),
        }
    }

    /// The knobs a test sets; the rest of the backend is fixed.
    struct MockBackendSpec {
        frames: Vec<Frame>,
        primed: Option<i64>,
        primed_eos: bool,
        needs_preroll: bool,
        forward_budget: i64,
        inject: Vec<(usize, VideoProducerMsg)>,
    }

    impl MockBackendSpec {
        /// A plain SDR-ish clip: CFR keyframe-less-after-0 frames at the given ts,
        /// no prime, a generous forward budget.
        fn clip(ts: &[i64]) -> MockBackendSpec {
            MockBackendSpec {
                frames: ts
                    .iter()
                    .enumerate()
                    .map(|(i, &ts)| Frame {
                        ts,
                        keyframe: i == 0, // frame 0 is the only keyframe unless overridden
                    })
                    .collect(),
                primed: None,
                primed_eos: false,
                needs_preroll: false,
                forward_budget: 4_000,
                inject: Vec::new(),
            }
        }
        fn frames(mut self, frames: Vec<Frame>) -> Self {
            self.frames = frames;
            self
        }
        fn primed(mut self, ts: i64) -> Self {
            self.primed = Some(ts);
            self
        }
        fn forward_budget(mut self, budget: i64) -> Self {
            self.forward_budget = budget;
            self
        }
        fn inject(mut self, inject: Vec<(usize, VideoProducerMsg)>) -> Self {
            self.inject = inject;
            self
        }
    }

    fn credit() -> VideoProducerMsg {
        VideoProducerMsg::Credit
    }

    /// Runs a film for five seconds, with everything in microseconds: frames `every` apart, `decode`
    /// for each and `convert` for one that's shown, and keyframes `key` apart. Returns the frames that
    /// were shown, with when they came, how often it jumped, and whether the decoder had to hurry.
    fn play(speed: f32, [every, decode, convert, key]: [i64; 4]) -> (Vec<(i64, i64)>, usize, bool) {
        let start = Instant::now();
        let units = |d: Duration| d.as_micros() as i64;
        let mut fast = Fast::new();
        fast.pace(Pace {
            speed,
            position: Duration::ZERO,
            running: true,
        });
        fast.pace.as_mut().unwrap().1 = start;
        (fast.shown, fast.jump) = (start, Jump::After(start));
        let (mut shown, mut jumps, mut now, mut ts) = (Vec::new(), 0, 0, 0);
        while now < 5_000_000 {
            now += decode;
            match fast.fate(ts, start + Duration::from_micros(now as u64), units) {
                Fate::Show => {
                    now += convert;
                    shown.push((ts, now));
                }
                Fate::Skip => {}
                Fate::Jump(to) => {
                    jumps += 1;
                    ts = units(to) / key * key;
                    continue;
                }
            }
            ts += every;
        }
        (shown, jumps, fast.hurries)
    }

    /// In whole milliseconds, with nothing to convert.
    fn play_fast(speed: f32, every: i64, decode: i64, key: i64) -> (Vec<(i64, i64)>, usize, bool) {
        let ms = [every * 1000, decode * 1000, 0, key * 1000];
        let (shown, jumps, hurries) = play(speed, ms);
        let shown = shown.iter().map(|(ts, now)| (ts / 1000, now / 1000));
        (shown.collect(), jumps, hurries)
    }

    /// Seen with a 4K film on a real PC: the decoder manages four times the speed, but only just.
    #[test]
    fn a_decoder_that_just_keeps_up_still_shows_a_smooth_picture() {
        // 240 frames a second take 4167 microseconds each.
        for (decode, convert, least, most) in [
            (3900, 0, 60., 10),
            (3900, 1000, 55., 10),
            (4100, 500, 45., 50),
            (4160, 2000, 15., 200),
        ] {
            let (shown, jumps, _) = play(4., [16_667, decode, convert, 2_000_000]);
            let rate = shown.len() as f64 / 5.;
            let behind = shown.iter().map(|(ts, now)| now * 4 - ts).max().unwrap() / 4000;
            println!("decode {decode} convert {convert}: {rate} pictures a second, {behind} ms behind, {jumps} jumps");
            assert!(rate > least, "{rate} pictures a second");
            assert!(behind < most, "{behind} ms behind");
            assert_eq!(jumps, 0);
        }
    }

    #[test]
    fn a_fast_film_shows_sixty_pictures_a_second_at_most() {
        // 60 frames a second at four times the speed, decoded in time (but not far ahead: a
        // millisecond each is a thousand a second). One in four is worth showing.
        let (shown, jumps, hurries) = play_fast(4., 17, 1, 1000);
        let gaps: Vec<_> = shown.windows(2).map(|w| w[1].0 - w[0].0).collect();
        assert!(gaps.iter().all(|g| (51..=85).contains(g)), "{gaps:?}");
        assert_eq!((jumps, hurries), (0, false));
        // 24 a second at twice the speed: all of them.
        let (shown, ..) = play_fast(2., 42, 1, 1000);
        assert!(shown.windows(2).all(|w| w[1].0 - w[0].0 == 42));
        // And at 1.5 none is left out, however many there are.
        let (shown, ..) = play_fast(1.5, 8, 1, 1000);
        assert!(shown.windows(2).all(|w| w[1].0 - w[0].0 == 8));
    }

    #[test]
    fn a_film_that_cant_keep_up_stays_near_the_sound() {
        // Four seconds of film each second, and it can decode only two. A keyframe each second.
        let (shown, jumps, hurries) = play_fast(4., 20, 10, 1000);
        assert!(hurries && jumps > 0);
        for w in shown.windows(2) {
            assert!(w[1].0 > w[0].0, "never back");
            assert!(w[1].1 - w[0].1 <= 210, "a picture now and then: {w:?}");
        }
        let behind = shown.iter().map(|(ts, now)| now * 4 - ts).max();
        assert!(behind.unwrap() < 5000, "{behind:?}");
        // With no keyframe to jump to it tries once, and goes on as well as it can.
        let (shown, jumps, _) = play_fast(4., 20, 10, 1_000_000);
        assert_eq!(jumps, 1);
        assert!(shown.len() > 30, "{}", shown.len());
    }

    #[test]
    fn a_paused_film_loses_nothing() {
        let units = |d: Duration| d.as_millis() as i64;
        let mut fast = Fast::new();
        fast.pace(Pace {
            speed: 1.5,
            position: Duration::from_secs(10),
            running: false,
        });
        let later = Instant::now() + Duration::from_secs(60);
        for ts in (10_000..10_500).step_by(20) {
            assert_eq!(fast.fate(ts, later, units), Fate::Show);
        }
    }

    /// Through the loop itself: a frame left out is decoded, not converted, and costs no credit.
    #[test]
    fn frames_left_out_are_not_converted() {
        let every_10: Vec<i64> = (0..60).map(|i| i * 10).collect();
        let h = spawn(MockBackendSpec::clip(&every_10).primed(0));
        h.expect_opened();
        h.send(VideoProducerMsg::Pace(Pace {
            speed: 4.,
            position: Duration::ZERO,
            running: false,
        }));
        for _ in 0..4 {
            h.send(credit());
        }
        let shown: Vec<_> = (0..4).map(|_| h.recv_frame().pts.as_millis()).collect();
        assert_eq!(shown, [0, 0, 70, 140], "the waiting frame first");
        let log = h.log.lock().unwrap().clone();
        let count = |f: fn(&Call) -> bool| log.iter().filter(|c| f(c)).count();
        assert_eq!(count(|c| matches!(c, Call::Convert(_))), 3);
        assert_eq!(count(|c| matches!(c, Call::DecodeRaw)), 15);
        drop(log);
        // Back at normal speed every frame counts.
        h.send(VideoProducerMsg::Pace(Pace {
            speed: 1.,
            position: Duration::ZERO,
            running: false,
        }));
        h.send(credit());
        h.send(credit());
        assert_eq!(h.recv_frame().pts.as_millis(), 150);
        assert_eq!(h.recv_frame().pts.as_millis(), 160);
    }

    #[test]
    fn scrub_preview_spends_one_credit_and_still_lands_precisely() {
        let h = spawn_with_delay(
            MockBackendSpec::clip(&[0])
                .frames(every_100ms(10))
                .forward_budget(0),
            Some(Duration::ZERO),
        );
        h.expect_opened();
        h.send(VideoProducerMsg::SeekTo {
            target: Duration::from_millis(750),
            generation: SeekGeneration(2),
            preview_window: Duration::from_secs(1),
        });
        h.send(credit());
        let VideoProducerEvent::Preview(p) = h.recv() else {
            panic!("missing scrub preview")
        };
        assert_eq!(p.seek_generation, SeekGeneration(2));
        assert_eq!(p.pts, Duration::ZERO);
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.seek_generation, p.seek_generation);
        assert_eq!(f.pts, Duration::from_millis(800));
    }

    #[test]
    fn scrub_release_in_a_transport_stream_does_not_land_on_the_next_keyframe() {
        let mut spec = MockBackendSpec::clip(&[0, 500, 600, 700, 800, 900, 1000]).forward_budget(0);
        spec.needs_preroll = true;
        spec.frames[1].keyframe = true;
        spec.frames[6].keyframe = true;
        let h = spawn_with_delay(spec, Some(Duration::ZERO));
        h.expect_opened();
        h.send(VideoProducerMsg::SeekTo {
            target: Duration::from_millis(750),
            generation: SeekGeneration(2),
            preview_window: Duration::from_secs(1),
        });
        h.send(credit());
        h.send(credit());
        let first = h.recv();
        let landing = match first {
            VideoProducerEvent::Preview(p) => {
                assert_eq!(p.pts, Duration::from_millis(500));
                h.recv_frame()
            }
            VideoProducerEvent::Frame(f) => f,
            _ => panic!("missing landing"),
        };
        assert_eq!(landing.pts, Duration::from_millis(800));
    }

    #[test]
    fn scrub_preview_skips_fast_landings() {
        let h = spawn_with_delay(
            MockBackendSpec::clip(&[0])
                .frames(every_100ms(10))
                .forward_budget(0),
            Some(Duration::MAX),
        );
        h.expect_opened();
        h.send(VideoProducerMsg::SeekTo {
            target: Duration::from_millis(750),
            generation: SeekGeneration(2),
            preview_window: Duration::from_secs(1),
        });
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(800));
    }

    #[test]
    fn scrub_preview_skips_a_distant_keyframe_on_a_fine_drag() {
        let h = spawn_with_delay(
            MockBackendSpec::clip(&[0])
                .frames(every_100ms(10))
                .forward_budget(0),
            Some(Duration::ZERO),
        );
        h.expect_opened();
        h.send(VideoProducerMsg::SeekTo {
            target: Duration::from_millis(750),
            generation: SeekGeneration(2),
            preview_window: Duration::from_millis(200),
        });
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(800));
    }

    #[test]
    fn scrub_preview_new_seek_interrupts_runup_even_behind_credits() {
        let mut messages = vec![(1, credit()); 12];
        messages.extend([(1, seek(100, 2)), (1, credit())]);
        let h = spawn(
            MockBackendSpec::clip(&[0])
                .frames(every_100ms(10))
                .inject(messages),
        );
        h.expect_opened();
        h.send(seek(750, 1));
        assert_eq!(h.recv_frame().seek_generation, SeekGeneration(2));
    }

    fn seek(ms: u64, g: u64) -> VideoProducerMsg {
        VideoProducerMsg::SeekTo {
            preview_window: Duration::ZERO,
            target: Duration::from_millis(ms),
            generation: SeekGeneration(g),
        }
    }
    /// Frames whose only keyframe is frame 0 (the `MockBackendSpec::clip` default),
    /// each at a fixed 100 ms step — the common script for the seek tests.
    fn every_100ms(n: i64) -> Vec<Frame> {
        (0..n)
            .map(|i| Frame {
                ts: i * 100,
                keyframe: i == 0,
            })
            .collect()
    }

    /// Basic streaming: one credit → one frame, PTS normalized to the first frame and
    /// monotonic, generation stamped, and the per-frame call order is exactly
    /// `IsParked → ReadFrame → AnchorSeq → MakeFrame`.
    #[test]
    fn streams_one_frame_per_credit_with_normalized_pts_and_call_order() {
        let h = spawn(MockBackendSpec::clip(&[100, 133, 166]));
        h.expect_opened();
        h.send(credit());
        let f0 = h.recv_frame();
        assert_eq!(f0.pts, Duration::ZERO, "origin normalizes the first PTS");
        assert_eq!(f0.seek_generation, SeekGeneration::FIRST);
        assert!(f0.is_well_formed());
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(33));
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(66));
        let calls = h.finish();
        // The step-3 call sequence, repeated once per credited frame.
        assert_eq!(
            &calls[0..4],
            &[
                Call::IsParked,
                Call::ReadFrame,
                Call::AnchorSeq(100),
                Call::MakeFrame(100)
            ]
        );
        assert_eq!(
            &calls[4..8],
            &[
                Call::IsParked,
                Call::ReadFrame,
                Call::AnchorSeq(133),
                Call::MakeFrame(133)
            ]
        );
    }

    /// End-of-stream: after the frames run out, `read_frame` returns `None` → the loop
    /// emits exactly one `EndOfStream` with the live generation and parks. A further
    /// stale credit is dropped after a single `is_parked` — no second `EndOfStream`,
    /// no `read_frame`, no busy-spin.
    #[test]
    fn eos_emits_once_then_parks_and_drops_stale_credits_without_respin() {
        let h = spawn(MockBackendSpec::clip(&[0, 33]));
        h.expect_opened();
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::ZERO);
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(33));
        // The next credit reaches EOS: exactly one EndOfStream at the live generation.
        h.send(credit());
        match h.recv() {
            VideoProducerEvent::EndOfStream {
                seek_generation, ..
            } => {
                assert_eq!(seek_generation, SeekGeneration::FIRST);
            }
            other => panic!("expected EndOfStream, got {other:?}"),
        }
        // A stale credit against the parked producer: no event, no re-emitted EOS.
        h.send(credit());
        h.expect_idle();
        let calls = h.finish();
        assert_eq!(
            calls.last(),
            Some(&Call::IsParked),
            "a stale parked credit only probes is_parked — no ReadFrame, no re-decode"
        );
    }

    /// Seek landing (Codex #1 — the top risk): with **reordered decode-order
    /// timestamps** and a **keyframe before the target**, the loop must land on the
    /// first frame whose `ts >= target` *in decode order*, convert only that one, and
    /// discard every run-up frame. A clean CFR script would hide a one-frame-wrong
    /// landing here.
    #[test]
    fn a_seek_to_the_frame_just_played_recreates_instead_of_hopping_past_it() {
        // The reader has already decoded the frame at the target (449 is 450 rounded
        // down). A forward hop would start after it and land a frame late.
        let frames = [0, 400, 449, 482]
            .map(|ts| Frame {
                ts,
                keyframe: ts == 0 || ts == 400,
            })
            .to_vec();
        let h = spawn(
            MockBackendSpec::clip(&[0])
                .frames(frames)
                .forward_budget(1_000),
        );
        h.expect_opened();
        for want in [0, 400, 449] {
            h.send(credit());
            assert_eq!(h.recv_frame().pts, Duration::from_millis(want));
        }
        h.send(seek(450, 1));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.pts, Duration::from_millis(450));
        let calls = h.finish();
        assert!(calls.contains(&Call::Convert(449)), "{calls:?}");
        assert!(
            calls.iter().any(|c| matches!(c, Call::Seek(_))),
            "{calls:?}"
        );
    }

    #[test]
    fn a_frame_rounded_just_below_the_target_is_the_landing_at_the_target() {
        // Media Foundation floors MP4 sample times to 100 ns, so the frame at a chapter
        // mark can arrive a hair before it. A strict ts >= target skipped it and landed a
        // whole frame late. The landing reports the target itself, so chapter logic
        // sees the mark and not a moment before it.
        let frames = [0, 400, 449, 482]
            .map(|ts| Frame {
                ts,
                keyframe: ts == 0 || ts == 400,
            })
            .to_vec();
        let h = spawn(
            MockBackendSpec::clip(&[0])
                .frames(frames)
                .forward_budget(10),
        );
        h.expect_opened();
        h.send(seek(450, 1));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.pts, Duration::from_millis(450));
        let calls = h.finish();
        assert!(calls.contains(&Call::Convert(449)), "{calls:?}");
    }

    #[test]
    fn seek_lands_on_first_decode_order_ts_at_or_after_target_and_discards_the_runup() {
        // Decode order (B-frames): keyframe at 0, then 500 arrives before 480/490.
        // Target 450 → the first ts ≥ 450 in decode order is 500 (not 480).
        let frames = vec![
            Frame {
                ts: 0,
                keyframe: true,
            },
            Frame {
                ts: 200,
                keyframe: false,
            },
            Frame {
                ts: 400,
                keyframe: true,
            }, // a keyframe before the target
            Frame {
                ts: 500,
                keyframe: false,
            }, // decode-order: lands here
            Frame {
                ts: 480,
                keyframe: false,
            },
            Frame {
                ts: 490,
                keyframe: false,
            },
        ];
        // A tiny forward budget forces the keyframe-seek path (not a forward hop),
        // which is the branch this test exercises; the run-up then starts at the
        // keyframe ≤ target (ts 400) and lands on the first decode-order ts ≥ 450.
        let h = spawn(
            MockBackendSpec::clip(&[0])
                .frames(frames)
                .forward_budget(100),
        );
        h.expect_opened();
        h.send(seek(450, 1));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(
            f.seek_generation,
            SeekGeneration(1),
            "landing carries the seek gen"
        );
        // origin anchored at target_units(450) - 450 = 0, so pts == landing ts.
        assert_eq!(
            f.pts,
            Duration::from_millis(500),
            "landed at the first ts ≥ target"
        );
        h.expect_idle(); // the run-up frames never publish
        let calls = h.finish();
        // Only the landing frame (ts 500) was converted — the run-up (0→400) wasn't.
        let converts: Vec<_> = calls
            .iter()
            .filter(|c| matches!(c, Call::Convert(_)))
            .collect();
        assert_eq!(
            converts,
            [&Call::Convert(500)],
            "only the landing frame converts"
        );
        // The seek call order: invalidate → target (twice, with the landing slack) →
        // forward-decision → keyframe seek
        // → decode run-up → … → convert → diag → anchor → make.
        assert_eq!(calls[0], Call::InvalidatePrimed);
        assert_eq!(calls[1], Call::TargetUnits);
        assert_eq!(calls[2], Call::TargetUnits, "the landing slack");
        assert_eq!(
            calls[3],
            Call::CanDecodeForward(449),
            "asked with the landing slack"
        );
        assert_eq!(
            calls[4],
            Call::Seek(450),
            "a large seek recreates to a keyframe"
        );
        assert!(matches!(calls[5], Call::DecodeRaw));
        // find the landing convert and assert the tail order from there.
        let ci = calls
            .iter()
            .position(|c| matches!(c, Call::Convert(_)))
            .unwrap();
        // The origin anchors on `target_units` (450), the landing frame stamps at its
        // own ts (500).
        assert_eq!(
            &calls[ci..ci + 4],
            &[
                Call::Convert(500),
                Call::SeekDiag,
                Call::AnchorSeek(450),
                Call::MakeFrame(500)
            ]
        );
    }

    /// A short **forward** seek from a known live position decodes forward in place —
    /// `can_decode_forward` is true, so `seek` (the keyframe recreate) is never called.
    #[test]
    fn short_forward_seek_decodes_forward_without_a_keyframe_seek() {
        // Stream two frames (live position advances to ts 33), then a +200 ms tap.
        let h = spawn(MockBackendSpec::clip(&[0, 33, 66, 100, 133, 200, 233]));
        h.expect_opened();
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::ZERO);
        h.send(credit());
        assert_eq!(h.recv_frame().pts, Duration::from_millis(33));
        h.send(seek(200, 1));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.seek_generation, SeekGeneration(1));
        assert_eq!(
            f.pts,
            Duration::from_millis(200),
            "landed at the first ts ≥ 200"
        );
        let calls = h.finish();
        assert!(
            !calls.iter().any(|c| matches!(c, Call::Seek(_))),
            "a forward hop must never call seek(): {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, Call::CanDecodeForward(199))),
            "the forward decision was taken, at the landing slack"
        );
    }

    /// The generation race (Codex #2): a newer `SeekTo` injected **inside the run-up**
    /// (via the mock's self-send hook, after the first decode) supersedes the older
    /// seek — the stale landing must never publish, and only the newest generation
    /// reaches the consumer. The hook also injects g2's credit so the outcome is
    /// deterministic without thread timing.
    #[test]
    fn newer_seek_during_runup_discards_the_stale_landing() {
        // g1 seeks to 900 (a run-up). During the run-up's first decode, inject a newer
        // g2 seek to 100 (+ its credit) — the next run-up poll sees g2 and abandons g1.
        let h = spawn(
            MockBackendSpec::clip(&[0])
                .frames(every_100ms(10))
                .inject(vec![(1, seek(100, 2)), (1, credit())]),
        );
        h.expect_opened();
        h.send(seek(900, 1));
        let f = h.recv_frame();
        assert_eq!(
            f.seek_generation,
            SeekGeneration(2),
            "the stale g1 landing never flashed"
        );
        assert_eq!(f.pts, Duration::from_millis(100), "g2 landed at its target");
        h.expect_idle();
        let calls = h.finish();
        // g1 converted nothing (abandoned mid-run-up); g2 converted exactly one landing.
        let converts = calls
            .iter()
            .filter(|c| matches!(c, Call::Convert(_)))
            .count();
        assert_eq!(converts, 1, "only the surviving seek converts a landing");
    }

    /// The supersede-before-publish race: a newer `SeekTo` arrives before the older
    /// seek's landing can be credited — only the newer generation publishes.
    #[test]
    fn seek_superseded_before_publish_never_flashes_the_stale_frame() {
        let h = spawn(MockBackendSpec::clip(&[0]).frames(every_100ms(8)));
        h.expect_opened();
        // g1, then g2 supersedes, then a credit — g1's landing must never flash.
        h.send(seek(300, 1));
        h.send(seek(500, 2));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.seek_generation, SeekGeneration(2));
        assert!(f.pts >= Duration::from_millis(500));
        h.expect_idle();
        h.finish();
    }

    /// The FFmpeg planar prime (plan §5.1): a primed initial frame is served on the
    /// first credit *before* any fresh decode.
    #[test]
    fn primed_frame_is_served_before_any_fresh_decode() {
        // The primed frame (ts 0) publishes before the first scripted frame (ts 40).
        let h = spawn(MockBackendSpec::clip(&[40, 80]).primed(0));
        h.expect_opened();
        h.send(credit());
        assert_eq!(
            h.recv_frame().pts,
            Duration::ZERO,
            "the primed frame is served first"
        );
        h.send(credit());
        assert_eq!(
            h.recv_frame().pts,
            Duration::from_millis(40),
            "then the fresh decode"
        );
        h.finish();
    }

    /// …and a seek before that first credit **invalidates** the primed frame — it must
    /// never flash after the seek lands (the forward-path bug §5.1 guards).
    #[test]
    fn a_seek_before_the_first_credit_invalidates_the_primed_frame() {
        let h = spawn(MockBackendSpec::clip(&[0]).frames(every_100ms(4)).primed(0));
        h.expect_opened();
        h.send(seek(200, 1));
        h.send(credit());
        let f = h.recv_frame();
        assert_eq!(f.seek_generation, SeekGeneration(1));
        assert_eq!(
            f.pts,
            Duration::from_millis(200),
            "the landing, not the primed frame"
        );
        h.expect_idle(); // the invalidated primed frame does not also publish
        let calls = h.finish();
        assert_eq!(
            calls[0],
            Call::InvalidatePrimed,
            "the seek invalidates the prime first"
        );
    }

    /// After EOS the loop parks; a later `SeekTo` revives it (a replay/rewind) and the
    /// landing carries the new generation — no reopen at the loop level.
    #[test]
    fn seek_after_eos_replays_from_the_target() {
        let h = spawn(
            MockBackendSpec::clip(&[0]).frames(
                (0..3)
                    .map(|i| Frame {
                        ts: i * 100,
                        keyframe: true,
                    })
                    .collect(),
            ),
        );
        h.expect_opened();
        for _ in 0..3 {
            h.send(credit());
            let _ = h.recv_frame();
        }
        h.send(credit()); // drive to EOS + park
        match h.recv() {
            VideoProducerEvent::EndOfStream { .. } => {}
            other => panic!("expected EndOfStream, got {other:?}"),
        }
        // Replay: a seek to 0 revives the parked producer.
        h.send(seek(0, 1));
        h.send(credit());
        let replay = h.recv_frame();
        assert_eq!(
            replay.seek_generation,
            SeekGeneration(1),
            "the replay carries the seek gen"
        );
        assert_eq!(
            replay.pts,
            Duration::ZERO,
            "replay starts at the target (0)"
        );
        h.finish();
    }

    /// Stop with zero credits outstanding: the loop is blocked on `recv`, Stop reaches
    /// it, and it exits having produced no frame (the pacing invariant) — the backend
    /// is never even read.
    #[test]
    fn stop_with_no_credits_produces_no_frames() {
        let h = spawn(MockBackendSpec::clip(&[0, 100]));
        h.expect_opened();
        h.expect_idle(); // no credit → nothing produced
        let calls = h.finish();
        assert!(
            !calls
                .iter()
                .any(|c| matches!(c, Call::ReadFrame | Call::DecodeRaw)),
            "a credit-starved producer never reads the backend: {calls:?}"
        );
    }
}
