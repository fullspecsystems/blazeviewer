//! Thumbnails-strip orchestration (task #83): the RAM-only thumb store
//! ([`blaze_core::ThumbCache`] policy + RGBA8 payloads), the dedicated **derive
//! thread** the T0 post-upload handoff feeds, the shell-reported demand window,
//! and the [`FollowState`] auto-follow. All RAM, dropped on exit (ADR-018).
//!
//! Threading: `offer` runs on the event loop but is O(1) — a bounded
//! `try_send` of an already-owned buffer (the ring upload just finished with
//! it; it would otherwise drop). The resize + color bake happen on the derive
//! thread; results come back over a channel `poll`ed by the tick. A full
//! channel drops the offer — thumbs are best-effort; the warm-window fill
//! regenerates misses once parked.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Instant;

use blaze_core::{InsertOutcome, ThumbCache, ThumbDemand, ThumbTier};
use blaze_decode::{DecodedImage, FitBox, PixelFormat};

use crate::follow::{FollowState, ScrollTo};

/// Generated-thumb ceiling (long edge). 512 — not 384 — because the panel is
/// resizable and stretching it for a bigger look is a wanted feature; embedded
/// previews are stored at their native size regardless (plan Rev 2).
pub const THUMB_EDGE: u32 = 512;
/// Canonical CPU cache budget: ~256 MB ≈ 256 worst-case (square) thumbs, ~365
/// typical 3:2. Config-constant, A/B-able like everything else.
pub const THUMB_BUDGET_BYTES: u64 = 256_000_000;
/// Warm window each side of the current item.
pub const THUMB_WARM: usize = 64;
/// Fill-plan cap per prefetch pump — bounds pool-queue churn, not coverage
/// (the next pump plans the next slice).
pub const THUMB_MAX_FILL_JOBS: usize = 24;
/// Derive-channel depth: the in-flight byte bound (2–3 full-res buffers).
const DERIVE_QUEUE: usize = 3;

/// The thumb fit box handed to Thumb-purpose pool decodes.
pub fn thumb_fit() -> FitBox {
    FitBox {
        max_width: THUMB_EDGE,
        max_height: THUMB_EDGE,
    }
}

/// A stored thumb's pixels + the source facts the jump-preview present needs
/// (real original dimensions + codec, so the info panel and the renderer see
/// the truth, not the thumb's own tiny size).
pub struct ThumbPixels {
    pub rgba: Vec<u8>,
    pub pages: Option<u32>,
    pub orig_w: u32,
    pub orig_h: u32,
    pub codec: &'static str,
}

impl ThumbPixels {
    /// Whether that's only what stands for a film without a picture. Nearly all others are out by their size.
    pub(crate) fn is_placeholder(&self) -> bool {
        (self.orig_w, self.orig_h) == crate::engine::FLAT_SIZE
            && self.rgba.chunks_exact(4).all(|p| p == crate::engine::FLAT)
    }
}

struct DeriveJob {
    deck_gen: u64,
    /// The offer's place in line (see [`Thumbs::refresh_where`]'s fence).
    seq: u64,
    item: usize,
    img: DecodedImage,
}

struct DeriveResult {
    deck_gen: u64,
    seq: u64,
    item: usize,
    thumb: DecodedImage,
}

