//! The `VideoSession` — silent bounded video playback (task #79, phase 4).
//!
//! A forward-only streaming player with constant memory: a demand-driven producer
//! (one credit = one frame), a byte/frame-budgeted decoded-frame queue, real-PTS
//! pacing on an injected monotonic clock, preroll, and the locked
//! **rebuffer-don't-drift** underrun policy. Duration-independent by construction —
//! the queue never holds more than [`crate::video::VIDEO_QUEUE_MAX_FRAMES`] frames
//! within the byte budget, whether the clip is 10 s or 2 h.
//!
//! Deliberately separate from `Playback` (Live Photos / GIF / avis keep their
//! retained-frames path untouched). Audio joins in phase 5 (the clock master swaps
//! from monotonic to [`crate::video::AudioClockSample`]s); seeking in phase 6 (the
//! `seek_generation` plumbing is already honored on the discard side).
//!
//! Shell-neutral and codec-free: producers are anything that speaks
//! [`VideoProducerEvent`]/[`VideoProducerMsg`] over channels — fakes in the unit
//! tests, the Media Foundation reader thread (`blaze_decode::run_video_producer`) in
//! the real app. Time is always passed in (`now: Instant`), never sampled here, so
//! every timing behavior is deterministic under test.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::video::{
    AudioClockSample, AudioClockState, Pace, SeekGeneration, VideoProducerEvent, VideoProducerMsg,
    VideoQueueBudget, VideoSessionId, VideoSessionState,
};
use blaze_decode::VideoFrame;

/// Frames that must be queued (or EOS known) before `Buffering` promotes to
/// `Playing` — half of the preroll; the other half is audio **ready-or-absent**.
/// This is a *ceiling*: preroll clamps to what the byte/frame budget can
/// actually admit (overhaul plan 1A) — a frame size the budget admits only once
/// (4K RGBA16F, oversized 8K) prerolls from one frame instead of deadlocking.
pub const PREROLL_FRAMES: usize = 2;

/// How long preroll waits for the shell's audio player to report ready before
/// degrading to silent playback (audio can still join later — the clock bridge
/// re-syncs). Bounds the damage of a wedged/slow audio path: never a hang.
pub const AUDIO_READY_TIMEOUT: Duration = Duration::from_secs(1);

/// How long a mid-play empty queue may starve before it becomes a true rebuffer
/// (freeze + `Buffering` + the shell pauses audio). Inside the window the
/// session holds the displayed frame, stays `Playing`, and the clock keeps
/// running against the master — a transient decode spike must never produce an
/// audible pause/resume (R2, overhaul plan 1B). EOS, decoder failure, and
/// paused playback never accrue starvation. Initial value per the plan; tune
/// from corpus traces (Phase 0B).
pub const STARVATION_REBUFFER: Duration = Duration::from_millis(300);

/// The bounded per-sample clock correction while audio is master (~4 Hz samples ⇒
/// up to ~200 ms/s of gentle convergence — far beyond any real clock drift).
const MAX_AUDIO_CORRECTION: Duration = Duration::from_millis(50);

/// An audio-vs-video clock gap past this is a discontinuity (audio started late,
/// device hiccup): hard re-anchor to the audio position — never smooth across it.
const AUDIO_HARD_REANCHOR: Duration = Duration::from_millis(500);
/// After a seek, sound this near the target has landed.
const AUDIO_SEEK_ACK: Duration = Duration::from_secs(1);
/// A new speed is heard after what's already on its way to the speakers, and the picture changes with
/// it (task #201). When the sound doesn't say so within this time, the picture goes ahead.
const SPEED_WAIT: Duration = Duration::from_secs(2);

/// Fallback inter-frame gap for a back-step before playback has taught us the real
/// one (30 fps). Presented-frame PTS deltas replace it as soon as they're observed.
const DEFAULT_FRAME_INTERVAL: Duration = Duration::from_millis(33);

/// A back-step seek lands on "the first frame ≥ target", so it aims slightly
/// *past* one interval back to absorb VFR jitter/rounding. Must stay under the
/// shortest real frame interval (120 fps ≈ 8.3 ms) or it would skip a frame.
const STEP_BACK_GUARD: Duration = Duration::from_millis(5);

/// PTS deltas above this are a hold or discontinuity (a VFR long hold, a seek
/// landing), not an inter-frame gap worth learning.
const MAX_FRAME_INTERVAL: Duration = Duration::from_millis(500);

/// What a [`VideoSession::step_frame`] did (task #79 follow-up: `,`/`.` on video).
#[derive(Debug)]
pub enum FrameStep {
    /// A forward step served straight from the decoded queue — present this now.
    Present(VideoFrame),
    /// A backward step launched as a paused seek to this target; the landing
    /// frame presents through `poll` like any paused seek.
    Seeking(Duration),
    /// Nothing to step: mid-seek, no decoded frame yet, or at a clip edge.
    None,
}

/// The producer's ends of the session channels. Handed to the platform producer
/// thread (or a test fake). Dropping it fails the session cleanly (disconnect ⇒
/// `Failed` unless EOS already arrived).
pub struct VideoSessionIo {
    pub events: Sender<VideoProducerEvent>,
    pub msgs: Receiver<VideoProducerMsg>,
    /// The producer's clone of the session's cancel flag (plan 1F): the session
    /// flips it on [`VideoSession::stop`] and the FFmpeg reader's interrupt callback
    /// aborts a blocking read, so a stuck network read retires the producer thread
    /// promptly instead of lingering on the per-op watchdog. Hand it to the
    /// producer (`run_ff_video_producer`'s `cancel`).
    pub cancel: Arc<AtomicBool>,
}

/// What one [`VideoSession::poll`] asks the shell to do.
#[derive(Debug, Default)]
pub struct SessionUpdate {
    /// Present this frame now (upload via the reusable present path, then drop —
    /// the CPU pixels' lifetime ends at upload). At most one per poll.
    pub present: Option<VideoFrame>,
    /// The state changed this poll (HUD/menu refresh hint).
    pub state_changed: bool,
    /// A seek landed this poll at this position (the landed frame's PTS) — and
    /// because only the *current* generation's landing clears the in-flight
    /// target, this fires exactly once per superseding seek run (plan 1D). The
    /// caller commits the platform audio seek from it, never from intermediate
    /// targets.
    pub seek_landed: Option<Duration>,
}

/// Monotonic session clock (phase 4: no audio, so this *is* the master clock).
/// `position` is media time; it advances only while anchored (Playing), freezes on
/// pause/rebuffer, and re-anchors **hard** on resume — never smoothed, so paused or
/// rebuffered wall time can never leak into media position (no drift).
#[derive(Debug)]
struct SessionClock {
    position: Duration,
    /// `Some(at)` while running: position was `self.position` at instant `at`.
    anchor: Option<Instant>,
    /// Media time per wall time: the playback speed (task #201).
    rate: f32,
}

impl SessionClock {
    fn new() -> Self {
        SessionClock {
            position: Duration::ZERO,
            anchor: None,
            rate: 1.0,
        }
    }

    fn position(&self, now: Instant) -> Duration {
        let Some(at) = self.anchor else {
            return self.position;
        };
        let wall = now.saturating_duration_since(at);
        let media = if self.rate == 1.0 {
            wall
        } else {
            wall.mul_f64(self.rate.into())
        };
        self.position + media
    }

    /// Go faster or slower from here on.
    fn set_rate(&mut self, rate: f32, now: Instant) {
        self.position = self.position(now);
        self.anchor = self.anchor.map(|_| now);
        self.rate = rate;
    }

    /// Freeze at the current position (pause / rebuffer entry).
    fn freeze(&mut self, now: Instant) {
        self.position = self.position(now);
        self.anchor = None;
    }

    /// Hard re-anchor and run from `position` (resume / first play / post-rebuffer).
    fn run_from(&mut self, position: Duration, now: Instant) {
        self.position = position;
        self.anchor = Some(now);
    }
}

/// Decoder and audio clocks remain local. Only navigation and presentation
/// need the offset of this part in a multi-clip movie.
#[derive(Clone, Copy, Debug)]
pub struct DiscPart {
    pub index: usize,
    pub start: Duration,
}

/// What the last presented frame actually used. The source profile
/// alone cannot tell us whether the decoder delivered usable metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoviOutput {
    Base,
    Mapped,
    Enhanced,
}

/// An in-app video playback: the session plus the item it plays (`AppCore::video`).
pub struct ActiveVideo {
    pub dovi_output: Option<DoviOutput>,
    pub part: Option<DiscPart>,
    /// The controls belong to the logical movie across reader changes.
    pub controls_id: VideoSessionId,
    /// Explicit poster pick or confirmed choice retained across disc parts.
    pub audio_choice: Option<blaze_decode::TrackLocator>,
    pub session: VideoSession,
    pub item: usize,
    /// Whether the shell audio player has been started for this session (set once
    /// the producer's `Opened` reports a track; silent clips never start one).
    pub audio_started: bool,
    /// The container the producer reads — filled synchronously for a path-backed
    /// item, and by the producer thread for an archive entry (its bytes fetch runs
    /// off the event loop; the slot is set *before* the producer can report
    /// `Opened`, so the audio start below always finds it). The audio player opens
    /// the same `Arc`-shared bytes: one resident copy per playing clip.
    pub media: std::sync::Arc<std::sync::OnceLock<crate::video::VideoInput>>,
    /// As its producer was told to, for a copied frame. A change in Settings is for the next film.
    pub deinterlace: bool,
    /// The shell audio player was paused for an in-flight seek run (plan 1D):
    /// set once per run at the first seek intent; cleared by the audio commit.
    /// While set, session `Playing` promotions do NOT resume audio — the commit
    /// owns the resume, so intermediate landings stay silent.
    pub scrub_audio_paused: bool,
    /// A landed seek position awaiting its ONE audio commit (plan 1D). Emitted
    /// as `SeekVideoAudio` only once the seek intent has settled; superseded by
    /// any newer seek intent.
    pub pending_audio_commit: Option<Duration>,
    /// When the last seek intent was issued — the commit waits until no new
    /// intent has arrived for the settle window, which coalesces held-key
    /// repeats and scrubber drags into one audio seek.
    pub last_seek_intent: Option<Instant>,
    /// The latest seek intent came from a scrubber drag that is still held. The
    /// bar paces drag seeks about 60 ms apart, as long as the quick-commit quiet
    /// window, so a drag waits out the full settle instead (no mid-drag audio).
    pub scrub_dragging: bool,
    /// Diagnostic only (`PB_AV_SYNC`): when the latest seek landed a frame, so the
    /// audio commit can report how far behind the picture it fired — the A/V-gap
    /// measurement (task #4 follow-up). Never read outside the trace.
    pub dbg_seek_land_at: Option<Instant>,
    /// A one-shot resume position to seek to as soon as the fresh session can
    /// accept a seek (task #94.2): set at start from the RAM-only resume map,
    /// consumed by `poll_video` once the session leaves `Opening`. The poster is
    /// held until it lands (the seek flushes the pre-resume frames by generation),
    /// so returning to a video jumps straight to where you left off with no
    /// start-flash. `None` = play from the beginning.
    pub resume_to: Option<Duration>,
    /// Shown paused where it was left, and nobody has pressed Play (task #179).
    pub parked: bool,
    /// What this session plays: the item's own file, or a Live Photo's companion
    /// motion clip (task #216), which turns on the Live Photo profile.
    pub clip: SessionClip,
    /// A Live Photo session's revert to the still, armed once when it ends.
    pub live_revert_at: Option<Instant>,
}

/// A Live Photo session opened ahead of `P` (task #216 plan §4.3): filled, not started,
/// held outside `AppCore::video` so nothing treats it as playing.
pub struct PreparedLive {
    pub active: ActiveVideo,
    /// When it was opened: polling gives up after [`PREPARE_GIVE_UP`] (an audio player that
    /// never reports ready must not keep the loop awake; `P` still prerolls normally).
    pub since: Instant,
    /// The decode fit and content generation it was made for; `P` drops it on a mismatch.
    pub fit: Option<blaze_decode::FitBox>,
    pub content_gen: u64,
    /// The head is queued; it is no longer polled until promoted or dropped.
    pub ready: bool,
}

/// How long a prepared session is polled before it is left as it is.
pub const PREPARE_GIVE_UP: Duration = Duration::from_secs(2);

/// Where a prepared session stands (task #216 plan §4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareState {
    /// Still opening or filling its head.
    Pending,
    /// The head is queued (and the audio player, if any, is ready): `P` can start at once.
    Ready,
    /// The clip failed to open or decoded nothing.
    Failed,
}

/// What a session plays (task #216). The session stays keyed by its item either way,
/// so navigation, stale guards and teardown don't change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SessionClip {
    /// The item's own file: a video, with all its controls.
    #[default]
    Own,
    /// A Live Photo's companion motion clip, played for its still. No timeline, track
    /// menus, media keys or resume position; Space keeps browsing.
    LivePhoto { motion: std::path::PathBuf },
}

impl SessionClip {
    pub fn is_live_photo(&self) -> bool {
        matches!(self, SessionClip::LivePhoto { .. })
    }
}

impl ActiveVideo {
    pub(crate) fn movie_position(&self, now: Instant) -> Duration {
        self.part.map_or(Duration::ZERO, |part| part.start) + self.clip_position(now)
    }

    /// The place in the file that's playing: a disc's feature can be several, each with its own
    /// clock, which is the one its sound follows.
    pub(crate) fn clip_position(&self, now: Instant) -> Duration {
        match (self.part, self.resume_to) {
            (Some(_), Some(place)) => place,
            _ => self.session.desired_position(now),
        }
    }

    pub(crate) fn play_intent(&self) -> bool {
        if self.part.is_some() && self.session.state() == VideoSessionState::Opening {
            self.session.resume_after_seek
        } else {
            self.session.play_intent()
        }
    }

    // While opening, remember only the latest clip-local request. This
    // avoids losing the release point if a seek crosses a slow SMB join.
    pub(crate) fn open_part(&mut self, part: DiscPart, local: Duration, play: bool, held: bool) {
        self.part = Some(part);
        self.session.resume_after_seek = play;
        self.resume_to = (!local.is_zero() || !play || held).then_some(local);
        self.scrub_dragging = held;
    }

    /// Bundle a session with its item; the media slot starts empty (the starter
    /// fills it — synchronously for a path, from the fetch thread for bytes).
    pub fn new(session: VideoSession, item: usize) -> Self {
        ActiveVideo {
            dovi_output: None,
            part: None,
            controls_id: session.id,
            audio_choice: None,
            session,
            item,
            audio_started: false,
            media: std::sync::Arc::new(std::sync::OnceLock::new()),
            deinterlace: true,
            scrub_audio_paused: false,
            pending_audio_commit: None,
            last_seek_intent: None,
            scrub_dragging: false,
            dbg_seek_land_at: None,
            resume_to: None,
            parked: false,
            clip: SessionClip::Own,
            live_revert_at: None,
        }
    }
}

