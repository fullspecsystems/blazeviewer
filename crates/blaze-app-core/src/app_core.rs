//! [`AppCore`] — the orchestration state the shell drives (NS0 step 5, ADR-021).
//!
//! The winit `App` god-object is being split into this platform-neutral core (the
//! orchestration state + logic) and a thin shell (`WinitShell` now, an AppKit host later)
//! that owns the window / menu / dialog surface and translates its events into
//! [`CoreEvent`](crate::CoreEvent)s / drains [`CoreEffect`](crate::CoreEffect)s.
//!
//! Filled **incrementally**: each step-5 increment relocates one low-coupling field group
//! off the shell into `AppCore` (reached as `self.core.*`) and stays green. First in: the
//! held-key + input-modifier + self-paced-advance **timing** state — already shell-neutral
//! (`BlazeKey`/`Action`/`Modifiers`/`Slideshow` + `std`), so it needs no engine-crate deps.
//! Nav/prefetch/decode/residency, the renderer (`Box<dyn Renderer>`), and the
//! `handle(CoreEvent)` dispatch follow (see the step-5 increment order in the brief).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use blaze_core::{Playlist, ResidentRing};
use blaze_decode::FitBox;
use blaze_hud::hud::Hud;
use blaze_render::{Insets, Renderer, Rotation, ViewTransform};
use blaze_source::ItemSource;

use crate::animation::{AnimDecode, AnimStream, Playback, Prepared};
use crate::contract::CoreEffect;
use crate::decode_pool::{DecodePool, Outcome};
use crate::keymap::Keymap;
use crate::launch::LaunchOverrides;
use crate::metrics::StageTimes;
use crate::overlay::{Panels, Toast, TreePanel};
use crate::settings::Settings;
use crate::{Action, BlazeKey, Modifiers, PhotoMeta, Slideshow};

/// How many photos a deck has in each folder (`disk_counts`), and which deck that was. A deck that's still being
/// searched only grows at its end, so the first `items` are counted already.
pub struct FolderCounts {
    pub root: PathBuf,
    /// Its [`details_gen`](AppCore::details_gen).
    pub deck: u64,
    pub items: usize,
    pub map: Arc<HashMap<PathBuf, u64>>,
}

/// The [`FsTree`](crate::fs_tree::FsTree)'s off-thread `read_dir` plumbing: the channel a
/// short-lived worker sends `(folder, subfolders)` back on (polled by `tick`) and the set
/// of folders whose read is in flight (so we don't re-kick). The `read_dir` runs off the
/// event loop so a dead share can't freeze a chevron. (The tree re-roots when the current
/// folder falls outside its root — no stored basis needed.)
pub struct FsTreeIo {
    pub tx: std::sync::mpsc::Sender<(PathBuf, Vec<crate::folder_tree::DiskTarget>)>,
    pub rx: Receiver<(PathBuf, Vec<crate::folder_tree::DiskTarget>)>,
    pub pending: HashSet<PathBuf>,
    /// When the last one was asked for.
    pub asked: Option<Instant>,
    /// The tree's shape when it was last looked through for folders to read. 0: never.
    pub looked_at: u64,
    /// The open folders whose turn hasn't come, in that order.
    pub waiting: Vec<PathBuf>,
}

impl Default for FsTreeIo {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        FsTreeIo {
            tx,
            rx,
            pending: HashSet::new(),
            asked: None,
            looked_at: 0,
            waiting: Vec::new(),
        }
    }
}

/// An archive deck's scoping state: the full source as opened, and the
/// forward-slashed internal-folder prefix the deck is currently scoped to
/// (`""` = the whole archive). The ⇧F tree's archive rows and the Go commands
/// re-scope by wrapping `full` in a `blaze_source::ScopedSource` — never by
/// re-opening the archive file.
#[derive(Clone)]
pub struct ArchiveScope {
    pub full: Arc<dyn ItemSource>,
    pub prefix: String,
}

/// The temporary playback bar shares the info line. Only a timed reveal
/// needs a wake. A held bar can stay visible even while playback is paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoOsd {
    Until(Instant),
    Held,
}

/// A PDF opened from inside an archive, and the archive deck it came from, so `Alt+Up` can
/// put that deck back from RAM: no reopening, no second password prompt. Set when `P` asks to
/// open the entry, kept while its pages are the deck, and dropped by any other deck install.
pub struct ArchivePdf {
    /// `<archive>/<entry path>`: the open's identity through the shell's password round trip,
    /// and the page deck's container. Never a real file, because its parent is the archive.
    pub path: PathBuf,
    /// The archive deck (whole or scoped) and the entry's index in it. The open reads the
    /// entry's bytes from here, in RAM: a PDF inside an archive is never written to disk.
    pub deck: Arc<dyn ItemSource>,
    pub item: usize,
    pub root: PathBuf,
    pub scope: Option<ArchiveScope>,
    /// The PDF's pages are the deck now, so `Alt+Up` returns to `deck`.
    pub entered: bool,
}

/// A navigation move: forward (`space`/`→`), backward (`backspace`/`←`), a
/// precomputed-random jump (`enter`), or a step back through the random walk
/// (`shift+enter`). All are gated + self-paced + prefetchable the same way (random
/// walks a known shuffle order, so its next/prior targets are knowable — see
/// `blaze_core::ShuffleOrder`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Forward,
    Backward,
    Random,
    RandomPrev,
}

/// The surface geometry the core needs for overlay sizing + hit-testing (NS0 5.5 / Phase
/// 0.4): the window's inner size in physical pixels and its DPI scale factor. **Core-owned
/// display state** — the shell updates it on `Resized` / `ScaleFactorChanged` / `resumed`, so
/// orchestration methods never read `window.inner_size()` / `window.scale_factor()` directly
/// (which is what let the HUD-build + hit-rect methods move off the shell).
#[derive(Clone, Copy)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
}

/// A film out of an archive for the player: for which session, its name and its bytes. Empty: it couldn't be read.
pub type ReadFilm = (crate::video::VideoSessionId, String, Arc<Vec<u8>>);

/// Where quitting stands while files are still being sorted or exported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuitWait {
    #[default]
    No,
    /// Asked to quit. It happens once they're done.
    Yes,
    /// It was going to, but one failed, or the person opened something.
    CalledOff,
}

/// The files the open permanent-delete question names. Yes deletes these and nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDelete {
    pub path: PathBuf,
    /// The Live Photo's movie, when the question named one, as it was then.
    pub movie: Option<(PathBuf, Option<crate::file_stamp::FileStamp>)>,
    /// The photo as it was when the question was asked.
    pub stamp: Option<crate::file_stamp::FileStamp>,
}

/// The platform-neutral orchestration state the shell drives. Grows as step 5 relocates
/// field groups off the winit shell; the shell holds one `AppCore` and reaches its state
/// through `self.core.*` (fields are `pub` during the incremental move — they collapse
/// behind `handle(CoreEvent)` / accessors once the split is complete).
/// What the shells draw over the letterbox when an **archive door** is presented
/// (task #105) — its artwork, its name, and the key that opens it.
///
/// A door's frame is a 1×1 transparent sentinel, so this card is an archive's entire
/// on-screen presence: it is chrome, not a picture, and rendering it through the photo
/// pipeline is what produced a 12× upscaled glyph, a photo-sized ring slot for an icon,
/// an invented grey backdrop, and a 2.1× magnification, in that order.
///
/// **Semantic fields only.** The artwork is *not* here — it would mean cloning ~4 MiB per
/// snapshot, and per FFI pump on macOS. Each shell uploads
/// [`engine::door_artwork`](crate::engine::door_artwork) into one cached texture instead.
///
/// Mirrors `ScanPill`: a pure snapshot the shell copies out of the core, borrowing
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoorCard {
    /// The archive's file name, e.g. `wedding-photos.zip`. **Full** — the shell elides it
    /// to fit (middle ellipsis, keeping the extension) and keeps the whole thing for
    /// hover / accessibility.
    pub name: String,
    /// The card's heading, e.g. `ZIP Archive` — from `ArchiveKind::name()`. Title Case,
    /// like every other heading in the chrome.
    pub format: String,
    /// The Open shortcut, from the live keymap. Never hard-code `P`: it is rebindable.
    pub shortcut: String,
    /// How large the file is, "1.8 GB". Empty when nobody has said so yet.
    pub size: String,
    /// What's in it, as far as that's known (task #419).
    pub contents: crate::app_core_impl::archive_look::Contents,
}