/// The strip's orchestration state, owned by `AppCore`.
pub struct Thumbs {
    pub cache: ThumbCache<ThumbPixels>,
    /// The strip has been opened this session. Gates the things that cost real
    /// work for a feature the user may never turn on: scheduling thumb-FILL walks,
    /// and the T0 post-upload byproduct derive for every displayed photo (which
    /// would otherwise run on every frame of a blaze).
    pub enabled: bool,
    /// Retention is live: the derive thread exists and offered tiles are kept.
    ///
    /// Split from [`Self::enabled`] deliberately. A poster walk cuts its thumb
    /// regardless of the strip (the decode layer can't see it) and already pays for
    /// it in pool byte budget, so DISCARDING that tile is pure waste — and it is
    /// waste we pay for twice, because refilling it later costs a replay decode
    /// (~273 ms over SMB) versus ~7 ms to bake the tile we already had. Capture
    /// therefore turns on as soon as a poster selection lands, while `enabled`
    /// stays false until the panel is actually opened. A folder with no videos
    /// never turns either on, so the zero-cost-when-unused property holds.
    pub capture: bool,
    /// TEST ONLY: whoever has it keeps the scaler from beginning the next picture.
    #[cfg(test)]
    pub scaler: Arc<std::sync::Mutex<()>>,
    /// Items whose *thumb* fill decode failed — never re-planned (no retry loop).
    /// Distinct from `AppCore::failed` (display failures), which is also skipped.
    pub failed: HashSet<usize>,
    /// Those among them that are only in the cloud. Nothing is wrong with them, and a cloud stands in for the picture (task #451).
    pub away: HashSet<usize>,
    /// Auto-follow machine; `pending_scroll` is the one-slot command the shell
    /// pulls (a newer command supersedes an unpulled older one by design).
    pub follow: FollowState,
    pub pending_scroll: Option<ScrollTo>,
    /// Shell-reported `(visible, overscan)` inclusive cell ranges; `None` until
    /// the shell first reports (then demand centers on the current item).
    pub viewport: Option<((usize, usize), (usize, usize))>,
    /// The strip shows only these items, in rising order. `None` = all: cell `i` is item `i`.
    list: Option<Arc<[usize]>>,
    tx: Option<SyncSender<DeriveJob>>,
    rx: Option<Receiver<DeriveResult>>,
    /// Offers sent minus results received — keeps the host pump polling while a
    /// derive is in flight.
    in_flight: usize,
    /// Pictures for tiles that the derive queue had no room for.
    waiting: VecDeque<(usize, DecodedImage)>,
    /// The viewport of the last [`plan_again`](Self::plan_again), and how much was left then.
    planned: Option<((usize, usize), usize)>,
    /// Items with an accepted offer whose derived tile has not yet landed in
    /// the cache (task #114, review f8): without this, a `Chosen` selection
    /// whose tile is still in the derive queue reads as EVICTED to the fill
    /// planner and triggers another full walk. Keyed by `(deck generation, item)`
    /// (#119, Codex r2 h2): a LATE stale-generation result must retire only its
    /// own generation's marker — an item-only key let it erase the replacement
    /// derive's marker before the generation check rejected it, re-triggering the
    /// very walk the marker guards against.
    pub pending: HashSet<(u64, usize)>,
    /// The next offer's sequence number, stamped on its derive.
    next_seq: u64,
    /// Per-item derive fence for pixels that changed without the deck changing
    /// ([`Self::refresh_where`]): a derive offered before the item's fence carries the old
    /// pixels and is dropped on landing. Cleared with the deck generation.
    fence: HashMap<usize, u64>,
    /// `PB_THUMB_DIAG` stopwatch: when the strip was opened, and how many tiles have
    /// landed since. Measures the metric the user actually feels — *time until you see
    /// thumbnails* — which no existing counter reports. RAM-only, durations and counts
    /// only (never a path or a pixel), and `None` unless the env var is set.
    diag: Option<(Instant, usize)>,
}

impl Default for Thumbs {
    fn default() -> Self {
        Thumbs {
            cache: ThumbCache::new(THUMB_BUDGET_BYTES),
            enabled: false,
            capture: false,
            #[cfg(test)]
            scaler: Default::default(),
            diag: None,
            failed: HashSet::new(),
            away: HashSet::new(),
            follow: FollowState::default(),
            pending_scroll: None,
            viewport: None,
            list: None,
            tx: None,
            rx: None,
            in_flight: 0,
            waiting: VecDeque::new(),
            planned: None,
            pending: HashSet::new(),
            next_seq: 0,
            fence: HashMap::new(),
        }
    }
}

/// `PB_THUMB_DIAG=1` — report how long the strip takes to show tiles, and which
/// source produced each one. Off by default; read once.
fn thumb_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("PB_THUMB_DIAG").is_ok_and(|v| v != "0"))
}

impl Thumbs {
    /// First panel open: start capturing AND unlock the strip's own work (fill
    /// scheduling, the photo byproduct derive). Idempotent.
    pub fn enable(&mut self) {
        self.enabled = true;
        if thumb_diag() && self.diag.is_none() {
            self.diag = Some((Instant::now(), 0));
            eprintln!("[thumb-diag] strip opened — t0");
        }
        self.enable_capture();
    }

