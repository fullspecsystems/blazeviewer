//! Priority decode worker pool (plan §3.2 / §3.4; multi-consumer contract task #83).
//!
//! Decode + file I/O run here, **never on the event loop**. The pool pulls the
//! highest-priority job (priority = want-list index, 0 = the on-screen image),
//! reads the bytes off disk, decodes-to-fit, and ships the result back over a
//! channel for the main thread to upload during prefetch.
//!
//! Properties that make it safe under fast navigation:
//! - **Priority + dedup:** the current image jumps the queue; an item already
//!   queued or in-flight *for the same purpose* is never decoded twice.
//! - **Cancellation:** `set_targets` flags jobs no longer wanted; queued ones are
//!   dropped and an in-flight one's result is discarded when it finishes. Staleness
//!   is per-[`Validity`] domain (#119): a content-generation change kills everything,
//!   a geometry-epoch change kills only decode-to-fit work — Originals, thumbs, and
//!   poster walks survive a resize/fullscreen toggle.
//! - **Byte-budget backpressure:** workers park rather than decode further ahead
//!   than the uploader can drain, so memory stays bounded no matter how deep the
//!   prefetch window is (worker count is capped too — see `recommended_workers`).
//! - **Multi-consumer identity (task #83):** a request is `(item, purpose)` within
//!   an epoch, so a thumbnail want for item N can never cancel, dedup away, or be
//!   deduped away by the viewer's display want for the same N. The caller composes
//!   ONE merged priority list with every display/poster want ahead of every thumb
//!   want; the pool trusts that order.
//! - **A drive that doesn't answer (task #315):** nothing can call off a read, so a job
//!   that nobody wants any more keeps its thread until the drive answers. After
//!   [`LET_GO`] a job on another drive doesn't count those: another thread takes it, and
//!   goes when they're back. On one drive there are never more than the usual number, and
//!   on all but this computer's own disk never more than twice that. The host starts
//!   those threads, with [`DecodePool::look_after`], so that nothing is different while
//!   every drive answers.
//! - **Occupancy guard (task #83):** priority alone can't prevent inversion — if
//!   every worker were mid-thumb-decode when a nav keypress arrived, the display
//!   job would wait behind them. Thumb-purpose jobs are capped at
//!   `max(1, workers - 2)` concurrent, so a display job always finds a free worker.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use blaze_decode::{DecodeError, DecodedImage, FitBox};
use blaze_source::ItemSource;

use crate::readers::Place;

/// How long a job may go on reading after nobody wants it any more, before it's taken for stuck. One that has read its file
/// says so ([`has_read`]), and is only waited for.
const LET_GO: Duration = Duration::from_millis(250);

/// How long quitting waits for the threads. The window is gone by then, and what's still reading may do so for minutes.
const LAST_WAIT: Duration = Duration::from_secs(5);

/// Which consumer a decode serves. `Display` covers the viewer's whole ladder
/// (current / previews / sharp-ring fulls / video posters — their relative
/// priority is the want-list *order*); `Thumb` is the Thumbnails strip (task
/// #83). Separating consumers in the request identity is what guarantees thumb
/// demand can never displace display work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    Display,
    Thumb,
    /// A poster-selection walk (task #114): the ONE scored walk per movie that
    /// chooses the poster frame and cuts every consumer's artifact from it.
    /// Geometry-NEUTRAL ([`Validity::Content`]) and class-mutable (thumb-cap
    /// occupancy until display demand joins; see `Want::poster_select`).
    PosterSelect,
}

/// The staleness domain of a decode job — **what invalidates its result** (task #119, the
/// one staleness law). Declared per work kind by [`validity`], enforced everywhere staleness
/// is judged: the [`DecodePool::set_targets`] cancel arms, the core's ingestion/staging,
/// ring-rebuild retention, and the drain admit gate. A resize must never kill or discard
/// viewport-independent work (the fullscreen-toggle storm, task #119); a deck change kills
/// everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
    /// Depends on the viewport: stale when the geometry epoch moves OR the deck changes
    /// (a decode-to-fit `Fit` — its pixels are sized to a specific viewport).
    Geometry,
    /// Depends only on the content: stale only when the deck (content generation) changes
    /// (an `Original`'s native pixels, a fixed-box thumb, a poster-selection choice).
    Content,
}

/// The one place a work kind's staleness domain is declared. Exhaustive on purpose — a new
/// [`Purpose`] or `RepKind` does not compile until someone decides what invalidates it.
pub fn validity(purpose: Purpose, rep: blaze_core::RepKind) -> Validity {
    match (purpose, rep) {
        (Purpose::Display, blaze_core::RepKind::Fit) => Validity::Geometry,
        (Purpose::Display, blaze_core::RepKind::Original) => Validity::Content,
        (Purpose::Thumb, _) => Validity::Content,
        (Purpose::PosterSelect, _) => Validity::Content,
    }
}

/// The injected decode step (resolves the item's bytes from the source, then
/// decodes; a fake in tests). The pool is **source-agnostic** — it carries the
/// `ItemSource` and an item index, never a path, so a filesystem listing and a
/// ZIP archive flow through the same pool. The `bool` is `allow_preview`: true
/// requests a fast embedded preview where one exists (HEIC thumbnail, RAW
/// preview), false forces the full-resolution decode. The [`Purpose`] lets the
/// decode route format-specific fast paths (a thumb decode may use the EXIF
/// IFD1 thumbnail; a display decode never does). The `&AtomicBool` is the
/// job's cancel flag, set by `set_targets` when the item is no longer wanted —
/// long steps (the video poster walk, task #79) check it mid-job; single-shot
/// image decodes may ignore it (the result is discarded either way).
pub type DecodeFn = dyn Fn(
        &dyn ItemSource,
        usize,
        Option<FitBox>,
        bool,
        Purpose,
        &AtomicBool,
    ) -> Result<DecodedImage, DecodeError>
    + Send
    + Sync;

/// Identifies a unit of decode work: which item, for which consumer, at which
/// geometry epoch and content generation, in which representation. Both generations
/// ride back on the [`Outcome`] so the main thread can judge staleness by the job's
/// [`Validity`] domain (#119): a `Fit` decoded for a stale geometry is discarded; an
/// `Original`/thumb/selection is discarded only when the *deck* changed. The purpose
/// routes the result to its consumer (ring vs thumb cache); the `rep_kind` (#106.7 §5)
/// keeps a full-res `Original` want and a decode-to-`Fit` want for the *same* item from
/// deduping each other away — the parked full-res tier requests the Original alongside
/// the on-screen Fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeKey {
    pub item: usize,
    /// The geometry epoch at enqueue. Meaningful for [`Validity::Geometry`] staleness;
    /// informational for `Content` jobs (their fitted artifacts carry their own tag).
    pub epoch: u64,
    /// The content generation at enqueue — the deck identity (#109.3). Every job carries
    /// it; `Content` jobs are judged by it alone.
    pub content_gen: u64,
    pub purpose: Purpose,
    pub rep_kind: blaze_core::RepKind,
}

/// The representation a decode produces: a decode-to-fit target (`fit = Some`) is a
/// `Fit` texture; a full-resolution decode (`fit = None`) is an `Original`.
fn rep_kind_of(fit: &Option<FitBox>) -> blaze_core::RepKind {
    match fit {
        Some(_) => blaze_core::RepKind::Fit,
        None => blaze_core::RepKind::Original,
    }
}

/// One prioritized want (the `set_targets` element): highest priority first in
/// the slice. The caller (AppCore's `request_prefetch`) composes display wants
/// ahead of thumb wants in a single merged list.
#[derive(Debug, Clone, Copy)]
pub struct Want {
    pub item: usize,
    pub fit: Option<FitBox>,
    pub preview: bool,
    pub purpose: Purpose,
    /// [`Purpose::PosterSelect`] only: whether display demand exists. `false` =
    /// thumb-only, scheduled under the thumb occupancy cap; `true` = display
    /// class. Mutating this across `set_targets` calls PROMOTES a queued
    /// selection in place (identity unchanged, no restart — Codex #114 r3).
    pub display_class: bool,
    /// [`Purpose::PosterSelect`] only: the absolute replay locator
    /// `(origin_hns, relative_hns)` of an already-chosen frame (task #114
    /// phase 3). When set, the selection is a cheap decode-forward REPLAY of
    /// that exact frame, not a fresh scored walk — how an evicted artifact is
    /// re-obtained after resize/eviction.
    pub replay: Option<(i64, i64)>,
    /// [`Purpose::PosterSelect`] only: this job holds NATIVE-sized frame
    /// buffers while it runs (a native-variant walk, or any replay — both
    /// materialize a native frame). Capped at [`NATIVE_WALK_CAP`] concurrent by
    /// the scheduler (phase-2 RAM permit): the pool's `inflight_bytes` counts
    /// nothing until a decode RETURNS, so unbounded native walks would hold
    /// ~2 native buffers each invisibly.
    pub native_class: bool,
}

/// Max concurrent native-class selections (the phase-2 RAM permit: each holds
/// up to ~2 native RGBA buffers — best-so-far + current candidate — before any
/// byte is accounted).
pub const NATIVE_WALK_CAP: usize = 2;

impl Want {
    pub fn display(item: usize, fit: Option<FitBox>, preview: bool) -> Want {
        Want {
            item,
            fit,
            preview,
            purpose: Purpose::Display,
            display_class: true,
            replay: None,
            native_class: false,
        }
    }

    /// A thumbnail fill: always preview-friendly (embedded previews are the
    /// cheap tier), fitted to the thumb box.
    pub fn thumb(item: usize, fit: FitBox) -> Want {
        Want {
            item,
            fit: Some(fit),
            preview: true,
            purpose: Purpose::Thumb,
            display_class: false,
            replay: None,
            native_class: false,
        }
    }

    /// A poster-selection walk (task #114). `fit` is the display fit the Fit
    /// artifact should be cut for (the pool tags that artifact with the geometry
    /// epoch at enqueue — it alone goes stale on resize; the choice does not).
    /// The content generation it belongs to is the batch's `set_targets`
    /// `content_gen` — a selection is deck-scoped like every `Content` job (#119
    /// retired the per-want `sel_gen` smuggling).
    pub fn poster_select(item: usize, fit: Option<FitBox>, display_class: bool) -> Want {
        Want {
            item,
            fit,
            preview: false,
            purpose: Purpose::PosterSelect,
            display_class,
            replay: None,
            native_class: false,
        }
    }

    /// Attach a replay locator (phase 3): the selection becomes a decode-forward
    /// replay of the already-chosen frame. Replays are native-class.
    pub fn with_replay(mut self, replay: Option<(i64, i64)>) -> Want {
        self.replay = replay;
        if replay.is_some() {
            self.native_class = true;
        }
        self
    }

    /// Mark the job native-class (the phase-2 native-walk variant).
    pub fn with_native_class(mut self, native: bool) -> Want {
        self.native_class = self.native_class || native;
        self
    }
}

/// The dedup identity of a want/job. Selections force `RepKind::Fit` so their
/// identity is stable regardless of the display mode's fit (`fit: None` in
/// Original mode would otherwise flip the rep and split the identity).
fn want_key(w: &Want) -> (usize, Purpose, blaze_core::RepKind) {
    match w.purpose {
        Purpose::PosterSelect => (w.item, w.purpose, blaze_core::RepKind::Fit),
        _ => (w.item, w.purpose, rep_kind_of(&w.fit)),
    }
}

/// Why a small picture isn't made: its file would have to be downloaded for it.
pub(crate) const ONLY_IN_THE_CLOUD: &str = "It's only in the cloud.";

/// A finished decode handed back to the main thread. Dropping it frees the item's
/// bytes from the pool's in-flight budget (RAII), so the upload→drop cycle is what
/// lets workers proceed.
pub struct Outcome {
    pub key: DecodeKey,
    /// The decoded image for `Display`/`Thumb` outcomes. INVARIANT: for a
    /// [`Purpose::PosterSelect`] outcome this is a placeholder `Err` no consumer
    /// may read — the drain matches `PosterSelect` FIRST and consumes
    /// [`selection`](Self::selection) instead (pinned by test).
    pub result: Result<DecodedImage, DecodeError>,
    /// The typed poster-selection payload (task #114). `Some` iff
    /// `key.purpose == PosterSelect`; its `key.epoch` is the CONTENT generation.
    pub selection: Option<Result<blaze_decode::PosterSelection, DecodeError>>,
    /// The geometry epoch the job's `fit` was taken from — the Fit ARTIFACT's
    /// staleness tag for selections (Codex #114 r3: a selection survives a
    /// resize, its cut Fit does not). Equals `key.epoch` for non-selections.
    pub fit_tag_epoch: u64,
    /// The `FitBox` the job's artifacts were cut for — the OTHER half of the
    /// artifact tag (phase-1 review finding 1: a thumb-only walk promoted to
    /// display mid-flight has the right epoch but a ~thumb-sized Fit; the epoch
    /// alone would admit it as the display poster).
    pub fit_tag: Option<FitBox>,
    /// The JOB's `allow_preview` flag (not the image's `is_preview`). Load-bearing for the
    /// drain's upgrade bookkeeping: an `is_preview` image from a `preview: true` job landing on
    /// an already-resident preview is a DUPLICATE (the pool untracks a finished job before its
    /// outcome is drained, so a blaze-time re-issue can decode the same preview twice) and must
    /// be dropped — only an `is_preview` image from a `preview: false` job means "a genuine
    /// full request could only produce a preview" (the RAW case) and may end the sharpen loop.
    /// Conflating the two poisoned `upgrade_done` and left photos stuck blurry (2026-07-19).
    pub preview: bool,
    /// The [look generation](blaze_decode::look_generation) read just before the decode ran: a
    /// pixel-affecting setting that moved past it since (a new 3D model colour) may have
    /// missed these pixels. The core drops such a model still on arrival rather than show
    /// the old colour (`AppCore::recolor_models`).
    pub look_gen: u64,
    password_gen: u64,
    /// The pool's byte-budget RAII (freed on drop). `None` for a *synthetic* outcome not
    /// produced by the pool — a macOS archive-video poster the shell generated and fed back
    /// in (`Outcome::synthetic`); it carries no pool budget.
    _budget: Option<BudgetGuard>,
}