/// One item's memoized Details data (task #98).
///
/// Replaces the old `(u64, Vec<(String, String)>)` tuple. Two reasons, beyond the
/// obvious readability of a named field:
///
/// 1. The tuple's first element was **file size**, while the field's doc comment called
///    it `mtime` — a mismatch that survived precisely because a bare `u64` in a tuple
///    can't be wrong out loud.
/// 2. The track catalog needed somewhere to live, and a *parallel* `media_tracks` map
///    keyed by the same item would be a second source of truth to keep in sync (and to
///    forget to evict). One entry, one lifetime, one eviction.
#[derive(Debug, Clone, Default)]
pub struct ItemDetails {
    /// Exact byte size (from a stat, or the archive directory's hint for an entry).
    pub size: u64,
    /// The EXIF / basic-fact rows, as label→value pairs.
    pub fields: Vec<(String, String)>,
    /// The video's audio/subtitle tracks. `None` for stills, and for a video whose
    /// probe hasn't run or failed — which is *not* the same as "no tracks", hence the
    /// catalog's own [`blaze_decode::TrackCompleteness`] once it is `Some`.
    pub media: Option<blaze_decode::MediaTrackCatalog>,
    /// Display dimensions (after rotation) and codec of the video stream.
    /// A disc's library artwork can have a completely different format.
    pub video_format: Option<(u32, u32, &'static str)>,
    /// The basic probe's audio-presence fact, **independent of the catalog**. This is
    /// what lets a backend that can't enumerate tracks still say something true
    /// ("Present — details unavailable" vs "No"). Deriving it from the catalog instead
    /// would be circular: an un-enumerable set is empty either way, so the answer would
    /// always be whatever the emptiness happened to imply. `None` = not probed.
    pub has_audio: Option<bool>,
    /// How far the (async, video-only) container probe got. Stills are born `Ready`.
    pub probe_state: crate::media_details::ProbeState,
    /// The video carries a Dolby Vision stream whose base layer is NOT watchable
    /// on its own (`bl_signal_compatibility_id == 0` — Profile 5's IPTPQc2): the
    /// Session route renders it with visibly wrong color, so playback warns once
    /// (macos-video-smoothness §2). Compat-id 1/2/4 content degrades cleanly and
    /// stays `false`.
    pub dovi_incompatible: bool,
    /// The video's Dolby Vision configuration, when the probe found one. On
    /// Windows it feeds `blaze_decode::HevcRoute`, which picks the decoder.
    pub dovi: Option<blaze_decode::DoviSummary>,
    /// How this image was generated, when it says so (task #137) — a ComfyUI or
    /// Automatic1111 recipe read out of the file's text chunks. `None` for the
    /// overwhelming majority of images, and always for videos and archive doors,
    /// which never carry one.
    ///
    /// Only the *parsed* facts are kept, never the raw payload: the 24 KB
    /// workflow graph a single ComfyUI PNG carries would cost ~140 MB across a
    /// 5,000-image deck in this unbudgeted per-deck map, for something almost
    /// never read. The copy command re-reads the file instead.
    pub gen: Option<crate::genmeta::GenerationMeta>,
    /// What there is to say about an audio file (task #179), in place of `fields`.
    pub track: Option<crate::track_details::Track>,
    /// Which version of its file this is about. `None` for what can't change while it's open, as in an archive.
    pub from: Option<crate::media_details::Origin>,
    /// Only the beginning of a very large file was read, and it may have more to say.
    pub partial: bool,
    /// The Mac's own few facts about a film in an archive, without its tracks. Its file has more to say, and is asked once.
    pub brief: bool,
}

impl ItemDetails {
    /// A still's entry: read synchronously, so it is complete the moment it exists.
    pub fn ready(size: u64, fields: Vec<(String, String)>) -> Self {
        ItemDetails {
            size,
            fields,
            media: None,
            video_format: None,
            has_audio: None,
            probe_state: crate::media_details::ProbeState::Ready,
            dovi_incompatible: false,
            dovi: None,
            gen: None,
            track: None,
            from: None,
            partial: false,
            brief: false,
        }
    }

    /// What this takes in memory. Not to the byte, but never much less.
    pub fn bytes(&self) -> usize {
        use crate::panels::DetailRow::*;
        fn text<'a>(all: impl IntoIterator<Item = &'a String>) -> usize {
            all.into_iter().map(|s| s.capacity()).sum()
        }
        fn pairs(all: &Vec<(String, String)>) -> usize {
            let each = |(a, b): &(String, String)| a.capacity() + b.capacity();
            all.capacity() * std::mem::size_of::<(String, String)>()
                + all.iter().map(each).sum::<usize>()
        }
        fn list<T>(all: &[T], text: impl Fn(&T) -> usize) -> usize {
            std::mem::size_of_val(all) + all.iter().map(text).sum::<usize>()
        }
        let gen = self.gen.as_ref().map_or(0, |g| {
            let prompts = [&g.positive, &g.negative].into_iter().flatten();
            let prompts = prompts.map(|p| text(&p.text)).sum::<usize>();
            prompts
                + text(&g.model)
                + pairs(&g.loras)
                + pairs(&g.params)
                + list(&g.passes, |s| s.capacity())
        });
        let media = self.media.as_ref().map_or(0, |m| {
            let tracks = m.audio.tracks.iter().chain(&m.subtitles.tracks);
            let track = |t: &blaze_decode::MediaTrack| {
                // With its place in the file, and its entry in the list of those.
                std::mem::size_of_val(t)
                    + 512
                    + text(&t.language)
                    + text(&t.title)
                    + t.codec_raw.capacity()
                    + t.codec.capacity()
            };
            tracks.map(track).sum::<usize>() + list(&m.chapters, |c| c.title.capacity())
        });
        let track = self.track.as_ref().map_or(0, |t| {
            let row = |r: &crate::panels::DetailRow| match r {
                Span { text, .. } | Section { text, .. } | Body { text } => text.capacity(),
                Pair { label, value } => label.capacity() + value.capacity(),
                Note { label, text } => label.capacity() + text.capacity(),
                Chapter { time, title, .. } => time.capacity() + title.capacity(),
            };
            let facts = t.facts.as_ref().map_or(0, |f| {
                // A module's list of names, which its rows show as well.
                let module = f.module.as_ref().map_or(0, |m| {
                    let names = m.instruments.iter().chain(&m.samples);
                    names.map(|n| 24 + n.capacity()).sum::<usize>() + m.message.capacity()
                });
                module + list(&f.chapters, |c| c.title.capacity())
            });
            list(&t.rows, row)
                + facts
                + list(&t.chapters, |c| c.title.capacity())
                + std::mem::size_of_val(&t.pictured[..])
        });
        std::mem::size_of::<Self>() + pairs(&self.fields) + gen + media + track
    }

    /// Whether a photo or a song still says what it did. (A film's tracks aren't compared.)
    pub fn says_the_same(&self, other: &ItemDetails) -> bool {
        let rows = |d: &ItemDetails| d.track.as_ref().map(|t| t.rows.clone());
        self.probe_state == other.probe_state
            && self.size == other.size
            && self.fields == other.fields
            && self.gen == other.gen
            && rows(self) == rows(other)
    }

    /// How big the file is, as far as anybody knows. One that can't be read may not say.
    pub fn file_size(&self) -> Option<u64> {
        let unread = self.probe_state == crate::media_details::ProbeState::Failed;
        Some(self.size).filter(|&n| n > 0 || !unread)
    }

    /// Attach generation metadata to a still's entry.
    pub fn with_gen(mut self, gen: Option<crate::genmeta::GenerationMeta>) -> Self {
        self.gen = gen;
        self
    }

    /// The placeholder a video's cold miss records while its worker probes. Its presence
    /// is also what stops a second worker being spawned for the same item.
    pub fn loading() -> Self {
        ItemDetails {
            probe_state: crate::media_details::ProbeState::Loading,
            ..Default::default()
        }
    }
}

/// The lingering-preview watchdog's arming state (see [`AppCore::preview_watchdog`]).
#[derive(Clone, Copy, Debug)]
pub struct PreviewWatchdog {
    /// The displayed item being tracked.
    pub item: usize,
    /// When it was first seen displayed as a resident preview.
    pub since: Instant,
    /// Whether the deadline has passed (the `sharpen_now` held-nav override is active).
    /// Recorded as state so the fire is also a one-shot edge the tick can use to force a
    /// prefetch re-issue.
    pub fired: bool,
    /// Fires spent on this photo without navigating away: a full-decode ERROR after a fire
    /// re-arms the watchdog (`rearm_watchdog_after_error`) so a transient error still
    /// converges, and this bounds that to
    /// [`MAX_WATCHDOG_RETRIES`](crate::engine::MAX_WATCHDOG_RETRIES) attempts per visit —
    /// a permanently corrupt full can't retry forever. Navigating away and back arms fresh.
    pub retries: u8,
}

/// #123 fix 2: the core-side identity of one renderer-stashed Fit texture (the
/// geometry-pair stash). Presentable iff EVERY field matches the live state — the #119
/// exactness rule: the fit box alone is not the effective decode geometry (the top inset
/// and the quarter-turn rotation parity fold in, `derive_fit_box`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitStash {
    pub item: usize,
    pub content_gen: u64,
    /// The exact fit box the texture was decoded for (physical px).
    pub fit: FitBox,
    /// The insets in effect when it was produced.
    pub insets: Insets,
    /// Whether a quarter-turn session rotation (R90/R270) was in effect.
    pub quarter_turned: bool,
    /// The texture's VRAM charge (drives `ResidentRing::set_external_bytes`).
    pub bytes: u64,
}

/// Eased scroll-zoom state. A line-precise zoom arrives in coarse notches (each a ~10%
/// `LineDelta` step): a mouse wheel's Ctrl+scroll (or any scroll with the Zoom setting) on every
/// platform, and on Windows the Ctrl+wheel steps an older non-precision touchpad's driver sends
/// for a pinch. (A precision touchpad's pinch used to as well; since task #158 it comes through
/// Direct Manipulation as a smooth `Pinch` and never eases.) An instant per-notch zoom visibly
/// stairsteps. Instead of applying each notch immediately,
/// `queue_zoom_ease` accumulates an absolute `target` zoom + the cursor `anchor`,
/// and `apply_zoom_ease` (per tick) glides `view.zoom` toward it — smoothing the
/// steps into a ramp. Cleared when it reaches the target. `None` = no ease in
/// flight. A pixel-precise trackpad swipe (macOS) is already fine-grained and
/// zooms instantly; only the coarse `LineDelta` path eases. Toggle off for an
/// A/B feel comparison with `PB_EASE_ZOOM=0`.
#[derive(Debug, Clone, Copy)]
pub struct ZoomEase {
    /// Absolute zoom the ease is converging on (already clamped to the view range).
    pub target: f32,
    /// Screen-space point kept fixed across the glide (the cursor when the notch landed).
    pub anchor: [f32; 2],
    /// The last tick the ease advanced, for a frame-rate-independent `dt`.
    pub last: Option<Instant>,
}