    /// Start retaining offered tiles, WITHOUT unlocking the strip's scheduled work.
    /// Called when a poster selection lands: the walk is already paid for, so the
    /// tile it cut is worth keeping even if the panel is never opened. Idempotent.
    pub fn enable_capture(&mut self) {
        if self.capture {
            return;
        }
        self.capture = true;
        let (tx, job_rx) = sync_channel::<DeriveJob>(DERIVE_QUEUE);
        let (res_tx, rx): (Sender<DeriveResult>, Receiver<DeriveResult>) =
            std::sync::mpsc::channel();
        #[cfg(test)]
        let scaler = self.scaler.clone();
        std::thread::Builder::new()
            .name("thumb-derive".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    #[cfg(test)]
                    drop(scaler.lock());
                    if let Some(thumb) = blaze_decode::derive_thumbnail(job.img, THUMB_EDGE) {
                        if res_tx
                            .send(DeriveResult {
                                deck_gen: job.deck_gen,
                                seq: job.seq,
                                item: job.item,
                                thumb,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            })
            .expect("spawn thumb-derive thread");
        self.tx = Some(tx);
        self.rx = Some(rx);
    }

    /// Whether a derive is in flight (keeps the host pump polling).
    pub fn working(&self) -> bool {
        // Something only waits while the queue is full, so this covers it.
        self.in_flight > 0
    }

    /// The current demand window: the shell-reported viewport when it has
    /// reported one, else centered on the current item.
    pub fn demand(&self, current: usize) -> ThumbDemand {
        let current = self.cell_of(current);
        match self.viewport {
            Some((visible, overscan)) => ThumbDemand {
                visible,
                overscan,
                current,
                warm: THUMB_WARM,
                cells: self.cells(),
            },
            None => ThumbDemand {
                cells: self.cells(),
                ..ThumbDemand::centered(current, THUMB_WARM)
            },
        }
    }

    fn cells(&self) -> blaze_core::Cells {
        let list = self.list.clone();
        list.map_or(blaze_core::Cells::All, blaze_core::Cells::Rising)
    }

    /// Show only these items, or all of them again. The hosts report what's in view after that.
    pub(crate) fn show_only(&mut self, list: Option<Arc<[usize]>>) {
        if self.list.is_some() != list.is_some() {
            self.viewport = None;
        }
        self.list = list;
        self.planned = None;
    }

    /// The cell `item` is in. For one that isn't in the strip, the cell where it would go.
    pub fn cell_of(&self, item: usize) -> usize {
        let list = self.list.as_deref();
        list.map_or(item, |l| l.partition_point(|&i| i < item))
    }

    /// The item in `cell`.
    pub fn item_at(&self, cell: usize) -> Option<usize> {
        match self.list.as_deref() {
            Some(list) => list.get(cell).copied(),
            None => Some(cell),
        }
    }

    /// Offer a decoded image for thumb derivation — the T0 post-upload handoff
    /// (also the ingest for T1 Thumb-purpose pool results, which are already
    /// small; the derive thread's resize is then a no-op and only the color
    /// bake runs). O(1) on the caller: a bounded `try_send`; full ⇒ dropped, and the next plan
    /// starts over, because this may have been the only picture on its way for that tile.
    pub fn offer(&mut self, item: usize, img: DecodedImage) {
        if self.try_offer(item, img).is_some() {
            self.forget_plan();
        }
    }

    /// Offer a picture that was decoded or fetched only to become a tile. When the queue is full it
    /// waits its turn, because dropping it would mean doing that work again.
    pub fn offer_tile(&mut self, item: usize, img: DecodedImage) {
        self.waiting.push_back((item, img));
        self.offer_waiting();
    }

    fn offer_waiting(&mut self) {
        while let Some((item, img)) = self.waiting.pop_front() {
            if let Some(img) = self.try_offer(item, img) {
                self.waiting.push_front((item, img));
                return;
            }
        }
    }

    /// How many more tiles to plan for. Fewer while some wait, so their pictures can't pile up.
    pub fn room(&self) -> usize {
        THUMB_MAX_FILL_JOBS.saturating_sub(self.waiting.len())
    }

    /// TEST ONLY: so many pictures of other photos wait for the cache.
    #[cfg(test)]
    pub fn others_wait(&mut self, items: std::ops::Range<usize>, img: &DecodedImage) {
        self.waiting.extend(items.map(|i| (i, img.clone())));
    }

    /// Whether it's time to plan the next tiles: one plan covers [`THUMB_MAX_FILL_JOBS`] at most, and
    /// the panels only speak up when they're scrolled. `lost` names photos that can't be shown at all.
    ///
    /// Each yes needs less left than the one before: half a plan's worth, because plans cost
    /// something in a huge folder, or anything at all once nothing is on its way (`idle`). So this
    /// comes to an end, also when the cache can't hold all the tiles in view.
    pub fn plan_again(&mut self, len: usize, idle: bool, lost: impl Fn(usize) -> bool) -> bool {
        let len = self.list.as_deref().map_or(len, <[usize]>::len);
        let Some((visible, _)) = self.viewport.filter(|_| self.enabled && len > 0) else {
            return false;
        };
        let missing = (visible.0..=visible.1.min(len - 1))
            .filter_map(|cell| self.item_at(cell))
            .filter(|&i| self.cache.get(i).is_none_or(|e| e.stale))
            .filter(|&i| !self.failed.contains(&i) && !lost(i))
            .count();
        let left = missing + self.waiting.len() + self.in_flight;
        let before = self.planned.filter(|p| p.0 == visible).map(|p| p.1);
        let step = if idle { 1 } else { THUMB_MAX_FILL_JOBS / 2 };
        if missing == 0 || before.is_some_and(|b| left + step > b) {
            return false;
        }
        self.planned = Some((visible, left));
        true
    }

    /// The tiles that were ordered are called off, so the next [`plan_again`](Self::plan_again)
    /// starts over.
    pub fn forget_plan(&mut self) {
        self.planned = None;
    }

    /// Like [`offer`](Self::offer), but hands the picture back when the queue is full.
    fn try_offer(&mut self, item: usize, img: DecodedImage) -> Option<DecodedImage> {
        // Gated on CAPTURE, not `enabled`: a poster selection's tile is retained
        // even before the panel is opened. The callers that would cost real work
        // for an unopened strip (the photo byproduct hook, fill scheduling) check
        // `enabled` themselves.
        if !self.capture {
            return None;
        }
        // A resident Full-tier thumb never regresses; skip the queue slot. A
        // preview-tier entry is worth upgrading when a real decode comes through.
        if self.cache.tier(item) == Some(ThumbTier::Full)
            && !img.is_preview
            && !self.cache.is_stale(item)
        {
            // Re-deriving an identical full is wasted work UNLESS pixels changed
            // (rotation-save re-decode) — those arrive after a cache clear, or mark
            // the tile stale (a new model colour), so the tier check is safe here.
            return None;
        }
        if img.format == PixelFormat::Nv12 {
            return None;
        }
        let tx = self.tx.as_ref()?;
        let gen = self.cache.deck_gen();
        let seq = self.next_seq;
        let job = DeriveJob {
            deck_gen: gen,
            seq,
            item,
            img,
        };
        match tx.try_send(job) {
            Ok(()) => {
                self.next_seq += 1;
                self.in_flight += 1;
                self.pending.insert((gen, item));
                None
            }
            Err(TrySendError::Full(job)) => Some(job.img),
            Err(TrySendError::Disconnected(_)) => None,
        }
    }

    /// Whether `item` has an accepted offer in the derive queue **for the current
    /// generation** — the fill planner's "already on its way" check. A stale
    /// generation's marker never counts (its result will be rejected on landing).
    pub fn pending_now(&self, item: usize) -> bool {
        self.pending.contains(&(self.cache.deck_gen(), item))
            || self.waiting.iter().any(|w| w.0 == item)
    }

    /// Drain finished derives into the cache. Returns true when anything landed
    /// (the caller re-signals the shell). Stale deck generations are discarded —
    /// a result derived before a rebuild can never install under a new index.
    pub fn poll(&mut self, current: usize) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut changed = false;
        let mut landed = Vec::new();
        while let Ok(r) = rx.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            // Derived from pixels a refresh has since outdated: drop it, and leave the
            // markers alone — the refresh retired this offer's, so any left are the
            // replacement's.
            if self.fence.get(&r.item).is_some_and(|&f| r.seq < f) {
                continue;
            }
            // Generation-scoped retirement (#119, Codex r2 h2): a late stale result
            // retires only ITS OWN generation's marker, never the replacement's.
            self.pending.remove(&(r.deck_gen, r.item));
            landed.push(r);
        }
        self.offer_waiting();
        let demand = self.demand(current);
        for r in landed {
            if r.deck_gen != self.cache.deck_gen() {
                continue; // pre-rebuild pixels — never under a new index
            }
            let tier = if r.thumb.is_preview {
                ThumbTier::Preview
            } else {
                ThumbTier::Full
            };
            let bytes = r.thumb.pixels.len() as u64;
            let px = ThumbPixels {
                rgba: r.thumb.pixels,
                pages: r.thumb.pages,
                orig_w: r.thumb.orig_width,
                orig_h: r.thumb.orig_height,
                codec: r.thumb.codec,
            };
            if self.cache.insert(
                r.item,
                tier,
                r.thumb.width,
                r.thumb.height,
                bytes,
                px,
                &demand,
            ) == InsertOutcome::Stored
            {
                changed = true;
                if let Some((t0, n)) = self.diag.as_mut() {
                    *n += 1;
                    let (count, ms) = (*n, t0.elapsed().as_millis());
                    // The first tile is the headline number: everything before it is a
                    // blank strip. Then every 10th, so a 64-tile fill is ~7 lines.
                    if count == 1 || count % 10 == 0 {
                        eprintln!("[thumb-diag] tile #{count} at {ms} ms");
                    }
                }
            }
        }
        changed
    }