impl Outcome {
    /// A result that did **not** come from the decode pool — the macOS shell's archive-video
    /// poster (generated via `AVAssetImageGenerator`), fed into the resident ring through the
    /// normal `drain_results` upload path. Carries no pool byte-budget.
    pub fn synthetic(
        item: usize,
        epoch: u64,
        content_gen: u64,
        rep_kind: blaze_core::RepKind,
        result: Result<DecodedImage, DecodeError>,
    ) -> Self {
        Outcome {
            key: DecodeKey {
                item,
                epoch,
                content_gen,
                purpose: Purpose::Display,
                rep_kind,
            },
            result,
            selection: None,
            fit_tag_epoch: epoch,
            fit_tag: None,
            preview: false, // a synthetic poster is a definitive full, not a preview request
            look_gen: blaze_decode::look_generation(),
            password_gen: 0,
            _budget: None,
        }
    }

    /// [`synthetic`](Self::synthetic) that additionally **inherits `donor`'s
    /// pool byte-budget reservation** (phase-1 review finding 4): when a
    /// selection's Fit artifact re-enters the drain as a display outcome, the
    /// backpressure must follow the pixels — otherwise dropping the selection
    /// outcome releases the whole summed charge while the Fit still sits in
    /// `pending_uploads`.
    pub fn synthetic_from(
        donor: &mut Outcome,
        item: usize,
        epoch: u64,
        rep_kind: blaze_core::RepKind,
        result: Result<DecodedImage, DecodeError>,
    ) -> Self {
        // The child inherits the DONOR's content generation (Codex #119 r2): a fanned-out
        // artifact belongs to the deck its walk ran against, never to whatever generation
        // is current at fan-out time.
        let mut o = Outcome::synthetic(item, epoch, donor.key.content_gen, rep_kind, result);
        o._budget = donor._budget.take();
        o.look_gen = donor.look_gen;
        o
    }

    /// Carve `bytes` of `donor`'s budget reservation into a new synthetic
    /// outcome (phase 3: ONE selection payload fans into SEVERAL staged
    /// outcomes - the Fit and the Original each carry their own share of the
    /// backpressure; the remainder releases when the donor drops).
    pub fn synthetic_carved(
        donor: &mut Outcome,
        item: usize,
        epoch: u64,
        rep_kind: blaze_core::RepKind,
        result: Result<DecodedImage, DecodeError>,
        bytes: usize,
    ) -> Self {
        // Content generation from the donor, like `synthetic_from` (Codex #119 r2).
        let mut o = Outcome::synthetic(item, epoch, donor.key.content_gen, rep_kind, result);
        o.look_gen = donor.look_gen;
        if let Some(g) = donor._budget.as_mut() {
            let carved = bytes.min(g.bytes);
            g.bytes -= carved;
            o._budget = Some(BudgetGuard::new(g.shared.clone(), carved));
        }
        o
    }

    /// Mark this (synthetic/test) outcome as produced by an `allow_preview` job — the
    /// preview-first request shape, for tests exercising the duplicate-preview drain rule.
    pub fn from_preview_request(mut self) -> Self {
        self.preview = true;
        self
    }

    /// A pool-less poster-selection outcome (task #114) for drain-routing tests:
    /// `gen` is the content generation (`key.content_gen` since #119 retired the
    /// epoch smuggling), `fit_tag_epoch` the geometry epoch its Fit artifact was
    /// cut for (also stamped as `key.epoch`, the enqueue-time geometry).
    pub fn synthetic_selection(
        item: usize,
        gen: u64,
        fit_tag_epoch: u64,
        fit_tag: Option<FitBox>,
        selection: Result<blaze_decode::PosterSelection, DecodeError>,
    ) -> Self {
        Outcome {
            key: DecodeKey {
                item,
                epoch: fit_tag_epoch,
                content_gen: gen,
                purpose: Purpose::PosterSelect,
                rep_kind: blaze_core::RepKind::Fit,
            },
            result: Err(DecodeError::Corrupt("poster-selection payload".into())),
            selection: Some(selection),
            fit_tag_epoch,
            fit_tag,
            preview: false,
            look_gen: blaze_decode::look_generation(),
            password_gen: 0,
            _budget: None,
        }
    }

    /// Nothing is wrong with the file: nobody has downloaded it yet.
    pub(crate) fn is_in_the_cloud(&self) -> bool {
        matches!(&self.result, Err(DecodeError::NothingToShow(why)) if why == ONLY_IN_THE_CLOUD)
    }

    /// Move the decoded image out, dropping the pool byte-budget reservation —
    /// the T0 handoff (task #83): after the ring upload, the CPU buffer travels
    /// to the thumb-derive thread without cloning, and the budget frees here so
    /// the derive thread can never backpressure display decodes.
    pub fn into_image(self) -> Option<DecodedImage> {
        self.result.ok()
    }
}

struct BudgetGuard {
    shared: Arc<Shared>,
    bytes: usize,
}

impl BudgetGuard {
    /// Every live guard counts one **outstanding** outcome (#119, Codex r2 h1): ordinary
    /// jobs untrack BEFORE their outcome is sent, so `queue`/`tracked` can both be empty
    /// while a result sits undrained in the channel — `outstanding` is what keeps
    /// [`DecodePool::has_work`] (and with it the host pump) honest across that handoff.
    /// Counted even at `bytes == 0` (decode errors charge nothing but still need draining).
    fn new(shared: Arc<Shared>, bytes: usize) -> Self {
        shared.outstanding.fetch_add(1, Ordering::AcqRel);
        BudgetGuard { shared, bytes }
    }
}

impl Drop for BudgetGuard {
    fn drop(&mut self) {
        self.shared.outstanding.fetch_sub(1, Ordering::AcqRel);
        if self.bytes == 0 {
            return;
        }
        let mut inner = self.shared.inner.lock().unwrap();
        inner.inflight_bytes = inner.inflight_bytes.saturating_sub(self.bytes);
        drop(inner);
        self.shared.cv.notify_all();
    }
}

struct Job {
    password_gen: u64,
    key: DecodeKey,
    /// The source to resolve this item's bytes from. Carried per-job (not stored
    /// once on the pool) so a playlist rebuild — which hands a new source to the
    /// next `set_targets` — can't make an in-flight decode resolve against the
    /// wrong source; the stale job keeps its original source and its result is
    /// discarded by epoch/want checks.
    source: Arc<dyn ItemSource>,
    fit: Option<FitBox>,
    /// Whether to decode a fast preview (true) or the full resolution (false).
    preview: bool,
    prio: u32,
    cancel: Arc<AtomicBool>,
    /// The geometry epoch `fit` was taken from (selections: the Fit artifact's
    /// staleness tag; others: == key.epoch). Updated in place when a QUEUED
    /// selection is re-emitted after a resize.
    fit_tag_epoch: u64,
    /// Scheduling class for [`Purpose::PosterSelect`] jobs: `true` = thumb-only
    /// demand, counted under the thumb occupancy cap. Mutated in place by
    /// promotion (`set_targets` with `display_class: true`) while queued;
    /// meaningless for other purposes (their class IS their purpose).
    thumb_class: bool,
    /// The replay locator, when this selection is a decode-forward replay.
    replay: Option<(i64, i64)>,
    /// Native-RAM class (phase-2 permit): admission-gated by [`NATIVE_WALK_CAP`].
    native_class: bool,
    /// Where it's read from.
    place: Place,
    /// Its file is only in the cloud, as a thread has found out. It's worth downloading only close by ([`DecodePool::set_near`]).
    away: bool,
}

/// A job that a thread is busy with.
struct Running {
    /// The job's own flag, which also says which one it is.
    cancel: Arc<AtomicBool>,
    place: Place,
    /// Class-at-admission (Codex #114 r3): the slots this job took are what it
    /// counts for, even if a promotion lands while it runs.
    thumb: bool,
    native: bool,
    /// Since when nobody has wanted it.
    unwanted: Option<Instant>,
    /// It has read all it needs, and keeps the processor busy.
    has_read: Arc<AtomicBool>,
}

impl Running {
    /// Whether a job at `place` has to reckon with this one. It's in the way of whatever is on the same drive for as long
    /// as it takes, and of the others until it's stuck.
    fn counts_for(&self, place: &Place, now: Instant) -> bool {
        self.place == *place || !self.is_stuck(now)
    }

    fn is_stuck(&self, now: Instant) -> bool {
        let long = |since| now.saturating_duration_since(since) >= LET_GO;
        self.unwanted.is_some_and(long) && !self.has_read.load(Ordering::Relaxed)
    }
}

thread_local! {
    /// Of the job that this thread is busy with.
    static HAS_READ: std::cell::RefCell<Arc<AtomicBool>> = Default::default();
}

/// Whoever decodes a file has read it, and won't ask its drive for anything else ([`reads_again`]). An error if nobody wants the picture any
/// more: a slow read is often over long after they've gone on, and then there's nothing to decode.
pub(crate) fn has_read(cancel: &AtomicBool) -> Result<(), DecodeError> {
    read_is_over();
    match cancel.load(Ordering::Acquire) {
        true => Err(DecodeError::Corrupt("decode cancelled".into())),
        false => Ok(()),
    }
}

/// A tracked (queued or in-flight) job's dedup entry: the cancel flag plus the job's
/// **content generation** (#119 — every purpose, not just selections), so `set_targets`
/// can cancel a stale-deck job whose replacement wants the same identity (in-flight jobs
/// aren't visible in `queue`). This is what closes the cross-deck dedup hole (#109.3).
struct TrackedEntry {
    flag: Arc<AtomicBool>,
    content_gen: u64,
}

struct Inner {
    queue: Vec<Job>,
    /// (item, purpose, rep_kind) -> entry, for every queued OR in-flight job
    /// (the dedup set). Purpose-keyed so consumers can't cancel each other (task #83);
    /// rep_kind-keyed so a Fit and an Original want for the same item coexist (#106.7).
    tracked: HashMap<(usize, Purpose, blaze_core::RepKind), TrackedEntry>,
    /// Finished, and the main thread hasn't received the result yet ([`DecodePool::received`]).
    /// Still as good as under way: ordering these again would do the work twice. Selections stay
    /// `tracked` until they're sent instead.
    landed: HashSet<DecodeKey>,
    /// Decoded-but-not-yet-drained bytes (the backpressure counter).
    inflight_bytes: usize,
    /// What the threads are busy with, stuck ones included. The thumbs' occupancy guard and
    /// the phase-2 RAM permit are counted from this.
    running: Vec<Running>,
    /// How many threads there are, busy or not.
    threads: usize,
    /// Test-only: how many there have been.
    #[cfg(test)]
    started: usize,
    epoch: u64,
    /// The content generation of the last `set_targets` (#119): moving it cancels
    /// EVERYTHING (both validity domains die with the deck).
    content_gen: u64,
    /// The items whose files may be downloaded. `None`: all of them.
    near: Option<Vec<usize>>,
    /// Small pictures are never worth a download here ([`DecodePool::set_near`]).
    spares_the_cloud: bool,
    shutdown: bool,
    /// TEST ONLY: cumulative log of every enqueued job identity, so scheduler tests
    /// can assert a want was (or was NOT) emitted regardless of how fast a worker
    /// completes and untracks it (#122).
    #[cfg(test)]
    enqueue_log: Vec<(usize, Purpose, blaze_core::RepKind)>,
}

impl Inner {
    /// Note since when nobody has wanted those whose flag has been set.
    fn mark_unwanted(&mut self) {
        let mut now = None;
        for r in &mut self.running {
            if r.unwanted.is_none() && r.cancel.load(Ordering::Acquire) {
                r.unwanted = Some(*now.get_or_insert_with(Instant::now));
            }
        }
    }

    /// How many threads are with jobs that nobody wants.
    fn unwanted(&self) -> usize {
        self.running.iter().filter(|r| r.unwanted.is_some()).count()
    }

    /// Whether nobody is close enough to an item to have its file downloaded.
    fn is_far(&self, item: usize) -> bool {
        self.near.as_ref().is_some_and(|near| !near.contains(&item))
    }

    /// Whether a job stays in the queue for now, because its file would have to be downloaded.
    fn leaves(&self, job: &Job) -> bool {
        job.away && (self.is_far(job.key.item) || job.thumb_class && self.spares_the_cloud)
    }

    /// When the next one of those is taken for stuck.
    fn next_let_go(&self, now: Instant) -> Option<Duration> {
        let left = |r: &Running| (r.unwanted? + LET_GO).checked_duration_since(now);
        let soonest = self.running.iter().filter_map(left).min();
        soonest.map(|d| d + Duration::from_millis(1))
    }
}

struct Shared {
    inner: Mutex<Inner>,
    cv: Condvar,
    /// How many jobs run at once. There are as many threads, and more only while some are stuck.
    workers: usize,
    decode: Arc<DecodeFn>,
    /// The poster-selection walk (task #114) — runs the ONE scored walk for a
    /// movie and returns the typed choice + artifacts. Injected like `decode`;
    /// the default (plain [`DecodePool::new`]) refuses, for callers/tests that
    /// never schedule selections.
    select: Arc<SelectFn>,
    results_tx: Sender<Outcome>,
    byte_budget: usize,
    /// Max concurrent thumb-purpose decodes: `max(1, workers - 2)`, so display
    /// jobs always find a free worker (the anti-inversion guard, task #83).
    thumb_cap: usize,
    /// Sent-but-not-yet-dropped outcomes (#119, Codex r2 h1) — see [`BudgetGuard::new`].
    /// Read lock-free by [`DecodePool::has_work`].
    outstanding: AtomicUsize,
}