/// See the module docs. Construct with [`VideoSession::new`], hand the returned
/// [`VideoSessionIo`] to a producer, then drive `poll` every tick and the command
/// methods from user input.
pub struct VideoSession {
    pub id: VideoSessionId,
    generation: SeekGeneration,
    state: VideoSessionState,
    budget: VideoQueueBudget,
    /// Expected bytes of one fitted frame — the credit-granting estimate (the
    /// session fixes output geometry, so this is constant and accurate).
    frame_bytes: u64,
    events: Receiver<VideoProducerEvent>,
    to_producer: Sender<VideoProducerMsg>,
    /// Cancel flag shared with the producer (plan 1F): set in [`Self::stop`] to abort
    /// a blocking reader read promptly (in addition to the `Stop` message, which a
    /// blocked read can't hear until the watchdog fires).
    cancel: Arc<AtomicBool>,
    queue: VecDeque<VideoFrame>,
    queued_bytes: u64,
    /// Credits granted whose frames haven't arrived yet. They count against the
    /// budget as `frame_bytes` each, so credits + queue can never overshoot it.
    credits_out: usize,
    clock: SessionClock,
    /// PTS of the frame currently on screen (parked frame at EOS/pause).
    pub current_pts: Option<Duration>,
    /// A frame has been handed to the renderer, by playing or by landing.
    pictured: bool,
    /// Stream facts from `Opened` (duration drives the phase-6 HUD/seek clamp).
    pub duration: Option<Duration>,
    eos: bool,
    /// Why the session failed, for the shell's error surface.
    pub error: Option<String>,
    /// True once playback ever started — distinguishes an initial fill from a
    /// mid-play rebuffer when leaving `Buffering`.
    started: bool,
    /// Whether the stream has an audio track (from `Opened`; `None` until then).
    has_audio: Option<bool>,
    /// The latest shell audio-clock sample and when it arrived here.
    audio_last: Option<(AudioClockSample, Instant)>,
    /// The speed that will be heard soon, and since when it's wanted (task #201).
    next_speed: Option<(f32, Instant)>,
    /// Frame PTS and signed pacing adjustment at the instant of audio_last.
    /// Comparing that audio sample with a *later* frame would invent up to 250 ms of drift.
    sync_pair: Option<(Duration, f64)>,
    /// Audio is broken (player failed): playback continues silently on the
    /// monotonic clock — never a session failure.
    audio_failed: bool,
    /// Playing without sound on purpose (a muted Live Photo, task #216): like a failed
    /// player for preroll, but the track is still there and unmuting can open one.
    silent: bool,
    /// When preroll first started waiting on audio readiness (bounds the wait).
    audio_wait_since: Option<Instant>,
    /// Whether the landing of the in-flight seek resumes playback (`false` = the
    /// pre-seek state was paused: land, present one frame, stay paused). `true`
    /// outside of seeks (the normal fill promotes to Playing).
    resume_after_seek: bool,
    /// The **desired** seek target while one is in flight — held keys scrub
    /// relative to this (the intent), not to whatever last landed. Cleared on
    /// landing.
    desired_seek: Option<Duration>,
    // Preserve one in-flight reposition until it yields a picture. At most
    // one newer pointer target waits, and mouse-up bypasses this entirely.
    preview_pending: bool,
    scrub_target: Option<Duration>,
    /// Ignore audio-clock corrections until a sample lands near this target: a
    /// straggler sample carrying the pre-seek position must not yank the clock
    /// back (the audio "ack" of the plan's seek step 6).
    ///
    /// With how near counts as there.
    audio_seek_ack: Option<(Duration, Duration)>,
    /// The sound has been ready to play at least once.
    audio_joined: bool,
    /// The learned inter-frame gap (the last consecutive presented-PTS delta) —
    /// what a one-frame back-step subtracts. `None` until two frames have shown.
    frame_interval: Option<Duration>,
    /// When the mid-play queue first polled empty (plan 1B): the short-starvation
    /// clock. `None` whenever a frame is queued, paused, seeking, or rebuffering.
    starved_since: Option<Instant>,
    /// Late frames discarded by the catch-up drain (plan 1C) — a session-lifetime
    /// counter for the 0B diagnostics; presented frames are not counted.
    dropped_frames: u64,
    /// Mid-play starvation **rebuffers** (the freeze-don't-drift path) — the
    /// other stutter flavor the `PB_TRACE` session diag reports: a network read
    /// spike that empties the queue freezes rather than drops, so a diag with
    /// `dropped=0` alone can't prove smoothness. Initial preroll and seeks are
    /// not counted; only a sustained underrun while playing is.
    rebuffers: u64,
}

impl VideoSession {
    /// A session plus the producer-side channel ends. `frame_bytes` is the fitted
    /// output frame size (w×h×4 for RGBA8).
    pub fn new(id: VideoSessionId, frame_bytes: u64) -> (VideoSession, VideoSessionIo) {
        Self::with_budget(id, frame_bytes, VideoQueueBudget::default())
    }