/// A pan glide continuing after a touch flick — the pan twin of [`ZoomEase`].
///
/// Windows contributes nothing here: the shell's window is registered for native touch, so
/// the OS runs no gesture arbitration and produces no momentum of its own. macOS is the
/// opposite — it keeps emitting scroll events right through the momentum phase — so this is
/// deliberately **touch-only** and must never be fed from `Scroll`, or a Mac trackpad would
/// decelerate twice. The decay rate is borrowed from UIKit so both platforms *feel* alike
/// even though only one of them is hand-rolled. Toggle off with `PB_PAN_INERTIA=0`.
#[derive(Debug, Clone, Copy)]
pub struct PanInertia {
    /// Horizontal velocity in physical px/sec, decaying each tick.
    pub vx: f32,
    /// Vertical velocity in physical px/sec, decaying each tick.
    pub vy: f32,
    /// The last tick the glide advanced, for a frame-rate-independent `dt`.
    pub last: Option<Instant>,
}

/// A zoom glide continuing after a pinch is released — the zoom twin of [`PanInertia`].
///
/// Unlike the pan glide this matches **no** platform convention: iOS and macOS both stop a
/// pinch dead on lift (they rubber-band at the limits, but never glide). It exists to be
/// A/B'd by feel — `PB_ZOOM_INERTIA=0` restores the conventional stop-dead behaviour.
#[derive(Debug, Clone, Copy)]
pub struct ZoomInertia {
    /// Zoom velocity in **log space** (e-folds per second). Zoom is multiplicative, so a
    /// linear velocity would tear away at high zoom and crawl at low.
    pub v_log: f32,
    /// Screen-space point kept fixed across the glide (the finger midpoint at release).
    pub anchor: [f32; 2],
    /// The last tick the glide advanced, for a frame-rate-independent `dt`.
    pub last: Option<Instant>,
}

/// RAW photos have two pictures (task #459).
#[derive(Default)]
pub struct RawPhotos {
    /// Those that were decoded before this look generation show the other one.
    pub stills: u64,
    /// Somebody knows that Blaze can't develop all of them. Once is enough for each time that they're wanted.
    pub told: bool,
    /// Both pictures of the photo on the screen, ready for the switch.
    pub(crate) both: Option<crate::app_core_impl::raw_look::Both>,
    /// How many workers make them. One that nobody waits for any more isn't stopped halfway, and another one waits for it.
    pub(crate) makers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// This photo is zoomed in, and its full size still shows the other picture.
    pub(crate) zoomed: Option<usize>,
    /// Somebody has gone to the other picture of this photo, and it isn't there yet.
    pub(crate) swapped: Option<usize>,
    /// Files are kept for it ([`crate::raw_files`]).
    pub(crate) files: bool,
}

pub struct AppCore {
    /// The injected wall-clock "now" for this event/tick — **the core never calls
    /// `Instant::now()`** (NS0 5.5 / Phase 0.3). The shell stamps it at each event-loop entry
    /// (and `CoreEvent::Tick` carries the same instant), so all timing within one event uses a
    /// single consistent instant and unit tests can drive time deterministically.
    pub now: Instant,
    /// Surface geometry (physical size + DPI scale) for overlay sizing / hit-testing, kept
    /// current by the shell (NS0 5.5 / Phase 0.4) so the core never reads the window directly.
    pub viewport: Viewport,
    /// Physical keys currently held → the [`Action`] each resolved to at press time (the
    /// hold-to-blaze / continuous-action set). OS key-repeat is ignored; focus loss clears it.
    pub held: HashMap<BlazeKey, Action>,
    /// A nav action held by the **pointer** (a toolbar nav/random button pressed and held) —
    /// a second, single-slot source of hold-to-blaze alongside the keyboard's `held` map, so a
    /// mouse user can "blaze" by holding the ‹ › / shuffle button exactly like holding Space.
    /// `held_nav()` considers it; focus loss clears it (mouse-up normally does).
    pub pointer_nav: Option<Action>,
    /// When the current on-screen frame was presented — the anchor for the self-paced
    /// advance interval and the slideshow dwell deadline.
    pub last_present: Option<Instant>,
    /// The advance cadence cap (one frame per this interval), seeded to the monitor refresh.
    pub frame_interval: Duration,
    /// When the current nav key-hold began (drives the accelerating hold-to-blaze ramp).
    pub hold_start: Option<Instant>,
    /// The tap-vs-hold delay before a held nav key starts blazing.
    pub initial_delay: Duration,
    /// Slideshow state (on/off + dwell interval).
    pub slideshow: Slideshow,
    /// The current keyboard modifier state (the shell-neutral mirror of the OS modifiers).
    pub mods: Modifiers,
    /// Briefly guards Esc-to-quit after a modal (picker / dialog) closes, so its stray Esc
    /// leak can't also quit the app.
    pub esc_guard_until: Option<Instant>,
    /// The Mac's own full screen, which only the host can see, with the shortcut that leaves it
    /// as the View menu shows it. Quick Full Screen is `!windowed`.
    pub native_fullscreen: Option<String>,
    /// Whether preference changes made as a side effect of normal use (the remembered
    /// `last_folder`) may be written to the real `settings.toml`. `true` on a live host
    /// (`new_host` / the winit shell), `false` in `headless` so unit tests that open
    /// decks never touch the user's config. Explicit Settings-dialog saves and the
    /// mute/geometry saves are unaffected (tests deliberately never drive those).
    pub persist_prefs: bool,
    /// The **OS** light/dark theme, kept current by the shell (initial read + the
    /// `OsThemeChanged` event). What `AppearanceMode::System` resolves to (task #46);
    /// defaults to dark, matching the pre-#46 always-dark HUD, until the shell reports.
    pub os_dark: bool,
    /// The dark/light flag the HUD + letterbox were last themed for
    /// ([`refresh_theme`](Self::refresh_theme)'s change detector, so a redundant OS
    /// report doesn't rebuild every overlay bitmap).
    pub hud_dark: bool,

    // --- View / geometry (NS0 5.2) ---
    /// Decode-to-fit target = the display size; photos are downscaled to it.
    pub fit: Option<FitBox>,
    /// Per-photo view transform (scaling mode + rotation + zoom + pan).
    pub view: ViewTransform,
    /// Last cursor position in physical px — the pinch/wheel-zoom anchor and the
    /// drag-to-pan reference. `None` until the pointer first moves over the window.
    pub last_cursor: Option<[f32; 2]>,
    /// One deadline for hiding the idle pointer. Pointer activity disarms it.
    pub cursor_hide_at: Option<Instant>,
    pub cursor_hidden: bool,
    /// What the picture leaves free at the window's edges, as the renderer was last told
    /// ([`set_content_insets`](AppCore::set_content_insets)). Everything that places something in the
    /// picture or finds it under the pointer goes by the same.
    pub content_insets: Insets,
    /// Whether the left mouse button is held — drives drag-to-pan.
    pub dragging: bool,
    /// Per-image in-RAM rotation overrides (`r` / `Shift+R`), applied as a GPU transform
    /// at draw; RAM-only until the user Saves (privacy #2). Absent = upright.
    pub rotations: HashMap<usize, Rotation>,
    /// Last positions in videos and long recordings (task #94.2). Written when leaving one far
    /// enough in, read when returning, to resume near where it was left. **RAM-only**: kept until
    /// Blaze quits and never persisted (a viewing trace; the ADR-018 privacy guarantee holds).
    /// Absent = start from 0.
    pub video_resume: crate::left_off::LeftOff,
    /// Explicit title selection waiting for its poster to land.
    pub pending_disc_play: Option<usize>,
    /// Pinch-zoom gesture timing accumulators (start + last event).
    pub zoom_started: Option<Instant>,
    pub zoom_last: Option<Instant>,
    /// The in-flight eased scroll-zoom, if any (see [`ZoomEase`]).
    pub zoom_ease: Option<ZoomEase>,
    /// The in-flight touch pan glide, if any (see [`PanInertia`]).
    pub pan_inertia: Option<PanInertia>,
    /// The in-flight touch zoom glide, if any (see [`ZoomInertia`]).
    pub zoom_inertia: Option<ZoomInertia>,
    /// Two-finger pan gesture timing accumulators (start + last event).
    pub pan_started: Option<Instant>,
    pub pan_last: Option<Instant>,
    /// When a window resize/toggle has "settled" enough to re-decode at the new fit.
    pub resize_settle_at: Option<Instant>,
    /// When the Fullscreen action last flipped the window mode. A toggle is a DISCRETE event —
    /// not a drag stream — so the resize it triggers uses the short
    /// [`FULLSCREEN_SETTLE`](crate::engine::FULLSCREEN_SETTLE) instead of the 180 ms drag
    /// debounce, landing the crisp re-derive promptly (#110 §4). Never cleared: staleness is
    /// handled by the read (only resizes within 500 ms of the stamp count as toggle-caused).
    pub fullscreen_toggled_at: Option<Instant>,
    /// When to persist the debounced window-geometry change (an explicit user action).
    pub geometry_save_at: Option<Instant>,
    /// The live window presentation mode: `true` = a decorated window, `false` = borderless
    /// "windowed fullscreen" (the chrome-free speed mode). Flipped by the `Fullscreen` action;
    /// the shell applies the actual window ops via `SetWindowMode` (`apply_window_mode`) and reads
    /// this to decide direction. The persistent preference is `settings.fullscreen` (the inverse);
    /// this is the current runtime state. NS0 5.6.
    pub windowed: bool,