    /// Deck rebuilt / item deleted: indices are reassigned — drop everything
    /// (the v1 rule; in-flight derives are fenced by the deck generation).
    /// The generation bump itself is [`invalidate_content`](Self::invalidate_content)'s
    /// job (its caller runs on every content boundary); this adds the view-state
    /// reset that only makes sense when indices were reassigned.
    pub fn clear_deck(&mut self) {
        self.invalidate_content();
        self.viewport = None;
        self.list = None;
        self.pending_scroll = None;
    }

    /// A content boundary (#119): pixels behind one or more indices changed — a
    /// save-rotation as much as a deck rebuild. Advance the derive fence (the cache
    /// generation) so in-flight derives from pre-change pixels are rejected on
    /// landing, and drop the tiles so the strip re-derives. Deliberately preserves
    /// the strip's viewport / follow / pending-scroll state: a save-rotation must
    /// not yank the panel (correctness over cache retention — a wrong-pixels tile
    /// is a lie; a refill is cheap and rare).
    pub fn invalidate_content(&mut self) {
        self.cache.clear();
        self.failed.clear();
        self.away.clear();
        self.pending.clear();
        self.waiting.clear();
        self.planned = None;
        self.fence.clear(); // the generation bump fences everything in flight now
    }

    /// The photo is gone, and its place in the deck isn't yet: drop its tile, and don't make another.
    pub fn forget(&mut self, item: usize) {
        self.refresh_where(|i| i == item); // what's being made right now, too
        self.cache.remove(item);
        self.failed.insert(item);
    }