    /// Test/tuning constructor with an explicit budget.
    pub fn with_budget(
        id: VideoSessionId,
        frame_bytes: u64,
        budget: VideoQueueBudget,
    ) -> (VideoSession, VideoSessionIo) {
        let (events_tx, events_rx) = channel();
        let (msgs_tx, msgs_rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let session = VideoSession {
            id,
            generation: SeekGeneration::FIRST,
            state: VideoSessionState::Opening,
            budget,
            frame_bytes: frame_bytes.max(1),
            events: events_rx,
            to_producer: msgs_tx,
            cancel: cancel.clone(),
            queue: VecDeque::new(),
            queued_bytes: 0,
            credits_out: 0,
            clock: SessionClock::new(),
            current_pts: None,
            pictured: false,
            duration: None,
            eos: false,
            error: None,
            started: false,
            has_audio: None,
            audio_last: None,
            next_speed: None,
            sync_pair: None,
            audio_failed: false,
            silent: false,
            audio_wait_since: None,
            resume_after_seek: true,
            desired_seek: None,
            preview_pending: false,
            scrub_target: None,
            audio_seek_ack: None,
            audio_joined: false,
            frame_interval: None,
            starved_since: None,
            dropped_frames: 0,
            rebuffers: 0,
        };
        (
            session,
            VideoSessionIo {
                events: events_tx,
                msgs: msgs_rx,
                cancel,
            },
        )
    }

    pub fn state(&self) -> VideoSessionState {
        self.state
    }

    /// Prepare mode (task #216 plan §4.3): fill the head of the queue for an instant
    /// start without starting anything. Drains producer events and grants credits up to
    /// the preroll head (one at a time until `Opened` reports the real frame size); never
    /// pops a frame, never starts the clock, never leaves `Opening`. Promoting the session
    /// later is just the ordinary [`poll`](Self::poll), which prerolls from the queued head.
    pub(crate) fn poll_prepare(&mut self) -> PrepareState {
        let mut update = SessionUpdate::default();
        self.drain_events(&mut update);
        if self.state.is_terminal() {
            return PrepareState::Failed;
        }
        if self.eos {
            // A short clip: whatever is queued is the whole thing. Nothing is a failure.
            return if self.queue.is_empty() {
                PrepareState::Failed
            } else {
                PrepareState::Ready
            };
        }
        let head = if self.has_audio.is_some() {
            self.effective_preroll()
        } else {
            1 // before `Opened`, the frame-size estimate can undercount (fp16)
        };
        while self.queue.len() + self.credits_out < head {
            let bytes = self.queued_bytes + self.credits_out as u64 * self.frame_bytes;
            let frames = self.queue.len() + self.credits_out;
            if !self.budget.admits(bytes, frames, self.frame_bytes) {
                break;
            }
            if self.to_producer.send(VideoProducerMsg::Credit).is_err() {
                break; // producer gone; the next drain reports it
            }
            self.credits_out += 1;
        }
        let audio_ready = self.audio_failed
            || self.silent
            || !matches!(self.has_audio, Some(true))
            || self.audio_last.as_ref().is_some_and(|(s, _)| {
                matches!(
                    s.state,
                    AudioClockState::Paused | AudioClockState::Playing | AudioClockState::Ended
                )
            });
        if self.has_audio.is_some() && self.queue.len() >= head && audio_ready {
            PrepareState::Ready
        } else {
            PrepareState::Pending
        }
    }

    /// Play without sound and without waiting for an audio player: a muted Live Photo
    /// (task #216), where opening the player only delayed the first frame.
    pub(crate) fn play_silent(&mut self) {
        self.silent = true;
    }

    #[cfg(test)]
    pub(crate) fn force_has_audio_for_test(&mut self, has: bool) {
        self.has_audio = Some(has);
    }

    /// Whether [`play_silent`](Self::play_silent) left this session without sound.
    pub(crate) fn is_silent(&self) -> bool {
        self.silent
    }

    /// Whether a session still opening or filling will play once its first frame lands
    /// (`false` lands paused on that frame). Task #216: `P` while a Live Photo opens.
    pub(crate) fn open_intent(&self) -> bool {
        self.resume_after_seek
    }

    /// Set [`open_intent`](Self::open_intent) while the session is still opening or
    /// filling; later it changes nothing.
    pub(crate) fn set_open_intent(&mut self, play: bool) {
        if matches!(
            self.state,
            VideoSessionState::Opening | VideoSessionState::Buffering
        ) && self.desired_seek.is_none()
        {
            self.resume_after_seek = play;
        }
    }

    /// What playback will do once the current seek or refill finishes. The
    /// clock can be held while the controls should still offer Pause.
    pub(crate) fn play_intent(&self) -> bool {
        use VideoSessionState::*;
        match self.state {
            Playing => true,
            Seeking | Buffering => self.resume_after_seek,
            Opening | Paused | Ended | Failed | Stopped => false,
        }
    }

    /// Play faster or slower from here on (task #201). The sound's player is told by the shell, and
    /// what it has already sent to the speakers keeps its speed. The picture changes when that's over.
    pub fn set_speed(&mut self, speed: f32, now: Instant) {
        let heard = self
            .audio_last
            .is_some_and(|(s, _)| s.state == AudioClockState::Playing);
        if self.state == VideoSessionState::Playing && heard && self.audio_seek_ack.is_none() {
            self.next_speed = Some((speed, now));
        } else {
            self.next_speed = None;
            self.change_speed(speed, now);
        }
    }

    fn change_speed(&mut self, speed: f32, now: Instant) {
        self.clock.set_rate(speed, now);
        self.tell_pace(now);
    }

    /// Don't wait for the sound any longer.
    fn speed_is_due(&mut self, now: Instant) {
        if let Some((speed, _)) = self.next_speed.take() {
            self.change_speed(speed, now);
        }
    }

    /// The picture will change its speed with the sound. The shell looks at its clock more often then.
    pub fn waits_for_sound(&self) -> bool {
        self.next_speed.is_some()
    }

    /// Media position right now (frozen while paused/buffering/ended).
    pub fn position(&self, now: Instant) -> Duration {
        self.clock.position(now)
    }

    /// Whether the tick loop must keep polling (any non-terminal, non-parked state).
    pub fn is_active(&self) -> bool {
        !matches!(
            self.state,
            VideoSessionState::Failed | VideoSessionState::Stopped | VideoSessionState::Ended
        ) || !self.queue.is_empty()
    }

    /// Whether a tick could change anything. A paused film whose picture has landed, with no seek,
    /// scrub or speed on its way, waits for a command: it costs no more than a photo (task #179), even
    /// for hours, parked or paused.
    pub fn needs_polling(&self) -> bool {
        if !self.is_active() {
            return false;
        }
        let sound_to_hear = !self.audio_failed && !self.silent && self.has_audio != Some(false);
        let settled = self.state == VideoSessionState::Paused
            && self.desired_seek.is_none()
            && self.scrub_target.is_none()
            && !self.preview_pending
            && self.next_speed.is_none()
            && (self.audio_seek_ack.is_none() || !sound_to_hear);
        !settled
    }

    /// The per-tick drive: absorb producer events, run the state machine, grant
    /// credits, and return at most one frame to present.
    pub fn poll(&mut self, now: Instant) -> SessionUpdate {
        let update = self.poll_once(now);
        self.pictured |= update.present.is_some();
        update
    }

    /// Whether it has given the renderer a picture of its own (task #179).
    pub fn has_shown_a_picture(&self) -> bool {
        self.pictured
    }

    fn poll_once(&mut self, now: Instant) -> SessionUpdate {
        let mut update = SessionUpdate::default();
        if self.state.is_terminal() {
            return update;
        }
        self.drain_events(&mut update);
        if self.state.is_terminal() {
            update.present = None;
            return update;
        }

        if self.preview_pending && (update.present.is_some() || !self.queue.is_empty() || self.eos)
        {
            self.preview_pending = false;
            if let Some(target) = self.scrub_target.take() {
                // An exact frame can serve as the preview too. Never start
                // the clock or commit audio at this superseded position.
                update.present = self.queue.pop_front().or(update.present);
                self.scrub_to(target, now);
                return update;
            }
        }
        use VideoSessionState::*;
        // A bounded fall-through loop so a promotion chains into its consequence
        // within ONE poll (Opening→Buffering when events arrived before the first
        // poll; Buffering→Playing presents the first frame immediately instead of
        // one tick late). At most one frame presents per poll either way.
        for _ in 0..3 {
            match self.state {
                Opening => {
                    // First signs of life move us into the fill; `Opened` alone is
                    // enough (facts arrived, decode underway).
                    if self.duration.is_some() || !self.queue.is_empty() || self.eos {
                        self.transition(Buffering, &mut update);
                        continue;
                    }
                }
                Buffering => {
                    // A paused seek needs only its landing frame: present it once
                    // and hold (the plan: "a seek while paused stays paused but
                    // updates the displayed frame").
                    if !self.resume_after_seek && !self.queue.is_empty() {
                        let frame = self.queue.pop_front().expect("checked non-empty");
                        self.queued_bytes = self.queued_bytes.saturating_sub(frame.byte_len());
                        self.clock.position = frame.pts;
                        self.clock.anchor = None;
                        self.current_pts = Some(frame.pts);
                        if self.desired_seek.take().is_some() {
                            update.seek_landed = Some(frame.pts);
                        }
                        self.started = true;
                        self.resume_after_seek = true; // one-shot; back to default
                        update.present = Some(frame);
                        self.transition(Paused, &mut update);
                    } else if self.preroll_satisfied(now) {
                        if let Some(front_pts) = self.queue.front().map(|f| f.pts) {
                            // Initial fill and seek landings anchor at the landed
                            // frame's PTS (within one frame interval of the seek
                            // target — the documented tolerance); a plain rebuffer
                            // resumes from the frozen position. Hard re-anchor in
                            // every case — the stall never advances media time.
                            let landing = self.desired_seek.take().is_some();
                            if landing {
                                update.seek_landed = Some(front_pts);
                            }
                            let from = if self.started && !landing {
                                self.clock.position
                            } else {
                                front_pts
                            };
                            self.clock.run_from(from, now);
                            self.started = true;
                            self.transition(Playing, &mut update);
                            continue;
                        } else if self.eos {
                            // EOS with nothing queued: an empty stream, a rebuffer
                            // that drained into EOS, or a seek landing at the very
                            // end — park where the clock froze.
                            self.desired_seek = None;
                            self.clock.freeze(now);
                            self.transition(Ended, &mut update);
                        }
                    }
                }
                Seeking => {
                    // The landing frame (new generation — stale ones were discarded
                    // in the drain) or the stream's end moves us into the refill.
                    if !self.queue.is_empty() || self.eos {
                        self.transition(Buffering, &mut update);
                        continue;
                    }
                }
                Playing => {
                    // Drain the whole due run against ONE authoritative position
                    // read, present only the newest due frame, and account the
                    // older ones as drops (plan 1C) — once behind, playback
                    // catches up in a single tick instead of a late one-per-tick
                    // crawl. At most one upload/draw still happens per poll.
                    // Future frames, paused-seek landings, frame-step results,
                    // and the EOS parked frame are never dropped (the first is
                    // never due; the rest never pass through this arm).
                    let since = self.next_speed.map(|(_, since)| since);
                    if since.is_some_and(|s| now.saturating_duration_since(s) >= SPEED_WAIT) {
                        self.speed_is_due(now);
                    }
                    let pos = self.clock.position(now);
                    let mut newest_due: Option<VideoFrame> = None;
                    while self.queue.front().is_some_and(|f| f.pts <= pos) {
                        let frame = self.queue.pop_front().expect("front checked");
                        self.queued_bytes = self.queued_bytes.saturating_sub(frame.byte_len());
                        // Interval learning stays per-frame (dropped frames
                        // included): a presented-only delta would span the
                        // dropped run and teach a multiple of the real gap.
                        self.note_interval(frame.pts);
                        self.current_pts = Some(frame.pts);
                        if newest_due.replace(frame).is_some() {
                            self.dropped_frames += 1;
                        }
                    }
                    if let Some(frame) = newest_due {
                        self.starved_since = None;
                        update.present = Some(frame);
                    } else if self.queue.is_empty() {
                        if self.eos {
                            // True end: park on the last presented frame.
                            self.starved_since = None;
                            self.clock.freeze(now);
                            self.transition(Ended, &mut update);
                        } else {
                            // Short starvation (plan 1B): hold the displayed
                            // frame, stay Playing, keep the clock running with
                            // the master — the shell pauses audio only on a
                            // Buffering transition, so a transient decode
                            // spike stays inaudible. Sustained starvation is a
                            // real underrun: rebuffer, don't drift — freeze,
                            // refill to preroll, hard re-anchor on resume.
                            let since = *self.starved_since.get_or_insert(now);
                            if now.saturating_duration_since(since) >= STARVATION_REBUFFER {
                                self.starved_since = None;
                                self.trace_sync("rebuffer", now);
                                self.sync_pair = None;
                                self.rebuffers += 1; // the diag's freeze counter
                                self.clock.freeze(now);
                                self.transition(Buffering, &mut update);
                            }
                        }
                    } else {
                        // A future frame is queued — not starving, just early.
                        self.starved_since = None;
                    }
                }
                Paused | Ended | Failed | Stopped => {}
            }
            break;
        }

        // The shell seeks audio to the frame we landed on. A transport
        // stream can land several seconds past the requested time, outside
        // the stale-sample guard. Waiting for the original target then
        // rejects every subsequent audio clock, even as playback continues.
        if let Some(landed) = update.seek_landed {
            self.audio_seek_ack = Some((landed, AUDIO_SEEK_ACK));
        }
        self.grant_credits(now);
        update
    }

    /// Seek by a signed step from the **desired** position (task #79 phase 6) —
    /// the in-flight seek target when one exists, else the current position — so
    /// a held key scrubs the intent even while landings lag behind. Returns the
    /// clamped target (for the shell's audio seek + OSD).
    pub fn seek_by(&mut self, back: bool, step: Duration, now: Instant) -> Option<Duration> {
        let base = self.desired_position(now);
        let target = if back {
            base.saturating_sub(step)
        } else {
            base + step
        };
        self.seek_to(target, now, None)
    }

    /// While dragging, tolerate at most one pointer step of error, capped
    /// at ten seconds. A fine adjustment must not jump back a whole GOP.
    pub(crate) fn scrub_to(&mut self, target: Duration, now: Instant) -> Option<Duration> {
        if self.preview_pending && self.state == VideoSessionState::Seeking {
            let target = self.clamp_target(target);
            self.scrub_target = (self.desired_seek != Some(target)).then_some(target);
            return Some(target);
        }
        let window = target
            .abs_diff(self.desired_position(now))
            .min(Duration::from_secs(10));
        self.seek_with_preview(target, now, None, window)
    }

    /// Replay from the top (P on an ended clip): a seek to 0 that resumes.
    pub fn replay(&mut self, now: Instant) -> Option<Duration> {
        self.seek_to(Duration::ZERO, now, Some(true))
    }

    /// Land a seek per the plan's 8-step spec (task #79 phase 6): clamp, bump the
    /// generation + flush, tell the producer (it recreates its reader positioned
    /// at the target and decodes forward), then the landing frame arrives under
    /// the new generation and `poll` re-anchors — resuming only if playing before
    /// (`resume`: `None` derives from the current state; `Some` overrides, for
    /// replay). Latest-value: calling again supersedes every stage of the last.
    /// Returns the clamped target, `None` if the session can't seek right now.
    pub fn seek_to(
        &mut self,
        target: Duration,
        now: Instant,
        resume: Option<bool>,
    ) -> Option<Duration> {
        self.seek_with_preview(target, now, resume, Duration::ZERO)
    }

    pub(crate) fn finish_scrub(&mut self, now: Instant) {
        if let Some(target) = self.scrub_target.take() {
            self.seek_to(target, now, None);
        }
        self.preview_pending = false;
    }

    fn clamp_target(&self, target: Duration) -> Duration {
        self.duration.map_or(target, |d| {
            target.min(d.saturating_sub(Duration::from_millis(100)))
        })
    }

    fn seek_with_preview(
        &mut self,
        target: Duration,
        now: Instant,
        resume: Option<bool>,
        preview_window: Duration,
    ) -> Option<Duration> {
        use VideoSessionState::*;
        if matches!(self.state, Opening | Failed | Stopped) {
            return None;
        }
        // Clamp inside the end: MF errors (0xC00D36E5) on a past-EOS position
        // rather than clamping, so the session clamps FIRST (spike-verified).
        let target = self.clamp_target(target);
        self.preview_pending = !preview_window.is_zero();
        self.scrub_target = None;
        // Resume intent: keep a playing clip playing; a paused seek stays paused
        // but shows its landing frame. Chained seeks keep the original intent.
        self.resume_after_seek = resume.unwrap_or_else(|| self.play_intent());
        // Flush: a bumped generation makes every in-flight frame stale (the
        // consumer-side discard), and the queue empties now. Credits reset —
        // the SeekTo zeroes the producer's balance, so only the fresh grants
        // (sent after it, in channel order) count.
        self.generation = self.generation.next();
        self.queue.clear();
        self.queued_bytes = 0;
        self.credits_out = 0;
        self.eos = false;
        self.starved_since = None;
        if crate::app_core_impl::blaze_trace() {
            eprintln!(
                "[blaze-video] seek target_ms={:.1} {}",
                target.as_secs_f64() * 1000.0,
                self.sync_diag(now)
            );
        }
        self.sync_pair = None;
        self.speed_is_due(now);
        self.desired_seek = Some(target);
        self.audio_seek_ack = Some((target, AUDIO_SEEK_ACK));
        // Freeze the clock AT the target: the HUD shows where we're going while
        // the landing is in flight; the landing frame re-anchors precisely.
        self.clock.position = target;
        self.clock.anchor = None;
        let _ = self.to_producer.send(VideoProducerMsg::SeekTo {
            target,
            generation: self.generation,
            preview_window,
        });
        if self.state != VideoSessionState::Seeking {
            self.state = VideoSessionState::Seeking;
        }
        // Fresh credits follow the SeekTo immediately so the landing frame (which
        // consumes one) never waits a tick.
        self.grant_credits(now);
        Some(target)
    }

    /// The desired seek target if one is in flight, else the current position —
    /// what the OSD shows and what the next relative seek steps from.
    pub fn desired_position(&self, now: Instant) -> Duration {
        self.scrub_target
            .or(self.desired_seek)
            .unwrap_or_else(|| self.position(now))
    }

    /// The target clock can lead the displayed picture through both the
    /// seek and the short preroll before presentation.
    pub(crate) fn awaiting_seek_frame(&self) -> bool {
        self.desired_seek.is_some()
    }

    /// One-frame step (task #79 follow-up: `,`/`.` on a video). The caller pauses
    /// a playing session first (stepping is scrubbing, not playback). Forward pops
    /// the next decoded frame off the queue and freezes the clock at its PTS —
    /// instant, no reader work. Backward is a paused seek to one frame interval
    /// before the desired position (the learned PTS delta, 30 fps before any
    /// playback): the landing presents once and stays paused, like any paused seek.
    pub fn step_frame(&mut self, forward: bool, now: Instant) -> FrameStep {
        use VideoSessionState::*;
        debug_assert_ne!(self.state, Playing, "pause before stepping");
        if forward {
            // Only a settled session can serve from its queue — mid-seek/rebuffer
            // the queue belongs to an in-flight landing; let it land first.
            if !matches!(self.state, Paused | Ended) {
                return FrameStep::None;
            }
            if self.clock.rate > 1.0 {
                // The queue has gaps then. The next frame is the first one a little further on.
                let gap = self.frame_interval.unwrap_or(DEFAULT_FRAME_INTERVAL) / 3;
                let from = self.current_pts.unwrap_or(self.clock.position);
                return match self.seek_to(from + gap, now, Some(false)) {
                    Some(target) => FrameStep::Seeking(target),
                    None => FrameStep::None,
                };
            }
            let Some(frame) = self.queue.pop_front() else {
                // Ended (nothing past the last frame) or the producer hasn't
                // caught up yet — a held key simply retries next repeat.
                return FrameStep::None;
            };
            self.queued_bytes = self.queued_bytes.saturating_sub(frame.byte_len());
            self.note_interval(frame.pts);
            self.current_pts = Some(frame.pts);
            self.clock.position = frame.pts;
            self.clock.anchor = None;
            self.grant_credits(now);
            FrameStep::Present(frame)
        } else {
            let base = self.desired_position(now);
            if base.is_zero() {
                return FrameStep::None; // already at the first frame
            }
            let step = self.frame_interval.unwrap_or(DEFAULT_FRAME_INTERVAL) + STEP_BACK_GUARD;
            match self.seek_to(base.saturating_sub(step), now, Some(false)) {
                Some(target) => FrameStep::Seeking(target),
                None => FrameStep::None,
            }
        }
    }

    /// Learn the inter-frame gap from a consecutive presented-PTS delta. Guarded:
    /// a backward jump (a seek landing) or a long hold/discontinuity teaches nothing.
    fn note_interval(&mut self, pts: Duration) {
        if self.clock.rate > 1.0 {
            return; // frames were left out
        }
        if let Some(prev) = self.current_pts {
            if let Some(d) = pts.checked_sub(prev) {
                if d > Duration::ZERO && d <= MAX_FRAME_INTERVAL {
                    self.frame_interval = Some(d);
                }
            }
        }
    }

    /// Pause (freeze the clock; the current frame holds). Paused playback never
    /// accrues starvation (plan 1B) — the window restarts fresh after resume.
    pub fn pause(&mut self, now: Instant) {
        if self.state == VideoSessionState::Playing {
            self.speed_is_due(now);
            self.starved_since = None;
            self.clock.freeze(now);
            if self.clock.rate > 1.0 {
                self.tell_pace(now); // nothing gets late now
            }
            self.trace_sync("pause", now);
            self.sync_pair = None;
            self.state = VideoSessionState::Paused;
        }
    }

    /// Resume from pause (hard re-anchor at the frozen position).
    pub fn resume(&mut self, now: Instant) {
        if self.state == VideoSessionState::Paused {
            let pos = self.clock.position;
            self.clock.run_from(pos, now);
            self.trace_sync("resume", now);
            self.state = VideoSessionState::Playing;
        }
    }

    /// Pause or play, while the frame that decides about it isn't here yet.
    pub(crate) fn turn_intent(&mut self) {
        use VideoSessionState::*;
        if matches!(self.state, Opening | Seeking | Buffering) {
            self.resume_after_seek = !self.resume_after_seek;
        }
    }

    /// It was paused for something that's over, and in the meantime someone has gone elsewhere in it.
    pub fn play_after_seek(&mut self) {
        if self.state == VideoSessionState::Seeking {
            self.resume_after_seek = true;
        }
    }

    /// Tear down: tell the producer to stop and go terminal. The producer also
    /// treats channel disconnect (this session being dropped) as `Stop`, so
    /// resources retire even without this being called.
    pub fn stop(&mut self) {
        if !self.state.is_terminal() {
            // Flip the shared cancel flag BEFORE the Stop message (plan 1F): a
            // producer blocked in a network read can't hear Stop, but the interrupt
            // callback aborts the read at once, so the thread retires promptly.
            self.cancel.store(true, Ordering::Relaxed);
            let _ = self.to_producer.send(VideoProducerMsg::Stop);
            self.state = VideoSessionState::Stopped;
            self.queue.clear();
            self.queued_bytes = 0;
        }
    }

    /// [`PREROLL_FRAMES`] clamped to what the budget can actually admit at the
    /// current negotiated frame size (plan 1A): a frame in (budget/2, budget]
    /// fits only once, and an oversized frame (one-frame exception) computes to
    /// zero — both preroll from one frame rather than deadlock in `Buffering`.
    fn effective_preroll(&self) -> usize {
        let by_bytes =
            usize::try_from(self.budget.max_bytes / self.frame_bytes.max(1)).unwrap_or(usize::MAX);
        PREROLL_FRAMES
            .min(by_bytes.min(self.budget.max_frames))
            .max(1)
    }

    fn preroll_satisfied(&mut self, now: Instant) -> bool {
        let frames_ready = self.queue.len() >= self.effective_preroll() || self.eos;
        frames_ready && self.audio_ready_or_absent(now)
    }

    /// The audio half of preroll (plan: "2 frames + audio **ready-or-absent**").
    /// Absent, failed, or unknown-yet audio never gates; present audio gets
    /// [`AUDIO_READY_TIMEOUT`] to report ready before playback degrades to silent
    /// (a late-joining player still re-syncs through the clock bridge).
    fn audio_ready_or_absent(&mut self, now: Instant) -> bool {
        if self.audio_failed || self.silent || !matches!(self.has_audio, Some(true)) {
            return true;
        }
        let ready = self.audio_last.as_ref().is_some_and(|(s, _)| {
            matches!(
                s.state,
                AudioClockState::Paused | AudioClockState::Playing | AudioClockState::Ended
            )
        });
        if ready {
            return true;
        }
        let since = *self.audio_wait_since.get_or_insert(now);
        now.saturating_duration_since(since) >= AUDIO_READY_TIMEOUT
    }

    /// The sound opened after the picture had given up waiting and started: where it has to join.
    /// It would start from the beginning, and the picture follows it.
    fn late_audio(&mut self, sample: &AudioClockSample, now: Instant) -> Option<Duration> {
        use AudioClockState::{Ended, Paused, Playing};
        let ready = matches!(sample.state, Paused | Playing | Ended);
        let first = ready && !self.audio_joined;
        self.audio_joined |= ready;
        let picture = self.clock.position(now);
        let behind = picture.saturating_sub(sample.position);
        let started = matches!(
            self.state,
            VideoSessionState::Playing | VideoSessionState::Paused
        );
        let late = first
            && sample.state != Ended
            && started
            && self.audio_seek_ack.is_none()
            && behind > AUDIO_HARD_REANCHOR;
        // Until it lands it plays on from the beginning, which mustn't count as being there.
        late.then(|| {
            self.audio_seek_ack = Some((picture, (behind / 2).min(AUDIO_SEEK_ACK)));
            picture
        })
    }

    /// Shell → session: the platform audio player's latest clock sample. While
    /// both sides play, audio is the **master clock**: small gaps converge via
    /// bounded corrections (never a visible jump); a large gap is a discontinuity
    /// and re-anchors hard. `Failed` flips to permanent silent fallback (the
    /// monotonic clock — playback never dies with the audio).
    ///
    /// Returns where the player has to seek, when its sound opened late.
    pub fn on_audio_clock(&mut self, sample: AudioClockSample, now: Instant) -> Option<Duration> {
        if sample.session_id != self.id {
            return None; // a straggler from a replaced player must not re-anchor us
        }
        let previous = self.audio_last.map(|(s, _)| s.state);
        if sample.state == AudioClockState::Buffering && previous == Some(AudioClockState::Playing)
        {
            self.trace_sync("audio-buffering", now);
        }
        self.sync_pair = None;
        if sample.state == AudioClockState::Failed {
            self.audio_failed = true;
            self.audio_last = None;
            return None;
        }
        if let Some(position) = self.late_audio(&sample, now) {
            self.audio_last = Some((sample, now));
            return Some(position);
        }
        // The audio "ack" after a seek (plan step 6): until a sample lands near
        // the target, its position is the stale pre-seek one — record readiness
        // but apply no correction (a stale sample must not yank the clock back).
        let waiting = self.audio_seek_ack.is_some();
        if let Some((target, within)) = self.audio_seek_ack {
            let gap = sample.position.abs_diff(target);
            if gap <= within {
                self.audio_seek_ack = None; // acked — corrections resume below
            } else {
                self.audio_last = Some((sample, now));
                return None;
            }
        }
        let mut discontinuity = false;
        if self.state == VideoSessionState::Playing && sample.state == AudioClockState::Playing {
            let next = self.next_speed.map(|(speed, _)| speed);
            if next.is_some_and(|n| sample.speed.is_none_or(|s| (s - n).abs() < 0.01)) {
                self.speed_is_due(now);
            }
            let target = sample.position;
            let current = self.clock.position(now);
            let ahead = target > current;
            let gap = if ahead {
                target - current
            } else {
                current - target
            };
            if gap >= AUDIO_HARD_REANCHOR {
                discontinuity = true;
                self.clock.run_from(target, now);
            } else if gap > Duration::ZERO {
                let step = gap.min(MAX_AUDIO_CORRECTION);
                let corrected = if ahead {
                    current + step
                } else {
                    current.saturating_sub(step)
                };
                self.clock.run_from(corrected, now);
            }
            let step = self.clock.position(now).as_secs_f64() - current.as_secs_f64();
            self.sync_pair = self.current_pts.map(|pts| (pts, step));
        }
        self.audio_last = Some((sample, now));
        if discontinuity {
            self.trace_sync("reanchor", now);
        }
        if waiting {
            self.trace_sync("seek-ack", now);
        } else if sample.state == AudioClockState::Playing && previous != Some(sample.state) {
            self.trace_sync("audio-playing", now);
        }
        None
    }

    fn trace_sync(&self, event: &str, now: Instant) {
        if crate::app_core_impl::blaze_trace() {
            eprintln!(
                "[blaze-video] {event} pos={:.1}s {}",
                self.position(now).as_secs_f64(),
                self.sync_diag(now)
            );
        }
    }

    /// Positive av_ms means picture ahead of sound. Both timestamps refer to the same
    /// tick. This measures frame selection, not physical scanout or speaker delivery.
    /// Only format for opt-in tracing, never on the per-frame presentation path.
    pub(crate) fn sync_diag(&self, now: Instant) -> String {
        let Some((audio, at)) = self.audio_last else {
            return "sync=no_sample".into();
        };
        let age = now.saturating_duration_since(at).as_millis();
        if self.audio_seek_ack.is_some() {
            return format!(
                "sync=seek_wait audio_ms={:.1} sample_age_ms={age}",
                audio.position.as_secs_f64() * 1000.0
            );
        }
        let Some((pts, step)) = self.sync_pair else {
            return format!("sync=unpaired audio={:?} sample_age_ms={age}", audio.state);
        };
        let offset = (pts.as_secs_f64() - audio.position.as_secs_f64()) * 1000.0;
        let output = audio.output_latency.map_or_else(
            || "unknown".into(),
            |d| format!("{:.1}", d.as_secs_f64() * 1000.0),
        );
        format!(
            "av_ms={offset:+.1} output_ms={output} correction_ms={:+.1} sample_age_ms={age}",
            step * 1000.0
        )
    }

    /// Whether the stream has an audio track (from `Opened`; `None` = unknown yet).
    pub fn has_audio(&self) -> Option<bool> {
        if self.audio_failed {
            return Some(false);
        }
        self.has_audio
    }

    /// True once playback has ever started (distinguishes the initial fill from a
    /// mid-play rebuffer — the caller pauses audio only for the latter).
    pub fn has_started(&self) -> bool {
        self.started
    }

    /// Late frames dropped by the catch-up drain so far (plan 1C/0B metric).
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Mid-play starvation rebuffers so far (the freeze flavor of a stutter —
    /// see the field doc; the `PB_TRACE` session diag prints both counters).
    pub fn rebuffers(&self) -> u64 {
        self.rebuffers
    }

    fn transition(&mut self, to: VideoSessionState, update: &mut SessionUpdate) {
        debug_assert!(
            self.state.can_transition_to(to),
            "illegal video session transition {:?} → {to:?}",
            self.state
        );
        self.state = to;
        update.state_changed = true;
        // A terminal session drains its queue so `is_active` goes false and the
        // tick loop stops polling. Otherwise a Failed session that still had frames
        // queued (or any terminal state with a non-empty queue) spins forever —
        // `poll` early-returns on terminal without ever draining it. The parked
        // last frame lives in the renderer, not the queue, so this is safe; `stop`
        // already clears the same way for the Stopped path.
        if to.is_terminal() {
            self.queue.clear();
            self.queued_bytes = 0;
        }
    }

    fn drain_events(&mut self, update: &mut SessionUpdate) {
        loop {
            match self.events.try_recv() {
                Ok(VideoProducerEvent::Opened {
                    session_id,
                    duration,
                    has_audio,
                    frame_bytes,
                    ..
                }) => {
                    if session_id == self.id {
                        self.duration = duration;
                        self.has_audio = Some(has_audio);
                        // Correct the credit-granting frame size to the producer's
                        // REAL negotiated output (format-aware — task 79.10: an
                        // NV12 frame is 2.67× smaller than the w·h·4 this used to
                        // assume). The construction-time value is a ceiling from
                        // the fit box (the window), which can be ~2× the fitted
                        // frame — left uncorrected it starves credits and
                        // serializes decode (measured: 4K60 playing at 2/3×).
                        if frame_bytes > 0 {
                            self.frame_bytes = frame_bytes;
                        }
                    }
                }
                Ok(VideoProducerEvent::Preview(frame)) => {
                    if frame.session_id != self.id || frame.seek_generation != self.generation {
                        continue;
                    }
                    self.credits_out = self.credits_out.saturating_sub(1);
                    // Bypass the playback queue entirely. A precise landing
                    // in this same poll will replace the preview before draw.
                    if self.state == VideoSessionState::Seeking && frame.is_well_formed() {
                        update.present = Some(frame);
                    }
                }
                Ok(VideoProducerEvent::Frame(frame)) => {
                    // Identity gate: a stale session or superseded seek generation
                    // must never present, even if it raced a flush.
                    if frame.session_id != self.id || frame.seek_generation != self.generation {
                        continue;
                    }
                    // Structural gate (task #91 Phase 2): a malformed frame (buffer
                    // length ≠ declared geometry/format, odd planar dims, or a
                    // geometry that overflows) must never reach presentation, where
                    // the plane split would panic on hostile media. A credit was
                    // spent producing it, so still refund the credit; just drop the
                    // frame rather than queueing it.
                    if !frame.is_well_formed() {
                        self.credits_out = self.credits_out.saturating_sub(1);
                        continue;
                    }
                    self.credits_out = self.credits_out.saturating_sub(1);
                    self.queued_bytes += frame.byte_len();
                    self.queue.push_back(frame);
                }
                Ok(VideoProducerEvent::EndOfStream {
                    session_id,
                    seek_generation,
                }) => {
                    if session_id == self.id && seek_generation == self.generation {
                        self.eos = true;
                    }
                }
                Ok(VideoProducerEvent::Failed { session_id, error }) => {
                    if session_id == self.id {
                        self.error = Some(error);
                        self.transition(VideoSessionState::Failed, update);
                        return;
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    // Producer died without a terminal event. EOS already seen is
                    // fine (it just exited); otherwise that's a failure.
                    if !self.eos && !self.state.is_terminal() {
                        self.error = Some("video decoder stopped unexpectedly".into());
                        self.transition(VideoSessionState::Failed, update);
                    }
                    return;
                }
            }
        }
    }

    /// Grant one credit per admissible future frame. Credits count against the
    /// budget at the expected frame size, so `queued + in-flight` respects the
    /// byte/frame invariant at all times.
    fn tell_pace(&self, now: Instant) {
        let _ = self.to_producer.send(VideoProducerMsg::Pace(Pace {
            speed: self.clock.rate,
            position: self.clock.position(now),
            running: self.clock.anchor.is_some(),
        }));
    }

    fn grant_credits(&mut self, now: Instant) {
        if self.eos || self.state.is_terminal() {
            return;
        }
        let mut paced = self.clock.rate <= 1.0;
        loop {
            let effective_bytes = self.queued_bytes + self.credits_out as u64 * self.frame_bytes;
            let effective_frames = self.queue.len() + self.credits_out;
            if !self
                .budget
                .admits(effective_bytes, effective_frames, self.frame_bytes)
            {
                return;
            }
            // Above normal speed the producer leaves frames out, by where the film is now.
            if !std::mem::replace(&mut paced, true) {
                self.tell_pace(now);
            }
            if self.to_producer.send(VideoProducerMsg::Credit).is_err() {
                return; // producer gone; the disconnect path reports it
            }
            self.credits_out += 1;
        }
    }

    /// Structural invariant, asserted by tests after every step: CPU-queued bytes
    /// (including granted credits) within `max(budget, one frame)`, frame count
    /// (including credits) within the frame cap.
    #[cfg(test)]
    fn assert_budget_invariant(&self) {
        let bytes = self.queued_bytes + self.credits_out as u64 * self.frame_bytes;
        let frames = self.queue.len() + self.credits_out;
        assert!(
            bytes <= self.budget.max_bytes.max(self.frame_bytes),
            "byte invariant broken: {bytes}"
        );
        assert!(
            frames <= self.budget.max_frames,
            "frame invariant: {frames}"
        );
    }
}

/// A dropped-without-`stop()` session still cancels the producer promptly
/// (task #133 hardening, Codex disposition 8): channel disconnect alone is
/// heard only *after* the producer's current blocking read returns — on a
/// stalled network read that's a whole op-deadline away, and the read-ahead
/// filler idles behind the same flag. Idempotent with [`VideoSession::stop`].
impl Drop for VideoSession {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_decode::video::VideoColorInfo;
    use blaze_decode::PixelFormat;

    const SID: VideoSessionId = VideoSessionId(7);
    /// 2×2 RGBA8 test frames.
    const FRAME_BYTES: u64 = 2 * 2 * 4;

    fn frame(pts_ms: u64) -> VideoFrame {
        VideoFrame {
            session_id: SID,
            seek_generation: SeekGeneration::FIRST,
            pts: Duration::from_millis(pts_ms),
            width: 2,
            height: 2,
            format: PixelFormat::Rgba8,
            pixels: vec![0; FRAME_BYTES as usize],
            color: VideoColorInfo::srgb(),
        }
    }

    fn opened(io: &VideoSessionIo, dur_ms: u64) {
        opened_audio(io, dur_ms, false);
    }

    fn opened_audio(io: &VideoSessionIo, dur_ms: u64, has_audio: bool) {
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_millis(dur_ms)),
                width: 2,
                height: 2,
                has_audio,
                frame_bytes: FRAME_BYTES,
            })
            .unwrap();
    }