    // --- Metadata caches (NS0 5.3) ---
    /// Per-item info-panel metadata, memoized so the panel doesn't re-derive per frame.
    pub meta_cache: HashMap<usize, PhotoMeta>,
    /// The displayed photo's metadata (mirror of the `meta_cache` entry for the current item).
    pub current: Option<PhotoMeta>,
    /// Per-item on-demand Details read (`Shift+I`), so a re-open of the same file is
    /// instant. RAM-only (privacy #2). See [`ItemDetails`].
    pub exif_cache: crate::media_details::DetailsCache,
    /// The in-flight Details probe, if any (task #98). One at a time: the Inspector
    /// shows one item, and replacing this drops the old receiver — which *is* the
    /// cancellation.
    pub details_probe: Option<crate::media_details::DetailsProbe>,
    pub details_desk: crate::media_details::DetailsDesk,
    /// A loose movie waiting for the poster dwell before reading its track catalog.
    pub poster_probe: Option<usize>,
    /// Details generation: bumped with `text_gen` on index reassignment, so a probe that
    /// lands after a deck rebuild — when `item` names a different file — is dropped.
    /// **Not** [`AppCore::epoch`], which is the *geometry* generation (a window resize
    /// bumps it) and would both invalidate good catalogs and miss real rebuilds.
    pub details_gen: u64,
    /// Catalog generation: bumped for **every catalog minted**, so a
    /// [`blaze_decode::TrackId`] names exactly one *file's* catalog.
    ///
    /// **Deliberately not `details_gen`**, which was the bug: that one identifies the
    /// *deck* ("what file is at index i"), so every film in a folder minted its ids in the
    /// same generation. `TrackId`'s entire contract is that `local_id` means something only
    /// within its generation — sharing one across files broke it *silently*. A subtitle
    /// track picked on one film then resolved against the next film's catalog, matching
    /// whatever stream happened to sit at that `local_id`: a chosen Arabic track came back
    /// as Korean on the following episode, ticked, with no error. `resolve_track`'s guard
    /// could never fire, because the two generations were equal.
    ///
    /// The two are separate questions and now have separate counters: `details_gen` answers
    /// "is this probe result still about the right file", this answers "is this id still
    /// about this catalog".
    pub catalog_seq: u64,
    /// Which audio track the shell reports it is **actually playing** (task #99) — the
    /// only source of the Playback ▸ Audio tick. `None` = not told yet, so nothing ticks.
    ///
    /// Reported, never derived. The track is chosen by the decoder's policy at open
    /// (forced → default → FFmpeg's `best` → first), and `best` is a heuristic this crate
    /// cannot compute from a catalog — so a second implementation here would be a *guess*,
    /// and a guess that disagreed with what the user is hearing is worse than no tick at
    /// all. `FfAudioDecoder::stream_index` exists to make this a fact.
    ///
    /// Session-only and per-file (privacy #2): a `TrackId` is stale by construction across
    /// files and is never persisted.
    pub audio_active: Option<blaze_decode::TrackId>,
    /// An explicit choice on the current poster. Never report it as already playing.
    pub poster_audio: Option<blaze_decode::TrackId>,
    /// Subtitle overlay state (task #90): the cue clock, the loaded track, and the
    /// bitmap + rect the shells composite. Shares `details_gen` as its staleness
    /// generation — both describe "what file is at index i", which is the same question.
    pub subtitles: crate::subtitle_engine::SubtitleEngine,
    /// Per-item "text in image" results (`T` / Copy Text from Image, task #45):
    /// on-device OCR lines + QR payloads, cached so a revisit is instant. RAM-only
    /// (privacy #2) — dropped on rebuild and exit, never written anywhere.
    pub recognized_text: crate::tools::Versioned<HashMap<usize, crate::image_text::ImageText>>,
    /// Frame capture (task #81): Copy Image of a video/animation frame in flight, and which
    /// frame each cached description came from.
    pub frame_capture: crate::frame_capture::FrameCaptureState,
    /// The in-flight off-thread text scan, or `None`. Polled by the tick
    /// (`poll_text_scan`); superseded by replacing it (the old receiver drops).
    pub text_scan: Option<crate::image_text::TextScan>,
    /// The text file that belongs to the picture on the screen (task #173).
    pub captions: crate::caption::Captions,
    /// Text-scan generation: bumped whenever playlist indices are reassigned so a
    /// late scan result can't cache under a recycled index.
    pub text_gen: u64,
    /// Per-item AI description (task #44, `D` / Ask): the vision model's text, or a
    /// user-facing error message. Cached so a revisit is instant; RAM-only (privacy #2),
    /// dropped on rebuild and exit, never written anywhere.
    pub descriptions: crate::tools::Versioned<HashMap<usize, Result<String, String>>>,
    /// The in-flight off-thread describe job, or `None`. Polled by the tick
    /// (`poll_describe_scan`); superseded by replacing it (the old receiver drops).
    pub describe_scan: Option<crate::describe::DescribeScan>,
    /// A description that waits for the host's own model, or `None` ([`Self::host_describer`]).
    pub describe_wait: Option<crate::describe::WaitingForModel>,
    /// What "Speak descriptions" last asked the shell to say (task #159): the item and the
    /// panel text it was speaking, or `None` once stopped. `update_speech` compares the
    /// Describe tab against this each tick, so each text is spoken once per visit.
    pub spoken: Option<(usize, String)>,
    /// Describe generation: bumped with `text_gen` on index reassignment so a late
    /// describe result can't cache under a recycled index.
    pub describe_gen: u64,
    /// The host shell's own describe backend, if it has one — macOS: Apple's on-device
    /// Foundation Model (`blaze-mac-ffi` installs it). `None` on Windows/Linux and in tests
    /// unless a test installs a fake. The policy that picks it is
    /// `AppCore::describer_from_settings`.
    pub host_describer: Option<Arc<dyn crate::describe::HostDescriber>>,

    // --- Prefetch / decode / residency (NS0 5.3) ---
    /// Off-thread priority decode pool — decode + I/O never block the event loop.
    pub pool: DecodePool,
    /// Completed decodes, drained + uploaded during the tick.
    pub results: Receiver<Outcome>,
    /// Pure item↔slot residency mirror for the renderer's texture ring.
    pub ring: ResidentRing,
    /// Prefetch window: how many items to decode ahead of / behind the cursor.
    pub ahead: usize,
    pub behind: usize,
    /// Items whose decode failed (skipped / marked), so we don't retry them in a loop.
    pub failed: HashSet<usize>,
    /// Per-item human-readable decode-error reason for the [`failed`](Self::failed)
    /// items (task #127) — drives the "can't display this image" placeholder's subtitle
    /// and a Details "Error" row. RAM-only, kept in lockstep with `failed`. The text is
    /// the cleaned decoder message (e.g. `"No more bytes"`); a file that only has nothing
    /// to show (task #171) is marked so the shells don't call it an error.
    pub failed_reason: HashMap<usize, crate::engine::FailReason>,
    /// Paths deleted this session — hidden from the playlist without a rescan.
    pub deleted: HashSet<PathBuf>,
    /// Items currently showing only their preview (a full-decode upgrade can replace it).
    pub preview_resident: HashSet<usize>,
    /// Completed decodes awaiting GPU upload — drained on the tick, never on the keypress
    /// frame (a keypress stays a rebind).
    pub pending_uploads: Vec<Outcome>,
    /// Items whose full-res decode turned out no better than the preview (e.g. a RAW whose
    /// only embedded image *is* its preview) — so we don't re-request their upgrade each tick.
    pub upgrade_done: HashSet<usize>,
    /// The last full-upgrade set (the "sharp ring") issued, so the idle pump diffs against it.
    pub last_upgrade_set: Vec<usize>,
    /// When a full-res upgrade was requested per item, to rate-limit re-requests.
    pub full_requested_at: HashMap<usize, Instant>,
    /// ADR-024's level-triggered safety net: how long the **displayed** photo has been sitting
    /// as a resident preview. Once that exceeds
    /// [`PREVIEW_WATCHDOG_AFTER`](crate::engine::PREVIEW_WATCHDOG_AFTER), the sharpen is forced
    /// even while `held_nav()` claims blazing — a lost key-up can leave `held` stuck `Some`,
    /// which would otherwise suppress the sharpen until a focus change fires the release net.
    /// Re-armed on every new displayed item (a real blaze advances long before the deadline, so
    /// the hot path never sees it fire); cleared the moment the display isn't a resident
    /// preview. Driven by the tick (`update_preview_watchdog`).
    pub preview_watchdog: Option<PreviewWatchdog>,
    /// Live Photo pairing, memoized per item: `Some(path)` = companion motion `.mov`, `None`
    /// = not a Live Photo. Filled lazily only when settled on a photo; RAM-only (privacy #2).
    pub live_motion_cache: crate::live_movies::LiveMovies,

    /// Per-stage timing (decode/upload/render); disabled unless `--metrics` is passed.
    pub metrics: StageTimes,

    /// One-shot latency timers for the operations that define "feeling fast" — open→first
    /// photo, open→all cached, and a Fit↔1:1 switch. Enabled by `PB_PERF`; live to stderr.
    pub perf: crate::perf::Perf,