    /// The pixels behind the items matching `pred` changed without the deck changing (a new
    /// 3D model colour re-renders every model, and no photo). Their tiles stay on show until
    /// re-derived but are planned for a refill, and a derive already under way from the old
    /// pixels is dropped when it lands. Everything else is untouched.
    pub fn refresh_where(&mut self, pred: impl Fn(usize) -> bool) {
        let stale: Vec<usize> = self
            .cache
            .items()
            .chain(self.pending.iter().map(|&(_, item)| item))
            .filter(|&item| pred(item))
            .collect();
        for item in stale {
            self.cache.mark_stale(item);
            self.fence.insert(item, self.next_seq);
        }
        self.pending.retain(|&(_, item)| !pred(item));
        self.waiting.retain(|w| !pred(w.0));
        self.planned = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> DecodedImage {
        DecodedImage {
            width: w,
            height: h,
            orig_width: w,
            orig_height: h,
            codec: "test",
            format: PixelFormat::Rgba8,
            pixels: vec![128; (w * h * 4) as usize],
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

    fn poll_until(t: &mut Thumbs, current: usize) -> bool {
        for _ in 0..200 {
            if t.poll(current) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn disabled_thumbs_cost_nothing_and_capture_nothing() {
        let mut t = Thumbs::default();
        t.offer(0, img(100, 100));
        assert!(!t.working());
        assert!(!t.poll(0));
        assert_eq!(t.cache.len(), 0);
    }

    #[test]
    fn offer_derives_off_thread_and_lands_in_cache() {
        let mut t = Thumbs::default();
        t.enable();
        t.offer(3, img(2048, 1024));
        assert!(poll_until(&mut t, 3), "derive lands");
        let e = t.cache.get(3).expect("cached");
        assert_eq!(e.tier, ThumbTier::Full);
        assert_eq!((e.w, e.h), (512, 256));
        assert_eq!(e.payload.orig_w, 2048, "true source dims preserved");
        assert_eq!(e.bytes, 512 * 256 * 4);
    }

    #[test]
    fn stale_deck_generation_is_discarded() {
        let mut t = Thumbs::default();
        t.enable();
        t.offer(3, img(256, 256));
        t.clear_deck(); // rebuild: bump the generation while the derive is in flight
                        // Give the derive time to land, then poll — nothing may install.
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!t.poll(3));
        assert_eq!(t.cache.len(), 0, "pre-rebuild pixels never install");
    }

    #[test]
    fn full_tier_offers_are_not_requeued() {
        let mut t = Thumbs::default();
        t.enable();
        t.offer(1, img(64, 64));
        assert!(poll_until(&mut t, 1));
        let gen0 = t.cache.get(1).unwrap().gen;
        // A second full for the same item is skipped at the offer.
        t.offer(1, img(64, 64));
        std::thread::sleep(std::time::Duration::from_millis(50));
        t.poll(1);
        assert_eq!(t.cache.get(1).unwrap().gen, gen0, "no re-derive");
    }

    /// #119 (Codex r1 f6): a single-item content change (save-rotation) advances the
    /// derive fence — in-flight pre-change pixels are rejected on landing — while the
    /// strip's view state survives (the panel must not get yanked).
    #[test]
    fn invalidate_content_fences_in_flight_derives_but_keeps_view_state() {
        let mut t = Thumbs::default();
        t.enable();
        t.viewport = Some(((0, 5), (0, 8)));
        t.pending_scroll = Some(ScrollTo { item: 2, gen: 7 });
        t.offer(3, img(256, 256));
        t.invalidate_content(); // the rotation saved while the derive was in flight
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!t.poll(3));
        assert_eq!(t.cache.len(), 0, "pre-change pixels never install");
        assert_eq!(
            t.viewport,
            Some(((0, 5), (0, 8))),
            "the strip's viewport survives a content edit"
        );
        assert_eq!(
            t.pending_scroll.map(|c| (c.item, c.gen)),
            Some((2, 7)),
            "an unpulled scroll command survives too — only clear_deck resets view state"
        );
        assert!(!t.pending_now(3), "the old generation's marker is gone");
    }

    /// #119 (Codex r2 h2): `pending` is keyed by (generation, item) — a LATE stale result
    /// retires only its own generation's marker, never the replacement derive's. (An
    /// item-only key let the stale arrival erase the replacement's marker, re-triggering
    /// the poster walk the marker guards against.)
    #[test]
    fn a_late_stale_result_cannot_erase_the_replacement_marker() {
        // The mechanism, pinned structurally on the real removal shape:
        let mut t = Thumbs::default();
        t.pending.insert((0, 9)); // the stale generation's marker
        t.pending.insert((1, 9)); // the replacement's
        t.pending.remove(&(0, 9)); // what `poll` does when the late gen-0 result lands
        assert!(
            t.pending.contains(&(1, 9)),
            "the replacement's marker survives the stale retirement"
        );

        // And end-to-end through the real derive thread: the gen-1 replacement lands
        // even though a stale gen-0 derive for the same item was still in flight.
        let mut t = Thumbs::default();
        t.enable();
        t.offer(3, img(2048, 2048)); // gen-0 derive
        t.invalidate_content(); // gen 1
        t.offer(3, img(64, 64)); // the replacement
        assert!(t.pending_now(3), "the replacement's marker is up");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while t.working() && std::time::Instant::now() < deadline {
            t.poll(3);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            t.cache.tier(3),
            Some(ThumbTier::Full),
            "the replacement landed; the stale result installed nothing"
        );
        assert!(!t.pending_now(3), "and retired its own marker");
    }

    /// A new 3D model colour re-renders the models and nothing else: their tiles stay on
    /// show until fresh pixels land, a derive already under way from the old pixels never
    /// installs, and a photo's tile is untouched.
    #[test]
    fn refreshing_items_keeps_their_tiles_until_fresh_pixels_land() {
        let solid = |v: u8| {
            let mut i = img(64, 64);
            i.pixels.fill(v);
            i
        };
        let settle = |t: &mut Thumbs| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while t.working() && std::time::Instant::now() < deadline {
                t.poll(0);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let mut t = Thumbs::default();
        t.enable();
        t.offer(1, solid(10)); // a model, old colour
        t.offer(2, solid(10)); // a photo
        settle(&mut t);
        let photo = t.cache.get(2).unwrap().gen;
        t.offer(3, solid(10)); // another model, its old-colour derive still under way
        let is_model = |i: usize| i != 2;

        t.refresh_where(is_model);

        assert!(t.cache.is_stale(1), "due a refill");
        assert_eq!(
            t.cache.get(1).unwrap().payload.rgba[0],
            10,
            "but still shown"
        );
        assert!(
            !t.pending_now(3),
            "the old derive no longer counts as on its way"
        );
        t.offer(1, solid(200)); // the new colour, despite a Full tile being cached
        t.offer(3, solid(200));
        settle(&mut t);
        for item in [1, 3] {
            let e = t.cache.get(item).expect("tile");
            assert_eq!(e.payload.rgba[0], 200, "item {item} shows the new colour");
            assert!(!e.stale);
        }
        assert_eq!(
            t.cache.get(2).unwrap().gen,
            photo,
            "the photo's tile is untouched"
        );
    }

    #[test]
    fn preview_offers_upgrade_when_the_full_arrives() {
        let mut t = Thumbs::default();
        t.enable();
        let mut prev = img(160, 120);
        prev.is_preview = true;
        t.offer(2, prev);
        assert!(poll_until(&mut t, 2));
        assert_eq!(t.cache.tier(2), Some(ThumbTier::Preview));
        t.offer(2, img(1024, 768));
        assert!(poll_until(&mut t, 2));
        assert_eq!(t.cache.tier(2), Some(ThumbTier::Full));
    }

    /// Tiles from the last place someone scrolled to are still waiting when they stop at a new one,
    /// so there's no room to plan for it yet.
    #[test]
    fn filling_goes_on_when_there_is_room_again() {
        let mut t = Thumbs::default();
        t.enable();
        t.viewport = Some(((100, 140), (100, 140)));
        assert!(t.plan_again(500, false, |_| false), "a new place");
        assert!(!t.plan_again(500, false, |_| false), "nothing has moved");
        for i in 0..20 {
            t.waiting.push_back((i, img(8, 8)));
        }
        assert!(
            !t.plan_again(500, false, |_| false),
            "there's more to do, not less"
        );
        t.waiting.clear();
        t.failed.extend(100..104);
        assert!(
            !t.plan_again(500, false, |_| false),
            "a few aren't worth a plan"
        );
        t.failed.extend(104..112);
        assert!(t.plan_again(500, false, |_| false), "half a batch is");
        assert!(!t.plan_again(500, false, |i| i < 120), "eight more");
        assert!(t.plan_again(500, false, |i| i < 124), "twelve more");
        assert!(!t.plan_again(500, false, |_| true), "nothing left to do");
        t.viewport = Some(((100, 900), (100, 900)));
        assert!(
            t.plan_again(500, false, |_| false),
            "and past the end is no photo"
        );
        t.enabled = false;
        t.viewport = Some(((0, 5), (0, 5)));
        assert!(
            !t.plan_again(500, false, |_| false),
            "the strip was never opened"
        );
    }

    /// A tile in the old colour is still up, and has to be made again like a missing one.
    #[test]
    fn filling_goes_on_for_tiles_that_are_out_of_date() {
        let mut t = Thumbs::default();
        t.enable();
        t.viewport = Some(((0, 39), (0, 39)));
        for i in 0..40 {
            t.offer_tile(i, img(8, 8));
        }
        while t.working() {
            t.poll(0);
        }
        assert!(!t.plan_again(500, false, |_| false), "all there");
        t.refresh_where(|_| true);
        assert!(t.plan_again(500, false, |_| false));
        for i in 0..24 {
            t.offer_tile(i, img(8, 8));
        }
        while t.working() {
            t.poll(0);
        }
        assert!(t.plan_again(500, false, |_| false), "sixteen to go");
    }

    /// A cache that can't hold the tiles in view must not have them made for ever.
    #[test]
    fn filling_ends_when_the_cache_is_too_small() {
        let mut t = Thumbs::default();
        t.enable();
        t.cache = ThumbCache::new(1);
        t.viewport = Some(((0, 40), (0, 40)));
        let mut plans = 0;
        for round in 0..1000 {
            plans += usize::from(t.plan_again(500, false, |_| false));
            t.offer_tile(round % 41, img(8, 8));
            while t.working() {
                t.poll(0);
            }
        }
        assert!(plans < 50, "{plans}");
    }
}