    fn audio_sample(pos_ms: u64, state: AudioClockState) -> AudioClockSample {
        AudioClockSample {
            session_id: SID,
            state,
            position: Duration::from_millis(pos_ms),
            sampled_at_monotonic: Duration::ZERO,
            output_latency: None,
            speed: None,
        }
    }

    fn eos(io: &VideoSessionIo) {
        io.events
            .send(VideoProducerEvent::EndOfStream {
                session_id: SID,
                seek_generation: SeekGeneration::FIRST,
            })
            .unwrap();
    }

    /// Count credits currently sitting in the producer's inbox (drains them).
    fn drain_credits(io: &VideoSessionIo) -> usize {
        let mut n = 0;
        while let Ok(msg) = io.msgs.try_recv() {
            if msg == VideoProducerMsg::Credit {
                n += 1;
            }
        }
        n
    }

    #[test]
    fn preroll_then_paced_playback_then_eos_parks_the_last_frame() {
        // Exact-credit mechanics: pin a 4-frame budget so the arithmetic below
        // stays legible and independent of the (tunable) default frame cap.
        let budget = crate::video::VideoQueueBudget {
            max_bytes: u64::MAX,
            max_frames: 4,
        };
        let (mut s, io) = VideoSession::with_budget(SID, FRAME_BYTES, budget);
        let t0 = Instant::now();
        opened(&io, 100);

        // Opening → Buffering; credits flow immediately, up to the frame cap.
        let u = s.poll(t0);
        assert!(u.state_changed);
        assert_eq!(s.state(), VideoSessionState::Buffering);
        s.assert_budget_invariant();
        assert_eq!(drain_credits(&io), 4, "initial credits up to the frame cap");

        // One frame is not preroll.
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        let u = s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Buffering);
        assert!(u.present.is_none());