    // --- Nav / playlist (NS0 5.3) ---
    /// The photo source (filesystem / ZIP / 7z) behind the current playlist.
    pub source: Arc<dyn ItemSource>,
    /// Archive decks only: the **unscoped** just-opened source plus the active
    /// internal-folder scope (see [`ArchiveScope`]). `None` for disk decks.
    /// Re-scoping (⇧F tree click, Go commands) filters `full` through a
    /// `ScopedSource` instead of re-opening the file — a solid 7z's eager
    /// decode is paid once, and an unlocked encrypted archive stays unlocked.
    /// RAM-only (privacy #2).
    pub archive_scope: Option<ArchiveScope>,
    /// Pure navigation state: cursor + precomputed shuffle order.
    pub playlist: Playlist,
    /// The current prefetch want-list (priority order), used as eviction `keep`.
    pub targets: Vec<usize>,
    /// The last navigation direction, so the slideshow auto-advances the way the user last
    /// moved (space → forward, backspace → back, enter → random). Updated on every advance.
    pub last_nav: Nav,
    /// What's currently on screen.
    pub displayed_item: Option<usize>,
    /// The geometry [`epoch`](Self::epoch) at which [`displayed_item`](Self::displayed_item)
    /// was last **resolved** — presented, or terminally failed — at the *current* fit.
    /// Readiness ("caught up") is `displayed_item == target_item && presented_epoch ==
    /// Some(epoch)`, so a geometry change (which bumps `epoch`) marks the on-screen frame
    /// stale even when the item index is unchanged, forcing an async re-present at the new
    /// fit instead of silently keeping the old-scale frame (task #18 finding #5).
    pub presented_epoch: Option<u64>,
    /// The [`epoch`](Self::epoch) at which today's content began. What was presented since then is of this content, perhaps in another size.
    pub content_epoch: u64,
    /// The ring [`RepKind`](blaze_core::RepKind) currently **bound to the renderer** for
    /// [`displayed_item`](Self::displayed_item) — the authoritative answer to "which
    /// representation is on screen right now" (task #124).
    ///
    /// It is NOT derivable from [`display_kind`](crate::AppCore::display_kind): that is
    /// mode-derived and still reports `Fit` while a zoom past 1.0 has us bound to the
    /// full-res `Original`. Background quality work (`try_gpu_sharpen`,
    /// `try_gpu_derive_fit`, the `drain_results` sharpen landing) reads this to know it
    /// must not rebind its freshly-derived `Fit` over a zoom-selected `Original` — the
    /// house rule being that background work may change **residency** or **quality**, but
    /// never the **presented representation**, which belongs to user state alone.
    ///
    /// `None` when nothing is presented (startup, teardown, a failed present).
    pub presented_kind: Option<blaze_core::RepKind>,
    /// Test-only tally of same-item representation rebinds (task #124), so a test can assert
    /// that a hold-to-zoom ramp rebinds ONCE on the way past 1:1 rather than on every tick.
    /// Not reachable through `Box<dyn Renderer>`, hence counted here.
    #[cfg(test)]
    pub rebind_count: usize,
    /// The item we're trying to show (== `displayed_item` once caught up).
    pub target_item: Option<usize>,
    /// Background-operation identity + supersession, shared by the dir-scan and archive-open
    /// flows so they can invalidate each other through one generation space (task #126).
    pub bg: crate::background::BackgroundOps,
    /// The in-flight directory walk, if any (task #126 step 1). Previously duplicated as
    /// `struct DirScan` in *both* shells, field for field.
    pub dir_scan: Option<crate::dir_scan::DirScanState>,
    /// The in-flight archive open, if any (task #126 step 2). Previously duplicated as
    /// `struct ArchiveLoad` in *both* shells, field for field. Carries a `SecretString`, so it
    /// is deliberately not `Debug` — see `archive_open`'s privacy note.
    pub archive_load: Option<crate::archive_open::ArchiveOpenState>,
    /// What another drive has been asked about, to open it (task #322).
    pub opening: Option<crate::opening::Opening>,
    /// The wire generation for archive-open workers, matching [`Self::scan_wire_gen`].
    pub archive_wire_gen: u64,
    /// The tag `scan::stream_scan` stamps on each update it sends. Distinct from the walk's
    /// [`OpId`](crate::background::OpId) because the worker is handed this *before*
    /// `arm_dir_scan` mints the id, and because `OpId` is deliberately opaque. Monotonic; the
    /// per-scan channel makes it a defensive second check rather than the real staleness gate.
    pub scan_wire_gen: u64,
    /// Only the current scan may offer a shortcut to its STREAM directory.
    pub disc_fallback: Option<(u64, &'static str, std::path::PathBuf)>,
    /// Flicker-compare pin (task #43): the pinned photo's playlist index. `Y` flips
    /// between it and the current photo; the pin rides the prefetch want-list at
    /// top-2 priority so the flip is always a ring rebind, never a decode. RAM-only
    /// (privacy #2) — a pin is a viewing trace; it dies with the session.
    pub compare_pin: Option<usize>,
    /// Where the `Y` flip returns to from the pin — the last non-pin position the
    /// user flipped away from. Index-keyed and transient (dropped on rebuild).
    pub compare_return: Option<usize>,
    /// The pinned item's identity (full path, or archive-entry name) so a playlist
    /// rebuild (delete-advance, recursive toggle) re-resolves the pin — and a
    /// genuinely new deck, which can't match, clears it.
    pub compare_pin_id: Option<String>,
    /// A zoom/pan staged by `compare_jump`, consumed by the very next `view_for` so
    /// the flip's FIRST presented frame already carries the view — presenting at the
    /// reset (fit) view and re-imposing afterwards drew two frames and flashed the
    /// incoming photo centered for one of them (owner-reported flicker).
    pub compare_carry: Option<(f32, [f32; 2])>,
    /// Geometry generation; bumped on resize / fit toggle. Stale-epoch decodes are discarded
    /// so an old-size result can't land on screen.
    pub epoch: u64,
    /// Content generation; bumped whenever the *pixels behind an index change* — a deck
    /// rebuild (indices reassigned), source replacement, saved EXIF rotation, delete/undo,
    /// or teardown. Distinct from `epoch` (#106.7): a resize / scale toggle bumps only the
    /// geometry `epoch`, so a retained full-resolution `Original` texture survives it, but a
    /// `content_gen` bump means index `N` now names *different pixels*, so every retained
    /// Original must be purged (bypassing the geometry epoch would present the old deck's item
    /// N as the new deck's — the sharpest bug in the Codex review).
    pub content_gen: u64,
    /// The root the playlist was opened from — for showing paths relative to it.
    pub root: PathBuf,
    /// The directory the current playlist was scanned from (enables the `Recursive` command's
    /// toggle + re-scan). `None` for an explicit file list.
    pub scan_root: Option<PathBuf>,
    /// Whether the current scan-based playlist is recursive (`Recursive` toggles).
    pub recursive: bool,
    /// Whether a directory scan is streaming the playlist in. **Core-owned since #126** — every
    /// production write is in the core (`dir_scan`/`background`/`finish_scan`); the shells only
    /// *read* it. (The doc used to claim "the shell keeps it in sync at every `dir_scan`
    /// mutation" — false since #126 moved the walk lifecycle into the core.) While set,
    /// `request_prefetch` uses the sequential-only, no-wrap prefetch so the random look-ahead
    /// doesn't thrash against the deck regenerating on each batch (NS0 5.5 Phase B). Kept a field
    /// (not a `dir_scan.is_some()` getter) because the two aren't type-enforced-equal: the
    /// `CoreEvent::ScanDone → finish_scan` path clears `scanning` but not `dir_scan` (#131 B).
    pub scanning: bool,
    /// Whether a launch input (an archive) is still deferred, waiting for the window to exist
    /// (the core-owned mirror of the shell's `pending_launch.is_some()`, kept in sync at its
    /// mutations). Suppresses the "Press O to open" empty-state hint until the launch resolves.
    /// **Intentional one-way shell→core signal** (single writer per shell, winit-only source);
    /// it mirrors genuinely shell-owned state and cannot be derived from core state — not
    /// mirror-desync debt, do not "fix" it into a getter (#131 B).
    pub launching: bool,
    /// Whether a chrome dialog (Settings / About / a progress card) is open — the core-owned
    /// mirror of the shell's `dialog.is_some()`, synced at each tick. The slideshow pauses while
    /// a dialog is up (host's own modal picker pauses itself). NS0 5.5 Phase C2 (the Tick loop).
    /// **Intentional one-way shell→core signal** (mirrors the shell's dialog *window*, single
    /// writer) — not derivable from core state, not mirror-desync debt (#131 B).
    pub dialog_open: bool,
    /// The last `draw()` was **dropped** by the surface (Lost/Outdated/Timeout — routine
    /// during window-resize/fullscreen churn): nothing reached the screen, so the stale
    /// frame is still composited. Keeps `work_pending` true so the host pump stays awake,
    /// and `tick` retries the draw next frame (2026-07-04, the Mac "unfilled background
    /// after a fullscreen toggle" bug — a one-shot render with no retry).
    /// **Intentional one-way shell→core signal** (a dropped surface present is shell-observed,
    /// single writer per shell) — not derivable from core state, not mirror-desync debt (#131 B).
    pub redraw_pending: bool,
    /// The item currently shown via its retained full-res `Original` across a window resize /
    /// fullscreen toggle (#106.7 §6). Set when [`resize`](Self::resize) rebinds the Original for an
    /// instant SHARP frame; while set, the settled re-decode's *preview* for this item is NOT
    /// presented (quality-monotonic: a resize never drops the on-screen photo to a lower-res
    /// preview of itself — Codex 2026-07-18). Cleared when the fresh full Fit lands, on nav to a
    /// different item, or on a deck rebuild. `None` = no resize hold in effect.
    ///
    /// Also after saving the rotation of a photo in a library (`library_news.rs`): its new picture
    /// looks the same as the one on screen, so nobody should see it come.
    pub resize_hold: Option<usize>,
    /// #123 fix 2 — the geometry-pair Fit stash mirror: identity for up to two renderer-side
    /// stashed textures (the A and B sides of a fullscreen/windowed oscillation), so
    /// toggling BACK to a geometry re-presents the exact pixels we had there (a rebind)
    /// instead of re-decoding. Exact identity per #119 (item, content generation, and the
    /// full effective decode geometry: fit box + top inset + rotation parity); every
    /// renderer interaction is checked (#109.4 — a mirror entry the renderer can't honour
    /// is dropped loudly). Current-photo-scoped: cleared when a DIFFERENT photo presents
    /// successfully, and on any content change. VRAM accounted via
    /// `ResidentRing::set_external_bytes`. RAM/VRAM-only, dies with the process.
    pub fit_stash: [Option<FitStash>; 2],
    /// Whether the in-flight directory scan has applied its first non-empty batch (the first photo
    /// is shown). The `ScanBatch` handler bootstraps the playlist while this is false, then extends
    /// it; the host reads it to gate the Scanning-dialog reveal / the scan-count chip. Reset to
    /// false when a new scan begins. NS0 5.6 Step 3 (was the shell `DirScan::bootstrapped`).
    pub scan_bootstrapped: bool,
    /// A delete whose playlist-advance is deferred: `(fire_at, removed_index)`. The deleted
    /// photo stays on screen with its icon until `fire_at`, then the playlist drops the item and
    /// advances (`do_delete` sets it; `flush_pending_delete` fires it). RAM-only (privacy #2).
    pub pending_delete: Option<(Instant, usize)>,
    /// What somebody has thrown away since Blaze was started (task #412). In memory only.
    pub trashed: crate::trashed::Trashed,
    /// The file that somebody is being asked about, whether another program may open it (task #411).
    pub elsewhere: Option<PathBuf>,
    /// The card of a selected file that Blaze can't show.
    pub other: crate::app_core_impl::other_card::Other,
    /// The network drives that are connected, for the folders on them that are pinned.
    pub browse_shares: crate::app_core_impl::browse_shares::Shares,
    /// The file awaiting a permanent-delete confirmation: set when the (themed egui) confirm
    /// dialog opens, consumed when it answers Yes. The dialog itself stays shell-owned.
    /// A path, never an index: the deck can change while the question is on screen, and the
    /// answer is about the file it named.
    pub pending_confirm_delete: Option<PendingDelete>,
    /// The archive path awaiting a password (pure data): set when the password prompt opens,
    /// carried so a submit re-opens that archive and a cancel/dismiss forgets it. The prompt +
    /// the worker spawn stay shell-owned; this is just the pending target. NS0 5.6.
    pub password_archive: Option<std::path::PathBuf>,
    /// Passwords that have successfully unlocked encrypted PDFs or archives **this session**
    /// (session-archive-password-cache): auto-tried (MRU-first) before prompting on the next
    /// encrypted archive, so a folder of same-password archives asks once. RAM-only,
    /// zeroized + redacted ([`SecretString`](crate::SecretString)), **never persisted**
    /// (privacy #2) — it is not a `Settings` field, so `settings.save()` can never write it,
    /// and it is wiped by [`clear_archive_passwords`](AppCore::clear_archive_passwords) at
    /// teardown. It deliberately survives in-session navigation (open archive A with a
    /// password, then archive B elsewhere reuses it); it is never cleared on a folder change.
    pub archive_passwords: Arc<crate::secret::SessionPasswords>,
    /// Previous pane visibility, tab and Tab-hide state, until the user changes the pane.
    pub pdf_pane_restore: Option<(bool, crate::overlay::LeftTab, bool)>,
    /// A PDF being opened, or open, from inside an archive ([`ArchivePdf`]).
    pub archive_pdf: Option<ArchivePdf>,
    /// The displayed PDF page's own text and its selection (task #182, Windows and Linux). RAM only.
    pub pdf_text: crate::pdf_text::TextState,

    // --- HUD / overlay state (NS0 5.3e; the Hud rasterizer stays shell-side for 5.4) ---
    /// The basic `i` info line (filename · resolution · format): the **ephemeral**
    /// glanceable readout, fully decoupled from the rich panels (task #54) — its own
    /// permanent bottom-right layer, so it coexists with a rich panel (which lifts
    /// above its strip) and is unaffected by `Tab`/`panels.hidden`. This is the
    /// user's on/off preference; `info_line_shown` is the actual drawn state.
    pub info_line: bool,
    /// Whether the info line is currently *drawn* (hidden while blazing / with no
    /// photo, even when `info_line` is on) — mirrors `overlay_shown`.
    pub info_line_shown: bool,
    /// Which item the drawn info line was built for; a mismatch with `displayed_item`
    /// means it's stale and the tick rebuilds it (mirrors `overlay_item`).
    pub info_line_item: Option<usize>,
    /// The physical-px size of the last-rasterized info-line bitmap. Height drives
    /// how far a colliding panel reserves; width + the alignment give the line's
    /// horizontal span, so a panel reserves only when it actually overlaps the line
    /// (a wide centered line on a narrow window can hit both corner panels).
    pub info_line_w: u32,
    pub info_line_h: u32,
    /// Rich-panel open/visibility state (task #54): the tabbed Inspector
    /// (Details/Text/Describe), Help, and the `Tab` master-visibility flag.
    pub panels: Panels,
    /// The host presents the **Help** panel natively (task #54, mac-first): the core
    /// then suppresses Help's HUD rasterization and emits [`CoreEffect::PanelsChanged`]
    /// on visibility/content change so the shell pulls the model. Default `false` (the
    /// winit shell keeps the CPU-quad Help). The macOS host sets it at construction.
    /// The tree and Inspector follow with their own flags as they go native.
    pub native_help: bool,
    /// The last Help visibility the tick emitted a [`CoreEffect::PanelsChanged`] for,
    /// so the marker fires only on a real show/hide (not per tick).
    pub last_help_visible: bool,
    /// The host presents the **empty-state Open panel** natively (task #54, mac-first):
    /// the "no photos — open a file/folder" welcome surface. When set, the core
    /// suppresses its HUD rasterization (so its buttons aren't hit-tested beneath a
    /// native panel — fixes the cursor-through-Help glitch) and signals visibility via
    /// [`CoreEffect::PanelsChanged`]. Default `false` (winit keeps the HUD panel).
    pub native_open: bool,
    /// The last empty-state visibility the tick signalled a marker for.
    pub last_open_visible: bool,
    /// The host presents the **Inspector** (Details/Text/Describe tabs) natively (task
    /// #54, mac-first): the core suppresses those tabs' HUD rasterization and signals via
    /// [`CoreEffect::PanelsChanged`] on visibility / tab / content change — so async OCR
    /// and describe results re-signal the host to re-pull. Default `false` (winit keeps
    /// the CPU panel). The macOS host sets it at construction.
    pub native_inspector: bool,
    /// The tools beside the picture, each answering for itself (task #351): which are on screen, what each last
    /// showed and about which item, so that the shell hears of a real change (a tool that comes or goes, or an
    /// async result landing) and never per tick.
    pub tools: crate::tools::Tools,
    /// The host presents the **Thumbnails strip** (task #83) natively: gates the
    /// `Shift+T` toggle so a shell without a strip presenter (the winit shell,
    /// until its egui parity phase) never enables capture / fills for a strip it
    /// can't draw. The macOS host sets it at construction.
    pub native_thumbs: bool,
    /// The host presents the **folder tree** (⇧F) natively (task #54, mac-first): the
    /// core skips rasterizing the tree quad and instead stores the derived rows/targets
    /// for the shell to read, signalling [`CoreEffect::PanelsChanged`] on change. A
    /// native list scrolls, so the HUD's windowing / "… n more" paging is dropped.
    /// Default `false` (winit keeps the CPU tree). The macOS host sets it at construction.
    pub native_tree: bool,
    /// The left pane's tab that the tick last emitted a marker for, `None` while the pane is closed
    /// or hidden.
    pub last_left_pane: Option<crate::overlay::LeftTab>,
    /// A book's contents in the left pane (task #461).
    pub contents: crate::app_core_impl::book_contents::ContentsPane,
    /// The last folder or PDF path the tick emitted a marker for on behalf of the **Thumbnails
    /// breadcrumb** (task #129) — the folder path bar tracks the *displayed* photo's folder even
    /// when the Folders tab is hidden, so it can't ride `drive_fs_tree` (Folders-only). Snapshot-
    /// diffed like the info line so an async cache-miss folder change re-signals too. `None` = the
    /// breadcrumb is absent (strip hidden, archive or empty deck).
    pub last_breadcrumb_snap: Option<PathBuf>,
    /// Whether the info panel is currently drawn.
    pub overlay_shown: bool,
    /// Which item the drawn panel was built for; when it differs from `displayed_item` the
    /// panel is stale and gets rebuilt (tracks the photo with no blank flash on single-step).
    pub overlay_item: Option<usize>,
    /// The current transient status toast (command feedback), or `None`.
    pub toast: Option<Toast>,
    /// When set, toasts are **not** rasterized to the HUD layer — the core holds their data
    /// (`toast_native`) for the shell to render natively (macOS SwiftUI pill). The winit shell
    /// leaves this false and keeps the CPU-composited toast.
    pub native_toast: bool,
    /// When set, the one-line **info readout** (`i`) is not rasterized to the HUD — the shell
    /// draws it natively (macOS SwiftUI, or the winit egui overlay). The core still owns the
    /// toggle state + content string.
    pub native_info: bool,
    /// The last info-line snapshot the tick emitted a marker for (main text, codec, live,
    /// animated) — so a natively-drawn info line re-pulls when its content changes (a photo
    /// swap), never per tick. `None` = the info line was hidden.
    pub last_info_snap: Option<(String, String, bool, bool)>,
    /// When set, the **play hint** (▶/Live Photo, on a motion item) is not rasterized to the
    /// HUD — the shell draws it natively and owns its fade/hover. The core only signals *when*
    /// to flash it (`play_hint_seq`) and *what* it is (`play_hint_kind`).
    pub native_play: bool,
    /// Monotonic counter bumped each time a fresh motion item settles — the native shell keys
    /// its play-hint flash off a change here (the "show once per item" trigger).
    pub play_hint_seq: u64,
    /// The current native toast's data (message + icon + timing), when `native_toast`.
    pub toast_native: Option<crate::overlay::NativeToast>,
    /// Monotonic toast counter — the shell keys its entrance animation off it, so an identical
    /// message firing twice still re-animates.
    pub toast_seq: u64,
    /// Two dead key presses in a row name the keys that change photos (task #242).
    pub nav_tip: crate::nav_tip::NavTip,
    /// The PDF's page that comes next begins at its end, as somebody has gone back to it with Page Up.
    pub page_from_its_end: bool,
    /// Whether someone is moving fast, for the dates going by ([`AppCore::date_passing`]).
    pub passing: crate::dates::Passing,
    /// What moves in the slideshow, here and next.
    pub slides: crate::slide_motion::Slides,
    /// Whether someone was told that this is the end of the list.
    pub ends: crate::ends::Ends,
    /// The shell can show those dates. Without that the info line stays as it is.
    pub shows_dates: bool,
    /// When the current decode-wait started, for the delayed loading pie.
    pub wait_started: Option<Instant>,
    /// When the loading pie should finish its sweep.
    pub pie_finish: Option<Instant>,
    /// When the pie's completion glow started.
    pub pie_glow_started: Option<Instant>,
    /// EWMA of recent decode durations, to size the pie's expected sweep.
    pub decode_ewma: f32,
    /// Whether the pie was drawn this cycle (so it clears exactly once when done).
    pub pie_drawn: bool,
    /// The pie geometry last pushed to the renderer `(cx, cy, r)`, to skip redundant uploads.
    pub pie_pushed: Option<(f32, f32, f32)>,
    /// Signature of the last-built help/hint chip `(a, b, gen)`, to rebuild only on change.
    pub chip_sig: Option<(String, String, usize)>,
    /// When the current chip bitmap was built (for its fade/animation).
    pub chip_built: Instant,
    /// Whether the folder-tree overlay (`Shift+F`) is open. RAM-only (privacy #2) —
    /// the tree is a view of the deck, never persisted.
    pub folder_tree_open: bool,
    /// Signature of the drawn tree (`root|current-folder`), so it rebuilds only when
    /// the current folder or the deck changes — never per frame, never per photo
    /// within the same folder. `None` = nothing drawn.
    pub folder_tree_sig: Option<String>,
    /// The drawn tree's interactive state (hit rects, click targets, cached rows,
    /// hover, page), or `None` while nothing is drawn. RAM-only.
    pub folder_tree_panel: Option<TreePanel>,
    /// Per-deck folder-counts cache: the count badges AND the no-I/O flight derivation
    /// read it, so neither ever re-walks the playlist while the deck is unchanged. RAM-only.
    pub folder_tree_counts: Option<FolderCounts>,
    /// The threads that read the tree's folders (task #313). Not the tree's own: one that's stuck in a dead share still
    /// counts when another tree has taken its place.
    pub tree_readers: crate::readers::Readers,
    /// The text file on the screen (task #173).
    pub text_view: crate::app_core_impl::text_file::TextViewing,
    /// The piece of scene art on the screen (task #173, phase 7).
    pub scene_art: crate::scene_art::State,
    pub raw: RawPhotos,
    /// Whether what's in the viewer is still in its folder, asked when Blaze comes to the front.
    pub still_there: crate::app_core_impl::still_there::StillThere,
    /// The in-flight tree-io worker (the settled `read_dir` derivation, or a Go
    /// sibling lookup): the tree's disk I/O runs off-thread so a dead share can't
    /// stall the event loop. `tick` polls it; `work_pending` keeps the loop ticking
    /// while it runs; a new job supersedes the old by dropping its receiver.
    /// (`pub` only because the shells build `AppCore` as a struct literal.)
    pub tree_io: Option<crate::folder_tree::TreeIo>,
    /// The last folder **Open Parent** (⌘↑) climbed to, so repeated presses walk up one
    /// level at a time from *there* — not from the current photo's folder, which always sits
    /// at the deepest level (a parent with no direct photos re-lands it there), so a naive
    /// current-folder anchor would get stuck oscillating. Cleared by any other open (via
    /// `open_plan`); `None` restarts the climb from the current folder. RAM-only.
    pub climb_anchor: Option<PathBuf>,
    /// The **Finder-style** resident folder browser (task #54, native path only): a
    /// persistent, lazily-populated [`FsTree`](crate::fs_tree::FsTree) that decouples
    /// browsing (expand/collapse) from loading photos, built for disk decks when
    /// `native_tree` is set. RAM-only. `None` for archive/empty decks (they keep the v1
    /// [`folder_tree_panel`](Self::folder_tree_panel)) and for the winit shell.
    pub fs_tree: Option<crate::fs_tree::FsTree>,
    /// The `FsTree`'s off-thread `read_dir` channel + in-flight set + the deck root it was
    /// built for (a change re-roots it). Created with the tree; dropped when it clears.
    pub fs_tree_io: Option<FsTreeIo>,
    /// The left pane's active tab (task #83): Folders (the tree) or Thumbnails.
    /// `folder_tree_open` stays the pane's open flag; this picks its content.
    pub left_tab: crate::overlay::LeftTab,
    /// Thumbnails-strip state (task #83): the RAM-only thumb cache + derive
    /// thread + auto-follow. Zero cost until the panel is first opened.
    pub thumbs: crate::thumbs::Thumbs,
    /// The poster-selection ledger (task #114): one scored walk per movie per
    /// deck, fanned out to every consumer. RAM-only; reset at every content
    /// boundary (never on geometry changes).
    pub poster_sel: crate::poster_select::PosterSelector,
    /// Bounded session retry for transient decode failures (task #114 phase 4,
    /// all item kinds): one demand-re-entry second chance per item; corrupt
    /// files fail twice and stay failed. RAM-only, deck-scoped.
    pub retry: crate::retry::RetryLedger,

    // --- Rendering (NS0 5.4) ---
    /// The HUD text/overlay compositor (`blaze-hud`), or `None` if no system font was found.
    /// CPU-rasterizes the info panel / toasts / pie / chip into RGBA bitmaps the renderer
    /// uploads as quads — behind a crate seam so a native-overlay backend can swap in later.
    pub hud: Option<Hud>,
    /// The GPU renderer, behind the [`Renderer`] trait object so backends are swappable and
    /// the core never names a concrete GPU type. `None` until the shell's window is created;
    /// then set to a concrete `WgpuRenderer` (boxed) built on that window's surface. The
    /// window itself stays shell-owned — the core drives rendering, the shell owns the OS
    /// handle it draws to.
    pub renderer: Option<Box<dyn Renderer>>,

    /// The undo stack of reversible user edits (Edit ▸ Undo / `Ctrl+Z`). RAM-only; cleared on
    /// a playlist/source change. The native "Undo" menu item stays shell-owned (a muda handle,
    /// enabled/disabled from this state).
    pub undo_stack: crate::undo::UndoStack,
    /// Changes to a photo library that it hasn't answered yet (task #258).
    pub library_changes: Vec<crate::library_view::Asked>,

    // --- Animation / Live Photo playback (NS0 5.5 / Phase A4) ---
    /// Active animation playback (the frame cursor + timing), or `None` when showing a still.
    pub playback: Option<Playback>,
    /// When the current animation frame was shown (the per-frame dwell anchor).
    pub anim_frame_shown_at: Option<Instant>,
    /// An in-flight off-thread animation decode, or `None`.
    pub anim_decode: Option<AnimDecode>,
    /// The live 3D model view (task #153): the parsed-and-uploaded model on screen, its camera,
    /// and whether it's showing in place of the still. RAM/VRAM only; dropped on navigation.
    pub live_model: crate::live_model::LiveModel,
    /// The waveform of the song on screen, and of the last ones (task #179).
    pub waveform: crate::waveform::Maker,
    pub chapter_art: crate::chapter_art::ChapterArt,
    /// What's in the archive on screen, for its card.
    pub archive_look: crate::app_core_impl::archive_look::ArchiveLook,
    /// Where the shell last heard that it is.
    pub waveform_drawn: Option<crate::app_core_impl::WaveformFrame>,
    /// How closely someone looks at it (task #326).
    pub waveform_zoom: crate::app_core_impl::WaveformZoom,
    /// The first notes of the tracker module on screen, until all of them have been read (task #294).
    pub module_beginning: crate::module_notes::Beginning,
    /// Sharp zoom for vector pictures (task #169.5): the worker redrawing a zoomed SVG/DXF's
    /// visible part, the settle clock, and the redraw on screen. RAM/VRAM only.
    pub vector_detail: crate::vector_detail::DetailState,
    /// OpenSCAD refresh (task #171): the watch on the design on screen.
    pub scad_watch: crate::scad_watch::WatchState,
    /// The open photo library's fetcher (task #88). `None` for every other deck.
    pub library: Option<crate::library_fetch::LibraryFetch>,
    /// The open photo library: its albums, and which one is on screen. `None` for every other deck.
    pub library_view: Option<crate::library_view::LibraryView>,
    /// Every worker that's still reading an album holds one of these.
    pub library_readers: Arc<()>,
    /// The photos with a checkmark, and what's being done to them (task #259).
    pub selection: crate::selection::Selection,
    /// The open folder by name, filtered (task #260).
    pub browse: crate::browse::Browse,
    /// Renaming many files (task #369).
    pub rename_many: crate::app_core_impl::rename_many::RenameMany,
    /// An in-flight **streaming** Live Photo motion decode (task #69) — frames play as they
    /// arrive. Set on every platform with a motion decoder: the Linux FFmpeg, macOS
    /// AVAssetReader, and Windows Media Foundation paths.
    pub anim_stream: Option<AnimStream>,
    /// Active **video** playback: the [`ActiveVideoBackend`](crate::video_native::ActiveVideoBackend)
    /// for the item on screen. `Session` (Windows/Linux) drives the streaming
    /// `VideoSession` + a decode producer; `Native` (macOS) is a passive mirror of
    /// the shell's `AVPlayer` (task 79.9). Entirely separate from `playback`
    /// (animations retain frames; video is forward-only with constant memory).
    pub video: Option<crate::video_native::ActiveVideoBackend>,
    /// The track playing (task #179): its own session, apart from `video`.
    pub audio_play: Option<crate::app_core_impl::audio_play::ActiveAudio>,
    /// Transcription (task #305): the host's engines, the job and what each model heard.
    pub transcription: crate::app_core_impl::transcription::Transcription,
    /// Large parts that are downloaded when they're wanted (task #308).
    pub components: crate::components::Components,
    /// The Transcript tab's text (task #293).
    pub reading: crate::app_core_impl::transcript_tab::Reading,
    /// Last audible movie level, 1–100. Shared across movies for this launch only.
    pub movie_volume: u8,
    /// Last measured by the shell. Only used while the movie bar is visible.
    pub movie_bar: Option<crate::subtitle_engine::MovieBar>,
    /// Monotonic source of `VideoSessionId`s — a fresh id per session so straggler
    /// frames from a torn-down producer can never touch a newer session.
    pub video_seq: u64,
    /// macOS dual-backend (task #84 §8a level 2): the item whose `AVPlayer` just
    /// failed with a *classified* (recoverable) error — the very next
    /// `start_video_session` for it routes to the FFmpeg session instead, then
    /// the flag is consumed (a fresh open later retries native first). Never a
    /// loop: a session failure surfaces the error, it never re-arms this.
    pub video_ffmpeg_fallback: Option<usize>,
    /// macOS: opt IN to the parked sample-buffer presenter for MKV/WebM
    /// (`PB_SAMPLE_BUFFER=1`). Default `false` — the Session route is the smooth
    /// default (macos-video-smoothness plan); the presenter is kept as the future
    /// Dolby-Vision reference renderer. Read from the env once at construction;
    /// a plain field so tests can set it without touching process-global env.
    pub sample_buffer_opt_in: bool,
    /// Items already given the one-time "Dolby Vision Profile 5 — colors can't be
    /// shown correctly" toast (macos-video-smoothness §2), so replay/seek/probe
    /// races can't re-toast. Index-keyed — cleared with the other per-deck caches.
    pub dovi_warned: std::collections::HashSet<usize>,
    /// `PB_TRACE` session-smoothness diag bookkeeping: the last emitted
    /// `(session, at, dropped-count)`, so `poll_video` prints the dropped-frame
    /// line ~every 2 s with a delta (macos-video-smoothness §4 — the Session
    /// route's analog of the sample-buffer `sb-play diag`). Dev-only telemetry;
    /// never read when `PB_TRACE` is off.
    pub video_diag_last: Option<(crate::video::VideoSessionId, Instant, u64)>,
    /// How fast films and songs play (task #201).
    pub speeds: crate::playback_speed::Speeds,
    /// macOS archive-video handoff: the in-RAM container bytes for the session the core
    /// just emitted `PlayVideoBytes` for, stashed for the shell to pull once
    /// (`take_pending_video_bytes`) and serve to `AVPlayer` via a resource loader. RAM-only,
    /// never written to disk (privacy #2). `None` except in the brief emit→pull window.
    pub pending_video_bytes: Option<Arc<Vec<u8>>>,
    /// macOS archive-video **poster** handoff: container bytes stashed per request id for the
    /// shell to pull (`take_pending_poster_bytes`), generate a poster frame with
    /// `AVAssetImageGenerator`, and feed back via `video_poster_ready`. RAM-only. Keyed by id
    /// so multiple prefetch posters can be in flight. See the plan doc.
    pub pending_poster_bytes: std::collections::HashMap<u64, Arc<Vec<u8>>>,
    /// Monotonic poster-request id (pairs a `RequestVideoPoster` with its `video_poster_ready`).
    pub poster_req_seq: u64,
    /// Archive-video items with a poster request **in flight** (macOS), so the tick doesn't
    /// re-request while one is pending — mapped to the request id that owns the marker
    /// (#119 diff review: item indices are deck-relative, so `video_poster_ready` validates
    /// the id, or a pre-deck-change straggler for old-item-N could consume the NEW deck's
    /// item-N marker and install another deck's pixels as current). Cleared when
    /// `video_poster_ready` lands (or the deck changes) — so a revisit after ring eviction
    /// re-requests and regenerates the poster.
    pub poster_inflight: std::collections::HashMap<usize, u64>,
    /// Off-thread archive-video poster byte reads (macOS): a worker reads the entry's bytes
    /// (a ZIP inflate mustn't block the event loop, esp. when prefetching several ahead) and
    /// sends `(request_id, item, bytes)`; the tick drains this, stashes the bytes, and emits
    /// `RequestVideoPoster`. Empty bytes = a read error (the tick clears the in-flight guard).
    pub poster_read_tx: std::sync::mpsc::Sender<(u64, usize, Arc<Vec<u8>>)>,
    pub poster_read_rx: Receiver<(u64, usize, Arc<Vec<u8>>)>,
    /// Off-thread archive-video **playback** byte read (macOS): pressing `P` on an archive
    /// entry reads its container bytes on a worker (a large ZIP inflate mustn't block the
    /// event loop), then the tick — if the session is still current — stashes them and emits
    /// `PlayVideoBytes`. Payload: `(session_id, entry_name, bytes)`; empty = read error.
    pub video_read_tx: std::sync::mpsc::Sender<ReadFilm>,
    pub video_read_rx: Receiver<ReadFilm>,
    /// Last held-key video seek step (task #79 phase 6): the app's own repeat
    /// timer (OS key-repeat stays ignored, like every other held action).
    pub video_seek_last: Option<Instant>,
    /// A delete blocked by a still-retiring video reader, awaiting its bounded
    /// retry (task #79 phase 7 — the delete-while-playing case).
    /// The Quick Sort worker (task #136), spawned on the first sort so a session that never
    /// uses the feature starts no thread. `poll_quick_sort` drains its results each tick.
    ///
    /// RAM-only and dropped on exit like every other runtime cache (privacy #2): there is no
    /// on-disk queue, so an unfinished sort simply never happened.
    pub quick_sort_queue: Option<crate::quick_sort::SortQueue>,
    /// Asked to quit while files were still being sorted or exported: quit when they're done.
    pub quit_waits: QuitWait,
    /// What went wrong while quitting waited. A host whose window is closed shows it all at once.
    pub quit_failures: Vec<String>,
    /// A photo came back into the deck while the folder is still loading, perhaps not in its
    /// place, so the next batch rebuilds the deck instead of adding to its end.
    pub deck_reordered: bool,
    /// Image export (task #89): frozen requests, the write worker, in-flight exports and the
    /// pinned-session export folder. One field, so the winit struct literal changes once.
    pub export: crate::export::ExportState,
    /// The text currently shown in the video position pill (`m:ss / m:ss`), so it
    /// re-rasterizes only when the second ticks over — not per frame.
    pub video_pill_text: Option<String>,
    /// Temporary reveal from a seek, step or pointer movement with `i` off.
    pub video_osd: Option<VideoOsd>,
    /// A geometry change (resize / scale mode) landed while a video owned the
    /// display: the re-decode + ring refill were deferred (they'd saturate the
    /// pool mid-playback); `stop_video` re-issues the prefetch.
    pub video_geometry_stale: bool,
    /// A resize in flight paused the playback (freeze together, resume
    /// together — the modal drag loop stalls the presenter while audio would
    /// play on); the resize-settle arm resumes it.
    pub video_paused_by_resize: bool,
    /// An animation decoded ahead (eager prep) and held ready for instant playback.
    pub prepared: Option<Prepared>,
    /// The item whose eager prep last failed. Not prepared again until the user
    /// leaves it (`stop_playback`); `P` still tries. Without it, an undecodable
    /// motion (a codec missing, a damaged `.mov`) was re-prepared every tick:
    /// ~150 decode threads a second, enough to starve the event loop.
    pub eager_prep_failed: Option<usize>,
    /// A Live Photo still being put back after its motion (task #216): set by
    /// `reland_current_still`, cleared when the still is bound again. No new motion
    /// starts while it is pending.
    pub live_reland: Option<usize>,
    /// Which player Live Photo motion uses (task #216). Read once at host construction
    /// (`LiveRoute::current`, the `BLAZE_LIVE_PHOTO` lever); tests set it directly.
    pub live_route: crate::animation::LiveRoute,
    /// A Live Photo motion session prepared on dwell for an instant `P` (task #216),
    /// RAM-only like any session; dropped on navigation and before file operations.
    pub prepared_live: Option<crate::video_session::PreparedLive>,
    /// Live Photo motion clips' header facts for Details (task #216), keyed by item; RAM-only,
    /// cleared with the deck.
    pub live_facts: HashMap<usize, crate::animation::LiveFacts>,
    /// The header read in flight for `live_facts`, off the event loop.
    pub live_facts_job: Option<(
        usize,
        std::sync::mpsc::Receiver<Option<crate::animation::LiveFacts>>,
    )>,
    /// Animation generation; bumped on navigate so a late decode for a past item is discarded.
    pub anim_gen: u64,
    /// The item the `▶ P` play hint was last shown for, so it isn't re-shown while parked.
    pub anim_hint_shown_for: Option<usize>,
    /// Frame-step hold timing (the `,`/`.` keys): when the hold started / last stepped.
    pub framestep_started: Option<Instant>,
    pub framestep_last: Option<Instant>,
    /// When to auto-revert a Live Photo's motion back to its still (after the clip plays once).
    pub live_revert_at: Option<Instant>,

    // --- Config (NS0 5.5 / Phase 0.5) ---
    /// The active keybindings (loaded from `keymap.toml`; editable via the shortcut editor).
    pub keymap: Keymap,
    /// Persisted user preferences (nav feel, defaults, saved window geometry). The hold loop
    /// reads them live; the Settings dialog edits + saves them. **Kept pristine** — CLI launch
    /// overrides never fold in here, so a save never leaks them to disk (task #78 / privacy #2).
    pub settings: Settings,
    /// Session-only CLI launch overrides (task #78), applied by [`AppCore::apply_launch_overrides`].
    /// Stored so the two settings read *live* (`--theme`, `--mute`) resolve through
    /// [`AppCore::effective_appearance`] / [`AppCore::effective_mute`] without mutating (and thus
    /// persisting) [`Self::settings`]. Default = no overrides.
    pub launch: LaunchOverrides,

    // --- Effect sink (NS0 5.5 / Phase 0.1) ---
    /// Orchestration pushes [`CoreEffect`]s here instead of touching the OS directly; the
    /// shell's `drain_effects` executes them (the one place winit/muda/rfd/objc2 lives). Owned
    /// by the core so methods moved onto `impl AppCore` can emit effects without a threaded sink.
    pub effects: Vec<CoreEffect>,
}