/// The injected poster-selection step (task #114): run the scored walk for
/// `item`, cutting artifacts for `fit` (the display fit, or the thumb fit for a
/// thumb-only selection). Long-running — MUST check the cancel flag between
/// samples, like the poster walk it wraps.
pub type SelectFn = dyn Fn(
        &dyn ItemSource,
        usize,
        Option<FitBox>,
        bool,               // display_class: whether the native winner is wanted
        Option<(i64, i64)>, // replay locator: decode-forward instead of walking
        &AtomicBool,
    ) -> Result<blaze_decode::PosterSelection, DecodeError>
    + Send
    + Sync;

/// A capped worker count: leave a core for the event loop, but never spin up the
/// dozens a 16–32 core box would otherwise (each worker holds a full decode +
/// resize buffer). 2–8 is the measured sweet spot.
pub fn recommended_workers() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1))
        .unwrap_or(4)
        .clamp(2, 8)
}

pub struct DecodePool {
    password_gen: u64,
    shared: Arc<Shared>,
}

impl DecodePool {
    /// Spawn `workers` threads decoding via `decode`. `byte_budget` caps decoded-
    /// but-undrained bytes. Returns the pool and the outcome receiver.
    pub fn new(
        workers: usize,
        byte_budget: usize,
        decode: Arc<DecodeFn>,
    ) -> (Self, Receiver<Outcome>) {
        Self::new_with_select(
            workers,
            byte_budget,
            decode,
            Arc::new(|_: &dyn ItemSource, _, _, _, _, _: &AtomicBool| {
                Err(DecodeError::Corrupt("no selection fn installed".into()))
            }),
        )
    }

    /// [`new`](Self::new) plus the poster-selection walk (task #114). The app
    /// composes both; plain `new` keeps every selection-free caller/test intact.
    pub fn new_with_select(
        workers: usize,
        byte_budget: usize,
        decode: Arc<DecodeFn>,
        select: Arc<SelectFn>,
    ) -> (Self, Receiver<Outcome>) {
        // Display jobs always find a free worker.
        let thumbs = workers.saturating_sub(2).max(1);
        Self::start(workers, thumbs, byte_budget, decode, select)
    }

    /// Another pool that decodes as this one does, but only tiles, ready to be stored: plain sRGB, no larger than asked
    /// for. For a view with files of its own (Browse, task #260), so that neither has to know what the other wants.
    pub(crate) fn for_tiles(
        &self,
        workers: usize,
        byte_budget: usize,
    ) -> (Self, Receiver<Outcome>) {
        let decode = self.shared.decode.clone();
        let tile = move |source: &dyn ItemSource,
                         item: usize,
                         fit: Option<FitBox>,
                         preview: bool,
                         purpose: Purpose,
                         cancel: &AtomicBool| {
            // A tile isn't worth downloading a file for: one that's only in the cloud has its icon (OneDrive's folder
            // backup makes Pictures such a folder). Opening it on purpose still brings it.
            if source
                .path(item)
                .is_some_and(crate::browse_counts::only_in_the_cloud)
            {
                return Err(DecodeError::NothingToShow(ONLY_IN_THE_CLOUD.into()));
            }
            // Where a film's preview is only a flat placeholder, Browse asks for its picture right away. The viewer gets that by its own way, which Browse
            // has no part in, and films were black boxes in its grid (Armin, Windows, 2026-12-31).
            let film = crate::browse_tiles::is_film(source, item);
            let preview = preview && !(film && crate::engine::poster_select_supported());
            let img = decode(source, item, fit, preview, purpose, cancel)?;
            // Without one, its icon says more than a black box.
            if film && crate::engine::is_flat_placeholder(&img) {
                return Err(DecodeError::NothingToShow("no picture in there".into()));
            }
            let edge = fit.map_or(crate::thumbs::THUMB_EDGE, |f| f.max_width);
            let tile = blaze_decode::derive_thumbnail(img, edge);
            tile.ok_or_else(|| DecodeError::Corrupt("no tile for this kind of picture".into()))
        };
        let select = self.shared.select.clone();
        Self::start(workers, workers, byte_budget, Arc::new(tile), select)
    }

    fn start(
        workers: usize,
        thumb_cap: usize,
        byte_budget: usize,
        decode: Arc<DecodeFn>,
        select: Arc<SelectFn>,
    ) -> (Self, Receiver<Outcome>) {
        let workers = workers.max(1);
        let (results_tx, results_rx) = channel();
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                queue: Vec::new(),
                tracked: HashMap::new(),
                landed: HashSet::new(),
                inflight_bytes: 0,
                running: Vec::new(),
                threads: workers,
                #[cfg(test)]
                started: 0,
                epoch: 0,
                content_gen: 0,
                near: None,
                spares_the_cloud: false,
                shutdown: false,
                #[cfg(test)]
                enqueue_log: Vec::new(),
            }),
            cv: Condvar::new(),
            workers,
            decode,
            select,
            results_tx,
            byte_budget: byte_budget.max(1),
            thumb_cap: thumb_cap.max(1),
            outstanding: AtomicUsize::new(0),
        });
        for _ in 0..workers {
            start_thread(&shared);
        }
        (
            Self {
                shared,
                password_gen: 0,
            },
            results_rx,
        )
    }

    /// How many threads there are now.
    #[cfg(test)]
    fn threads(&self) -> usize {
        self.shared.inner.lock().unwrap().threads
    }

    /// Replace the want-set with `prioritized` (highest priority first), at
    /// `epoch`/`content_gen`. Cancels jobs no longer wanted, re-prioritizes queued
    /// ones, and enqueues newly-wanted items. Staleness is per-[`Validity`] domain
    /// (#119): a content-generation change cancels **everything**; a geometry-epoch
    /// change cancels only `Validity::Geometry` jobs — an in-flight Original, thumb
    /// fill, or poster walk survives a resize/fullscreen toggle (the toggle storm).
    /// Identity is `(item, purpose, rep_kind)`: a thumb want and a display want for
    /// the same item coexist, and dropping one never cancels the other.
    /// Files that are only in the cloud (OneDrive, iCloud Drive) are downloaded by being read. Whoever looked at one photo had sixty of them
    /// downloaded (task #376). So those that are far from it wait here until somebody comes close, or holds a key and all of them come by: `None`.
    /// A small picture isn't worth a download at all, however close: the thumbnail strip brought its neighbours down that way (task #451). It ends with
    /// [`ONLY_IN_THE_CLOUD`], and comes once somebody has looked at the photo.
    /// It counts from the next [`set_targets`](Self::set_targets) on.
    pub(crate) fn set_near(&self, near: Option<Vec<usize>>) {
        let mut inner = self.shared.inner.lock().unwrap();
        (inner.near, inner.spares_the_cloud) = (near, true);
    }

    /// How many tiles have been ordered, and nobody has received them yet.
    pub(crate) fn tiles_under_way(&self) -> usize {
        let inner = self.shared.inner.lock().unwrap();
        let ordered = inner.tracked.keys().filter(|k| k.1 == Purpose::Thumb);
        let landed = inner.landed.iter().filter(|k| k.purpose == Purpose::Thumb);
        ordered.count() + landed.count()
    }

    /// TEST ONLY: what was said last.
    #[cfg(test)]
    pub(crate) fn near(&self) -> Option<Vec<usize>> {
        self.shared.inner.lock().unwrap().near.clone()
    }

    pub fn set_targets(
        &self,
        epoch: u64,
        content_gen: u64,
        source: &Arc<dyn ItemSource>,
        prioritized: &[Want],
    ) {
        let mut inner = self.shared.inner.lock().unwrap();

        if content_gen != inner.content_gen {
            // Deck changed: index N names different pixels — every job in every
            // validity domain is for the old deck. Kill it all.
            for entry in inner.tracked.values() {
                entry.flag.store(true, Ordering::Release);
            }
            inner.queue.clear();
            inner.tracked.clear();
            inner.content_gen = content_gen;
            inner.epoch = epoch;
        } else if epoch != inner.epoch {
            // Geometry changed: only `Validity::Geometry` work (decode-to-fit) is
            // for the old size. Content-domain jobs — Originals, thumbs, poster
            // selections — are viewport-independent and MUST survive: killing the
            // parked Original here was the #119 fullscreen-toggle storm (every F
            // press restarted a multi-hundred-ms native decode from zero). A
            // selection's Fit ARTIFACT carries its own staleness tag
            // (`fit_tag_epoch`) instead.
            for (key, entry) in inner.tracked.iter() {
                if validity(key.1, key.2) == Validity::Geometry {
                    entry.flag.store(true, Ordering::Release);
                }
            }
            inner
                .queue
                .retain(|j| validity(j.key.purpose, j.key.rep_kind) == Validity::Content);
            inner
                .tracked
                .retain(|key, _| validity(key.1, key.2) == Validity::Content);
            inner.epoch = epoch;
        }

        // Want lookup: priority + the want itself, LAST duplicate wins (the
        // preview/full pair for one item shares an identity; parity with the old
        // collect() behavior).
        let mut wanted: HashMap<(usize, Purpose, blaze_core::RepKind), (u32, &Want)> =
            HashMap::with_capacity(prioritized.len());
        for (i, w) in prioritized.iter().enumerate() {
            wanted.insert(want_key(w), (i as u32, w));
        }
        // A tracked job is still good only if it's wanted AND from the current deck
        // (#109.3: a stale-deck in-flight job must be cancelled and replaced, never
        // deduped against — uniformly, not just for selections).
        let gen_ok = |key: &(usize, Purpose, blaze_core::RepKind), gen: u64| {
            wanted.contains_key(key) && gen == content_gen
        };

        // Cancel anything no longer wanted (or from a stale deck); drop those
        // still queued.
        for (key, entry) in inner.tracked.iter() {
            if !gen_ok(key, entry.content_gen) {
                entry.flag.store(true, Ordering::Release);
            }
        }
        inner.queue.retain(|j| {
            gen_ok(
                &(j.key.item, j.key.purpose, j.key.rep_kind),
                j.key.content_gen,
            )
        });
        let live: std::collections::HashSet<(usize, Purpose, blaze_core::RepKind)> = inner
            .queue
            .iter()
            .map(|j| (j.key.item, j.key.purpose, j.key.rep_kind))
            .collect();
        inner.tracked.retain(|key, entry| {
            gen_ok(key, entry.content_gen)
                && (live.contains(key) || !entry.flag.load(Ordering::Acquire))
        });

        // Re-prioritize jobs still queued. A queued selection also refreshes its
        // Fit-artifact target + geometry tag, and its scheduling class in place —
        // PROMOTION (Codex #114 r3): flipping thumb_class -> display is what
        // unparks it from the thumb cap (the trailing notify_all wakes workers);
        // an already-RUNNING selection is deliberately untouched (it keeps the
        // slot it was admitted with — `took_thumb_slot`).
        for job in inner.queue.iter_mut() {
            if let Some(&(prio, w)) = wanted.get(&(job.key.item, job.key.purpose, job.key.rep_kind))
            {
                job.prio = prio;
                if job.key.purpose == Purpose::PosterSelect {
                    job.fit = w.fit;
                    job.fit_tag_epoch = epoch;
                    job.thumb_class = !w.display_class;
                    // A hint is only ever GAINED by re-emission: a later pass
                    // that lost sight of the choice (the ledger reopened) must
                    // not strip a queued replay back into a full walk.
                    if w.replay.is_some() {
                        job.replay = w.replay;
                    }
                    job.native_class = w.native_class || job.replay.is_some();
                }
            }
        }

        // Enqueue newly-wanted items (dedup against queued + in-flight, same-deck
        // only — a surviving stale-deck entry never blocks its replacement).
        let mut last: Option<(Option<&std::path::Path>, Place)> = None;
        for w in prioritized {
            let key = want_key(w);
            if inner
                .tracked
                .get(&key)
                .is_some_and(|e| e.content_gen == content_gen)
            {
                continue;
            }
            let landed = |k: &DecodeKey| {
                (k.item, k.purpose, k.rep_kind) == key
                    && k.content_gen == content_gen
                    && (k.epoch == epoch || validity(k.purpose, k.rep_kind) == Validity::Content)
            };
            if inner.landed.iter().any(landed) {
                continue;
            }
            let flag = Arc::new(AtomicBool::new(false));
            inner.tracked.insert(
                key,
                TrackedEntry {
                    flag: flag.clone(),
                    content_gen,
                },
            );
            #[cfg(test)]
            inner.enqueue_log.push(key);
            let prio = wanted[&key].0;
            // Neighbours are mostly in the same folder.
            let folder = source.path(w.item).and_then(|p| p.parent());
            let place = match &last {
                Some((of, place)) if folder.is_some() && *of == folder => place.clone(),
                _ => Place::of_item(source, w.item),
            };
            last = Some((folder, place.clone()));
            inner.queue.push(Job {
                place,
                away: false,
                password_gen: self.password_gen,
                key: DecodeKey {
                    item: w.item,
                    epoch,
                    content_gen,
                    purpose: w.purpose,
                    rep_kind: key.2,
                },
                source: source.clone(),
                fit: w.fit,
                preview: w.preview,
                prio,
                cancel: flag,
                fit_tag_epoch: epoch,
                thumb_class: w.purpose == Purpose::PosterSelect && !w.display_class,
                replay: w.replay,
                native_class: w.purpose == Purpose::PosterSelect && w.native_class,
            });
        }

        inner.mark_unwanted();
        drop(inner);
        self.shared.cv.notify_all();
    }

    /// A successful unlock also invalidates misses already sent to the
    /// receiver. Don't cancel unrelated images or evict good PDF renders.
    pub(crate) fn retry_documents(&mut self, source: &dyn ItemSource) {
        self.password_gen = self.password_gen.wrapping_add(1);
        self.cancel_where(|item| crate::pdf::is_document(source, item));
    }

    pub(crate) fn obsolete_document_failure(&self, source: &dyn ItemSource, o: &Outcome) -> bool {
        o.password_gen != self.password_gen
            && matches!(o.result, Err(DecodeError::NothingToShow(_)))
            && crate::pdf::is_document(source, o.key.item)
    }

    /// Stop every queued and in-flight job whose item matches `pred`, so the next
    /// [`set_targets`](Self::set_targets) starts them afresh instead of deduping against work
    /// that is now wrong. For pixels that changed without the deck changing (a new 3D model
    /// colour): the deck generation still matches, so `set_targets` alone would keep them. A
    /// stopped job's result is discarded unless it was already on its way; those carry an old
    /// [`Outcome::look_gen`] for the caller to drop.
    pub fn cancel_where(&self, pred: impl Fn(usize) -> bool) {
        let mut inner = self.shared.inner.lock().unwrap();
        inner.queue.retain(|j| !pred(j.key.item));
        inner.tracked.retain(|&(item, _, _), entry| {
            let stop = pred(item);
            if stop {
                entry.flag.store(true, Ordering::Release);
            }
            !stop
        });
        inner.landed.retain(|k| !pred(k.item));
        inner.mark_unwanted();
        drop(inner);
        self.shared.cv.notify_all(); // one that waits has to know when they're taken for stuck
    }

    /// Start more threads if all of them are busy, some of those are stuck, and there's a job on another drive. The host
    /// calls this on every tick, and [`has_work`](Self::has_work) has it tick for as long as a job waits. When the system
    /// has no thread to give, that's the next try, too.
    ///
    /// It never waits for the lock. Right after a key press all threads wake up and want it as well, which kept the next
    /// frame waiting for 4 to 10 ms. Threads that do want it aren't stuck.
    pub fn look_after(&self) {
        let shared = &self.shared;
        let Ok(mut inner) = shared.inner.try_lock() else {
            return;
        };
        let now = Instant::now();
        let stuck = inner.running.iter().filter(|r| r.is_stuck(now)).count();
        let most = shared.workers + stuck.min(2 * shared.workers);
        let busy = inner.threads == inner.running.len();
        let waits = !inner.queue.is_empty() && inner.inflight_bytes < shared.byte_budget;
        if !busy || !waits || inner.threads >= most || best(&inner, shared, now).is_none() {
            return;
        }
        let more = inner.queue.len().min(most - inner.threads);
        inner.threads += more;
        drop(inner);
        (0..more).for_each(|_| start_thread(shared));
    }

    /// The main thread has this result now. From here on it knows itself what it still needs.
    pub fn received(&self, o: &Outcome) {
        self.shared.inner.lock().unwrap().landed.remove(&o.key);
    }

    /// Whether the pool holds ANY live work the host pump must stay awake for:
    /// queued jobs, in-flight jobs, or sent-but-undrained outcomes (#119, Codex r2
    /// h1 — ordinary jobs untrack BEFORE the send, so `outstanding` is the only
    /// witness of a result sitting in the channel). Cheap: one lock-free load on
    /// the common busy path, one uncontended lock when idle.
    pub fn has_work(&self) -> bool {
        if self.shared.outstanding.load(Ordering::Acquire) > 0 {
            return true;
        }
        let inner = self.shared.inner.lock().unwrap();
        // Outstanding once more: a job goes from tracked to outstanding under this lock, and may
        // have done so since the look above, while we waited for it.
        // Nobody waits for what's left in the cloud.
        let left = inner.queue.iter().filter(|j| inner.leaves(j)).count();
        inner.queue.len() > left
            || inner.tracked.len() > left
            || self.shared.outstanding.load(Ordering::Acquire) > 0
    }

    /// TEST ONLY: everything that was ordered is finished, whether or not somebody has taken it.
    #[cfg(test)]
    pub(crate) fn idle(&self) -> bool {
        let inner = self.shared.inner.lock().unwrap();
        inner.queue.is_empty() && inner.tracked.is_empty() && inner.running.is_empty()
    }

    /// TEST ONLY: a clone of the results-channel sender, so core tests can place an
    /// outcome in the REAL channel (pinning receiver-ingestion ordering, Codex #119 r2)
    /// instead of hand-inserting into `pending_uploads`.
    #[cfg(test)]
    pub(crate) fn test_sender(&self) -> Sender<Outcome> {
        self.shared.results_tx.clone()
    }

    /// TEST ONLY: what it's doing, for a test that waited in vain.
    #[cfg(test)]
    pub(crate) fn doing(&self) -> String {
        let inner = self.shared.inner.lock().unwrap();
        let running = inner
            .running
            .iter()
            .map(|r| (r.cancel.load(Ordering::Relaxed), r.unwanted.is_some()));
        format!(
            "threads {}, running (called off, unwanted) {:?}, waiting {}, tracked {}, landed {}, bytes {}, undrained {}",
            inner.threads,
            running.collect::<Vec<_>>(),
            inner.queue.len(),
            inner.tracked.len(),
            inner.landed.len(),
            inner.inflight_bytes,
            self.shared.outstanding.load(Ordering::Acquire),
        )
    }

    /// TEST ONLY: every job identity ever enqueued (#122) — the race-free way to assert
    /// a want was or wasn't emitted (tracked/queued empty out as workers finish).
    #[cfg(test)]
    pub(crate) fn enqueued(&self) -> Vec<(usize, Purpose, blaze_core::RepKind)> {
        self.shared.inner.lock().unwrap().enqueue_log.clone()
    }
}