        // Second frame satisfies preroll → Playing, first frame presents at once.
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        let u = s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Playing);
        let f = s.poll(t0).present.or(u.present).expect("first frame");
        assert_eq!(f.pts, Duration::ZERO);
        s.assert_budget_invariant();

        // The 33 ms frame is not due yet…
        assert!(s.poll(t0 + Duration::from_millis(10)).present.is_none());
        // …and presents once the clock passes its PTS.
        let f = s
            .poll(t0 + Duration::from_millis(34))
            .present
            .expect("second frame due");
        assert_eq!(f.pts, Duration::from_millis(33));

        // EOS with the queue drained → Ended, parked on the last frame.
        eos(&io);
        let u = s.poll(t0 + Duration::from_millis(40));
        assert_eq!(s.state(), VideoSessionState::Ended);
        assert!(u.state_changed);
        assert!(u.present.is_none());
        assert_eq!(s.current_pts, Some(Duration::from_millis(33)));
    }

    #[test]
    fn credits_never_exceed_the_budget_and_replenish_as_frames_present() {
        // Exact-credit mechanics: pinned 4-frame budget, as above.
        let budget = crate::video::VideoQueueBudget {
            max_bytes: u64::MAX,
            max_frames: 4,
        };
        let (mut s, io) = VideoSession::with_budget(SID, FRAME_BYTES, budget);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        assert_eq!(drain_credits(&io), 4);

        // Producer honors 3 of the credits. The fill poll goes straight to Playing
        // and presents the first frame — which frees exactly one slot.
        for pts in [0u64, 33, 66] {
            io.events
                .send(VideoProducerEvent::Frame(frame(pts)))
                .unwrap();
        }
        let u = s.poll(t0);
        assert!(u.present.is_some(), "first frame presents in the fill poll");
        s.assert_budget_invariant();
        assert_eq!(drain_credits(&io), 1, "one slot freed → one credit");

        // Each later present frees exactly one more credit.
        let f = s
            .poll(t0 + Duration::from_millis(34))
            .present
            .expect("pts 33 due");
        assert_eq!(f.pts, Duration::from_millis(33));
        s.assert_budget_invariant();
        assert_eq!(drain_credits(&io), 1);
        let f = s
            .poll(t0 + Duration::from_millis(67))
            .present
            .expect("pts 66 due");
        assert_eq!(f.pts, Duration::from_millis(66));
        assert_eq!(drain_credits(&io), 1);
    }

    /// The owner-reported 2/3×-speed bug: the construction-time frame-size estimate
    /// comes from the fit box (the window), which can be ~2× the real fitted frame —
    /// credits must re-derive from `Opened`'s negotiated output or decode serializes.
    #[test]
    fn opened_corrects_the_credit_frame_size_to_the_negotiated_output() {
        let budget = VideoQueueBudget {
            max_bytes: 100,
            max_frames: 4,
        };
        // Ceiling estimate = the whole budget → exactly one credit flows.
        let (mut s, io) = VideoSession::with_budget(SID, 100, budget);
        let t0 = Instant::now();
        s.poll(t0);
        assert_eq!(drain_credits(&io), 1, "ceiling estimate serializes decode");

        // Opened reports the real output (2×2 RGBA8 = 16 bytes): credits jump to
        // the frame cap and the pipeline parallelizes.
        opened(&io, 10_000);
        s.poll(t0);
        assert_eq!(
            drain_credits(&io),
            3,
            "corrected size fills the pipeline (4 total)"
        );
    }

    #[test]
    fn oversized_frames_use_the_one_frame_exception() {
        // A frame bigger than the whole budget: exactly one credit at a time. The
        // Opened dims must AGREE with the oversize (25×10×4 = 1000 bytes) — the
        // session re-derives the credit size from them.
        let budget = VideoQueueBudget {
            max_bytes: 100,
            max_frames: 3,
        };
        let (mut s, io) = VideoSession::with_budget(SID, 1000, budget);
        let t0 = Instant::now();
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_secs(1)),
                width: 25,
                height: 10,
                has_audio: false,
                frame_bytes: 1000,
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(drain_credits(&io), 1, "one-frame exception: single credit");
    }

    /// A frame with a custom byte size (the queue charges `pixels.len()`). Kept
    /// **well-formed** (task #91 Phase 2 rejects malformed frames at ingestion):
    /// declared as a `bytes/4 × 1` RGBA8 frame so `frame_bytes` equals `bytes`.
    /// `bytes` must be a multiple of 4 (all call sites are).
    fn sized_frame(pts_ms: u64, bytes: usize) -> VideoFrame {
        assert_eq!(bytes % 4, 0, "sized_frame needs a multiple of 4 (RGBA8)");
        let mut f = frame(pts_ms);
        f.width = (bytes / 4) as u32;
        f.height = 1;
        f.pixels = vec![0; bytes];
        f
    }

    /// Task #91 Phase 2: a structurally malformed frame (buffer length ≠ the
    /// declared geometry/format — e.g. a short planar buffer that would panic the
    /// present-time plane split) is dropped at ingestion, never queued or
    /// presented. The credit it consumed is still refunded so decode keeps flowing.
    #[test]
    fn malformed_frame_is_rejected_not_queued() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        assert!(
            drain_credits(&io) >= 1,
            "session grants credits after Opened"
        );
        // Claim to be a 2×2 NV12 frame (needs 6 bytes) but ship only 3.
        let mut bad = frame(0);
        bad.format = PixelFormat::Nv12;
        bad.pixels = vec![0u8; 3];
        assert!(!bad.is_well_formed());
        io.events.send(VideoProducerEvent::Frame(bad)).unwrap();
        let u = s.poll(t0 + Duration::from_millis(1));
        assert!(u.present.is_none(), "malformed frame must not present");
        assert_eq!(s.queue.len(), 0, "malformed frame must not be queued");
    }

    /// R1 (overhaul plan 1A): when the budget admits only ONE frame (frame size
    /// in (budget/2, budget], e.g. 4K RGBA16F vs the old ~95 MiB budget), the
    /// fixed 2-frame preroll could never be satisfied and the session sat in
    /// `Buffering` forever. Preroll must clamp to the queue's real capacity and
    /// start playback from a single frame.
    #[test]
    fn preroll_clamps_to_queue_capacity_instead_of_deadlocking() {
        let budget = VideoQueueBudget {
            max_bytes: 24, // fits one 16-byte frame, never two
            max_frames: 4,
        };
        let (mut s, io) = VideoSession::with_budget(SID, FRAME_BYTES, budget);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        assert_eq!(drain_credits(&io), 1, "only one frame fits the budget");

        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        let u = s.poll(t0);
        assert_eq!(
            s.state(),
            VideoSessionState::Playing,
            "a full-to-capacity queue must satisfy preroll"
        );
        assert_eq!(u.present.expect("first frame presents").pts, Duration::ZERO);
        s.assert_budget_invariant();
    }

    /// Locks the budget sizing decision from the overhaul plan (1A): the default
    /// budget must keep two real 4K RGBA16F frames queued plus one in-flight
    /// credit, so HDR playback neither deadlocks (R1) nor serializes decode.
    #[test]
    fn default_budget_fits_two_4k_fp16_frames_plus_one_in_flight() {
        let fp16_4k: u64 = 3840 * 2076 * 8; // the corpus geometry, 8 B/px
        let (mut s, io) = VideoSession::new(SID, fp16_4k);
        let t0 = Instant::now();
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_secs(10)),
                width: 3840,
                height: 2076,
                has_audio: false,
                frame_bytes: fp16_4k,
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(
            drain_credits(&io),
            3,
            "two queueable frames + one in-flight decode"
        );

        // Two queued frames satisfy preroll → Playing (this was the R1 deadlock).
        io.events
            .send(VideoProducerEvent::Frame(sized_frame(0, fp16_4k as usize)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Frame(sized_frame(33, fp16_4k as usize)))
            .unwrap();
        let u = s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Playing);
        assert!(u.present.is_some());
        s.assert_budget_invariant();
    }

    /// Upward frame-size renegotiation (plan 1A): construction underestimated
    /// (e.g. the fit-box RGBA8 guess vs the negotiated fp16 output). Credits
    /// already granted can't be revoked, but granting must STOP until the
    /// pipeline drains back inside the budget — never compound the overshoot.
    #[test]
    fn upward_frame_size_renegotiation_stops_granting_until_drained() {
        let budget = VideoQueueBudget {
            max_bytes: 48,
            max_frames: 4,
        };
        // Estimate 16 → three credits flow (16, 32, 48 ≤ 48).
        let (mut s, io) = VideoSession::with_budget(SID, 16, budget);
        let t0 = Instant::now();
        s.poll(t0);
        assert_eq!(drain_credits(&io), 3, "estimate grants up the byte budget");

        // Opened corrects the frame size UP to 32: 3 credits × 32 = 96 > 48.
        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_secs(10)),
                width: 2,
                height: 4,
                has_audio: false,
                frame_bytes: 32,
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(
            drain_credits(&io),
            0,
            "no new credits while the outstanding estimate exceeds the budget"
        );

        // The producer honors all three credits at the REAL 32-byte size.
        for pts in [0u64, 33, 66] {
            io.events
                .send(VideoProducerEvent::Frame(sized_frame(pts, 32)))
                .unwrap();
        }
        // Fill poll presents pts 0 (queue 96 → 64 bytes): still over budget.
        let u = s.poll(t0);
        assert!(u.present.is_some());
        assert_eq!(drain_credits(&io), 0, "64 > 48: still draining");
        // pts 33 presents (64 → 32 bytes): 32 + 32 > 48, still none.
        assert!(s.poll(t0 + Duration::from_millis(34)).present.is_some());
        assert_eq!(drain_credits(&io), 0, "one queued frame already fills it");
        // pts 66 presents (32 → 0 bytes): back inside the budget → exactly one.
        assert!(s.poll(t0 + Duration::from_millis(67)).present.is_some());
        assert_eq!(drain_credits(&io), 1, "granting resumes once drained");
        s.assert_budget_invariant();
    }

    #[test]
    fn underrun_rebuffers_without_drift_and_resumes_on_refill() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0); // → Playing, presents pts 0
        let _ = s.poll(t0 + Duration::from_millis(34)); // presents pts 33

        // Queue empty, no EOS: a short-starvation window first (plan 1B), then
        // a true rebuffer once it sustains past the threshold.
        let starve_at = t0 + Duration::from_millis(40);
        let u = s.poll(starve_at);
        assert_eq!(s.state(), VideoSessionState::Playing, "short miss holds");
        assert!(!u.state_changed);
        let rebuffer_at = starve_at + STARVATION_REBUFFER;
        let u = s.poll(rebuffer_at);
        assert_eq!(s.state(), VideoSessionState::Buffering);
        assert!(u.state_changed);
        assert_eq!(s.rebuffers(), 1, "the diag counts the freeze");
        let frozen = s.position(rebuffer_at + Duration::from_millis(500));
        assert_eq!(
            frozen,
            s.position(rebuffer_at),
            "clock must freeze during rebuffer"
        );

        // A long stall later, two frames arrive → resume from the frozen
        // position; the buffering wall time added zero media time (rebuffer,
        // don't drift). The starvation window ran the clock past both queued
        // PTS, so the catch-up drain (plan 1C) drops the older one and
        // presents the newest due frame immediately.
        io.events
            .send(VideoProducerEvent::Frame(frame(66)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(100)))
            .unwrap();
        let resume_at = t0 + Duration::from_secs(5);
        let u = s.poll(resume_at);
        assert_eq!(s.state(), VideoSessionState::Playing);
        assert!(u.state_changed);
        assert_eq!(
            u.present.expect("catch-up presents the newest due").pts,
            Duration::from_millis(100)
        );
        assert_eq!(s.dropped_frames(), 1, "the older due frame was dropped");
    }

    // --- 1B: audio-continuous short-starvation policy ----------------------

    /// R2 (overhaul plan 1B): one empty poll is NOT a rebuffer. A transient
    /// decode spike holds the displayed frame and stays `Playing` — the shell
    /// only pauses audio on a `Buffering` transition, so audio keeps running.
    #[test]
    fn transient_starvation_stays_playing_and_recovers_silently() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        let _ = s.poll(t0 + Duration::from_millis(34));

        // Empty polls inside the threshold: still Playing, no state churn.
        let starve_at = t0 + Duration::from_millis(40);
        assert!(!s.poll(starve_at).state_changed);
        let just_short = starve_at + STARVATION_REBUFFER - Duration::from_millis(10);
        assert!(!s.poll(just_short).state_changed);
        assert_eq!(s.state(), VideoSessionState::Playing);

        // A frame arrives before the threshold → presents; never buffered, so
        // no audio pause/resume command was ever triggered.
        io.events
            .send(VideoProducerEvent::Frame(frame(66)))
            .unwrap();
        let u = s.poll(just_short + Duration::from_millis(5));
        assert_eq!(s.state(), VideoSessionState::Playing);
        assert_eq!(
            u.present.expect("late frame presents").pts,
            Duration::from_millis(66)
        );
        assert_eq!(s.rebuffers(), 0, "a transient miss is not a rebuffer");

        // Recovery cleared the accrual: the next empty poll starts a FRESH
        // starvation window instead of instantly rebuffering.
        let much_later = just_short + Duration::from_secs(2);
        assert!(!s.poll(much_later).state_changed);
        assert_eq!(s.state(), VideoSessionState::Playing);
    }

    // --- 1C: deterministic late-frame drop ----------------------------------

    /// R3 (overhaul plan 1C): a whole backlog of due frames resolves in ONE
    /// tick — drop the older due frames, present the newest, and keep the
    /// per-frame interval learning intact across the dropped run.
    #[test]
    fn catch_up_drops_older_due_frames_and_presents_the_newest() {
        let budget = VideoQueueBudget {
            max_bytes: 1024,
            max_frames: 8,
        };
        let (mut s, io) = VideoSession::with_budget(SID, FRAME_BYTES, budget);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0); // Playing, presents 0
        let _ = s.poll(t0 + Duration::from_millis(34)); // presents 33

        // Three more frames arrive, but the tick loop stalled: by the next
        // poll they are ALL due. Only the newest presents; two drop.
        for pts in [66u64, 100, 133] {
            io.events
                .send(VideoProducerEvent::Frame(frame(pts)))
                .unwrap();
        }
        let u = s.poll(t0 + Duration::from_millis(200));
        assert_eq!(
            u.present.expect("newest due frame presents").pts,
            Duration::from_millis(133)
        );
        assert_eq!(s.dropped_frames(), 2);
        assert_eq!(s.state(), VideoSessionState::Playing);
        // The learned interval is the true per-frame delta (33 ms), not the
        // presented-to-presented span across the dropped run (100 ms).
        assert_eq!(s.frame_interval, Some(Duration::from_millis(33)));
        s.assert_budget_invariant();
    }

    /// The newest due frame is never dropped, even at the end of the stream —
    /// it is the EOS parked frame.
    #[test]
    fn catch_up_at_eos_presents_the_final_frame_then_parks() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        let _ = s.poll(t0 + Duration::from_millis(34));

        // The clip's last two frames arrive late, followed by EOS.
        io.events
            .send(VideoProducerEvent::Frame(frame(66)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(100)))
            .unwrap();
        eos(&io);
        let u = s.poll(t0 + Duration::from_millis(250));
        assert_eq!(
            u.present.expect("final frame presents").pts,
            Duration::from_millis(100)
        );
        assert_eq!(s.dropped_frames(), 1);

        // Next poll parks on it.
        let _ = s.poll(t0 + Duration::from_millis(260));
        assert_eq!(s.state(), VideoSessionState::Ended);
        assert_eq!(s.current_pts, Some(Duration::from_millis(100)));
    }

    /// Pausing during a short starvation clears the accrual: paused playback
    /// never accrues starvation (plan 1B), and resume starts a fresh window.
    #[test]
    fn pause_clears_starvation_accrual() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        let _ = s.poll(t0 + Duration::from_millis(34));

        // Start starving, then pause inside the window and hold it for ages.
        s.poll(t0 + Duration::from_millis(40));
        s.pause(t0 + Duration::from_millis(100));
        s.resume(t0 + Duration::from_secs(30));

        // The long pause contributed nothing: still Playing after resume, and
        // the threshold measures from the fresh post-resume window.
        let after = t0 + Duration::from_secs(30) + Duration::from_millis(5);
        assert!(!s.poll(after).state_changed);
        assert_eq!(s.state(), VideoSessionState::Playing);
        let u = s.poll(after + STARVATION_REBUFFER);
        assert_eq!(
            s.state(),
            VideoSessionState::Buffering,
            "fresh window still rebuffers"
        );
        assert!(u.state_changed);
    }

    #[test]
    fn a_paused_film_that_has_landed_needs_no_ticks_until_something_is_asked() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        assert!(s.needs_polling(), "playing");
        assert!(s.has_shown_a_picture());
        s.pause(t0);
        assert!(!s.needs_polling(), "paused, nothing on its way");
        // A seek in the bar wakes it until it has landed.
        s.seek_by(false, Duration::from_secs(2), t0).unwrap();
        assert!(s.needs_polling(), "seeking");
        let mut land = frame(2_000);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        s.poll(t0 + Duration::from_millis(50));
        assert_eq!(s.state(), VideoSessionState::Paused);
        assert!(
            !s.needs_polling(),
            "landed, and there's no sound to wait for"
        );
        s.resume(t0 + Duration::from_millis(100));
        assert!(s.needs_polling(), "playing again");
    }

    #[test]
    fn a_paused_seek_in_a_film_with_sound_waits_for_the_sound_to_land_too() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 10_000, true);
        s.on_audio_clock(audio_sample(0, AudioClockState::Paused), t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        s.pause(t0);
        s.seek_by(false, Duration::from_secs(2), t0).unwrap();
        let mut land = frame(2_000);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        s.poll(t0 + Duration::from_millis(50));
        assert_eq!(s.state(), VideoSessionState::Paused);
        assert!(s.needs_polling(), "the sound's landing is awaited");
        s.on_audio_clock(
            audio_sample(2_000, AudioClockState::Paused),
            t0 + Duration::from_millis(60),
        );
        assert!(!s.needs_polling(), "landed, picture and sound");
    }

    #[test]
    fn pause_freezes_and_resume_reanchors_hard() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);

        s.pause(t0 + Duration::from_millis(5));
        assert_eq!(s.state(), VideoSessionState::Paused);
        let held = s.position(t0 + Duration::from_millis(5));
        assert_eq!(
            s.position(t0 + Duration::from_secs(60)),
            held,
            "a minute of pause adds no media time"
        );
        assert!(s.poll(t0 + Duration::from_secs(60)).present.is_none());

        // Resume 60 s later: pts 33 presents ~28 ms after resume, not instantly-late.
        let resume = t0 + Duration::from_secs(60);
        s.resume(resume);
        assert_eq!(s.state(), VideoSessionState::Playing);
        assert!(s.poll(resume + Duration::from_millis(10)).present.is_none());
        assert!(s.poll(resume + Duration::from_millis(30)).present.is_some());
    }

    #[test]
    fn vfr_deltas_pace_correctly() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        // VFR: 0, 20, 120 (a long hold), 130.
        for pts in [0u64, 20, 120, 130] {
            // budget is 3 frames — feed as space allows below instead.
            let _ = pts;
        }
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(20)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(120)))
            .unwrap();
        s.poll(t0); // presents 0
        assert!(s.poll(t0 + Duration::from_millis(21)).present.is_some());
        // The 120 ms frame must NOT present early during the long hold…
        assert!(s.poll(t0 + Duration::from_millis(80)).present.is_none());
        assert_eq!(
            s.state(),
            VideoSessionState::Playing,
            "a hold is not an underrun"
        );
        // …and lands on time.
        assert!(s.poll(t0 + Duration::from_millis(121)).present.is_some());
    }

    #[test]
    fn stale_generation_and_foreign_session_frames_are_discarded() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);

        let mut foreign = frame(0);
        foreign.session_id = VideoSessionId(999);
        io.events.send(VideoProducerEvent::Frame(foreign)).unwrap();
        let mut stale = frame(0);
        stale.seek_generation = SeekGeneration(5);
        io.events.send(VideoProducerEvent::Frame(stale)).unwrap();

        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Buffering, "nothing counted");
        assert_eq!(
            s.queue.len(),
            0,
            "stale/foreign frames never enter the queue"
        );
    }

    #[test]
    fn stop_notifies_the_producer_and_goes_terminal() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        s.poll(t0);
        drain_credits(&io);
        s.stop();
        assert_eq!(s.state(), VideoSessionState::Stopped);
        // The Stop rides the same channel as credits — it can't be deafened.
        let got_stop =
            std::iter::from_fn(|| io.msgs.try_recv().ok()).any(|m| m == VideoProducerMsg::Stop);
        assert!(got_stop, "producer must be told to stop");
        assert!(s.poll(t0).present.is_none(), "terminal: polls are inert");
    }

    /// #133 hardening: dropping the session WITHOUT calling `stop()` still
    /// flips the shared cancel flag, so a producer blocked in a network read
    /// (and the read-ahead filler behind the same flag) retires promptly
    /// instead of waiting out the op-deadline on channel disconnect.
    #[test]
    fn dropping_the_session_cancels_the_producer() {
        let (s, io) = VideoSession::new(SID, FRAME_BYTES);
        assert!(!io.cancel.load(Ordering::Relaxed));
        drop(s);
        assert!(io.cancel.load(Ordering::Relaxed), "drop must cancel");
    }

    #[test]
    fn producer_failure_and_silent_death_both_fail_the_session() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        io.events
            .send(VideoProducerEvent::Failed {
                session_id: SID,
                error: "no codec".into(),
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Failed);
        assert!(s.error.as_deref().unwrap().contains("no codec"));

        // Silent death: channel dropped with no EOS.
        let (mut s2, io2) = VideoSession::new(SID, FRAME_BYTES);
        opened(&io2, 100);
        s2.poll(t0);
        drop(io2);
        s2.poll(t0);
        assert_eq!(s2.state(), VideoSessionState::Failed);
    }

    /// 1G lifecycle: a session that fails with frames still queued must go
    /// INACTIVE, so the tick loop stops polling. Before the terminal-drain fix,
    /// `is_active` (`!terminal || !queue.is_empty()`) stayed true forever while
    /// `poll` early-returned on terminal — the loop spun until the backend dropped.
    #[test]
    fn a_terminal_session_drains_its_queue_and_goes_inactive() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        // Two frames queue, then the producer fails mid-stream.
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Failed {
                session_id: SID,
                error: "boom".into(),
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Failed);
        assert!(
            !s.is_active(),
            "a terminal session must not keep the tick loop spinning"
        );
        // And a second poll is inert (no work, no present).
        assert!(s.poll(t0).present.is_none());
    }

    /// Task #201: at another speed the clock runs at that speed, from where it is.
    #[test]
    fn the_clock_runs_at_the_playback_speed() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        opened_audio(&io, 60_000, false);
        for i in 0..4 {
            io.events
                .send(VideoProducerEvent::Frame(frame(i * 1000)))
                .unwrap();
        }
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Playing);
        s.set_speed(2.0, t0 + ms(400));
        assert_eq!(s.position(t0 + ms(400)), ms(400), "no jump");
        assert_eq!(s.position(t0 + ms(700)), ms(1000));
        let shown = s.poll(t0 + ms(700)).present.map(|f| f.pts);
        assert_eq!(shown, Some(ms(1000)), "the picture follows");
        // Kept through a pause.
        s.pause(t0 + ms(800));
        s.resume(t0 + ms(5000));
        assert_eq!(s.position(t0 + ms(5000)), ms(1200));
        s.set_speed(0.5, t0 + ms(5100));
        assert_eq!(s.position(t0 + ms(5300)), ms(1500));
        // Changed while paused, it starts at the new one.
        s.pause(t0 + ms(5300));
        s.set_speed(1.0, t0 + ms(6000));
        assert_eq!(s.position(t0 + ms(9000)), ms(1500));
        s.resume(t0 + ms(9000));
        assert_eq!(s.position(t0 + ms(9100)), ms(1600));
    }

    /// Task #201: what's already on its way to the speakers keeps its speed, and the picture changes
    /// when the new one is heard.
    #[test]
    fn a_new_speed_comes_with_the_sound() {
        let ms = Duration::from_millis;
        let heard = |at: u64, speed: f32| AudioClockSample {
            speed: Some(speed),
            ..audio_sample(at, AudioClockState::Playing)
        };
        let play = || {
            let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
            let t0 = Instant::now();
            opened_audio(&io, 60_000, true);
            for i in 0..4 {
                io.events
                    .send(VideoProducerEvent::Frame(frame(i * 1000)))
                    .unwrap();
            }
            s.on_audio_clock(audio_sample(0, AudioClockState::Paused), t0);
            s.poll(t0);
            s.on_audio_clock(heard(0, 1.0), t0);
            assert_eq!(s.state(), VideoSessionState::Playing);
            s.set_speed(4.0, t0 + ms(400));
            assert!(s.waits_for_sound());
            (s, io, t0)
        };
        let (mut s, _io, t0) = play();
        s.on_audio_clock(heard(500, 1.0), t0 + ms(500));
        s.poll(t0 + ms(600));
        assert_eq!(s.position(t0 + ms(600)), ms(600), "it goes on as it was");
        assert!(s.waits_for_sound());
        s.on_audio_clock(heard(620, 4.0), t0 + ms(620));
        assert!(!s.waits_for_sound());
        assert_eq!(
            s.position(t0 + ms(720)),
            ms(1020),
            "and changes with the sound"
        );

        let (mut s, _io, t0) = play();
        s.poll(t0 + ms(2399));
        assert_eq!(s.position(t0 + ms(2399)), ms(2399));
        s.poll(t0 + ms(2400));
        assert_eq!(s.position(t0 + ms(2500)), ms(2800), "without the sound");

        // A pause or a seek in between brings it on.
        let (mut s, _io, t0) = play();
        s.pause(t0 + ms(410));
        assert!(!s.waits_for_sound());
        s.resume(t0 + ms(900));
        assert_eq!(s.position(t0 + ms(1000)), ms(810));
        let (mut s, _io, t0) = play();
        s.seek_to(ms(9000), t0 + ms(410), None);
        assert!(!s.waits_for_sound());
    }

    /// Phase 5: preroll waits for audio readiness when the stream has a track —
    /// and degrades to silent playback after the bounded timeout.
    #[test]
    fn preroll_waits_for_audio_ready_or_times_out_to_silent() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 10_000, true);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();

        // Frames are ready but audio isn't: stay in Buffering.
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Buffering, "waits for audio");
        assert_eq!(s.has_audio(), Some(true));

        // Audio reports ready (opened paused) → play immediately.
        s.on_audio_clock(audio_sample(0, AudioClockState::Paused), t0);
        let u = s.poll(t0 + Duration::from_millis(10));
        assert_eq!(s.state(), VideoSessionState::Playing);
        assert!(u.present.is_some(), "first frame presents on promotion");

        // A second session whose audio never reports: the timeout unblocks it.
        let (mut s2, io2) = VideoSession::new(SID, FRAME_BYTES);
        opened_audio(&io2, 10_000, true);
        io2.events
            .send(VideoProducerEvent::Frame(frame(0)))
            .unwrap();
        io2.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s2.poll(t0);
        assert_eq!(s2.state(), VideoSessionState::Buffering);
        s2.poll(t0 + Duration::from_millis(500));
        assert_eq!(s2.state(), VideoSessionState::Buffering, "still waiting");
        s2.poll(t0 + AUDIO_READY_TIMEOUT + Duration::from_millis(1));
        assert_eq!(
            s2.state(),
            VideoSessionState::Playing,
            "timeout degrades to silent playback"
        );

        // It opens after all, at the beginning. It joins the picture instead of pulling it back.
        let late = t0 + AUDIO_READY_TIMEOUT + Duration::from_secs(3);
        s2.on_audio_clock(audio_sample(0, AudioClockState::Opening), late);
        assert!(s2.position(late) >= Duration::from_secs(2));

        // One that opened in time has nothing to catch up with.
        let sample = audio_sample(0, AudioClockState::Playing);
        assert_eq!(s.on_audio_clock(sample, t0), None);
    }

    /// Sound that opens after the picture started joins it, however late it is and whatever it
    /// reports first, and never pulls the picture back.
    #[test]
    fn late_sound_joins_the_picture() {
        use AudioClockState::{Buffering, Opening, Paused, Playing};
        let ms = Duration::from_millis;
        for behind in [600, 750, 900, 3_000] {
            for before in [&[Opening][..], &[Opening, Buffering], &[]] {
                let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
                let t0 = Instant::now();
                opened_audio(&io, 10_000, true);
                for pts in [0, 33] {
                    let frame = VideoProducerEvent::Frame(frame(pts));
                    io.events.send(frame).unwrap();
                }
                s.poll(t0);
                let start = t0 + AUDIO_READY_TIMEOUT + ms(1);
                s.poll(start);
                assert_eq!(s.state(), VideoSessionState::Playing);
                let late = start + ms(behind);
                for state in before {
                    assert_eq!(s.on_audio_clock(audio_sample(0, *state), late), None);
                }
                let picture = s.position(late);
                let first = s.on_audio_clock(audio_sample(0, Playing), late);
                assert_eq!(first, Some(picture), "{behind} {before:?}");
                // Until the player gets there, it plays on from the beginning.
                let next = s.on_audio_clock(audio_sample(20, Playing), late + ms(20));
                assert_eq!(next, None, "asked once");
                assert_eq!(s.position(late + ms(20)), picture + ms(20), "{behind}");
                let there = AudioClockSample {
                    position: picture + ms(20),
                    ..audio_sample(0, Playing)
                };
                s.on_audio_clock(there, late + ms(40));
                assert!(s.audio_seek_ack.is_none(), "it's there, and leads again");
            }
        }
        // Paused before the sound came in: it joins the still picture.
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 10_000, true);
        for pts in [0, 33] {
            io.events
                .send(VideoProducerEvent::Frame(frame(pts)))
                .unwrap();
        }
        s.poll(t0);
        let start = t0 + AUDIO_READY_TIMEOUT + ms(1);
        s.poll(start);
        s.on_audio_clock(audio_sample(0, Opening), start);
        s.pause(start + ms(2_000));
        let picture = s.position(start + ms(4_000));
        assert_eq!(picture, ms(2_000));
        let ready = s.on_audio_clock(audio_sample(0, Paused), start + ms(4_000));
        assert_eq!(ready, Some(picture));
        // Ready before the picture, a stall much later is not a late start.
        let (mut s, _io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        s.on_audio_clock(audio_sample(0, Paused), t0);
        s.on_audio_clock(audio_sample(0, Buffering), t0);
        assert!(s.audio_joined);
    }

    /// Phase 5: while both sides play, audio is master — small gaps converge via
    /// bounded steps, large gaps hard re-anchor, and a foreign session's sample
    /// is ignored entirely.
    #[test]
    fn audio_clock_corrections_are_bounded_and_reanchor_hard_on_discontinuity() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 60_000, true);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.on_audio_clock(audio_sample(0, AudioClockState::Paused), t0);
        s.poll(t0); // → Playing at position 0

        // The last picture can lag even if the *clock* caught up. Sample once and
        // report the same pair later, independently of when the diagnostic prints.
        assert!(!s.sync_diag(t0).contains("av_ms="));
        // Audio 200 ms ahead: within the smooth band → one bounded step (50 ms).
        let mut a = audio_sample(200, AudioClockState::Playing);
        a.output_latency = Some(Duration::from_millis(17));
        s.on_audio_clock(a, t0);
        let line = s.sync_diag(t0 + Duration::from_millis(180));
        for field in [
            "av_ms=-200.0",
            "output_ms=17.0",
            "correction_ms=+50.0",
            "sample_age_ms=180",
        ] {
            assert!(line.contains(field), "{line}");
        }
        let pos = s.position(t0);
        assert_eq!(
            pos,
            Duration::from_millis(50),
            "bounded correction, got {pos:?}"
        );

        // Audio 2 s ahead: discontinuity → hard re-anchor to the audio position.
        s.on_audio_clock(audio_sample(2_050, AudioClockState::Playing), t0);
        assert_eq!(
            s.position(t0),
            Duration::from_millis(2_050),
            "hard re-anchor"
        );

        assert!(s.sync_diag(t0).contains("correction_ms=+2000.0"));
        assert!(s.sync_diag(t0).contains("av_ms=-2050.0"));
        // A foreign session's straggler sample must not touch the clock.
        let mut foreign = audio_sample(30_000, AudioClockState::Playing);
        foreign.session_id = VideoSessionId(999);
        s.on_audio_clock(foreign, t0);
        assert_eq!(s.position(t0), Duration::from_millis(2_050));

        // Audio behind: bounded step backward (never a big visible jump).
        s.on_audio_clock(audio_sample(1_900, AudioClockState::Playing), t0);
        assert_eq!(s.position(t0), Duration::from_millis(2_000));
        assert!(s.sync_diag(t0).contains("correction_ms=-50.0"));
        s.on_audio_clock(audio_sample(1_900, AudioClockState::Buffering), t0);
        assert!(!s.sync_diag(t0).contains("av_ms="));
    }

    /// Phase 5: an audio failure flips to permanent silent fallback — playback
    /// survives on the monotonic clock and later samples are ignored.
    #[test]
    fn audio_failure_degrades_to_silent_and_never_kills_playback() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 10_000, true);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.on_audio_clock(audio_sample(0, AudioClockState::Failed), t0);
        assert_eq!(s.has_audio(), Some(false), "failed audio reads as absent");
        s.poll(t0);
        assert_eq!(
            s.state(),
            VideoSessionState::Playing,
            "no audio wait after failure"
        );
        // Frames still pace on the monotonic clock.
        assert!(s.poll(t0 + Duration::from_millis(34)).present.is_some());
    }

    #[test]
    fn slow_scrub_keeps_one_preview_alive_and_releases_precisely() {
        // The producer needs 240 ms per reposition, the pointer moves every 60 ms.
        // Restarting on every move yields no pictures during the drag.
        for preview in [true, false] {
            let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
            let mut now = Instant::now();
            opened(&io, 60_000);
            s.poll(now);
            let mut sent = SeekGeneration(0);
            let mut pictures = 0;
            for step in 1..=46 {
                let target = Duration::from_secs(step);
                s.scrub_to(target, now).unwrap();
                assert_eq!(s.desired_position(now), target);
                if step == 1 {
                    sent = s.generation;
                }
                now += Duration::from_millis(60);
                if step % 4 == 0 {
                    let mut f = frame((step - 3) * 1000);
                    f.seek_generation = sent;
                    io.events
                        .send(if preview {
                            VideoProducerEvent::Preview(f)
                        } else {
                            VideoProducerEvent::Frame(f)
                        })
                        .unwrap();
                    let u = s.poll(now);
                    assert!(u.seek_landed.is_none());
                    pictures += usize::from(u.present.is_some());
                    sent = s.generation;
                }
            }
            assert_eq!(pictures, 11);
            s.seek_to(Duration::from_secs(49), now, Some(false))
                .unwrap();
            for (gen, ms) in [(sent, 45_000), (s.generation, 49_000)] {
                let mut f = frame(ms);
                f.seek_generation = gen;
                io.events.send(VideoProducerEvent::Frame(f)).unwrap();
            }
            let u = s.poll(now);
            assert_eq!(u.present.unwrap().pts, Duration::from_secs(49));
            assert_eq!(s.desired_position(now), Duration::from_secs(49));
        }
    }

    #[test]
    fn scrub_preview_is_visual_only_until_the_target_lands() {
        for playing in [false, true] {
            let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
            let now = Instant::now();
            opened(&io, 60_000);
            for pts in [0, 33] {
                io.events
                    .send(VideoProducerEvent::Frame(frame(pts)))
                    .unwrap();
            }
            s.poll(now);
            if !playing {
                s.pause(now);
            }
            let target = Duration::from_secs(20);
            s.scrub_to(target, now).unwrap();
            let mut preview = frame(15_000);
            preview.seek_generation = SeekGeneration(1);
            io.events
                .send(VideoProducerEvent::Preview(preview))
                .unwrap();
            let u = s.poll(now);
            assert_eq!(u.present.unwrap().pts, Duration::from_secs(15));
            assert!(u.seek_landed.is_none());
            assert_eq!(s.state(), VideoSessionState::Seeking);
            assert_eq!(s.desired_position(now), target);
            assert_eq!(s.play_intent(), playing);
            assert_eq!(s.current_pts, Some(Duration::ZERO));
            for pts in [20_000, 20_033] {
                let mut landed = frame(pts);
                landed.seek_generation = SeekGeneration(1);
                io.events.send(VideoProducerEvent::Frame(landed)).unwrap();
            }
            let u = s.poll(now);
            assert_eq!(u.present.unwrap().pts, target);
            assert_eq!(u.seek_landed, Some(target));
            assert_eq!(s.play_intent(), playing);
        }
    }

    #[test]
    fn scrub_preview_rejects_stale_and_malformed_pixels_and_prioritizes_landing() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let now = Instant::now();
        opened(&io, 60_000);
        s.poll(now);
        s.seek_to(Duration::from_secs(10), now, None).unwrap();
        s.scrub_to(Duration::from_secs(30), now).unwrap();
        for (session, generation, valid) in [
            (SID, 1, true),
            (VideoSessionId(99), 2, true),
            (SID, 2, false),
        ] {
            let mut f = frame(7000);
            f.session_id = session;
            f.seek_generation = SeekGeneration(generation);
            if !valid {
                f.pixels.clear();
            }
            io.events.send(VideoProducerEvent::Preview(f)).unwrap();
            assert!(s.poll(now).present.is_none());
        }
        for pts in [28_000, 30_000, 30_033] {
            let mut f = frame(pts);
            f.seek_generation = SeekGeneration(2);
            io.events
                .send(if pts < 30_000 {
                    VideoProducerEvent::Preview(f)
                } else {
                    VideoProducerEvent::Frame(f)
                })
                .unwrap();
        }
        let u = s.poll(now);
        assert_eq!(u.present.unwrap().pts, Duration::from_secs(30));
        assert_eq!(u.seek_landed, Some(Duration::from_secs(30)));
    }

    /// Phase 6: a seek while playing flushes, bumps the generation (stale frames
    /// can never present), lands on the new-generation frame, and resumes.
    #[test]
    fn seek_while_playing_flushes_lands_and_resumes() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 60_000);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0); // Playing, presents 0
        drain_credits(&io);

        let target = s
            .seek_to(Duration::from_secs(10), t0, None)
            .expect("seekable");
        assert_eq!(target, Duration::from_secs(10));
        assert_eq!(s.state(), VideoSessionState::Seeking);
        assert_eq!(
            s.position(t0),
            Duration::from_secs(10),
            "HUD shows the target"
        );
        // The producer got the SeekTo followed by fresh credits.
        let mut saw_seek = false;
        let mut fresh = 0;
        while let Ok(m) = io.msgs.try_recv() {
            match m {
                VideoProducerMsg::SeekTo {
                    target,
                    generation,
                    preview_window,
                } => {
                    assert!(preview_window.is_zero());
                    assert_eq!(target, Duration::from_secs(10));
                    assert_eq!(generation, SeekGeneration(1));
                    saw_seek = true;
                }
                VideoProducerMsg::Credit => {
                    assert!(saw_seek, "credits must follow the SeekTo");
                    fresh += 1;
                }
                VideoProducerMsg::Stop => panic!("no stop"),
                VideoProducerMsg::Pace(p) => panic!("{p:?} at normal speed"),
            }
        }
        assert!(saw_seek);
        assert!(fresh >= 2, "fresh credits for the landing, got {fresh}");

        // A stale (old-generation) frame that raced the flush is discarded.
        io.events
            .send(VideoProducerEvent::Frame(frame(66)))
            .unwrap();
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Seeking, "stale frame ignored");

        // The landing frames (new generation, ≥ target) arrive → refill → resume.
        let mut land = frame(10_005);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        let mut next = frame(10_038);
        next.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(next)).unwrap();
        let u = s.poll(t0 + Duration::from_millis(400));
        assert_eq!(
            s.state(),
            VideoSessionState::Playing,
            "was playing → resumes"
        );
        let f = u.present.expect("landing frame presents");
        assert_eq!(f.pts, Duration::from_millis(10_005));
        assert_eq!(
            s.position(t0 + Duration::from_millis(400)),
            Duration::from_millis(10_005),
            "re-anchored at the landed frame"
        );
    }

    /// Phase 6: a paused seek stays paused but shows its landing frame; relative
    /// seeks step from the desired target (the intent), and targets clamp inside
    /// the duration.
    #[test]
    fn paused_seek_presents_once_and_relative_seeks_scrub_the_intent() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0);
        s.pause(t0);
        assert_eq!(s.state(), VideoSessionState::Paused);

        // Two quick relative steps: the second steps from the first's DESIRED
        // target, not from the (unmoved) landed position.
        let t1 = s.seek_by(false, Duration::from_secs(2), t0).unwrap();
        assert_eq!(t1, Duration::from_secs(2));
        let t2 = s.seek_by(false, Duration::from_secs(2), t0).unwrap();
        assert_eq!(t2, Duration::from_secs(4), "scrubs the intent");
        // And clamping: +15 s from 4 s in a 10 s clip pins inside the end.
        let t3 = s.seek_by(false, Duration::from_secs(15), t0).unwrap();
        assert_eq!(t3, Duration::from_millis(9_900), "clamped inside EOS");

        // Landing (newest generation = 3 after three seeks) presents ONE frame
        // and stays paused.
        let mut land = frame(9_900);
        land.seek_generation = SeekGeneration(3);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        let u = s.poll(t0 + Duration::from_millis(100));
        assert_eq!(
            s.state(),
            VideoSessionState::Paused,
            "paused seek stays paused"
        );
        assert_eq!(
            u.present.expect("landing frame shows").pts,
            Duration::from_millis(9_900)
        );
        // Frozen there — no drift while paused.
        assert_eq!(
            s.position(t0 + Duration::from_secs(60)),
            Duration::from_millis(9_900)
        );
    }

    /// Phase 6: after a seek, a stale audio sample (pre-seek position) is ignored
    /// until audio acks near the target — then corrections resume.
    #[test]
    fn audio_ack_gates_corrections_after_a_seek() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened_audio(&io, 60_000, true);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.on_audio_clock(audio_sample(0, AudioClockState::Paused), t0);
        s.poll(t0); // Playing

        s.seek_to(Duration::from_secs(30), t0, None);
        let mut land = frame(30_000);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        let mut next = frame(30_033);
        next.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(next)).unwrap();
        s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Playing);

        // A straggler sample still at the PRE-seek position must not yank the
        // clock back 30 s.
        s.on_audio_clock(audio_sample(1_000, AudioClockState::Playing), t0);
        assert!(
            s.position(t0) >= Duration::from_secs(30),
            "stale audio ignored, got {:?}",
            s.position(t0)
        );
        assert!(!s.sync_diag(t0).contains("av_ms="));
        assert!(s.sync_diag(t0).contains("seek_wait"));
        // Once audio lands near the target, corrections resume (hard band).
        s.on_audio_clock(audio_sample(30_400, AudioClockState::Playing), t0);
        s.on_audio_clock(audio_sample(31_000, AudioClockState::Playing), t0);
        assert_eq!(
            s.position(t0),
            Duration::from_secs(31),
            "post-ack discontinuity re-anchors to audio"
        );
    }

    #[test]
    fn audio_ack_follows_the_frame_that_actually_landed() {
        for resume in [true, false] {
            let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
            let now = Instant::now();
            opened_audio(&io, 60_000, true);
            for ms in [0, 33] {
                io.events
                    .send(VideoProducerEvent::Frame(frame(ms)))
                    .unwrap();
            }
            s.on_audio_clock(audio_sample(0, AudioClockState::Paused), now);
            s.poll(now);
            // A transport stream can resume decoding only at the next
            // keyframe. The shell commits the audio seek to that frame.
            s.seek_to(Duration::from_secs(30), now, Some(resume));
            for ms in [33_000, 33_033] {
                let mut f = frame(ms);
                f.seek_generation = SeekGeneration(1);
                io.events.send(VideoProducerEvent::Frame(f)).unwrap();
            }
            assert_eq!(s.poll(now).seek_landed, Some(Duration::from_secs(33)));
            s.on_audio_clock(audio_sample(33_050, AudioClockState::Playing), now);
            assert!(!s.sync_diag(now).contains("seek_wait"));
            if resume {
                s.on_audio_clock(audio_sample(34_000, AudioClockState::Playing), now);
                assert_eq!(s.position(now), Duration::from_secs(34));
            } else {
                assert_eq!(s.position(now), Duration::from_secs(33));
            }
        }
    }

    /// Phase 6: P on an ended clip replays via a seek to zero on the SAME session.
    #[test]
    fn replay_after_ended_seeks_to_zero_and_resumes() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 100);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        eos(&io);
        s.poll(t0); // 1 frame + EOS → plays it…
        let _ = s.poll(t0 + Duration::from_millis(5));
        let u = s.poll(t0 + Duration::from_millis(10));
        assert_eq!(s.state(), VideoSessionState::Ended);
        let _ = u;

        assert_eq!(s.replay(t0), Some(Duration::ZERO));
        assert_eq!(s.state(), VideoSessionState::Seeking);
        let mut land = frame(0);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        let mut next = frame(33);
        next.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(next)).unwrap();
        let u = s.poll(t0 + Duration::from_millis(20));
        assert_eq!(s.state(), VideoSessionState::Playing, "replay resumes");
        assert_eq!(u.present.expect("frame 0 presents").pts, Duration::ZERO);
    }

    /// Task 79.10: an NV12 producer's frames flow with **format-aware** credit
    /// sizing — `Opened.frame_bytes` (w·h·3/2) replaces the old w·h·4 assumption,
    /// so the same byte budget admits 2.67× more lookahead, and the budget
    /// invariant holds against the real (smaller) frames.
    #[test]
    fn nv12_frames_credit_at_their_real_size() {
        // Budget: exactly two 4×4 NV12 frames (24 B each) + frame cap 4.
        let budget = VideoQueueBudget {
            max_bytes: 48,
            max_frames: 4,
        };
        // Construction-time ceiling: the RGBA-sized guess (64 B) — over budget,
        // so only the one-frame exception credit flows until Opened corrects it.
        let (mut s, io) = VideoSession::with_budget(SID, 64, budget);
        let t0 = Instant::now();
        s.poll(t0);
        assert_eq!(drain_credits(&io), 1, "RGBA-sized guess over-throttles");

        io.events
            .send(VideoProducerEvent::Opened {
                session_id: SID,
                duration: Some(Duration::from_secs(10)),
                width: 4,
                height: 4,
                has_audio: false,
                frame_bytes: 24, // 4·4·3/2 — the NV12 truth
            })
            .unwrap();
        s.poll(t0);
        assert_eq!(drain_credits(&io), 1, "corrected size admits the 2nd frame");

        let nv12_frame = |pts_ms: u64| VideoFrame {
            session_id: SID,
            seek_generation: SeekGeneration::FIRST,
            pts: Duration::from_millis(pts_ms),
            width: 4,
            height: 4,
            format: PixelFormat::Nv12,
            pixels: vec![0; 24],
            color: VideoColorInfo::srgb(),
        };
        io.events
            .send(VideoProducerEvent::Frame(nv12_frame(0)))
            .unwrap();
        io.events
            .send(VideoProducerEvent::Frame(nv12_frame(33)))
            .unwrap();
        let u = s.poll(t0);
        assert_eq!(s.state(), VideoSessionState::Playing);
        let f = u.present.expect("NV12 frames present like any other");
        assert_eq!(f.format, PixelFormat::Nv12);
        assert!(f.is_well_formed());
        s.assert_budget_invariant();
    }

    /// Frame stepping (task #79 follow-up): a forward step while paused serves the
    /// next decoded frame straight from the queue, freezes the clock at its PTS,
    /// and stays paused; at the end of the queue it's a no-op.
    #[test]
    fn step_forward_pops_the_queue_and_freezes_at_its_pts() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0); // → Playing, presents pts 0
        s.pause(t0);

        let stepped = match s.step_frame(true, t0) {
            FrameStep::Present(f) => f,
            other => panic!("expected a queued frame, got {other:?}"),
        };
        assert_eq!(stepped.pts, Duration::from_millis(33));
        assert_eq!(
            s.state(),
            VideoSessionState::Paused,
            "stepping stays paused"
        );
        assert_eq!(
            s.position(t0 + Duration::from_secs(60)),
            Duration::from_millis(33),
            "clock frozen at the stepped frame"
        );
        s.assert_budget_invariant();

        // Queue drained: the next forward step is a no-op until frames arrive.
        assert!(matches!(s.step_frame(true, t0), FrameStep::None));
    }

    /// A backward step is a paused seek to one learned frame interval back — it
    /// lands exactly on the previous frame for CFR content and stays paused.
    #[test]
    fn step_backward_seeks_one_interval_back_and_stays_paused() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, 10_000);
        io.events.send(VideoProducerEvent::Frame(frame(0))).unwrap();
        io.events
            .send(VideoProducerEvent::Frame(frame(33)))
            .unwrap();
        s.poll(t0); // presents pts 0
        let _ = s.poll(t0 + Duration::from_millis(34)); // presents pts 33 (interval learned)
        s.pause(t0 + Duration::from_millis(35));

        let target = match s.step_frame(false, t0 + Duration::from_millis(35)) {
            FrameStep::Seeking(t) => t,
            other => panic!("expected a paused seek, got {other:?}"),
        };
        // Position froze ~35 ms; one 33 ms interval + the guard back ⇒ the first
        // frame ≥ target is pts 0 — the previous frame.
        assert!(target < Duration::from_millis(33), "target {target:?}");
        assert_eq!(s.state(), VideoSessionState::Seeking);
        let mut land = frame(0);
        land.seek_generation = SeekGeneration(1);
        io.events.send(VideoProducerEvent::Frame(land)).unwrap();
        let u = s.poll(t0 + Duration::from_millis(100));
        assert_eq!(u.present.expect("landing frame shows").pts, Duration::ZERO);
        assert_eq!(s.state(), VideoSessionState::Paused, "stays paused");

        // At the first frame, stepping back again is a no-op.
        assert!(matches!(
            s.step_frame(false, t0 + Duration::from_millis(101)),
            FrameStep::None
        ));
    }

    /// End to end on Windows: the real MF producer streaming the committed H.264
    /// fixture (~1 s, 30 fps, black lead-in) into a real session, in real time.
    /// The CFR acceptance in miniature: all frames present in order and the clip
    /// completes at roughly wall duration, with the budget invariant held on
    /// every poll.
    #[cfg(windows)]
    #[test]
    fn real_producer_plays_the_fixture_to_ended_at_wall_duration() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/black_then_color.mp4");
        let (mut s, io) = VideoSession::new(SID, 64 * 64 * 4);
        let input = blaze_decode::VideoInput::Path(fixture.clone());
        std::thread::spawn(move || {
            blaze_decode::run_video_producer(
                &input,
                None,
                SID,
                SeekGeneration::FIRST,
                io.events,
                io.msgs,
                blaze_decode::VideoProducerOptions::default(),
            );
        });

        let t0 = Instant::now();
        let mut presented = 0usize;
        let mut last_pts = None::<Duration>;
        // With everything else going on, Windows took 12 s to begin once (the CI, 2026-12-31). That's not what this is about.
        let mut began = None;
        loop {
            let now = Instant::now();
            let u = s.poll(now);
            s.assert_budget_invariant();
            if let Some(f) = u.present {
                if let Some(prev) = last_pts {
                    assert!(f.pts > prev, "frames present in PTS order");
                }
                last_pts = Some(f.pts);
                began.get_or_insert(now);
                presented += 1;
            }
            match s.state() {
                VideoSessionState::Ended => break,
                VideoSessionState::Failed => panic!("failed: {:?}", s.error),
                _ => {}
            }
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "fixture must finish (presented {presented})"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let wall = began.expect("a frame").elapsed();
        assert!(
            (25..=35).contains(&presented),
            "~30 fixture frames, got {presented}"
        );
        // ~1 s of media completes in roughly wall duration (pacing is real).
        assert!(
            wall >= Duration::from_millis(800) && wall < Duration::from_secs(5),
            "wall {wall:?}"
        );
        assert!(s.duration.is_some(), "Opened carried the duration");
    }

    /// Opt-in perf measurement (task #79 phase 7 acceptance): `P` → first
    /// presented frame, over several fresh sessions against a real clip.
    /// `PB_VIDEO_PERF_CLIP=<path> cargo test -p blaze-app-core --release
    ///  opt_in_p_to_first_frame -- --nocapture`
    #[cfg(windows)]
    #[test]
    fn opt_in_p_to_first_frame_latency() {
        let Ok(clip) = std::env::var("PB_VIDEO_PERF_CLIP") else {
            eprintln!("PB_VIDEO_PERF_CLIP not set — skipping");
            return;
        };
        let path = std::path::PathBuf::from(clip);
        const RUNS: usize = 8;
        let mut ms: Vec<f64> = Vec::new();
        for i in 0..RUNS {
            let sid = VideoSessionId(100 + i as u64);
            let (mut s, io) = VideoSession::new(sid, 3840 * 2160 * 4);
            // No shell audio player in this harness: report it failed up front so
            // the measurement is the VIDEO pipeline, not the audio-ready timeout.
            s.on_audio_clock(
                AudioClockSample {
                    session_id: sid,
                    state: AudioClockState::Failed,
                    position: Duration::ZERO,
                    sampled_at_monotonic: Duration::ZERO,
                    output_latency: None,
                    speed: None,
                },
                Instant::now(),
            );
            let p = blaze_decode::VideoInput::Path(path.clone());
            std::thread::spawn(move || {
                blaze_decode::run_video_producer(
                    &p,
                    None,
                    sid,
                    SeekGeneration::FIRST,
                    io.events,
                    io.msgs,
                    blaze_decode::VideoProducerOptions::default(),
                );
            });
            let t0 = Instant::now();
            loop {
                if s.poll(Instant::now()).present.is_some() {
                    ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
                assert!(
                    t0.elapsed() < Duration::from_secs(20),
                    "first frame must arrive"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            s.stop();
            // Give the retiring reader a beat so runs don't contend.
            std::thread::sleep(Duration::from_millis(150));
        }
        ms.sort_by(f64::total_cmp);
        let pct = |p: f64| ms[((ms.len() - 1) as f64 * p).round() as usize];
        eprintln!(
            "P → first frame over {RUNS} runs: p50={:.0}ms p95={:.0}ms ({})",
            pct(0.5),
            pct(0.95),
            path.display(),
        );
    }

    /// How well a real film plays above normal speed (task #201), without sound or a window:
    /// `PB_VIDEO_PERF_CLIP=<path> cargo test -p blaze-app-core --release --features ffvideo
    ///  opt_in_fast_playback -- --nocapture`
    #[cfg(any(all(unix, feature = "ffvideo"), all(windows, feature = "ffprobe")))]
    #[test]
    fn opt_in_fast_playback() {
        let Ok(clip) = std::env::var("PB_VIDEO_PERF_CLIP") else {
            return;
        };
        for speed in [1.0f32, 2.0, 3.0, 4.0] {
            let (mut s, io) = VideoSession::new(SID, 3840 * 2160 * 3);
            s.on_audio_clock(audio_sample(0, AudioClockState::Failed), Instant::now());
            let input = blaze_decode::VideoInput::Path(clip.clone().into());
            std::thread::spawn(move || {
                let mut options = blaze_decode::VideoProducerOptions::default();
                (options.planar, options.supports_p010) = (true, true);
                blaze_decode::run_ff_video_producer(
                    &input,
                    None,
                    SID,
                    SeekGeneration::FIRST,
                    io.events,
                    io.msgs,
                    io.cancel,
                    options,
                );
            });
            s.set_speed(speed, Instant::now());
            let (mut late, mut gaps, mut last) = (Vec::new(), Vec::new(), None::<Instant>);
            let mut start = None;
            while start.is_none_or(|t: Instant| t.elapsed() < Duration::from_secs(6)) {
                let now = Instant::now();
                if let Some(f) = s.poll(now).present {
                    start.get_or_insert(now);
                    let behind = s.position(now).saturating_sub(f.pts).as_secs_f64();
                    late.push(behind * 1000. / f64::from(speed));
                    gaps.extend(last.replace(now).map(|t| (now - t).as_secs_f64() * 1000.));
                }
                assert_ne!(s.state(), VideoSessionState::Failed, "{:?}", s.error);
                std::thread::sleep(Duration::from_millis(4));
            }
            s.stop();
            late.sort_by(f64::total_cmp);
            gaps.sort_by(f64::total_cmp);
            let at = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
            eprintln!(
                "{speed}x: {:.0} pictures a second, gaps p50 {:.0} p95 {:.0} max {:.0} ms, late p50 {:.0} p95 {:.0} max {:.0} ms, waited {} times",
                late.len() as f64 / 6.,
                at(&gaps, 0.5), at(&gaps, 0.95), at(&gaps, 1.),
                at(&late, 0.5), at(&late, 0.95), at(&late, 1.),
                s.rebuffers(),
            );
        }
    }

    /// Real old films (#456, #458): `OLD_FILMS=<folder> cargo test --release -p blaze-app-core --features ffvideo old_films_of_a_folder -- --ignored
    /// --nocapture`, on Windows with `ffprobe`. Each one's poster, pictures and sound, read to its end or for some seconds.
    #[cfg(any(all(unix, feature = "ffvideo"), all(windows, feature = "ffprobe")))]
    #[test]
    #[ignore = "needs OLD_FILMS pointing at a folder"]
    fn old_films_of_a_folder() {
        use std::sync::atomic::AtomicBool;
        let folder = std::env::var("OLD_FILMS").unwrap();
        let mut films: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| crate::video::classify_library_file(p).is_some())
            .collect();
        films.sort();
        for film in films {
            let name = film.file_name().unwrap().to_string_lossy().into_owned();
            let is = blaze_decode::ff_identify(&film, None).identity;
            let start = Instant::now();
            let input = blaze_decode::VideoInput::Path(film.clone());
            let poster =
                blaze_decode::ff_decode_video_poster(&input, None, &AtomicBool::new(false));
            let poster = match poster {
                Ok(img) => {
                    let bright = img
                        .pixels
                        .iter()
                        .step_by(97)
                        .map(|b| u64::from(*b))
                        .sum::<u64>();
                    let mean = bright / (img.pixels.len() as u64 / 97).max(1);
                    format!("poster {}x{} ({mean})", img.width, img.height)
                }
                Err(e) => format!("NO POSTER: {e}"),
            };
            let took = start.elapsed().as_millis();
            let (mut s, io) = VideoSession::new(SID, 3840 * 2160 * 3);
            s.on_audio_clock(audio_sample(0, AudioClockState::Failed), Instant::now());
            let input = blaze_decode::VideoInput::Path(film.clone());
            std::thread::spawn(move || {
                let options = blaze_decode::VideoProducerOptions::default();
                let (first, size) = (SeekGeneration::FIRST, None);
                blaze_decode::run_ff_video_producer(
                    &input, size, SID, first, io.events, io.msgs, io.cancel, options,
                );
            });
            s.set_speed(4.0, Instant::now());
            let (begins, mut pictures, mut at) = (Instant::now(), 0, Duration::ZERO);
            let most = std::env::var("FOR").ok().and_then(|s| s.parse().ok());
            while begins.elapsed() < Duration::from_secs(most.unwrap_or(6))
                && !matches!(
                    s.state(),
                    VideoSessionState::Ended | VideoSessionState::Failed
                )
            {
                if let Some(f) = s.poll(Instant::now()).present {
                    (pictures, at) = (pictures + 1, f.pts);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let (state, length, error) = (s.state(), s.duration, s.error.clone());
            s.stop();
            // As the app plays a song, which is stricter than for a film's sound.
            let song = is == blaze_decode::Identity::AudioOnly || name.ends_with(".ra");
            let sound = if song {
                blaze_decode::FfAudioDecoder::open_audio(&blaze_decode::AudioInput::file(&film), 2)
                    .map_err(|e| e.to_string())
            } else {
                blaze_decode::FfAudioDecoder::open(&blaze_decode::VideoInput::Path(film))
            };
            let sound = sound.map(|mut d| {
                let (mut samples, mut loud) = (0, false);
                while let Ok(some) = d.read(4800) {
                    loud |= some.iter().any(|s| s.abs() > 1e-4);
                    samples += some.len();
                    if some.is_empty() || samples > 48_000 * 60 {
                        break;
                    }
                }
                let each = d.rate().max(1) as usize * d.channels().max(1) as usize;
                format!(
                    "{:.1} s of sound, loud {loud}",
                    samples as f64 / each as f64
                )
            });
            eprintln!("{name}: {is:?}, {poster} in {took} ms, {pictures} pictures up to {at:.1?} of {length:.1?}, {state:?} {error:?}, {sound:?}");
        }
    }

    /// Duration independence as a structural property: stream 10 000 frames
    /// through and assert the queue + credit budget invariant after every poll —
    /// the plateau, not a fixed delta.
    #[test]
    fn ten_thousand_frames_hold_the_plateau() {
        let (mut s, io) = VideoSession::new(SID, FRAME_BYTES);
        let t0 = Instant::now();
        opened(&io, u64::MAX / 2);
        s.poll(t0);

        let mut sent = 0u64;
        let mut presented = 0u64;
        let mut credits = drain_credits(&io);
        let mut now = t0;
        while presented < 10_000 {
            // Producer: honor every credit immediately (fastest producer).
            while credits > 0 {
                io.events
                    .send(VideoProducerEvent::Frame(frame(sent * 10)))
                    .unwrap();
                sent += 1;
                credits -= 1;
            }
            // Consumer: tick 10 ms (frames are 10 ms apart → one due per tick).
            now += Duration::from_millis(10);
            if s.poll(now).present.is_some() {
                presented += 1;
            }
            s.assert_budget_invariant();
            credits += drain_credits(&io);
        }
        assert!(
            sent - presented <= crate::video::VIDEO_QUEUE_MAX_FRAMES as u64,
            "lookahead stays within the cap"
        );
    }
}