impl Drop for DecodePool {
    fn drop(&mut self) {
        let mut inner = self.shared.inner.lock().unwrap();
        inner.shutdown = true;
        for r in &inner.running {
            r.cancel.store(true, Ordering::Release);
        }
        self.shared.cv.notify_all();
        // What a decoder has begun is finished: the libraries it uses are about to be torn down.
        let busy = |inner: &mut Inner| inner.threads > 0;
        drop(self.shared.cv.wait_timeout_while(inner, LAST_WAIT, busy));
    }
}

/// One of the threads that `inner.threads` counts, for as long as this lives.
struct Counted {
    shared: Arc<Shared>,
    /// It isn't counted any more.
    gone: bool,
}

impl Counted {
    /// It ends now. Counted with the same look that found it to be one too many, or two of them could both go for the
    /// same reason.
    fn goes(&mut self, inner: &mut Inner) {
        self.gone = true;
        inner.threads -= 1;
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        let shared = Arc::clone(&self.shared);
        if !self.gone {
            if let Ok(mut inner) = shared.inner.lock() {
                self.goes(&mut inner);
            }
        }
        shared.cv.notify_all();
    }
}

/// The same, for somebody who goes on in any case.
pub(crate) fn read_is_over() {
    HAS_READ.with_borrow(|has| has.store(true, Ordering::Relaxed));
}

/// It asks a drive for something after all.
pub(crate) fn reads_again() {
    HAS_READ.with_borrow(|has| has.store(false, Ordering::Relaxed));
}

/// `inner.threads` counts it already.
fn start_thread(shared: &Arc<Shared>) {
    let counted = Counted {
        shared: shared.clone(),
        gone: false,
    };
    #[cfg(test)]
    {
        shared.inner.lock().unwrap().started += 1;
    }
    let thread = std::thread::Builder::new().name("decode".into());
    // Without a thread to give, the system drops this, and it isn't counted any more.
    let _ = thread.spawn(move || worker_loop(counted));
}

fn worker_loop(mut counted: Counted) {
    let shared = Arc::clone(&counted.shared);
    let shared = &shared;
    let its_file = Arc::new(AtomicBool::new(false));
    HAS_READ.set(its_file.clone());
    crate::readers::look_for_shares(); // before anybody asks where something is
    loop {
        its_file.store(false, Ordering::Relaxed);
        // Wait for a runnable job: one exists, we're under the byte budget, and —
        // for thumb jobs — under the thumb occupancy cap.
        let (mut job, far) = {
            let mut inner = shared.inner.lock().unwrap();
            loop {
                // One too many: those that were stuck are back.
                let extra = inner.threads > shared.workers + inner.unwanted();
                if inner.shutdown || extra {
                    return counted.goes(&mut inner);
                }
                let now = Instant::now();
                if inner.inflight_bytes < shared.byte_budget {
                    if let Some(job) = pop_best(&mut inner, shared, now) {
                        inner.running.push(Running {
                            cancel: job.cancel.clone(),
                            place: job.place.clone(),
                            thumb: takes_thumb_slot(&job),
                            native: job.native_class,
                            unwanted: None,
                            has_read: its_file.clone(),
                        });
                        let small = takes_thumb_slot(&job) && inner.spares_the_cloud;
                        let far = small || inner.is_far(job.key.item);
                        break (job, far);
                    }
                }
                // What's waiting may have its turn when somebody is given up on.
                let soon = inner.next_let_go(now).filter(|_| !inner.queue.is_empty());
                inner = match soon {
                    Some(soon) => shared.cv.wait_timeout(inner, soon).unwrap().0,
                    None => shared.cv.wait(inner).unwrap(),
                };
            }
        };
        crate::readers::look_for_shares();

        // Cancelled before it ran: forget it and move on.
        if job.cancel.load(Ordering::Acquire) {
            let mut inner = shared.inner.lock().unwrap();
            untrack(&mut inner, &job);
            finished(&mut inner, &job);
            drop(inner);
            shared.cv.notify_all();
            continue;
        }

        // Back into the queue with it, if it would have to be downloaded. Only what's far ahead or behind is asked about.
        let file = far.then(|| job.source.path(job.key.item)).flatten();
        let away = file.is_some_and(crate::browse_counts::only_in_the_cloud);
        let tile = job.key.purpose == Purpose::Thumb;
        if away && !tile {
            let mut inner = shared.inner.lock().unwrap();
            finished(&mut inner, &job);
            match job.cancel.load(Ordering::Acquire) {
                true => untrack(&mut inner, &job),
                false => {
                    job.away = true;
                    inner.queue.push(job);
                }
            }
            drop(inner);
            shared.cv.notify_all();
            continue;
        }

        // Read before the decode, so a setting that moves during it reads as missed.
        let look_gen = blaze_decode::look_generation();
        // Dispatch by work kind: a poster selection runs the injected walk and
        // produces the typed payload; everything else is a plain image decode.
        let (result, selection, bytes) = if job.key.purpose == Purpose::PosterSelect {
            let sel = no_panic(|| {
                (shared.select)(
                    job.source.as_ref(),
                    job.key.item,
                    job.fit,
                    !job.thumb_class,
                    job.replay,
                    &job.cancel,
                )
            });
            let bytes = sel.as_ref().map(|s| s.pixel_bytes()).unwrap_or(0);
            // The placeholder no consumer may read (the drain matches
            // PosterSelect before touching `result` — pinned by test).
            let placeholder = Err(DecodeError::Corrupt("poster-selection payload".into()));
            (placeholder, Some(sel), bytes)
        } else {
            let decode = || {
                (shared.decode)(
                    job.source.as_ref(),
                    job.key.item,
                    job.fit,
                    job.preview,
                    job.key.purpose,
                    &job.cancel,
                )
            };
            let result = match away {
                true => Err(DecodeError::NothingToShow(ONLY_IN_THE_CLOUD.into())),
                false => no_panic(decode),
            };
            let bytes = result.as_ref().map_or(0, held_by);
            (result, None, bytes)
        };

        // Account for the result and stop tracking the item — unless it was
        // cancelled mid-decode, in which case discard the result entirely.
        // A SELECTION keeps its dedup entry until the outcome has been SENT
        // (phase-1 review finding 5): untracking before the send opens a window
        // where a prefetch pass sees no tracked job while the payload sits
        // undrained in the channel — and starts a second full walk.
        let is_selection = job.key.purpose == Purpose::PosterSelect;
        let budget = {
            let mut inner = shared.inner.lock().unwrap();
            finished(&mut inner, &job);
            if job.cancel.load(Ordering::Acquire) {
                untrack(&mut inner, &job);
                drop(inner);
                shared.cv.notify_all();
                continue;
            }
            // The guard (and with it `outstanding`) is created BEFORE the untrack
            // (#119 diff review, Codex bug 2): at every instant either `tracked` or
            // `outstanding` witnesses this result, so `has_work` can never read
            // all-empty while the outcome is between untrack and drain.
            let budget = BudgetGuard::new(shared.clone(), bytes);
            inner.inflight_bytes += bytes;
            if !is_selection {
                untrack(&mut inner, &job);
                inner.landed.insert(job.key);
            }
            budget
        };
        // A freed thumb/native slot may unblock a parked worker even while the
        // byte budget is unchanged.
        if takes_thumb_slot(&job) || job.native_class {
            shared.cv.notify_all();
        }

        let outcome = Outcome {
            key: job.key,
            result,
            selection,
            fit_tag_epoch: job.fit_tag_epoch,
            fit_tag: job.fit,
            preview: job.preview,
            look_gen,
            password_gen: job.password_gen,
            _budget: Some(budget),
        };
        if shared.results_tx.send(outcome).is_err() {
            return; // receiver gone; the guard frees the bytes as it drops
        }
        if is_selection {
            let mut inner = shared.inner.lock().unwrap();
            untrack(&mut inner, &job);
            drop(inner);
            shared.cv.notify_all();
        }
    }
}

/// What a decoded picture keeps in memory until somebody takes it: its pixels, and what its file says about it.
pub(crate) fn held_by(img: &DecodedImage) -> usize {
    let facts = img.facts.as_ref();
    let facts = facts.and_then(|f| f.downcast_ref::<crate::app_core::ItemDetails>());
    img.pixels.len() + facts.map_or(0, |f| f.bytes())
}

/// The decoders catch their own panics, but a job also reads from its archive, disc or video. A
/// panic there would end the worker and leave its item loading for ever.
fn no_panic<T>(job: impl FnOnce() -> Result<T, DecodeError>) -> Result<T, DecodeError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
        .unwrap_or_else(|_| Err(DecodeError::Corrupt("this file couldn't be read".into())))
}

/// Its thread is free, and so are the slots it took.
fn finished(inner: &mut Inner, job: &Job) {
    inner
        .running
        .retain(|r| !Arc::ptr_eq(&r.cancel, &job.cancel));
}

/// Whether a job occupies a thumb slot at admission: every Thumb-purpose job,
/// plus a poster selection with **thumb-only demand** (task #114 — far-away
/// movies must not occupy every worker; display-class selections schedule like
/// display work).
fn takes_thumb_slot(j: &Job) -> bool {
    j.key.purpose == Purpose::Thumb || (j.key.purpose == Purpose::PosterSelect && j.thumb_class)
}

/// Remove the dedup entry for the job's `(item, purpose)` only if it still maps
/// to *this* job's flag. A newer job for the same key (e.g. re-requested after
/// an epoch change while this one was cancelled mid-decode) must keep its own
/// entry so it can still be deduped and cancelled.
fn untrack(inner: &mut Inner, job: &Job) {
    let key = (job.key.item, job.key.purpose, job.key.rep_kind);
    if inner
        .tracked
        .get(&key)
        .is_some_and(|e| Arc::ptr_eq(&e.flag, &job.cancel))
    {
        inner.tracked.remove(&key);
    }
}

/// Which jobs at a place can run now.
#[derive(Clone, Copy)]
struct Room {
    any: bool,
    /// Thumb-slot jobs (thumb fills + thumb-only selections) have a cap of their own, so a
    /// display job behind a queue of thumbs still runs immediately.
    thumb: bool,
    /// The phase-2 RAM permit: native-class selections hold native-sized buffers the byte
    /// budget can't see until they return — cap them at the ADMISSION level so lighter work
    /// keeps flowing past them.
    native: bool,
}

impl Room {
    fn at(place: &Place, running: &[Running], shared: &Shared, now: Instant) -> Room {
        let (mut all, mut thumbs, mut natives, mut away, mut held) = (0, 0, 0, 0, 0);
        for r in running {
            away += usize::from(r.place != Place::Here);
            held += usize::from(r.native);
            if r.counts_for(place, now) {
                all += 1;
                thumbs += usize::from(r.thumb);
                natives += usize::from(r.native);
            }
        }
        // Whatever hangs elsewhere, the disk that's here gets its threads.
        let reachable = *place == Place::Here || away < 2 * shared.workers;
        Room {
            any: all < shared.workers && reachable,
            thumb: thumbs < shared.thumb_cap,
            // Stuck ones keep their buffers, so there's an end to it, wherever they are.
            native: natives < NATIVE_WALK_CAP && held < 2 * NATIVE_WALK_CAP,
        }
    }
}

/// Remove and return the highest-priority (lowest `prio`) *runnable* job.
fn pop_best(inner: &mut Inner, shared: &Shared, now: Instant) -> Option<Job> {
    let at = best(inner, shared, now)?;
    Some(inner.queue.swap_remove(at))
}

/// Where it is in the queue.
fn best(inner: &Inner, shared: &Shared, now: Instant) -> Option<usize> {
    let Inner { queue, running, .. } = inner;
    let mut last: Option<(&Place, Room)> = None; // nearly always the same for all of them
    let mut best: Option<(u32, usize)> = None;
    for (i, job) in queue.iter().enumerate() {
        if best.is_some_and(|(prio, _)| prio <= job.prio) || inner.leaves(job) {
            continue;
        }
        let room = match last {
            Some((place, room)) if *place == job.place => room,
            _ => Room::at(&job.place, running, shared, now),
        };
        last = Some((&job.place, room));
        let fits = room.any
            && (room.thumb || !takes_thumb_slot(job))
            && (room.native || !job.native_class);
        if fits {
            best = Some((job.prio, i));
        }
    }
    best.map(|(_, at)| at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_decode::PixelFormat;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    /// The fixed content generation for tests that never change decks.
    const CG: u64 = 1;

    /// A stand-in source for the pool tests, which exercise scheduling /
    /// cancellation / budget only — the decode fns key off the item index and
    /// never touch the source's bytes.
    struct FakeSource;
    impl ItemSource for FakeSource {
        fn len(&self) -> usize {
            usize::MAX
        }
        fn name(&self, _i: usize) -> &str {
            "fake"
        }
        fn bytes(&self, _i: usize) -> std::io::Result<Vec<u8>> {
            Ok(Vec::new())
        }
    }

    fn source() -> Arc<dyn ItemSource> {
        Arc::new(FakeSource)
    }

    fn image(item: usize, bytes: usize) -> DecodedImage {
        DecodedImage {
            width: 2,
            height: 2,
            orig_width: 2,
            orig_height: 2,
            codec: "test",
            format: PixelFormat::Rgba8,
            pixels: vec![item as u8; bytes],
            is_preview: false,
            color: blaze_decode::ColorTransform::srgb(),
            peak: 1.0,
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken: None,
            facts: None,
            song: None,
            karaoke: false,
        }
    }

    fn targets(items: &[usize]) -> Vec<Want> {
        items
            .iter()
            .map(|&i| Want::display(i, None, false))
            .collect()
    }

    fn thumb_box() -> FitBox {
        FitBox {
            max_width: 512,
            max_height: 512,
        }
    }

    fn drain_n(rx: &Receiver<Outcome>, n: usize) -> Vec<usize> {
        let mut got = Vec::new();
        for _ in 0..n {
            let o = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("outcome before timeout");
            got.push(o.key.item);
        }
        got
    }

    #[test]
    fn untrack_only_removes_matching_flag() {
        let mut inner = Inner {
            queue: Vec::new(),
            tracked: HashMap::new(),
            landed: HashSet::new(),
            inflight_bytes: 0,
            running: Vec::new(),
            threads: 0,
            started: 0,
            epoch: 0,
            content_gen: 0,
            near: None,
            spares_the_cloud: false,
            shutdown: false,
            enqueue_log: Vec::new(),
        };
        let old = Arc::new(AtomicBool::new(false));
        let new = Arc::new(AtomicBool::new(false));
        let job = |flag: &Arc<AtomicBool>| Job {
            password_gen: 0,
            key: DecodeKey {
                item: 5,
                epoch: 0,
                content_gen: 0,
                purpose: Purpose::Display,
                rep_kind: blaze_core::RepKind::Original,
            },
            source: source(),
            fit: None,
            preview: false,
            prio: 0,
            cancel: flag.clone(),
            fit_tag_epoch: 0,
            thumb_class: false,
            replay: None,
            native_class: false,
            place: Place::Here,
            away: false,
        };
        let k = (5, Purpose::Display, blaze_core::RepKind::Original);
        // A fresh job (re-requested after an epoch change) now owns item 5.
        inner.tracked.insert(
            k,
            TrackedEntry {
                flag: new.clone(),
                content_gen: 0,
            },
        );
        // The old, cancelled job finishing must NOT drop the new job's entry.
        untrack(&mut inner, &job(&old));
        assert!(inner.tracked.contains_key(&k));
        // The owning job removes its own entry.
        untrack(&mut inner, &job(&new));
        assert!(!inner.tracked.contains_key(&k));
    }

    #[test]
    fn delivers_all_wanted_items() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let (pool, rx) = DecodePool::new(3, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2, 3, 4]));
        let mut got = drain_n(&rx, 5);
        got.sort();
        assert_eq!(got, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn decodes_in_priority_order_with_one_worker() {
        let order = Arc::new(StdMutex::new(Vec::<usize>::new()));
        let rec = order.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            rec.lock().unwrap().push(item);
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2, 3]));
        drain_n(&rx, 4);
        assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3]);
    }

    /// Whoever looked at one photo in a cloud folder had sixty of them downloaded (measured by Ember on Windows, 2026-12-29). What's far ahead waits until
    /// somebody comes close or holds a key, and nobody waits for it meanwhile. Files that are here are read ahead as ever.
    #[test]
    fn whats_only_in_the_cloud_waits_until_somebody_comes_close() {
        let folder = std::path::Path::new("/made up").join(crate::browse_counts::TEST_CLOUD);
        let away = (0..6).map(|i| folder.join(format!("{i}.jpg")));
        let here = (6..9).map(|i| format!("/made up/{i}.jpg").into());
        let src: Arc<dyn ItemSource> =
            Arc::new(blaze_source::FsSource::new(away.chain(here).collect()));
        let read = Arc::new(StdMutex::new(Vec::<usize>::new()));
        let rec = read.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            rec.lock().unwrap().push(item);
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(3, 1 << 20, decode);
        let all = [2, 3, 4, 5, 6, 7, 8, 1, 0];
        let step = |near: Option<&[usize]>, more: &[usize]| {
            pool.set_near(near.map(<[usize]>::to_vec));
            pool.set_targets(1, CG, &src, &targets(&all));
            let mut got = drain_n(&rx, more.len());
            got.sort();
            assert_eq!(got, more);
            let end = Instant::now() + Duration::from_secs(5);
            while pool.has_work() {
                assert!(Instant::now() < end, "it waits for what stays in the cloud");
                assert!(rx.try_recv().is_err(), "one more was downloaded");
                std::thread::sleep(Duration::from_millis(1));
            }
            read.lock().unwrap().len()
        };
        assert_eq!(step(Some(&[2, 3, 1]), &[1, 2, 3, 6, 7, 8]), 6);
        // The same again asks for nothing twice, but for what has been taken and is wanted once more. So only the new ones are wanted now.
        pool.set_near(Some(vec![3, 4, 2]));
        pool.set_targets(1, CG, &src, &targets(&[4, 5, 0]));
        assert_eq!(drain_n(&rx, 1), [4]);
        // A key is held: all of them come by.
        pool.set_near(None);
        pool.set_targets(1, CG, &src, &targets(&[5, 0]));
        let mut got = drain_n(&rx, 2);
        got.sort();
        assert_eq!(got, [0, 5]);
        // One that nobody wants any more is forgotten.
        pool.set_near(Some(vec![1]));
        pool.set_targets(1, CG, &src, &targets(&[5]));
        std::thread::sleep(Duration::from_millis(20));
        pool.set_targets(1, CG, &src, &[]);
        assert!(pool.idle() || !pool.has_work());
        assert_eq!(read.lock().unwrap().len(), 9);
    }

    /// The thumbnail strip has the photos beside the one on screen in it, and its small pictures downloaded them (task #451). Now one that's only in the cloud
    /// says so, without being read, however close it is. The photo itself still comes, and then its file is here.
    #[test]
    fn a_small_picture_is_never_worth_a_download() {
        let folder = std::path::Path::new("/made up").join(crate::browse_counts::TEST_CLOUD);
        let files = vec![
            folder.join("0.jpg"),
            folder.join("1.jpg"),
            "/made up/2.jpg".into(),
        ];
        let src: Arc<dyn ItemSource> = Arc::new(blaze_source::FsSource::new(files));
        let read = Arc::new(StdMutex::new(Vec::<(usize, Purpose)>::new()));
        let rec = read.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            rec.lock().unwrap().push((item, purpose));
            Ok(image(item, 16))
        });
        for near in [Some(vec![0, 1, 2]), None] {
            let (pool, rx) = DecodePool::new(3, 1 << 20, decode.clone());
            pool.set_near(near);
            let small = |item| Want::thumb(item, crate::thumbs::thumb_fit());
            pool.set_targets(1, CG, &src, &[small(0), small(1), small(2)]);
            let mut got: Vec<_> = (0..3)
                .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
                .map(|o| (o.key.item, o.is_in_the_cloud()))
                .collect();
            got.sort();
            assert_eq!(got, [(0, true), (1, true), (2, false)]);
        }
        let others = |r: &&(usize, Purpose)| **r != (2, Purpose::Thumb);
        assert_eq!(read.lock().unwrap().iter().find(others), None);
        // The photo that somebody looks at is another matter.
        let (pool, rx) = DecodePool::new(3, 1 << 20, decode);
        pool.set_near(Some(vec![0]));
        pool.set_targets(1, CG, &src, &targets(&[0]));
        assert_eq!(drain_n(&rx, 1), [0]);
    }

    /// A new 3D model colour outdates the models' decodes but not the deck, so `set_targets`
    /// alone would keep the old-colour work. `cancel_where` stops exactly those jobs, queued and
    /// in flight, and the next `set_targets` starts them afresh.
    #[test]
    fn cancel_where_restarts_only_the_matching_jobs() {
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true)); // true => next decode gates
        let release_rx = StdMutex::new(release_rx);
        let calls = Arc::new(StdMutex::new(Vec::<usize>::new()));
        let rec = calls.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            rec.lock().unwrap().push(item);
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        let wants = targets(&[0, 1, 2, 3]);
        pool.set_targets(1, CG, &src, &wants);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // item 0 in flight
        let is_model = |item: usize| item.is_multiple_of(2);

        pool.cancel_where(is_model); // 0 in flight, 2 queued
        pool.set_targets(1, CG, &src, &wants); // the same wants: a fresh 0 and 2
        release_tx.send(()).unwrap();

        let mut got = drain_n(&rx, 4);
        got.sort();
        assert_eq!(
            got,
            vec![0, 1, 2, 3],
            "one outcome each: the stopped 0 never arrives"
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(
            *calls.lock().unwrap(),
            vec![0, 0, 1, 2, 3],
            "0 restarted, 2 waited its turn, the photos ran once"
        );
    }

    #[test]
    fn cancels_superseded_targets() {
        // The first decode blocks until released, so we can swap targets while an
        // item is in-flight and a batch is queued behind it.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true)); // true => next decode gates
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2, 3, 4]));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // item 0 in-flight
                                                                  // Swap to a disjoint set: 0 (in-flight) + 1..4 (queued) are all cancelled.
        pool.set_targets(1, CG, &src, &targets(&[10, 11]));
        release_tx.send(()).unwrap();

        let mut got = drain_n(&rx, 2);
        got.sort();
        assert_eq!(got, vec![10, 11], "only the live targets survive");
        // Nothing else should arrive.
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn does_not_decode_the_same_item_twice() {
        let count = Arc::new(StdMutex::new(0usize));
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true));
        let release_rx = StdMutex::new(release_rx);
        let c = count.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            *c.lock().unwrap() += 1;
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2]));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Re-request the same set while 0 is in-flight and 1,2 are queued.
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2]));
        release_tx.send(()).unwrap();
        drain_n(&rx, 3);
        assert_eq!(*count.lock().unwrap(), 3, "each item decoded exactly once");
    }

    /// A plan can be made between a decode finishing and its result being picked up. Longer than it
    /// sounds: with every core decoding, the main thread may have to wait its turn.
    #[test]
    fn a_finished_decode_counts_as_under_way_until_its_received() {
        let count = Arc::new(StdMutex::new(Vec::new()));
        let c = count.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, fit, _, purpose, _| {
            c.lock().unwrap().push((item, fit.is_some(), purpose));
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        let fit = crate::thumbs::thumb_fit();
        let wants = [Want::display(0, Some(fit), false), Want::thumb(1, fit)];
        let all_done = |n: usize| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while count.lock().unwrap().len() < n
                || !pool.shared.inner.lock().unwrap().tracked.is_empty()
            {
                assert!(std::time::Instant::now() < end);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        pool.set_targets(1, CG, &src, &wants);
        all_done(2);
        pool.set_targets(1, CG, &src, &wants);
        assert_eq!(
            pool.enqueued().len(),
            2,
            "both are done, and nobody has looked yet"
        );
        // Another window size: the fitted picture is for the old one, the tile is as good as ever.
        pool.set_targets(2, CG, &src, &wants);
        assert_eq!(pool.enqueued().len(), 3);
        all_done(3);
        // What has been received may be wanted again: it could have been refused, or evicted.
        for _ in 0..3 {
            pool.received(&rx.recv_timeout(Duration::from_secs(5)).unwrap());
        }
        pool.set_targets(2, CG, &src, &wants);
        assert_eq!(pool.enqueued().len(), 5);
        all_done(5);
        // Another deck's photo 1 is another photo, and a new colour makes a new picture.
        pool.set_targets(2, CG + 1, &src, &wants);
        assert_eq!(pool.enqueued().len(), 7);
        all_done(7);
        pool.cancel_where(|item| item == 1);
        pool.set_targets(2, CG + 1, &src, &wants);
        assert_eq!(pool.enqueued().len(), 8);
    }

    #[test]
    fn stale_epoch_is_carried_on_the_outcome() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let (pool, rx) = DecodePool::new(2, 1 << 20, decode);
        let src = source();
        pool.set_targets(7, CG, &src, &targets(&[0]));
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.epoch, 7);
        assert_eq!(o.key.content_gen, CG, "the deck identity rides the outcome");
    }

    fn selection_output(item: usize) -> blaze_decode::PosterSelection {
        blaze_decode::PosterSelection {
            choice: blaze_decode::PosterChoice {
                origin_hns: 0,
                relative_hns: item as i64 * 10_000_000,
                native_w: 1920,
                native_h: 1080,
                content_hdr: false,
            },
            fit_img: Some(image(item, 32)),
            thumb_img: Some(image(item, 8)),
            native: None,
        }
    }

    #[test]
    fn a_selection_outcome_carries_the_typed_payload_and_tags() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(|_s, item, _, _, _, _| Ok(selection_output(item)));
        let (pool, rx) = DecodePool::new_with_select(2, 1 << 20, decode, select);
        let src = source();
        pool.set_targets(7, 42, &src, &[Want::poster_select(3, None, true)]);
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.purpose, Purpose::PosterSelect);
        assert_eq!(
            o.key.content_gen, 42,
            "a selection's key carries the content generation (real field since #119)"
        );
        assert_eq!(o.key.epoch, 7, "and the enqueue-time geometry epoch");
        assert_eq!(
            o.fit_tag_epoch, 7,
            "the Fit artifact is tagged with the geometry epoch"
        );
        let sel = o
            .selection
            .as_ref()
            .expect("typed payload present")
            .as_ref()
            .expect("selection ok");
        assert_eq!(sel.choice.native_w, 1920);
        assert_eq!(sel.pixel_bytes(), 32 + 8, "summed artifact bytes");
        assert!(
            o.result.is_err(),
            "the image slot is a placeholder no consumer may read"
        );
    }

    #[test]
    fn a_selection_survives_a_geometry_epoch_change() {
        // The walk blocks in-flight; a geometry epoch change (resize) cancels
        // ordinary jobs but the selection completes and delivers its payload.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(move |_s, item, _, _, _, _| {
            started_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Ok(selection_output(item))
        });
        let (pool, rx) = DecodePool::new_with_select(1, 1 << 20, decode, select);
        let src = source();
        pool.set_targets(
            1,
            CG,
            &src,
            &[
                Want::poster_select(5, None, true),
                Want::display(9, Some(thumb_box()), false),
            ],
        );
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // walk in flight
                                                                  // Resize: new epoch, selection re-emitted (level-triggered), item 9 gone
                                                                  // (a decode-to-fit job — Geometry validity — AND no longer wanted).
        pool.set_targets(2, CG, &src, &[Want::poster_select(5, None, true)]);
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.purpose, Purpose::PosterSelect, "the walk survived");
        assert!(o.selection.is_some());
        // No duplicate selection, and item 9's job died with its epoch.
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_selection_not_re_emitted_is_cancelled() {
        // Level-triggered contract: a set_targets WITHOUT the selection cancels
        // it, and the finished walk's payload is discarded.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(move |_s, item, _, _, _, _| {
            started_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Ok(selection_output(item))
        });
        let (pool, rx) = DecodePool::new_with_select(1, 1 << 20, decode, select);
        let src = source();
        pool.set_targets(1, CG, &src, &[Want::poster_select(5, None, true)]);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        pool.set_targets(1, CG, &src, &targets(&[9])); // selection absent -> cancelled
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.item, 9, "only the live display job delivers");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_new_content_generation_replaces_a_tracked_selection() {
        // A deck swap re-emits the selection at a new content generation: the
        // old walk is cancelled (payload discarded), the new one runs fresh.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true)); // only the first walk blocks
        let release_rx = StdMutex::new(release_rx);
        let count = Arc::new(StdMutex::new(0usize));
        let c = count.clone();
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(move |_s, item, _, _, _, _| {
            *c.lock().unwrap() += 1;
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(selection_output(item))
        });
        let (pool, rx) = DecodePool::new_with_select(1, 1 << 20, decode, select);
        let src = source();
        pool.set_targets(1, 1, &src, &[Want::poster_select(5, None, true)]);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // gen-1 walk in flight
        pool.set_targets(1, 2, &src, &[Want::poster_select(5, None, true)]); // new deck
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            o.key.content_gen, 2,
            "only the new generation's payload delivers"
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(
            *count.lock().unwrap(),
            2,
            "both walks ran; the stale one was discarded"
        );
    }

    #[test]
    fn a_thumb_only_selection_waits_behind_the_thumb_cap_until_promoted() {
        // workers=3 => thumb_cap=1. A blocking thumb decode fills the cap; a
        // thumb-only selection stays parked; PROMOTION (display demand joins,
        // same identity) unparks it while the thumb still blocks.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            if purpose == Purpose::Thumb && item == 0 {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let select: Arc<SelectFn> = Arc::new(|_s, item, _, _, _, _| Ok(selection_output(item)));
        let (pool, rx) = DecodePool::new_with_select(3, 1 << 20, decode, select);
        let src = source();
        let thumb = Want::thumb(0, thumb_box());
        pool.set_targets(1, CG, &src, &[thumb, Want::poster_select(5, None, false)]);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // cap (1) is full
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "a thumb-only selection is parked behind the thumb cap"
        );
        pool.set_targets(1, CG, &src, &[thumb, Want::poster_select(5, None, true)]);
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            o.key.purpose,
            Purpose::PosterSelect,
            "promotion unparked the selection without a restart"
        );
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.item, 0, "the blocked thumb still lands");
    }

    #[test]
    fn native_class_selections_park_at_the_permit_while_light_work_flows() {
        // NATIVE_WALK_CAP = 2 (the phase-2 RAM permit): two blocking native
        // walks fill it; a third native selection stays queued while ordinary
        // display work flows past; a freed permit admits the third.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(move |_s, item, _, _, _, _| {
            started_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Ok(selection_output(item))
        });
        let (pool, rx) = DecodePool::new_with_select(4, 1 << 20, decode, select);
        let src = source();
        let native = |i| Want::poster_select(i, None, true).with_native_class(true);
        pool.set_targets(
            1,
            CG,
            &src,
            &[
                native(1),
                native(2),
                native(3),
                Want::display(9, None, false),
            ],
        );
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // permit full
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            o.key.item, 9,
            "light work flows past the parked native walk"
        );
        release_tx.send(()).unwrap(); // one walk finishes -> a permit frees
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // third admits
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        let mut got = drain_n(&rx, 3);
        got.sort();
        assert_eq!(got, vec![1, 2, 3], "all three selections deliver");
    }

    #[test]
    fn byte_budget_does_not_stall_delivery() {
        // Budget smaller than the working set; slow draining must still complete.
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 256)));
        let (pool, rx) = DecodePool::new(3, 300, decode); // ~1 image of headroom
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2, 3, 4, 5]));
        let mut got = Vec::new();
        for _ in 0..6 {
            let o = rx.recv_timeout(Duration::from_secs(5)).expect("delivered");
            got.push(o.key.item);
            std::thread::sleep(Duration::from_millis(5)); // drain slowly
            drop(o); // frees budget
        }
        got.sort();
        assert_eq!(got, vec![0, 1, 2, 3, 4, 5]);
    }

    // ---- multi-consumer contract (task #83) ----

    #[test]
    fn same_item_display_and_thumb_coexist_and_both_decode() {
        let purposes = Arc::new(StdMutex::new(Vec::<Purpose>::new()));
        let rec = purposes.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            rec.lock().unwrap().push(purpose);
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(2, 1 << 20, decode);
        let src = source();
        let mut wants = targets(&[7]);
        wants.push(Want::thumb(7, thumb_box()));
        pool.set_targets(1, CG, &src, &wants);
        let got = drain_n(&rx, 2);
        assert_eq!(got, vec![7, 7], "both jobs for item 7 ran");
        let mut p = purposes.lock().unwrap().clone();
        p.sort_by_key(|p| *p == Purpose::Thumb);
        assert_eq!(p, vec![Purpose::Display, Purpose::Thumb]);
    }

    #[test]
    fn thumb_wants_never_cancel_display_jobs() {
        let display_decodes = Arc::new(StdMutex::new(0usize));
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true));
        let release_rx = StdMutex::new(release_rx);
        let dd = display_decodes.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            if purpose == Purpose::Display {
                *dd.lock().unwrap() += 1;
            }
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2]));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // 0 in-flight
                                                                  // Re-issue the same display wants PLUS thumb wants — the display jobs
                                                                  // (queued and in-flight) must be untouched: no cancellation, no re-decode.
        let mut wants = targets(&[0, 1, 2]);
        wants.push(Want::thumb(1, thumb_box()));
        wants.push(Want::thumb(2, thumb_box()));
        pool.set_targets(1, CG, &src, &wants);
        release_tx.send(()).unwrap();
        drain_n(&rx, 5); // 3 display + 2 thumb
        assert_eq!(
            *display_decodes.lock().unwrap(),
            3,
            "each display item decoded exactly once — thumbs neither cancelled nor duped them"
        );
    }

    #[test]
    fn dropping_thumb_wants_leaves_display_untouched() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| {
            std::thread::sleep(Duration::from_millis(10));
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        let mut wants = targets(&[0, 1]);
        wants.push(Want::thumb(5, thumb_box()));
        pool.set_targets(1, CG, &src, &wants);
        // Immediately drop the thumb want (e.g. the panel closed).
        pool.set_targets(1, CG, &src, &targets(&[0, 1]));
        let mut got = drain_n(&rx, 2);
        got.sort();
        assert_eq!(got, vec![0, 1], "display outcomes still delivered");
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "the cancelled thumb never arrives"
        );
    }

    #[test]
    fn thumb_occupancy_cap_leaves_workers_for_display() {
        // 3 workers → thumb cap = 1. Gate every decode; queue 3 thumbs first,
        // then displays. Only ONE thumb may start; the displays must all start
        // even while the thumb is stuck. Each start is reported on a channel and
        // awaited: a fixed sleep failed about one run in five when a worker was
        // scheduled late. A late worker now only slows the test down.
        let (started_tx, started_rx) = channel::<(usize, Purpose)>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            started_tx.send((item, purpose)).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(3, 1 << 20, decode);
        let src = source();
        let wants: Vec<Want> = vec![
            Want::thumb(10, thumb_box()),
            Want::thumb(11, thumb_box()),
            Want::thumb(12, thumb_box()),
        ];
        pool.set_targets(1, CG, &src, &wants);
        let first = started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("one thumb starts");
        assert_eq!(first.1, Purpose::Thumb);
        // Two workers are still idle. Under the cap they must stay idle.
        assert!(
            started_rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "occupancy cap: one thumb in flight"
        );
        // Now displays arrive (still keeping the thumbs wanted, ahead of them
        // in real composition — order here puts displays first as AppCore does).
        let mut wants2 = targets(&[0, 1]);
        wants2.extend(wants);
        pool.set_targets(1, CG, &src, &wants2);
        for _ in 0..2 {
            let (item, purpose) = started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("both display jobs start despite queued thumbs");
            assert_eq!(purpose, Purpose::Display, "item {item} jumped the cap");
        }
        // Release everyone (5 decodes total: 1 thumb + 2 displays running, then
        // 2 remaining thumbs as slots free).
        for _ in 0..5 {
            let _ = release_tx.send(());
        }
        drain_n(&rx, 5);
    }

    // ---- #119: validity domains (one staleness law) ----

    #[test]
    fn synthetic_children_inherit_the_donor_content_generation() {
        // Codex #119 r2: a fanned-out artifact belongs to the deck its walk ran
        // against — stamping fan-out-time "current" would let a cross-deck artifact
        // pass the content gate.
        let mut donor = Outcome::synthetic(3, 9, 42, blaze_core::RepKind::Fit, Ok(image(3, 16)));
        let from = Outcome::synthetic_from(
            &mut donor,
            3,
            11,
            blaze_core::RepKind::Fit,
            Ok(image(3, 16)),
        );
        assert_eq!(
            from.key.content_gen, 42,
            "synthetic_from inherits the donor's deck"
        );
        let mut donor2 = Outcome::synthetic(4, 9, 7, blaze_core::RepKind::Fit, Ok(image(4, 16)));
        let carved = Outcome::synthetic_carved(
            &mut donor2,
            4,
            11,
            blaze_core::RepKind::Original,
            Ok(image(4, 8)),
            8,
        );
        assert_eq!(
            carved.key.content_gen, 7,
            "synthetic_carved inherits the donor's deck"
        );
    }

    #[test]
    fn an_epoch_change_kills_fit_jobs_but_content_jobs_survive() {
        // 1 worker; the first decode (a Fit) blocks, so the epoch change lands while a
        // second Fit, an Original, and a thumb sit queued behind it. The Fits must die
        // with the epoch (wrong size); the Original and the thumb must survive
        // untouched — killing them was the #119 fullscreen-toggle storm.
        let counts = Arc::new(StdMutex::new(std::collections::HashMap::<
            (usize, Purpose),
            usize,
        >::new()));
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true));
        let release_rx = StdMutex::new(release_rx);
        let c = counts.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, purpose, _| {
            *c.lock().unwrap().entry((item, purpose)).or_insert(0) += 1;
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        let wants = vec![
            Want::display(0, Some(thumb_box()), false), // Fit — blocks in-flight
            Want::display(1, Some(thumb_box()), false), // Fit — queued
            Want::display(2, None, false),              // Original — queued
            Want::thumb(3, thumb_box()),                // Thumb — queued
        ];
        pool.set_targets(1, CG, &src, &wants);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // Fit 0 in flight
        pool.set_targets(2, CG, &src, &wants); // the fullscreen toggle
        release_tx.send(()).unwrap();
        let mut got = drain_n(&rx, 4);
        got.sort();
        assert_eq!(got, vec![0, 1, 2, 3]);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        let c = counts.lock().unwrap();
        assert_eq!(
            c[&(0, Purpose::Display)],
            2,
            "in-flight Fit killed + redecoded"
        );
        assert_eq!(
            c[&(1, Purpose::Display)],
            1,
            "queued Fit re-enqueued, decoded once"
        );
        assert_eq!(
            c[&(2, Purpose::Display)],
            1,
            "the Original SURVIVED — never restarted"
        );
        assert_eq!(
            c[&(3, Purpose::Thumb)],
            1,
            "the thumb SURVIVED — never restarted"
        );
    }

    #[test]
    fn a_surviving_original_outcome_carries_its_stale_epoch_and_current_gen() {
        // The survivor's outcome still says which epoch it was enqueued at (stale) and
        // which deck it belongs to (current) — the drain judges it by the latter (#119).
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            if item == 0 {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &[Want::display(0, None, false)]);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // Original in flight
        pool.set_targets(2, CG, &src, &[Want::display(0, None, false)]); // resize
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(o.key.epoch, 1, "enqueued under the old epoch");
        assert_eq!(o.key.content_gen, CG, "same deck — the drain admits it");
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "one decode total: the survivor was never cancelled or duplicated"
        );
    }

    #[test]
    fn a_content_change_kills_every_domain() {
        // Same epoch, new content generation: Original + thumb + Fit all die — a deck
        // change invalidates both validity domains.
        let counts = Arc::new(StdMutex::new(0usize));
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true));
        let release_rx = StdMutex::new(release_rx);
        let c = counts.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            *c.lock().unwrap() += 1;
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        let wants = vec![
            Want::display(0, None, false), // Original — blocks in-flight
            Want::display(1, None, false), // Original — queued
            Want::thumb(2, thumb_box()),   // Thumb — queued
            Want::display(3, Some(thumb_box()), false), // Fit — queued
        ];
        pool.set_targets(5, 1, &src, &wants);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        pool.set_targets(5, 2, &src, &wants); // new deck, same epoch
        release_tx.send(()).unwrap();
        let outcomes: Vec<Outcome> = (0..4)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("delivered"))
            .collect();
        assert!(
            outcomes.iter().all(|o| o.key.content_gen == 2),
            "only new-deck outcomes deliver"
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(
            *counts.lock().unwrap(),
            5,
            "4 fresh decodes + the discarded in-flight"
        );
    }

    #[test]
    fn a_stale_deck_in_flight_job_never_dedups_its_replacement() {
        // #109.3, the cross-deck dedup hole: the same (item, purpose, rep) wanted under
        // a NEW content generation must cancel-and-replace the old job, never dedup
        // against it.
        let counts = Arc::new(StdMutex::new(0usize));
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let gate = Arc::new(AtomicBool::new(true));
        let release_rx = StdMutex::new(release_rx);
        let c = counts.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            *c.lock().unwrap() += 1;
            if gate.swap(false, Ordering::SeqCst) {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, 1, &src, &[Want::display(5, None, false)]);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap(); // gen-1 job in flight
        pool.set_targets(1, 2, &src, &[Want::display(5, None, false)]); // new deck
        release_tx.send(()).unwrap();
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            o.key.content_gen, 2,
            "only the replacement's outcome delivers"
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(
            *counts.lock().unwrap(),
            2,
            "the stale job ran once, the replacement once"
        );
    }

    #[test]
    fn empty_wants_quiesce_the_pool() {
        // The content-boundary quiesce contract (#119): `set_targets(.., &[])` cancels
        // every queued and in-flight job — `invalidate_content` relies on this.
        let (started_tx, started_rx) = channel::<()>();
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = StdMutex::new(release_rx);
        let decode: Arc<DecodeFn> = Arc::new(move |_s, item, _, _, _, _| {
            if item == 0 {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(image(item, 16))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1, 2]));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        pool.set_targets(1, CG, &src, &[]);
        release_tx.send(()).unwrap();
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "nothing survives an empty want-set"
        );
        assert!(!pool.has_work(), "fully quiesced");
    }

    /// The window goes to sleep on a no. If that comes while a result is on its way over, a photo
    /// stays soft until the next key press.
    #[test]
    fn a_result_on_its_way_over_is_never_overlooked() {
        let decode: Arc<DecodeFn> = Arc::new(|_, item, _, _, _, _| Ok(image(item, 1)));
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        for round in 0..20_000 {
            pool.set_targets(1, round, &src, &targets(&[0]));
            loop {
                let busy = pool.has_work();
                if let Ok(o) = rx.try_recv() {
                    assert!(busy, "overlooked in round {round}");
                    pool.received(&o);
                    break;
                }
                assert!(busy, "overlooked in round {round}");
            }
        }
    }

    #[test]
    fn has_work_covers_the_send_to_drain_handoff() {
        // Codex #119 r2 h1: ordinary jobs untrack BEFORE the send, so by the time the
        // receiver holds the outcome, queue and tracked are both empty — `outstanding`
        // (guard-counted, including zero-byte error outcomes) must keep `has_work` true
        // until the outcome is actually consumed, or the host pump sleeps on a stranded
        // result.
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| {
            if item == 0 {
                Err(DecodeError::Corrupt("zero-byte error outcome".into()))
            } else {
                Ok(image(item, 16))
            }
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0]));
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Received (so the worker has already sent + untracked) but not yet consumed:
        assert!(o.result.is_err(), "the zero-byte error case");
        assert!(
            pool.has_work(),
            "an undrained outcome must keep the pump awake (queue + tracked are empty here)"
        );
        drop(o);
        assert!(!pool.has_work(), "consumed — the pool is genuinely idle");
    }

    #[test]
    fn outcome_into_image_frees_budget() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 256)));
        // Budget of ~1 image: if into_image leaked the guard, the second decode
        // would park forever.
        let (pool, rx) = DecodePool::new(1, 300, decode);
        let src = source();
        pool.set_targets(1, CG, &src, &targets(&[0, 1]));
        let o = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let img = o.into_image().expect("ok result");
        assert_eq!(img.pixels.len(), 256);
        let o2 = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("budget freed");
        drop(o2);
    }

    #[test]
    fn a_panicking_read_fails_its_item_and_keeps_its_worker() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _f, _p, _u, _c| {
            assert_ne!(item, 0, "a damaged archive entry");
            Ok(image(item, 4))
        });
        let (pool, rx) = DecodePool::new(1, 1 << 20, decode);
        pool.set_targets(1, CG, &source(), &targets(&[0, 1]));
        let mut results: Vec<_> = (0..2)
            .map(|_| {
                rx.recv_timeout(Duration::from_secs(10))
                    .expect("both report")
            })
            .map(|o| (o.key.item, o.result.is_ok()))
            .collect();
        results.sort_unstable();
        assert_eq!(results, [(0, false), (1, true)]);
    }

    // ---- #315: a drive that doesn't answer ----

    /// Photos on one drive or another. Reading one can be made to hang.
    struct On {
        path: std::path::PathBuf,
        hangs: bool,
        back: AtomicBool,
        begun: AtomicUsize,
        now: AtomicUsize,
        most: AtomicUsize,
    }

    impl ItemSource for On {
        fn len(&self) -> usize {
            1000
        }
        fn name(&self, _: usize) -> &str {
            "a.jpg"
        }
        fn path(&self, _: usize) -> Option<&std::path::Path> {
            Some(&self.path)
        }
        fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
            self.begun.fetch_add(1, Ordering::SeqCst);
            let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            let end = std::time::Instant::now() + Duration::from_secs(20);
            while self.hangs && !self.back.load(Ordering::SeqCst) {
                assert!(std::time::Instant::now() < end, "nobody let it go on");
                std::thread::sleep(Duration::from_millis(1));
            }
            if !self.hangs {
                std::thread::sleep(Duration::from_millis(5)); // so that several are under way at once
            }
            self.now.fetch_sub(1, Ordering::SeqCst);
            Ok(vec![0; 16])
        }
    }

    impl On {
        fn new(drive: &str, hangs: bool) -> Arc<On> {
            #[cfg(windows)]
            let path = match drive {
                "here" => format!(r"{}\\a.jpg", std::env::var("SystemDrive").unwrap()),
                other => format!(r"\\server\{other}\a.jpg"),
            };
            #[cfg(not(windows))]
            let path = match drive {
                "here" => "/a/a.jpg".to_string(),
                other => format!("/Volumes/{other}/a.jpg"),
            };
            Arc::new(On {
                path: path.into(),
                hangs,
                back: AtomicBool::new(false),
                begun: AtomicUsize::new(0),
                now: AtomicUsize::new(0),
                most: AtomicUsize::new(0),
            })
        }

        fn wait_for(&self, begun: usize) {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while self.begun.load(Ordering::SeqCst) < begun {
                assert!(std::time::Instant::now() < end, "{begun} never began");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Somebody changes their mind all the time, between two drives with a slow read now and then. Whatever is wanted
    /// last always comes, and in the end there are as many threads as before.
    #[test]
    fn whats_wanted_last_always_comes() {
        let rounds: u64 = std::env::var("BLAZE_POOL_ROUNDS").map_or(12, |n| n.parse().unwrap());
        let one = |seed: u64| {
            let workers = 1 + seed as usize % 3;
            let dice = AtomicUsize::new(seed as usize * 7919 + 1);
            let roll = move |sides: usize| {
                let next = |x: usize| x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let was = dice.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |x| Some(next(x)));
                (was.unwrap() >> 33) % sides
            };
            let roll = Arc::new(roll);
            let dice = Arc::clone(&roll);
            let decode: Arc<DecodeFn> = Arc::new(move |_, item, _, _, _, stop| {
                let slow = dice(40) == 0;
                std::thread::sleep(Duration::from_millis(if slow {
                    300
                } else {
                    dice(3) as u64
                }));
                if dice(2) == 0 {
                    has_read(stop)?;
                }
                Ok(image(item, 4))
            });
            let (pool, rx) = DecodePool::new(workers, 1 << 12, decode);
            let decks: [Arc<dyn ItemSource>; 2] = [On::new("here", false), On::new("away", false)];
            for round in 1..=rounds {
                let (mut gen, mut wanted, mut came) = (0, 0, false);
                for turn in 0..1 + roll(12) as u64 {
                    gen = round * 100 + turn;
                    (wanted, came) = (roll(6), false);
                    pool.set_targets(gen, gen, &decks[0], &[]);
                    let items: Vec<_> = (0..1 + roll(4)).map(|i| wanted + i).collect();
                    pool.set_targets(gen, gen, &decks[roll(2)], &targets(&items));
                    pool.look_after();
                    std::thread::sleep(Duration::from_millis(roll(4) as u64));
                    while let Ok(o) = rx.try_recv() {
                        pool.received(&o);
                        came |= (o.key.content_gen, o.key.item) == (gen, wanted);
                    }
                }
                let end = std::time::Instant::now() + Duration::from_secs(20);
                while !came {
                    pool.look_after();
                    if let Ok(o) = rx.recv_timeout(Duration::from_millis(1)) {
                        pool.received(&o);
                        came = (o.key.content_gen, o.key.item) == (gen, wanted);
                    }
                    let late = std::time::Instant::now() > end;
                    assert!(!late, "seed {seed}, round {round}: {}", pool.doing());
                }
            }
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while pool.shared.inner.lock().unwrap().threads != workers {
                assert!(
                    std::time::Instant::now() < end,
                    "seed {seed}: {}",
                    pool.doing()
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        std::thread::scope(|s| {
            for seed in 0..12 {
                s.spawn(move || one(seed));
            }
        });
    }

    /// Reads the photo, and that's all there is to decoding it.
    fn reading(workers: usize) -> (DecodePool, Receiver<Outcome>) {
        let decode: Arc<DecodeFn> = Arc::new(|source, item, _, _, _, _| {
            let read = source.bytes(item);
            read.map(|b| image(item, b.len()))
                .map_err(|e| DecodeError::Corrupt(e.to_string()))
        });
        DecodePool::new(workers, 1 << 20, decode)
    }

    /// So many outcomes, while the host goes on ticking.
    fn ticking(pool: &DecodePool, rx: &Receiver<Outcome>, n: usize) -> Vec<usize> {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let mut got = Vec::new();
        while got.len() < n {
            assert!(std::time::Instant::now() < end, "only {got:?}");
            pool.look_after();
            let some = rx.recv_timeout(Duration::from_millis(2));
            got.extend(some.map(|o| o.key.item));
        }
        got
    }

    /// The host goes on ticking for this long.
    fn ticks(pool: &DecodePool, long: Duration) {
        let end = std::time::Instant::now() + long;
        while std::time::Instant::now() < end {
            pool.look_after();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn settles(pool: &DecodePool, threads: usize) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while pool.threads() != threads {
            assert!(std::time::Instant::now() < end, "{}", pool.threads());
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Prefetch had every thread waiting for a share that had stopped answering. The next folder, on another drive, got
    /// none until the share came back.
    #[test]
    fn a_dead_drive_doesnt_hold_up_the_next_folder() {
        let (pool, rx) = reading(3);
        let (dead, here) = (On::new("dead", true), On::new("here", true));
        let source: Arc<dyn ItemSource> = dead.clone();
        pool.set_targets(1, 1, &source, &targets(&[0, 1, 2, 3, 4]));
        dead.wait_for(3);
        let source: Arc<dyn ItemSource> = here.clone();
        let wanted: Vec<usize> = (0..12).collect();
        pool.set_targets(2, 2, &source, &targets(&wanted));
        // It gets all the threads it would have had: the reads here wait until there are three, however late a busy PC
        // starts the third (task #354: quick reads never met by chance there).
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while here.now.load(Ordering::SeqCst) < 3 {
            assert!(
                std::time::Instant::now() < end,
                "only {} threads here",
                here.now.load(Ordering::SeqCst)
            );
            ticks(&pool, Duration::from_millis(2));
        }
        here.back.store(true, Ordering::SeqCst);
        let mut got = ticking(&pool, &rx, 12);
        got.sort_unstable();
        assert_eq!(got, wanted);
        // And not one more.
        assert_eq!(here.most.load(Ordering::SeqCst), 3);
        assert_eq!(dead.now.load(Ordering::SeqCst), 3, "still stuck");
        // Once they're back there are as many threads as ever, and nobody hears of the old photos.
        dead.back.store(true, Ordering::SeqCst);
        settles(&pool, 3);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        pool.set_targets(3, 3, &source, &targets(&[0, 1, 2, 3]));
        ticking(&pool, &rx, 4);
        assert_eq!((pool.threads(), here.most.load(Ordering::SeqCst)), (3, 3));
    }

    /// Blazing through a slow share leaves reads behind all the time. They're on the drive that the next ones need, so
    /// there's nothing to gain from more threads, and a lot to lose.
    #[test]
    fn a_slow_drive_gets_no_more_threads_than_before() {
        let (pool, rx) = reading(3);
        let slow = On::new("slow", true);
        let source: Arc<dyn ItemSource> = slow.clone();
        for step in 0..6 {
            pool.set_targets(
                1,
                1,
                &source,
                &targets(&[10 * step, 10 * step + 1, 10 * step + 2]),
            );
            ticks(&pool, LET_GO / 3);
        }
        // Another folder there changes nothing.
        pool.set_targets(2, 2, &source, &targets(&[0, 1, 2]));
        ticks(&pool, LET_GO * 2);
        assert_eq!(slow.begun.load(Ordering::SeqCst), 3);
        assert_eq!(pool.threads(), 3);
        // A visit to this computer's disk brings more threads, and they're not for the slow one either.
        let here = On::new("here", false);
        let elsewhere: Arc<dyn ItemSource> = here.clone();
        pool.set_targets(3, 3, &elsewhere, &targets(&[0, 1, 2, 3]));
        ticking(&pool, &rx, 4);
        pool.set_targets(4, 4, &source, &targets(&[0, 1, 2]));
        ticks(&pool, LET_GO * 2);
        assert_eq!(slow.begun.load(Ordering::SeqCst), 3);
        slow.back.store(true, Ordering::SeqCst);
        let mut got = ticking(&pool, &rx, 3);
        got.sort_unstable();
        assert_eq!(got, [0, 1, 2]);
        assert_eq!(slow.most.load(Ordering::SeqCst), 3);
    }

    /// A decode that nobody wants any more is mostly over in a moment. Two decks at once would only slow each other down.
    #[test]
    fn whoever_comes_back_soon_isnt_replaced() {
        let (pool, rx) = reading(2);
        let (old, here) = (On::new("stick", true), On::new("here", false));
        let source: Arc<dyn ItemSource> = old.clone();
        pool.set_targets(1, 1, &source, &targets(&[0, 1]));
        old.wait_for(2);
        let source: Arc<dyn ItemSource> = here.clone();
        pool.set_targets(2, 2, &source, &targets(&[0, 1, 2, 3]));
        ticks(&pool, LET_GO / 5);
        assert_eq!(here.begun.load(Ordering::SeqCst), 0, "not yet");
        old.back.store(true, Ordering::SeqCst);
        ticking(&pool, &rx, 4);
        assert_eq!(here.most.load(Ordering::SeqCst), 2);
        let started = pool.shared.inner.lock().unwrap().started;
        assert_eq!(started, 2, "and nobody else was called");
    }

    /// Nor is one that has read its file, and only takes long to decode it. Another one would make both slower.
    #[test]
    fn whoever_is_busy_decoding_isnt_replaced() {
        let done = Arc::new(AtomicBool::new(false));
        let gate = done.clone();
        let decode: Arc<DecodeFn> = Arc::new(move |source, item, _, _, _, cancel| {
            let read = source.bytes(item).unwrap();
            let _ = has_read(cancel);
            let raw = source.path(0).unwrap().to_string_lossy().contains("raw");
            while raw && !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(image(item, read.len()))
        });
        let (pool, rx) = DecodePool::new(2, 1 << 20, decode);
        let (old, here) = (On::new("raw", false), On::new("here", false));
        let source: Arc<dyn ItemSource> = old.clone();
        pool.set_targets(1, 1, &source, &targets(&[0, 1]));
        old.wait_for(2);
        let source: Arc<dyn ItemSource> = here.clone();
        pool.set_targets(2, 2, &source, &targets(&[0, 1]));
        ticks(&pool, LET_GO * 2);
        assert_eq!(here.begun.load(Ordering::SeqCst), 0);
        done.store(true, Ordering::SeqCst);
        ticking(&pool, &rx, 2);
        assert_eq!(pool.shared.inner.lock().unwrap().started, 2);
    }

    /// Codex's finding: with threads to spare, nobody told them that a job was called off, so they never looked again.
    #[test]
    fn calling_off_a_stuck_one_lets_the_others_go_on() {
        /// The first photo is on the one drive, and all others on the other.
        struct Two(Arc<On>, Arc<On>);
        impl Two {
            fn of(&self, i: usize) -> &On {
                if i == 0 {
                    &self.0
                } else {
                    &self.1
                }
            }
        }
        impl ItemSource for Two {
            fn len(&self) -> usize {
                9
            }
            fn name(&self, _: usize) -> &str {
                "a.jpg"
            }
            fn path(&self, i: usize) -> Option<&std::path::Path> {
                self.of(i).path(i)
            }
            fn bytes(&self, i: usize) -> std::io::Result<Vec<u8>> {
                self.of(i).bytes(i)
            }
        }
        let (pool, rx) = reading(3); // one thumbnail at a time
        let (dead, here) = (On::new("dead", true), On::new("here", false));
        let source: Arc<dyn ItemSource> = Arc::new(Two(dead.clone(), here));
        let thumb = |i| Want::thumb(i, thumb_box());
        pool.set_targets(1, 1, &source, &[thumb(0), thumb(1)]);
        dead.wait_for(1);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        pool.cancel_where(|i| i == 0);
        assert_eq!(drain_n(&rx, 1), [1], "by themselves");
        dead.back.store(true, Ordering::SeqCst);
    }

    /// A walk through a film keeps pictures in memory that nobody has counted yet, and one that's stuck goes on doing so.
    #[test]
    fn stuck_walks_through_films_have_a_limit_everywhere() {
        let decode: Arc<DecodeFn> = Arc::new(|_s, item, _, _, _, _| Ok(image(item, 16)));
        let select: Arc<SelectFn> = Arc::new(|source, item, _, _, _, _| {
            let _ = source.bytes(item);
            Ok(selection_output(item))
        });
        let (pool, _rx) = DecodePool::new_with_select(4, 1 << 20, decode, select);
        let walk = |i| Want::poster_select(i, None, true).with_native_class(true);
        let mut dead = Vec::new();
        for (n, most) in [2, 4, 4].into_iter().enumerate() {
            dead.push(On::new(&format!("films{n}"), true));
            let source: Arc<dyn ItemSource> = dead[n].clone();
            let deck = n as u64 + 1;
            pool.set_targets(deck, deck, &source, &[walk(0), walk(1), walk(2)]);
            // The walks that may begin, however late a busy PC starts them (task #354), and then no more.
            let walks = || {
                dead.iter()
                    .map(|d| d.now.load(Ordering::SeqCst))
                    .sum::<usize>()
            };
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while walks() < most {
                assert!(std::time::Instant::now() < end, "{n}: only {}", walks());
                ticks(&pool, Duration::from_millis(2));
            }
            ticks(&pool, LET_GO * 2);
            assert_eq!(walks(), most, "{n}");
        }
        dead.iter()
            .for_each(|d| d.back.store(true, Ordering::SeqCst));
    }

    /// A thread that ended early still counted, and whoever quit waited five seconds for it.
    #[test]
    fn a_thread_that_ends_early_isnt_waited_for() {
        let (pool, rx) = reading(1);
        let slow = On::new("slow", true);
        let source: Arc<dyn ItemSource> = slow.clone();
        pool.set_targets(1, 1, &source, &targets(&[0]));
        slow.wait_for(1);
        drop(rx);
        slow.back.store(true, Ordering::SeqCst);
        settles(&pool, 0);
        let clock = std::time::Instant::now();
        drop(pool);
        assert!(clock.elapsed() < LAST_WAIT / 2);
    }

    /// One dead drive after another. There's an end to it, and this computer's own disk is never left without threads.
    #[test]
    fn several_dead_drives_leave_room_for_the_disk_thats_here() {
        let (pool, rx) = reading(2);
        let dead: Vec<_> = (0..4).map(|n| On::new(&format!("dead{n}"), true)).collect();
        for (n, drive) in dead.iter().enumerate() {
            let source: Arc<dyn ItemSource> = drive.clone();
            pool.set_targets(n as u64, n as u64 + 1, &source, &targets(&[0, 1, 2]));
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while n < 2 && drive.begun.load(Ordering::SeqCst) < 2 {
                assert!(std::time::Instant::now() < end, "drive {n}");
                ticks(&pool, Duration::from_millis(5));
            }
        }
        ticks(&pool, LET_GO * 2);
        let stuck: usize = dead.iter().map(|d| d.now.load(Ordering::SeqCst)).sum();
        assert_eq!(
            stuck, 4,
            "two for each of two drives, and none for the others"
        );
        // Each read here waits until there are two, however late the second thread comes. A few milliseconds each weren't
        // enough for that on a busy PC.
        let here = On::new("here", true);
        let source: Arc<dyn ItemSource> = here.clone();
        pool.set_targets(9, 9, &source, &targets(&[0, 1, 2, 3, 4, 5]));
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while here.now.load(Ordering::SeqCst) < 2 {
            assert!(std::time::Instant::now() < end, "only one thread for here");
            ticks(&pool, Duration::from_millis(2));
        }
        here.back.store(true, Ordering::SeqCst);
        ticking(&pool, &rx, 6);
        assert_eq!(here.most.load(Ordering::SeqCst), 2, "and no more");
        assert!(pool.threads() <= 6, "{}", pool.threads());
        dead.iter()
            .for_each(|d| d.back.store(true, Ordering::SeqCst));
        settles(&pool, 2);
    }

    /// Thumbnails have fewer threads than photos. Those that are stuck used to count for the next folder's, too.
    #[test]
    fn stuck_thumbnails_dont_hold_up_the_next_folders() {
        let (pool, rx) = reading(3); // one thumbnail at a time
        let (dead, here) = (On::new("dead", true), On::new("here", false));
        let source: Arc<dyn ItemSource> = dead.clone();
        pool.set_targets(1, 1, &source, &[Want::thumb(0, thumb_box())]);
        dead.wait_for(1);
        let source: Arc<dyn ItemSource> = here.clone();
        let thumbs: Vec<Want> = (0..5).map(|i| Want::thumb(i, thumb_box())).collect();
        pool.set_targets(2, 2, &source, &thumbs);
        ticking(&pool, &rx, 5);
        assert_eq!(here.most.load(Ordering::SeqCst), 1, "still one at a time");
        dead.back.store(true, Ordering::SeqCst);
    }

    /// Quitting waited for the share, with the window gone and Blaze still running.
    #[test]
    fn quitting_doesnt_wait_for_a_dead_drive() {
        let (pool, _rx) = reading(2);
        let dead = On::new("dead", true);
        let source: Arc<dyn ItemSource> = dead.clone();
        pool.set_targets(1, 1, &source, &targets(&[0, 1]));
        dead.wait_for(2);
        let clock = std::time::Instant::now();
        drop(pool);
        let took = clock.elapsed();
        assert!(took < LAST_WAIT + Duration::from_secs(2), "{took:?}");
        dead.back.store(true, Ordering::SeqCst);
    }
}
