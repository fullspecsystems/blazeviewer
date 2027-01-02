#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Blaze Viewer — the application shell (Phase 3: the prefetch engine).
//!
//! A chrome-less, fit-to-screen viewer built to **hold a key and blaze**. Decode +
//! file I/O run on a priority worker pool (`decode_pool`), neighbors are decoded
//! *ahead* of you and uploaded into a resident GPU texture ring, so a keypress is
//! a **rebind, never a decode or upload**. Advance is **gated on readiness**:
//! every photo is shown in order (none skipped); a cache miss holds the previous
//! frame until its decode lands, then shows it — blaze speed is min(refresh, decode).
//!
//!   space       next photo  ·  ⌫  previous photo
//!   ← / →       previous / next photo when it fits; pan when it doesn't
//!   ↑ / ↓       pan (hold; accelerates)
//!   p / enter   open an archive or PDF, play or pause a video
//!   x           random photo (precomputed shuffle; hold to blaze)
//!   z / shift+x  previous random photo (step back through the random walk)
//!   = / -       zoom in / out (hold; accelerates; numpad +/- too)
//!   8 / 9       scaling mode: fit / fill (all prefetched)
//!   0           toggle original 1:1 ↔ fit
//!   r / Shift+R rotate 90° clockwise / counter-clockwise (per-image, RAM-only)
//!   Alt+R       toggle recursive subfolder scan (keeps the current photo)
//!   o / Shift+O open file(s) / open a folder (native picker)
//!   F11 / Alt+Enter  toggle fullscreen <-> windowed
//!   i / Shift+I info panel (path · WxH · codec) / full-EXIF "nerd" panel
//!   / or ?      keybindings help overlay
//!   esc         quit
//!
//! Usage:
//!   cargo run -p blaze-app --release -- "D:\Media\Pictures\2003\Halloween"
//!   cargo run -p blaze-app --release -- "D:\Media\Pictures" -r          # recurse subfolders
//!   cargo run -p blaze-app --release -- "D:\Media\Pictures" -r --windowed --metrics

// blaze-app is the **Windows/Linux** winit shell — macOS ships via the native SwiftUI host
// (mac/ + the blaze-mac-ffi staticlib), which never links this crate (task #70 — the NS0–NS2
// rearchitecture made the host the mac app). The unsupported-target guard lives in build.rs:
// a build-script check fails with one clean message on macOS/other targets, instead of a rustc
// cascade from the (intentionally) macOS-incomplete source here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Icon, Window, WindowId};

use blaze_core::open::{self, Source};
use blaze_core::{Playlist, ResidentRing};
use blaze_decode::{decode_bytes, FitBox};
use blaze_render::{Renderer, ViewTransform, WgpuRenderer};
use blaze_source::ItemSource;

mod accent;
mod access;
mod blaze_key_winit;
mod browse_egui;
#[cfg(windows)]
mod browse_native;
mod browse_pane;
mod browse_places;
mod browse_watch;
mod clipboard;
#[cfg(windows)]
mod darkmode;
mod default_app;
mod dialog;
#[cfg(target_os = "linux")]
mod display_awake;
mod egui_overlay;
mod egui_shot;
mod file_clipboard;
mod foreground;
mod hud_gallery;
#[cfg(windows)]
mod keyboard_layout;
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
mod kinds_menu;
mod live_audio;
mod md;
mod menu;
mod menu_loop;
#[cfg(windows)]
mod menu_native;
#[cfg(windows)]
mod motion;
#[cfg(target_os = "linux")]
#[path = "motion_linux.rs"]
mod motion;
mod network_drive;
mod network_sheet;
mod open_with;
mod panels_ui;
mod passing;
mod pattern_row;
#[cfg(all(
    unix,
    not(target_os = "macos"),
    any(feature = "livephoto", feature = "ffvideo")
))]
mod pulse;
mod rename_dialog;
mod render_monitor;
mod reveal;
mod save_dialog;
#[cfg(any(windows, test))]
mod screens;
mod sdf_rect;
mod shaped_text;
// Windows single-instance: elect one primary process, forward later launches
// (Explorer double-click / multi-select) to it via WM_COPYDATA (task #14).
// Only the speech engine downloads code so far (task #308); widen with the next code component.
#[cfg(all(windows, feature = "speech"))]
mod code_trust;
mod search_keys;
#[cfg(windows)]
mod single_instance;
#[cfg(windows)]
mod speech;
mod stall_watch;
#[cfg(windows)]
mod system_dialog;
mod text_menu;
mod text_page;
mod text_tab;
mod toolbar;
#[cfg(windows)]
mod toolbar_native;
#[cfg(windows)]
mod touchpad;
// The speech engine's files as downloaded components (tasks #305, #308), written by scripts/publish-speech-engine.ps1.
// x64 only so far: ARM64 has no published engine yet and keeps the one beside the program.
#[cfg(all(windows, target_arch = "x86_64", feature = "speech"))]
#[path = "speech_parts_x64.rs"]
mod speech_parts;
#[cfg(feature = "speech")]
mod transcribe;
mod video_audio;
// WASAPI shared-mode render engine for the Windows video-audio backend (MF Source
// Reader → PCM → WASAPI); the video_audio.rs Windows imp is a thin front over it.
#[cfg(windows)]
mod stream_resample;
mod unseen;
mod waits;
#[cfg(windows)]
mod wasapi_audio;
// Velopack per-user installer lifecycle hooks + background auto-update (Windows ship path).
mod update;
mod win_console;
// The action vocabulary, physical-key model, keymap, and slideshow timing now live
// in the platform-neutral `blaze-app-core` (NS0). Re-export them at the crate root so
// the existing `crate::action` / `crate::keymap` / `crate::blaze_key` / `crate::slideshow`
// paths in the winit shell modules (and the `use action::…` lines below) keep
// resolving unchanged.
use blaze_app_core::{
    action, blaze_key, contract, keymap, opening, slideshow, AppCore, ArchiveScope, Nav,
    UndoAction, Viewport,
};
// The HUD CPU compositor (info panel / toasts / pie / chip) and its Font Awesome icon
// rasterizer now live in the shell-neutral `blaze-hud` crate (NS0). Re-export them at the
// crate root so the existing `crate::hud` / `crate::icon` / bare `hud::…` / `icon::…`
// paths across the winit shell modules keep resolving unchanged.
pub use blaze_hud::{hud, icon};
// Persisted preferences model now lives in blaze-app-core (NS0 5.5). Re-export at the crate
// root so `crate::settings` / bare `settings::…` across main.rs + dialog.rs stay unchanged.
pub use blaze_app_core::settings;
// The animation model (Playback + the decode/prep state types) now lives in blaze-app-core (NS0
// 5.5); re-export so `crate::animation` / bare `animation::…` stay unchanged.
pub use blaze_app_core::animation;

use action::Action;
use blaze_app_core::decode_pool::{recommended_workers, DecodeFn, DecodePool};
use hud::Hud;
use keymap::Keymap;
use live_audio::LiveAudio;
use menu::MenuAction;
// Engine tuning constants + pure helpers migrated to blaze-app-core (NS0 5.5 / Phase B) so the
// orchestration methods that use them can live on `AppCore`. The shell still shares several.
use blaze_app_core::engine::{
    file_name_of, fresh_shuffle_seed, ring_capacity, scale_mode_of, window_for_capacity,
    RING_BUDGET_BYTES,
};
// Only the order-guarantee tests decode inline now (the runtime paths go through the pool);
// gate the import so a release build doesn't see it as unused (task #18 finding #5).
#[cfg(test)]
use blaze_app_core::engine::decode_item;
use blaze_app_core::metrics::StageTimes;
// Playlist-resolution currency migrated to blaze-app-core (NS0 5.6 Step 2): the `Resolved` snapshot
// The resolver *functions* still run on the shell's archive worker thread (which stays here
// until #126 step 2); they produce these core types. `ScanUpdate` went with the walk.
use blaze_app_core::scan::{self, Resolved};
// Re-export so the shell's `ScanProgress` refs + dialog.rs's `crate::ScanProgress` stay unchanged.
pub use blaze_app_core::archive;
pub use blaze_app_core::scan::ScanProgress;

use blaze_app_core::engine::POOL_BUDGET_BYTES;
/// Per-decode wall time *as the pool sees it* (i.e. under real concurrent load),
/// printed with the `--metrics` report. Isolated decode is fast; this shows how much
/// 8-way contention inflates it (it's how the RAW-demosaic-on-preview stall was
/// found). Only recorded under `--metrics` (the flag below), so it's zero-overhead
/// and unbounded-growth-free in normal runs.
static POOL_DECODE_MS: std::sync::Mutex<Vec<(f64, String)>> = std::sync::Mutex::new(Vec::new());
/// Whether `--metrics` is on (gates the `POOL_DECODE_MS` recording in the off-thread
/// decode closure, which has no access to the `StageTimes`).
static METRICS_ON_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// NOTE (task #126 step 1): `SCAN_DIALOG_DELAY` lived here, and independently in the macOS
// shell at the same 250 ms — one value, two sources of truth. It is now
// `blaze_app_core::dir_scan::SCAN_DIALOG_DELAY`, applied by the core's `scan_status().slow`.

/// How often the scan card is re-rasterized at most. The live current-folder line changes per
/// directory (fast); throttling the rebuild keeps the software composite off the hot path
/// while the displayed path/count lag by at most this. Show/hide is immediate.
const SCAN_CARD_REFRESH: Duration = Duration::from_millis(120);

/// Play-hint flash timing (SwiftUI parity): fade in, hold, then fade out — unless the pointer
/// holds it open (see [`App::tick_play_hint`]).
const PLAY_HINT_FADE_IN: Duration = Duration::from_millis(200);
const PLAY_HINT_HOLD: Duration = Duration::from_secs(3);
const PLAY_HINT_FADE_OUT: Duration = Duration::from_millis(250);
/// The overlay fade (info line / tree / Inspector): quick in (appearing should
/// feel immediate), slower out (auto-hide reads as a deliberate dissolve).
const INFO_FADE_IN: Duration = Duration::from_millis(100);
const INFO_FADE_OUT: Duration = Duration::from_millis(250);
/// Delay before the toolbar's "Press F to exit" fullscreen hint appears, so it lands after the
/// borderless-fullscreen transition has settled rather than flickering over the windowed frame.
const FULLSCREEN_HINT_DELAY: Duration = Duration::from_millis(500);

/// Shell-side fade bookkeeping for one overlay layer: stamps are set on the
/// visibility **edge** (`edge`, called every turn — renders aren't guaranteed),
/// and the last content is retained so the out-ramp keeps drawing after the
/// core has hidden it (`resolve`, folded into the snapshot per render).
struct PanelFade<T> {
    last: Option<T>,
    was_visible: bool,
    shown_at: Option<Instant>,
    vanished_at: Option<Instant>,
}

impl<T: Clone> PanelFade<T> {
    fn new() -> Self {
        Self {
            last: None,
            was_visible: false,
            shown_at: None,
            vanished_at: None,
        }
    }

    /// Track a visibility edge; `true` when the overlay needs a re-render.
    fn edge(&mut self, visible: bool, now: Instant) -> bool {
        if visible == self.was_visible {
            return false;
        }
        self.was_visible = visible;
        if visible {
            self.shown_at = Some(now);
            self.vanished_at = None;
        } else {
            self.shown_at = None;
            if self.last.is_some() {
                self.vanished_at = Some(now);
            }
        }
        true
    }

    /// It's there or not without a fade, as its file has just come.
    fn at_once(&mut self, visible: bool) {
        *self = Self::new();
        self.was_visible = visible;
    }

    /// Still mid fade-out — keeps the overlay compositing + rendering.
    fn fading_out(&self) -> bool {
        self.vanished_at
            .is_some_and(|at| at.elapsed() < INFO_FADE_OUT)
    }

    /// Fold the fade into a snapshot slot: ramp a present value in; replay the
    /// retained one on the way out. Returns the fade for the drawn content.
    fn resolve(&mut self, slot: &mut Option<T>, now: Instant) -> f32 {
        match slot.take() {
            Some(v) => {
                let fade = self
                    .shown_at
                    .map(|s| now.duration_since(s).as_secs_f32() / INFO_FADE_IN.as_secs_f32())
                    .unwrap_or(1.0)
                    .min(1.0);
                self.last = Some(v.clone());
                *slot = Some(v);
                fade
            }
            None => {
                if let (Some(last), Some(gone)) = (self.last.as_ref(), self.vanished_at) {
                    let t = now.duration_since(gone).as_secs_f32() / INFO_FADE_OUT.as_secs_f32();
                    if t < 1.0 {
                        *slot = Some(last.clone());
                        return 1.0 - t;
                    }
                    self.last = None;
                    self.vanished_at = None;
                }
                1.0
            }
        }
    }
}

/// Whether an Escape press should quit, given an optional "ignore Esc until"
/// guard set briefly after the file picker closes (to swallow the stray Esc that
/// dismissed it). Quits when there is no guard, or it has already expired.
fn esc_quits(guard: Option<Instant>, now: Instant) -> bool {
    match guard {
        Some(until) => now >= until,
        None => true,
    }
}

/// Whether a key event is a press winit fabricated because the window just gained focus. winit
/// (Windows and X11) replays every physically held key as a new press on focus gain, marked
/// `is_synthetic` but with `repeat: false`, so nothing downstream can tell it from a real press.
/// It is not a key going down, which is all `CoreEvent::KeyDown` is meant to report.
///
/// How it bites (#138): egui fires a focused button on key *press*, so the Enter that confirms a
/// delete closes the dialog while the key is still down. Focus returns to the main window, the
/// dialog guard is already off, and the replayed Enter ran its viewer action on top of the delete.
///
/// Presses only: the fabricated *release* on focus loss is part of the held-key release net.
fn is_focus_replay_press(is_synthetic: bool, state: ElementState) -> bool {
    is_synthetic && state == ElementState::Pressed
}

/// `PB_DOOR_DIAG=1` → shell-side overlay/door diagnostics to stderr (dev-only; zero cost when
/// off). Same env as the core's `door_diag`, so the shell's overlay lines interleave with the
/// core's deck/draw lines in one capture when chasing the "door card stuck over a photo" bug.
fn door_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PB_DOOR_DIAG").is_some())
}

/// Build the winit event loop. On Linux, prefer the **X11 (XWayland) backend inside
/// WSL**: WSLg's RDP→Wayland input bridge sends bogus keycodes that overflow-panic
/// winit's Wayland backend (`key + 8` on e.g. Alt+Right — unfixed upstream as of
/// winit 0.30.13), and its Wayland connection also drops on display hiccups, while
/// XWayland is stable. A real Linux desktop keeps winit's normal preference (Wayland
/// when available). `PB_BACKEND=wayland|x11` overrides in either direction.
fn build_event_loop() -> Result<EventLoop<()>, winit::error::EventLoopError> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use winit::platform::wayland::EventLoopBuilderExtWayland as _;
        use winit::platform::x11::EventLoopBuilderExtX11 as _;
        let mut builder = EventLoop::builder();
        let in_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::fs::metadata("/proc/sys/fs/binfmt_misc/WSLInterop").is_ok();
        let x11_available = std::env::var_os("DISPLAY").is_some();
        match std::env::var("PB_BACKEND").as_deref() {
            Ok("x11") => {
                builder.with_x11();
            }
            Ok("wayland") => {
                builder.with_wayland();
            }
            _ if in_wsl && x11_available => {
                eprintln!(
                    "{}: WSL detected — using the X11 (XWayland) backend \
                     (set PB_BACKEND=wayland to override)",
                    blaze_app_core::APP_NAME
                );
                builder.with_x11();
            }
            _ => {}
        }
        builder.build()
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    EventLoop::new()
}

/// The letter a `KeyCode` names (`KeyA` → `'a'`), for the menu-bar mnemonics.
#[cfg(all(unix, not(target_os = "macos")))]
fn letter_of(code: KeyCode) -> Option<char> {
    use KeyCode::*;
    const MAP: [(KeyCode, char); 26] = [
        (KeyA, 'a'),
        (KeyB, 'b'),
        (KeyC, 'c'),
        (KeyD, 'd'),
        (KeyE, 'e'),
        (KeyF, 'f'),
        (KeyG, 'g'),
        (KeyH, 'h'),
        (KeyI, 'i'),
        (KeyJ, 'j'),
        (KeyK, 'k'),
        (KeyL, 'l'),
        (KeyM, 'm'),
        (KeyN, 'n'),
        (KeyO, 'o'),
        (KeyP, 'p'),
        (KeyQ, 'q'),
        (KeyR, 'r'),
        (KeyS, 's'),
        (KeyT, 't'),
        (KeyU, 'u'),
        (KeyV, 'v'),
        (KeyW, 'w'),
        (KeyX, 'x'),
        (KeyY, 'y'),
        (KeyZ, 'z'),
    ];
    MAP.iter().find(|(k, _)| *k == code).map(|&(_, c)| c)
}

/// Collect monitor bounds as `(x, y, w, h)` physical-pixel rects in virtual-desktop
/// space — the shape [`settings::geometry_on_screen`] checks a saved window against
/// to decide if restoring it would land off-screen (#1).
fn collect_monitor_rects(
    monitors: impl Iterator<Item = winit::monitor::MonitorHandle>,
) -> Vec<(i32, i32, u32, u32)> {
    monitors
        .map(|m| {
            let p = m.position();
            let s = m.size();
            (p.x, p.y, s.width, s.height)
        })
        .collect()
}

/// How far a touch contact must travel before it counts as a drag rather than a tap,
/// in physical pixels. Real hardware reports a pixel or two of jitter inside even a
/// deliberate 70 ms tap (measured on a SiS `VID_0457` panel), and forwarding that as
/// pointer motion micro-pans the photo out from under the finger.
const TOUCH_SLOP_PX: f64 = 8.0;

/// How long one still finger must rest before it opens the photo context menu — the
/// touch stand-in for a right-click. Windows' own press-and-hold never fires here:
/// the window is registered for native touch, so the OS does no gesture arbitration
/// on our behalf at all.
const TOUCH_LONG_PRESS: Duration = Duration::from_millis(500);

/// The longest a two-finger contact can last and still read as a tap rather than a
/// pinch that happened to end near where it started.
const TOUCH_TWO_FINGER_TAP_MAX: Duration = Duration::from_millis(300);

/// The longest a single still contact can rest and still count as a tap.
const TOUCH_TAP_MAX: Duration = Duration::from_millis(300);

/// The longest gap between two taps for the second to read as a double-tap.
const TOUCH_DOUBLE_TAP_GAP: Duration = Duration::from_millis(300);

/// How far apart two taps may land and still be one double-tap, in physical pixels.
/// Generous next to [`TOUCH_SLOP_PX`]: a finger rarely returns to the same pixel.
const TOUCH_DOUBLE_TAP_SLOP_PX: f64 = 48.0;

/// Relative separation change below which a pinch sample is discarded, so two fingers
/// resting on the glass can't creep the zoom.
const TOUCH_PINCH_MIN_DELTA: f64 = 0.002;

/// How far back the lift velocity is measured for a fling. A single frame's delta is far
/// too noisy to throw with — it is the usual reason hand-rolled inertia feels erratic —
/// while ~80 ms is short enough to still be the flick the user just made.
const TOUCH_FLING_WINDOW: Duration = Duration::from_millis(80);

/// `PB_TOUCH_DIAG=1` — stderr trace of the gesture recognizer below (the house
/// targeted-diag pattern; see *Instrumentation* in CLAUDE.md). Off by default.
fn touch_diag(msg: &str) {
    if std::env::var_os("PB_TOUCH_DIAG").is_some() {
        eprintln!("[touch] {msg}");
    }
}

/// One live touch contact.
#[derive(Clone, Copy)]
struct TouchPoint {
    id: u64,
    /// Where it landed, in physical window pixels — the anchor for the slop test.
    origin: (f64, f64),
    /// Where it is now.
    pos: (f64, f64),
}

/// State for the touch gesture in progress.
///
/// Windows hands us every finger as an independent contact and — because winit
/// registers the window for native touch — performs **no** gesture arbitration for
/// us: no tap, no press-and-hold, no pinch. Every gesture is recognized here.
#[derive(Default)]
struct TouchState {
    /// Live contacts in landing order; only the first two drive anything.
    points: Vec<TouchPoint>,
    /// When the first contact of this gesture landed — the long-press clock.
    started: Option<Instant>,
    /// Set once any contact clears [`TOUCH_SLOP_PX`]. Kills both the long-press and
    /// the two-finger tap, since each requires stillness.
    slipped: bool,
    /// A second finger joined: this gesture is a pinch and can never become a pan.
    multi: bool,
    /// Contact separation at the last pinch sample.
    pinch_base: Option<f64>,
    /// The long-press already fired; don't fire it twice in one gesture.
    long_fired: bool,
    /// The opening contact landed on a folder-tree row, so this gesture is a tree
    /// click — never a photo tap, and never half of a double-tap.
    tree_hit: bool,
    /// The opening contact landed on a text. While another file is there, the gesture does nothing
    /// (`App::fingers_are_astray`).
    on_text: bool,
    /// Recent positions of the primary contact, for the lift velocity estimate. Trimmed by
    /// [`TOUCH_FLING_WINDOW`] when read, capped by length as it grows.
    samples: Vec<(Instant, (f64, f64))>,
    /// Recent contact separations during a pinch, for the release zoom velocity.
    pinch_samples: Vec<(Instant, f64)>,
    /// Contacts the egui overlay claimed on their `Started`, and therefore owns until
    /// they lift. Deliberately kept *out* of `points`: a panel-owned finger must never
    /// be able to masquerade as a second contact on the photo (which is what turned a
    /// one-finger swipe into a pinch).
    overlay_ids: HashSet<u64>,
}

impl TouchState {
    /// Separation between the first two contacts, if both are down.
    fn spread(&self) -> Option<f64> {
        match self.points.as_slice() {
            [a, b, ..] => {
                let dx = a.pos.0 - b.pos.0;
                let dy = a.pos.1 - b.pos.1;
                Some((dx * dx + dy * dy).sqrt())
            }
            _ => None,
        }
    }

    /// Midpoint of the first two contacts — the anchor a pinch zooms about.
    fn midpoint(&self) -> Option<(f64, f64)> {
        match self.points.as_slice() {
            [a, b, ..] => Some(((a.pos.0 + b.pos.0) / 2.0, (a.pos.1 + b.pos.1) / 2.0)),
            _ => None,
        }
    }

    /// When this gesture's long-press comes due, if one is still possible. Folded into
    /// the event loop's wake calc so a resting finger actually wakes the loop.
    /// Velocity of the primary contact in physical px/sec, measured across the last
    /// [`TOUCH_FLING_WINDOW`] rather than from the final delta.
    ///
    /// Measured against `now` (the lift) rather than the newest sample, which gives the
    /// rest-then-lift case for free: hold the photo still for a moment before letting go
    /// and every sample falls outside the window, so it reads as a placement — zero
    /// velocity — instead of throwing at whatever speed the finger last happened to have.
    fn fling_velocity(&self, now: Instant) -> (f32, f32) {
        let Some(&(_, last_pos)) = self.samples.last() else {
            return (0.0, 0.0);
        };
        let cutoff = now.checked_sub(TOUCH_FLING_WINDOW).unwrap_or(now);
        let Some(&(t0, p0)) = self.samples.iter().find(|(t, _)| *t >= cutoff) else {
            return (0.0, 0.0);
        };
        let dt = now.saturating_duration_since(t0).as_secs_f32();
        if dt <= 0.0 {
            return (0.0, 0.0);
        }
        (
            ((last_pos.0 - p0.0) as f32) / dt,
            ((last_pos.1 - p0.1) as f32) / dt,
        )
    }

    /// Zoom velocity at release in **log space** (e-folds/sec), from the recent pinch
    /// separations. Same window and same rest-then-lift semantics as
    /// [`fling_velocity`](Self::fling_velocity): settle on a size before letting go and the
    /// samples age out, so it reads as a placement rather than a throw.
    fn zoom_fling_velocity(&self, now: Instant) -> f32 {
        let Some(&(_, last_spread)) = self.pinch_samples.last() else {
            return 0.0;
        };
        let cutoff = now.checked_sub(TOUCH_FLING_WINDOW).unwrap_or(now);
        let Some(&(t0, s0)) = self.pinch_samples.iter().find(|(t, _)| *t >= cutoff) else {
            return 0.0;
        };
        let dt = now.saturating_duration_since(t0).as_secs_f32();
        if dt <= 0.0 || s0 <= 1.0 || last_spread <= 1.0 {
            return 0.0;
        }
        (last_spread / s0).ln() as f32 / dt
    }

    fn long_press_due(&self) -> Option<Instant> {
        if self.long_fired || self.slipped || self.multi || self.points.len() != 1 {
            return None;
        }
        self.started.map(|s| s + TOUCH_LONG_PRESS)
    }
}

/// A playing song's place: on its waveform and on the bar, its chapter, its speed and the line being said.
type SongPlace = (i64, i64, Option<usize>, u32, Option<Duration>);

/// What the Transcript tab shows: how many paragraphs, sentences in the last, and the heard sentence.
type TranscriptSig = (usize, usize, Option<(usize, usize, usize)>);

struct App {
    /// The winit window (NS0: shell-owned — `WinitShell` in the eventual crate split).
    /// `None` until `resumed` creates it; always in lockstep with `core.renderer`, which
    /// is created on this window's surface.
    window: Option<Arc<Window>>,
    /// The platform-neutral orchestration state (NS0 step 5, ADR-021), reached as
    /// `self.core.*`. Grown incrementally off this shell; it now owns the held-key /
    /// input / self-paced-advance timing, the view + geometry transform, the metadata
    /// caches, the whole prefetch/decode/residency engine, the metrics, the nav/playlist
    /// state, the HUD overlay state + compositor (`blaze-hud`), and the renderer. Only the
    /// OS window handle stays shell-owned; the `handle(CoreEvent)` dispatch follows.
    core: AppCore,

    /// Files dropped on the window this burst; winit delivers one event per file,
    /// so they're coalesced here and applied once in `about_to_wait`.
    pending_drops: Vec<PathBuf>,
    /// The native menu bar (windowed mode only). Built once, kept alive here so its
    /// native handle outlives the window. `None` until the first window is created.
    // Read only by the Windows/macOS native-menu paths; on Linux it's held but never read.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    menu: Option<muda::Menu>,
    /// The "Save Rotation" menu item, kept so its enabled state can be toggled at
    /// runtime (only enabled when the current photo has an unsaved rotation on an
    /// EXIF-writable file).
    save_rotation_item: Option<muda::MenuItem>,
    /// File ▸ Export as PNG… (task #89), enabled from `AppCore::can_export`.
    export_item: Option<muda::MenuItem>,
    /// File ▸ Show Last Export in File Explorer (task #89), enabled once something exported.
    reveal_last_export_item: Option<muda::MenuItem>,
    /// The File ▸ Show in Finder/Explorer menu item, enabled for files and Blu-ray features.
    reveal_item: Option<muda::MenuItem>,
    page_jump_item: Option<muda::MenuItem>,
    /// The File ▸ Stop Scanning menu item, enabled only while a folder scan is streaming in.
    cancel_scan_item: Option<muda::MenuItem>,
    /// The Edit ▸ Undo menu item, kept so its title + enabled state can mirror the top of
    /// the undo stack at runtime.
    undo_item: Option<muda::MenuItem>,
    selection_items: Option<menu::SelectionItems>,
    /// Whether Browse had the keys when Select Checked Files was last enabled or not (task #361).
    browse_menu_keys: Option<bool>,
    /// Whether Browse was on screen when the pane was last brought up to date.
    browse_synced: Option<bool>,
    /// The dialog for renaming many files (task #369): what somebody typed in it stays while Blaze runs.
    rename_dialog: rename_dialog::RenameDialog,
    /// Files dropped on the window arrive here: winit has drops on Windows and X11, not yet on Wayland (task #375).
    drops_arrive: bool,
    /// What File ▸ Rename says now, so that the native items change only when it does.
    rename_menu_shown:
        std::cell::RefCell<Option<std::sync::Arc<blaze_app_core::command_target::FileCommands>>>,
    /// What File ▸ Move and Copy Checked Files say now (`Some(None)`: grey).
    put_menu_shown: std::cell::RefCell<Option<Option<[String; 2]>>>,
    /// The folder that File ▸ Move and Copy Checked Files name: a click goes there, even if it has gone meanwhile, and
    /// never elsewhere (Rowan).
    put_menu_to: std::cell::RefCell<Option<PathBuf>>,
    /// Whether Edit ▸ Select All says so now, or Check All.
    all_label_shown: Option<bool>,
    /// Whether the core knows the fixed drives yet, for the address bar's offers.
    told_own_drives: Option<u64>,
    /// How many menus had opened when the core was last told, and whether it was told one is open (`menu_loop`).
    menus_seen: u64,
    menu_told_open: bool,
    /// A file Blaze can't show, while somebody is asked whether it opens elsewhere (task #411), with what Windows said
    /// about its ending then; and after an Open, the program's class, until the core says to open it.
    elsewhere_asked: Option<ElsewhereAsked>,
    /// The card of a selected file that Blaze can't show (task #452), and what the system says about its ending.
    other_card: Option<(panels_ui::other_card::Shown, open_with::Usual)>,
    /// What the system is asked about a folder on another computer (task #432), and the sheet that's about to open for one.
    network: network_drive::Network,
    network_sheet: Option<network_sheet::Sheet>,
    /// The folders Browse lists are watched for new files (task #362).
    browse_watch: Option<browse_watch::Watcher>,
    /// And whether Browse was on screen, with its sidebar, for New Folder and Show Sidebar.
    browse_menu_shown: Option<Option<bool>>,
    /// The layout View ▸ Browse as Grid and as List show checked: none while Browse is off screen.
    browse_menu_layout: Option<Option<blaze_app_core::browse::Layout>>,
    /// Image ▸ Next + Playback ▸ Play/Pause, whose shortcut hints swap while a live video
    /// owns Space (task #142).
    context_hint_items: Option<menu::ContextHints>,
    /// The items labelled from the keymap, and the keymap they were last labelled for: a key
    /// changed in Settings shows in the menu at once.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    key_hints: Option<(menu::KeyHints, Keymap)>,
    /// Image ▸ Pin for Compare (task #43): enabled with a photo shown; checked while the
    /// displayed photo IS the pin.
    compare_pin_item: Option<muda::CheckMenuItem>,
    /// Image ▸ Compare with Pinned (the `Y` flip): enabled once a pin exists.
    compare_toggle_item: Option<muda::MenuItem>,
    /// The View-menu checkable items (scale mode / recursive / fullscreen / info), kept
    /// so their checked state can mirror the live app state at runtime.
    view_checks: Option<menu::ViewChecks>,
    /// The last [`contract::MenuState`] pushed to the native menu — the single cache
    /// behind [`App::apply_menu_state`]. Every runtime menu mirror (checkmarks, Save
    /// Rotation / Stop Scanning / Undo enabled+label, the macOS native-fullscreen label,
    /// the Live Photo mute check) is diffed field-by-field against this, so the per-tick
    /// refresh only touches the OS for items that actually changed. `None` = nothing
    /// pushed yet (re-assert everything).
    menu_state: Option<contract::MenuState>,
    /// Whether the menu has been attached to the current window (`init_for_hwnd`),
    /// so fullscreen↔windowed toggles can show/hide it instead of re-initializing.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    menu_attached: bool,
    /// The Appearance mode last pushed to the OS-drawn chrome (title bar + native
    /// menu), so `apply_chrome_theme` (checked each `about_to_wait` turn) only
    /// touches the window when the preference actually changes. `None` = not yet
    /// applied.
    applied_appearance: Option<settings::AppearanceMode>,
    /// The `(accent source, custom color, resolved dark)` last pushed to `blaze_ui::set_accent`, so
    /// `apply_accent` (checked each `about_to_wait` turn) only re-resolves the chrome accent when
    /// the source, the custom color, or the theme (the legibility guard is theme-dependent)
    /// actually changes. `None` = not yet applied.
    applied_accent: Option<(settings::AccentSource, [u8; 3], bool)>,
    /// Live OS-accent subscription (Windows `ColorValuesChanged`) — held so the callback stays
    /// registered; on a change it flags `accent::take_os_accent_changed`, which invalidates
    /// `applied_accent` so the next turn re-resolves. Kept alive for its `Drop`, not read.
    #[allow(dead_code)]
    accent_watcher: Option<accent::AccentWatcher>,
    /// The open egui dialog window (Settings / About), or `None`. At most one at a
    /// time; its events are routed by window id in `window_event`.
    dialog: Option<dialog::DialogWindow>,
    /// The rename window (task #369), beside the viewer and holding nothing up: its own slot, so that the viewer, Browse
    /// and the other dialogs go on while it's open. It waits, as the viewer does, while `dialog` asks something.
    rename_window: Option<dialog::DialogWindow>,
    // Both worker handles and their generation counters now live on `AppCore` (task #126):
    // `core.dir_scan`, `core.archive_load`, and the single `core.bg` generation space they
    // share — which is what lets the core cancel a displaced worker of EITHER kind itself,
    // instead of each shell remembering to.
    /// A launch's paths, and its `--recursive` / `--no-recursive`, deferred until the window exists,
    /// so the viewer appears immediately and a slow / encrypted / failed open uses the spinner +
    /// dialogs instead of blocking startup or only logging. Fired once in `resumed`.
    pending_launch: Option<(Vec<PathBuf>, Option<bool>)>,
    /// The archive currently awaiting a password: set when the password prompt opens,
    /// re-opened with the entered password on submit, cleared on success / cancel.

    // --- Live Photo audio (the animation playback *state* moved to AppCore in NS0 5.5; this
    // ObjC `AVAudioPlayer` handle stays shell-owned, driven from `self.core.playback`) ---
    /// The Live Photo's audio (its `.mov` track), playing while the motion plays — the
    /// "cheap path" (task #38). `None` when nothing is playing / it's a silent clip / not
    /// a Live Photo. Dropped (which stops it) on pause-to-step, finish, or navigate.
    live_audio: Option<LiveAudio>,

    /// The video item's audio player + clock source (task #79 phase 5). Owned here
    /// (a platform object); driven by the `*VideoAudio` effects; sampled ~4×/s into
    /// `AppCore::video_audio_clock`. `None` = no video playing / silent clip.
    video_audio: Option<video_audio::VideoAudio>,
    /// Last time the video audio clock was sampled (throttles the bridge).
    video_audio_sampled_at: Instant,
    /// Whether the audio player has reported a non-Opening state yet — drives the
    /// adaptive sampling cadence (fast while opening, ~4 Hz after).
    video_audio_ready: bool,

    /// A dialog the orchestration layer asked the shell to open, deferred so the opener
    /// methods don't need the `ActiveEventLoop` (window creation lives in the shell's
    /// `drain_effects`, not scattered through orchestration). Only one dialog shows at a
    /// time, so it's an `Option`. Opened at the same boundary as `effects`. (NS0 dialog
    /// inversion; the shell owns `DialogWindow` outright in NS2.)
    pending_dialog: Option<DialogRequest>,
    /// The Settings window that `pending_dialog` opens starts on its Quick Sort tab (Configure
    /// Slots…). Taken by every `open_pending_dialog`, so it never outlives that one open.
    settings_at_quick_sort: bool,
    /// The core's requested next wake-up (`CoreEffect::SetWake`), stored by `drain_effects`
    /// and min'd with the shell's own dialog-repaint deadline in `about_to_wait` for the
    /// event loop's control-flow. `None` = the core is idle.
    requested_wake: Option<Instant>,

    /// The **egui rich-panel overlay** (task #54 Phase 4): Help, the Inspector, and the
    /// folder tree drawn as a real retained-mode UI over the photo, sharing the main
    /// renderer's device/queue. `None` until `resumed` creates the renderer. The winit
    /// shell sets the `native_*` panel flags so the core suppresses the CPU-HUD versions
    /// of these panels and drives this instead.
    egui_overlay: Option<egui_overlay::EguiOverlay>,
    /// The page of a text file (task #173), from the first one on.
    text_page: Option<text_page::TextPage>,
    /// Looking for words in it.
    text_find: text_page::find::Finder,
    /// The sides that the file's switch shows, if it's there, and whether the file before this turn of the loop had any.
    sides_shown: Option<blaze_app_core::app_core_impl::text_forms::Sides>,
    had_sides: bool,
    side_near: panels_ui::sides::Near,
    side_fade: PanelFade<panels_ui::sides::SideSwitch>,
    /// Wakes the event loop from another thread.
    wake: text_page::Wake,
    /// What screen readers read of the panels (task #416): made with the main window before it's first shown, as AccessKit
    /// wants, and handed to the overlay when that's made.
    overlay_access: Option<access::Access>,
    /// The toolbar's last-drawn state (task #61), diffed each turn so the overlay re-renders
    /// only when a button's state actually changes (the counter/play state change on nav).
    last_toolbar_state: Option<toolbar::ToolbarState>,
    /// When the egui overlay was last (re)rendered, used to floor animation-driven repaints to
    /// the refresh interval. egui asks for ASAP repaints while a control is hovered (tooltip)
    /// or a nav button is held; an unthrottled render→request_redraw loop would spin the event
    /// loop far above vsync (audible GPU coil-whine). See `update_overlay`.
    last_overlay_render: Option<Instant>,
    /// What the PDF text highlight (#182) last rendered showed: the overlay is re-rendered when
    /// the core's changes, since a selection change only redraws the photo.
    last_highlight_sig: Option<blaze_app_core::pdf_text::HighlightSig>,
    /// The single toolbar nav/random button currently pressed-and-held (hold-to-blaze). The core
    /// tracks one `pointer_nav`; this mirrors which button owns it so press/release edges are
    /// detected across frames. Cleared on release; the core also has a focus-loss safety net.
    toolbar_nav_held: Option<blaze_app_core::Action>,
    /// The toolbar as a window of Windows' own, unless `BLAZE_TOOLBAR=egui` asks for the egui strip (`toolbar_native`).
    #[cfg(windows)]
    native_toolbar: Option<toolbar_native::NativeToolbar>,
    /// A toast queued to appear at a later instant (message + fire time). Used for the toolbar's
    /// "Press F to exit" fullscreen hint: shown a beat *after* the click so it lands once the
    /// borderless-fullscreen transition has settled, not flickering over the windowed frame first.
    pending_toast: Option<(Instant, String)>,
    /// The last snapshotted info line + its appear/vanish stamps, driving the
    /// fade (the line keeps drawing briefly after the core hides it). Stamps are
    /// set by `update_overlay` on the visibility EDGE (it runs every turn;
    /// renders don't), never inside the render itself.
    last_info_line: Option<panels_ui::InfoLine>,
    movie_picker: Option<panels_ui::MoviePicker>,
    info_line_was_visible: bool,
    /// Whether the overlay has the check of a selected photo in it.
    selected_shown: (bool, Option<panels_ui::Count>),
    info_shown_at: Option<Instant>,
    info_vanished_at: Option<Instant>,
    /// Fade ramps for the folder tree + Inspector (same 100 ms in / 250 ms out).
    tree_fade: PanelFade<panels_ui::TreeFrame>,
    inspector_fade: PanelFade<panels_ui::InspectorFrame>,
    /// The date going by while someone moves fast (task #274), written once per photo, and its fade.
    passing: passing::Passing,
    date_fade: PanelFade<panels_ui::DatePill>,
    /// The Thumbnails strip's shell-side state (task #83): the egui texture cache + scroll
    /// bookkeeping. RAM-only, dropped on exit; the thumb *pixels* live in the core store.
    thumb_strip: panels_ui::ThumbStripState,
    /// The user-resizable left-pane width, shared by the Folders and Thumbnails tabs (task #83).
    /// Session-only (not persisted — a pane width isn't a viewing trace, but there's no settings
    /// field for it yet); starts at the default and is updated by the pane's drag handle.
    tree_width: f32,
    /// Browse in the system's own list control (task #260, `BLAZE_BROWSE=native`), made when it's first shown.
    #[cfg(windows)]
    browse_native: Option<browse_native::NativePane>,
    /// Browse drawn with egui (`BLAZE_BROWSE=egui`), and what was done in it during the last frame.
    browse_egui: browse_egui::EguiBrowse,
    browse_egui_events: Vec<browse_pane::Event>,
    /// The line between that pane and the picture, which can be dragged.
    browse_edge: browse_pane::Edge,
    /// Browse's width in points, which its right edge can be dragged to change. For as long as the app runs.
    browse_width: f32,
    /// Somebody has dragged Browse's edge: its width is theirs from then on, not a share of the window.
    browse_width_set: bool,
    /// The user-resizable Inspector width (task #83), same session-only story as `tree_width`.
    inspector_width: f32,
    /// Whether the pointer is over an egui panel/area, from the **live** pointer position
    /// hit-tested against the last frame's layout (not egui's stored, one-frame-late pointer).
    /// The shell is the single cursor writer ([`resolve_cursor`](Self::resolve_cursor)): over a
    /// panel it shows egui's hover cursor, over the photo the core's, and — lag-free — the
    /// resize arrow inside a reported handle zone. Updated on every `CursorMoved`.
    pointer_over_panel: bool,
    /// The last pointer position in **physical** window pixels (for the cursor resolve's
    /// geometric resize-zone hit-test). `None` until the first move / after the pointer leaves.
    last_pointer: Option<(f64, f64)>,
    /// The touch gesture in progress. See [`TouchState`] — and the
    /// `WindowEvent::Touch` arm for why touch needs handling here at all.
    touch: TouchState,
    /// The precision touchpad's Direct Manipulation viewport (task #158): a swipe and a pinch
    /// arrive through it as gestures instead of wheel messages. `None` until the window exists,
    /// or if it couldn't be set up (the wheel path then carries the touchpad, as before).
    #[cfg(windows)]
    touchpad: Option<touchpad::Touchpad>,
    /// Speak descriptions (task #159): SAPI on its own thread, started on the first speak.
    #[cfg(windows)]
    speech: speech::Speech,
    /// When and where the last single-finger tap lifted. Lives on the shell rather than
    /// in [`TouchState`], which is reset at the end of every gesture — a double-tap is
    /// by definition two gestures.
    last_tap: Option<(Instant, (f64, f64))>,
    /// The core's most-recent desired photo cursor (from `SetCursor`). Stored, not applied
    /// directly — `resolve_cursor` composes it with egui's want each frame so the two never
    /// fight over the window cursor (the resize-handle flicker).
    core_cursor: contract::CursorKind,
    /// The window cursor the shell last applied — so `resolve_cursor` only calls `set_cursor`
    /// on a real change (idempotent, no per-move thrash).
    applied_cursor: Option<CursorIcon>,
    cursor_hidden: bool,
    /// The left pane's resize-handle strip rect in egui **points** `[x0, y0, x1, y1]`, reported
    /// by the panel each render. `resolve_cursor` hit-tests the live pointer against it to show
    /// the resize arrow the instant the pointer crosses in — no dependency on egui's laggy
    /// per-frame hover cursor. Gated on the left pane being open.
    left_pane_edge: Option<[f32; 4]>,
    /// The Inspector's resize-handle strip rect (egui points), same as `left_pane_edge`.
    inspector_edge: Option<[f32; 4]>,
    /// Whether the egui panel texture needs re-rendering next turn — set on a panel
    /// state/content change (`CoreEffect::PanelsChanged`), an egui-consumed event, or a
    /// timed egui repaint. When clear and a panel is open, the retained texture is reused
    /// (a nav frame costs no egui work — the hot-path contract).
    overlay_dirty: bool,
    /// A press the panels haven't drawn a frame with, for the key right after it.
    unseen: unseen::Unseen,
    /// Whether an egui panel texture is currently handed to the renderer (so the compositor
    /// draws it). Tracks the last `set_egui_overlay(Some/None)` so we only re-hand on a
    /// visibility edge, not every frame.
    overlay_active: bool,
    /// Keyboard/pointer state of the Linux egui menu bar (which dropdown is open, which
    /// row is selected, Alt-mnemonic hint). Shell-owned so the key handler can drive it
    /// GTK-style (Alt+F / F10 / arrows / Enter / Esc) — see `menu::menu_nav_key`.
    #[cfg(all(unix, not(target_os = "macos")))]
    menu_nav: menu::MenuNav,
    /// The presented archive door's item, or `None` — the signature that dirties the retained
    /// overlay when the door changes (task #105). `Some(None)` can't occur: `door_presented`
    /// implies a `displayed_item`.
    door_sig: Option<Option<usize>>,
    /// Where a playing song is, in half points along its waveform (task #179): the overlay
    /// redraws when it moves, since nothing else wakes it while the info line is hidden.
    /// With its knob on the bar, in half pixels of the window (its glide is for films only), its
    /// chapter and the bits of its speed (task #201), and where the line being said begins (task #305).
    song_place: Option<SongPlace>,
    /// Which of a module's notes are up, and how loud its channels are (task #294).
    notes_sig: Option<(u64, u64)>,
    /// The Transcript tab keeps the heard sentence in view, until someone scrolls away (task #293).
    transcript_follows: bool,
    /// Its search field: what's looked for, whether it has the keys, the places found, the chosen one.
    search: panels_ui::transcript::Search,
    /// The name each held key was pressed with: with Ctrl, the letter it prints (task #343).
    pressed_keys: blaze_app_core::PressedKeys,
    /// The AltGr key is down, which winit's modifiers don't say ([`search_keys::may_type`]).
    alt_graph: bool,
    /// The window is minimized: its last `Resized` was 0×0 (task #348).
    minimized: bool,
    /// Whether full screen still fills its display ([`screens`]).
    #[cfg(windows)]
    looks: screens::Looks,
    /// The keyboard layout the core was last told about (task #353); 0 before the first time.
    #[cfg(windows)]
    keyboard_layout: isize,
    /// The input method is on for the search field (a window allows it only while someone types there).
    ime_allowed: bool,
    /// What the Transcript tab shows: how many paragraphs, sentences in the last, and the heard sentence.
    transcript_sig: Option<TranscriptSig>,
    /// When the notes' level bars were last drawn.
    notes_drawn_at: Option<Instant>,
    disc_notice_id: Option<u64>,
    /// The last `play_hint_seq` the shell flashed, so a bump (a fresh motion item) re-arms the
    /// hint. Play-hint fade timing is shell-owned (the `native_play` seam): the core signals
    /// *when* + *what*, the shell renders + fades the egui pill.
    play_hint_seq: u64,
    /// When the play hint's flash began (its fade-in / hold clock), or `None` when not shown.
    play_hint_shown: Option<Instant>,
    /// When the play hint began fading out, or `None` while it's fading in / holding.
    play_hint_fade_out: Option<Instant>,
    /// The motion kind (1 = Live Photo, 2 = animation) the hint is showing — kept so the icon
    /// stays put while it fades out after the item stops being a motion item (`kind` → 0).
    play_hint_kind: u8,
    /// Whether the pointer is over the play hint (pins its auto-fade open).
    play_hint_hovered: bool,
    /// This tick's computed play-hint pill (kind + fade alpha), or `None` when hidden — set by
    /// [`App::tick_play_hint`] each turn and read by `render_overlay_frame`.
    play_hint_frame: Option<panels_ui::PlayHintFrame>,
    /// The next wake the play-hint animation needs (fade-in/out frame, or the hold-expiry that
    /// starts the fade-out), folded into the event loop's wake so the animation self-drives —
    /// never relying on redraw self-pump, which stalls on Linux (the pill would otherwise linger
    /// until the next input event). `None` when static (hover-pinned) or hidden.
    play_hint_wake: Option<Instant>,
    /// Whether this shell is holding the display on for a playing video
    /// ([`AppCore::wants_display_awake`], applied by [`App::sync_display_awake`]).
    display_awake: bool,
    /// The subtitle generation this shell has already handed to the renderer (task #90.5).
    /// A cue lives for seconds, so this skips the re-upload on all but a few frames — the
    /// `thumb_gen` contract, same as the macOS host's `NSImage` cache.
    subtitle_gen: u64,
    /// The Playback ▸ Subtitle Track flyout (task #99), kept so its **rows** can be rebuilt
    /// when the file on screen changes — every other menu handle only needs its checkmark
    /// mirrored.
    subtitle_tracks_menu: Option<muda::Submenu>,
    /// What the flyout was last built for. muda has no `menuNeedsUpdate` (macOS's route), so
    /// the rows are rebuilt on change instead of pulled at open — and this is what makes
    /// "on change" cheap: the *inputs* the list depends on, `Copy` and allocation-free, so
    /// the per-tick check is a tuple compare. Reading the real rows every tick would allocate
    /// a `Vec<String>` behind a playing video, which is exactly the hot path.
    subtitle_menu_sig: Option<SubtitleMenuSig>,
    /// The Playback ▸ Audio Track flyout (task #99) — same rebuilt-rows shape as
    /// `subtitle_tracks_menu`, same reasons.
    audio_tracks_menu: Option<muda::Submenu>,
    /// View > Text and Rotate, and what they're set for: the text, if there's one, and Show Source's keys.
    text_menu: Option<menu::TextItems>,
    text_menu_shows: Option<(Option<text_menu::State>, String)>,
    /// Playback > Speed (task #201): its rows, and what they show (`None` inside: nothing plays).
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    speed_menu: Option<menu::SpeedMenu>,
    speed_menu_shows: Option<Option<f32>>,
    audio_menu_sig: Option<AudioMenuSig>,
    titles_menu: Option<muda::Submenu>,
    title_menu_state: Option<(u64, Option<usize>)>,
    /// The folder whose right-click menu in the Folders panel was last shown (task #286).
    folder_menu_for: Option<PathBuf>,
    /// A right-click on a folder row asked for that menu. The overlay's frame only notes it;
    /// the menu opens in `about_to_wait`, so its modal loop never holds a frame half drawn.
    folder_menu_asked: Option<PathBuf>,
    /// Where winit last said the pointer moved to. Unlike `last_pointer`, kept when it leaves.
    #[cfg_attr(not(windows), allow(dead_code))]
    last_cursor_moved: Option<winit::dpi::PhysicalPosition<f64>>,
    #[cfg(all(unix, not(target_os = "macos")))]
    title_chooser: Option<panels_ui::MoviePicker>,
    chapters_menu: Option<muda::Submenu>,
    chapter_menu: ChapterMenu,
    /// The File ▸ Quick Sort flyout (task #136) — same rebuilt-rows shape again.
    quick_sort_menu: Option<muda::Submenu>,
    /// What that flyout was last built for: the slots themselves plus their live chords.
    /// Both inputs matter — a slot renamed in Settings *and* a chord remapped in Shortcuts
    /// each change a row's text. Sixteen slots, so the per-tick compare is trivial, and it
    /// only clones on an actual change.
    quick_sort_menu_sig: Option<QuickSortMenuSig>,
    /// An in-flight audio track switch: (engine sequence, requested picker row). The
    /// engine runs on its own thread and confirms asynchronously; the sample tick polls
    /// the outcome and reports it to the core, which toasts **only on a confirmed
    /// switch** (#99 — audio may fail while the old track plays on, and a toast naming
    /// a track over unchanged audio teaches the user to distrust every toast).
    pending_audio_switch: Option<(u64, usize)>,
    /// The active-audio picker row last seen (`-1` = none) — **trace-only** change
    /// detection (`PB_AUDIO_TRACE`). The report itself is NOT deduped on this: the
    /// core's stored id is generation-scoped and a re-probe invalidates it without
    /// the row number moving, so a dedupe froze the tick out (owner-hit 2026-07-17).
    audio_row_reported: i64,
}

/// The inputs the Playback ▸ Subtitle Track flyout's rows depend on. When this is unchanged,
/// the rows cannot have changed, so the rebuild is skipped (see `App::subtitle_menu_sig`).
///
/// `tracks_known` is the one that flips `false → true` when a probe lands, turning "Reading
/// Tracks…" into the real list; `active` covers a `Shift+C` cycle moving the tick.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SubtitleMenuSig {
    item: Option<usize>,
    video_showing: bool,
    tracks_known: bool,
    active: Option<u64>,
    on: bool,
}

/// The inputs the File ▸ Quick Sort flyout's rows depend on (task #136): the configured
/// slots and the chords bound to them.
///
/// Not `Copy` like its siblings — a slot carries a path and a label — but it is compared
/// sixteen entries at a time against a stored clone, and only re-cloned when something
/// actually changed. Slots move only via Settings, so that is rare.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct QuickSortMenuSig {
    slots: Vec<blaze_app_core::quick_sort::QuickSortSlot>,
    chords: Vec<Option<blaze_app_core::keymap::KeyChord>>,
}

/// Keep row handles so crossing a boundary only moves a check mark.
#[derive(Default)]
struct ChapterMenu {
    sig: Option<ChapterMenuSig>,
    steps: Vec<muda::MenuItem>,
    rows: Vec<muda::CheckMenuItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChapterMenuSig {
    session: u64,
    loading: bool,
    count: usize,
    current: Option<usize>,
    previous: bool,
    next: bool,
}

/// The inputs the Playback ▸ Audio Track flyout's rows depend on — the audio twin of
/// [`SubtitleMenuSig`], minus `on` (audio has no off toggle: that's Mute). Keyed on the
/// displayed item *being a video*, not on a live session: the track list is a fact about
/// the file, and it must show over the poster too (owner, 2026-07-17).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AudioMenuSig {
    item: Option<usize>,
    video_item: bool,
    tracks_known: bool,
    /// The active track's **(catalog generation, local_id)** — the shell-reported
    /// tick. The generation matters: a re-probe mints new ids with the same
    /// local_id, and a sig keyed on local_id alone missed the stale→fresh flip,
    /// leaving the flyout drawn from the stale (tickless) state.
    active: Option<(u64, u64)>,
}

/// A deferred dialog open (see [`App::pending_dialog`]). Carries only what the opener
/// computed; `settings`/`keymap`/the parent window are read from `self` when the shell
/// actually opens it, so no borrows are captured here.
/// A file Blaze can't show, and what Windows said about its ending when somebody was asked about it (task #411).
struct ElsewhereAsked {
    path: PathBuf,
    starts: bool,
    /// The question offered to open it.
    open: bool,
    /// The program's class, which it's opened through.
    class: Option<String>,
}

enum DialogRequest {
    /// A plain themed dialog — About / Settings / Confirm / Message / Password — with a
    /// body message (empty for About/Settings).
    Simple {
        kind: dialog::DialogKind,
        message: String,
        /// An inline error to show on a freshly-opened Password dialog — set when a wrong
        /// password sent us back here *after* the Loading dialog replaced the prompt, so the
        /// retry cannot be corrected in place (task #126, 2026-07-20). Empty otherwise.
        password_error: String,
        /// Show the "Don't show archives" opt-out checkbox (task #104) — only ever set on
        /// the empty-archive Message dialog, so pressing `P` on an archive with no images
        /// offers a one-click way to stop listing archives. `false` for every other dialog.
        archive_optout: bool,
        /// A Microsoft Store page for a missing video codec: the Message dialog offers
        /// "Open Microsoft Store" ([`CoreEffect::OfferCodecExtension`]). `None` otherwise.
        ///
        /// [`CoreEffect::OfferCodecExtension`]: contract::CoreEffect::OfferCodecExtension
        store_url: Option<String>,
    },
    /// The archive "Opening…" determinate-progress dialog (a progress handle + redraw are
    /// wired after it opens).
    Loading {
        message: String,
        progress: blaze_source::OpenProgress,
    },
}

/// What the user did in the dialog window — the shell's raw extraction from egui. The shell
/// ([`App::dialog_event`]) drives egui + pulls any payload (a password, the edited
/// settings/keymap), then [`App::route_dialog_outcome`] dispatches it (NS0 5.6): every case maps
/// to a [`contract::DialogResult`] and is handed to the core as a
/// [`CoreEvent::DialogResolved`] — the core runs the reaction and emits the `CloseDialog` /
/// `CancelScan` / `CancelArchiveLoad` / `BeginArchiveOpen` (password retry) effects. (The
/// Loading/Scanning progress *dialogs* themselves — `become_loading`, `set_scan` — remain
/// shell-owned.)
enum DialogOutcome {
    /// Esc / close button dismissed a dialog of this kind (cancels the matching in-flight op).
    Dismissed(Option<dialog::DialogKind>),
    /// Password entry submitted (archive unlock); `None` if extraction failed. A
    /// [`SecretString`](blaze_app_core::SecretString) — zeroized, redacted (session-archive-password-cache).
    PasswordSubmitted(Option<blaze_app_core::SecretString>),
    /// The password prompt's Cancel — abandon the pending archive.
    PasswordCancelled,
    /// The "Ask about image" question submitted (task #44). `None` shouldn't happen on Ask
    /// but folds to an empty question the core ignores.
    AskSubmitted(Option<String>),
    /// Export mode's Custom… size confirmed (task #89); `None` (an out-of-range entry, which
    /// OK never allows) folds to a plain close.
    ExportSizeChosen(Option<blaze_app_core::export_panel::SizeChoice>),
    PageChosen(u64, usize),
    /// A live Settings edit from the auto-saving dialog, carrying the (optionally) edited
    /// settings + keymap for the frame. Applied + persisted immediately; the window stays
    /// open. `settings` is boxed to keep this variant small (the struct grew with the
    /// AI-describe fields — else `clippy::large_enum_variant`).
    SettingsEdited {
        settings: Option<Box<settings::Settings>>,
        keymap: Option<Keymap>,
    },
    /// Settings dialog closed (Done). Edits were already applied live, so this only clears
    /// the dialog-open state. (Esc / close go through [`DialogOutcome::Dismissed`].)
    SettingsCancelled,
    /// The archive "Opening…" dialog's Cancel.
    LoadingCancelled,
    /// A Confirm dialog answered (`true` = the destructive action was confirmed).
    ConfirmAnswered(bool),
    /// Esc in full screen: quit (or leave full screen), and whether to remember it.
    /// Whether to quit although the selection is lost.
    LoseSelectionAnswered(bool),
    QuitAnswered {
        quit: bool,
        remember: bool,
    },
    /// A copied photo: whether to include the original file, and whether to remember it.
    CopyAnswered {
        with_file: bool,
        remember: bool,
    },
    /// A Message (or any other) dialog's OK / close.
    Closed,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn new(
        windowed: bool,
        root: PathBuf,
        source: Arc<dyn ItemSource>,
        start: usize,
        recursive: bool,
        scan_root: Option<PathBuf>,
        metrics: StageTimes,
        settings: settings::Settings,
        overrides: &blaze_app_core::LaunchOverrides,
    ) -> Self {
        let playlist = Playlist::new(source.len(), fresh_shuffle_seed()).with_cursor(start);
        let decode: Arc<DecodeFn> = Arc::new(
            |src: &dyn ItemSource,
             item,
             fit,
             allow_preview,
             purpose,
             cancel: &std::sync::atomic::AtomicBool| {
                if !METRICS_ON_FLAG.load(std::sync::atomic::Ordering::Relaxed) {
                    return blaze_app_core::engine::decode_item_for(
                        src,
                        item,
                        fit,
                        allow_preview,
                        purpose,
                        cancel,
                    );
                }
                let t0 = Instant::now();
                let r = blaze_app_core::engine::decode_item_for(
                    src,
                    item,
                    fit,
                    allow_preview,
                    purpose,
                    cancel,
                );
                let ms = t0.elapsed().as_secs_f64() * 1e3;
                let tag = format!(
                    "{}{}",
                    if allow_preview { "prev " } else { "full " },
                    src.name(item)
                );
                POOL_DECODE_MS.lock().unwrap().push((ms, tag));
                r
            },
        );
        let select: std::sync::Arc<blaze_app_core::decode_pool::SelectFn> =
            std::sync::Arc::new(|src, item, fit, display_class, replay, cancel| {
                blaze_app_core::engine::select_item(src, item, fit, display_class, replay, cancel)
            });
        let (pool, results) =
            DecodePool::new_with_select(recommended_workers(), POOL_BUDGET_BYTES, decode, select);
        // The macOS archive-video handoff channels (the shell side is the SwiftUI host;
        // this winit shell never sends on them, but the fields are unconditional so every
        // constructor wires a live pair — mirrors `AppCore::headless`).
        let (poster_read_tx, poster_read_rx) = std::sync::mpsc::channel();
        let (video_read_tx, video_read_rx) = std::sync::mpsc::channel();
        // `settings` (pristine, loaded by `main`) drives the launch defaults; the hold loop reads
        // it live. CLI overrides apply to live state via `apply_launch_overrides` below — never to
        // `settings`, so a later save can't leak them to disk (privacy #2).
        let mut core = AppCore {
            now: Instant::now(),
            viewport: Viewport {
                width: 1,
                height: 1,
                scale_factor: 1.0,
            },
            held: HashMap::new(),
            // Pointer-driven hold-to-blaze (toolbar nav/random press-and-hold); the winit
            // shell has no such toolbar, so it starts idle like the other constructors.
            pointer_nav: None,
            last_present: None,
            frame_interval: Duration::from_micros(8_333),
            hold_start: None,
            initial_delay: Duration::from_millis(settings.hold_delay_ms as u64),
            slideshow: slideshow::Slideshow {
                interval: Duration::from_secs_f64(settings.slideshow_interval_secs),
                ..slideshow::Slideshow::default()
            },
            mods: contract::Modifiers::NONE,
            esc_guard_until: None,
            native_fullscreen: None,
            persist_prefs: true, // a live shell persists the remembered last_folder
            os_dark: true,       // dark until `resumed` reads the real window theme (#46)
            hud_dark: true,      // matches the Hud's default Theme::DARK
            fit: None,
            // Start in the user's default scale mode (8/9/0 still switch it live).
            view: ViewTransform {
                mode: scale_mode_of(settings.scale_mode),
                ..ViewTransform::default()
            },
            last_cursor: None,
            cursor_hide_at: None,
            cursor_hidden: false,
            dragging: false,
            rotations: HashMap::new(),
            video_resume: Default::default(),
            pending_disc_play: None,
            zoom_started: None,
            zoom_last: None,
            zoom_ease: None,
            pan_inertia: None,
            zoom_inertia: None,
            pan_started: None,
            pan_last: None,
            resize_settle_at: None,
            geometry_save_at: None,
            windowed,
            // What the menu bar and the toolbar take of the window; nothing until the shell
            // reports it via `set_content_top_inset`.
            content_insets: Default::default(),
            meta_cache: HashMap::new(),
            current: None,
            exif_cache: Default::default(),
            details_probe: None,
            details_desk: Default::default(),
            poster_probe: None,
            details_gen: 0,
            catalog_seq: 0,
            // Audio track selection (task #99) is macOS-only so far — this shell has no
            // player to ask what it is playing, and the tick is reported, never derived.
            audio_active: None,
            poster_audio: None,
            // Subtitles (task #90): start from the user's persisted preference, never from
            // `Default`. This is post-mortem bug #2 — `subtitles = true` on disk launching
            // with captions off, so the preference looks like it never saved. It was latent
            // here only because this shell had no presenter to reveal it; `from_settings`
            // takes the whole `Settings` precisely so the style can't be forgotten either.
            subtitles: blaze_app_core::subtitle_engine::SubtitleEngine::from_settings(&settings),
            recognized_text: Default::default(),
            captions: Default::default(),
            frame_capture: Default::default(),
            text_scan: None,
            text_gen: 0,
            descriptions: Default::default(),
            describe_scan: None,
            describe_wait: None,
            spoken: None,
            describe_gen: 0,
            // Windows/Linux have no OS-provided on-device model; describe uses the endpoint.
            host_describer: None,
            pool,
            results,
            ring: ResidentRing::new(0),
            ahead: 8,
            behind: 2,
            failed: HashSet::new(),
            failed_reason: std::collections::HashMap::new(),
            deleted: HashSet::new(),
            preview_resident: HashSet::new(),
            pending_uploads: Vec::new(),
            upgrade_done: HashSet::new(),
            last_upgrade_set: Vec::new(),
            full_requested_at: HashMap::new(),
            preview_watchdog: None,
            fullscreen_toggled_at: None,
            live_motion_cache: Default::default(),
            metrics,
            // Latency timers for "feeling fast" (open→first, open→cached, resize); gated by
            // PB_PERF, live to stderr. Mirrors `AppCore::headless`.
            perf: blaze_app_core::perf::Perf::new(blaze_app_core::perf::env_enabled()),
            // A launch straight onto an archive (the resolve_playlist
            // safety-net path) starts unscoped, like apply_archive stamps.
            archive_scope: source.container().is_some().then(|| ArchiveScope {
                full: Arc::clone(&source),
                prefix: String::new(),
            }),
            source,
            playlist,
            targets: Vec::new(),
            last_nav: Nav::Forward,
            displayed_item: None,
            presented_epoch: None,
            content_epoch: 1,
            presented_kind: None,
            bg: Default::default(),
            dir_scan: None,
            scan_wire_gen: 0,
            disc_fallback: None,
            archive_load: None,
            opening: None,
            archive_wire_gen: 0,
            target_item: None,
            compare_pin: None,
            compare_return: None,
            compare_pin_id: None,
            compare_carry: None,
            epoch: 1,
            content_gen: 1,
            root,
            scan_root,
            recursive,
            scanning: false,
            launching: false,
            dialog_open: false,
            redraw_pending: false,
            resize_hold: None,
            fit_stash: [None, None],
            scan_bootstrapped: false,
            password_archive: None,
            archive_passwords: Default::default(),
            pdf_pane_restore: None,
            archive_pdf: None,
            pdf_text: Default::default(),
            pending_delete: None,
            trashed: Default::default(),
            elsewhere: None,
            other: Default::default(),
            browse_shares: Default::default(),
            pending_confirm_delete: None,
            info_line: false,
            info_line_shown: false,
            info_line_item: None,
            info_line_w: 0,
            info_line_h: 0,
            panels: blaze_app_core::Panels::default(),
            // The rich panels (Help / Inspector / folder tree) are presented by the
            // egui overlay (task #54 Phase 4), so the core suppresses their CPU-HUD
            // rasterization and emits `PanelsChanged` instead. The ephemeral layer
            // (toasts, `i` line, play hint, empty-state) stays a CPU quad for now.
            native_help: true,
            last_help_visible: false,
            // The egui overlay draws the welcome / empty-state buttons (task #54 Phase 4) —
            // suppress the CPU-HUD open panel and let the shell render + hit-test them.
            native_open: true,
            last_open_visible: false,
            native_inspector: true,
            tools: Default::default(),
            // The egui overlay draws the Thumbnails strip (task #83 phase 7) — Shift+T
            // opens the left pane's second tab; the shell renders + hit-tests the cells.
            native_thumbs: true,
            native_tree: true,
            last_left_pane: None,
            contents: Default::default(),
            last_breadcrumb_snap: None,
            overlay_shown: false,
            overlay_item: None,
            toast: None,
            native_toast: false,
            // The egui overlay draws the info readout (task #54 Phase 4) — suppress the CPU
            // HUD line and let the shell render + duck it around the panels.
            native_info: true,
            last_info_snap: None,
            // The egui overlay draws the play hint (task #54 Phase 4) — the core only
            // flash-signals it (bumps `play_hint_seq`); the shell renders + fades the pill.
            native_play: true,
            play_hint_seq: 0,
            toast_native: None,
            toast_seq: 0,
            nav_tip: Default::default(),
            page_from_its_end: false,
            passing: Default::default(),
            ends: Default::default(),
            slides: Default::default(),
            shows_dates: true, // the pill in panels_ui/date_pill.rs (task #274)
            wait_started: None,
            pie_finish: None,
            pie_glow_started: None,
            decode_ewma: 0.25,
            pie_drawn: false,
            pie_pushed: None,
            chip_sig: None,
            chip_built: Instant::now(),
            folder_tree_open: false,
            left_tab: Default::default(),
            thumbs: Default::default(),
            poster_sel: Default::default(),
            retry: Default::default(),
            folder_tree_sig: None,
            folder_tree_panel: None,
            folder_tree_counts: None,
            tree_readers: Default::default(),
            text_view: Default::default(),
            scene_art: Default::default(),
            raw: Default::default(),
            still_there: Default::default(),
            tree_io: None,
            fs_tree: None,
            fs_tree_io: None,
            climb_anchor: None,
            hud: Hud::load(),
            renderer: None,
            undo_stack: Default::default(),
            library_changes: Vec::new(),
            playback: None,
            anim_frame_shown_at: None,
            anim_decode: None,
            live_model: Default::default(),
            waveform: Default::default(),
            chapter_art: Default::default(),
            archive_look: Default::default(),
            waveform_drawn: None,
            waveform_zoom: Default::default(),
            module_beginning: Default::default(),
            vector_detail: Default::default(),
            scad_watch: Default::default(),
            library: None,
            library_view: None,
            library_readers: Default::default(),
            selection: Default::default(),
            // As it was left: a list or tiles, and the order of the rows.
            browse: blaze_app_core::browse::Browse::kept(&settings),
            rename_many: Default::default(),
            anim_stream: None,
            video: None,
            audio_play: None,
            transcription: Default::default(),
            components: Default::default(),
            reading: Default::default(),
            video_seq: 0,
            // The macOS FFmpeg dual-backend fallback session (inert on the winit shell).
            video_ffmpeg_fallback: None,
            // The macOS sample-buffer opt-in (inert on the winit shell).
            sample_buffer_opt_in: false,
            dovi_warned: std::collections::HashSet::new(),
            video_diag_last: None,
            speeds: Default::default(),
            // macOS-only archive-video handoff state (inert on the winit shell — see the
            // channel note above): pending bytes for the shell to pull, poster-request
            // bookkeeping, and the off-thread read channels. (`content_insets` is set with
            // the windowed group above.)
            pending_video_bytes: None,
            pending_poster_bytes: std::collections::HashMap::new(),
            poster_req_seq: 0,
            poster_inflight: std::collections::HashMap::new(),
            poster_read_tx,
            poster_read_rx,
            video_read_tx,
            video_read_rx,
            video_seek_last: None,
            quick_sort_queue: None,
            quit_waits: Default::default(),
            quit_failures: Vec::new(),
            deck_reordered: false,
            export: Default::default(),
            video_pill_text: None,
            movie_volume: 100,
            movie_bar: None,
            video_osd: None,
            video_geometry_stale: false,
            video_paused_by_resize: false,
            prepared: None,
            eager_prep_failed: None,
            live_reland: None,
            prepared_live: None,
            live_facts: Default::default(),
            live_facts_job: None,
            live_route: blaze_app_core::animation::LiveRoute::current(),
            anim_gen: 0,
            anim_hint_shown_for: None,
            framestep_started: None,
            framestep_last: None,
            live_revert_at: None,
            keymap: Keymap::load(),
            settings,
            launch: blaze_app_core::LaunchOverrides::default(),
            effects: Vec::new(),
        };
        // The selector's fence must match the starting content_gen (#114 review
        // f6: a gen-0 selector against content gen 1 refused every install).
        core.poster_sel.reset(core.content_gen);
        // Session-only CLI launch overrides → live state (never persisted); see the method.
        core.apply_launch_overrides(overrides);
        // Transcription (task #305): offered only when the engines are built in. Nothing loads or
        // reads until a film or song is transcribed.
        #[cfg(feature = "speech")]
        core.set_transcriber(
            transcribe::GgmlSpeech::new().map(|s| std::sync::Arc::new(s) as std::sync::Arc<_>),
        );
        // The speech models it may download, and keeps up to date (tasks #305, #308).
        #[cfg(feature = "speech")]
        if let Some(roots) = blaze_app_core::components::Roots::own() {
            let models = blaze_app_core::transcription::catalog::SPEECH_MODELS.iter();
            #[allow(unused_mut)]
            let mut known: Vec<_> = models.map(|m| m.component).collect();
            #[cfg(all(windows, target_arch = "x86_64"))]
            known.extend([&speech_parts::ENGINE, &speech_parts::GPU]);
            core.components = blaze_app_core::components::Components::new(known, roots);
        }
        Self {
            window: None,
            core,
            pending_drops: Vec::new(),
            applied_appearance: None,
            applied_accent: None,
            accent_watcher: None,
            menu: None,
            save_rotation_item: None,
            export_item: None,
            reveal_last_export_item: None,
            reveal_item: None,
            page_jump_item: None,
            compare_pin_item: None,
            compare_toggle_item: None,
            cancel_scan_item: None,
            undo_item: None,
            selection_items: None,
            browse_menu_keys: None,
            browse_synced: None,
            rename_dialog: rename_dialog::RenameDialog::default(),
            drops_arrive: true,
            rename_menu_shown: std::cell::RefCell::new(None),
            put_menu_shown: std::cell::RefCell::new(None),
            put_menu_to: std::cell::RefCell::new(None),
            all_label_shown: None,
            told_own_drives: None,
            menus_seen: 0,
            menu_told_open: false,
            elsewhere_asked: None,
            other_card: None,
            network: Default::default(),
            network_sheet: None,
            browse_watch: None,
            browse_menu_shown: None,
            browse_menu_layout: None,
            context_hint_items: None,
            key_hints: None,
            view_checks: None,
            menu_state: None,
            menu_attached: false,
            dialog: None,
            rename_window: None,
            pending_launch: None,
            live_audio: None,
            video_audio: None,
            video_audio_sampled_at: Instant::now(),
            video_audio_ready: false,
            pending_dialog: None,
            settings_at_quick_sort: false,
            requested_wake: None,
            egui_overlay: None,
            text_page: None,
            text_find: Default::default(),
            sides_shown: None,
            had_sides: false,
            side_near: Default::default(),
            side_fade: PanelFade::new(),
            wake: std::sync::Arc::new(|| ()),
            overlay_access: None,
            last_toolbar_state: None,
            last_overlay_render: None,
            last_highlight_sig: None,
            toolbar_nav_held: None,
            #[cfg(windows)]
            native_toolbar: None,
            pending_toast: None,
            last_info_line: None,
            movie_picker: None,
            info_line_was_visible: false,
            selected_shown: Default::default(),
            info_shown_at: None,
            info_vanished_at: None,
            tree_fade: PanelFade::new(),
            inspector_fade: PanelFade::new(),
            passing: passing::Passing::default(),
            date_fade: PanelFade::new(),
            thumb_strip: panels_ui::ThumbStripState::default(),
            tree_width: 280.0,
            #[cfg(windows)]
            browse_native: None,
            browse_egui: browse_egui::EguiBrowse::default(),
            browse_egui_events: Vec::new(),
            browse_edge: Default::default(),
            browse_width: browse_pane::WIDTH,
            browse_width_set: false,
            inspector_width: 360.0,
            pointer_over_panel: false,
            last_pointer: None,
            touch: TouchState::default(),
            #[cfg(windows)]
            touchpad: None,
            #[cfg(windows)]
            speech: speech::Speech::default(),
            last_tap: None,
            core_cursor: contract::CursorKind::Default,
            applied_cursor: None,
            cursor_hidden: false,
            left_pane_edge: None,
            inspector_edge: None,
            overlay_dirty: false,
            unseen: Default::default(),
            door_sig: None,
            song_place: None,
            transcript_follows: true,
            search: Default::default(),
            pressed_keys: Default::default(),
            alt_graph: false,
            minimized: false,
            #[cfg(windows)]
            looks: Default::default(),
            #[cfg(windows)]
            keyboard_layout: 0,
            ime_allowed: false,
            transcript_sig: None,
            notes_sig: None,
            notes_drawn_at: None,
            disc_notice_id: None,
            overlay_active: false,
            #[cfg(all(unix, not(target_os = "macos")))]
            menu_nav: menu::MenuNav::default(),
            play_hint_seq: 0,
            play_hint_shown: None,
            play_hint_fade_out: None,
            play_hint_kind: 0,
            play_hint_hovered: false,
            play_hint_frame: None,
            play_hint_wake: None,
            display_awake: false,
            subtitle_gen: 0,
            subtitle_tracks_menu: None,
            subtitle_menu_sig: None,
            audio_tracks_menu: None,
            text_menu: None,
            text_menu_shows: None,
            speed_menu: None,
            speed_menu_shows: None,
            audio_menu_sig: None,
            titles_menu: None,
            title_menu_state: None,
            folder_menu_for: None,
            folder_menu_asked: None,
            last_cursor_moved: None,
            #[cfg(all(unix, not(target_os = "macos")))]
            title_chooser: None,
            chapters_menu: None,
            chapter_menu: ChapterMenu::default(),
            quick_sort_menu: None,
            quick_sort_menu_sig: None,
            pending_audio_switch: None,
            audio_row_reported: -1,
        }
    }

    /// Defer a launch **plan** until the window + engine exist (`resumed` fires it).
    /// Used for an archive *and* a folder scan on the command line / double-click so startup
    /// shows the window first and the open runs behind the spinner / dialog / streaming scan
    /// (a synchronous launch resolve, before the event loop, blocked the window on a big
    /// tree). The plan — not the raw input — is deferred so the startup recursive override is
    /// preserved (re-planning in `resumed` would drop it).
    fn queue_launch(&mut self, paths: Vec<PathBuf>, recursive: Option<bool>) {
        self.pending_launch = Some((paths, recursive));
        self.core.launching = true; // core mirror: suppress the open hint until it resolves
    }

    /// Start opening an archive (`CoreEffect::BeginArchiveOpen`).
    ///
    /// The whole lifecycle is `AppCore`'s since task #126 step 2 — kind dispatch, the RAM
    /// pre-flight, the synchronous-ZIP fast path, the cached-password auto-try, generation and
    /// supersession, and the `SecretString` handling (which never crosses back into this
    /// crate). What is left here is chrome.
    ///
    /// Note there is no cross-cancel of an in-flight folder scan any more: the core owns both
    /// workers and cancels the displaced one itself. Doing it here as well would be a
    /// double-cancel (task #126 §12.6).
    fn begin_archive_open(
        &mut self,
        path: PathBuf,
        password: Option<blaze_app_core::SecretString>,
    ) {
        match self.core.begin_archive_open(path, password) {
            // Still in flight. The progress dialog is NOT opened here — `poll_archive_load`
            // reveals it only once the open outlasts `LOADING_DIALOG_DELAY`. Opening it
            // immediately flashed a spinner for a couple of milliseconds on anything that opens
            // quickly, which reads as a glitch (owner-reported 2026-07-20). Same policy the
            // folder scan has always had.
            blaze_app_core::archive_open::ArchiveOutcome::Pending => {}
            // The synchronous ZIP path already finished — never open a dialog at all.
            done => self.apply_archive_outcome(done),
        }
    }

    /// Pick up a finished background archive open (called each tick while one is in flight).
    fn poll_archive_load(&mut self) {
        use blaze_app_core::archive_open::ArchiveOutcome as O;
        let outcome = self.core.poll_archive_load();
        if matches!(outcome, O::Pending) && !self.core.archive_loading() {
            // Something else was opened, and the archive went without a word (task #322).
            self.close_loading_dialog();
        }
        self.apply_archive_outcome(outcome);
        self.reveal_slow_archive_open();
    }

    /// Reveal the determinate progress + Cancel dialog once the open has been slow enough to be
    /// worth telling the user about — never for a fast one, which would only flash.
    ///
    /// If the password prompt is still up (a just-verified entry), promote it in place — same
    /// window, no flicker; otherwise open a fresh loading dialog.
    fn reveal_slow_archive_open(&mut self) {
        let Some(status) = self.core.archive_status() else {
            return;
        };
        let already_up = self.dialog.as_ref().map(|d| d.kind())
            == Some(dialog::DialogKind::Loading)
            || matches!(self.pending_dialog, Some(DialogRequest::Loading { .. }));
        if !status.slow || already_up {
            return;
        }
        let Some(progress) = self.core.archive_progress() else {
            return;
        };
        let msg = format!("Opening \u{201c}{}\u{201d}\u{2026}", status.name);
        if self.dialog.as_ref().map(|d| d.kind()) == Some(dialog::DialogKind::Password) {
            if let Some(d) = self.dialog.as_mut() {
                d.become_loading(&msg, progress);
            }
        } else {
            self.pending_dialog = Some(DialogRequest::Loading {
                message: msg,
                progress,
            });
        }
    }

    /// Reconcile this shell's chrome to an archive-open outcome. The core decided *what*
    /// happened; this decides only what the window shows.
    fn apply_archive_outcome(&mut self, outcome: blaze_app_core::archive_open::ArchiveOutcome) {
        use blaze_app_core::archive_open::ArchiveOutcome as O;
        match outcome {
            O::Pending => {}
            O::Opened => self.close_dialog(),
            O::NeedPassword { path, wrong } => self.prompt_archive_password(path, wrong),
            // User cancelled, or the operation was superseded: drop quietly, keeping whatever
            // was on screen — no error dialog.
            O::Cancelled => self.close_dialog(),
            O::Failed(e) => self.report_archive_error(&e),
        }
    }

    /// Ask the in-flight archive open (if any) to stop.
    fn cancel_archive_load(&mut self) {
        self.core.cancel_archive_load();
    }

    /// Start a streaming folder walk (`CoreEffect::BeginDirScan`).
    ///
    /// The whole lifecycle — spawn, generation, supersession, cancel, the slow-walk timer —
    /// is `AppCore`'s since task #126 step 1; this shell keeps only its own chrome.
    ///
    /// ⚠ The archive-open cancel is **unconditional**, not driven by `begin_dir_scan`'s
    /// `superseded` return. That worker is not registered in the core's generation space until
    /// step 2, so the core always reports `None` — wiring it to that return compiles, reads
    /// correctly and silently drops the cross-type supersession that stops the "door card over
    /// a photo" corruption (#109 item 1). Flip it in the same commit that registers the open.
    fn begin_dir_scan(&mut self, source: Source, cursor: open::Cursor, remember_folder: bool) {
        self.core.begin_dir_scan(source, cursor, remember_folder);
    }

    /// Drain the walk's channel into the core each tick, then reconcile this shell's chrome.
    ///
    /// The ambient pill is *state-driven* (it reads `core.scan_status()` every frame), so
    /// there is nothing to reveal here — the pre-bootstrap phase that used to open a modal
    /// `DialogKind::Scanning` window is now the pill's too (task #126, owner call 2026-07-20).
    /// Only closes are acted on.
    fn poll_dir_scan(&mut self) {
        let poll = self.core.poll_dir_scan();
        // No images: keep whatever is on screen and toast it (③ keep-deck-until-photos).
        if let Some(scanned) = poll.found_no_photos {
            self.core.scan_found_no_photos(&scanned);
        }
    }

    /// Ask the in-flight directory scan (if any) to stop.
    fn cancel_dir_scan(&mut self) {
        self.core.cancel_dir_scan();
    }

    /// Put away the progress of an archive, and no other dialog.
    fn close_loading_dialog(&mut self) {
        self.pending_dialog
            .take_if(|d| matches!(d, DialogRequest::Loading { .. }));
        self.dialog
            .take_if(|d| d.kind() == dialog::DialogKind::Loading);
    }

    /// The card of a selected file that Blaze can't show (task #452). The system is asked about its ending once for each time that the card says something else.
    fn other_card(&mut self) -> Option<panels_ui::other_card::Shown> {
        let seq = self.core.other_card_seq();
        let path = self.core.other_card_path();
        let Some(path) = path else {
            self.other_card = None;
            return None;
        };
        let ground = self.core.effective_letterbox();
        if let Some((shown, _)) = self.other_card.as_mut().filter(|(s, _)| s.seq == seq) {
            shown.ground = ground;
            return Some(shown.clone());
        }
        let usual = open_with::usual(path);
        let card = self.core.other_card(blaze_app_core::elsewhere::Usual {
            program: usual.program.as_deref(),
            starts: usual.starts,
        })?;
        let shown = panels_ui::other_card::Shown {
            seq,
            card,
            picture: self.core.other_card_picture().map(|p| {
                let size = [p.width as usize, p.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &p.pixels);
                Arc::new(image)
            }),
            ground,
        };
        self.other_card = Some((shown.clone(), usual));
        Some(shown)
    }

    /// Its button. It has said which program it is, so nothing more is asked.
    fn open_other_card(&mut self) {
        let Some((_, usual)) = self.other_card.clone() else {
            return;
        };
        let Some(path) = self.core.other_card_path().map(Path::to_path_buf) else {
            return;
        };
        self.elsewhere_asked = Some(ElsewhereAsked {
            path,
            starts: usual.starts,
            open: true,
            class: usual.class,
        });
        self.core.other_card_open(blaze_app_core::elsewhere::Usual {
            program: usual.program.as_deref(),
            starts: usual.starts,
        });
    }

    /// Ask whether a file Blaze can't show opens in its usual program (task #411). Windows is asked about the ending only;
    /// the core has the words.
    fn ask_open_elsewhere(&mut self, path: PathBuf) {
        use blaze_app_core::elsewhere::{Answer, Usual, SHOW};
        let usual = open_with::usual(&path);
        let said = Usual {
            program: usual.program.as_deref(),
            starts: usual.starts,
        };
        let Some(question) = self.core.elsewhere_question(said) else {
            self.core.elsewhere_answer(Answer::Cancel, usual.starts);
            return;
        };
        let buttons = (question.open.iter().map(String::as_str))
            .chain([SHOW, "Cancel"])
            .collect::<Vec<_>>()
            .join("\u{1f}");
        let message = format!("{}\n{}\u{1f}{buttons}", question.title, question.text);
        self.elsewhere_asked = Some(ElsewhereAsked {
            path,
            starts: usual.starts,
            open: question.open.is_some(),
            class: usual.class,
        });
        self.pending_dialog = Some(DialogRequest::Simple {
            kind: dialog::DialogKind::OpenElsewhere,
            message,
            password_error: String::new(),
            archive_optout: false,
            store_url: None,
        });
    }

    /// Close the egui dialog window (if any). Dropping it scrubs an entered password.
    fn close_dialog(&mut self) {
        self.dialog = None;
    }

    /// Prompt for an archive's password (or re-prompt after a wrong one). Remembers
    /// `path` so a submitted password re-opens it. On the first prompt a fresh
    /// Password dialog opens; on a retry (`wrong`) the existing dialog gets an inline
    /// "Incorrect password" error and a cleared field rather than a jarring re-open.
    fn prompt_archive_password(&mut self, path: PathBuf, wrong: bool) {
        self.core.password_archive = Some(path.clone());
        // The core says authoritatively whether this was a retry. Do NOT infer it from
        // "is the Password window up", which is what this used to do: for any archive that
        // goes through the Loading dialog (.7z, tar, an auto-try) `become_loading` has already
        // flipped the kind to Loading, so the check failed and the user got a silently cleared
        // field with no explanation. Only the synchronous-ZIP path ever showed the error.
        // Both shells had this bug identically (owner-found, 2026-07-20).
        let error = if wrong {
            "Incorrect password. Please try again."
        } else {
            ""
        };
        let asks = self.dialog.as_ref().map(|d| d.kind()) == Some(dialog::DialogKind::Password);
        // A first question while one is up is about another archive, opened from Explorer meanwhile. It gets a dialog of
        // its own, with its own name in it and nothing typed.
        if asks && wrong {
            // The prompt is still up — correct it in place, no flicker.
            if let Some(d) = self.dialog.as_mut() {
                d.set_password_error(error);
                d.focus();
                d.request_redraw();
            }
            return;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("this archive");
        // Two lines: the lead on one, the (possibly long) file name on its own.
        let prompt = format!("Enter the password for\n\u{201c}{name}\u{201d}");
        self.pending_dialog = Some(DialogRequest::Simple {
            kind: dialog::DialogKind::Password,
            message: prompt,
            password_error: error.to_string(),
            archive_optout: false,
            store_url: None,
        });
    }

    /// Surface an archive-open failure to the user via the egui message dialog
    /// (too-large / corrupt / password / OOM / empty), and log it.
    fn report_archive_error(&mut self, e: &archive::ArchiveOpenError) {
        let msg = e.user_message();
        eprintln!("{}: {msg}", blaze_app_core::APP_NAME);
        // An archive with nothing viewable (task #104): offer "Don't show archives" right on
        // the notice, so a folder full of empty/irrelevant archives is one click from staying
        // out of the deck. Every other archive error is a plain notice.
        let offer_optout = matches!(e, archive::ArchiveOpenError::Empty);
        self.open_message_ex(&msg, offer_optout);
    }

    /// Apply the "Don't show archives" opt-out from the empty-archive dialog's checkbox:
    /// set the preference to `hide` (checked = hide), persist it, and re-scan the current
    /// folder so the change lands immediately behind the dialog. Idempotent — re-applying
    /// the same value just re-scans harmlessly. No toast: the dialog checkbox *is* the
    /// feedback. (`toggle_recursive` / `toggle_show_archives` / `rescan_current_folder`
    /// moved into `AppCore` — #131 A.1; the rescan below enqueues a `BeginDirScan` effect
    /// the shell drains this event turn.)
    fn apply_hide_archives(&mut self, hide: bool) {
        let show = !hide;
        if self.core.settings.show_archives == show {
            return;
        }
        self.core.settings.show_archives = show;
        self.core.settings.save();
        self.core.rescan_current_folder();
    }

    // ── egui rich-panel overlay (task #54 Phase 4) ──────────────────────────────

    /// Whether any egui-presented rich panel (Help / Inspector / folder tree) is on
    /// screen right now — the gate for feeding pointer events to egui and for running
    /// the overlay frame.
    fn overlay_panel_visible(&self) -> bool {
        self.core.help_panel_visible()
            || self.core.inspector_panel_visible()
            // Export mode's panel (task #89) — interactive (combos, slider, Export…).
            || self.core.export_panel_visible()
            || self.core.tree_panel_visible()
            // The Thumbnails strip (task #83) is the left pane's other tab — interactive (tab
            // bar, cell clicks, scroll), so it joins the pointer-routing + render gate. Without
            // this, switching to it makes the gate false (tree_panel_visible is false on this
            // tab) and the overlay deactivates: the strip never composites and looks closed.
            || self.core.thumbs_visible()
            || self.core.book_contents_shown()
            // Browse drawn with egui (task #260).
            || (browse_pane::kind() == Some(browse_pane::Kind::Egui) && self.core.browse_on_screen())
            // The scan pill is interactive (its Cancel button), so it joins the pointer-routing
            // gate — egui only *consumes* a click actually over the pill, so panning the photo
            // elsewhere during a scan still works.
            || self.scan_pill_visible()
            || self.core.disc_notice().is_some()
            // The count of what's selected is a button (task #283).
            || self.core.selection_count_here().is_some()
            // So are those that zoom into a recording's waveform, and the way back (task #326).
            || self.core.waveform_has_buttons()
            // The welcome screen's Open buttons are interactive too.
            || self.core.open_panel_visible()
            // The play hint is interactive (hover pins it, click plays) while it's shown.
            || self.play_hint_shown.is_some()
            // An archive door's card (task #105) is the *only* thing on screen for that
            // item — its frame is a transparent sentinel — so the overlay must stay alive
            // and composited while one is presented, or the viewer sees an empty
            // letterbox. It is also interactive (its Open button).
            || self.core.door_presented()
            // Likewise the card for a file that can't be shown, whose Unlock button a locked
            // PDF needs.
            || self.core.failure_presented()
            // The info line's playback bar (a live video) is a scrubber — route pointer
            // events so clicks/drags on it reach egui (it only consumes events over the pill).
            || self.video_bar_interactive()
            // The switch between a file's sides (task #173), and a book's arrows.
            || self.sides_shown.is_some()
            || self.core.book_shows_a_photo()
            // The Linux windowed menu bar is interactive — route its clicks to egui (egui only
            // consumes a click actually over the bar/dropdown, so the photo stays pannable).
            || self.menu_bar_visible()
            // The docked toolbar (task #61) is interactive — route pointer events to it (egui
            // only consumes a click actually over the strip, so the photo below stays pannable).
            || self.egui_toolbar()
    }

    /// Browse's width in the window's pixels: as wide as it was made, and always leaving room for the picture.
    fn browse_width_px(&self) -> u32 {
        let scale = f64::from(self.core.viewport.scale_factor);
        let window = self.window.as_ref().map_or(0, |w| w.inner_size().width);
        let picture = (f64::from(browse_pane::PICTURE) * scale) as u32;
        let least = (f64::from(browse_pane::LEAST) * scale) as u32;
        // Until somebody drags its edge: 40 percent of the window, at most its usual width (the owner, 2026-12-29).
        // As it was dragged, now or before (kept in the settings).
        let dragged = match self.browse_width_set {
            true => Some(self.browse_width),
            false => self
                .core
                .settings
                .browse_width
                .map(|w| w.max(browse_pane::LEAST)),
        };
        let wanted = match dragged {
            Some(points) => (f64::from(points) * scale).round() as u32,
            None => ((f64::from(window) * 0.4) as u32)
                .min((f64::from(browse_pane::WIDTH) * scale).round() as u32),
        };
        wanted
            .min(window.saturating_sub(picture))
            .max(least.min(window))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn browse_menu(&self) -> menu::BrowseMenu {
        let shown = self.browse_menu_shown();
        menu::BrowseMenu {
            keys: self.browse_keys(),
            shown: shown.map(|sidebar| (sidebar, self.core.browse_layout())),
            put: self.core.browse_put_checked_titles(None),
        }
    }

    /// Whether the pointer is at the line between Browse and the picture, where the window draws Browse itself (Linux).
    fn over_browse_edge(&self) -> bool {
        let egui = browse_pane::kind() == Some(browse_pane::Kind::Egui);
        let Some((x, y)) = self.last_pointer.filter(|_| egui) else {
            return false;
        };
        let popup = self
            .egui_overlay
            .as_ref()
            .is_some_and(|o| o.is_over_popup(x, y));
        let scale = f64::from(self.core.viewport.scale_factor);
        self.core.browse_on_screen()
            && self.dialog.is_none()
            && !popup
            && y >= f64::from(self.core.content_insets.top)
            && browse_pane::Edge::reaches(x, f64::from(self.browse_width_px()), scale)
    }

    /// That line is dragged, and Browse is as wide as the pointer says. `true`: the event was for that, and nobody else hears of it.
    fn browse_edge_event(&mut self, event: &WindowEvent) -> bool {
        let scale = f64::from(self.core.viewport.scale_factor);
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.over_browse_edge() => {
                let line = f64::from(self.browse_width_px());
                let x = self.last_pointer.map_or(line, |(x, _)| x);
                self.browse_edge.press(x, line);
                true
            }
            WindowEvent::CursorMoved { position, .. } if self.browse_edge.is_held() => {
                self.last_pointer = Some((position.x, position.y));
                if let Some(points) = self.browse_edge.drag(position.x, scale) {
                    (self.browse_width, self.browse_width_set) = (points, true);
                    self.refresh_chrome_inset();
                }
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            }
            | WindowEvent::Focused(false)
                if self.browse_edge.release() =>
            {
                // As wide as it could be made: there's always room for the picture.
                self.browse_width = (f64::from(self.browse_width_px()) / scale) as f32;
                self.core.browse_keep_widths(Some(self.browse_width), None);
                matches!(event, WindowEvent::MouseInput { .. })
            }
            _ => false,
        }
    }

    /// Whether this press is Browse's own key from the keymap (`Action::Browse`, Ctrl+B unless somebody changed it).
    fn is_browse_chord(&self, code: KeyCode) -> bool {
        blaze_key_winit::from_winit(code).is_some_and(|key| {
            let chord = self.core.mods.chord_with(key);
            self.core.keymap.action_for(&chord) == Some(Action::Browse)
        })
    }

    /// Ctrl+F goes to Browse's filter while it has the keys (task #260); Browse's own key goes through the keymap like
    /// any other. Without Browse (`BLAZE_BROWSE=0`) that key does nothing. Whether the press was taken here.
    fn browse_key(&mut self, code: KeyCode, repeat: bool) -> bool {
        let Some(kind) = browse_pane::kind() else {
            return self.is_browse_chord(code);
        };
        let m = self.core.mods;
        if !m.ctrl || m.alt || m.shift || repeat {
            return false;
        }
        match code {
            #[cfg(windows)]
            KeyCode::KeyF
                if kind == browse_pane::Kind::Native && self.core.browse_view().has_keys =>
            {
                if let Some(pane) = &self.browse_native {
                    pane.focus_filter();
                }
                true
            }
            KeyCode::KeyF
                if kind == browse_pane::Kind::Egui && self.core.browse_view().has_keys =>
            {
                self.browse_egui.focus_filter = true;
                self.unseen.expects();
                self.browse_redraw();
                true
            }
            _ => false,
        }
    }

    /// Whether Browse is on screen with the keys, for what the menus offer while it has them (task #361).
    /// Browse on screen, and with it whether its sidebar is, for File ▸ New Folder and View ▸ Show Sidebar.
    fn browse_menu_shown(&self) -> Option<bool> {
        (browse_pane::kind().is_some() && self.core.browse_on_screen())
            .then(|| self.core.browse_sidebar())
    }

    /// Whether a menu is open, for the slideshow (Rowan, #414): one that opened and closed again since the last turn counts
    /// too, so that the photo then has its whole time again. On Linux, the egui menu bar's dropdowns as well.
    fn tell_menus(&mut self) {
        let (opened, open) = menu_loop::state();
        #[cfg(all(unix, not(target_os = "macos")))]
        let open = open || self.menu_nav.open.is_some();
        let fresh = std::mem::replace(&mut self.menus_seen, opened) != opened;
        if (fresh || open) && !self.menu_told_open {
            self.core.menu_is_open(true);
            self.menu_told_open = true;
        }
        if !open && self.menu_told_open {
            self.core.menu_is_open(false);
            self.menu_told_open = false;
        }
    }

    /// The File menu's commands that change files, as the core says them now (task #414). Cached in the core.
    fn file_commands(&self) -> std::sync::Arc<blaze_app_core::command_target::FileCommands> {
        self.core.file_commands()
    }

    /// The native File menu's Rename items, and Move and Copy Checked Files, when they've changed (no native menu on
    /// Linux: there it does nothing).
    fn refresh_rename_menu(&self) {
        let put = self.core.browse_put_checked_titles(None);
        *self.put_menu_to.borrow_mut() = self.core.browse_put_checked_to();
        if self.put_menu_shown.borrow().as_ref() != Some(&put) {
            if let Some(items) = &self.selection_items {
                items.set_put(&put);
                *self.put_menu_shown.borrow_mut() = Some(put);
            }
        }
        let now = self.file_commands();
        if self.rename_menu_shown.borrow().as_ref() != Some(&now) {
            if let Some(items) = &self.selection_items {
                items.set_file_commands(&self.core.keymap, &now);
                *self.rename_menu_shown.borrow_mut() = Some(now);
            }
        }
    }

    /// The list has the keys and is on screen: the core's own answer, which it routes keys and commands by (task #414).
    fn browse_keys(&self) -> bool {
        browse_pane::kind().is_some() && self.core.list_has_the_keys()
    }

    /// Whether the keys are being typed into Browse's egui filter: only while it's on screen, as a field that's gone
    /// keeps nothing, however it went (task #260).
    fn browse_filter_typing(&self) -> bool {
        self.browse_egui.typing()
            && browse_pane::kind() == Some(browse_pane::Kind::Egui)
            && self.core.browse_on_screen()
    }

    /// The overlay again, for Browse drawn with egui.
    fn browse_redraw(&mut self) {
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// A field that the overlay draws gets the keys, so neither Browse's rows nor a field of its pane has them any longer.
    fn browse_lets_go(&mut self) {
        self.core.browse_take_keys(false);
        #[cfg(windows)]
        if self.browse_native.is_some() {
            browse_native::click_beside();
        }
    }

    /// Browse's rows or a field of its pane have got the keys, so the field that the overlay draws hasn't any longer. Its pane on Windows
    /// has windows of its own, whose clicks don't come by here.
    fn fields_let_go(&mut self) {
        #[cfg(windows)]
        let typing = self.browse_native.is_some() && browse_native::has_the_keyboard();
        #[cfg(not(windows))]
        let typing = false;
        if self.types_in_a_field() && (typing || self.browse_keys()) {
            self.focus_search(false);
            self.focus_finder(false);
        }
    }

    /// What somebody did in Browse's pane since the last turn, for the core.
    fn browse_events(&mut self) {
        #[cfg_attr(not(windows), allow(unused_mut))] // the native pane has more
        let mut events = std::mem::take(&mut self.browse_egui_events);
        if !events.is_empty() {
            self.overlay_dirty = true;
        }
        #[cfg(windows)]
        if self.browse_native.is_some() {
            events.extend(browse_native::take_events());
        }
        for event in events {
            match event {
                browse_pane::Event::Width(points) => {
                    self.browse_width = points.max(browse_pane::LEAST);
                    self.browse_width_set = true;
                    self.refresh_chrome_inset();
                }
                // A name typed in a field (task #360) goes to the file itself, wherever its row is by now: the rows may be others since the field
                // opened. If the core can't give it, the field opens again on that file's row; when the file has gone,
                // there's only the message.
                browse_pane::Event::Rename { what, name } => {
                    if let Err(why) = self.core.browse_rename_it(&what, &name) {
                        let at = self.core.browse_row_of(&what);
                        if at.is_none() {
                            self.core.show_toast(&why);
                            continue;
                        }
                        #[cfg(windows)]
                        if let (Some(pane), Some(at)) = (self.browse_native.as_mut(), at) {
                            pane.rename_refused(browse_native::Renaming::Row {
                                at,
                                text: name.clone(),
                                folder: what.is_folder(),
                                what: what.clone(),
                                why: Some(why.clone()),
                            });
                        }
                        if browse_pane::kind() == Some(browse_pane::Kind::Egui) {
                            self.browse_egui.renaming =
                                Some(browse_egui::Renaming::new(what, name, Some(why)));
                        }
                    }
                }
                // A menu of the list's with Move and Copy Checked Files, called as the core says for that folder.
                #[cfg(windows)]
                browse_pane::Event::Menu(ask) => {
                    let put = self.core.browse_put_checked_titles(ask.folder());
                    // The folder those words name, for a menu of the list's empty part: a click goes there (Rowan).
                    let to = ask
                        .folder()
                        .is_none()
                        .then(|| self.core.browse_put_checked_to())
                        .flatten();
                    // New folder only where a folder is listed: not among folders viewed together.
                    let listed = self.core.browse_view().folder.is_some();
                    // What a row's Delete is about, from now on, whatever is listed or selected when it's chosen.
                    let trash = ask.row().and_then(|at| self.core.browse_to_trash(at));
                    browse_native::show_menu(&ask, (put, to), listed, trash);
                }
                #[cfg(windows)]
                browse_pane::Event::NameTreeFolder(path) => {
                    if let Some(pane) = self.browse_native.as_mut() {
                        // Which folder it is, once, as the field opens: another that takes its place keeps its name.
                        let what = self.core.folder_named(&path);
                        pane.rename_tree_folder(&path, what);
                    }
                }
                #[cfg(windows)]
                browse_pane::Event::RenameFolder { path, what, name } => {
                    if let Err(why) = self.core.browse_rename_it(&what, &name) {
                        if let Some(pane) = self.browse_native.as_mut() {
                            pane.rename_refused(browse_native::Renaming::Tree {
                                path,
                                what,
                                text: name,
                                why: Some(why),
                            });
                        }
                    }
                }
                // Tab in the address field (task #380): the chosen offer goes in, and the field gets the new text.
                browse_pane::Event::AddressComplete => {
                    if let Some(text) = self.core.browse_address_complete() {
                        #[cfg(windows)]
                        if let Some(pane) = self.browse_native.as_mut() {
                            pane.set_address_text(&text);
                        }
                        self.browse_egui.set_address_text(text);
                    }
                }
                #[cfg(windows)]
                browse_pane::Event::AwayDrive(root) => self.ask_about_away(root),
                browse_pane::Event::ConnectListed => self.connect_listed(),
                event => browse_pane::apply(&mut self.core, event),
            }
        }
        self.fields_let_go();
    }

    /// Browse's pane and the room the picture leaves for it, after the core's turn.
    fn sync_browse(&mut self) {
        if browse_pane::kind().is_none() {
            return;
        }
        self.browse_synced = Some(self.core.browse_visible());
        // The folders Browse watches for new files (task #362): the watcher re-registers only when they're others.
        if let Some(watch) = self.browse_watch.as_mut() {
            watch.watch(self.core.browse_watched());
        }
        // The fixed drives, where the address bar may offer folders (task #380), told again when what's known of the drives
        // changed: on Windows they're known once the survey's thread has asked (task #403).
        let drives = browse_places::drives_version();
        if self.told_own_drives.replace(drives) != Some(drives) {
            self.core.browse_may_offer_in(browse_places::own_drives());
            // A pin on a network drive that isn't connected is gray (task #432).
            if let Some(shares) = browse_places::shares() {
                self.core.browse_drives_are(shares);
            }
            // A share that the file manager has connected, on Linux, shows up now and not at the next move of the mouse (task #432).
            if browse_pane::kind() == Some(browse_pane::Kind::Egui) {
                self.browse_egui.places_changed();
                self.browse_redraw();
            }
        }
        if self.content_insets_px() != self.core.host_insets() {
            self.refresh_chrome_inset();
        }
        // The egui pane's field for a name opens when the core says somebody wants to type one (task #360); the native
        // pane asks the same in its own sync.
        if browse_pane::kind() == Some(browse_pane::Kind::Egui) {
            if let Some(at) = self.core.browse_name_now() {
                if let Some(what) = self.core.browse_named(at) {
                    let name = what.name();
                    self.browse_egui.renaming = Some(browse_egui::Renaming::new(what, name, None));
                    self.browse_redraw();
                }
            }
        }
        #[cfg(windows)]
        if browse_pane::kind() == Some(browse_pane::Kind::Native) {
            let Some(window) = self.window.clone() else {
                return;
            };
            let scale = f64::from(self.core.viewport.scale_factor);
            if self.browse_native.is_none() && self.core.browse_visible() {
                self.browse_native =
                    hwnd_of(&window).and_then(|h| browse_native::NativePane::new(h, scale));
                // The sidebar's width and the columns as somebody left them.
                if let Some(pane) = self.browse_native.as_mut() {
                    let s = &self.core.settings;
                    pane.kept(s.browse_sidebar_width, s.browse_columns.as_deref());
                }
            }
            let top = self.chrome_inset_px();
            let size = window.inner_size();
            let width = self.browse_width_px();
            if let Some(pane) = self.browse_native.as_mut() {
                pane.sync(&mut self.core, (size.width, size.height), top, width, scale);
            }
        }
        self.refresh_browse_menu();
    }

    /// Edit ▸ Check All by the photo, Select All by a text and while Browse or a field has the keys (the owner, 2026-12-30). muda
    /// has no hook for a menu that's about to open, so it's kept in step as the keys move.
    fn refresh_all_label(&mut self) {
        let rows_or_text =
            self.browse_keys() || self.a_field_has_the_keys() || self.text_is_shown();
        if self.all_label_shown != Some(rows_or_text) {
            if let Some(items) = &self.selection_items {
                items.set_all_label(&self.core.keymap, rows_or_text);
                self.all_label_shown = Some(rows_or_text);
            }
        }
    }

    /// Somebody types in a field that the overlay draws: Find's, the transcript's search or one of Browse's as egui draws it.
    fn a_field_has_the_keys(&self) -> bool {
        self.types_in_a_field() || self.browse_filter_typing()
    }

    /// Select All and Copy from the menu go to the field that somebody types in. Whether this was one of them.
    fn field_hears(&mut self, action: Action) -> bool {
        // A press that the panels haven't heard of can have moved the keys.
        if self.unseen.waits() {
            self.panels_catch_up();
        }
        let Some(event) = search_keys::for_a_field(action).filter(|_| self.a_field_has_the_keys())
        else {
            return false;
        };
        if let Some(overlay) = self.egui_overlay.as_mut() {
            overlay.give(event);
        }
        self.browse_redraw();
        true
    }

    /// The native menu's items that go with Browse, when they've changed: with either pane (no native menu on Linux).
    fn refresh_browse_menu(&mut self) {
        self.refresh_rename_menu();
        // Edit ▸ Select Checked Files goes by whether Browse has the keys, which isn't in the menu's state.
        let keys = self.browse_keys();
        if self.browse_menu_keys != Some(keys) {
            if let Some(items) = &self.selection_items {
                items.browse_has_keys(keys);
                self.browse_menu_keys = Some(keys);
            }
        }
        let shown = self.browse_menu_shown();
        if self.browse_menu_shown != Some(shown) {
            if let Some(items) = &self.selection_items {
                items.browse_shown(shown.is_some(), shown.unwrap_or(false));
                self.browse_menu_shown = Some(shown);
            }
        }
        // View ▸ Browse as Grid or as List: the one on screen is checked.
        let layout = shown.map(|_| self.core.browse_layout());
        if self.browse_menu_layout != Some(layout) {
            if let Some(items) = &self.selection_items {
                items.browse_layout(layout);
                self.browse_menu_layout = Some(layout);
            }
        }
    }

    /// Whether the docked toolbar (task #61) should show: the setting is on and we're in
    /// windowed mode. Hidden in the chrome-free fullscreen speed mode (like the menu bar).
    /// macOS uses its own native toolbar, so this winit strip is off there.
    fn toolbar_visible(&self) -> bool {
        cfg!(not(target_os = "macos")) && self.core.windowed && self.core.settings.show_toolbar
    }

    /// The toolbar is egui's, drawn in the overlay: not while the native one stands in for it.
    fn egui_toolbar(&self) -> bool {
        self.toolbar_visible() && !(cfg!(windows) && native_toolbar_wanted())
    }

    /// The native toolbar (Windows' own; `BLAZE_TOOLBAR=egui` for the egui strip): made with the window, placed in the strip the toolbar reserves, shown
    /// what the egui strip would show, and what was used in it done as the egui strip's is.
    #[cfg(windows)]
    fn sync_native_toolbar(&mut self) {
        if !toolbar_native::wanted() {
            return;
        }
        let at = self.toolbar_visible().then(|| {
            let w = self
                .window
                .as_ref()
                .map_or(0, |w| w.inner_size().width as i32);
            (
                0,
                self.menu_inset_px() as i32,
                w,
                self.toolbar_inset_px() as i32,
            )
        });
        if self.native_toolbar.is_none() && at.is_some() {
            let parent = self.window.as_ref().and_then(|w| hwnd_of(w));
            self.native_toolbar = parent.and_then(toolbar_native::NativeToolbar::new);
        }
        let st = at.map(|_| self.build_toolbar_state());
        let Some(bar) = self.native_toolbar.as_mut() else {
            return;
        };
        bar.place(at);
        if let Some(st) = st {
            bar.show(
                st,
                &self.core.keymap,
                f64::from(self.core.viewport.scale_factor),
            );
            bar.slide(self.core.slide_progress());
        }
        for action in bar.take_actions() {
            self.apply_panel_action(action);
        }
    }

    /// Physical-pixel strip the toolbar reserves at the top (below any menu bar), 0 when hidden.
    /// Added to the renderer's `content_insets` so a fit photo sits below the bar, not under it.
    fn toolbar_inset_px(&self) -> u32 {
        if self.toolbar_visible() {
            (toolbar::TOOLBAR_H * self.core.viewport.scale_factor).round() as u32
        } else {
            0
        }
    }

    /// Total top chrome inset (physical px): the Linux menu bar plus the toolbar. The renderer
    /// reserves this so fit content clears all in-client top chrome.
    fn chrome_inset_px(&self) -> u32 {
        self.menu_inset_px() + self.toolbar_inset_px()
    }

    /// What the picture leaves free: the chrome at the top, and Browse at the left while it's there (task #260).
    fn content_insets_px(&self) -> blaze_render::Insets {
        let left = if browse_pane::kind().is_some() && self.core.browse_on_screen() {
            self.browse_width_px()
        } else {
            0
        };
        blaze_render::Insets {
            left,
            top: self.chrome_inset_px(),
            right: 0,
            bottom: 0,
        }
    }

    /// Re-reserve/free the top chrome band after something that can change it (a live
    /// `show_toolbar` settings toggle, task #61). Re-fits the photo below the new inset and
    /// re-renders the overlay so the strip appears/disappears on the same frame — the atomic
    /// swap the plan calls for. No-op when the inset is unchanged (the common settings edit).
    fn refresh_chrome_inset(&mut self) {
        let insets = self.content_insets_px();
        if self.core.host_insets() != insets {
            self.core.set_content_insets(insets);
            // Re-push the current view so the renderer rebuilds the photo quad against the new
            // content region (the setter only stores the inset; `render` reuses the cached
            // geometry). Without this the image keeps its old fit and doesn't grow/shrink into
            // the space the toolbar freed or took — Fit/Fill re-fit, zoom/pan overflow rides under.
            self.core.push_view();
            self.core.draw();
        }
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// Build the toolbar's live state from the core (task #61). `&mut` because `current_has_motion`
    /// resolves + caches Live-Photo pairing on first touch. Reads present-truth (`display_counter`
    /// from `displayed_item`), the video-aware motion accessors, and the menu-state toggles.
    fn build_toolbar_state(&mut self) -> toolbar::ToolbarState {
        let has_motion = self.core.current_has_motion();
        let playing = self.core.motion_playing();
        let counter = self.core.display_counter();
        let tree_visible = self.core.tree_panel_visible();
        let slideshow_interval = self.core.slideshow.interval;
        // The menu-state toggles (info line / Details tab / file actions) — the same source
        // the native menu checkmarks read, so the toolbar's on-states can't drift from them.
        let ms = self.current_menu_state();
        // The toolbar goes by the panels' *Panel opacity* (#61), so one control tunes all the chrome.
        let dark = self.core.hud_dark;
        let alpha = panels_ui::opacity_to_alpha(self.core.settings.panel_opacity, dark);
        toolbar::ToolbarState {
            dark,
            alpha,
            counter,
            has_motion,
            playing,
            slideshow: ms.slideshow,
            slideshow_interval,
            slide: self.core.slide_progress().map(toolbar::SlideFill::new),
            info_basic: ms.info_basic,
            info_full: ms.info_full,
            tree_visible,
            can_delete: ms.file_actions_enabled,
            can_rotate: !self.core.text_presented(),
            browse: browse_pane::kind()
                .is_some()
                .then(|| self.core.browse_visible()),
        }
    }

    /// Whether the egui overlay has **any** content to composite — the interactive panels
    /// *or* the non-interactive info readout (`i`). Drives overlay activation/render. (The
    /// plain info line is deliberately absent from [`overlay_panel_visible`](Self::overlay_panel_visible),
    /// which gates *pointer* routing: the readout must never intercept clicks meant for the
    /// photo. With a live video it joins that gate via `video_bar_interactive` — the playback
    /// bar is a scrubber.)
    fn overlay_visible(&self) -> bool {
        self.overlay_panel_visible()
            || self.egui_toolbar()
            || self.core.info_line_visible()
            // The check of a selected photo (task #259).
            || self.core.selected_here()
            || self.passing.up()
            // Keep compositing (and re-rendering) through any layer's fade-out.
            || self
                .info_vanished_at
                .is_some_and(|at| at.elapsed() < INFO_FADE_OUT)
            || self.tree_fade.fading_out()
            || self.inspector_fade.fading_out()
            || self.date_fade.fading_out()
            // A PDF text selection is tinted in the overlay, so it stays up with no chrome.
            || self.last_highlight_sig.is_some()
            // A song's waveform and card are its content (task #179).
            || self.core.song_card().is_some()
            || self.core.waveform_frame().is_some()
            || self.text_said().is_some()
            || self.text_find.shown && self.text_is_shown()
            || self.sides_shown.is_some()
            || self.core.book_shows_a_photo()
            || self.side_fade.fading_out()
            // A screen reader has its words from there.
            || self.text_read().is_some()
    }

    /// Whether the info line currently carries the interactive video playback bar
    /// (task #79 follow-up): visible line + a live session's progress row. Runs on
    /// every pointer event, so the no-video common case short-circuits first.
    fn video_bar_interactive(&self) -> bool {
        (self.core.video.is_some() || self.core.audio_bar().is_some())
            && self.core.info_line_visible()
            && self.core.video_progress_row().is_some()
    }

    /// Typing in the transcript's search field (task #293): whether this key press was the field's. Ctrl+F
    /// leads there while the tab is open. While the field has the keys, its presses stay with it (egui has
    /// them already) and Esc, Return, Up and Down do what they do in a search; a release never comes here,
    /// so the core always hears it.
    fn search_takes(&mut self, code: KeyCode, alt_gr: bool, event_loop: &ActiveEventLoop) -> bool {
        use search_keys::SearchKey;
        if let Some(taken) = self.finder_takes(code, alt_gr) {
            self.drain_effects(event_loop);
            return taken;
        }
        let tab_open = self.core.inspector_panel_visible()
            && self.core.inspector_tab() == blaze_app_core::InspectorTab::Transcript
            && !self.core.transcript_page().paragraphs.is_empty();
        let mods = self.core.mods;
        if !self.search.focused {
            // Browse's filter goes first while Browse has the keys (task #260).
            let browse_has_keys = browse_pane::kind().is_some()
                && self.core.browse_on_screen()
                && self.core.browse_view().has_keys;
            if tab_open
                && !browse_has_keys
                && code == KeyCode::KeyF
                && mods.ctrl
                && !mods.alt
                && !mods.shift
            {
                self.focus_search(true);
                return true;
            }
            return false;
        }
        let has_text = !self.search.text.is_empty();
        // AltGr typing a character is the field's (task #343).
        let mods = search_keys::chord_mods(mods, alt_gr);
        // The chords that aren't the text's go on to the core, as releases always do.
        if search_keys::for_core(true, true, code, mods, has_text) {
            return false;
        }
        let taken = match search_keys::route(true, code, mods.ctrl, mods.alt, has_text) {
            SearchKey::App => false,
            SearchKey::Field => true,
            SearchKey::Clear => {
                self.search.text.clear();
                self.search.found = None;
                self.search.at = 0;
                true
            }
            SearchKey::Leave => {
                self.focus_search(false);
                true
            }
            SearchKey::Go => {
                self.go_to_place(self.search.at);
                true
            }
            SearchKey::Next => {
                let n = self.search.found.as_ref().map_or(0, |(_, p)| p.len());
                self.search.at = (self.search.at + 1).min(n.saturating_sub(1));
                true
            }
            SearchKey::Previous => {
                self.search.at = self.search.at.saturating_sub(1);
                true
            }
        };
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
        self.drain_effects(event_loop);
        taken
    }

    /// The input method is for a field that's typed in.
    fn allow_ime(&mut self) {
        let on = self.types_in_a_field();
        if self.ime_allowed != on {
            self.ime_allowed = on;
            if let Some(w) = self.window.as_ref() {
                w.set_ime_allowed(on);
            }
        }
    }

    /// Give the search field the keys, or take them back. The input method is allowed only while it has them.
    fn focus_search(&mut self, on: bool) {
        if self.search.focused == on {
            return;
        }
        self.search.focused = on;
        self.unseen.expects();
        if on {
            self.text_find.focused = false;
            self.browse_lets_go();
        }
        self.allow_ime();
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// Where the search's text is said, again: when it changes, and when more has been heard.
    fn find_in_transcript(&mut self) {
        if self.search.text.trim().is_empty() {
            self.search.found = None;
            return;
        }
        let (count, places) = self.core.transcript_find(&self.search.text);
        self.search.at = self.search.at.min(places.len().saturating_sub(1));
        self.search.found = Some((count, std::sync::Arc::new(places)));
        self.overlay_dirty = true;
    }

    /// Go to the `i`th place found, and follow what's heard from there.
    fn go_to_place(&mut self, i: usize) {
        let Some(at) = self
            .search
            .found
            .as_ref()
            .and_then(|(_, p)| p.get(i))
            .map(|p| p.excerpt.at)
        else {
            return;
        };
        self.search.at = i;
        self.core.transcript_go_to(at);
        self.transcript_follows = true;
        self.overlay_dirty = true;
    }

    /// Whether the windowed menu bar should show — **Linux only** (the egui stand-in for the
    /// native muda bar, which can't attach to winit's non-GTK window). Windowed mode only; the
    /// fullscreen speed mode stays chrome-free, matching the native bar's windowed-only rule.
    fn menu_bar_visible(&self) -> bool {
        cfg!(all(unix, not(target_os = "macos"))) && self.core.windowed
    }

    /// Mark the egui overlay for a re-render this turn and wake the redraw — used when
    /// menu state changes from the key/mouse handlers (outside an egui frame).
    #[cfg(all(unix, not(target_os = "macos")))]
    fn touch_overlay(&mut self) {
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// Feed one key press to the menu bar's state machine ([`menu::menu_nav_key`]),
    /// building the live menu spec so enabled/disabled rows are honored. `Ignored` means
    /// the menus don't own this key in the current state — let the keymap have it.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn menu_key(&mut self, code: KeyCode) -> menu::MenuKeyOutcome {
        use menu::{MenuKey, MenuKeyOutcome};
        if code == KeyCode::Escape && self.title_chooser.take().is_some() {
            self.overlay_dirty = true;
            return MenuKeyOutcome::Consumed;
        }
        let open = self.menu_nav.open.is_some();
        let alt = self.core.mods.alt;
        let key = if open {
            match code {
                KeyCode::Escape => Some(MenuKey::Esc),
                KeyCode::ArrowLeft => Some(MenuKey::Left),
                KeyCode::ArrowRight => Some(MenuKey::Right),
                KeyCode::ArrowUp => Some(MenuKey::Up),
                KeyCode::ArrowDown => Some(MenuKey::Down),
                KeyCode::Home => Some(MenuKey::Home),
                KeyCode::End => Some(MenuKey::End),
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Some(MenuKey::Activate),
                KeyCode::F10 => Some(MenuKey::F10),
                c => letter_of(c).map(|ch| {
                    if alt {
                        MenuKey::AltChar(ch)
                    } else {
                        MenuKey::Char(ch)
                    }
                }),
            }
        } else if code == KeyCode::F10 {
            Some(MenuKey::F10)
        } else if alt {
            letter_of(code).map(MenuKey::AltChar)
        } else {
            None
        };
        match key {
            Some(k) => {
                let groups = menu::menu_bar_spec(
                    &self.core.keymap,
                    &self.current_menu_state(),
                    [false, true].map(|forward| self.core.chapter_destination(forward).is_some()),
                    self.core.disc_menu_id() != 0,
                    &self.browse_menu(),
                    &self.file_commands(),
                    self.text_menu_state().as_ref(),
                );
                menu::menu_nav_key(&mut self.menu_nav, &groups, k)
            }
            // An open dropdown grabs unmapped presses too (digits, F-keys…) so they
            // never leak into photo nav underneath the menu.
            None if open => MenuKeyOutcome::Consumed,
            None => MenuKeyOutcome::Ignored,
        }
    }

    /// Physical-pixel top strip to reserve for the windowed menu bar (0 elsewhere / in
    /// fullscreen). Fed to the renderer's `content_insets` so the photo fits + centers
    /// *below* the bar instead of under it — never clipping the image's top edge. Scales
    /// [`panels_ui::MENU_BAR_H`] by the live DPI factor.
    fn menu_inset_px(&self) -> u32 {
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.menu_bar_visible() {
            return (panels_ui::MENU_BAR_H * self.core.viewport.scale_factor).round() as u32;
        }
        0
    }

    /// Recreate the overlay's offscreen target for a new surface size and force a
    /// re-render (the panels re-lay-out; the renderer is re-handed the new texture).
    /// Tell the core what the keyboard prints (task #353), when the layout is new: the names in menus, tooltips,
    /// Help and the Shortcuts editor follow it. Presses go by what the key prints anyway; this is only the names.
    #[cfg(windows)]
    fn tell_keyboard(&mut self) {
        let layout = keyboard_layout::layout();
        if layout == self.keyboard_layout {
            return;
        }
        self.keyboard_layout = layout;
        self.core.set_keyboard(&keyboard_layout::printed_keys());
        // The menus' hints are the shell's own: spelled anew, and the state re-asserted so the items that label
        // themselves (Select, Next, Play/Pause) are too. The toolbar's tips and the editor read the keymap live.
        if let Some((hints, _)) = self.key_hints.as_ref() {
            hints.refresh(&self.core.keymap);
        }
        #[cfg(windows)]
        if let Some(bar) = self.native_toolbar.as_mut() {
            bar.forget();
        }
        self.menu_state = None;
        self.all_label_shown = None;
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    fn resize_overlay(&mut self, w: u32, h: u32) {
        if let Some(dev) = self.core.renderer.as_ref().map(|r| r.device()) {
            if let Some(ov) = self.egui_overlay.as_mut() {
                ov.resize(dev, w, h);
            }
        }
        self.overlay_dirty = true;
        // Re-lay-out the panels *now* rather than deferring to the next `about_to_wait`.
        // A live resize reconfigures the swapchain and repaints synchronously (see the
        // `Resized` handler → `handle_resized`), so a deferred re-render would let that
        // frame composite the stale, old-size overlay texture — stretched to the new
        // viewport by the 1:1 fullscreen-triangle compositor. Only when a panel or the
        // info line is actually shown; nothing composites otherwise.
        //
        // It stays dirty, so the panels are laid out once more on the next frame (task #348): a
        // scroll area, such as a long Details, sizes itself from the frame before, so the first
        // pass at a taller size leaves the newly shown part blank until something else redraws.
        if self.overlay_visible() {
            self.render_overlay_frame();
        }
    }

    /// Hand the core's subtitle overlay to the wgpu presenter (task #90.5) — this shell's
    /// half of the contract `tick_subtitles` fills in.
    ///
    /// ⚠ **Shell-local on purpose; this does NOT belong in `tick_subtitles`.** The macOS
    /// host draws the very same bitmap as a SwiftUI overlay above its `AVPlayerLayer`
    /// (`blaze-mac-ffi`'s `subtitle_rgba`/`subtitle_rect`). Moving this into the shared tick
    /// would draw every cue twice there — once into a canvas the player layer is covering,
    /// once for real. One rasterizer, two presenters, and each shell owns its own.
    ///
    /// Re-uploads only when the core's generation moves, which is on a cue change — never
    /// on the ~120 frames per second in between.
    fn present_subtitles(&mut self) {
        let gen = self.core.subtitles.gen();
        if gen == self.subtitle_gen {
            return;
        }
        self.subtitle_gen = gen;
        // Split the borrow: the bitmap is read out of `subtitles` while `renderer` is
        // borrowed mutably. Disjoint fields, so destructuring is what makes it legal.
        let AppCore {
            subtitles,
            renderer,
            viewport,
            ..
        } = &mut self.core;
        let Some(r) = renderer.as_mut() else {
            return;
        };
        // `rect()` is logical points (what a UI toolkit positions in — the macOS host's
        // unit); wgpu draws in physical px. `update()` divided by this exact factor, so
        // multiplying back is the inverse, not an approximation.
        let s = viewport.scale_factor.max(0.01);
        match (subtitles.bitmap(), subtitles.rect()) {
            (Some(b), Some(rect)) => r.set_subtitle_overlay(
                Some((&b.rgba, b.w, b.h)),
                [rect.x * s, rect.y * s, rect.w * s, rect.h * s],
            ),
            // `gen` moved but there is nothing to show: the cue ended, subtitles were
            // switched off, or the video stopped. Clearing is the whole point of routing
            // every such case through one exit (post-mortem bug #1 — a frozen cue).
            _ => r.set_subtitle_overlay(None, [0.; 4]),
        }
        // A playing video draws every frame anyway, but a paused one draws only on demand.
        // A resize there drew before this tick re-laid the caption, leaving the old rect
        // stretched to the new size, and a track switch or seek would never show at all.
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// Drive the egui rich-panel overlay each `about_to_wait` turn: (re)render the panels
    /// into the offscreen texture when they changed (or an egui animation frame is due)
    /// and hand it to the renderer, or clear the composited layer when nothing is open.
    /// Retained — a nav frame with a static panel open re-renders nothing. Returns egui's
    /// next timed-repaint deadline for the wake calc.
    fn update_overlay(&mut self, now: Instant) -> Option<Instant> {
        // The info-line fade stamps live HERE, on the visibility edge — this runs
        // every turn, while renders don't. (Stamping inside the render was the
        // owner-reported inconsistency: hide-without-a-render popped the line and
        // left a stale appear stamp, so the NEXT show popped too.)
        let line_now = self.core.info_line_visible();
        if line_now != self.info_line_was_visible {
            self.info_line_was_visible = line_now;
            if line_now {
                self.info_shown_at = Some(now);
                self.info_vanished_at = None;
            } else {
                self.info_shown_at = None;
                if self.last_info_line.is_some() {
                    self.info_vanished_at = Some(now);
                }
            }
            self.overlay_dirty = true;
        }
        // A PDF text selection (#182) is drawn in this overlay: re-render whenever what it shows
        // moves (a drag, zoom, pan, rotation or resize), and on its clearing.
        let highlight = self.core.pdf_text_highlight_sig();
        if highlight != self.last_highlight_sig {
            self.last_highlight_sig = highlight;
            self.overlay_dirty = true;
        }
        // The check comes and goes with its photo (task #259).
        // So does the count beside it (task #283).
        let count = panels_ui::Count::snapshot(&self.core);
        let selected = (self.core.selected_here(), count);
        if self.selected_shown != selected {
            self.selected_shown = selected;
            self.overlay_dirty = true;
        }
        // The date going by (task #274): a render when it comes or goes, or the photo's date
        // changes. Nothing else in the overlay changes with it.
        let date = self.core.date_passing();
        let settings = &self.core.settings;
        if self.passing.update(
            date.as_deref(),
            settings.passing_date,
            settings.info_line_align,
        ) | self.date_fade.edge(date.is_some(), now)
        {
            self.overlay_dirty = true;
        }
        let pointer_rests = self.follow_sides(now);
        // Same edge tracking for the faded panels (tree / Inspector).
        if self.tree_fade.edge(self.core.tree_panel_visible(), now)
            | self
                .inspector_fade
                .edge(self.core.inspector_panel_visible(), now)
        {
            self.overlay_dirty = true;
        }
        // Toolbar (task #61): re-render when a button's state changes (counter, play, toggles)
        // or while a nav button is held (so the mouse-up release edge is observed within a tick,
        // even if the blaze loop is momentarily idle). Retained otherwise — a static toolbar over a
        // still photo re-renders nothing.
        #[cfg(windows)]
        self.sync_native_toolbar();
        if self.egui_toolbar() {
            let st = self.build_toolbar_state();
            if self.last_toolbar_state != Some(st) {
                self.last_toolbar_state = Some(st);
                self.overlay_dirty = true;
            }
            if self.toolbar_nav_held.is_some() {
                self.overlay_dirty = true;
            }
        } else if self.last_toolbar_state.take().is_some() {
            self.overlay_dirty = true;
        }
        if !self.overlay_visible() {
            // Nothing open: drop the composited layer once, on the visibility edge.
            if self.overlay_active {
                if let Some(r) = self.core.renderer.as_mut() {
                    r.set_egui_overlay(None);
                }
                // No layer, no highlight: a present held for one may go.
                self.core.pdf_text_overlay_drawn(None);
                // And nothing of the panels for a screen reader, as no frame will say so.
                if let Some(o) = self.egui_overlay.as_mut() {
                    o.nothing_shown();
                }
                self.overlay_active = false;
                self.overlay_dirty = false;
                if let Some(w) = self.window.as_ref() {
                    w.request_redraw();
                }
            }
            return None;
        }
        // A panel is open. Re-render egui only when it changed, an egui animation frame is due,
        // or it just became visible — never per nav frame (retained texture). Renders are
        // FLOORED to the refresh interval: egui asks for ASAP repaints while a control is hovered
        // (tooltip fade) or a nav button is held, and an unthrottled render→request_redraw→render
        // loop would spin the event loop far above vsync (audible GPU coil-whine). First
        // activation renders immediately (no blank frame); everything else waits out the frame,
        // so any deferred work is picked up on the next slot (≤ one refresh later, imperceptible).
        let frame = self.core.frame_interval;
        let throttled = self
            .last_overlay_render
            .is_some_and(|t| now.saturating_duration_since(t) < frame);
        let repaint_due = self
            .egui_overlay
            .as_ref()
            .and_then(|o| o.repaint_at())
            .is_some_and(|at| now >= at);
        // A screen reader asked: the tree comes with a frame, which nothing else may have asked for (task #427).
        let reader = self
            .egui_overlay
            .as_ref()
            .is_some_and(|o| o.screen_reader_waits());
        self.overlay_dirty |= reader;
        let want = self.overlay_dirty || repaint_due;
        if !self.overlay_active || (want && !throttled) {
            // `--metrics` reports what a render of the panels costs, as "overlay".
            let t0 = Instant::now();
            self.render_overlay_frame();
            self.core.metrics.record("overlay", t0.elapsed());
            self.last_overlay_render = Some(now);
            self.overlay_dirty = false;
            self.unseen.drawn();
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }
        // Next wake. If we still owe a render (a dirty or a due repaint we throttled), ask to wake
        // one frame after the last render — never "now", which would busy-spin the loop above. Any
        // genuinely future egui repaint stands on its own; an ASAP request floors to that slot.
        let next_slot = self.last_overlay_render.map(|t| t + frame);
        let owe = self.overlay_dirty
            || self
                .egui_overlay
                .as_ref()
                .and_then(|o| o.repaint_at())
                .is_some_and(|at| now >= at);
        let future_repaint = self
            .egui_overlay
            .as_ref()
            .and_then(|o| o.repaint_at())
            .filter(|&at| at > now);
        let owed = owe.then_some(next_slot).flatten();
        [owed, future_repaint, pointer_rests]
            .into_iter()
            .flatten()
            .min()
            .filter(|&at| at > now)
    }

    /// Draws the panels now, before a key that came right after a press they haven't heard of yet ([`unseen`]): so they've said
    /// who has the keys. Not floored to the display's rate as in [`Self::update_overlay`], which doesn't matter for this one key.
    fn panels_catch_up(&mut self) {
        // A field may say only in the next frame that it has the keys.
        for _ in 0..3 {
            if !self.overlay_visible() {
                break;
            }
            let now = Instant::now();
            self.overlay_dirty = false;
            self.render_overlay_frame();
            self.last_overlay_render = Some(now);
            self.browse_events();
            let again = (self.egui_overlay.as_ref()).and_then(|o| o.repaint_at());
            if !self.overlay_dirty && again.is_none_or(|at| at > now) {
                break;
            }
        }
        self.unseen.drawn();
        // What the last one changed is drawn in the next turn.
        self.overlay_dirty = true;
    }

    /// Render one egui frame of the open panels into the overlay's offscreen texture and
    /// hand it to the renderer. The panel data is snapshotted from the core so the egui
    /// closure doesn't borrow it; panel actions collected during the frame are applied
    /// afterward (once the egui borrows have ended).
    fn render_overlay_frame(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        // The toolbar's state (task #61), computed before the immutable-borrow closure below
        // (`current_has_motion` needs `&mut`). `None` when the toolbar is hidden.
        let toolbar_state = self.egui_toolbar().then(|| self.build_toolbar_state());
        let (text_read, text_has_keys) = (self.text_read().cloned(), self.text_has_keys());
        let mut frame = panels_ui::PanelFrame::snapshot(&self.core);
        if let Some(t) = frame.inspector.as_mut().and_then(|i| i.transcript.as_mut()) {
            t.follows = self.transcript_follows;
            t.search = self.search.clone();
        }
        // PB_DOOR_DIAG: every time the overlay texture is actually rebuilt, whether the door card
        // is in it. If the card is stuck on screen but these lines STOP (no rebuild) while the
        // core's `[door-diag] draw door_card=None` keeps printing, the overlay texture is stale
        // (shell bug). If `frame.door=Some` here, the core still believes it's a door (core bug).
        if door_diag() {
            eprintln!(
                "[door-diag] shell render_overlay_frame: frame.door={:?} core.door_presented={} displayed={:?}",
                frame.door.as_ref().map(|d| d.name.clone()),
                self.core.door_presented(),
                self.core.displayed_item,
            );
        }
        // Fade the info line in/out over ~100 ms (macOS-shell parity — its SwiftUI
        // overlays transition; the egui line used to pop, most visibly on the
        // video hover reveal). Appearances ramp `fade` up; a disappearance keeps
        // drawing the *last* line briefly with `fade` ramping down. The line
        // itself requests egui repaints while fading.
        let now = Instant::now();
        // The tree + Inspector share the same ramp mechanics (retained content
        // draws through the out leg after the core hides the panel).
        frame.tree_fade = self.tree_fade.resolve(&mut frame.tree, now);
        frame.inspector_fade = self.inspector_fade.resolve(&mut frame.inspector, now);
        frame.date = self.passing.pill();
        let date_fade = self.date_fade.resolve(&mut frame.date, now);
        if let Some(date) = &mut frame.date {
            date.fade = date_fade;
        }
        // Snapshot the track labels on demand. Dismiss on file changes, and
        // never put a popup in the outgoing bar captured for a fade.
        if frame
            .info
            .as_ref()
            .is_none_or(|line| line.progress.is_none())
        {
            self.movie_picker = None;
        }
        match frame.info.take() {
            Some(mut line) => {
                // Ramp from the appear stamp `update_overlay` set on the edge.
                line.fade = self
                    .info_shown_at
                    .map(|s| now.duration_since(s).as_secs_f32() / INFO_FADE_IN.as_secs_f32())
                    .unwrap_or(1.0)
                    .min(1.0);
                self.last_info_line = Some(line.clone());
                if let (Some(pr), Some(picker)) = (&mut line.progress, &mut self.movie_picker) {
                    if pr.session != picker.session {
                        self.movie_picker = None;
                    } else {
                        if !picker.known && self.core.subtitle_tracks_known() {
                            *picker = panels_ui::MoviePicker::open(&mut self.core, picker.kind);
                        }
                        pr.picker = Some(picker.clone());
                    }
                }
                frame.info = Some(line);
            }
            None => {
                // Fade the LAST line out from the vanish stamp (the core has
                // already hidden it; the shell keeps drawing through the ramp).
                if let (Some(last), Some(gone)) =
                    (self.last_info_line.as_ref(), self.info_vanished_at)
                {
                    let t = now.duration_since(gone).as_secs_f32() / INFO_FADE_OUT.as_secs_f32();
                    if t < 1.0 {
                        let mut line = last.clone();
                        line.fade = 1.0 - t;
                        frame.info = Some(line);
                    } else {
                        self.last_info_line = None;
                        self.info_vanished_at = None;
                    }
                }
            }
        }
        // Scan state is shell-owned (`dir_scan`), so the pill is filled in here rather than
        // by `snapshot` (which only reaches the core).
        frame.scan = self.scan_pill_frame();
        // Play-hint fade is shell-owned too (computed by `tick_play_hint` each turn).
        frame.play_hint = self.play_hint_frame.clone();
        // Linux: reserve the menu-bar strip so the top-anchored panels (tree / inspector /
        // scan pill) sit below the bar, not under it. Logical px — the egui overlay lays out
        // in points, same units as the `TopBottomPanel` height (not the physical `menu_inset_px`).
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.menu_bar_visible() {
            frame.top_inset = panels_ui::MENU_BAR_H;
        }
        // The toolbar (task #61) stacks below any menu bar, so the top-anchored panels clear both. The native one too.
        if self.toolbar_visible() {
            frame.top_inset += toolbar::TOOLBAR_H;
        }
        let mut actions: Vec<panels_ui::PanelAction> = Vec::new();
        // The Thumbnails strip (task #83) is rendered after `build` in the same egui frame — it
        // reads the core's RAM thumb store live and owns an egui texture cache, so it can't be a
        // pure `PanelFrame` snapshot. Take its pending follow-scroll here (the mutable core op,
        // the macOS `take_thumb_scroll`) before the immutable core borrows below; apply the
        // FollowState handshake via the returned actions.
        let thumbs_visible = self.core.thumbs_visible();
        let thumb_pending = if thumbs_visible {
            let to = self.core.strip_scroll();
            self.core.thumbs.pending_scroll = None;
            to
        } else {
            None
        };
        // The left pane's + Inspector's live widths are shell-owned (resizable).
        frame.inspector_width = self.inspector_width;
        // Folders and Thumbnails begin at Browse's right edge, never behind it, and are no wider than the room beside it
        // (task #260): egui would push one that's too wide back over it.
        let scale = self.core.viewport.scale_factor.max(0.1);
        frame.left_inset = self.content_insets_px().left as f32 / scale;
        frame.text_trouble = self.text_said();
        frame.text_find = self.find_field();
        frame.sides = self.side_switch();
        frame.sides_fade = self.side_fade.resolve(&mut frame.sides, now);
        if let Some(card) = self.other_card() {
            frame.cover(card);
        }
        if let Some(welcome) = frame.welcome.as_mut() {
            welcome.drops = self.drops_arrive;
        }
        let window_pts = self
            .window
            .as_ref()
            .map_or(0.0, |w| w.inner_size().width as f32 / scale);
        frame.pane_width = if frame.left_inset > 0.0 {
            self.tree_width
                .min((window_pts - frame.left_inset - 48.0).max(120.0))
        } else {
            self.tree_width
        };
        let thumbs_dark = frame.dark;
        let thumbs_alpha = frame.panel_alpha;
        let thumbs_top = (frame.left_inset, frame.top_inset);
        let thumbs_width = frame.pane_width;
        // Linux: the windowed menu bar (the egui stand-in for the native muda bar). Build its
        // spec here from the live menu state + keymap — an owned `Vec`, so it can be borrowed
        // into the render closure without tangling with the `&mut self.egui_overlay` borrow
        // below — then draw it in the same egui frame as the panels.
        #[cfg(all(unix, not(target_os = "macos")))]
        let menu_groups: Option<Vec<menu::MenuGroup>> = self.menu_bar_visible().then(|| {
            menu::menu_bar_spec(
                &self.core.keymap,
                &self.current_menu_state(),
                [false, true].map(|forward| self.core.chapter_destination(forward).is_some()),
                self.core.disc_menu_id() != 0,
                &self.browse_menu(),
                &self.file_commands(),
                self.text_menu_state().as_ref(),
            )
        });
        // The highlight this render shows, reported to the core once the texture is handed over.
        let drawn_highlight;
        let mut movie_bar = None;
        // Asks all of `self`, so before the borrows below.
        let browse_points = self.browse_width_px() as f32 / self.core.viewport.scale_factor;
        {
            // Borrowed as a field-local so the egui closure can take it alongside the
            // disjoint `&mut self.egui_overlay` borrow.
            #[cfg(all(unix, not(target_os = "macos")))]
            let menu_nav = &mut self.menu_nav;
            #[cfg(all(unix, not(target_os = "macos")))]
            if self.title_chooser.as_ref().is_some_and(|t| {
                t.deck != self.core.disc_menu_id()
                    || t.session != self.core.video_controls_session_id()
                    || menu_groups.is_none()
            }) {
                self.title_chooser = None;
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            let title_chooser = &self.title_chooser;
            // Disjoint field-locals so the thumbs strip can read the core + own its texture
            // cache inside the closure alongside the `&mut self.egui_overlay` borrow.
            let thumb_core = &self.core;
            let thumb_strip = &mut self.thumb_strip;
            let browse_shown = browse_pane::kind() == Some(browse_pane::Kind::Egui)
                && self.core.browse_on_screen();
            let browse_state = &mut self.browse_egui;
            let browse_events = &mut self.browse_egui_events;
            // The toolbar's held-nav slot (task #61), a disjoint field-local for the closure.
            let toolbar_nav_held = &mut self.toolbar_nav_held;
            // The live keymap, so the toolbar's tooltips show each action's real binding.
            let toolbar_keymap = &self.core.keymap;
            let (device, queue) = match self.core.renderer.as_ref() {
                Some(r) => (r.device(), r.queue()),
                None => return,
            };
            // A PDF text selection (#182), in physical pixels: tinted under every panel.
            let text_highlights = self.core.pdf_text_highlights();
            drawn_highlight = self.core.pdf_text_highlight_sig();
            if let Some(ov) = self.egui_overlay.as_mut() {
                let text = text_read.as_deref().map(|t| (t, text_has_keys));
                ov.run(&window, device, queue, text, |ctx| {
                    panels_ui::pdf_text_highlights(ctx, frame.dark, &text_highlights);
                    if browse_shown {
                        browse_egui::pane(
                            ctx,
                            thumb_core,
                            browse_state,
                            frame.dark,
                            frame.top_inset,
                            browse_points,
                            browse_events,
                        );
                    }
                    movie_bar = panels_ui::build(ctx, &frame, &mut actions);
                    if thumbs_visible {
                        panels_ui::thumbs_panel(
                            ctx,
                            thumb_core,
                            thumb_strip,
                            thumbs_dark,
                            thumbs_alpha,
                            thumbs_top,
                            thumbs_width,
                            1.0,
                            thumb_pending,
                            &mut actions,
                        );
                    }
                    #[cfg(all(unix, not(target_os = "macos")))]
                    if let Some(groups) = &menu_groups {
                        if let Some(chooser) = title_chooser {
                            panels_ui::picker_popup(ctx, chooser, None, &mut actions);
                        }
                        panels_ui::menu_bar(
                            ctx,
                            frame.dark,
                            frame.panel_alpha,
                            groups,
                            menu_nav,
                            &mut actions,
                        );
                    }
                    // The docked toolbar (task #61) — after the menu bar so it stacks below it.
                    if let Some(st) = &toolbar_state {
                        toolbar::toolbar(ctx, st, toolbar_keymap, toolbar_nav_held, &mut actions);
                    }
                });
            }
        }
        self.core.set_movie_bar(movie_bar);
        // The native Browse pane is a window over the picture: where a tooltip or a menu of the overlay's is, it leaves the
        // place uncovered, or the toolbar's tooltips were under it (JD, 2026-12-30).
        #[cfg(windows)]
        if let (Some(pane), Some(ov)) = (self.browse_native.as_mut(), self.egui_overlay.as_ref()) {
            pane.uncover(&ov.popup_rects());
        }
        // Hand the (retained) texture to the renderer for compositing. `pointer_over_panel` is
        // NOT refreshed here — it tracks the *live* pointer in the event handler; deriving it from
        // egui's stored (one-frame-late) pointer here was the source of the right-to-left flicker.
        if let Some(ov) = self.egui_overlay.as_ref() {
            let target = ov.target();
            if let Some(r) = self.core.renderer.as_mut() {
                r.set_egui_overlay(Some(target));
            }
        }
        // The core holds a present whose highlight the overlay doesn't show yet (#182): now it
        // does, so the next present is in step with it.
        self.core.pdf_text_overlay_drawn(drawn_highlight);
        self.overlay_active = true;
        for action in actions {
            self.apply_panel_action(action);
        }
        let asked = self.egui_overlay.as_mut().map(|o| o.take_asked());
        self.answer_reader(asked.unwrap_or_default());
    }

    /// The shell's **single** cursor writer, run once per tick (after the overlay renders). It
    /// composes three sources so egui and the core never fight over the window cursor — the
    /// resize-handle flicker crossing in from the photo. Priority, highest first:
    ///
    /// - a **resize zone** — a panel's reported handle rect, hit-tested against the *live*
    ///   pointer in egui points — wins with the horizontal-resize arrow, geometrically & lag-free;
    /// - else, over a panel, egui's own hover cursor (pointer-hand over a tab/row, text, …);
    /// - else the core's photo cursor (grab while pannable, otherwise the arrow).
    ///
    /// Applies only on a real change, so it's idempotent and never thrashes.
    fn resolve_cursor(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        // The live pointer in egui **points** — same space as the panels' reported handle rects
        // (`ui.min_rect()` is points; the winit pointer is physical, so divide by ppp).
        let ppp = self
            .egui_overlay
            .as_ref()
            .map(|o| o.pixels_per_point())
            .unwrap_or(1.0);
        let pt = self
            .last_pointer
            .map(|(x, y)| (x as f32 / ppp, y as f32 / ppp));
        let in_zone = |zone: Option<[f32; 4]>, open: bool| -> bool {
            match (open, zone, pt) {
                (true, Some(z), Some((px, py))) => {
                    px >= z[0] && px <= z[2] && py >= z[1] && py <= z[3]
                }
                _ => false,
            }
        };
        // Gate each zone on its panel being open (a stale rect from a prior open is ignored).
        let left_open = self.core.tree_panel_visible()
            || self.core.thumbs_visible()
            || self.core.book_contents_shown();
        let over_resize = self.browse_edge.is_held()
            || self.over_browse_edge()
            || in_zone(self.left_pane_edge, left_open)
            || in_zone(self.inspector_edge, self.core.inspector_panel_visible());

        // Controls can appear under a stationary pointer between mouse events.
        let hide = self.core_cursor == contract::CursorKind::Hidden
            && !over_resize
            && self.dialog.is_none()
            && window.has_focus()
            && self.last_pointer.is_some_and(|(x, y)| {
                !self.overlay_panel_visible()
                    || !self
                        .egui_overlay
                        .as_ref()
                        .is_some_and(|o| o.physical_point_over_area(x, y))
            });
        if hide != self.cursor_hidden {
            window.set_cursor_visible(!hide);
            self.cursor_hidden = hide;
        }
        let cursor = if over_resize {
            CursorIcon::EwResize
        } else if self.pointer_over_panel && self.overlay_panel_visible() {
            self.egui_overlay
                .as_ref()
                .map(|o| egui_cursor_to_winit(o.desired_cursor()))
                .unwrap_or(CursorIcon::Default)
        } else if self.text_has_a_link_there() {
            CursorIcon::Pointer
        } else if self.last_pointer.is_some_and(|at| self.text_is_under(at)) {
            CursorIcon::Text
        } else {
            cursor_icon(self.core_cursor)
        };
        if self.applied_cursor != Some(cursor) {
            window.set_cursor(cursor);
            self.applied_cursor = Some(cursor);
        }
    }

    /// Apply a panel interaction (a close/tab/copy/tree action from the egui frame) to
    /// the core, then mark the overlay dirty so it reflects the new state next turn.
    fn apply_panel_action(&mut self, action: panels_ui::PanelAction) {
        use panels_ui::PanelAction as A;
        match action {
            A::CloseHelp => self.core.toggle_help(),
            A::CloseInspector => self.core.panels.inspector = None,
            // Export mode's panel (task #89): each control → the core's setter.
            A::ExportFormat(f) => self.core.export_set_format(f),
            A::ExportQuality(q) => self.core.export_set_quality(q),
            A::ExportLossless(on) => self.core.export_set_lossless(on),
            A::ExportPngCompression(c) => self.core.export_set_png_compression(c),
            A::ExportSize(s) => self.core.export_set_size(s),
            A::ExportCustomSize => self.core.export_custom_size(),
            A::ExportPreviewSide(side) => self.core.export_set_preview_side(side),
            A::ExportPreviewOwnSize(on) => self.core.export_set_preview_own_size(on),
            A::ExportKeep(kind, on) => self.core.export_set_keep(kind, on),
            A::ExportStripMetadata(on) => self.core.export_set_strip_metadata(on),
            A::ExportClose => self.core.export_close(),
            A::ExportCommit => self.core.export_commit(),
            A::CloseTree => self.core.toggle_folder_tree(),
            A::SelectTab(tab) => self.core.panels.open_inspector(tab),
            // Left-pane tab-bar click (task #83) — ride the same ⇧F/⇧T actions the keyboard
            // does (the strip only pushes this for the non-selected tab, so it never closes).
            A::SelectLeftTab(blaze_app_core::LeftTab::Folders) => self.core.toggle_folder_tree(),
            A::SelectLeftTab(blaze_app_core::LeftTab::Thumbnails) => self.core.toggle_thumbnails(),
            A::SelectLeftTab(blaze_app_core::LeftTab::Contents) => self.core.toggle_book_contents(),
            A::CloseThumbs => self.core.toggle_thumbnails(),
            // The left pane's resize drag — store the shared width; next render lays out at it.
            A::SetPaneWidth(w) => self.tree_width = w,
            A::SetInspectorWidth(w) => self.inspector_width = w,
            // The panels report their resize-handle strip rects (egui points) each render so
            // `resolve_cursor` can own the resize arrow geometrically (lag-free crossing in).
            A::PaneResizeZone(r) => {
                self.left_pane_edge = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
            }
            A::InspectorResizeZone(r) => {
                self.inspector_edge = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
            }
            A::ThumbClick(i) => self.core.thumb_jump(i),
            A::ThumbSelect(i) => self.core.click_selected(i, self.core.mods.shift),
            A::PointAtCount(on) => self.core.point_at_count(on),
            A::ShowOnlySelected(only) => self.core.show_only_selected(only),
            A::SortSelected(slot) => self.core.sort_selected(slot),
            A::QuickSortSettings => self.open_quick_sort_settings(),
            // The strip reported its demand window — mirror the macOS `thumbs_set_viewport`:
            // record it, rebalance the cache to it, and kick prefetch to fill it.
            A::ThumbViewport { visible, overscan } => {
                self.core.strip_in_view(visible, overscan);
            }
            A::ThumbUserScrolled => self.core.thumbs.follow.user_scrolled(),
            A::ThumbScrollDone(gen) => self.core.thumbs.follow.programmatic_done(gen),
            A::CopyDetails => self.core.dispatch_action(Action::CopyImageDetails),
            // The tab's button copies what the tab shows. The menu's command takes all of a piece of scene art.
            A::CopyText => self.core.copy_text_shown(),
            A::CopyPageText => self.core.copy_pdf_page_text(),
            A::CopyCaption => self.core.copy_caption(),
            A::CopyDescribe => self.core.dispatch_action(Action::CopyDescription),
            A::CopyTranscript => self.core.copy_transcript(),
            A::TranscriptGo { paragraph, offset } => {
                self.core.transcript_go(paragraph, offset);
                self.transcript_follows = true;
            }
            A::ListedChapter(row) => {
                if let Some(list) = self.core.listed_item() {
                    self.core.go_to_listed_chapter(list, row);
                }
            }
            A::WaveformZoom(closer) => self.core.waveform_zoom_by_button(closer),
            A::WaveformBack => self.core.waveform_go_back(),
            A::TranscriptFollow(on) => self.transcript_follows = on,
            A::TranscriptSearch(text) => {
                self.search.text = text;
                self.search.at = 0;
                self.find_in_transcript();
            }
            A::TranscriptSearchFocus(on) => self.focus_search(on),
            A::TextFind(words) => self.find_typed(words),
            A::TextFindFocus(on) => self.focus_finder(on),
            A::TextFindNext { back } => self.find_next(back),
            A::TextFindClose => self.close_finder(),
            A::TextFindHow(how) => self.find_by(how),
            A::ShowSide(side) => self.core.show_side(side),
            A::TurnBook(on) => _ = self.core.book_turn(on),
            A::BookPart(part) => self.core.book_go_to(part, ""),
            A::ContentsGo(line) => self.core.book_contents_go(line),
            A::ContentsFold(line) => self.core.book_contents_fold(line),
            A::TranscriptPlace(i) => self.go_to_place(i),
            A::TranscriptFrom(from) => self.core.choose_transcript(from),
            // The Describe tab's "Ask" button opens the ask-a-question dialog
            // (`DialogKind::AskImage`) — fully wired on winit (multi-line question field).
            A::Ask => self.core.dispatch_action(Action::AskImage),
            // A Details section-heading button (task #137) already carries the
            // Action it means, so it runs through the same dispatch as the menu
            // item and keymap binding for the same command.
            A::DispatchAction(a) => self.core.dispatch_action(a),
            A::TreeToggle(path) => self.core.fs_tree_toggle(&path),
            A::TreeOpen(path) => self.core.fs_tree_open(path),
            A::FolderMenu(path) => self.folder_menu_asked = Some(path),
            A::TreeExtendUp => self.core.fs_tree_extend_up(),
            // The Thumbnails path bar (task #185): the same core entry the Mac bar calls.
            A::OpenBreadcrumb(path) => self.core.open_breadcrumb(path),
            // An archive folder row: re-scope the deck / open the container folder (task #66).
            A::TreeActivate(i) => self.core.tree_activate(i),
            // The scan pill's Cancel button — same core path as File ▸ Stop Scanning (#131 A.2):
            // dispatch the action so the core runs cancel-keeps-partial + the "Scan stopped" toast.
            A::CancelScan => self.core.dispatch_action(Action::CancelScan),
            A::DiscNotice { id, browse } => self.core.answer_disc_notice(id, browse),
            A::OpenFile => self.core.dispatch_action(Action::OpenFile),
            A::OpenFolder => self.core.dispatch_action(Action::OpenFolder),
            A::OpenOther => self.open_other_card(),
            A::PlayPause => {
                // Click the hint → play (like the P key) and dismiss it (done its job).
                self.play_hint_fade_out = Some(Instant::now());
                self.core.dispatch_action(Action::PlayPause);
            }
            A::OpenStore(url) => {
                #[cfg(windows)]
                reveal::open_uri(&url);
                #[cfg(not(windows))]
                let _ = url;
            }
            A::PlayHintHover(hovered) => self.play_hint_hovered = hovered,
            // The playback bar was clicked/dragged — seek the video to that fraction.
            A::SeekVideo {
                fraction,
                dragging,
                held,
            } => self.core.video_scrub_fraction(fraction, dragging, held),
            A::VideoControlsHeld(held) => {
                self.core.set_video_controls_held(held);
                // The overlay runs after the core chose its wake. On release a
                // paused movie might otherwise sleep right through the fade.
                if let Some(blaze_app_core::app_core::VideoOsd::Until(at)) = self.core.video_osd {
                    self.requested_wake = Some(self.requested_wake.map_or(at, |wake| wake.min(at)));
                }
            }
            A::MovieLevel(level) => {
                self.core.set_movie_level(level);
                if let Some(a) = &self.video_audio {
                    a.set_gain(f32::from(self.core.movie_level()) / 100.);
                }
            }
            A::MoviePicker(request) => {
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    self.title_chooser = None;
                }
                self.movie_picker = request.and_then(|(session, kind)| {
                    (session != 0 && session == self.core.video_controls_session_id())
                        .then(|| panels_ui::MoviePicker::open(&mut self.core, kind))
                });
            }
            A::MovieTrack {
                session,
                deck,
                kind,
                row,
            } => {
                self.movie_picker = None;
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    self.title_chooser = None;
                }
                if session == self.core.video_controls_session_id()
                    && (session != 0 || kind == panels_ui::PickerKind::Titles)
                {
                    match kind {
                        panels_ui::PickerKind::Titles => self.core.play_disc_title(deck, row),
                        panels_ui::PickerKind::Audio => self.select_audio_track(row),
                        panels_ui::PickerKind::Subtitles => self.core.select_subtitle_row(row),
                        panels_ui::PickerKind::Speed => self.choose_speed(row),
                    }
                }
            }
            // The Linux windowed menu bar dispatches through the very same path the native
            // muda bar uses, so an egui menu click behaves identically to a keyboard action.
            #[cfg(all(unix, not(target_os = "macos")))]
            A::Menu(action) => self.dispatch_menu(action),
            // A toolbar one-shot button: the exact `Action` path a keypress/menu item takes.
            A::ToggleBrowse => {
                self.core.toggle_browse();
                self.sync_browse();
            }
            A::ToolbarAction(action) => {
                // A button beside the photo that's about the photo gives it the keys back from Browse (task #260). The
                // rest are Browse's while it has the keys, as their keys and the menu's are: the trash button deleted
                // the photo on screen while a folder was selected.
                self.core.browse_gives_way_to(action);
                self.core.handle(contract::CoreEvent::MenuAction(action));
                // Entering the (windowed-only) toolbar's Full Screen button hides the toolbar
                // itself, so teach the exit key — the strip can't offer a "come back" button.
                // Only on this click path, never the hotkey/menu (the user already knows those).
                // Mirrors the macOS toolbar's one-shot hint; the key is read live from the keymap
                // so a remap tracks, and it's skipped if Fullscreen has been unbound entirely.
                if action == Action::Fullscreen && !self.core.windowed {
                    let key = self
                        .core
                        .keymap
                        .bindings_for(Action::Fullscreen)
                        .first()
                        .map(|c| c.shortcut_label());
                    if let Some(key) = key {
                        // Queue it, don't show it now: the borderless-fullscreen switch happens on
                        // a later effect drain, so an immediate toast flickers over the windowed
                        // frame first. Fire it after a short delay, once fullscreen has settled.
                        self.pending_toast = Some((
                            Instant::now() + FULLSCREEN_HINT_DELAY,
                            format!("Press {key} to exit Quick Full Screen"),
                        ));
                    }
                }
            }
            // A toolbar nav/random press: begin pointer hold-to-blaze (an initial advance now, the
            // self-paced blaze while held). A quick click is begin→release = one advance.
            A::ToolbarNavPress(action) => {
                self.core.browse_gives_way_to(action);
                self.core.begin_pointer_nav(action);
            }
            A::ToolbarNavRelease => self.core.end_pointer_nav(),
        }
        self.overlay_dirty = true;
    }

    /// Shell side of [`CoreEffect::SetWindowMode`]: apply the borderless-fullscreen ⇄ windowed
    /// window ops, run from the drain. Reads the already-flipped `self.core.windowed` (the effect's
    /// `WindowMode` payload is the same signal). The core `Fullscreen` arm flipped the mode; this
    /// does the platform side — snapshot + persist the windowed geometry (an explicit user action,
    /// never the view path — privacy #2), then set_fullscreen/decorations, macOS chrome + menu
    /// attach *before* the windowed sizing, then the windowed geometry restore. NOTE: F11 /
    /// Alt+Enter has a brief flip-model resize artifact (the photo stretches for a frame as the
    /// compositor scales the old buffer); the DWM-cloak fix regressed the taskbar so it's accepted
    /// (tasks.json #21).
    /// Core + shell response to a new client size: update the core (viewport / fit /
    /// swapchain reconfigure / debounced crisp re-decode), re-assert the macOS EDR surface
    /// when the fit changed, redraw, and remember the windowed geometry. Shared by the
    /// `Resized` event and the *synchronous*-resize path in `apply_window_mode`: winit
    /// returns `Some(new_size)` and emits **no** `Resized` event when the OS satisfies a
    /// `request_inner_size` immediately, so a fullscreen→windowed restore would otherwise
    /// never tell the core its new size — leaving the empty-state Open panel centered for
    /// the old surface until a manual resize or hover re-centered it.
    fn handle_resized(&mut self, width: u32, height: u32) {
        // The egui overlay's offscreen target must track the surface, and this is the one
        // funnel every resize path goes through — so resize it here rather than at each call
        // site. Three of the four callers (`heal_surface_if_dropped` and `apply_window_mode`'s
        // synchronously-applied `request_inner_size`es) emit no `WindowEvent::Resized`, so
        // they used to leave the overlay at its old size; `blaze-render` composites it with a
        // fullscreen triangle that maps the texture 1:1 to the viewport, so any mismatch
        // visibly stretches the panels and the toolbar. Idempotent: `EguiOverlay::resize`
        // no-ops when the size is unchanged.
        self.resize_overlay(width, height);
        // Compute the fit-change *before* `handle` updates the core's fit, so the shell can
        // gate its GPU/window bits (the macOS EDR re-assert + the redraw) on the same
        // signal without recomputing it inside the core.
        let new_fit = FitBox {
            max_width: width.max(1),
            max_height: height.max(1),
        };
        let fit_changed = Some(new_fit) != self.core.fit;
        // Core: viewport + fit + swapchain reconfigure + the debounced crisp re-decode.
        self.core.handle(contract::CoreEvent::Resized {
            width,
            height,
            scale: self.core.viewport.scale_factor,
        });
        // A text is wrapped for its new room before the window shows that.
        self.update_text_page(Instant::now());
        // Re-reserve the top chrome strip (Linux menu bar + toolbar, task #61; 0 in fullscreen)
        // for the new size/DPI/mode before the redraw below picks up the new geometry — keeps the
        // photo below the in-client chrome.
        let insets = self.content_insets_px();
        if insets != self.core.host_insets() {
            // Browse's width goes with the window's: the photo is fitted again to the room it leaves (task #260), which
            // the resize above measured with the old insets.
            self.core.set_content_insets(insets);
            self.core.push_view();
            self.core.draw();
        } else if fit_changed {
            self.core.draw();
        }
        // Remember the new windowed size so it can be restored later (#1).
        self.track_windowed_geometry();
    }

    /// When a running touchpad gesture needs its next step (task #158): one frame from `now`,
    /// or `None` when idle (and always off Windows).
    fn touchpad_wake(&self, now: Instant) -> Option<Instant> {
        #[cfg(windows)]
        {
            self.touchpad
                .as_ref()
                .and_then(|t| t.wake(now, self.core.frame_interval))
        }
        #[cfg(not(windows))]
        {
            let _ = now;
            None
        }
    }

    /// Break a frozen-display loop. When a frame is persistently dropped because the surface is
    /// `Lost`/`Outdated` AND the swapchain's configured size has drifted from the live window (a
    /// fullscreen / DPI / monitor transition whose `Resized` never fully reached the renderer),
    /// the reconfigure inside `render` keeps re-using that stale size, so every frame is dropped
    /// and the display freezes on the last presented frame until a manual resize. The renderer
    /// holds no window handle, so it can't self-correct — re-assert the window's TRUE current size
    /// here. Gated on an actual size mismatch, so a drop for any other reason never churns a
    /// resize (that case is only logged, for follow-up). Owner-reported as "door card / photo
    /// stuck, won't refresh when advancing" — the frozen contents were a red herring; the freeze
    /// is this surface loop (confirmed via PB_DOOR_DIAG: core state correct, every frame dropped).
    fn heal_surface_if_dropped(&mut self) {
        if !self.core.redraw_pending {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let sz = window.inner_size();
        if sz.width == 0 || sz.height == 0 {
            return; // minimized — not a real size to react to
        }
        let cfg = self.core.renderer.as_ref().map(|r| r.surface_size());
        if cfg == Some((sz.width, sz.height)) {
            // Size is correct — a dropped frame here is a transient surface loss that recovers on
            // its own, not the stale-swapchain freeze. Don't churn a same-size reconfigure.
            if door_diag() {
                eprintln!(
                    "[door-diag] frame dropped, surface size OK ({}x{}) — not a size drift",
                    sz.width, sz.height
                );
            }
            return;
        }
        if door_diag() {
            eprintln!(
                "[door-diag] surface heal: window {}x{} != config {:?} — re-asserting size",
                sz.width, sz.height, cfg
            );
        }
        // The full resize path: viewport + fit + swapchain reconfigure + refit.
        self.handle_resized(sz.width, sz.height);
        // Belt: `handle_resized` skips the renderer when the core's fit already matched (a
        // renderer-config-only drift), so force the swapchain to the true size directly if it's
        // still stale, then request a fresh frame — the corrected surface should now present.
        if let Some(r) = self.core.renderer.as_mut() {
            if r.surface_size() != (sz.width, sz.height) {
                r.resize(sz.width, sz.height);
            }
        }
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    fn apply_window_mode(&mut self) {
        // Clone the window handle (an Arc) so it can be driven while `self` is still borrowed
        // mutably below (the menu attach needs `&mut self`).
        let Some(window) = self.window.clone() else {
            return;
        };
        // Leaving windowed mode: snapshot where the window is now (a live window read — shell)
        // *before* we resize away from it, so toggling back (and the next launch) restore this
        // spot rather than the OS default corner (#1). Then persist the new mode + remembered
        // geometry together (one atomic write) — an explicit user action, never the view path.
        if !self.core.windowed {
            self.capture_windowed_geometry();
        }
        self.core.geometry_save_at = None;
        self.core.settings.save();
        if self.core.windowed {
            window.set_fullscreen(None);
            window.set_decorations(true);
        } else {
            // Borderless "windowed fullscreen": size a decoration-less window
            // to the monitor ourselves instead of the OS fullscreen API, which
            // makes Windows apply fullscreen-optimizations that drop DWM
            // composition on focus changes / transitions and flash the legacy
            // basic-theme caption. A plain borderless window stays composited.
            // (The monitor sizing itself happens below, *after* the menu is hidden.)
            //
            // Linux (X11/Wayland) is the exception: a manually-sized borderless
            // window can't paint over the compositor's reserved panel zones (the
            // GNOME top bar / taskbar), so it never truly covers the screen. Use
            // the real fullscreen API there — the DWM concern above is Windows-only.
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                window.set_decorations(false);
                window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
            }
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            {
                window.set_fullscreen(None);
                window.set_decorations(false);
            }
        }
        // Show the menu in windowed mode, hide it in fullscreen (the chrome-free speed
        // mode). This MUST run *before* the sizing below in BOTH modes: adding/removing
        // the native menu bar changes the client area without moving the outer window, so
        // a borderless-fullscreen window sized while the menu is still attached ends up one
        // menu-bar taller than the monitor — its bottom overhangs off-screen and crops the
        // photo (task #57). Hiding the menu first makes the fullscreen outer == the monitor;
        // it also lets the windowed restore account for the menu height (avoids a per-toggle
        // height drift). Adding/removing the bar resizes the client area → a `Resized` event
        // → the debounced re-decode path.
        self.apply_menu_for_mode();

        if self.core.windowed {
            // Restore the saved windowed geometry when enough of it still lands on a
            // connected monitor; otherwise fall back to the default size at the
            // OS-chosen spot (so a stale off-screen position can't strand the window).
            let rects = collect_monitor_rects(window.available_monitors());
            // A synchronously-applied resize returns `Some(new)` and fires no `Resized`
            // event, so drive the core directly (see `handle_resized`) — otherwise the
            // fullscreen→windowed restore leaves the empty-state Open panel centered for
            // the old (fullscreen) surface until a manual resize or hover.
            match self.core.windowed_restore(&rects) {
                Some(g) => {
                    let applied = window.request_inner_size(PhysicalSize::new(g.w, g.h));
                    window.set_outer_position(PhysicalPosition::new(g.x, g.y));
                    if let Some(new) = applied {
                        self.handle_resized(new.width, new.height);
                    }
                }
                None => {
                    if let Some(new) = window.request_inner_size(PhysicalSize::new(1280, 800)) {
                        self.handle_resized(new.width, new.height);
                    }
                }
            }
            // Only after a change of the displays. Otherwise somebody has put it there, half off the screen or not.
            #[cfg(windows)]
            if self.looks.end() {
                self.bring_onto_screen(&window);
            }
        } else if let Some(mon) = window.current_monitor() {
            // Linux drove real fullscreen above; the compositor owns the surface size and
            // emits an async `Resized` the normal path handles — never hand-size it here (a
            // manual `request_inner_size` while fullscreen fights the compositor).
            #[cfg(all(unix, not(target_os = "macos")))]
            let _ = mon;
            // Size the borderless window to exactly the monitor — done here, *after* the
            // menu is hidden, so the outer bounds match the monitor instead of hanging one
            // menu-bar-height below it (task #57). If winit applied the resize synchronously
            // it returns the new size and emits no `Resized` event — feed it to the core
            // ourselves (see `handle_resized`), else overlays stay placed for the old surface.
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            {
                window.set_outer_position(mon.position());
                if let Some(new) = window.request_inner_size(mon.size()) {
                    self.handle_resized(new.width, new.height);
                }
            }
        }
    }

    /// Snapshot the live window's outer (decorated) top-left + inner (client) size
    /// into `settings.window`, so the windowed spot can be restored later (#1). A
    /// failed `outer_position` query (rare) or a zero size leaves the old value.
    fn capture_windowed_geometry(&mut self) {
        let Some(a) = self.window.as_ref() else {
            return;
        };
        let Ok(pos) = a.outer_position() else {
            return;
        };
        let size = a.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.core.settings.window = Some(settings::WindowGeometry {
            x: pos.x,
            y: pos.y,
            w: size.width,
            h: size.height,
        });
    }

    /// While windowed, refresh the remembered geometry from the live window and arm
    /// the debounced save (#1). Called on every Moved/Resized; the disk write itself
    /// waits until the user stops (`about_to_wait`), so a drag isn't a write storm.
    /// No-op in fullscreen — that geometry is the monitor, not a user-chosen spot.
    fn track_windowed_geometry(&mut self) {
        if !self.core.windowed {
            return;
        }
        let before = self.core.settings.window;
        self.capture_windowed_geometry();
        if self.core.settings.window != before {
            self.core.geometry_save_at = Some(Instant::now() + Duration::from_millis(500));
        }
    }

    /// A display came, went or has another size or scale: full screen fills it again ([`screens`]).
    #[cfg(windows)]
    fn fill_changed_screen(&mut self, now: Instant) {
        if screens::have_changed() && !self.core.windowed {
            self.looks.begin(now);
        }
        if !self.looks.is_due(now) || self.core.windowed || self.minimized {
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        let (Some(screen), Ok(at)) = (window.current_monitor(), window.outer_position()) else {
            return;
        };
        if (at, window.outer_size()) == (screen.position(), screen.size()) {
            return;
        }
        window.set_outer_position(screen.position());
        if let Some(new) = window.request_inner_size(screen.size()) {
            self.handle_resized(new.width, new.height);
        }
    }

    /// Back in a window, and the display that it was on has become smaller or is gone.
    #[cfg(windows)]
    fn bring_onto_screen(&mut self, window: &Window) {
        let (Some(handle), Ok(at)) = (hwnd_of(window), window.outer_position()) else {
            return;
        };
        let (outer, inner) = (window.outer_size(), window.inner_size());
        let Some(free) = screens::free_beside_taskbar(handle) else {
            return;
        };
        // What Windows counts beside what's seen, on the left as on the right.
        let frame = outer.width.saturating_sub(inner.width) / 2;
        let now = (at.x, at.y, outer.width, outer.height);
        let Some((x, y, w, h)) = screens::into_free(now, free, frame) else {
            return;
        };
        let size = PhysicalSize::new(
            inner.width.saturating_sub(outer.width - w).max(1),
            inner.height.saturating_sub(outer.height - h).max(1),
        );
        window.set_outer_position(PhysicalPosition::new(x, y));
        if size != inner {
            if let Some(new) = window.request_inner_size(size) {
                self.handle_resized(new.width, new.height);
            }
        }
    }

    /// Build the native menu bar once (cross-platform; muda owns the OS handle).
    // Called only from the Windows/macOS window-setup paths; unreached on Linux (no native menu).
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn ensure_menu(&mut self) {
        if self.menu.is_none() {
            let built = menu::build_menu(&self.core.keymap);
            self.menu = Some(built.menu);
            self.save_rotation_item = Some(built.save_rotation);
            self.export_item = Some(built.export);
            self.reveal_last_export_item = Some(built.reveal_last_export);
            self.reveal_item = Some(built.reveal);
            self.page_jump_item = Some(built.go_to_page);
            self.cancel_scan_item = Some(built.cancel_scan);
            self.undo_item = Some(built.undo);
            self.selection_items = Some(built.selection);
            self.context_hint_items = Some(built.context_hints);
            self.key_hints = Some((built.key_hints, self.core.keymap.clone()));
            self.compare_pin_item = Some(built.compare_pin);
            self.compare_toggle_item = Some(built.compare_toggle);
            self.subtitle_tracks_menu = Some(built.subtitle_tracks);
            self.quick_sort_menu = Some(built.quick_sort);
            self.audio_tracks_menu = Some(built.audio_tracks);
            self.text_menu = Some(built.text);
            self.text_menu_shows = None;
            self.speed_menu = Some(built.speeds);
            self.speed_menu_shows = None;
            self.titles_menu = Some(built.titles);
            self.title_menu_state = None;
            self.chapters_menu = Some(built.chapters);
            self.chapter_menu = ChapterMenu::default();
            self.view_checks = Some(built.checks);
        }
    }

    /// Rebuild the Playback ▸ Subtitle Track flyout's rows for the file on screen (task #99).
    ///
    /// **The one menu item whose *contents* are runtime state**, because the track list is a
    /// property of the file rather than of the app. macOS gets this for free — its
    /// `NSMenuDelegate.menuNeedsUpdate` fires as the menu opens, so the list is built from
    /// whatever is on screen at that instant and there is nothing to invalidate. muda has no
    /// such hook (the tree is built once; `apply_menu_to_native` only mirrors checkmarks onto
    /// it), so this runs on the tick instead and guards itself with a cheap signature — a
    /// tuple compare, no allocation — because the alternative is formatting a `Vec<String>`
    /// of track labels every frame behind a playing video.
    // Windows/macOS only: there is no native menu on Linux (its egui bar has no submenus,
    // so `Shift+C` stays the route there).
    /// Refill File ▸ Quick Sort when the slots or their chords change (task #136).
    ///
    /// Same shape and same reason as [`Self::refresh_subtitle_track_menu`]: muda builds the
    /// tree once and has no `menuNeedsUpdate`, so a flyout left alone would keep showing the
    /// folders that were configured when the window opened.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn refresh_quick_sort_menu(&mut self) {
        let Some(sub) = self.quick_sort_menu.clone() else {
            return;
        };
        let sig = QuickSortMenuSig {
            slots: self.core.settings.quick_sort.clone(),
            chords: (0..blaze_app_core::quick_sort::SLOT_COUNT)
                .map(|i| self.core.keymap.slot(Action::QuickSort(i as u8), 0))
                .collect(),
        };
        if self.quick_sort_menu_sig.as_ref() == Some(&sig) {
            return;
        }
        menu::fill_quick_sort(&sub, &sig.slots, &self.core.keymap);
        if let Some(items) = &self.selection_items {
            let files = self.core.can_act_on_selected();
            menu::fill_sort_selected(&items.sort, &sig.slots, files);
        }
        self.quick_sort_menu_sig = Some(sig);
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn refresh_subtitle_track_menu(&mut self) {
        if self.subtitle_tracks_menu.is_none() {
            return;
        }
        let sig = SubtitleMenuSig {
            item: self.core.displayed_item,
            video_showing: self.core.video_showing(),
            tracks_known: self.core.subtitle_tracks_known(),
            active: self.core.subtitles.active_track(),
            on: self.core.subtitles_on(),
        };
        if self.subtitle_menu_sig == Some(sig) {
            return;
        }
        self.subtitle_menu_sig = Some(sig);

        // Only *now* — past the guard — is it worth asking the core for real rows.
        let rows = menu::subtitle_track_rows(
            &self.core.subtitle_picker_rows(),
            sig.video_showing,
            sig.tracks_known,
        );
        // `PB_SUBTITLE_TRACE=1` — what the flyout would show, without opening it. A native
        // menu's contents are otherwise invisible to everything except a human with a mouse,
        // which makes "is the list right?" the one question about this feature that no test
        // can answer.
        self.core
            .subtitles
            .trace(|| format!("menu: subtitle track flyout = {rows:?}"));
        let Some(flyout) = self.subtitle_tracks_menu.as_ref() else {
            return;
        };
        // muda has no `remove_all`, and `remove_at` shifts the rest down — so drain from 0.
        while flyout.remove_at(0).is_some() {}
        for row in rows {
            let appended = match row {
                menu::TrackRow::Separator => flyout.append(&muda::PredefinedMenuItem::separator()),
                // A note is an item that says why there is nothing to pick. Disabled: it is an
                // explanation, not an offer.
                menu::TrackRow::Note(text) => {
                    flyout.append(&muda::MenuItem::with_id(text, text, false, None))
                }
                menu::TrackRow::Track { row, label, active } => {
                    let id = format!("{}{row}", menu::ids::SUBTITLE_TRACK_PREFIX);
                    flyout.append(&muda::CheckMenuItem::with_id(id, label, true, active, None))
                }
            };
            if let Err(e) = appended {
                eprintln!("menu: failed to append a subtitle track row: {e}");
            }
        }
    }

    fn refresh_title_menu(&mut self) {
        let Some(menu) = &self.titles_menu else {
            return;
        };
        let deck = self.core.disc_menu_id();
        let current = self.core.current_disc_title();
        if self.title_menu_state == Some((deck, current)) {
            return;
        }
        self.title_menu_state = Some((deck, current));
        while menu.remove_at(0).is_some() {}
        menu.set_enabled(deck != 0);
        if deck == 0 {
            return;
        }
        let mut extras = None;
        let split = self.core.disc_extras_start();
        for i in 0..self.core.disc_title_count() {
            if i == split {
                let sub = muda::Submenu::new("Extras", true);
                let _ = menu.append(&muda::PredefinedMenuItem::separator());
                let _ = menu.append(&sub);
                extras = Some(sub);
            }
            let label = self.core.disc_title_label(i);
            let item = muda::CheckMenuItem::with_id(
                format!("title:{deck}:{i}"),
                label,
                true,
                current == Some(i),
                None,
            );
            let _ = extras.as_ref().unwrap_or(menu).append(&item);
        }
    }

    /// Like the track pickers, build native rows only when their contents change.
    fn refresh_chapter_menu(&mut self) {
        let Some(menu) = &self.chapters_menu else {
            return;
        };
        let marks = self.core.video_chapters();
        let sig = ChapterMenuSig {
            session: self.core.chapter_menu_id(),
            loading: marks.is_empty() && self.core.chapters_loading(),
            count: marks.len(),
            current: self.core.current_chapter(),
            previous: self.core.chapter_destination(false).is_some(),
            next: self.core.chapter_destination(true).is_some(),
        };
        let state = &mut self.chapter_menu;
        if state.sig == Some(sig) {
            return;
        }
        if let Some(old) = state.sig.replace(sig) {
            if old.session == sig.session && old.count == sig.count && old.loading == sig.loading {
                for (step, enabled) in state.steps.iter().zip([sig.previous, sig.next]) {
                    step.set_enabled(enabled);
                }
                if old.current != sig.current {
                    for index in [old.current, sig.current].into_iter().flatten() {
                        if let Some(entry) = state.rows.get(index) {
                            entry.set_checked(sig.current == Some(index));
                        }
                    }
                }
                return;
            }
        }
        state.steps.clear();
        state.rows.clear();
        while menu.remove_at(0).is_some() {}
        if marks.is_empty() {
            let note = if sig.loading {
                "Reading Chapters…"
            } else if sig.session == 0 {
                "No Video"
            } else {
                "No Chapters"
            };
            let _ = menu.append(&muda::MenuItem::with_id("no_chapters", note, false, None));
            return;
        }
        for (action, enabled) in [
            (Action::ChapterPrev, sig.previous),
            (Action::ChapterNext, sig.next),
        ] {
            let step = muda::MenuItem::with_id(
                action.id(),
                menu::labeled(&self.core.keymap, action.label(), action),
                enabled,
                None,
            );
            let _ = menu.append(&step);
            state.steps.push(step);
        }
        let _ = menu.append(&muda::PredefinedMenuItem::separator());
        for i in 0..marks.len() {
            let id = format!("chapter:{}:{i}", sig.session);
            let label = self.core.chapter_menu_label(i).replace('&', "&&");
            let entry = muda::CheckMenuItem::with_id(id, label, true, sig.current == Some(i), None);
            let _ = menu.append(&entry);
            state.rows.push(entry);
        }
    }

    fn choose_speed(&mut self, row: usize) {
        if let Some(speed) = blaze_app_core::playback_speed::SPEEDS.get(row) {
            self.core.set_playback_speed(*speed);
        }
    }

    /// Show the speed of what's playing in Playback > Speed.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn refresh_speed_menu(&mut self) {
        let plays = self.core.video_controls_session_id() != 0 || self.core.audio_bar().is_some();
        let shows = plays.then(|| self.core.playback_speed());
        let Some(menu) = &self.speed_menu else {
            return;
        };
        if self.speed_menu_shows != Some(shows) {
            self.speed_menu_shows = Some(shows);
            menu.show(shows);
        }
    }

    /// Rebuild the Playback ▸ Audio Track flyout's rows (task #99) — the audio twin of
    /// [`Self::refresh_subtitle_track_menu`], same signature guard, same "state lives in
    /// the contents, never the holder's enabled flag" rule.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn refresh_audio_track_menu(&mut self) {
        if self.audio_tracks_menu.is_none() {
            return;
        }
        let sig = AudioMenuSig {
            item: self.core.displayed_item,
            video_item: self.core.displayed_is_video(),
            tracks_known: self.core.audio_tracks_known(),
            active: self
                .core
                .audio_menu_choice()
                .map(|id| (id.catalog_generation, id.local_id)),
        };
        if self.audio_menu_sig == Some(sig) {
            return;
        }
        self.audio_menu_sig = Some(sig);

        let rows = menu::audio_track_rows(
            &self.core.audio_menu_rows(),
            sig.video_item,
            sig.tracks_known,
        );
        // Same `PB_SUBTITLE_TRACE=1` window the subtitle flyout gets — a native menu's
        // contents are otherwise invisible to everything but a human with a mouse.
        self.core
            .subtitles
            .trace(|| format!("menu: audio track flyout = {rows:?}"));
        let Some(flyout) = self.audio_tracks_menu.as_ref() else {
            return;
        };
        while flyout.remove_at(0).is_some() {}
        for row in rows {
            let appended = match row {
                menu::TrackRow::Separator => flyout.append(&muda::PredefinedMenuItem::separator()),
                menu::TrackRow::Note(text) => {
                    flyout.append(&muda::MenuItem::with_id(text, text, false, None))
                }
                menu::TrackRow::Track { row, label, active } => {
                    let id = format!("{}{row}", menu::ids::AUDIO_TRACK_PREFIX);
                    flyout.append(&muda::CheckMenuItem::with_id(id, label, true, active, None))
                }
            };
            if let Err(e) = appended {
                eprintln!("menu: failed to append an audio track row: {e}");
            }
        }
    }

    /// Switch the playing video's audio to picker row `row` (task #99) — the winit half
    /// of `CoreEffect::SelectAudioTrack`, also called directly by the flyout. The row is
    /// translated to the engine's own currency (Windows: an MF reader stream index, via
    /// MF's catalog or the FFmpeg→MF bridge; Linux: an FFmpeg stream index). A row the
    /// engine can't reach is refused immediately — the core toasts the failure and the
    /// tick stays on what is actually playing, never the request.
    fn select_audio_track(&mut self, row: usize) {
        if self.core.choose_poster_audio(row) {
            return;
        }
        // The row's two possible currencies (task #99): the engine serves whichever
        // its decoders can, FFmpeg first (Windows falls back to MF; Linux is FFmpeg
        // end-to-end and ignores `mf`).
        let ff = self.core.audio_row_ff_stream(row);
        let mf = self.core.audio_row_mf_stream(row);
        let at = self.core.video_clip_position().unwrap_or_default();
        let seq = match &self.video_audio {
            Some(audio) if ff >= 0 || mf >= 0 => audio.set_track(ff, mf, at),
            // The poster case was handled above. The engine can still be
            // opening or the current disc part may be silent.
            None => {
                self.core.show_toast_icon(
                    "Audio track unavailable",
                    blaze_app_core::ToastIcon::AudioTrackFailed,
                );
                return;
            }
            // No locator in any currency: a switch that cannot happen must not
            // pretend to be in flight.
            _ => {
                self.core.audio_track_switched(row, false);
                return;
            }
        };
        self.pending_audio_switch = Some((seq, row));
    }

    /// Derive the current [`contract::MenuState`] from live app state and, **only when it
    /// changed** since the last one applied (`self.menu_state`), emit a single
    /// [`CoreEffect::SetMenuState`] — the shell mirrors it onto the native menu in the drain
    /// (`apply_menu_to_native`). This is the core side of the menu seam (NS0, ADR-021): the
    /// core decides *what* the menu should read; it never touches a muda handle. The change
    /// gate keeps this off the per-tick path (nothing is pushed when nothing moved), so it's
    /// safe to call every tick from `about_to_wait`; a no-op until the menu exists.
    fn apply_menu_state(&mut self) {
        // Linux: the windowed menu is the egui overlay bar (no muda handles / `view_checks`).
        // The bar reads the live state directly in `render_overlay_frame`; here we only cache it
        // + re-render the bar when it changes (there's nothing native to mirror onto).
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let next = self.current_menu_state();
            if self.menu_state.as_ref() != Some(&next) {
                self.menu_state = Some(next);
                self.overlay_dirty = true;
            }
        }
        // Win/mac: mirror the change onto the native (muda) menu via a single `SetMenuState`
        // effect the drain applies (`apply_menu_to_native`) — only when it actually moved, so
        // this stays off the per-tick path.
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            // No menu yet (not built): nothing to mirror, and don't cache — so the first apply
            // once the items exist re-asserts every one of them from scratch. All menu handles
            // are built together in `ensure_menu`, so `view_checks` gates them all.
            if self.view_checks.is_none() {
                return;
            }
            // A key changed in Settings: re-label, and re-assert the state below so the items
            // that refresh their own labels (Select, Next, Play/Pause) take the new keys too.
            if let Some((hints, labelled)) = self.key_hints.as_mut() {
                if *labelled != self.core.keymap {
                    hints.refresh(&self.core.keymap);
                    *labelled = self.core.keymap.clone();
                    self.menu_state = None;
                    self.all_label_shown = None;
                    // The native toolbar's tooltips and Narrator's names say the keys too (Armin).
                    #[cfg(windows)]
                    if let Some(bar) = self.native_toolbar.as_mut() {
                        bar.forget();
                    }
                }
            }
            let next = self.current_menu_state();
            if self.menu_state.as_ref() == Some(&next) {
                return;
            }
            self.menu_state = Some(next.clone());
            self.core
                .effects
                .push(contract::CoreEffect::SetMenuState(next));
        }
    }

    /// Compute the [`contract::MenuState`] for the current live view/edit state — the pure
    /// mapping shared by [`apply_menu_state`](Self::apply_menu_state) (native menu sync on
    /// Win/mac) and the Linux egui menu bar (`render_overlay_frame`), so both read one truth.
    fn current_menu_state(&self) -> contract::MenuState {
        // Native (Spaces) fullscreen is a macOS-only concept; Windows/Linux have no such
        // item, so it's always `false`.
        let native_fullscreen = false;

        let mut state = AppCore::menu_state_from(
            self.core.view.mode,
            self.core.info_line,
            self.core.panels,
            self.core.folder_tree_open,
            self.core.recursive,
            !self.core.windowed, // `windowed` is the inverse of the fullscreen checkbox
            self.core.slideshow.on,
            self.core.effective_mute(),
            self.core.settings.subtitles,
            self.core.can_save_rotation(),
            self.core.can_reveal(),
            self.core.can_modify_file(),
            self.core.dir_scan.is_some(),
            // `None` = nothing to undo (disabled "Undo"); `Some(label)` = enabled w/ label.
            self.core.undo_stack.last().map(UndoAction::menu_label),
            native_fullscreen,
            self.core.displayed_item,
            self.core.compare_pin,
        );
        state.trashed = self.core.delete_trashed_words();
        // File ▸ Export… (task #89): set here, like `space_toggles_video`.
        state.export_enabled = self.core.export_menu_enabled();
        state.hide_panels_enabled |= self.core.bar_stays();
        // Browse is a panel too, which Tab hides with the rest (task #260).
        // Visible, not on screen: hidden by Tab, the menu shows it again.
        state.hide_panels_enabled |= browse_pane::kind().is_some() && self.core.browse_visible();
        state.reveal_last_export_enabled = self.core.export.last_export.is_some();
        // The docked toolbar (#61) is a shell-honored setting, not derived view state, so it's
        // set here (the choke point defaults it off). It rides `MenuState` so the View ▸ Show
        // Toolbar checkmark tracks it through the same per-tick diff as every other check.
        state.show_toolbar = self.core.settings.show_toolbar;
        // Show Archives (task #104) is a setting too, so the View ▸ Show Archives checkmark
        // tracks it through the same per-tick MenuState diff.
        state.show_archives = self.core.settings.show_archives;
        state.show_audio = self.core.settings.show_audio;
        (state.viewed, state.code_by_folder) = self.core.viewed_kinds();
        state.play_folder = self.core.settings.play_folder;
        state.go_to_page_enabled = self.core.pdf_page_count() > 1;
        // A live video owns Space (task #94), so the menu's Next / Play/Pause hints swap
        // (task #142). Riding `MenuState` puts the flip through the same per-tick diff.
        state.space_toggles_video = self.core.space_toggles_video();
        // View ▸ Export Mode, and what `[` / `]` mean in it (task #89).
        (state.export_mode, state.step_keys) = self.core.export_menu();
        state.selection = self.core.selection_state();
        state
    }

    /// The shell side of [`CoreEffect::SetMenuState`]: mirror a [`contract::MenuState`] onto
    /// the live native (muda) menu handles. Applies every mirrored item unconditionally —
    /// the muda setters are idempotent and the core only emits the effect when the state
    /// actually changed (via `apply_menu_state`), so there's no per-tick cost and no need to
    /// re-diff here. A no-op for any item group whose handles aren't built yet (they're all
    /// created together in `ensure_menu`). This is the only place a menu handle is touched —
    /// the seam an AppKit shell re-implements.
    fn apply_menu_to_native(&self, state: &contract::MenuState) {
        // View-menu checkmarks (scale group / recursive / fullscreen / slideshow / info).
        if let Some(c) = self.view_checks.as_ref() {
            c.fit.set_checked(state.scale == contract::ScaleMode::Fit);
            c.fill.set_checked(state.scale == contract::ScaleMode::Fill);
            c.original
                .set_checked(state.scale == contract::ScaleMode::Original);
            c.recursive.set_checked(state.recursive);
            c.fullscreen.set_checked(state.fullscreen);
            c.slideshow.set_checked(state.slideshow);
            c.toolbar.set_checked(state.show_toolbar);
            for (kind, item) in &c.shown {
                let (words, on) = menu::kind_state(*kind, state);
                item.set_checked(on);
                // Only these words ever change.
                if *kind == blaze_app_core::media::Media::Code {
                    item.set_text(menu::mnemonic_safe(&words));
                }
            }
            if let Some(p) = &c.play_folder {
                p.set_checked(state.play_folder);
            }
            c.mute_live_audio.set_checked(state.mute_live_audio);
            c.subtitles.set_checked(state.subtitles);
            c.info.set_checked(state.info_basic);
            c.full_exif.set_checked(state.info_full);
            c.toggle_panels.set_checked(state.panels_hidden);
            c.toggle_panels.set_enabled(state.hide_panels_enabled);
            c.export_mode.set_checked(state.export_mode);
            // `[` / `]` step the quality in Export mode (task #89): the items say so.
            let (down, up) = state.step_keys.labels();
            c.step_down.set_text(format!("{down}\t["));
            c.step_up.set_text(format!("{up}\t]"));
            c.step_down.set_enabled(state.step_keys.enabled());
            c.step_up.set_enabled(state.step_keys.enabled());
        }
        // File ▸ Save Rotation enabled state.
        if let Some(it) = self.save_rotation_item.as_ref() {
            it.set_enabled(state.save_rotation_enabled);
        }
        // File ▸ Export as PNG… enabled state (task #89).
        if let Some(it) = self.export_item.as_ref() {
            it.set_enabled(state.export_enabled);
        }
        if let Some(it) = self.reveal_last_export_item.as_ref() {
            it.set_enabled(state.reveal_last_export_enabled);
        }
        // File ▸ Show in Finder/Explorer enabled state.
        if let Some(it) = self.reveal_item.as_ref() {
            it.set_enabled(state.reveal_enabled);
        }
        if let Some(it) = self.page_jump_item.as_ref() {
            it.set_enabled(state.go_to_page_enabled);
        }
        // File ▸ Stop Scanning enabled state.
        if let Some(it) = self.cancel_scan_item.as_ref() {
            it.set_enabled(state.cancel_scan_enabled);
        }
        // Image ▸ compare pair (task #43): the pin item enables with a photo shown and
        // checks while the displayed photo IS the pin; the flip enables once a pin exists.
        if let Some(it) = self.compare_pin_item.as_ref() {
            it.set_enabled(state.compare_pin_enabled);
            it.set_checked(state.compare_pinned_here);
        }
        if let Some(it) = self.compare_toggle_item.as_ref() {
            it.set_enabled(state.compare_toggle_enabled);
        }
        if let Some(items) = &self.selection_items {
            items.refresh(&self.core.keymap, state);
        }
        self.refresh_rename_menu();
        // Edit ▸ Undo title + enabled state (Windows appends the `\tCtrl+Z` hint).
        if let Some(it) = self.undo_item.as_ref() {
            let base = state.undo.as_deref().unwrap_or("Undo");
            it.set_text(format!("{base}\tCtrl+Z"));
            it.set_enabled(state.undo.is_some());
        }
        // Image ▸ Next / Playback ▸ Play/Pause hints for the current context (task #142).
        if let Some(h) = self.context_hint_items.as_ref() {
            h.refresh(&self.core.keymap, state.space_toggles_video);
        }
    }

    /// The shell side of [`contract::CoreEffect::ShowContextMenu`] (task #41): build a fresh
    /// muda popup from the shell-neutral [`contract::ContextMenuState`] and show it at the
    /// cursor. The per-OS `show_context_menu_for_*` call is **synchronous** (TrackPopupMenu on
    /// Windows, `popUpMenuPositioningItem` on macOS) and posts any selection to the shared
    /// [`muda::MenuEvent`] channel *before* it returns — the same channel the menu bar uses —
    /// so the click is picked up by the next `about_to_wait` poll (→ `action_for` →
    /// `dispatch_action`), and the local menu only needs to outlive this call. `None` position
    /// = the current cursor location. The seam an AppKit host re-implements with an `NSMenu`.
    fn show_context_menu_native(&mut self, state: &contract::ContextMenuState) {
        let menu = menu::build_context_menu(
            state,
            &self.core.settings.quick_sort,
            &self.core.keymap,
            self.text_menu_state().as_ref(),
            self.core.text_has_selection(),
        );
        let Some(window) = self.window.as_ref() else {
            return;
        };
        #[cfg(windows)]
        if let Some(hwnd) = hwnd_of(window) {
            use muda::ContextMenu;
            // SAFETY: `hwnd` is this live window's valid handle; `None` = show at the cursor.
            unsafe {
                let _ = menu.show_context_menu_for_hwnd(hwnd, None);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = (menu, window);
    }

    /// A folder row in the Folders panel was right-clicked (task #286): its own native menu,
    /// shown at the cursor like the photo's. A pick comes back through the menu-event channel
    /// to [`Self::folder_menu_picked`].
    fn show_folder_menu(&mut self, folder: PathBuf) {
        let menu = menu::build_folder_menu(&self.core.folder_keys(&folder));
        self.folder_menu_for = Some(folder);
        let Some(window) = self.window.as_ref() else {
            return;
        };
        #[cfg(windows)]
        if let Some(hwnd) = hwnd_of(window) {
            use muda::ContextMenu;
            // SAFETY: `hwnd` is this live window's valid handle; `None` = show at the cursor.
            unsafe {
                let _ = menu.show_context_menu_for_hwnd(hwnd, None);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = (menu, window);
    }

    fn folder_menu_picked(&mut self, pick: menu::FolderPick) {
        let Some(folder) = self.folder_menu_for.clone() else {
            return;
        };
        match pick {
            menu::FolderPick::Reveal => self.core.reveal_folder(&folder),
            menu::FolderPick::CopyPath => self.core.copy_folder_path(&folder),
            menu::FolderPick::Key(slot) => {
                let keys = self.core.folder_keys(&folder);
                let had = keys.iter().any(|k| k.slot == slot && k.on);
                self.core.set_folder_key(&folder, (!had).then_some(slot));
            }
        }
    }

    /// Attach the menu bar in windowed mode, hide it in fullscreen. The menu is a
    /// windowed-only discoverability layer — fullscreen stays chrome-free. OS-drawn,
    /// so it costs nothing on the render hot path. (Windows now; macOS later mirrors
    /// this behind the same muda API.)
    #[cfg(windows)]
    fn apply_menu_for_mode(&mut self) {
        self.ensure_menu();
        let Some(hwnd) = self.window.as_ref().and_then(|w| hwnd_of(w)) else {
            return;
        };
        let Some(menu) = self.menu.as_ref() else {
            return;
        };
        // SAFETY: `hwnd` is the live window's handle for as long as `active` is set.
        unsafe {
            if self.core.windowed {
                if self.menu_attached {
                    let _ = menu.show_for_hwnd(hwnd);
                } else {
                    let _ = menu.init_for_hwnd(hwnd);
                    menu_native::watch(hwnd, menu);
                    self.menu_attached = true;
                }
            } else if self.menu_attached {
                let _ = menu.hide_for_hwnd(hwnd);
            }
        }
    }

    /// Other platforms (Linux/X11/Wayland): no native menu wired yet.
    #[cfg(not(any(windows, target_os = "macos")))]
    fn apply_menu_for_mode(&mut self) {}

    /// React to a runtime OS light↔dark theme change or an Appearance-preference
    /// change: re-flush the popup menu themes and re-assert the bar's theme —
    /// `Auto` when following the OS, pinned `Light`/`Dark` otherwise (#46).
    #[cfg(windows)]
    fn refresh_menu_theme(&self) {
        darkmode::flush_menu_themes();
        if !self.menu_attached || !self.core.windowed {
            return;
        }
        let theme = match self.core.effective_appearance() {
            settings::AppearanceMode::System => muda::MenuTheme::Auto,
            settings::AppearanceMode::Light => muda::MenuTheme::Light,
            settings::AppearanceMode::Dark => muda::MenuTheme::Dark,
        };
        if let Some(a) = self.window.as_ref() {
            if let (Some(menu), Some(hwnd)) = (self.menu.as_ref(), hwnd_of(a)) {
                // SAFETY: the menu is attached to this live window's valid handle.
                unsafe {
                    let _ = menu.set_theme_for_hwnd(hwnd, theme);
                }
            }
        }
    }

    /// Push the Appearance preference onto the **OS-drawn chrome** — the DWM title
    /// bar (winit `set_theme`) and the native menu bar + its popup dropdowns — so a
    /// pinned Light/Dark never renders a themed dialog/HUD under a mismatched bar
    /// (`System` = follow the OS, the pre-#46 behavior). Checked every
    /// `about_to_wait` turn behind a change guard (one enum compare), so it catches
    /// a Settings save from any path.
    fn apply_chrome_theme(&mut self) {
        if self.window.is_none() {
            return;
        }
        let mode = self.core.effective_appearance();
        if self.applied_appearance == Some(mode) {
            return;
        }
        self.applied_appearance = Some(mode);
        let theme = match mode {
            settings::AppearanceMode::System => None,
            settings::AppearanceMode::Light => Some(winit::window::Theme::Light),
            settings::AppearanceMode::Dark => Some(winit::window::Theme::Dark),
        };
        if let Some(w) = self.window.as_ref() {
            w.set_theme(theme);
        }
        #[cfg(windows)]
        {
            // Popup menus are OS-drawn app-wide: force/unforce their scheme too.
            darkmode::set_app_mode(theme.map(|t| t == winit::window::Theme::Dark));
            self.refresh_menu_theme();
        }
    }

    /// Resolve the chrome accent from the chosen source (System / Custom / Brand) and push it to
    /// `blaze_ui` — but only when the inputs changed (source, custom color, or the resolved theme,
    /// since the legibility guard is theme-dependent). Checked every `about_to_wait` turn behind
    /// that guard, so it catches a Settings save from any path and an OS light↔dark flip; on a
    /// real change it re-renders the overlay so open panels repaint in the new accent.
    fn apply_accent(&mut self) {
        let dark = self.core.hud_dark;
        let key = (
            self.core.settings.accent_source,
            self.core.settings.accent_custom,
            dark,
        );
        if self.applied_accent == Some(key) {
            return;
        }
        self.applied_accent = Some(key);
        accent::apply(&self.core.settings, dark);
        // Repaint the retained chrome (open panels) in the new accent. Dialogs rebuild their
        // palette on the next frame; the overlay needs an explicit re-render nudge.
        self.overlay_dirty = true;
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
    }

    /// Run a menu action by mapping it to the central [`Action`] and dispatching it —
    /// the menu and the keyboard share one dispatcher, so they can never drift. The
    /// id→`MenuAction` mapping is the pure, unit-tested `menu::action_for`.
    fn dispatch_menu(&mut self, action: MenuAction) {
        if self.field_hears(action.to_action()) {
            return;
        }
        // Everything but what the shell does itself goes to the core as the menu's, which asks Browse first, as the Mac's
        // menus do: File ▸ Delete deleted the photo on screen while a folder was selected in Browse (Armin, 2026-12-30).
        if !menu::shell_runs(action) {
            self.core
                .handle(contract::CoreEvent::MenuAction(action.to_action()));
            return;
        }
        match action {
            // The context menu's PDF items (task #182): Copy Text copies the selection, and
            // Copy Page as Image always copies pixels, selection or not (Mac parity).
            MenuAction::CopyPdfText => {
                self.core.copy_pdf_text();
            }
            MenuAction::CopyPageImage => self.core.copy_image(),
            MenuAction::SortSelected(slot) => self.core.sort_selected(slot),
            MenuAction::QuickSortSettings => self.open_quick_sort_settings(),
            // Browse's (task #360): a new folder in the one it lists, whose name is typed at once.
            MenuAction::NewFolder => {
                if let Err(why) = self.core.browse_new_folder() {
                    self.core.show_toast(&why);
                }
                self.sync_browse();
            }
            // Into the selected folder, or else the one listed (task #396).
            MenuAction::PutChecked(moving) => {
                let to = self.put_menu_to.borrow().clone();
                _ = self.core.browse_put_checked(to.as_deref(), moving);
                self.sync_browse();
            }
            MenuAction::Browse => {
                self.core.toggle_browse();
                self.sync_browse();
            }
            MenuAction::Text(command) => self.run_text_command(command),
            MenuAction::ShowKind(kind) => {
                let on = self.core.viewed_kinds().0.has(kind);
                self.core.view_kind(kind, !on);
                self.sync_browse();
            }
            // muda flips a check item by itself when it's chosen: Browse as List chosen while it's a list would be
            // left unchecked, so both are set again from what's on screen.
            MenuAction::Selection(a @ (Action::BrowseGrid | Action::BrowseList)) => {
                self.core.dispatch_action(a);
                self.browse_menu_layout = None;
                self.sync_browse();
            }
            MenuAction::BrowseSidebar => {
                let on = self.core.browse_sidebar();
                self.core.browse_set_sidebar(!on);
                self.sync_browse();
            }
            // Browse's (task #361): the checked files it lists become its selection.
            MenuAction::SelectChecked => {
                self.core.browse_pick_checked();
                self.sync_browse();
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            MenuAction::DiscTitles => {
                self.movie_picker = None;
                self.title_chooser = Some(panels_ui::MoviePicker::open(
                    &mut self.core,
                    panels_ui::PickerKind::Titles,
                ));
                self.overlay_dirty = true;
            }
            // `menu::shell_runs` names each one above; nothing else comes here.
            other => self
                .core
                .handle(contract::CoreEvent::MenuAction(other.to_action())),
        }
    }

    /// Run a host command from `drain_effects`.
    fn perform_flow_action(&mut self, action: Action) {
        match action {
            Action::Documentation => {
                if webbrowser::open(blaze_app_core::documentation::INDEX).is_err() {
                    self.core.show_toast("Couldn’t open the browser");
                }
            }
            Action::Quit => self.begin_exit(),
            // Toggle the docked windowed toolbar (#61): flip + persist the setting, then
            // re-reserve/free the photo's top inset and re-render so it appears/disappears
            // immediately (the same atomic swap the live Settings toggle uses).
            Action::ToggleToolbar => {
                self.core.settings.show_toolbar = !self.core.settings.show_toolbar;
                self.core.settings.save();
                self.refresh_chrome_inset();
            }
            _ => {}
        }
    }

    /// Core tail of the picker flow, run by the shell after the modal panel closes with the
    /// picked paths (`None` = cancelled). Sets the Esc/held guard **first** (the
    /// modal ran its own message loop; the Esc/Enter that dismissed it can leak to our window
    /// as a stray key event — drop any keys it left "held", and guard Esc-to-quit briefly so
    /// cancelling the picker never closes Blaze Viewer), then opens the input if one was picked.
    fn finish_picker(&mut self, picked: Option<Vec<PathBuf>>) {
        self.core.held.clear();
        self.core.esc_guard_until = Some(Instant::now() + Duration::from_millis(300));
        if let Some(paths) = picked {
            self.core.now = Instant::now(); // nothing ticked while the dialog was up
            self.core.open_paths(paths, None);
        }
    }

    /// Hold the display on while the shown video plays, and release it once it is paused,
    /// stopped, ended or closed ([`AppCore::wants_display_awake`]). Called once per event
    /// loop turn, on the event loop thread, which owns the request: Windows keeps a
    /// thread's execution state until it changes or the thread exits.
    fn sync_display_awake(&mut self) {
        let want = self.core.wants_display_awake();
        if want == self.display_awake {
            return;
        }
        self.display_awake = want;
        #[cfg(windows)]
        set_display_awake(want);
        #[cfg(target_os = "linux")]
        display_awake::set(want);
    }

    /// Open (or focus, if already open) one of our egui dialog windows. Only one
    /// dialog is shown at a time; requesting a different kind replaces it.
    fn open_dialog(&mut self, kind: dialog::DialogKind) {
        // The rename window again: it's about other files now. It takes their presets and keeps what was typed.
        if kind == dialog::DialogKind::RenameMany {
            if let Some(w) = self.rename_window.as_ref() {
                self.rename_dialog.begin(&self.core);
                w.focus();
                w.request_redraw();
                return;
            }
        }
        if let Some(d) = self.dialog.as_ref() {
            if d.kind() == kind {
                d.focus();
                return;
            }
        }
        // Rename for the file on screen begins with its name.
        let message = match kind {
            dialog::DialogKind::NameFile => self.core.file_to_name().unwrap_or_default(),
            _ => String::new(),
        };
        self.pending_dialog = Some(DialogRequest::Simple {
            kind,
            message,
            password_error: String::new(),
            archive_optout: false,
            store_url: None,
        });
    }

    /// Configure Slots…: Settings on its Quick Sort tab, or the open Settings switched to it.
    /// The tab is this shell's own (the core's `ShowDialog(Settings)` names no tab), so this
    /// opens the window directly, as `ShowDialog` would.
    fn open_quick_sort_settings(&mut self) {
        if let Some(d) = self.dialog.as_mut() {
            if d.kind() == dialog::DialogKind::Settings {
                d.show_quick_sort_tab();
                d.focus();
                return;
            }
        }
        self.open_dialog(dialog::DialogKind::Settings);
        self.settings_at_quick_sort = true;
    }

    /// Open the themed (dark-aware egui) "Delete Permanently" confirmation for `name`.
    /// The actual deletion happens when the dialog answers Yes (see `dialog_event`),
    /// acting on `pending_confirm_delete`.
    /// `to_trash`: several files go to the Recycle Bin, from where Undo brings them back.
    /// `no_trash`: they were to go there, and can't.
    fn open_confirm_delete(&mut self, name: &str, many: bool, to_trash: bool, no_trash: bool) {
        let bin = blaze_app_core::batch::TRASH;
        // The line below says what Undo brings back: one, or several (Armin and Fabio).
        let back = if many { "them" } else { "it" };
        let msg = match many {
            _ if to_trash => format!("Move {name} to the {bin}?\nUndo brings {back} back."),
            true if no_trash => blaze_app_core::batch::not_to_trash(name, true),
            false if no_trash => {
                blaze_app_core::batch::not_to_trash(&format!("\u{2018}{name}\u{2019}"), false)
            }
            true => format!("Permanently delete {name}?"),
            false => format!("Permanently delete \u{2018}{name}\u{2019}?"),
        };
        self.pending_dialog = Some(DialogRequest::Simple {
            kind: match to_trash {
                true => dialog::DialogKind::ConfirmTrash,
                false => dialog::DialogKind::Confirm,
            },
            message: msg,
            password_error: String::new(),
            archive_optout: false,
            store_url: None,
        });
    }

    /// Open a one-button informational / error notice (egui `DialogKind::Message`):
    /// a warning icon + `message` + an OK button, centered over the viewer, closing
    /// on OK / Esc. The archive-open path (`archive::ArchiveOpenError::user_message`)
    /// calls this to surface a too-large / corrupt / password / OOM / empty failure.
    pub fn open_message(&mut self, message: &str) {
        self.open_message_ex(message, false);
    }

    /// Explain a video codec Windows lacks and offer the extension's Microsoft Store page
    /// ([`CoreEffect::OfferCodecExtension`](contract::CoreEffect::OfferCodecExtension)).
    fn open_codec_offer(&mut self, message: &str, store_url: &str) {
        self.pending_dialog = Some(DialogRequest::Simple {
            kind: dialog::DialogKind::Message,
            message: message.to_string(),
            password_error: String::new(),
            archive_optout: false,
            store_url: Some(store_url.to_string()),
        });
    }

    /// Like [`open_message`](Self::open_message) but with the `archive_optout` checkbox
    /// (task #104): the empty-archive path passes `true` so the "no images" notice also
    /// offers "Don't show archives", a one-click way to stop listing archives you keep
    /// running into. Every other caller uses the plain `open_message`.
    fn open_message_ex(&mut self, message: &str, archive_optout: bool) {
        self.pending_dialog = Some(DialogRequest::Simple {
            kind: dialog::DialogKind::Message,
            message: message.to_string(),
            password_error: String::new(),
            archive_optout,
            store_url: None,
        });
    }

    /// An event for the rename window. It goes through [`dialog_event`](Self::dialog_event) with the window lent to the
    /// dialog's slot, which is empty then: while that slot asks something, the rename window only draws, and a click on it
    /// brings the question forward.
    fn rename_window_event(&mut self, event: WindowEvent) {
        if let Some(asking) = self.dialog.as_ref() {
            match &event {
                WindowEvent::RedrawRequested | WindowEvent::Resized(_) => {}
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                } => return asking.focus(),
                _ => return,
            }
        }
        let asking = self.dialog.take();
        self.dialog = self.rename_window.take();
        self.dialog_event(event);
        self.rename_window = std::mem::replace(&mut self.dialog, asking);
    }

    /// The rename window goes when there's nothing more in it: renamed, cancelled, or its files gone (task #369).
    fn follow_rename_window(&mut self) {
        let Some(w) = self.rename_window.as_ref() else {
            return;
        };
        if self.core.rename_view().is_none() {
            self.rename_window = None;
            self.rename_dialog.end();
        } else {
            w.request_redraw();
        }
    }

    /// Route an event for the dialog window (egui owns it). Esc / close button
    /// dismiss it; everything else feeds egui and triggers repaints.
    fn dialog_event(&mut self, event: WindowEvent) {
        // While the keybinding editor is capturing, route key events to it (so they
        // rebind a slot instead of closing the dialog or driving egui). Modifier state
        // is tracked always so the captured chord matches the viewer's. Non-key events
        // fall through to the normal handling below.
        if let Some(d) = self.dialog.as_mut() {
            d.note_modifiers(&event);
            if d.capturing_active() && d.handle_capture_event(&event) {
                d.request_redraw();
                return;
            }
        }
        let close = matches!(event, WindowEvent::CloseRequested)
            || matches!(
                &event,
                WindowEvent::KeyboardInput {
                    event: KeyEvent {
                        physical_key: PhysicalKey::Code(KeyCode::Escape),
                        state: ElementState::Pressed,
                        // Held, it's the press that opened this dialog.
                        repeat: false,
                        ..
                    },
                    ..
                }
            );
        // Return in the rename dialog renames only when its key went down there (task #369). egui counts the first press a
        // window sees as fresh, even when the key went down elsewhere and is held: Windows says it repeats.
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    physical_key: PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter),
                    state: ElementState::Pressed,
                    repeat,
                    ..
                },
            ..
        } = &event
        {
            if self.dialog.as_ref().map(|d| d.kind()) == Some(dialog::DialogKind::RenameMany) {
                self.rename_dialog.note_return(!*repeat);
            }
        }
        // Esc in the rename dialog closes its list of fields or a capsule's menu first (task #369).
        let rename_keeps = !matches!(event, WindowEvent::CloseRequested)
            && self.dialog.as_ref().map(|d| d.kind()) == Some(dialog::DialogKind::RenameMany)
            && self.rename_dialog.wants_esc();
        if close && !rename_keeps {
            let kind = self.dialog.as_ref().map(|d| d.kind());
            self.route_dialog_outcome(DialogOutcome::Dismissed(kind));
            return;
        }
        // Render the dialog and pick up a button answer (if one was clicked).
        let kind = self.dialog.as_ref().map(|d| d.kind());
        let mut answer: Option<bool> = None;
        // A live Settings edit produced by this render frame (auto-save); routed below
        // once the `d` borrow is released.
        let mut live_edit: Option<(Option<Box<settings::Settings>>, Option<Keymap>)> = None;
        // The empty-archive dialog's "Don't show archives" checkbox toggled this frame (task
        // #104): applied *live* (behind the dialog) once the `d` borrow is released, so it's
        // independent of which window closes the modal or whether OK is ever clicked.
        let mut optout_change: Option<bool> = None;
        let mut rename_choice: Option<(dialog::DialogKind, usize, bool)> = None;
        // Disjoint fields, borrowed apart: the Settings preview needs the core's rasterizer
        // while the dialog window is borrowed mutably. Destructuring is what makes that
        // legal — `self.dialog.as_mut()` alongside `self.core.subtitles` would not be.
        let App {
            dialog,
            core,
            rename_dialog,
            ..
        } = self;
        if let Some(d) = dialog.as_mut() {
            let repaint = d.on_event(&event);
            match &event {
                WindowEvent::Resized(size) => {
                    d.resize(*size);
                    d.request_redraw();
                }
                WindowEvent::RedrawRequested => {
                    // Lend the app's one rasterizer to the Video tab's live swatch.
                    // Asking for it here is also what *starts* the 261 ms font worker, so
                    // opening Settings pays that cost rather than a film's first cue.
                    // The speech models' list as it is now (task #305), and what was clicked in it.
                    if d.kind() == dialog::DialogKind::Settings {
                        d.speech_rows = core.speech_model_rows();
                        d.follow_text(&core.settings);
                    }
                    // The rename dialog (task #369): what was typed goes to the core, what it has comes back, and the dialog
                    // is lent to the frame.
                    let renaming = d.kind() == dialog::DialogKind::RenameMany;
                    if renaming {
                        if !rename_dialog.began() {
                            rename_dialog.begin(core);
                        }
                        rename_dialog.refresh(core);
                    }
                    d.render(
                        core.subtitles.rasterizer_mut(),
                        renaming.then_some(&mut *rename_dialog),
                    );
                    if renaming {
                        for action in rename_dialog.take_actions() {
                            match action {
                                rename_dialog::Action::Go => core.rename_go(),
                                rename_dialog::Action::Cancel => core.rename_cancel(),
                                rename_dialog::Action::Show(n) => core.rename_show(n, false),
                                rename_dialog::Action::Copy(rows, only_new) => {
                                    rename_dialog.copy(core.rename_copy(&rows, only_new));
                                    d.request_redraw();
                                }
                            }
                        }
                        // What was typed this frame is asked of the core at once, for the next frame to show.
                        rename_dialog.refresh(core);
                    }
                    rename_choice = d.take_choice().map(|c| (d.kind(), c, d.remember));
                    for action in d.take_speech_actions() {
                        use dialog::SpeechAction as S;
                        match action {
                            S::Download(i) => core.download_speech_model(i),
                            S::Cancel(i) => core.cancel_speech_model(i),
                            S::Remove(i) => core.remove_speech_model(i),
                            S::Choose(i) => core.choose_speech_model(i),
                        }
                        d.request_redraw();
                    }
                    answer = d.take_confirm_result();
                    live_edit = d.take_settings_edit();
                    optout_change = d.take_hide_archives_change();
                }
                _ => {
                    if repaint {
                        d.request_redraw();
                    }
                }
            }
        }
        // A question about renaming many files was answered (task #369). The core closes it.
        if let Some((kind, choice, alike)) = rename_choice {
            use blaze_app_core::app_core_impl::rename_many::AfterCrash;
            use blaze_app_core::rename_batch::Answer;
            match kind {
                dialog::DialogKind::RenameQuestion => self.core.rename_answer(match choice {
                    0 if alike => Answer::SkipAlike,
                    0 => Answer::Skip,
                    1 => Answer::Again,
                    _ => Answer::Stop,
                }),
                dialog::DialogKind::OpenElsewhere => {
                    use blaze_app_core::elsewhere::Answer;
                    let asked = self.elsewhere_asked.take();
                    let opens = asked.as_ref().is_some_and(|a| a.open);
                    let answer = match (opens, choice) {
                        (true, 0) => Answer::Open,
                        (true, 1) | (false, 0) => Answer::Show,
                        _ => Answer::Cancel,
                    };
                    let starts = asked.as_ref().is_some_and(|a| a.starts);
                    // The class waits for the core's word to open it.
                    if answer == Answer::Open {
                        self.elsewhere_asked = asked;
                    }
                    self.core.elsewhere_answer(answer, starts);
                    self.close_dialog();
                }
                dialog::DialogKind::RenameInterrupted => {
                    self.core.rename_after_crash(match choice {
                        0 => AfterCrash::PutBack,
                        1 => AfterCrash::Finish,
                        _ => AfterCrash::Leave,
                    })
                }
                _ => {}
            }
        }
        // Apply the archive opt-out the moment its checkbox changed — before any close path,
        // so checking the box hides archives even if the user then dismisses with Esc.
        if let Some(hide) = optout_change {
            self.apply_hide_archives(hide);
        }
        // Apply + persist a live Settings edit (the auto-save path — window stays open).
        if let Some((mut settings, keymap)) = live_edit {
            let now = &self.core.settings;
            let text = (settings.as_mut()).and_then(|new| text_tab::text_apart(new, now));
            let code = (settings.as_mut()).and_then(|new| text_tab::code_apart(new, now));
            let prev_shown = (
                self.core.settings.show_archives,
                self.core.settings.show_audio,
            );
            self.route_dialog_outcome(DialogOutcome::SettingsEdited { settings, keymap });
            // The edit may have toggled the toolbar (task #61): re-reserve/free the photo's top
            // inset and re-render so the strip appears/disappears immediately (no restart).
            self.refresh_chrome_inset();
            // A Show Archives change (task #104) re-scans the current folder so the doors
            // appear/disappear at once — Settings behaves like the View ▸ Show Archives toggle,
            // not like Recursive (whose Settings entry is only a default for future opens).
            // Show Audio Files likewise (task #179).
            let shown = (
                self.core.settings.show_archives,
                self.core.settings.show_audio,
            );
            if shown != prev_shown {
                self.core.rescan_current_folder();
            }
            if let Some(text) = text {
                self.core.set_text_settings(text);
            }
            if let Some(code) = code {
                self.core.set_code_shown(code);
            }
        }
        // A folder on another computer (task #432): the sheet stays while the system connects.
        let network = [
            dialog::DialogKind::NetworkDrive,
            dialog::DialogKind::ConnectServer,
        ];
        if let (Some(connect), true) = (answer, kind.is_some_and(|k| network.contains(&k))) {
            match connect {
                true => self.network_connect(),
                false => self.route_dialog_outcome(DialogOutcome::Dismissed(kind)),
            }
            return;
        }
        // Rename for the file on screen (task #369): the core tries the name; what's wrong with it stays in the dialog, and a
        // good one has closed it. Cancel is the same as Esc.
        if let (Some(confirmed), Some(dialog::DialogKind::NameFile)) = (answer, kind) {
            if !confirmed {
                self.route_dialog_outcome(DialogOutcome::Dismissed(kind));
                return;
            }
            let name = self.dialog.as_mut().and_then(|d| d.take_submitted_name());
            if let Err(why) = self.core.name_file(name.as_deref().unwrap_or_default()) {
                if let Some(d) = self.dialog.as_mut() {
                    d.set_name_error(why);
                }
            }
            return;
        }
        if let Some(confirmed) = answer {
            // Turn the button answer into an outcome, extracting any egui-side payload here
            // (password / edited settings + keymap); `route_dialog_outcome` then hands it to the
            // core (or, for a password submit, drives the archive worker shell-side).
            let outcome = match kind {
                Some(dialog::DialogKind::Password) if confirmed => {
                    DialogOutcome::PasswordSubmitted(
                        self.dialog
                            .as_mut()
                            .and_then(|d| d.take_submitted_password()),
                    )
                }
                Some(dialog::DialogKind::Password) => DialogOutcome::PasswordCancelled,
                Some(dialog::DialogKind::AskImage) if confirmed => DialogOutcome::AskSubmitted(
                    self.dialog.as_mut().and_then(|d| d.take_ask_result()),
                ),
                Some(dialog::DialogKind::AskImage) => DialogOutcome::Closed, // Ask cancel = close
                Some(dialog::DialogKind::GoToPage) if confirmed => self
                    .dialog
                    .as_ref()
                    .and_then(|d| d.page_result())
                    .map_or(DialogOutcome::Closed, |(deck, page)| {
                        DialogOutcome::PageChosen(deck, page)
                    }),
                Some(dialog::DialogKind::ExportSize) if confirmed => {
                    DialogOutcome::ExportSizeChosen(
                        self.dialog.as_mut().and_then(|d| d.take_export_size()),
                    )
                }
                // Auto-save dialog: Done (or any close) just clears the open state —
                // every edit was already applied + persisted live via `live_edit` above.
                Some(dialog::DialogKind::Settings) => DialogOutcome::SettingsCancelled,
                Some(dialog::DialogKind::Loading) => DialogOutcome::LoadingCancelled,
                Some(
                    dialog::DialogKind::Confirm
                    | dialog::DialogKind::ConfirmTrash
                    | dialog::DialogKind::DeleteTrashed,
                ) => DialogOutcome::ConfirmAnswered(confirmed),
                Some(dialog::DialogKind::QuitPrompt) => DialogOutcome::QuitAnswered {
                    quit: confirmed,
                    remember: self.dialog.as_ref().is_some_and(|d| d.remember),
                },
                Some(dialog::DialogKind::LoseSelection) => {
                    DialogOutcome::LoseSelectionAnswered(confirmed)
                }
                Some(dialog::DialogKind::CopyPrompt) => DialogOutcome::CopyAnswered {
                    with_file: confirmed,
                    remember: self.dialog.as_ref().is_some_and(|d| d.remember),
                },
                _ => DialogOutcome::Closed,
            };
            self.route_dialog_outcome(outcome);
        }
    }

    /// Map a [`DialogOutcome`] the shell extracted from the dialog window to the shell-neutral
    /// [`contract::DialogResult`] and hand it to the core via [`CoreEvent::DialogResolved`] (NS0
    /// 5.6). The core runs every reaction — including the password submit (it shows "Checking…" +
    /// re-opens the archive via `BeginArchiveOpen`) — and emits the close / cancel / begin effects,
    /// which the drain right after `dialog_event` (window_event) carries out.
    fn route_dialog_outcome(&mut self, outcome: DialogOutcome) {
        // Esc or the window's close on the question whether a file opens elsewhere (task #411) is Cancel.
        if let DialogOutcome::Dismissed(Some(dialog::DialogKind::OpenElsewhere)) = outcome {
            if let Some(asked) = self.elsewhere_asked.take() {
                let cancel = blaze_app_core::elsewhere::Answer::Cancel;
                self.core.elsewhere_answer(cancel, asked.starts);
            }
        }
        let result = match outcome {
            DialogOutcome::Dismissed(kind) => {
                contract::DialogResult::Dismissed(kind.map(core_dialog_kind))
            }
            DialogOutcome::PasswordSubmitted(pw) => contract::DialogResult::PasswordSubmitted(pw),
            DialogOutcome::PasswordCancelled => contract::DialogResult::PasswordCancelled,
            DialogOutcome::AskSubmitted(q) => {
                contract::DialogResult::AskSubmitted(q.unwrap_or_default())
            }
            DialogOutcome::SettingsEdited { settings, keymap } => {
                contract::DialogResult::SettingsEdited { settings, keymap }
            }
            DialogOutcome::SettingsCancelled => contract::DialogResult::SettingsCancelled,
            DialogOutcome::LoadingCancelled => contract::DialogResult::LoadingCancelled,
            DialogOutcome::ConfirmAnswered(c) => contract::DialogResult::ConfirmAnswered(c),
            DialogOutcome::QuitAnswered { quit, remember } => {
                contract::DialogResult::QuitAnswered { quit, remember }
            }
            DialogOutcome::LoseSelectionAnswered(quit) => {
                contract::DialogResult::LoseSelectionAnswered(quit)
            }
            DialogOutcome::CopyAnswered {
                with_file,
                remember,
            } => contract::DialogResult::CopyAnswered {
                with_file,
                remember,
            },
            DialogOutcome::PageChosen(deck, page) => {
                contract::DialogResult::PageChosen { deck, page }
            }
            DialogOutcome::ExportSizeChosen(Some(size)) => {
                contract::DialogResult::ExportSizeChosen(size)
            }
            DialogOutcome::ExportSizeChosen(None) | DialogOutcome::Closed => {
                contract::DialogResult::Closed
            }
        };
        self.core
            .handle(contract::CoreEvent::DialogResolved(result));
    }

    /// Whether the ambient scan pill should be on screen: a folder walk is streaming in and
    /// has outlasted the slow-walk delay (so a fast folder never flashes it).
    ///
    /// Deliberately does **not** gate on `bootstrapped` any more (task #126, owner call
    /// 2026-07-20). It used to, which is why the *pre-bootstrap* phase needed a separate
    /// modal `DialogKind::Scanning` window; the pill is non-blocking and covers both phases,
    /// exactly as the macOS host has always done. That is what `ScanStatus` reporting `slow`
    /// and `bootstrapped` as separate facts buys.
    fn scan_pill_visible(&self) -> bool {
        self.core.scan_status().is_some_and(|s| s.slow)
    }

    /// The scan pill's data for this overlay frame (heading name, browsable count, current
    /// sub-folder), or `None` when no pill is shown.
    ///
    /// The count is the **browsable** `source.len()`, not the worker's look-ahead `found`
    /// (Codex P3) — so it stays the shell's read, while name/current come from the core.
    fn scan_pill_frame(&self) -> Option<panels_ui::ScanPill> {
        let status = self.core.scan_status()?;
        if !status.slow {
            return None;
        }
        Some(panels_ui::ScanPill {
            opening: status.opening,
            name: status.name,
            found: self.core.source.len(),
            current: status.current_dir,
        })
    }

    /// Drive the egui scan pill each tick: when its content (visibility / folder / count)
    /// changes, mark the overlay dirty so it re-renders. Show/hide is immediate; a content
    /// tick (folder/count) is throttled by [`SCAN_CARD_REFRESH`] so a fast-streaming deck
    /// doesn't re-lay-out the overlay every batch. (The pill's own spinner already requests
    /// per-frame repaints while visible, so the live count stays current between ticks.)
    fn tick_chip(&mut self) {
        let id = self.core.disc_notice().map(|(id, _)| id);
        if id != self.disc_notice_id {
            self.disc_notice_id = id;
            self.overlay_dirty = true;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        let want = self.scan_pill_frame().map(|s| (s.name, s.current, s.found));
        if want == self.core.chip_sig {
            return;
        }
        let toggling = want.is_some() != self.core.chip_sig.is_some();
        if !toggling && self.core.chip_built.elapsed() < SCAN_CARD_REFRESH {
            return;
        }
        self.core.chip_sig = want;
        self.core.chip_built = Instant::now();
        self.overlay_dirty = true;
    }

    /// Drive the egui play hint's flash / hold / fade (the `native_play` seam). The core bumps
    /// `play_hint_seq` on a fresh motion item; the shell flashes the pill, holds it
    /// [`PLAY_HINT_HOLD`], then fades it out. Hover and the main feature pin
    /// the hint. Return the visible kind and opacity, or `None` when hidden.
    fn tick_play_hint(&mut self, now: Instant) -> Option<(u8, f32)> {
        self.play_hint_wake = None;
        let kind = self.core.play_hint_kind();
        // Main Feature and Play Next Title stay actionable until navigation or play.
        let pinned = matches!(kind, 5 | 6);
        if !pinned && kind != 0 && matches!(self.play_hint_kind, 5 | 6) {
            self.play_hint_shown = None;
        }
        if kind != 0
            && (self.core.play_hint_seq != self.play_hint_seq
                || (pinned && (self.play_hint_kind != kind || self.play_hint_shown.is_none())))
        {
            self.play_hint_seq = self.core.play_hint_seq;
            self.play_hint_shown = Some(now);
            self.play_hint_fade_out = None;
            self.play_hint_kind = kind;
        }
        let mut shown = self.play_hint_shown?;
        if kind != 0 {
            self.play_hint_kind = kind;
        }
        if self.play_hint_hovered && kind != 0 {
            // Hover pins it fully open and restarts the hold clock (so un-hover resumes the
            // countdown from now).
            shown = now - PLAY_HINT_FADE_IN;
            self.play_hint_shown = Some(shown);
            self.play_hint_fade_out = None;
        } else if kind == 0 && self.play_hint_fade_out.is_none() {
            // The item stopped being a motion item (played / advanced) → fade out.
            self.play_hint_fade_out = Some(now);
        } else if !pinned
            && self.play_hint_fade_out.is_none()
            && now.duration_since(shown) >= PLAY_HINT_FADE_IN + PLAY_HINT_HOLD
        {
            // The hold elapsed → auto fade out.
            self.play_hint_fade_out = Some(now);
        }
        let alpha = match self.play_hint_fade_out {
            Some(fo) => {
                let a =
                    1.0 - now.duration_since(fo).as_secs_f32() / PLAY_HINT_FADE_OUT.as_secs_f32();
                if a <= 0.0 {
                    self.play_hint_shown = None;
                    self.play_hint_fade_out = None;
                    return None;
                }
                a
            }
            None => {
                (now.duration_since(shown).as_secs_f32() / PLAY_HINT_FADE_IN.as_secs_f32()).min(1.0)
            }
        };
        // Drive the fades even without input. A fully visible pinned
        // hint needs neither a timer nor an overlay rebuild.
        const ANIM_FRAME: Duration = Duration::from_millis(16);
        self.play_hint_wake = if self.play_hint_fade_out.is_some() {
            Some(now + ANIM_FRAME)
        } else if self.play_hint_hovered && kind != 0 {
            None
        } else if now.duration_since(shown) < PLAY_HINT_FADE_IN {
            Some(now + ANIM_FRAME)
        } else if pinned {
            None
        } else {
            Some(shown + PLAY_HINT_FADE_IN + PLAY_HINT_HOLD)
        };
        Some((self.play_hint_kind, alpha))
    }

    /// Esc / window-close: shut down with a perceived-*instant* exit, writing
    /// nothing to disk (tasks #6 + #2). Order matters:
    /// 1. Hide the window FIRST, so it vanishes before the heavy frees — the close
    ///    always feels instant regardless of how long teardown takes.
    /// 2. Drop the RAM-only, photo-derived session state (no disk flush — the only
    ///    persistent thing Blaze Viewer touches is the photos it *reads*).
    /// 3. Exit the loop; `run_app` returns and `Drop` then frees the renderer
    ///    (VRAM) and joins the decode pool — all while the window is already gone.
    fn begin_exit(&mut self) {
        // A name being typed in Browse isn't given by quitting, nor by the question before it, which takes the keyboard
        // from its field (only a confirmed name counts; hidden, the window would take it too).
        #[cfg(windows)]
        if let Some(pane) = self.browse_native.as_mut() {
            pane.drop_field();
        }
        // Files still being sorted are finished first. The core quits when they're done, or when
        // someone has said that the selection may be lost.
        if self.core.asks_about_selection() || !self.core.may_quit() {
            return;
        }
        // From here a new launch is refused and runs by itself: this process may live on a
        // while writing exports, and a file handed to it now would never be shown. A launch
        // that got in first keeps the app open instead; the next tick opens it.
        #[cfg(windows)]
        if !single_instance::close_for_exit() {
            return;
        }
        if let Some(a) = self.window.as_ref() {
            a.set_visible(false);
        }
        self.clear_session_state();
        // If a background update was downloaded this session, install it now — this exits the
        // process (the next launch is the new version). A no-op if nothing was staged.
        update::apply_on_quit();
        self.core.effects.push(contract::CoreEffect::Quit);
    }

    /// The shell side of [`CoreEffect::WriteClipboard`]: perform the platform clipboard
    /// write and surface the same success/failure toast the inline copy did (run from the
    /// drain, so still the same event-loop turn — the toast renders synchronously via
    /// `show_toast`). This is the only place the clipboard APIs are touched — the seam an
    /// AppKit shell re-implements with `NSPasteboard`. (NS-later: once `AppCore` is split
    /// out, the write result comes back as a `CoreEvent` and the core owns the toast.)
    fn write_clipboard(&mut self, payload: contract::ClipboardPayload) {
        match payload {
            contract::ClipboardPayload::Image {
                rgba,
                w,
                h,
                file,
                icc,
                animation,
            } => {
                // Only a GIF has a clipboard format other apps know (task #282).
                let gif = animation
                    .as_ref()
                    .filter(|(kind, _)| *kind == blaze_decode::AnimationKind::Gif)
                    .map(|(_, bytes)| bytes.as_slice());
                let (file, icc) = (file.as_deref(), icc.as_deref());
                let wrote = clipboard::set_image(w, h, &rgba, file, icc, gif);
                match wrote {
                    // Icon-only pill (the clipboard glyph says it all).
                    Ok(()) => self
                        .core
                        .show_toast_icon("", blaze_app_core::ToastIcon::Copy),
                    Err(e) => {
                        eprintln!("copy: clipboard write failed: {e}");
                        self.core.copy_failed();
                    }
                }
            }
            // Files from Browse, for Paste here or in Explorer and the file managers (task #360): CF_HDROP with a
            // Preferred DropEffect on Windows, text/uri-list on Linux.
            contract::ClipboardPayload::Files { files, cut, toast } => {
                match file_clipboard::put(&files, cut) {
                    Ok(()) => self.core.show_toast(&toast),
                    Err(_) => self.core.copy_failed(),
                }
            }
            contract::ClipboardPayload::Text { text, toast } => {
                // The core supplies the toast when it knows better (recognized text:
                // "Copied 214 characters" / "+ 1 QR code"). Otherwise: a single-line
                // payload is a file path → name it ("Copied IMG…"); a multi-line one
                // is the EXIF blob → generic, since its "filename" is meaningless. A
                // path never contains a newline, so this is safe.
                let toast = toast.unwrap_or_else(|| {
                    if text.contains('\n') {
                        "Copied to clipboard".to_string()
                    } else {
                        format!("Copied {}", file_name_of(&text))
                    }
                });
                let (text, toast) = clipboard::text_for_others(text, toast);
                // arboard here talks to X11. On Wayland use the existing winit
                // connection so copy works even without an XWayland clipboard bridge.
                #[cfg(target_os = "linux")]
                if let (Some(win), Some(overlay)) = (&self.window, &mut self.egui_overlay) {
                    use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
                    if matches!(
                        win.display_handle().map(|d| d.as_raw()),
                        Ok(RawDisplayHandle::Wayland(_))
                    ) {
                        if clipboard::write_wayland_text(win.has_focus(), || {
                            overlay.set_clipboard_text(text);
                        }) {
                            self.core.show_toast(&toast);
                        } else {
                            self.core
                                .show_toast("Copy failed. Return to Blaze and try again.");
                        }
                        return;
                    }
                }
                match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                    Ok(()) => self.core.show_toast(&toast),
                    Err(e) => {
                        eprintln!("copy text: clipboard write failed: {e}");
                        self.core.show_toast("Copy failed");
                    }
                }
            }
        }
    }

    /// Execute and clear the [`contract::CoreEffect`]s orchestration queued this
    /// iteration — the one place the core's intents become real winit/native calls (the
    /// seam an AppKit shell re-implements; NS0, ADR-021). Called at the end of each
    /// `ApplicationHandler` entry that can produce effects. More variants join as their
    /// call sites convert off direct winit access. The `drain` metric times this so a
    /// hold-to-blaze frame's total event-loop cost is `present + drain` (window ops the
    /// advance path used to do inline now land here — the total, not `present`, is flat).
    fn drain_effects(&mut self, event_loop: &ActiveEventLoop) {
        let t0 = Instant::now();
        if let Some(page) = self.text_page.as_mut() {
            page.obey(&mut self.core);
        }
        // Drain until quiescent: a `ShellFlowAction` runs a shell flow method that can enqueue a
        // follow-up effect which must land the SAME event turn — e.g. Fullscreen→`SetWindowMode`
        // (else the mode flip lags a tick) and Quit→`Quit`. Bounded so a pathological re-push
        // can't spin the loop.
        let mut guard = 0;
        while !self.core.effects.is_empty() && guard < 16 {
            guard += 1;
            for effect in std::mem::take(&mut self.core.effects) {
                match effect {
                    contract::CoreEffect::Quit => event_loop.exit(),
                    contract::CoreEffect::RequestRender => {
                        if let Some(w) = self.window.as_ref() {
                            w.request_redraw();
                        }
                    }
                    contract::CoreEffect::SetTitle(title) => {
                        if let Some(w) = self.window.as_ref() {
                            w.set_title(&title);
                        }
                    }
                    contract::CoreEffect::SetCursor(kind) => {
                        // Don't apply the photo cursor directly — the shell is the single cursor
                        // writer (`resolve_cursor`, run once per tick after the overlay renders).
                        // It composes this core want with egui's hover cursor and the live
                        // pointer's resize-zone geometry, so the two never fight (the flicker).
                        self.core_cursor = kind;
                    }
                    contract::CoreEffect::SetMenuState(state) => {
                        self.apply_menu_to_native(&state);
                    }
                    // A rich panel's visibility / active tab / content changed (task #54):
                    // the winit shell presents Help / Inspector / tree via the egui overlay
                    // (`native_help`/`native_inspector`/`native_tree` are on), so re-render
                    // the panel texture next turn. Matched explicitly (no wildcard) to keep
                    // new variants a compile error.
                    contract::CoreEffect::PanelsChanged => {
                        self.overlay_dirty = true;
                        // The rename window shows a new plan as soon as there is one, and goes with the last (task #369).
                        self.follow_rename_window();
                        // Browse shown or put away by the core, from its key in the keymap: the pane follows.
                        if browse_pane::kind().is_some()
                            && self.browse_synced != Some(self.core.browse_visible())
                        {
                            self.sync_browse();
                        }
                    }
                    contract::CoreEffect::SetWindowMode(_mode) => {
                        self.apply_window_mode();
                    }
                    // Present a chrome dialog (About / Settings today; the payload-carrying kinds
                    // still open via their own flow paths). Maps the shell-neutral kind onto the
                    // shell's `dialog::DialogKind` and defers the actual window to `open_dialog`.
                    contract::CoreEffect::ShowDialog(contract::DialogKind::CopyPrompt)
                        if !self.core.copy_question_stands() => {}
                    contract::CoreEffect::ShowDialog(kind) => {
                        if let Some(kind) = shell_dialog_kind(kind) {
                            self.open_dialog(kind);
                        }
                    }
                    // Render the permanent-delete confirmation (#131 A.3). The core has already
                    // armed `pending_confirm_delete`; this just opens the themed "Permanently
                    // delete '{name}'?" dialog whose Yes routes back as `ConfirmAnswered(true)`.
                    contract::CoreEffect::ShowDeleteConfirm {
                        name,
                        many,
                        to_trash,
                        no_trash,
                    } => {
                        self.open_confirm_delete(&name, many, to_trash, no_trash);
                    }
                    // Whether another program may open a file Blaze can't show (task #411). Windows is asked about its
                    // ending only, and the program kept by its class.
                    contract::CoreEffect::AskOpenElsewhere(path) => self.ask_open_elsewhere(path),
                    // The answer was yes: the program that was named opens it, on a thread of its own.
                    contract::CoreEffect::OpenElsewhere(path) => {
                        let asked = self.elsewhere_asked.take().filter(|a| a.path == path);
                        if let Some(class) = asked.and_then(|a| a.class) {
                            open_with::open(path, class);
                        }
                    }
                    // What was thrown away in this session goes for good (task #412). Only asked where
                    // `delete::deletes_from_trash()` says so.
                    contract::CoreEffect::ShowDeleteTrashed { title, text } => {
                        // And what's on the list, the oldest first, as somebody can have forgotten what they threw away on
                        // Monday (JD). Empty for a single item, which the question names.
                        let now = std::time::SystemTime::now();
                        let plain = |s: &str| s.replace(|c: char| c.is_control(), " ");
                        let lines: String = (self.core.trashed.lines().into_iter())
                            .map(|l| {
                                let when = dialog::when_words(l.when, now);
                                let (name, folder) = (plain(&l.name), plain(&l.folder));
                                format!("\u{1e}{name}\u{1f}{folder}\u{1f}{when}\u{1f}{}", l.size)
                            })
                            .collect();
                        self.pending_dialog = Some(DialogRequest::Simple {
                            kind: dialog::DialogKind::DeleteTrashed,
                            message: format!("{title}\n{text}{lines}"),
                            password_error: String::new(),
                            archive_optout: false,
                            store_url: None,
                        });
                    }
                    // Renaming many files (task #369): one can't be renamed, or an earlier renaming was interrupted.
                    contract::CoreEffect::ShowRenameQuestion { title, text } => {
                        self.pending_dialog = Some(DialogRequest::Simple {
                            kind: dialog::DialogKind::RenameQuestion,
                            message: format!("{title}\n{text}"),
                            password_error: String::new(),
                            archive_optout: false,
                            store_url: None,
                        });
                    }
                    contract::CoreEffect::ShowRenameInterrupted { title, text } => {
                        self.pending_dialog = Some(DialogRequest::Simple {
                            kind: dialog::DialogKind::RenameInterrupted,
                            message: format!("{title}\n{text}"),
                            password_error: String::new(),
                            archive_optout: false,
                            store_url: None,
                        });
                    }
                    contract::CoreEffect::ShowQuitPrompt { message } => {
                        self.pending_dialog = Some(DialogRequest::Simple {
                            kind: dialog::DialogKind::QuitPrompt,
                            message,
                            password_error: String::new(),
                            archive_optout: false,
                            store_url: None,
                        });
                    }
                    contract::CoreEffect::ShowLoseSelection { message } => {
                        let kind = dialog::DialogKind::LoseSelection;
                        if self.dialog.as_ref().is_none_or(|d| d.kind() != kind) {
                            self.pending_dialog = Some(DialogRequest::Simple {
                                kind,
                                message,
                                password_error: String::new(),
                                archive_optout: false,
                                store_url: None,
                            });
                        }
                    }
                    // Only the Mac has a second kind of full screen.
                    contract::CoreEffect::LeaveNativeFullscreen => {}
                    contract::CoreEffect::OfferCodecExtension { message, store_url } => {
                        self.open_codec_offer(&message, &store_url);
                    }
                    // Close the open dialog window (NS0 5.6 — the ubiquitous dialog-outcome close).
                    contract::CoreEffect::CloseDialog => {
                        self.dialog = None;
                    }
                    // Put the password dialog into its "Checking…" state while validating.
                    contract::CoreEffect::SetDialogChecking => {
                        if let Some(d) = self.dialog.as_mut() {
                            d.set_checking(true);
                            d.request_redraw();
                        }
                    }
                    // Cancel the in-flight directory scan + drop its worker handle.
                    contract::CoreEffect::CancelScan => {
                        self.cancel_dir_scan();
                    }
                    // Request the in-flight archive open stop (the poll frees it; no-op if none).
                    contract::CoreEffect::CancelArchiveLoad => self.cancel_archive_load(),
                    // Start the off-thread archive / folder-scan workers (NS0 5.6 Step 3c). The
                    // core routed the open; the shell owns the thread + progress dialog + generation.
                    // Only the Mac has a Photos library.
                    contract::CoreEffect::OpenPhotosLibrary
                    | contract::CoreEffect::ShowInPhotos(_) => {}
                    contract::CoreEffect::BeginArchiveOpen { path, password } => {
                        self.begin_archive_open(path, password);
                    }
                    contract::CoreEffect::BeginDirScan {
                        source,
                        cursor,
                        remember_folder,
                    } => {
                        self.begin_dir_scan(source, cursor, remember_folder);
                    }
                    contract::CoreEffect::WriteClipboard(payload) => {
                        self.write_clipboard(payload);
                    }
                    // The clipboard's files into Browse's folder (task #360), a folder's path ending in a separator. Moved
                    // when they were cut or somebody asked; with none, the core says that there's nothing to paste.
                    contract::CoreEffect::PasteFiles { moving } => {
                        // `ours`: nobody has written to the clipboard since Blaze put its files there (the clipboard says,
                        // not the paths: another program can copy the very same files after that, Armin).
                        let (files, cut, ours, later) = file_clipboard::take().unwrap_or_default();
                        let moving = moving || cut;
                        // Those of another drive or computer come when it has said which are folders, with those of this
                        // disk as one paste, into the folder that's listed now; the window doesn't wait for it (Rowan).
                        let folder = self.core.browse_view().folder.clone();
                        #[cfg(windows)]
                        let (files, asked) = match folder {
                            Some(folder) if !later.is_empty() => {
                                later.go(browse_native::drop::Then::Paste { folder, moving }, files);
                                (Vec::new(), true)
                            }
                            _ => (files, false),
                        };
                        #[cfg(not(windows))]
                        let asked = {
                            let _ = (folder, later);
                            false
                        };
                        let pasted = !asked && self.core.browse_paste_from(files, moving, ours);
                        if (pasted || asked) && cut {
                            // As Explorer does: files that were cut are pasted once.
                            file_clipboard::pasted_cut();
                        }
                    }
                    // Speak descriptions (task #159). Windows: SAPI, on its own thread
                    // (`speech.rs`). Linux has no speech, and its Settings hides the toggle, so
                    // both are no-ops there.
                    #[cfg(windows)]
                    contract::CoreEffect::Speak(text) => self.speech.speak(text),
                    #[cfg(windows)]
                    contract::CoreEffect::StopSpeech => self.speech.stop(),
                    #[cfg(not(windows))]
                    contract::CoreEffect::Speak(_) | contract::CoreEffect::StopSpeech => {}
                    // Reveal the current photo in the OS file manager (macOS Finder / Windows
                    // File Explorer). The core already validated a real on-disk file; the shell
                    // runs the per-OS launch behind `reveal::in_file_manager`.
                    contract::CoreEffect::RevealPath(path) => {
                        reveal::in_file_manager(&path);
                    }
                    // Image export (task #89): the native save dialog (modal, like the Open
                    // pickers), then hand the answer straight back to the core.
                    contract::CoreEffect::ShowSavePanel {
                        request_id,
                        start_dir,
                        suggested_name,
                        extension,
                    } => {
                        #[cfg(windows)]
                        let owner = self.window.as_ref().and_then(|w| hwnd_of(w));
                        #[cfg(not(windows))]
                        let owner = None;
                        let path =
                            save_dialog::save_export(owner, &start_dir, &suggested_name, extension);
                        self.core.save_panel_resolved(request_id, path);
                    }
                    // Pop up the right-click photo context menu at the cursor (task #41).
                    contract::CoreEffect::ShowContextMenu(state) => {
                        self.show_context_menu_native(&state);
                    }
                    contract::CoreEffect::OpenFolderPanel { start_dir } => {
                        let picked = save_dialog::pick_folder(Some(&start_dir));
                        self.finish_picker(picked.map(|dir| vec![dir]));
                    }
                    contract::CoreEffect::ConnectToServer => self.connect_to_server(),
                    contract::CoreEffect::OpenFilePanel { start_dir } => {
                        // Offer archives alongside images in the default filter (opening a zip
                        // to view its photos is the same use case), plus an All-files escape
                        // hatch. The picked paths go through `open_paths` — like drag-drop
                        // — so a single picked `.zip` opens as an archive instead of being
                        // mistaken for one file inside its folder.
                        let mut exts: Vec<&str> = IMAGE_FILTER_EXTS.to_vec();
                        // Without those that this build doesn't play.
                        let films = VIDEO_FILTER_EXTS.iter().filter(|ext| {
                            matches!(**ext, "bdmv" | "ifo")
                                || blaze_app_core::video::VideoContainer::from_extension(ext)
                                    .is_some()
                        });
                        exts.extend(films);
                        exts.push("zip");
                        exts.push("7z");
                        // The tar family (#102). rfd matches on the FINAL extension,
                        // so `.tar.gz` needs the bare `gz` entry — a picked bare
                        // `photo.jpg.gz` classifies to None and is refused cleanly.
                        exts.extend_from_slice(&[
                            "tar", "tgz", "tbz2", "tbz", "tzst", "txz", "gz", "bz2", "zst", "xz",
                        ]);
                        // RAR5 + comic books (#103): .cbr = RAR, .cbz = ZIP.
                        exts.extend_from_slice(&["rar", "cbr", "cbz"]);
                        // Disc images, and a karaoke song as a drive reads it (#420, #421). An old
                        // Mac's archive inside MacBinary is a `bin` as well (#423).
                        exts.extend_from_slice(&["iso", "bin"]);
                        // The old Macs' archives (#423): StuffIt, and BinHex around one.
                        exts.extend_from_slice(&["sit", "sea", "hqx"]);
                        // Audio files, while audio is switched on (task #179).
                        exts.extend(blaze_app_core::audio::extensions());
                        // Documents, books and scene art (#173, #461). Code and data are under All files.
                        exts.extend(blaze_app_core::text_file::names::to_open(false));
                        self.finish_picker(save_dialog::pick_files(&start_dir, &exts));
                    }
                    // Live Photo audio (task #38): the core decides when/where; the shell owns the
                    // ObjC `AVAudioPlayer`. A no-op on non-macOS (the stub player returns None).
                    contract::CoreEffect::StartLiveAudio { path, at_secs } => {
                        self.live_audio = LiveAudio::play(&path, at_secs);
                    }
                    contract::CoreEffect::StopLiveAudio => self.live_audio = None,
                    contract::CoreEffect::PauseLiveAudio => {
                        if let Some(a) = &self.live_audio {
                            a.pause();
                        }
                    }
                    contract::CoreEffect::ResumeLiveAudio => {
                        if let Some(a) = &self.live_audio {
                            a.resume();
                        }
                    }
                    // Video audio (task #79 phase 5): the shell owns the WinRT player;
                    // the core decides when. Opens PAUSED — the core resumes it
                    // together with the video preroll.
                    contract::CoreEffect::StartVideoAudio {
                        initial_track,
                        input,
                        session_id,
                        muted,
                    } => {
                        self.video_audio_ready = false; // fast sampling until it opens
                        self.pending_audio_switch = None; // a switch can't outlive its session
                        self.audio_row_reported = -1;
                        self.video_audio = video_audio::VideoAudio::open(
                            &input,
                            session_id,
                            if muted { 0.0 } else { self.core.movie_gain() },
                            self.core.settings.movie_night_mode,
                            initial_track.as_ref(),
                        );
                        if self.video_audio.is_none() {
                            // No player (creation failed / platform stub): tell the
                            // session once so it degrades to silent immediately
                            // instead of waiting out the readiness timeout.
                            self.core
                                .video_audio_clock(blaze_app_core::video::AudioClockSample {
                                    session_id,
                                    state: blaze_app_core::video::AudioClockState::Failed,
                                    position: Duration::ZERO,
                                    sampled_at_monotonic: Duration::ZERO,
                                    output_latency: None,
                                    speed: None,
                                });
                        }
                    }
                    // A track (task #179): the same audio front as a film's sound, on the
                    // restricted input, paused and prerolled at `start`.
                    contract::CoreEffect::StartAudio {
                        session_id,
                        input,
                        muted: _,
                        gain,
                        start,
                    } => {
                        self.video_audio_ready = false; // fast sampling until it opens
                        self.pending_audio_switch = None;
                        self.audio_row_reported = -1;
                        self.video_audio =
                            video_audio::VideoAudio::open_track(&input, session_id, gain, start);
                        if self.video_audio.is_none() {
                            self.core
                                .video_audio_clock(blaze_app_core::video::AudioClockSample {
                                    session_id,
                                    state: blaze_app_core::video::AudioClockState::Failed,
                                    position: Duration::ZERO,
                                    sampled_at_monotonic: Duration::ZERO,
                                    output_latency: None,
                                    speed: None,
                                });
                        }
                    }
                    // Audio track selection (task #99): translate the row to the
                    // engine's currency and ask it to switch; the outcome comes back
                    // through the sample tick (`switch_result`) and only a confirmed
                    // switch toasts. `A` / `Shift+A` and the Playback ▸ Audio Track
                    // flyout both land here.
                    contract::CoreEffect::SelectAudioTrack { row } => self.select_audio_track(row),
                    contract::CoreEffect::StopVideoAudio => {
                        self.video_audio = None;
                        self.pending_audio_switch = None;
                        self.audio_row_reported = -1;
                    }
                    contract::CoreEffect::PauseVideoAudio => {
                        if let Some(a) = &self.video_audio {
                            a.pause();
                        }
                    }
                    contract::CoreEffect::ResumeVideoAudio => {
                        if let Some(a) = &self.video_audio {
                            a.resume();
                        }
                    }
                    contract::CoreEffect::SetVideoAudioMuted(muted) => {
                        if let Some(a) = &self.video_audio {
                            a.set_gain(if muted { 0.0 } else { self.core.movie_gain() });
                        }
                    }
                    contract::CoreEffect::SeekVideoAudio { position } => {
                        if let Some(a) = &self.video_audio {
                            a.seek(position);
                        }
                    }
                    contract::CoreEffect::SetPlaybackSpeed(speed) => {
                        if let Some(a) = &self.video_audio {
                            a.set_speed(speed);
                        }
                    }
                    // macOS-native video (task 79.9): on macOS the whole media pipeline is the
                    // SwiftUI host's `AVPlayer`, so these commands are emitted ONLY when the core
                    // holds a `Native` video backend — which this winit shell never constructs (it
                    // drives the Windows/Linux `VideoSession` + its separate audio player above).
                    // Matched explicitly (the no-wildcard rule) and inert here.
                    contract::CoreEffect::PlayVideo { .. }
                    | contract::CoreEffect::PlayVideoBytes { .. }
                    | contract::CoreEffect::PlayLibraryVideo { .. }
                    | contract::CoreEffect::PrepareLibraryVideo(_)
                    // The toolbar here asks when it's drawn.
                    | contract::CoreEffect::SlideProgress(_)
                    | contract::CoreEffect::PlaySampleBuffer { .. }
                    | contract::CoreEffect::RequestVideoPoster { .. }
                    | contract::CoreEffect::GrabVideoFrame { .. }
                    | contract::CoreEffect::PauseVideo { .. }
                    | contract::CoreEffect::ResumeVideo { .. }
                    | contract::CoreEffect::SeekVideoBy { .. }
                    | contract::CoreEffect::SeekVideoTo { .. }
                    | contract::CoreEffect::StepVideo { .. }
                    | contract::CoreEffect::SetVideoMuted { .. }
                    | contract::CoreEffect::StopVideo { .. } => {}
                    // The core routed a flow action (dialog / window / scan / file edit / quit) it
                    // doesn't own end-to-end yet — run the shell half.
                    contract::CoreEffect::ShellFlowAction(action) => {
                        self.perform_flow_action(action);
                    }
                    // The core's requested next wake (from the Tick handler). Stored, not applied
                    // here — `about_to_wait` mins it with the shell's dialog-repaint deadline for
                    // the event loop's control-flow.
                    contract::CoreEffect::SetWake(at) => self.requested_wake = at,
                    // Not emitted by the core today, but matched explicitly (no `_`
                    // wildcard) so a new effect variant is a compile error here rather
                    // than a silently swallowed no-op.
                    contract::CoreEffect::HideWindow => {
                        if let Some(a) = self.window.as_ref() {
                            a.set_visible(false);
                        }
                    }
                    contract::CoreEffect::TrashSound { .. } => {} // the Mac's
                    contract::CoreEffect::ReportError(msg) => self.open_message(&msg),
                }
            }
        }
        self.open_pending_dialog(event_loop);
        self.core.metrics.record("drain", t0.elapsed());
    }

    /// Open the dialog an opener method deferred (see [`App::pending_dialog`]). The one
    /// place a `DialogWindow` is created — where the shell owns the `ActiveEventLoop` — so
    /// orchestration only records *what* to open. Mirrors the old inline opens exactly.
    fn open_pending_dialog(&mut self, event_loop: &ActiveEventLoop) {
        let at_quick_sort = std::mem::take(&mut self.settings_at_quick_sort);
        let Some(req) = self.pending_dialog.take() else {
            return;
        };
        let refresh = self.core.refresh_hz();
        let parent = self.window.clone();
        match req {
            DialogRequest::Simple {
                kind,
                message,
                password_error,
                archive_optout,
                store_url,
            } => {
                let mut dlg = dialog::DialogWindow::open(
                    kind,
                    event_loop,
                    refresh,
                    &message,
                    &self.core.settings,
                    &self.core.keymap,
                    parent.as_deref(),
                );
                if kind == dialog::DialogKind::Settings && at_quick_sort {
                    if let Some(d) = dlg.as_mut() {
                        d.show_quick_sort_tab();
                    }
                }
                if let (Some(sheet), Some(d)) = (self.network_sheet.take(), dlg.as_mut()) {
                    d.seed_network(sheet);
                }
                if kind == dialog::DialogKind::GoToPage {
                    if let Some(d) = dlg.as_mut() {
                        d.seed_page(self.core.content_gen, self.core.pdf_page_count());
                    }
                }
                // Export mode's Custom… size (task #89) starts from the core's values.
                if kind == dialog::DialogKind::ExportSize {
                    if let Some(d) = dlg.as_mut() {
                        d.seed_export_size(self.core.export_size_dialog());
                    }
                }
                // The empty-archive notice (task #104) grows a "Don't show archives" checkbox.
                if archive_optout {
                    if let Some(d) = dlg.as_mut() {
                        d.enable_archive_optout();
                    }
                }
                // A missing video codec offers its Microsoft Store page.
                if let Some(url) = store_url.as_deref() {
                    if let Some(d) = dlg.as_mut() {
                        d.enable_store_link(url);
                    }
                }
                // A wrong-password retry that had to open a fresh prompt still says so.
                if !password_error.is_empty() {
                    if let Some(d) = dlg.as_mut() {
                        d.set_password_error(&password_error);
                    }
                }
                if kind == dialog::DialogKind::RenameMany {
                    self.rename_window = dlg;
                } else {
                    if let (Some(d), Some(viewer)) = (dlg.as_mut(), self.window.as_ref()) {
                        d.hold(viewer);
                    }
                    self.dialog = dlg;
                    self.network_sheet_opened();
                }
            }
            DialogRequest::Loading { message, progress } => {
                let mut dlg = dialog::DialogWindow::open(
                    dialog::DialogKind::Loading,
                    event_loop,
                    refresh,
                    &message,
                    &self.core.settings,
                    &self.core.keymap,
                    parent.as_deref(),
                );
                if let Some(d) = dlg.as_mut() {
                    d.set_progress(Some(progress));
                    d.request_redraw();
                }
                self.dialog = dlg;
            }
        }
    }

    /// Drop every RAM-backed, photo-derived cache: decoded-pixel residency, staged
    /// uploads, per-item metadata, per-image rotation overrides, and the
    /// failed/transient overlay state. Pure in-memory clears — **never a disk
    /// write** (privacy task #2). `Drop` would reclaim all of this on its own; doing
    /// it explicitly at teardown keeps the privacy guarantee auditable in one place.
    fn clear_session_state(&mut self) {
        // Abandon a still-running background scan so it stops walking on teardown.
        self.cancel_dir_scan();
        self.core.ring = ResidentRing::new(0);
        self.core.pending_uploads.clear();
        // Poster selections are viewing-derived (task #114) — wiped with the rest.
        self.core.poster_sel.reset(self.core.content_gen);
        self.core.retry.reset();
        self.core.meta_cache.clear();
        self.core.exif_cache.clear();
        // Recognized text (OCR + QR, task #45) is pixel-derived — drop it with the
        // other RAM caches, along with any scan still in flight.
        self.core.recognized_text.clear();
        self.core.text_scan = None;
        // A PDF page's own text and selection (#182): RAM only, gone with the rest.
        self.core.pdf_text.clear();
        // AI descriptions (task #44) are likewise pixel-derived — drop them + any
        // in-flight describe (privacy #2: nothing viewing-derived survives teardown).
        self.core.descriptions.clear();
        self.core.describe_scan = None;
        self.core.describe_wait = None;
        self.core.live_motion_cache.clear();
        self.core.rotations.clear();
        // Session archive passwords (session-archive-password-cache): wipe (zeroizing) at
        // teardown. Explicit, not just `Drop`, so it's auditable here with the other RAM
        // caches — and so it holds even if the process later exits without unwinding.
        self.core.clear_archive_passwords();
        // OpenSCAD builds (task #171) are derived from the designs viewed: dropped like the rest.
        blaze_decode::forget_openscad_renders();
        // A confirmed export gets a bounded chance to land rather than vanish (task #89, F11).
        self.core
            .finish_file_work_for_exit(std::time::Duration::from_secs(4));
        self.core.failed.clear();
        self.core.preview_resident.clear();
        self.core.preview_watchdog = None;
        self.core.upgrade_done.clear();
        self.core.last_upgrade_set.clear();
        self.core.undo_stack.clear();
        self.core.current = None;
        self.core.toast = None;
        self.core.wait_started = None;
        self.core.pie_finish = None;
        self.core.pie_glow_started = None;
        self.core.folder_tree_open = false;
        self.core.folder_tree_sig = None;
        self.core.folder_tree_panel = None;
        // The full archive source (a solid 7z holds its decompressed bytes) is a
        // RAM cache like the rest — drop it with them.
        self.core.archive_scope = None;
        // Drop any on-demand animation playback + in-flight decode (RAM-only — #2).
        self.core.stop_playback();
        self.core.video_resume.clear(); // after that, since it keeps the place
    }
}

impl ApplicationHandler for App {
    /// `PB_WAKE_DIAG=1`: each timed wake of the loop, how long it slept and how late it woke against what was asked. While
    /// a key is held the loop should wake each frame on time; Windows' coarse timer can make it late.
    fn new_events(&mut self, _: &ActiveEventLoop, cause: winit::event::StartCause) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("PB_WAKE_DIAG").is_some()) {
            return;
        }
        if let winit::event::StartCause::ResumeTimeReached {
            start,
            requested_resume,
        } = cause
        {
            let now = Instant::now();
            eprintln!(
                "[wake] asked {:.2}ms late {:.2}ms",
                requested_resume
                    .saturating_duration_since(start)
                    .as_secs_f64()
                    * 1e3,
                now.saturating_duration_since(requested_resume)
                    .as_secs_f64()
                    * 1e3
            );
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Stamp the injected clock (NS0 5.5) before any core method runs on this entry.
        self.core.now = Instant::now();
        if self.core.renderer.is_some() {
            return;
        }

        if let Some(hz) = event_loop
            .primary_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
        {
            let hz = hz as f64 / 1000.0;
            println!("display refresh: {hz:.2} Hz");
            if hz > 0.0 {
                self.core.frame_interval = Duration::from_secs_f64(1.0 / hz);
            }
        }

        // Create the window HIDDEN first, so decode-to-fit can target its real
        // client size and the unpainted area never shows during GPU setup; let
        // the OS size fullscreen (correct under any scale factor).
        let mut attrs = Window::default_attributes()
            .with_title(blaze_app_core::APP_NAME)
            .with_visible(false);
        if let Some(icon) = load_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }
        // The saved windowed geometry to restore on launch, if it still lands on a
        // connected monitor (#1) — used as the creation hint and re-applied after the
        // menu attaches below (so the client size accounts for the menu bar).
        let restore = if self.core.windowed {
            let rects = collect_monitor_rects(event_loop.available_monitors());
            self.core.windowed_restore(&rects)
        } else {
            None
        };
        // A window made on a monitor that another graphics adapter drives than the one Blaze draws on stays white
        // ([`render_monitor`]). So where the saved spot is on such a monitor, it's made on one of the drawing card's
        // and moves to the saved spot below, after the renderer is made, while it's still hidden.
        let start = restore.map(|g| render_monitor::start_for(g.x, g.y).unwrap_or((g.x, g.y)));
        attrs = if self.core.windowed {
            match (restore, start) {
                (Some(g), Some((x, y))) => attrs
                    .with_inner_size(PhysicalSize::new(g.w, g.h))
                    .with_position(PhysicalPosition::new(x, y)),
                _ => attrs.with_inner_size(PhysicalSize::new(1280, 800)),
            }
        } else {
            // Borderless "windowed fullscreen": a decoration-less window sized to
            // the monitor — NOT the OS fullscreen API (which triggers Windows
            // fullscreen-optimizations and the legacy basic-theme caption flash).
            let mut a = attrs.with_decorations(false);
            if let Some(mon) = event_loop.primary_monitor() {
                a = a.with_inner_size(mon.size()).with_position(mon.position());
            }
            a
        };

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );
        self.drops_arrive = drops_arrive(&window);
        // Point the window icon at the exe's multi-size .ico so the small title-bar
        // size is its purpose-rendered 16px bitmap, not a crude downscale of one
        // big image (winit's `Icon` is single-size). See apply_native_window_icon.
        #[cfg(windows)]
        apply_native_window_icon(&window);

        // Attach the windowed-mode menu bar *before* measuring the client size, so
        // the first decode-to-fit already accounts for the menu's height (no soft
        // first frame). Fullscreen stays menu-free.
        #[cfg(windows)]
        {
            // Opt the app + window into the OS dark/light theme first, so muda's
            // `Auto` renders the menu (bar + dropdowns) to match the desktop rather
            // than always-light. Must precede the menu's first paint.
            darkmode::init_app();
            if let Some(hwnd) = hwnd_of(&window) {
                darkmode::allow_for_window(hwnd);
                darkmode::keep_menu_bar_line(hwnd);
                // A slideshow waits while a menu of the window's is open (Rowan, #414).
                menu_loop::watch(hwnd);
                system_dialog::watch(hwnd);
                system_dialog::viewer_is(hwnd);
                screens::watch(hwnd);
                motion::watch(hwnd);
            }
            // What the keyboard prints, for the shortcuts' names (task #353), before anything shows one.
            self.tell_keyboard();
            self.ensure_menu();
            if self.core.windowed {
                if let (Some(menu), Some(hwnd)) = (self.menu.as_ref(), hwnd_of(&window)) {
                    // SAFETY: `hwnd` is this freshly-created window's valid handle.
                    unsafe {
                        let _ = menu.init_for_hwnd(hwnd);
                    }
                    menu_native::watch(hwnd, menu);
                    self.menu_attached = true;
                }
            }
        }

        #[cfg(target_os = "linux")]
        motion::watch(window.clone());

        self.core.viewport.scale_factor = window.scale_factor() as f32;
        let isz = window.inner_size();
        // The first photo is decoded for the size the window will have: the saved one, when it moves there below.
        let first = restore.map_or(isz, |g| PhysicalSize::new(g.w, g.h));
        self.core.viewport.width = first.width.max(1);
        self.core.viewport.height = first.height.max(1);
        self.core.fit = Some(FitBox {
            max_width: first.width.max(1),
            max_height: first.height.max(1),
        });

        // Decode the first image at the display size while the window is hidden.
        let (rgba, iw, ih, color, hdr, peak, title) = self.core.initial_image();
        window.set_title(&title);

        let mut renderer = WgpuRenderer::new(
            window.clone(),
            isz.width.max(1),
            isz.height.max(1),
            &rgba,
            iw,
            ih,
            color,
            hdr,
            peak,
        );
        // Seed the OS theme before the first frame paints, so the Appearance preference
        // resolves against the real desktop theme (#46; `None` = no OS signal → dark),
        // then apply the user's saved letterbox color for that resolved theme AND
        // retint the HUD compositor now — the empty-state open panel is rasterized
        // below, before the first present, and it must not flash the dark scheme on a
        // light desktop. (`refresh_theme` skips the letterbox: `core.renderer` isn't
        // installed yet, hence the direct set here.)
        self.core.os_dark = window.theme() != Some(winit::window::Theme::Light);
        renderer.set_letterbox(self.core.effective_letterbox());
        self.core.refresh_theme();
        // The saved spot (#1), now that the renderer is made where the window was made (see above), and the saved client
        // size with the menu bar attached (attaching it takes from the client's height). The position first: a monitor
        // with another scale resizes the window on the way, and the saved size is put back after it.
        if let Some(g) = restore {
            window.set_outer_position(PhysicalPosition::new(g.x, g.y));
            let _ = window.request_inner_size(PhysicalSize::new(g.w, g.h));
            self.core.viewport.scale_factor = window.scale_factor() as f32;
        }
        let now = window.inner_size();
        if now != isz {
            self.core.fit = Some(FitBox {
                max_width: now.width.max(1),
                max_height: now.height.max(1),
            });
            renderer.resize(now.width, now.height);
            // The real window size differs from what we decoded for, but we do NOT re-decode
            // on the event loop (task #18 finding #5): the GPU refits the first frame to the
            // corrected size, and `request_prefetch` (below) re-decodes the current item at
            // the right fit off-thread and presents it in place when ready.
        }

        // Empty launch (no folder/file given): a blank background instead of an image.
        // The egui overlay draws the Open File / Open Folder welcome (on the first tick).
        // The same while the first photo is still on its way.
        if self.core.current.is_none() {
            renderer.clear_image();
        }

        // Reserve the top strip for the in-client chrome (Linux menu bar + toolbar, task #61)
        // so even the first (hidden) frame places the photo below it — no top-edge clip on
        // reveal. No-op in fullscreen / when the toolbar is off.
        // The renderer isn't attached to the core yet. Give both the same
        // origin now so PDF hits match the page before the first resize.
        self.core.set_content_insets(self.content_insets_px());
        renderer.set_content_insets(self.core.content_insets);
        // The inset setter only stores the height. Refit the initial quad below
        // the bars with the user's saved scale mode before the window appears.
        renderer.set_view(self.core.view);

        // Present the first frame WHILE HIDDEN, then reveal — no white startup gap.
        let _ = renderer.render();
        // Screen readers' view of the panels, before the window is first shown (task #416).
        self.overlay_access = Some(access::Access::new(&window));
        window.set_visible(true);
        window.request_redraw();

        // Phase 3 engine: size the resident ring to the display and start filling
        // it. The first frame is already up via the single-image path; navigation
        // switches to the ring.
        let fit = self.core.fit.unwrap_or(FitBox {
            max_width: 1,
            max_height: 1,
        });
        let cap = ring_capacity(self.core.slot_bytes_estimate());
        self.core.ring = ResidentRing::new_with_budget(cap, RING_BUDGET_BYTES);
        renderer.reserve_ring(cap, fit.max_width, fit.max_height);
        let (ahead, behind) = window_for_capacity(cap);
        self.core.ahead = ahead;
        self.core.behind = behind;
        self.core.displayed_item = self.core.playlist.current();
        self.core.target_item = self.core.playlist.current();
        self.core.last_present = Some(Instant::now());

        // Precision-touchpad gestures (task #158), now the window exists. If Direct Manipulation
        // can't be set up the touchpad keeps arriving as wheel messages, exactly as before.
        #[cfg(windows)]
        if touchpad::enabled() {
            if let Some(hwnd) = hwnd_of(&window) {
                match touchpad::Touchpad::new(hwnd) {
                    Ok(tp) => self.touchpad = Some(tp),
                    Err(e) => eprintln!("touchpad gestures unavailable, using the wheel: {e}"),
                }
            }
        }

        self.window = Some(window);
        self.core.renderer = Some(Box::new(renderer));
        // Build the egui rich-panel overlay now the renderer (device/queue) exists: it
        // shares the renderer's device and draws the panels into an offscreen texture the
        // renderer composites over the photo (task #54 Phase 4).
        if let Some(win) = self.window.clone() {
            let size = win.inner_size();
            let dark = self.core.hud_dark;
            if let Some(dev) = self.core.renderer.as_ref().map(|r| r.device()) {
                self.egui_overlay = Some(egui_overlay::EguiOverlay::new(
                    &win,
                    dev,
                    dark,
                    size.width,
                    size.height,
                    self.overlay_access.take(),
                ));
            }
        }
        // Re-run the theme application now that the renderer lives in the core (the
        // early call above retinted the HUD; this one lands the letterbox through the
        // core-owned path), and push the Appearance preference onto the OS chrome
        // (title bar + menu) — a pinned Light/Dark must match from the first frame.
        self.core.refresh_theme();
        self.apply_chrome_theme();
        self.apply_accent();
        // Live OS-accent updates: re-resolve the chrome accent when the user changes their
        // system accent color, no restart needed (Windows; a no-op elsewhere). Subscribe once.
        if self.accent_watcher.is_none() {
            if let Some(w) = self.window.clone() {
                self.accent_watcher = accent::watch_system_accent(w);
            }
        }
        self.core.request_prefetch();

        // Now that the window + engine are live, kick off any launch we deferred (an archive
        // or a folder scan): a big .7z loads behind the spinner, a folder streams in (window
        // shows first), and an encrypted / failed open can use the egui dialogs (a synchronous
        // launch resolve, before the event loop, could do none of these).
        if let Some((paths, recursive)) = self.pending_launch.take() {
            self.core.launching = false; // the deferred launch is firing now
            self.core.open_paths(paths, recursive);
        } else {
            self.core.started_with_nothing();
        }
        // Run the launch effects (BeginArchiveOpen / BeginDirScan) now rather than leaving
        // them queued for the first `about_to_wait` — the worker exists before the first
        // Tick/polls run instead of one turn later.
        self.drain_effects(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // Stamp the injected clock once per event (NS0 5.5); the core reads `self.core.now`.
        self.core.now = Instant::now();
        // Drop focus-gain key replays before any routing, so one check covers the viewer, the
        // dialog's egui, and the keybinding capture (see `is_focus_replay_press`).
        if let WindowEvent::KeyboardInput {
            event: KeyEvent { state, .. },
            is_synthetic,
            ..
        } = &event
        {
            if is_focus_replay_press(*is_synthetic, *state) {
                return;
            }
        }
        // Clicked or typed behind the Open dialog.
        #[cfg(not(windows))]
        if save_dialog::behind::is_from(&event) {
            return;
        }
        // Events for our egui dialog window go to egui, not the photo viewer.
        if self.dialog.as_ref().map(|d| d.id()) == Some(id) {
            self.dialog_event(event);
            self.drain_effects(event_loop);
            return;
        }
        // And the rename window's to it: its keys never reach the viewer (task #369).
        if self.rename_window.as_ref().map(|d| d.id()) == Some(id) {
            self.rename_window_event(event);
            self.drain_effects(event_loop);
            return;
        }
        // Anything that is neither the dialog nor the main window is a **stale** window's
        // trailing event, and must not be mistaken for the viewer's. The check above is
        // negative-only, so without this positive guard those events fall through and are
        // applied to the main window — including a `Resized`, which then drives
        // `resize_overlay` + `handle_resized` at the *dialog's* ~500x250 size.
        //
        // Opening an **encrypted archive** hits this every time: the flow opens a Loading
        // dialog window, then replaces it with the Password one (`open_pending_dialog`'s
        // `self.dialog = dlg` drops the old window). Events already queued for the dropped
        // Loading window arrive after `self.dialog` points at its successor, so they no
        // longer match — and its 500x250 `Resized` shrank the egui overlay target. The photo
        // healed on the next tick (`heal_surface_if_dropped`), but the overlay stayed small
        // and `blaze-render`'s 1:1 fullscreen-triangle compositor stretched it across the whole
        // viewport: the ~10x, aspect-distorted toolbar.
        if let Some(main) = self.window.as_ref() {
            if main.id() != id {
                self.drain_effects(event_loop);
                return;
            }
        }
        // Behind a question nothing happens to the photos. On Windows no click comes here then.
        if let Some(asking) = self.dialog.as_ref().filter(|d| d.kind().asks()) {
            let then = waits::waits_for(&event);
            if then == waits::Then::ShowQuestion {
                asking.focus();
            }
            if then != waits::Then::AsEver {
                self.drain_effects(event_loop);
                return;
            }
        }
        // A layout changed meanwhile (Win+Space) is noticed before the next key counts, or when the window comes back.
        #[cfg(windows)]
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::Focused(true)
        ) {
            self.tell_keyboard();
        }
        // The key a press or release counts as, decided once (task #343): with Ctrl, the letter
        // the key prints, so Ctrl + the French A is Select All. AltGr typing a character in the
        // search field is the field's, not a shortcut.
        let (key_code, alt_gr) = match &event {
            WindowEvent::KeyboardInput { event: ke, .. } => {
                // It can come up as another key when the keyboard was switched meanwhile.
                let is_it = ke.logical_key == Key::Named(NamedKey::AltGraph);
                if is_it || ke.physical_key == PhysicalKey::Code(KeyCode::AltRight) {
                    self.alt_graph = is_it && ke.state == ElementState::Pressed;
                }
                let (typed, printed) = (ke.text.as_deref(), blaze_key_winit::printed(ke));
                let alt_gr = search_keys::types_with_alt_gr(self.core.mods, typed, printed)
                    || self.alt_graph && search_keys::may_type(&ke.logical_key);
                let ctrl = self.core.mods.ctrl;
                let code = blaze_key_winit::shortcut_code(&mut self.pressed_keys, ke, ctrl);
                (code, alt_gr)
            }
            _ => (None, false),
        };
        // winit on Windows sends no CursorMoved when the pointer comes back to where it last moved,
        // which is what happens when a native menu closes (task #286). egui forgot the pointer at
        // CursorLeft, so a click on a panel there hit nothing until the mouse moved. Say where it
        // is. If it came back somewhere else, winit's own CursorMoved follows at once.
        #[cfg(windows)]
        if let WindowEvent::CursorEntered { device_id } = &event {
            if let Some(position) = self.last_cursor_moved {
                let device_id = *device_id;
                self.window_event(
                    event_loop,
                    id,
                    WindowEvent::CursorMoved {
                        device_id,
                        position,
                    },
                );
            }
        }
        if let WindowEvent::CursorMoved { position, .. } = &event {
            self.last_cursor_moved = Some(*position);
        }
        if self.unseen.before(&event) {
            self.panels_catch_up();
        }
        // A click in Browse's native pane waits in its queue for the app's next turn; a key pressed after it goes after it,
        // or Enter would open what was chosen before the click (task #260).
        #[cfg(windows)]
        if matches!(event, WindowEvent::KeyboardInput { .. }) && self.browse_native.is_some() {
            self.browse_events();
        }
        if self.browse_edge_event(&event) {
            self.core.pointer_activity();
            self.drain_effects(event_loop);
            return;
        }
        // A click anywhere in the window takes the keyboard from a field of the native pane: the address field closes.
        #[cfg(windows)]
        if self.browse_native.is_some()
            && matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            )
        {
            browse_native::click_beside();
        }
        // A click in the viewer's half gives it the keys again (task #260), and only one there: not on the toolbar, whose
        // buttons decide for themselves (`browse_gives_way_to`). The trash button deleted the
        // photo on screen while rows were selected in Browse, as the keys had gone before its command came (Armin).
        if matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
        ) {
            #[cfg(windows)]
            let native = self.browse_native.is_some();
            #[cfg(not(windows))]
            let native = false;
            let pane = if native {
                PressPane::Native
            } else if browse_pane::kind() == Some(browse_pane::Kind::Egui)
                && self.core.browse_on_screen()
            {
                PressPane::Egui {
                    right: f64::from(self.browse_width_px()),
                }
            } else {
                PressPane::None
            };
            let on_popup = self.last_pointer.is_some_and(|(x, y)| {
                (self.egui_overlay.as_ref()).is_some_and(|o| o.is_over_popup(x, y))
            });
            // The card of the selected file is the list's: its button opens that file.
            let card = egui::Id::new(panels_ui::other_card::AREA);
            let on_card = self.core.other_card_path().is_some()
                && self.last_pointer.is_some_and(|(x, y)| {
                    (self.egui_overlay.as_ref()).is_some_and(|o| o.is_over(card, x, y))
                });
            let on_popup = on_popup || on_card;
            let top = f64::from(self.core.content_insets.top);
            if press_gives_the_photo_keys(self.last_pointer, top, on_popup, pane) {
                self.core.browse_take_keys(false);
            }
        }
        // Reset before egui can consume input over the playback bar.
        if matches!(
            &event,
            WindowEvent::CursorEntered { .. }
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::Touch(..)
                | WindowEvent::Focused(_)
        ) {
            self.core.pointer_activity();
        }
        self.switch_hears(&event);
        // Feed the egui rich-panel overlay the events it needs. Two classes:
        //   • pointer/scroll — only while a panel is open, and if egui takes it (the
        //     pointer is over a panel) we swallow it so it interacts with the panel
        //     instead of panning/zooming the photo;
        //   • DPI/size changes — always, so egui's `pixels_per_point` + screen rect track
        //     a monitor move (its own offscreen target is resized separately below).
        // Keyboard is deliberately NOT routed to egui: nav keys, panel hotkeys, and
        // Esc-quits stay with the app, and the held-key KeyUp net must never be swallowed
        // (a stuck blaze is the worst bug here). Panels have no inline text inputs (ADR-023),
        // so egui needs no keyboard focus.
        let panel_open = self.overlay_panel_visible();
        let mut overlay_consumed = false;
        // Whether a touch contact landed on panel chrome. Decided *geometrically* rather
        // than from egui's `consumed`, which is unreliable for a first touch: touch has no
        // hover, so egui only learns the position at the press while `wants_pointer_input`
        // is still answering from the previous frame's layout.
        let mut touch_over_panel = false;
        let browse_filter_typing = self.browse_filter_typing();
        if let (Some(ov), Some(win)) = (self.egui_overlay.as_mut(), self.window.clone()) {
            let pointer = matches!(
                &event,
                WindowEvent::CursorMoved { .. }
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::Touch(..)
            );
            let track = overlay_tracks(&event);
            // Typing in the transcript's search field (task #293, the exception to ADR-023): the presses
            // that are the field's, every release (so egui's own key state stays right; the core gets
            // them too, below), and the input method's text.
            let browse_typing = browse_filter_typing
                && matches!(
                    &event,
                    WindowEvent::KeyboardInput { .. }
                        | WindowEvent::Ime(_)
                        | WindowEvent::ModifiersChanged(_)
                );
            let typing = browse_typing
                || (self.search.focused || self.text_find.focused)
                    && match &event {
                        WindowEvent::KeyboardInput {
                            event: KeyEvent { state, .. },
                            ..
                        } => key_code.is_some_and(|code| {
                            // Esc closes the one for a text at once.
                            let has_text = self.text_find.focused || !self.search.text.is_empty();
                            let mods = search_keys::chord_mods(self.core.mods, alt_gr);
                            let pressed = *state == ElementState::Pressed;
                            !pressed
                                || search_keys::route(true, code, mods.ctrl, mods.alt, has_text)
                                    == search_keys::SearchKey::Field
                        }),
                        WindowEvent::Ime(_) | WindowEvent::ModifiersChanged(_) => true,
                        _ => false,
                    };
            if typing {
                let resp = ov.on_window_event(&win, &event);
                if resp.repaint {
                    self.overlay_dirty = true;
                }
            }
            if (panel_open && pointer) || track {
                let resp = ov.on_window_event(&win, &event);
                self.unseen.hears(&event);
                if resp.repaint {
                    self.overlay_dirty = true;
                }
                overlay_consumed = panel_open
                    && pointer
                    && ov.owns_mouse(
                        resp.consumed,
                        matches!(
                            &event,
                            WindowEvent::MouseInput {
                                state: ElementState::Pressed,
                                ..
                            }
                        ),
                        self.last_pointer,
                        self.core.content_insets.top,
                    );
            }
            // Track the live pointer + whether it's over a panel (exact, lag-free), so the
            // shell's `resolve_cursor` flips ownership the instant the pointer crosses the pane
            // edge from the photo side — not a render later. Deriving this from egui's stored
            // (one-frame-late) pointer was the right-to-left edge flicker.
            // Browse drawn with egui is a background area, which the overlay's own test leaves out: whatever's over it is
            // Browse's, never the photo's (task #260).
            let browse_edge = if browse_pane::kind() == Some(browse_pane::Kind::Egui)
                && self.core.browse_on_screen()
            {
                f64::from(self.core.content_insets.left)
            } else {
                0.0
            };
            let over_browse =
                |x: f64, y: f64| x < browse_edge && y >= f64::from(self.core.content_insets.top);
            if panel_open && pointer && !matches!(&event, WindowEvent::Touch(..)) {
                let at = match &event {
                    WindowEvent::CursorMoved { position, .. } => Some((position.x, position.y)),
                    WindowEvent::CursorLeft { .. } => None,
                    _ => self.last_pointer,
                };
                overlay_consumed |= at.is_some_and(|(x, y)| over_browse(x, y));
            }
            match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    self.last_pointer = Some((position.x, position.y));
                    self.pointer_over_panel = panel_open
                        && (ov.physical_point_over_area(position.x, position.y)
                            || over_browse(position.x, position.y));
                }
                WindowEvent::CursorLeft { .. } => {
                    self.pointer_over_panel = false;
                    self.last_pointer = None;
                }
                // Touch gets the same exact, lag-free hit-test. This also keeps
                // `resolve_cursor` honest, which until now only ever heard about the mouse.
                WindowEvent::Touch(t) => {
                    let over = panel_open
                        && (ov.physical_point_over_area(t.location.x, t.location.y)
                            || over_browse(t.location.x, t.location.y));
                    self.last_pointer = Some((t.location.x, t.location.y));
                    self.pointer_over_panel = over;
                    touch_over_panel = over;
                }
                _ => {}
            }
        }
        // While the mouse selects text or holds its scroll bar, it's the text's wherever it goes.
        if self.text_page.as_ref().is_some_and(|p| p.is_held()) {
            match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    self.text_moved(position.x, position.y);
                    self.drain_effects(event_loop);
                    return;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => {
                    self.text_button(false);
                }
                _ => {}
            }
        }
        // Touch deliberately never takes this early return. The recognizer in the
        // `WindowEvent::Touch` arm must observe *every* phase of *every* contact or its
        // contact list goes stale: a swallowed `Ended` leaves a phantom finger down, and
        // the next real finger then reads as a *second* contact — i.e. a pinch. That is
        // exactly the "opening the thumbnail strip makes a one-finger swipe zoom, then
        // kills touch entirely" bug. Ownership is decided once, at `Started`, and
        // remembered per contact id in `TouchState::overlay_ids` instead.
        if overlay_consumed && !matches!(&event, WindowEvent::Touch(..)) {
            // A drag that began on the picture ends wherever its button comes up, a panel
            // included: a swallowed release left a text selection (or a pan) following the
            // pointer with no button held.
            if let WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } = &event
            {
                let holds = self.core.pdf_text.selecting || self.core.waveform_is_held();
                if self.core.dragging || holds {
                    self.core.set_dragging(false);
                }
            }
            // The mouse's side buttons over Browse drawn with egui (Linux): Back and Forward, as over the native pane.
            if let WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: button @ (MouseButton::Back | MouseButton::Forward),
                ..
            } = &event
            {
                let over_browse = browse_pane::kind() == Some(browse_pane::Kind::Egui)
                    && self.core.browse_on_screen()
                    && self.last_pointer.is_some_and(|(x, y)| {
                        x < f64::from(self.core.content_insets.left)
                            && y >= f64::from(self.core.content_insets.top)
                    });
                if over_browse {
                    let event = match button {
                        MouseButton::Back => browse_pane::Event::Back,
                        _ => browse_pane::Event::Forward,
                    };
                    browse_pane::apply(&mut self.core, event);
                }
            }
            self.drain_effects(event_loop);
            return;
        }
        // While a menu dropdown is open, a click egui didn't take (i.e. not on the
        // bar/dropdown/panels) closes the menu and must NOT also reach the photo
        // (drag-to-pan / tree-click) — native menus eat their closing click.
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.menu_nav.open.is_some()
            && matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            )
        {
            self.menu_nav.open = None;
            self.menu_nav.sel = None;
            self.touch_overlay();
            self.drain_effects(event_loop);
            return;
        }
        // A click on the picture gives the keys back (task #293).
        if self.types_in_a_field()
            && matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            )
        {
            self.focus_search(false);
            self.focus_finder(false);
        }
        // The key a press counts as (above), for the keyboard arm below.
        let code = key_code.unwrap_or(KeyCode::Escape);
        match event {
            WindowEvent::CloseRequested => self.begin_exit(),

            WindowEvent::Resized(size) => {
                // A minimize reports a 0×0 client area. It is not a resize to react to — doing so
                // would reconfigure + re-lay-out the overlay + draw for a window nobody can see,
                // and (see `AppCore::resize`) clamp the fit to 1×1, which flashes a solid color on
                // restore. Ignore it; the resident texture and fit survive, so restore is instant.
                if size.width == 0 || size.height == 0 {
                    self.minimized = true;
                    return;
                }
                let restored = std::mem::take(&mut self.minimized);
                // The displays changed while it was minimized, when nothing could be done about it.
                #[cfg(windows)]
                if restored && !self.core.windowed && self.looks.changed {
                    self.looks.begin(Instant::now());
                }
                // `handle_resized` resizes + re-lays-out the egui overlay first, *before* its
                // synchronous redraw, so the frame it presents composites the overlay at the
                // new size instead of stretching the previous (old-size) texture across the
                // new viewport. egui already recorded the new size from the same event above
                // (the `track` branch), so the re-layout reflows correctly.
                self.handle_resized(size.width, size.height);
                // Browse's native pane goes with the window while it's dragged to another size, as the picture does: the
                // app's own turn waits until the drag ends (the owner, 2026-12-30: "looks kind of janky").
                #[cfg(windows)]
                if self.browse_native.is_some() {
                    self.sync_browse();
                }
                // Restored at the size it had: `handle_resized` redraws only for a new fit, so
                // nothing would be presented, and the window kept the pale frame Windows shows
                // while it restores, without the toolbar, until the pointer moved (task #348).
                if restored {
                    self.overlay_dirty = true;
                    if let Some(w) = self.window.as_ref() {
                        w.request_redraw();
                    }
                }
            }

            // The window's backing scale factor changed — a move to a monitor with a
            // different DPI (a 1× display ↔ a 2× Retina one), or a live OS DPI change. Route it
            // through the same `Resized` handler at the current size + new scale: the core updates
            // the scale factor + rescales every CPU-rasterized overlay so its text stays crisp.
            // The `Resized` winit sends right after reconfigures the swapchain + re-decodes.
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.core.handle(contract::CoreEvent::Resized {
                    width: self.core.viewport.width,
                    height: self.core.viewport.height,
                    scale: scale_factor as f32,
                });
            }

            // Track the windowed position so toggling back / relaunching restores it
            // (#1). A fullscreen window's position is the monitor, not a user choice,
            // so `track_windowed_geometry` ignores it there.
            WindowEvent::Moved(_) => {
                self.track_windowed_geometry();
                if let Some(r) = self.core.renderer.as_mut() {
                    r.window_moved();
                }
            }

            WindowEvent::RedrawRequested => self.core.draw(),

            // Drag-and-drop: winit sends one event per file. Coalesce and apply on
            // the next `about_to_wait` tick (a folder browses recursively; dropped
            // photos become the playlist).
            WindowEvent::DroppedFile(path) => {
                self.pending_drops.push(path);
                // Take keyboard focus: a drop leaves the drag source (Explorer)
                // foreground, so nav keys would silently go nowhere until a click
                // (owner-reported; the macOS shell needs its own AppKit activate —
                // focus is per-shell, only the core is shared).
                if let Some(w) = self.window.as_ref() {
                    foreground::bring_forward(w, true);
                }
                self.core.effects.push(contract::CoreEffect::RequestRender);
            }

            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        state,
                        repeat,
                        text,
                        ..
                    },
                ..
            } if key_code.is_some() => match state {
                ElementState::Pressed if self.search_takes(code, alt_gr, event_loop) => {}
                // What's typed in Browse's filter is the field's (task #260).
                // Browse's own key puts it away while somebody types in its filter, too.
                ElementState::Pressed
                    if self.browse_filter_typing() && self.is_browse_chord(code) =>
                {
                    if !repeat {
                        self.core.toggle_browse();
                        self.sync_browse();
                        self.drain_effects(event_loop);
                    }
                }
                ElementState::Pressed if self.browse_filter_typing() => self.browse_redraw(),
                ElementState::Pressed => {
                    // Linux windowed menu bar: the keyboard drives the menus GTK-style —
                    // Alt+mnemonic (Alt+F → File) or F10 opens, arrows navigate, Enter
                    // activates, Esc closes the menu (instead of quitting the app). While
                    // a dropdown is open it grabs every key *press* (native menu
                    // behavior); key *releases* still flow to the core's held-key tracker
                    // below, so a blaze can never strand.
                    #[cfg(all(unix, not(target_os = "macos")))]
                    if self.menu_bar_visible() {
                        match self.menu_key(code) {
                            menu::MenuKeyOutcome::Ignored => {}
                            menu::MenuKeyOutcome::Consumed => {
                                self.touch_overlay();
                                self.drain_effects(event_loop);
                                return;
                            }
                            menu::MenuKeyOutcome::Activate(action) => {
                                self.touch_overlay();
                                self.dispatch_menu(action);
                                self.drain_effects(event_loop);
                                return;
                            }
                        }
                    }
                    if self.browse_key(code, repeat) {
                        self.drain_effects(event_loop);
                        return;
                    }
                    if code == KeyCode::Escape {
                        // Held: only its first press counts. Closing a list, a dialog or the app
                        // is one press each, and a held Esc that closed a list mustn't quit next.
                        if repeat {
                            return;
                        }
                        if self.movie_picker.take().is_some() {
                            self.overlay_dirty = true;
                            if let Some(window) = &self.window {
                                window.request_redraw();
                            }
                            return;
                        }
                        // A dialog is open but the main window kept keyboard focus:
                        // Esc dismisses the dialog (cancelling any pending confirm),
                        // never the app. (Normally the focused dialog window swallows
                        // Esc itself in `dialog_event`.)
                        if self.dialog.is_some() {
                            // The same dismissal as Esc in the dialog: the core cancels what
                            // the dialog was waiting on (a password being checked, a scan),
                            // forgets the pending prompt or confirm, and arms the quit guard.
                            let kind = self.dialog.as_ref().map(|d| d.kind());
                            self.route_dialog_outcome(DialogOutcome::Dismissed(kind));
                            self.drain_effects(event_loop);
                            return;
                        }
                        // An open popup in the overlay (the path bar's list of parent folders,
                        // an export choice) closes, as Esc closes any menu: never the app under it.
                        if self.egui_overlay.as_ref().is_some_and(|o| o.close_popup()) {
                            self.overlay_dirty = true;
                            if let Some(w) = self.window.as_ref() {
                                w.request_redraw();
                            }
                            return;
                        }
                        // Swallow a stray Esc that leaked from dismissing the file
                        // picker (open_picker); a real Esc a moment later still quits.
                        let quit = esc_quits(self.core.esc_guard_until, Instant::now());
                        self.core.esc_guard_until = None;
                        if quit {
                            // Through the keymap like any key, so a person who gave Esc to
                            // something else gets that.
                            self.core.handle(contract::CoreEvent::KeyDown {
                                key: blaze_app_core::BlazeKey::Escape,
                                mods: self.core.mods,
                                repeat,
                            });
                            self.drain_effects(event_loop);
                        }
                    } else if self.dialog.is_some() {
                        // A dialog is open but the main window kept keyboard focus — Windows
                        // often refuses to move focus to a dialog spawned in response to the
                        // very keypress that opened it (the empty-archive "no images" case:
                        // `P` opens the door, the door is empty, the Message dialog appears
                        // while `P`'s window stays focused). The dialog is *modal*, so no key
                        // may fall through to the viewer — that was the reported bug, where
                        // Enter/Space to click OK also advanced the photo. Enter/Space answer a
                        // Message dialog (its only button is OK), the same as the focused dialog
                        // window would; every other key is swallowed here rather than driving
                        // navigation. (Esc is handled above; Password/Ask/Settings need typing,
                        // which reaches them only when the dialog window actually has focus.)
                        // This only covers the main window keeping focus. When the dialog had it,
                        // the same keypress returns as a replay: see `is_focus_replay_press`.
                        let kind = self.dialog.as_ref().map(|d| d.kind());
                        let enter = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter);
                        // Not while it repeats: a held key never answers a question (Armin).
                        if kind == Some(dialog::DialogKind::Message)
                            && (enter || code == KeyCode::Space)
                            && !repeat
                        {
                            self.dialog = None;
                        }
                        // Enter is Quit there too, the default button.
                        if kind == Some(dialog::DialogKind::QuitPrompt) && enter && !repeat {
                            let remember = self.dialog.as_ref().is_some_and(|d| d.remember);
                            let quit = true;
                            self.route_dialog_outcome(DialogOutcome::QuitAnswered {
                                quit,
                                remember,
                            });
                            self.drain_effects(event_loop);
                        }
                        // Here it's Keep Browsing.
                        if kind == Some(dialog::DialogKind::LoseSelection) && enter && !repeat {
                            self.route_dialog_outcome(DialogOutcome::LoseSelectionAnswered(false));
                            self.drain_effects(event_loop);
                        }
                        // And Image Only here.
                        if kind == Some(dialog::DialogKind::CopyPrompt) && enter && !repeat {
                            let remember = self.dialog.as_ref().is_some_and(|d| d.remember);
                            self.route_dialog_outcome(DialogOutcome::CopyAnswered {
                                with_file: false,
                                remember,
                            });
                            self.drain_effects(event_loop);
                        }
                        // Anything else: swallow. A modal dialog never drives the viewer.
                    } else if blaze_key_winit::media_toggle(code, repeat) {
                        // Don't let the multi-purpose P action open a poster, a PDF
                        // or an animation when there's no video to pause or resume.
                        if self.core.media_session_id() != 0 {
                            self.core.dispatch_action(Action::PlayPause);
                        }
                    } else if let Some(key) = blaze_key_winit::from_winit(code) {
                        // Translate to a shell-neutral `CoreEvent` and let the core resolve +
                        // route it (`handle`: repeat-gate + ⌘-no-fall-through, then one-shot →
                        // `dispatch_action`, nav → hold-to-blaze, held → track, frame-step). This is
                        // the SAME entry point the macOS Swift host drives (NS0 Phase C2). Keys the
                        // keymap can't name map to `None` and are ignored. `mods` is the tracked
                        // modifier state (updated by `ModifiersChanged`).
                        // Letters typed in Browse's list go to the file with that name (task #384): the core says whether
                        // the list has taken the key, and then it's no shortcut. Its release goes on as usual.
                        let typed = text.as_deref().unwrap_or_default();
                        // What AltGr types is no shortcut of the bare key.
                        let mods = search_keys::shortcut_mods(self.core.mods, alt_gr);
                        if self.core.browse_type(key, mods, typed, repeat) {
                            self.browse_redraw();
                        } else {
                            self.core
                                .handle(contract::CoreEvent::KeyDown { key, mods, repeat });
                        }
                    }
                }
                ElementState::Released => {
                    if let Some(key) = blaze_key_winit::from_winit(code) {
                        self.core.handle(contract::CoreEvent::KeyUp { key });
                    }
                }
            },

            // OS light↔dark theme switched at runtime: re-theme the native menu so
            // it keeps matching the desktop (the window title bar is winit's), and
            // tell the core so `Appearance: System` re-resolves the HUD + letterbox
            // live (#46).
            WindowEvent::ThemeChanged(t) => {
                #[cfg(windows)]
                self.refresh_menu_theme();
                self.core.handle(contract::CoreEvent::OsThemeChanged {
                    dark: t == winit::window::Theme::Dark,
                });
                // Re-theme the egui overlay to match (its panels track the OS scheme like
                // the HUD + dialogs); the core resolves `hud_dark` from the same signal.
                let dark = self.core.hud_dark;
                if let Some(ov) = self.egui_overlay.as_mut() {
                    ov.set_theme(dark);
                }
                self.overlay_dirty = true;
            }

            // Track the modifier state for chord building (Shift+R, Ctrl+R, Alt+Enter, ⌘…).
            WindowEvent::ModifiersChanged(mods) => {
                let s = mods.state();
                self.core.mods = contract::Modifiers {
                    ctrl: s.control_key(),
                    shift: s.shift_key(),
                    alt: s.alt_key(),
                    // `super_key()` is Cmd (⌘) on macOS, the Windows key elsewhere.
                    logo: s.super_key(),
                };
                // Alt over PDF text pans instead of selecting: show it now (#182).
                self.core.refresh_cursor();
                // Holding Alt reveals the menu-bar mnemonic underlines (GTK style).
                #[cfg(all(unix, not(target_os = "macos")))]
                if self.menu_nav.alt_hint != s.alt_key() {
                    self.menu_nav.alt_hint = s.alt_key();
                    if self.menu_bar_visible() {
                        self.touch_overlay();
                    }
                }
            }

            // Back in front: files may have been put into the folder, or taken away, in Explorer meanwhile (task #260).
            // Browse reads its folder again, and the viewer's own file may be gone. Off this thread, like any reading.
            WindowEvent::Focused(true) => {
                self.core.came_to_front();
                if browse_pane::kind().is_some() && self.core.browse_on_screen() {
                    self.sync_browse();
                }
            }

            // Focus loss can swallow the key-up event; clear held keys so
            // navigation never gets stuck auto-advancing (a known winit repeat /
            // lost-key-up hazard, called out in CLAUDE.md).
            WindowEvent::Focused(false) => {
                // The search field lets go of the keys too (task #293).
                self.focus_search(false);
                // Their releases go elsewhere: a key pressed next starts afresh.
                self.pressed_keys.clear();
                self.alt_graph = false;
                self.text_lets_go();
                // The core clears the held set + gesture accumulators + any stuck drag (the
                // focus-loss release net) — same entry point the Swift host uses (NS0 Phase C2).
                self.core.handle(contract::CoreEvent::FocusLost);
            }

            // Track the pointer (anchor for pinch/wheel zoom) and, while the left
            // button is held, drag-to-pan: move the image by the cursor delta.
            WindowEvent::CursorMoved { position, .. } => {
                self.text_moved(position.x, position.y);
                self.core.handle(contract::CoreEvent::PointerMoved {
                    x: position.x as f32,
                    y: position.y as f32,
                });
            }

            // Pointer left the window: drop any folder-tree hover so it doesn't stay lit. (The
            // welcome/play-hint/scan-pill hovers are egui's now.)
            WindowEvent::CursorLeft { .. } => {
                if let Some(page) = self.text_page.as_mut() {
                    page.left();
                }
                self.core.last_cursor = None;
                self.core.update_tree_hover();
            }

            // Touchscreen contacts (Windows/Linux). winit calls `RegisterTouchWindow` on
            // every window it creates whenever the system reports a ready digitizer —
            // `platform_impl/windows/window.rs`, gated only on `SM_DIGITIZER & NID_READY`,
            // with no way to decline through winit's API. That call tells Windows "this
            // window handles touch natively", so Windows stops synthesizing mouse messages
            // for it. A finger therefore arrives *only* here, with no mouse fallback: left
            // unhandled, touch does literally nothing (it did, until now).
            //
            // `location` is already client physical pixels — the same space as
            // `CursorMoved`'s `position` — so this drives exactly the core events the mouse
            // path drives, and a tap acts on press like a left-click does.
            WindowEvent::Touch(touch) => {
                let loc = (touch.location.x, touch.location.y);
                // Deliberately `Instant::now()` and not the injected `core.now`: that
                // clock is stamped once per tick in `about_to_wait`, so after an idle
                // `ControlFlow::Wait` it can be seconds stale — which would make the very
                // first contact look like an instant long-press.
                let now = Instant::now();
                match touch.phase {
                    TouchPhase::Started => {
                        // Stale-contact net: seeing an id we already track means a previous
                        // gesture lost an `Ended` somewhere. Drop the ghost rather than
                        // build a phantom pinch on top of it.
                        if self.touch.points.iter().any(|p| p.id == touch.id)
                            || self.touch.overlay_ids.contains(&touch.id)
                        {
                            touch_diag(&format!("stale id={} reused - resetting", touch.id));
                            self.touch = TouchState::default();
                            self.core.dragging = false;
                        }
                        // Geometry is the primary test; `overlay_consumed` alone would let a
                        // first tap on a thumbnail fall through and count as a photo tap —
                        // and so, on a second one, toggle the zoom.
                        if overlay_consumed || touch_over_panel {
                            // egui took this press, so the panel owns the contact for its
                            // whole life — its moves and its lift must not reach the photo.
                            self.touch.overlay_ids.insert(touch.id);
                            touch_diag(&format!(
                                "down id={} -> overlay owns it (consumed={overlay_consumed} over_panel={touch_over_panel})",
                                touch.id
                            ));
                        } else {
                            self.touch.points.push(TouchPoint {
                                id: touch.id,
                                origin: loc,
                                pos: loc,
                            });
                            match self.touch.points.len() {
                                1 => {
                                    // A new contact takes control instantly — a photo still
                                    // drifting under a resting finger is the worst way this
                                    // can feel.
                                    self.core.cancel_pan_inertia();
                                    self.core.cancel_zoom_inertia();
                                    if let Some(page) = self.text_page.as_mut() {
                                        page.finger_down();
                                    }
                                    self.touch.on_text = self.text_is_shown();
                                    self.touch.samples.clear();
                                    self.touch.samples.push((now, loc));
                                    self.touch.started = Some(now);
                                    self.touch.slipped = false;
                                    self.touch.multi = false;
                                    self.touch.long_fired = false;
                                    self.touch.pinch_base = None;
                                    self.core.handle(contract::CoreEvent::PointerMoved {
                                        x: loc.0 as f32,
                                        y: loc.1 as f32,
                                    });
                                    // Same precedence as the left button below: a folder-tree
                                    // row wins, otherwise the contact begins a drag-to-pan.
                                    let tree = self.core.folder_tree_click();
                                    self.touch.tree_hit = tree;
                                    if !tree && !self.text_is_shown() {
                                        self.core.dragging = true;
                                        self.core.refresh_cursor();
                                    }
                                    touch_diag(&format!(
                                        "down id={} at ({:.0},{:.0}) tree_click={tree} dragging={}",
                                        touch.id, loc.0, loc.1, self.core.dragging
                                    ));
                                }
                                2 => {
                                    // A second finger makes this a pinch. Abandon the pan the
                                    // first finger started, so the photo doesn't slide out from
                                    // under the gesture while it zooms.
                                    self.touch.multi = true;
                                    self.core.dragging = false;
                                    self.core.refresh_cursor();
                                    self.touch.pinch_base = self.touch.spread();
                                    self.touch.pinch_samples.clear();
                                    if let Some(s) = self.touch.spread() {
                                        self.touch.pinch_samples.push((now, s));
                                    }
                                    touch_diag(&format!(
                                        "second finger id={} spread={:?}",
                                        touch.id, self.touch.pinch_base
                                    ));
                                }
                                n => touch_diag(&format!("contact #{n} ignored")),
                            }
                        }
                    }

                    TouchPhase::Moved if self.touch.overlay_ids.contains(&touch.id) => {
                        // Panel-owned contact: egui already received the event above.
                    }

                    TouchPhase::Moved => {
                        // Scoped so the `&mut self.touch.points` borrow ends before the
                        // `self.touch` writes below.
                        let mut slipped_now = false;
                        let mut step = (0.0, 0.0);
                        if let Some(p) = self.touch.points.iter_mut().find(|p| p.id == touch.id) {
                            step = (loc.0 - p.pos.0, loc.1 - p.pos.1);
                            p.pos = loc;
                            let dx = loc.0 - p.origin.0;
                            let dy = loc.1 - p.origin.1;
                            slipped_now = dx * dx + dy * dy >= TOUCH_SLOP_PX * TOUCH_SLOP_PX;
                        }
                        // Sample the primary contact whether or not it has cleared the slop
                        // yet, so a fast flick that starts and ends inside one window still
                        // has a history to measure.
                        if self.touch.points.first().is_some_and(|p| p.id == touch.id) {
                            self.touch.samples.push((now, loc));
                            if self.touch.samples.len() > 32 {
                                self.touch.samples.remove(0);
                            }
                        }
                        if slipped_now {
                            self.touch.slipped = true;
                        }

                        if self.fingers_are_astray() {
                            // Another file has come meanwhile, and it isn't what somebody holds.
                        } else if self.touch.multi {
                            // Sample the separation every move, not only when it clears the
                            // pinch threshold below, so the release velocity has a history
                            // even for a fast flick that never lingers.
                            if let Some(s) = self.touch.spread() {
                                self.touch.pinch_samples.push((now, s));
                                if self.touch.pinch_samples.len() > 32 {
                                    self.touch.pinch_samples.remove(0);
                                }
                            }
                            // Pinch: hand the core the same relative magnification the
                            // macOS trackpad path produces, anchored at the finger
                            // midpoint so the photo zooms about the gesture, not the
                            // stale cursor.
                            if let (Some(spread), Some(base), Some(mid)) = (
                                self.touch.spread(),
                                self.touch.pinch_base,
                                self.touch.midpoint(),
                            ) {
                                let delta = spread / base - 1.0;
                                if base > 1.0 && delta.abs() >= TOUCH_PINCH_MIN_DELTA {
                                    self.touch.pinch_base = Some(spread);
                                    let text = self.text_page.as_mut();
                                    let factor = 1.0 + delta as f32;
                                    if !text.is_some_and(|p| p.pinched(&mut self.core, factor)) {
                                        self.core.handle(contract::CoreEvent::PointerMoved {
                                            x: mid.0 as f32,
                                            y: mid.1 as f32,
                                        });
                                        self.core.handle(contract::CoreEvent::Pinch {
                                            delta: delta as f32,
                                        });
                                    }
                                    touch_diag(&format!(
                                        "pinch spread={spread:.1} delta={delta:+.4}"
                                    ));
                                }
                            }
                        } else if self.touch.slipped
                            && self.touch.points.first().is_some_and(|p| p.id == touch.id)
                        {
                            let by = contract::ScrollDelta::Pixels {
                                x: step.0 as f32,
                                y: step.1 as f32,
                            };
                            let text = self.text_page.as_mut();
                            if !text.is_some_and(|p| p.scrolled(&mut self.core, by)) {
                                self.core.handle(contract::CoreEvent::PointerMoved {
                                    x: loc.0 as f32,
                                    y: loc.1 as f32,
                                });
                            }
                            touch_diag(&format!(
                                "pan to ({:.0},{:.0}) dragging={}",
                                loc.0, loc.1, self.core.dragging
                            ));
                        }
                    }

                    // `Cancelled` is the palm-rejection / gesture-stolen path: end the
                    // gesture the same way a lift does, leaving the photo where it got to.
                    TouchPhase::Ended | TouchPhase::Cancelled
                        if self.touch.overlay_ids.contains(&touch.id) =>
                    {
                        self.touch.overlay_ids.remove(&touch.id);
                        touch_diag(&format!("up id={} (overlay-owned)", touch.id));
                    }

                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        self.touch.points.retain(|p| p.id != touch.id);
                        if self.touch.points.is_empty() {
                            let held = self
                                .touch
                                .started
                                .map(|s| now.saturating_duration_since(s))
                                .unwrap_or_default();
                            // Two fingers down and up, still and quick: the same "smart
                            // magnify" intent as a trackpad two-finger double-tap, so it
                            // rides the core's existing `DoubleTap` (toggle 1:1 ↔ fit).
                            // A pan still moving when it lifted throws the photo. Pinches,
                            // long-presses and tree clicks are excluded — none of them is a
                            // throw — and the contact must actually have travelled, since a
                            // tap has no velocity worth honouring.
                            let fling = self.touch.slipped
                                && !self.touch.multi
                                && !self.touch.long_fired
                                && !self.touch.tree_hit
                                && touch.phase == TouchPhase::Ended;
                            let (vx, vy) = if fling {
                                self.touch.fling_velocity(now)
                            } else {
                                (0.0, 0.0)
                            };
                            // A pinch released while still changing scale throws the zoom.
                            // Mutually exclusive with the pan fling above (that one requires
                            // `!multi`), so at most one glide ever starts.
                            let zoom_fling = self.touch.multi
                                && !self.touch.long_fired
                                && touch.phase == TouchPhase::Ended;
                            let v_log = if zoom_fling {
                                self.touch.zoom_fling_velocity(now)
                            } else {
                                0.0
                            };
                            let two_finger_tap = self.touch.multi
                                && !self.touch.slipped
                                && !self.touch.long_fired
                                && held <= TOUCH_TWO_FINGER_TAP_MAX
                                && touch.phase == TouchPhase::Ended;
                            // One finger, still, quick, and not on a tree row: a photo
                            // tap. Two of those in quick succession and near each other
                            // are the reflex "zoom in on this" gesture, which rides the
                            // same `DoubleTap` the trackpad's smart-magnify uses.
                            let single_tap = !self.touch.multi
                                && !self.touch.slipped
                                && !self.touch.long_fired
                                && !self.touch.tree_hit
                                && held <= TOUCH_TAP_MAX
                                && touch.phase == TouchPhase::Ended;
                            let mut double_tap = false;
                            if single_tap {
                                if let Some((at, pos)) = self.last_tap {
                                    let dx = loc.0 - pos.0;
                                    let dy = loc.1 - pos.1;
                                    double_tap = now.saturating_duration_since(at)
                                        <= TOUCH_DOUBLE_TAP_GAP
                                        && dx * dx + dy * dy
                                            <= TOUCH_DOUBLE_TAP_SLOP_PX * TOUCH_DOUBLE_TAP_SLOP_PX;
                                }
                                // Consume the pair so a third tap starts fresh rather than
                                // firing a second toggle.
                                self.last_tap = if double_tap { None } else { Some((now, loc)) };
                            }
                            touch_diag(&format!(
                                "up id={} held={}ms multi={} slipped={} two_finger_tap={two_finger_tap} double_tap={double_tap}",
                                touch.id,
                                held.as_millis(),
                                self.touch.multi,
                                self.touch.slipped
                            ));
                            // Preserve panel-owned contacts across the reset: they are
                            // still down, and forgetting them would let their lift fall
                            // through to the photo path.
                            let astray = self.fingers_are_astray();
                            let keep = std::mem::take(&mut self.touch.overlay_ids);
                            self.touch = TouchState::default();
                            self.touch.overlay_ids = keep;
                            self.core.dragging = false;
                            self.core.refresh_cursor();
                            if astray {
                                touch_diag("up, over another file than it went down on");
                            } else if let Some(page) =
                                self.text_page.as_mut().filter(|p| p.is_shown())
                            {
                                // A text goes on moving, and has nothing else for fingers.
                                if fling {
                                    page.throw(vx, vy, now);
                                }
                            } else if two_finger_tap || double_tap {
                                self.core.handle(contract::CoreEvent::DoubleTap);
                            } else if fling {
                                // After `dragging = false` above, so the glide isn't
                                // cancelled by its own drag on the very next tick.
                                touch_diag(&format!("fling vx={vx:.0} vy={vy:.0} px/s"));
                                self.core.handle(contract::CoreEvent::PanFling { vx, vy });
                            } else if zoom_fling && v_log != 0.0 {
                                touch_diag(&format!("zoom fling v_log={v_log:+.2} e-folds/s"));
                                self.core.handle(contract::CoreEvent::ZoomFling { v_log });
                            }
                        } else {
                            // One finger of a pinch lifted. Don't resume panning with the
                            // survivor — re-anchor and wait for a clean gesture.
                            self.touch.pinch_base = None;
                        }
                    }
                }
            }

            // Left button toggles drag-to-pan (the cross-platform pan gesture).
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let pressed = state == ElementState::Pressed;
                if pressed {
                    // Grabbing with the mouse stops a touch glide, same as a new contact.
                    self.core.cancel_pan_inertia();
                    self.core.cancel_zoom_inertia();
                }
                // The interactive on-image controls (welcome Open buttons, play hint, scan-pill
                // Cancel) are all egui buttons handled in the overlay now — a press over any egui
                // panel is swallowed before this event by `overlay_consumed`. So here only the
                // folder-tree click and drag-to-pan remain.
                if pressed && self.core.folder_tree_click() {
                    // A folder-tree row opened a folder / a "… n more" marker paged.
                } else if self.text_button(pressed) {
                    // It selects in the text, or holds its scroll bar.
                } else {
                    // Down grabs; up may throw a 3D model (the core decides).
                    self.core.set_dragging(pressed);
                }
            }

            // The mouse's side buttons over the picture: the previous and the next photo, once per press (JD). Over Browse
            // they're Back and Forward: the native pane hears them as app commands, egui's above.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: button @ (MouseButton::Back | MouseButton::Forward),
                ..
            } => {
                // About the photo, so the photo has the keys again, as after a click on it.
                self.core.browse_take_keys(false);
                let action = match button {
                    MouseButton::Back => Action::Prev,
                    _ => Action::Next,
                };
                self.core.handle(contract::CoreEvent::MenuAction(action));
            }

            // Right button opens the photo context menu (task #41) — the common per-photo
            // commands, at the cursor. Works in the borderless fullscreen speed mode too,
            // where the menu bar is hidden. Shown on press; the core decides the item set.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                self.core.show_context_menu();
            }

            // Trackpad pinch (macOS): magnify about the cursor. `delta` is the
            // incremental magnification (+ spread to zoom in, − pinch to zoom out).
            WindowEvent::PinchGesture { delta, .. } => {
                self.core.handle(contract::CoreEvent::Pinch {
                    delta: delta as f32,
                });
            }

            // Trackpad two-finger double-tap (macOS "smart magnify"): toggle 100%,
            // sharing the keyboard's `0` / menu toggle so they can't drift.
            WindowEvent::DoubleTapGesture { .. } => {
                self.core.handle(contract::CoreEvent::DoubleTap);
            }

            // Scroll. macOS sends pixel-precise `PixelDelta` (a trackpad two-finger swipe);
            // Windows reports a real mouse wheel as `LineDelta` (and a macOS *mouse* wheel is
            // `LineDelta` too). A Windows precision touchpad's swipe and pinch don't come
            // through here: Direct Manipulation takes them (`touchpad.rs`, pumped in
            // `about_to_wait`), unless the contact started over a panel or it is turned off,
            // in which case the swipe arrives here as `LineDelta`, as it always used to. Both honor the same
            // `Scroll wheel` setting — pan by default, or zoom — with Ctrl always flipping to
            // the other action. So the setting is live on a Mac trackpad too (it used to be
            // ignored there, hard-wired to pan); the default stays Pan, and Ctrl+swipe zooms.
            WindowEvent::MouseWheel { delta, .. } => {
                // Over the native Browse pane, the wheel is its own: Windows sends it to the window with the keyboard
                // when it doesn't send it to the one under the pointer (task #260).
                #[cfg(windows)]
                if self.browse_native.is_some() && self.core.browse_on_screen() {
                    let notches = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 120.0,
                    };
                    if browse_native::wheel(notches, self.core.mods.ctrl) {
                        self.drain_effects(event_loop);
                        return;
                    }
                }
                let scroll = match delta {
                    MouseScrollDelta::PixelDelta(p) => contract::ScrollDelta::Pixels {
                        x: p.x as f32,
                        y: p.y as f32,
                    },
                    MouseScrollDelta::LineDelta(x, y) => contract::ScrollDelta::Lines { x, y },
                };
                let page = self.text_page.as_mut();
                if !page.is_some_and(|p| p.scrolled(&mut self.core, scroll)) {
                    self.core.handle(contract::CoreEvent::Scroll(scroll));
                }
            }

            _ => {}
        }
        self.drain_effects(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(not(windows))]
        save_dialog::behind::turn();
        // Stamp the injected clock once per tick (NS0 5.5): the core reads `self.core.now`
        // instead of calling `Instant::now()`, so all timing this tick is consistent.
        self.core.now = Instant::now();
        let now = self.core.now;
        #[cfg(windows)]
        self.fill_changed_screen(now);
        self.tell_menus();
        // The file on screen written over in place, which its folder's own time doesn't show: the core reads it again once
        // the writing is over. Nothing is looked at while a film or song plays: the core names no file then.
        if let Some(watch) = self.browse_watch.as_mut() {
            watch.watch_file(self.core.shown_file());
            if let Some(file) = watch.take_file() {
                self.core.shown_file_changed(&file);
            }
        }
        // Something changed in a folder Browse watches (task #362): the core gathers it and reads the folder.
        if let Some(watch) = self.browse_watch.as_ref() {
            for folder in watch.take() {
                self.core.browse_folder_changed(&folder);
            }
            // A drive came or went (a USB stick, a card): the list and the tree hear of it at once, and the sidebar's
            // drives are asked about again.
            let drives = watch.take_drives();
            if !drives.is_empty() {
                browse_places::drives_changed();
            }
            for (root, came) in drives {
                match came {
                    true => self.core.a_drive_has_come(&root),
                    false => self.core.a_drive_has_gone(&root),
                }
            }
        }
        self.network_turn();
        // A speech model downloading (task #305): its row in Settings moves on. The core's tick wakes the loop
        // for it, a few times a second.
        if self.core.speech_downloading() {
            if let Some(d) = self.dialog.as_ref() {
                d.request_redraw();
            }
        }
        // Fire a queued toast (the toolbar's delayed fullscreen "Press F to exit" hint) once its
        // delay elapses — but only if we're still in fullscreen (a quick exit within the delay
        // would make it stale). The core tick below then owns its fade via `toast_active`.
        if self
            .pending_toast
            .as_ref()
            .is_some_and(|(at, _)| now >= *at)
        {
            let (_, msg) = self.pending_toast.take().unwrap();
            if !self.core.windowed {
                self.core.show_toast(&msg);
            }
        }
        // A background download finished: tell the user once (it installs when they quit).
        if update::newly_ready() {
            self.core
                .show_toast("Update ready. It installs when you quit.");
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }
        // Keep the OS-drawn chrome (title bar, menu) on the Appearance preference;
        // no-ops unless the preference changed (e.g. a Settings save this turn).
        self.apply_chrome_theme();
        // Same for the chrome accent (System/Custom/Brand) — no-op unless the source, custom
        // color, or resolved theme changed (a Settings save, or an OS light↔dark flip). An OS
        // accent-color change (Windows `ColorValuesChanged`) isn't in the guard key, so clear it
        // to force a re-resolve of the live System accent this turn.
        if accent::take_os_accent_changed() {
            self.applied_accent = None;
        }
        self.apply_accent();
        // Less motion, as Windows' settings or a Linux desktop's can ask for it.
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(reduce) = motion::news() {
            self.core.set_reduce_motion(reduce);
        }
        // 0. Native menu-bar clicks (windowed mode). Map each id to the same action
        // the keyboard triggers and dispatch it; an unknown/foreign id is ignored.
        // Before the menu events: the folder menu (task #286) posts its pick before it returns.
        if let Some(folder) = self.folder_menu_asked.take() {
            self.show_folder_menu(folder);
        }
        while let Some(id) = menu_click() {
            // One that was chosen while the question came up.
            if self.dialog.as_ref().is_some_and(|d| d.kind().asks()) {
                self.menu_state = None;
                continue;
            }
            // A Playback ▸ Subtitle Track row (task #99) — the one menu id that isn't a
            // constant, because the rows are per-file. It carries a picker row rather than a
            // verb, so it can't go through `dispatch_menu`: `Action` is the *keyboard's*
            // fixed vocabulary, and a track pick has an argument. Same core call the Mac
            // host's `pickSubtitleTrack` and the playback bar's popover make.
            if let Some(pick) = menu::folder_pick(id.as_ref()) {
                self.folder_menu_picked(pick);
            } else if let Some(row) = menu::subtitle_track_row(id.as_ref()) {
                self.core.select_subtitle_row(row);
                self.menu_state = None;
                self.subtitle_menu_sig = None;
            } else if let Some((deck, index)) = menu::title_row(id.as_ref()) {
                self.core.play_disc_title(deck, index);
                self.title_menu_state = None;
            } else if let Some((session, index)) = menu::chapter_row(id.as_ref()) {
                self.core.jump_chapter(session, index);
                // Undo muda's optimistic checkmark until the new frame lands.
                if let Some(entry) = self.chapter_menu.rows.get(index) {
                    entry.set_checked(self.core.current_chapter() == Some(index));
                }
            } else if let Some(row) = menu::speed_row(id.as_ref()) {
                self.choose_speed(row);
                self.speed_menu_shows = None; // muda moved the tick by itself
            } else if let Some(row) = menu::audio_track_row(id.as_ref()) {
                // A Playback ▸ Audio Track row — same shape, but the tick does NOT move
                // here: the shell attempts the switch and the engine confirms it (#99);
                // the flyout re-ticks when the report lands. The sig reset is what undoes
                // muda's auto-flipped checkmark on the clicked row — without it a refused
                // switch left every clicked row checked at once (owner-hit 2026-07-17).
                self.select_audio_track(row);
                self.menu_state = None;
                self.audio_menu_sig = None;
            } else if let Some(action) = menu::action_for(id.as_ref()) {
                self.dispatch_menu(action);
                // muda auto-flips a clicked CheckMenuItem's native checkmark, which can
                // desync from the real state (e.g. clicking the already-active scale mode
                // unchecks it though nothing changed). Invalidate the cache so the refresh
                // below re-asserts the true state unconditionally.
                self.menu_state = None;
            }
        }
        // Mirror the live app state onto the whole native menu in one diffed pass — the
        // View checkmarks, Save Rotation / Stop Scanning / Undo enabled+label, and (macOS)
        // the native-fullscreen title. Cached field-by-field, so this per-tick call is a
        // no-op unless something actually changed.
        self.apply_menu_state();
        // The Playback ▸ Subtitle Track flyout's *rows* (task #99) — not state to mirror but
        // a list to rebuild, since the tracks belong to the file on screen. Its own signature
        // guard, so this is a tuple compare on all but the few ticks where the list moved.
        #[cfg(any(windows, target_os = "macos"))]
        self.refresh_subtitle_track_menu();
        self.refresh_quick_sort_menu();
        #[cfg(any(windows, target_os = "macos"))]
        self.refresh_audio_track_menu();
        self.refresh_speed_menu();
        self.refresh_text_menu();
        self.refresh_title_menu();
        self.refresh_chapter_menu();
        // 0b. Apply any files dropped on the window this burst (coalesced — winit
        // delivers one `DroppedFile` per file).
        if !self.pending_drops.is_empty() {
            let drops = std::mem::take(&mut self.pending_drops);
            self.core.open_paths(drops, None);
        }
        // 0b′. Apply any paths forwarded by a secondary launch (task #14): an Explorer
        // double-click / multi-select on an already-running Blaze Viewer. Same path as a
        // drop (`open_paths`), plus raise the window to the front — the OS gave
        // us foreground rights (AllowSetForegroundWindow on the sender) so this sticks.
        #[cfg(windows)]
        {
            // Every launch that reached us brings the window forward, restored if it was
            // minimized, including one with nothing to open: that launch has exited, so the
            // window is its only answer.
            let forwarded = single_instance::take();
            if forwarded.raise || !forwarded.paths.is_empty() {
                self.core.stay_open();
                if let Some(w) = self.window.as_ref() {
                    w.set_minimized(false);
                    foreground::bring_forward(w, true);
                }
            }
            if !forwarded.paths.is_empty() {
                println!(
                    "{}: opened {} forwarded path(s)",
                    blaze_app_core::APP_NAME,
                    forwarded.paths.len()
                );
                // A typed `--recursive` / `--no-recursive` came along, as at launch.
                self.core.open_paths(forwarded.paths, forwarded.recursive);
                self.core.effects.push(contract::CoreEffect::RequestRender);
            }
            // Taken in hand: the launches can stop waiting, and quitting now won't bring
            // Blaze back.
            single_instance::acknowledge(&forwarded.senders);
        }
        // 0c. Video audio clock bridge (task #79 phase 5): sample the player's
        // position/state into the core — the master clock while audio plays.
        // Cadence is adaptive (phase 7): FAST while the player is still opening,
        // because preroll waits on "audio ready" and a 250 ms grid would quantize
        // P → first-frame; ~4 Hz once it's up (plenty for the clock). "Fast" is 4 ms:
        // at 30 ms a Live Photo played with sound right after landing waited ~18 ms
        // longer for its first frame (task #216; p50 65 → 47 ms). It only applies
        // on the loop's own wakes while a player opens, so it adds none.
        if let Some(va) = &self.video_audio {
            // Fast while opening (preroll waits on "audio ready") and while a track
            // switch is in flight (its confirmation — tick + toast — rides this poll).
            // And while the picture waits for the sound to start at a new speed (task #201).
            let calm = self.video_audio_ready && !self.core.picture_waits_for_sound();
            let cadence = if calm && self.pending_audio_switch.is_none() {
                Duration::from_millis(250)
            } else {
                Duration::from_millis(4)
            };
            if self.video_audio_sampled_at.elapsed() >= cadence {
                self.video_audio_sampled_at = Instant::now();
                if let Some(sample) = va.sample() {
                    self.video_audio_ready = !matches!(
                        sample.state,
                        blaze_app_core::video::AudioClockState::Opening
                    );
                    // A track's length, once its engine has opened it (task #179).
                    if let Some(len) = va.duration() {
                        self.core
                            .audio_track_duration(sample.session_id.0, Some(len));
                    }
                    // It stopped before its end; the core says so once (task #179).
                    if va.ended_early() {
                        self.core.audio_track_ended_early(sample.session_id.0);
                    }
                    self.core.video_audio_clock(sample);
                }
                // Audio track selection (task #99): pick up a finished switch, and keep
                // the picker's tick pinned to what the engine is ACTUALLY decoding —
                // the mac host's `reportActiveAudioStream` rule, ported. Active first,
                // then the outcome toast, so the toast names the new track.
                let switch = self
                    .pending_audio_switch
                    .and_then(|(seq, row)| va.switch_result(seq).map(|ok| (row, ok)));
                // The engine reports its playing stream in whichever currency its
                // decoder speaks; resolve through the matching accessor. Reported
                // EVERY sample tick, never deduped: the stored id is generation-
                // scoped, and a re-probe mints a new generation — a dedupe on the
                // row number froze the tick out permanently after one (owner-hit).
                let (ff, mf) = (va.active_ff_stream(), va.active_mf_stream());
                let active_row = if ff >= 0 {
                    self.core.audio_row_for_ff_stream(ff)
                } else {
                    self.core.audio_row_for_mf_stream(mf)
                };
                if active_row != self.audio_row_reported {
                    self.audio_row_reported = active_row;
                    if std::env::var("PB_AUDIO_TRACE").is_ok() {
                        eprintln!(
                            "[blaze-audio] shell: active row -> {active_row} (ff={ff} mf={mf})"
                        );
                    }
                }
                self.core.set_active_audio_row(active_row);
                if let Some((row, ok)) = switch {
                    self.pending_audio_switch = None;
                    self.core.audio_track_switched(row, ok);
                }
            }
        }
        // 0c. Pick up a finished background archive open (.7z eager decompress) or
        // directory scan (large/nested folder walked off the event loop).
        self.poll_archive_load();
        self.poll_dir_scan();

        // Sync the core-owned mirror of the shell dialog state this tick reads: whether a chrome
        // dialog is up (the slideshow pauses under one). Synced after the polls. A dialog opened
        // later this tick (in the drain) applies next tick.
        // (`archive_loading` used to be hand-synced here too; it is now a core getter derived from
        // `archive_load` — #131 B.)
        self.core.dialog_open = self.dialog.is_some();
        self.refresh_all_label();

        // The ambient scan-count chip (below the loading pie) while a folder scan streams in.
        // A host-side overlay update, independent of the core photo tick.
        self.tick_chip();

        // Pump an open dialog's egui animation clock (immediate-mode: a combo popup / spinner /
        // hover fade only advances when a frame is requested) and surface its next repaint
        // deadline. Host-side — a second winit window + egui, which the macOS host renders
        // natively instead.
        // Both windows' next repaints: one that's due is asked for now, and the loop wakes for the soonest still to come.
        let mut dialog_wake: Option<Instant> = None;
        for d in self.dialog.iter().chain(self.rename_window.iter()) {
            match d.repaint_at() {
                Some(at) if now >= at => d.request_redraw(),
                Some(at) => dialog_wake = Some(dialog_wake.map_or(at, |w| w.min(at))),
                None => {}
            }
        }

        // Precision-touchpad gestures (task #158): step the Direct Manipulation viewport while a
        // gesture runs and feed what it produced to the core the way the Mac's trackpad does, a
        // swipe as a pixel scroll (pans a photo, turns a model) and a pinch as a pinch. Before the
        // tick, so its draw shows them. A contact starting over a panel is left to the wheel.
        #[cfg(windows)]
        if let Some(tp) = self.touchpad.as_mut() {
            tp.set_accepting(!self.pointer_over_panel);
            let core = &mut self.core;
            let mut text = self.text_page.as_mut().filter(|p| p.is_shown());
            tp.pump(now, |g| match g {
                touchpad::Gesture::Pan { dx, dy } => {
                    let by = contract::ScrollDelta::Pixels { x: dx, y: dy };
                    if !text.as_mut().is_some_and(|p| p.scrolled(core, by)) {
                        core.handle(contract::CoreEvent::Scroll(by));
                    }
                }
                touchpad::Gesture::Pinch { factor } => {
                    if !text.as_mut().is_some_and(|p| p.pinched(core, factor)) {
                        core.handle(contract::CoreEvent::Pinch {
                            delta: factor - 1.0,
                        });
                    }
                }
                touchpad::Gesture::Touch(touch) => core.handle(contract::CoreEvent::Touch(touch)),
            });
        }

        // The per-tick CORE loop (hold-to-blaze / slideshow / prefetch / animation) — the SAME
        // entry the macOS Swift host drives. It pushes `SetWake(core_wake)` (stored in
        // `self.requested_wake` by the drain below).
        self.browse_events();
        self.core.handle(contract::CoreEvent::Tick(now));

        // Execute the tick's effects (SetWake → `requested_wake`, StopLiveAudio, any
        // ShellFlowAction, redraws, …). Must run before we read `requested_wake`.
        self.drain_effects(event_loop);
        if let Some(sound) = &mut self.live_audio {
            sound.join(self.core.live_sound());
        }
        self.sync_browse();

        // If the tick's dropped-frame retry (core `redraw_pending`) is stuck because the
        // swapchain size drifted from the window, re-assert the true size so presents resume —
        // otherwise the display freezes on the last frame until a manual resize.
        self.heal_surface_if_dropped();

        // Drive the egui play hint's flash/fade (after the core tick bumped `play_hint_seq`);
        // stash this frame's pill for `render_overlay_frame` and dirty the overlay while it
        // animates.
        let hint = self.tick_play_hint(now);
        // Reuse the label while pinned. An overlay refresh (including a
        // settings edit) picks up the current Play/Pause shortcut.
        let last = self.play_hint_frame.as_ref().map(|f| (f.kind, f.alpha));
        if last != hint || (hint.is_some() && self.overlay_dirty) {
            self.play_hint_frame = hint.map(|(kind, alpha)| panels_ui::PlayHintFrame {
                kind,
                shortcut: self.core.shortcut_for(if kind == 6 {
                    Action::SkipNext
                } else {
                    Action::PlayPause
                }),
                browse: (kind == 7 && !self.core.thumbs_visible()).then(|| {
                    let episodes = self.core.disc_episode_count();
                    let label = if episodes > 0 {
                        format!("Browse {episodes} episodes")
                    } else {
                        "Browse titles".to_owned()
                    };
                    (label, self.core.shortcut_for(Action::Thumbnails))
                }),
                alpha,
            });
            self.overlay_dirty = true;
        }

        // The archive door card (task #105). The overlay is retained and only rebuilt when
        // it is dirty, so adding the card to `PanelFrame` would never make it appear, change
        // as you cross to the next archive, or clear on the way back to a photo. Signature =
        // the **presented** door's item (never the playlist cursor, which runs ahead of the
        // screen); a change on either edge — photo→door, door→door, door→photo — rebuilds.
        // Allocation-free: `door_presented` exists so this per-frame poll costs nothing.
        // The card for a file that can't be shown stands in for the photo the same way.
        // A playing song's place on its waveform (task #179). Allocation-free.
        let window_width = self.window.as_ref().map_or(0, |w| w.inner_size().width);
        let song_place = self.core.audio_bar().and_then(|b| {
            let length = b.length.filter(|l| !l.is_zero())?;
            let fraction = b.position.div_duration_f32(length).min(1.0);
            let width = self.core.waveform_frame().map_or(0.0, |f| f.width);
            let place = (fraction * width * 2.0).round() as i64;
            let knob = (fraction * window_width as f32 * 2.0).round() as i64;
            // In a long recording, half a point takes longer than a title should be late.
            // The speed, too: a paused song's bar shows a new one (task #201).
            let speed = self.core.playback_speed().to_bits();
            // A recording's words change with what's said (task #305).
            let said = self.core.transcribed_cue().map(|c| c.start);
            Some((place, knob, self.core.playing_chapter(), speed, said))
        });
        // The Transcript tab grows as it's heard, and marks the sentence being said (task #293).
        let transcript_sig = (self.core.inspector_panel_visible()
            && self.core.inspector_tab() == blaze_app_core::InspectorTab::Transcript)
            .then(|| {
                let page = &self.core.transcript_page().paragraphs;
                let last = page.last().map_or(0, |p| p.sentences.len());
                (page.len(), last, self.core.transcript_here())
            });
        // The tab closed: its field lets go of the keys.
        if transcript_sig.is_none() && self.search.focused {
            self.focus_search(false);
        }
        if transcript_sig != self.transcript_sig {
            // More was heard: look again.
            if !self.search.text.is_empty() {
                self.find_in_transcript();
            }
            self.transcript_sig = transcript_sig;
            self.overlay_dirty = true;
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }
        if song_place != self.song_place {
            self.song_place = song_place;
            self.overlay_dirty = true;
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }
        // A module's notes and levels, thirty times a second at most.
        let levels = self.core.module_levels().iter();
        let levels = levels.fold(0u64, |all, l| {
            all.wrapping_mul(131).wrapping_add((l * 32.0) as u64)
        });
        let notes_sig = self.core.module_notes().map(|n| (n.key, levels));
        // A new row at once; the level bars alone thirty times a second at most (each is a render
        // of the whole overlay).
        let row_moved = notes_sig.map(|s| s.0) != self.notes_sig.map(|s| s.0);
        let levels_due = self
            .notes_drawn_at
            .is_none_or(|t| now.saturating_duration_since(t) >= LEVELS_EVERY);
        if notes_sig != self.notes_sig && (row_moved || levels_due) {
            self.notes_sig = notes_sig;
            self.notes_drawn_at = Some(now);
            self.overlay_dirty = true;
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }
        let door_sig = (self.core.door_presented() || self.core.failure_presented())
            .then_some(self.core.displayed_item);
        if door_sig != self.door_sig {
            if door_diag() {
                eprintln!(
                    "[door-diag] shell door_sig {:?} -> {:?} (overlay_visible={} overlay_active={})",
                    self.door_sig,
                    door_sig,
                    self.overlay_visible(),
                    self.overlay_active,
                );
            }
            self.door_sig = door_sig;
            self.overlay_dirty = true;
            if let Some(w) = self.window.as_ref() {
                w.request_redraw();
            }
        }

        // Hand the tick's subtitle overlay to the wgpu presenter (task #90.5). A change
        // requests its own redraw, which matters while paused.
        self.present_subtitles();

        // A text file's page is the picture here, under all of the panels.
        let text_wake = self.update_text_page(now);

        // Drive the egui rich-panel overlay: (re)render the panels into the offscreen
        // texture when they change (or an egui animation is due) and hand it to the
        // renderer, or clear it when nothing is open. Retained — a nav frame with a static
        // panel open re-renders nothing (the hot-path contract). Returns egui's next timed
        // repaint deadline for the wake calc.
        let overlay_wake = self.update_overlay(now);

        // Own the window cursor for this tick: compose egui's hover cursor, the core's photo
        // cursor, and the live pointer's resize-zone geometry into one authoritative value
        // (single writer — the two used to fight and flicker on the resize handle).
        self.resolve_cursor();

        // One still finger resting past `TOUCH_LONG_PRESS` opens the photo context menu —
        // the touch stand-in for a right-click. It fires from here, not from an input
        // event, precisely because the defining feature of the gesture is that nothing is
        // moving: no further `WindowEvent::Touch` arrives while the finger rests. The
        // deadline joins the wake calc below so the loop wakes up to notice.
        if self.touch.long_press_due().is_some_and(|due| now >= due) {
            self.touch.long_fired = true;
            self.core.dragging = false;
            self.core.refresh_cursor();
            self.core.show_context_menu();
            touch_diag("long press -> context menu");
        }

        // Keep the display on while a video plays, after this turn's tick has settled the
        // video's state.
        self.sync_display_awake();

        // The event loop's next wake: the earliest of the core's requested wake, the shell's
        // own dialog-repaint deadline, and the overlay's egui repaint; `None` = idle.
        // What this very tick has asked for was started after the core had named its wake, such as the walk through a folder for a text that somebody stopped at. Its answer
        // would have waited for the next key or for the mouse (2027-01-02).
        let begun = self.core.work_pending();
        let begun = begun.then(|| now + self.core.frame_interval);
        let wake = [
            self.requested_wake,
            begun,
            dialog_wake,
            overlay_wake,
            text_wake,
            self.play_hint_wake,
            // The delayed fullscreen hint's fire time (already-due ones fired above).
            self.pending_toast.as_ref().map(|(at, _)| *at),
            // A resting finger's long-press deadline.
            self.touch.long_press_due(),
            #[cfg(windows)]
            self.looks.next(),
            // A running touchpad gesture: step it every frame.
            self.touchpad_wake(now),
        ]
        .into_iter()
        .flatten()
        .min();
        match wake {
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// How often a tracker module's level bars are drawn again when its rows haven't moved (task #294).
const LEVELS_EVERY: Duration = Duration::from_millis(33);

/// Map the shell-neutral [`contract::DialogKind`] the core emits (via `ShowDialog`) to the
/// shell's own [`dialog::DialogKind`] — a 1:1 mirror (NS0 5.6). The payload-carrying kinds
/// (Confirm/Message/Password/Loading/Scanning) currently reach the shell through their flow
/// paths, not `ShowDialog`, but the map is total so it stays correct as those invert.
fn shell_dialog_kind(kind: contract::DialogKind) -> Option<dialog::DialogKind> {
    match kind {
        contract::DialogKind::About => Some(dialog::DialogKind::About),
        contract::DialogKind::Settings => Some(dialog::DialogKind::Settings),
        contract::DialogKind::Confirm => Some(dialog::DialogKind::Confirm),
        contract::DialogKind::Message => Some(dialog::DialogKind::Message),
        contract::DialogKind::Password => Some(dialog::DialogKind::Password),
        contract::DialogKind::AskImage => Some(dialog::DialogKind::AskImage),
        contract::DialogKind::GoToPage => Some(dialog::DialogKind::GoToPage),
        contract::DialogKind::Loading => Some(dialog::DialogKind::Loading),
        // This shell has no Scanning window any more — the ambient pill covers the whole walk
        // (task #126). The kind stays in the *contract* because macOS still names it, but the
        // core never emits `ShowDialog(Scanning)` (its only uses are on the `Dismissed` path),
        // so there is nothing to open and nothing to map onto. `None` rather than a bogus
        // substitute: if that assumption ever stops holding, the effect is dropped visibly
        // here rather than silently opening the wrong window.
        contract::DialogKind::Scanning => None,
        // For photo libraries, which this shell doesn't open.
        contract::DialogKind::GoToDate
        | contract::DialogKind::ChooseAlbum
        | contract::DialogKind::NameAlbum => None,
        contract::DialogKind::RenameMany => Some(dialog::DialogKind::RenameMany),
        contract::DialogKind::RenameQuestion => Some(dialog::DialogKind::RenameQuestion),
        contract::DialogKind::RenameInterrupted => Some(dialog::DialogKind::RenameInterrupted),
        contract::DialogKind::NameFile => Some(dialog::DialogKind::NameFile),
        contract::DialogKind::ExportSize => Some(dialog::DialogKind::ExportSize),
        contract::DialogKind::QuitPrompt => Some(dialog::DialogKind::QuitPrompt),
        contract::DialogKind::LoseSelection => Some(dialog::DialogKind::LoseSelection),
        contract::DialogKind::CopyPrompt => Some(dialog::DialogKind::CopyPrompt),
    }
}

/// The reverse of [`shell_dialog_kind`] — the shell's [`dialog::DialogKind`] → the shell-neutral
/// [`contract::DialogKind`] the core reasons about (NS0 5.6: carried on `DialogResult::Dismissed`).
///
/// Total without a `Scanning` arm since #126 removed this shell's Scanning window: the contract
/// keeps that kind for macOS, but no winit dialog can ever be one, so none can be dismissed as one.
fn core_dialog_kind(kind: dialog::DialogKind) -> contract::DialogKind {
    match kind {
        dialog::DialogKind::About => contract::DialogKind::About,
        dialog::DialogKind::Settings => contract::DialogKind::Settings,
        dialog::DialogKind::Confirm
        | dialog::DialogKind::ConfirmTrash
        | dialog::DialogKind::DeleteTrashed => contract::DialogKind::Confirm,
        // The shell's own, which the core knows nothing of.
        dialog::DialogKind::OpenElsewhere
        | dialog::DialogKind::NetworkDrive
        | dialog::DialogKind::ConnectServer => contract::DialogKind::Message,
        dialog::DialogKind::Message => contract::DialogKind::Message,
        dialog::DialogKind::Password => contract::DialogKind::Password,
        dialog::DialogKind::AskImage => contract::DialogKind::AskImage,
        dialog::DialogKind::GoToPage => contract::DialogKind::GoToPage,
        dialog::DialogKind::Loading => contract::DialogKind::Loading,
        dialog::DialogKind::ExportSize => contract::DialogKind::ExportSize,
        dialog::DialogKind::QuitPrompt => contract::DialogKind::QuitPrompt,
        dialog::DialogKind::LoseSelection => contract::DialogKind::LoseSelection,
        dialog::DialogKind::CopyPrompt => contract::DialogKind::CopyPrompt,
        dialog::DialogKind::RenameMany => contract::DialogKind::RenameMany,
        dialog::DialogKind::RenameQuestion => contract::DialogKind::RenameQuestion,
        dialog::DialogKind::RenameInterrupted => contract::DialogKind::RenameInterrupted,
        dialog::DialogKind::NameFile => contract::DialogKind::NameFile,
    }
}

/// Visibility is applied separately in `resolve_cursor`.
fn cursor_icon(kind: contract::CursorKind) -> CursorIcon {
    match kind {
        contract::CursorKind::Default | contract::CursorKind::Hidden => CursorIcon::Default,
        contract::CursorKind::Grab => CursorIcon::Grab,
        contract::CursorKind::Grabbing => CursorIcon::Grabbing,
        contract::CursorKind::Pointer => CursorIcon::Pointer,
        contract::CursorKind::Text => CursorIcon::Text,
    }
}

/// Where Browse is, for whether a press in the main window is on the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PressPane {
    /// A window of its own: whatever the main window hears is outside it.
    Native,
    /// Drawn in the main window, up to `right` (physical pixels): a press left of that is Browse's.
    Egui { right: f64 },
    /// Not there.
    None,
}

/// Whether a press in the main window at `point` (physical pixels) is on the picture, and gives the photo the keys back
/// from Browse (task #260). So does one on a panel, a card or the playback bar over it: each new button forgot that (the owner,
/// 2027-01-02). Not above `top`, the toolbar's and the menu bar's, nor in a menu or another popup (`on_popup`): those decide for
/// themselves, and the trash button deleted the photo while rows were selected (Armin).
fn press_gives_the_photo_keys(
    point: Option<(f64, f64)>,
    top: f64,
    on_popup: bool,
    pane: PressPane,
) -> bool {
    let Some((x, y)) = point else {
        return pane == PressPane::Native;
    };
    if y < top || on_popup {
        return false;
    }
    match pane {
        PressPane::Native => true,
        PressPane::Egui { right } => x > right,
        PressPane::None => false,
    }
}

/// Map egui's desired hover cursor to the winit one, for the over-a-panel case of the shell's
/// [`App::resolve_cursor`] (the panels use a small subset — pointer-hand, resize, text). The
/// resize handles are already owned geometrically there, so `ResizeHorizontal` here is just a
/// belt-and-braces mapping; everything unrecognized falls back to the arrow.
fn egui_cursor_to_winit(c: egui::CursorIcon) -> CursorIcon {
    use egui::CursorIcon as E;
    match c {
        E::PointingHand => CursorIcon::Pointer,
        E::ResizeHorizontal | E::ResizeColumn | E::ResizeEast | E::ResizeWest => {
            CursorIcon::EwResize
        }
        E::ResizeVertical | E::ResizeRow | E::ResizeNorth | E::ResizeSouth => CursorIcon::NsResize,
        E::Text | E::VerticalText => CursorIcon::Text,
        E::Grab => CursorIcon::Grab,
        E::Grabbing => CursorIcon::Grabbing,
        E::Crosshair => CursorIcon::Crosshair,
        E::NotAllowed | E::NoDrop => CursorIcon::NotAllowed,
        E::Move => CursorIcon::Move,
        E::Progress => CursorIcon::Progress,
        E::Wait => CursorIcon::Wait,
        E::Help => CursorIcon::Help,
        _ => CursorIcon::Default,
    }
}

/// Scan `dir` for supported images, sorted by full path — a thin synchronous wrapper
/// over [`collect_images`] used by the tests. Production callers go through
/// [`resolve_source`] (which calls `collect_images` directly with a [`ScanProgress`]
/// handle, on the off-thread scan worker).
#[cfg(test)]
fn scan_images(dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    scan::collect_images(dir, recursive, scan::Shown::ALL, None, &mut paths);
    paths.sort();
    paths
}

/// Extensions advertised in the file picker's "Images" filter (a hint only — the
/// user can still switch to "All Files"). A representative subset of what we decode.
const IMAGE_FILTER_EXTS: &[&str] = &[
    "jpg",
    "jpeg",
    "jpe",
    "jfif",
    "png",
    "gif",
    "bmp",
    "tif",
    "tiff",
    "webp",
    "tga",
    "qoi",
    "jxl",
    "svg",
    "svgz",
    "heic",
    "heif",
    "avif",
    "hdr",
    "exr",
    "arw",
    "nef",
    "cr2",
    "cr3",
    "dng",
    "raf",
    "rw2",
    "orf",
    "srw",
    "pef",
    "raw", // 3D models, rendered to a still (task #151); OpenSCAD
    // designs, built by the user's OpenSCAD (task #171)
    "stl",
    "obj",
    "3mf",
    "step",
    "stp",
    "scad", // 2D CAD drawings (task #169)
    "dxf",
    "dwg",
    "lbx",  // Brother P-touch labels
    "pict", // the old Macs' pictures (task #457)
    "pct",
    #[cfg(any(
        windows,
        target_os = "macos",
        all(target_os = "linux", feature = "linux-pdf")
    ))]
    "pdf",
];

/// Video containers the library lists (task #79) — the picker offers them alongside
/// images. Mirrors `blaze_app_core::video::VideoContainer`'s recognition list.
const VIDEO_FILTER_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "mts", "m2ts",
    "bdmv", "ifo", "3gp", "3g2", "f4v", "flv", "rm", "rmvb",
];

/// On Windows, point the window's title-bar/taskbar icon at the multi-size icon
/// embedded in the .exe (`build.rs`), so each size is the purpose-rendered bitmap
/// from our `.ico` instead of Windows crudely downscaling one big image — which is
/// what winit's single-size `Icon` forces, and what mangles the 16px title-bar size.
#[cfg(windows)]
pub(crate) fn apply_native_window_icon(window: &Window) {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Shell::ExtractIconExW;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, HICON, WM_SETICON};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // ICON_SMALL = 0 (title bar), ICON_BIG = 1 (alt-tab / taskbar).
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(h) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(h.hwnd.get() as *mut core::ffi::c_void);
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let wide: Vec<u16> = exe
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut big = HICON::default();
    let mut small = HICON::default();
    unsafe {
        let n = ExtractIconExW(
            PCWSTR(wide.as_ptr()),
            0,
            Some(&mut big as *mut _),
            Some(&mut small as *mut _),
            1,
        );
        if n == 0 {
            return;
        }
        if !big.0.is_null() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG)),
                Some(LPARAM(big.0 as isize)),
            );
        }
        if !small.0.is_null() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL)),
                Some(LPARAM(small.0 as isize)),
            );
        }
    }
}

/// The window / taskbar icon, decoded from the PNG embedded in the binary
/// (downscaled to 256²). `None` if decoding fails — the app just runs with the
/// default icon. (The .exe file icon for Explorer is embedded separately by
/// `build.rs`.)
pub(crate) fn load_window_icon() -> Option<Icon> {
    const PNG: &[u8] = include_bytes!("../icons/blazeviewer.png");
    let fit = FitBox {
        max_width: 256,
        max_height: 256,
    };
    let img = decode_bytes(PNG, Some(fit), false).ok()?;
    Icon::from_rgba(img.pixels, img.width, img.height).ok()
}

/// Ask Windows to keep the display on (and the system awake) until told otherwise, or drop
/// that request. Only the calling thread's request changes.
#[cfg(windows)]
fn set_display_awake(on: bool) {
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    let flags = if on {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: sets a flag on the calling thread; no pointers.
    unsafe {
        SetThreadExecutionState(flags);
    }
}

/// Whether files dropped on this window arrive: winit has drops on Windows and X11, and not yet on Wayland (task #375).
fn drops_arrive(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().map(|h| h.as_raw());
    !matches!(handle, Ok(RawWindowHandle::Wayland(_)))
}

/// The next click in a menu: the bar's by its place, and a right-click's from muda.
fn menu_click() -> Option<muda::MenuId> {
    #[cfg(windows)]
    if let Some(id) = menu_native::next() {
        return Some(id);
    }
    muda::MenuEvent::receiver().try_recv().ok().map(|e| e.id)
}

/// The window's Win32 `HWND` as an `isize` (what muda's `init_for_hwnd` expects),
/// via the same `RawWindowHandle::Win32` path as `apply_native_window_icon`.
#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// All supported images under `root` in playlist order — the sorted image sequence the
/// streaming scan emits, collected eagerly. Used by the order-guarantee tests.
#[cfg(test)]
fn sorted_image_walk(root: &Path, recursive: bool) -> Vec<PathBuf> {
    scan::image_walker(root, recursive)
        .filter(|e| e.is_item() && scan::is_supported_image(e.path()))
        .map(|e| e.into_path())
        .collect()
}

// NOTE (task #126 step 1): `struct DirScan` lived here, field-for-field identical to the
// macOS shell's copy. Both are gone; the core owns the walk (`blaze_app_core::dir_scan`).

// NOTE (task #126 step 2): `struct ArchiveLoad` lived here, field-for-field identical to
// the macOS shell's copy. Both are gone; the core owns the open
// (`blaze_app_core::archive_open`), including the SecretString it carries.

/// The `--version` string: the crate version plus the git build id, matching the About box
/// (`env!("CARGO_PKG_VERSION")` + `option_env!("PB_BUILD_ID")`, stamped by `build.rs`).
fn cli_version() -> String {
    match option_env!("PB_BUILD_ID") {
        Some(id) => format!("{} ({id})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// Render a clap parse result (`--help` / `--version` / a usage error) and exit. With output
/// available we use clap's own formatting (stdout for help/version, stderr for errors). Without it
/// (a genuine GUI launch with no console — double-click / association) we pop a native dialog *only
/// for a real error* (`use_stderr`), so a bad flag isn't a silent failure; `--help` / `--version`
/// are pointless in a GUI, so those just exit quietly. Exit code is clap's own: 0 for help/version,
/// 2 for a usage error.
fn report_cli_error_and_exit(err: blaze_cli::clap::Error, have_output: bool) -> ! {
    let code = err.exit_code();
    if have_output {
        let _ = err.print();
    } else if err.use_stderr() {
        show_startup_message_dialog(&err.render().to_string());
    }
    std::process::exit(code);
}

/// A native modal message for the no-console startup path (a parse error or a bad path from a
/// double-click / association launch). Uses the OS dialog directly — no event loop needed yet.
fn show_startup_message_dialog(text: &str) {
    rfd::MessageDialog::new()
        .set_title(blaze_app_core::APP_NAME)
        .set_description(text)
        .set_level(rfd::MessageLevel::Warning)
        .show();
}

fn main() {
    // The PDF text helper (#182): this executable, started by the app itself to read a page's
    // text in a process of its own (`PB_PDF_TEXT=helper`). It serves its pipes and exits; nothing
    // else of the app starts, not even the updater.
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-pdf")))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--pdf-text-helper")
    {
        blaze_decode::pdf::text_helper::serve_stdio();
        return;
    }

    // Velopack's installer lifecycle hooks. They MUST run before anything else: on an install,
    // update or uninstall invocation this does its work and exits.
    update::velopack_startup();

    // A panic in the PDF text reader (#182) is a hostile file's doing and is caught there, but the
    // hook still prints its message, which can quote the file. That thread's never reach stderr:
    // no record of what was viewed. Every other panic prints as before.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() == Some("pdf-text") {
            // Best effort: a failed write here must not panic inside the hook.
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "pdf-text: a read failed and was contained"
            );
            return;
        }
        default_hook(info);
    }));

    let args: Vec<String> = std::env::args().skip(1).collect();

    // Hidden dev command: render the HUD component gallery to a PNG and exit before the event
    // loop ever starts (no window, no GPU). `--hud-gallery [out.png]` — the path is optional
    // (defaults next to the cwd). The companion of `cargo run -p blaze-ui --example gallery`, but
    // for the on-image overlay layer; see `hud_gallery.rs`.
    if let Some(i) = args
        .iter()
        .position(|a| a == "--hud-gallery" || a.starts_with("--hud-gallery="))
    {
        let out = args[i]
            .split_once('=')
            .map(|(_, v)| v.to_string())
            .or_else(|| args.get(i + 1).filter(|a| !a.starts_with('-')).cloned())
            .unwrap_or_else(|| "hud-gallery.png".to_string());
        match hud_gallery::write_sheet(Path::new(&out)) {
            Ok(()) => println!(
                "{}: wrote HUD gallery \u{2192} {out}",
                blaze_app_core::APP_NAME
            ),
            Err(e) => eprintln!("{}: HUD gallery failed: {e}", blaze_app_core::APP_NAME),
        }
        return;
    }

    // Hidden dev command: render the egui rich panels (Help / Inspector / folder tree)
    // headlessly to a PNG and exit — the egui-overlay equivalent of `--hud-gallery`, for
    // previewing the panels without a live window. `--egui-shot [out.png] [--light]
    // [--tab=details|text|describe]`. See `egui_shot.rs`.
    if let Some(i) = args
        .iter()
        .position(|a| a == "--egui-shot" || a.starts_with("--egui-shot="))
    {
        let out = args[i]
            .split_once('=')
            .map(|(_, v)| v.to_string())
            .or_else(|| args.get(i + 1).filter(|a| !a.starts_with('-')).cloned())
            .unwrap_or_else(|| "egui-shot.png".to_string());
        let dark = !args.iter().any(|a| a == "--light");
        let tab = match args.iter().find_map(|a| a.strip_prefix("--tab=")) {
            Some("text") => blaze_app_core::InspectorTab::Text,
            Some("describe") => blaze_app_core::InspectorTab::Describe,
            _ => blaze_app_core::InspectorTab::Details,
        };
        let welcome = args.iter().any(|a| a == "--welcome");
        match egui_shot::write_shot(Path::new(&out), dark, tab, welcome) {
            Ok(()) => println!(
                "{}: wrote egui panels \u{2192} {out}",
                blaze_app_core::APP_NAME
            ),
            Err(e) => eprintln!("{}: egui shot failed: {e}", blaze_app_core::APP_NAME),
        }
        return;
    }

    // Hidden dev command: render a Settings tab headlessly to a PNG and exit — the Settings
    // equivalent of `--egui-shot`. `--settings-shot [out.png] [--light]
    // [--tab=general|appearance|video|quicksort|shortcuts|about]`. See `egui_shot::write_settings_shot`.
    if let Some(i) = args
        .iter()
        .position(|a| a == "--settings-shot" || a.starts_with("--settings-shot="))
    {
        let out = args[i]
            .split_once('=')
            .map(|(_, v)| v.to_string())
            .or_else(|| args.get(i + 1).filter(|a| !a.starts_with('-')).cloned())
            .unwrap_or_else(|| "settings-shot.png".to_string());
        let dark = !args.iter().any(|a| a == "--light");
        let tab = args
            .iter()
            .find_map(|a| a.strip_prefix("--tab="))
            .unwrap_or("general");
        match egui_shot::write_settings_shot(Path::new(&out), dark, tab) {
            Ok(()) => println!(
                "{}: wrote settings \u{2192} {out}",
                blaze_app_core::APP_NAME
            ),
            Err(e) => eprintln!("{}: settings shot failed: {e}", blaze_app_core::APP_NAME),
        }
        return;
    }

    // Attach to the parent console (Windows GUI-subsystem builds) so clap's help / version /
    // error output is visible; elsewhere stdout already works. The return says whether output is
    // available (a console, pipe, or redirect) — which decides how a *real* parse error is
    // reported (stderr vs. a native dialog). Help / version never dialog.
    let have_output = win_console::attach_parent_console();

    // Parse the real CLI via the shared blaze-cli parser. Help / version / bad input all come back
    // as a clap::Error (the lib never calls process::exit); we render + exit here.
    let cli = match blaze_cli::parse_from(std::env::args_os(), &cli_version()) {
        Ok(cli) => cli,
        Err(e) => report_cli_error_and_exit(e, have_output),
    };
    let overrides = cli.to_overrides();

    // Saved preferences drive the launch defaults; the session overrides layer onto live state in
    // `apply_launch_overrides`. Window mode + recursive resolve here (pre-window): a flag wins,
    // else the saved preference. A fresh install (defaults) starts windowed.
    let startup_settings = settings::Settings::load();
    let windowed = overrides
        .windowed
        .unwrap_or_else(|| !startup_settings.start_fullscreen());
    let metrics_on = overrides.metrics;

    // Mixed strictness: a nonexistent positional path is a usage error (exit 2), reported to the
    // console when there is one, else a dialog — never a silent exit. `launch_paths()` folds in
    // the hidden `--pb-open` alias (macOS back-compat; accepted uniformly across shells).
    let launch_paths = cli.launch_paths();
    if let Some(p) = opening::first_missing(&launch_paths) {
        let msg = format!(
            "{}: no such file or folder: {}",
            blaze_app_core::APP_NAME,
            p.display()
        );
        if have_output {
            eprintln!("{msg}");
        } else {
            show_startup_message_dialog(&msg);
        }
        std::process::exit(2);
    }

    // Windows single-instance (task #14): unless `--new-window` opts out, the first launch becomes
    // the primary and every later launch (an Explorer double-click / multi-select) forwards its
    // paths to it and exits — reusing the one decode pool + VRAM ring instead of spawning a whole
    // new process per file. A secondary exits here, *before* the event loop / GPU / decode setup,
    // so the reuse costs it almost nothing. The `Primary` guard is kept alive for the process; the
    // IPC receiver is started after the event loop exists (it needs the loop's wake proxy).
    #[cfg(windows)]
    let _single_instance = if cli.new_window {
        None
    } else {
        match single_instance::elect(
            &single_instance::absolutize(&launch_paths),
            overrides.recursive,
        ) {
            // Delivered to the running instance — nothing more to do.
            single_instance::Elected::Forwarded => std::process::exit(0),
            single_instance::Elected::Primary(guard) => Some(guard),
            // No primary could be reached and the mutex never came free (after retries, task
            // #232): run standalone rather than lose the open. We don't hold the mutex, so we
            // won't act as primary either.
            single_instance::Elected::Standalone => None,
        }
    };

    // From here on it's a Blaze that stays, and not one that only hands its photo over to another (Armin, 2026-12-30: each double-click in Explorer moved folders and
    // asked for updates first). The speech models and components come out of Velopack's install folder (task #338), before anything looks for them.
    #[cfg(windows)]
    if let Some(local) = blaze_app_core::data_folders::local() {
        blaze_app_core::data_folders::move_in(&local);
    }
    // A no-op for a dev run or a build that isn't installed. A downloaded update installs on quit.
    update::start_background_check();

    // Every entry point (CLI, double-click via association, drag-drop, picker) funnels through
    // `AppCore::open_paths`. A bare launch opens the empty state (nothing is auto-opened). A folder
    // opens recursively by default, and `--recursive` / `--no-recursive` override the saved
    // preference (task #230).
    //
    // That happens once the window exists, so the viewer shows immediately: an archive loads behind
    // the spinner / dialogs, and a folder *streams* in (the first photo appears almost at once)
    // instead of blocking startup on a big tree's full walk + sort. Only several files on this
    // computer's own disk resolve now, and the window comes up with the first one of them. Another
    // drive isn't even asked what they are before then (task #322).
    let launch_paths = opening::absolute(launch_paths);
    let list = Some(&launch_paths)
        .filter(|paths| opening::all_here(paths))
        .map(|paths| opening::plan(paths.clone(), false, None))
        .filter(|plan| matches!(plan.source, Source::Explicit(_)));
    let deferred = list.is_none();
    let resolved = list.map_or_else(Resolved::empty, |plan| {
        scan::resolve_playlist(&plan.source, &plan.cursor, startup_settings.shown())
    });
    if deferred {
        println!("{}: opening…", blaze_app_core::APP_NAME);
    } else {
        println!(
            "{}: {} image(s)",
            blaze_app_core::APP_NAME,
            resolved.source.len()
        );
        if resolved.source.is_empty() {
            eprintln!(
                "(nothing to view - drop a file or folder on the window, or press O to open)"
            );
        }
    }

    // Where the window stands still (task #403), with PB_STALL_DIAG=1: from the window's thread, which it watches.
    stall_watch::start();
    let event_loop = build_event_loop().expect("create event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    // As the primary, start the single-instance IPC receiver (task #14): a message-only window
    // that hands forwarded paths to the app. It wakes the (Wait-blocked) loop via the proxy;
    // `about_to_wait` then drains the inbox. `send_event(())` is only a wake — the payload is `()`.
    #[cfg(windows)]
    if _single_instance.is_some() {
        let proxy = event_loop.create_proxy();
        single_instance::serve(move || {
            let _ = proxy.send_event(());
        });
    }

    let metrics = if metrics_on {
        METRICS_ON_FLAG.store(true, std::sync::atomic::Ordering::Relaxed);
        StageTimes::enabled()
    } else {
        StageTimes::disabled()
    };
    let mut app = App::new(
        windowed,
        resolved.root,
        resolved.source,
        resolved.start,
        resolved.recursive,
        resolved.scan_root,
        metrics,
        startup_settings,
        &overrides,
    );
    // This shell has the dialog for renaming many files (task #369), and its questions.
    app.core.rename_many.has_dialog = true;
    app.core.rename_many.has_window = true;
    // And it draws text files as a layer over the photo (task #173).
    app.core.lays_text_pages();
    app.core.draws_text_pages();
    // New files show up in Browse by themselves (task #362): the watch thread wakes the loop, which takes them.
    let proxy = event_loop.create_proxy();
    app.browse_watch = browse_watch::Watcher::start(move || {
        let _ = proxy.send_event(());
    });
    let proxy = std::sync::Mutex::new(event_loop.create_proxy());
    app.wake = std::sync::Arc::new(move || {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(());
        }
    });
    // The drives' kinds and names are asked on a thread (task #403), which wakes the loop when it knows them.
    let proxy = std::sync::Mutex::new(event_loop.create_proxy());
    browse_places::wake_with(move || {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(());
        }
    });
    // Hand the deferred open (archive or folder scan) to the app; `resumed` fires it once
    // the window and engine are up.
    if deferred {
        app.queue_launch(launch_paths, overrides.recursive);
    } else {
        // The files were resolved here and the core built around them: tell the selection which
        // folder it's in, or its first change of deck would take it for another folder.
        app.core.launch_deck_arrived();
    }
    if let Err(e) = event_loop.run_app(&mut app) {
        // On WSLg / remote / software displays the Wayland (or X11) connection can be reset
        // out from under winit ("Connection reset by peer"); `run_app` then returns
        // `ExitFailure` with nothing left to drive. Don't `.expect()` — panicking here
        // unwinds and drops the GPU + windowing resources on the now-dead connection, which
        // segfaults (core dump). Exit hard instead: skip the destructors (there's no live
        // connection to release them against) and report cleanly.
        eprintln!(
            "{}: display connection lost — exiting ({e:?})",
            blaze_app_core::APP_NAME
        );
        std::process::exit(1);
    }

    let report = app.core.metrics.report();
    if !report.is_empty() {
        let mut d = POOL_DECODE_MS.lock().unwrap().clone();
        let times: Vec<f64> = d.iter().map(|(ms, _)| *ms).collect();
        let p = blaze_app_core::metrics::percentiles(&times, &[50.0, 95.0, 99.0]);
        println!(
            "\npool decode (under load): n={} p50={:.1} p95={:.1} p99={:.1} ms",
            d.len(),
            p[0],
            p[1],
            p[2]
        );
        d.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        println!("slowest decodes:");
        for (ms, tag) in d.iter().take(8) {
            println!("  {ms:>7.1} ms  {tag}");
        }
        print!("\n{report}");
    }
}

/// Window events the egui overlay always sees, panel or not. Focus is one of them, so a
/// pinned movie bar or an open track picker repaints when the window loses or regains it.
fn overlay_tracks(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Resized(..) | WindowEvent::Focused(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn focus_changes_reach_the_egui_overlay() {
        assert!(overlay_tracks(&WindowEvent::Focused(true)));
        assert!(overlay_tracks(&WindowEvent::Focused(false)));
        assert!(!overlay_tracks(&WindowEvent::CloseRequested));
    }
    // Pure helpers now live in blaze-app-core::engine / blaze-decode; imported here (not at the
    // crate root) so the bin build doesn't see them as unused after the NS0 Phase B move.
    use blaze_app_core::engine::{is_exif_blob, point_in_rect, scale_alpha};
    use blaze_app_core::Toast;
    use blaze_decode::read_exif_fields;
    use blaze_render::ScaleMode;
    use blaze_source::FsSource;

    #[test]
    fn exif_blob_filters_makernote_and_oversized() {
        assert!(is_exif_blob("MakerNote", "0x4170706c..."));
        assert!(is_exif_blob("Padding", ""));
        assert!(is_exif_blob("Whatever", &"x".repeat(257))); // oversized → binary
        assert!(!is_exif_blob(
            "LensModel",
            "iPhone 11 Pro Max back triple camera"
        ));
        assert!(!is_exif_blob("Make", "Apple"));
    }

    #[test]
    fn resolve_explicit_filters_unsupported_and_keeps_order() {
        let src = Source::Explicit(vec![
            PathBuf::from("/p/a.jpg"),
            PathBuf::from("/p/notes.xyz"),
            PathBuf::from("/p/b.png"),
        ]);
        let (paths, root, scan_root, recursive) =
            scan::resolve_source(&src, scan::Shown::ALL, None);
        assert_eq!(
            paths,
            vec![PathBuf::from("/p/a.jpg"), PathBuf::from("/p/b.png")]
        );
        assert_eq!(root, PathBuf::from("/p"));
        assert_eq!(scan_root, None);
        assert!(!recursive);
    }

    /// A recursive scan descends nested subfolders and collects every supported image
    /// (sorted), skipping non-images; a flat scan stops at the immediate children. The
    /// basic contract the off-thread walker must keep.
    #[test]
    fn recursive_scan_walks_nested_subfolders() {
        let dir = std::env::temp_dir().join(format!("blaze_scan_nested_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b/c")).expect("mkdir tree");
        for rel in [
            "top.jpg",
            "a/one.png",
            "a/b/two.webp",
            "a/b/c/three.gif",
            "a/notes.xyz",
        ] {
            fs::write(dir.join(rel), b"x").expect("seed");
        }

        let flat = scan_images(&dir, false);
        assert_eq!(
            flat,
            vec![dir.join("top.jpg")],
            "a flat scan lists only the immediate children"
        );

        let deep = scan_images(&dir, true);
        assert_eq!(
            deep,
            vec![
                dir.join("a/b/c/three.gif"),
                dir.join("a/b/two.webp"),
                dir.join("a/one.png"),
                dir.join("top.jpg"),
            ],
            "a recursive scan finds every image (sorted), ignoring the .xyz"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// The streaming walk must yield images in the **exact** order the full-walk-then-
    /// `sort_by(path_cmp)` produces — so showing photos before the scan finishes never
    /// reorders the playlist. Pins the boundary cases: **files before subfolders** (a root
    /// `a.jpg` / `z.jpg` before subfolder `a/b.jpg` / `a_subdir/x.jpg`), and `img2` before `img10`.
    #[test]
    fn streaming_walk_order_matches_paths_sort() {
        let dir = std::env::temp_dir().join(format!("blaze_stream_order_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).expect("mkdir a");
        fs::create_dir_all(dir.join("a_subdir")).expect("mkdir a_subdir");
        let images = [
            "z.jpg",
            "a.jpg",
            "img2.jpg",
            "img10.jpg",
            "a/b.jpg",
            "a_subdir/x.jpg",
        ];
        for rel in images {
            fs::write(dir.join(rel), b"x").expect("seed");
        }
        fs::write(dir.join("notes.xyz"), b"x").expect("seed"); // non-image, must be skipped

        let got = sorted_image_walk(&dir, true);

        // Expected = exactly the images, in the deck's canonical order (`path_cmp`:
        // files before folders, numbers by value).
        let mut expected: Vec<PathBuf> = images.iter().map(|r| dir.join(r)).collect();
        expected.sort_by(|a, b| scan::path_cmp(a, b));
        assert_eq!(
            got, expected,
            "streaming walk order must equal the deck sort (path_cmp), skipping the .xyz"
        );
        // Spell out the load-bearing boundary: a folder's own photos come before anything in
        // its subfolders — so the root files `a.jpg` / `z.jpg` precede the subfolder photos.
        let pos = |rel: &str| got.iter().position(|p| p == &dir.join(rel)).unwrap();
        assert!(
            pos("a.jpg") < pos("a/b.jpg"),
            "root a.jpg before subfolder a/b.jpg"
        );
        assert!(
            pos("z.jpg") < pos("a_subdir/x.jpg"),
            "root z.jpg before subfolder a_subdir/x.jpg"
        );
        assert!(pos("img2.jpg") < pos("img10.jpg"), "numbers by value");

        let _ = fs::remove_dir_all(&dir);
    }

    /// THE regression for the reported crash: a directory symlink pointing back at an
    /// ancestor (the kind that riddles macOS's `~/Library`) must NOT send the recursive
    /// walk into an infinite loop. The old hand-rolled recursion would have looped →
    /// stack overflow → uncatchable abort; walkdir doesn't follow symlinks, so the walk
    /// terminates and returns only the real images.
    #[cfg(unix)]
    #[test]
    fn recursive_scan_does_not_follow_symlink_cycle() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("blaze_scan_cycle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).expect("mkdir");
        fs::write(dir.join("real.jpg"), b"x").expect("seed");
        fs::write(dir.join("sub/inner.png"), b"x").expect("seed");
        // A self-referential cycle: dir/sub/loop -> dir. Following it would recurse forever.
        symlink(&dir, dir.join("sub/loop")).expect("symlink");

        let images = scan_images(&dir, true);
        assert_eq!(
            images,
            vec![dir.join("real.jpg"), dir.join("sub/inner.png")],
            "the walk terminates and returns the real images, never the symlinked re-entry"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// A pre-cancelled scan stops immediately and gathers nothing — proving the cancel
    /// flag a superseding open (and the Scanning dialog's Cancel) relies on actually
    /// short-circuits the walk.
    #[test]
    fn scan_honors_cancel_flag() {
        let dir = std::env::temp_dir().join(format!("blaze_scan_cancel_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).expect("mkdir");
        for rel in ["a.jpg", "a/b.png"] {
            fs::write(dir.join(rel), b"x").expect("seed");
        }

        let progress = ScanProgress::new();
        progress.request_cancel();
        let mut out = Vec::new();
        scan::collect_images(&dir, true, scan::Shown::ALL, Some(&progress), &mut out);
        assert!(out.is_empty(), "a pre-cancelled scan collects nothing");

        let _ = fs::remove_dir_all(&dir);
    }

    /// A live scan publishes its progress: the count matches the images gathered and the
    /// current folder gets set — what the Scanning dialog reads to show real motion.
    #[test]
    fn scan_reports_progress_count_and_current_folder() {
        let dir = std::env::temp_dir().join(format!("blaze_scan_progress_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).expect("mkdir");
        for rel in ["a.jpg", "b.png", "sub/c.webp", "notes.xyz"] {
            fs::write(dir.join(rel), b"x").expect("seed");
        }

        let progress = ScanProgress::new();
        let mut out = Vec::new();
        scan::collect_images(&dir, true, scan::Shown::ALL, Some(&progress), &mut out);

        assert_eq!(out.len(), 3, "three supported images (the .xyz is skipped)");
        assert_eq!(
            progress.found(),
            out.len(),
            "the published count matches the images gathered"
        );
        assert!(
            !progress.current().is_empty(),
            "the current folder is published during the walk"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rel_display_strips_root_then_falls_back_to_name() {
        let root = Path::new("/photos/Library");
        // A descendant shows its path relative to the root.
        assert_eq!(
            scan::rel_display(Path::new("/photos/Library/2024/Iceland"), root),
            Path::new("2024/Iceland").display().to_string()
        );
        // The root itself (empty relative) falls back to the root's own folder name.
        assert_eq!(scan::rel_display(root, root), "Library");
    }

    #[test]
    fn point_in_rect_hit_tests_the_chip() {
        let rect = [100.0, 50.0, 200.0, 80.0]; // x0,y0,x1,y1
        assert!(point_in_rect(rect, 150.0, 65.0), "inside");
        assert!(
            point_in_rect(rect, 100.0, 50.0),
            "top-left corner is inclusive"
        );
        assert!(
            point_in_rect(rect, 200.0, 80.0),
            "bottom-right corner is inclusive"
        );
        assert!(!point_in_rect(rect, 99.0, 65.0), "left of the rect");
        assert!(!point_in_rect(rect, 150.0, 81.0), "below the rect");
        assert!(!point_in_rect(rect, 250.0, 65.0), "right of the rect");
    }

    #[test]
    fn toast_alpha_holds_then_fades_then_expires() {
        let t0 = Instant::now();
        let toast = Toast {
            rgba: Vec::new(),
            w: 1,
            h: 1,
            started: t0,
            hold: Toast::HOLD,
            uploaded_alpha: -1.0,
        };
        assert_eq!(toast.alpha(t0), Some(1.0));
        assert_eq!(toast.alpha(t0 + Toast::HOLD / 2), Some(1.0));
        let mid = toast.alpha(t0 + Toast::HOLD + Toast::FADE / 2).unwrap();
        assert!(mid > 0.0 && mid < 1.0, "mid-fade alpha was {mid}");
        assert_eq!(toast.alpha(t0 + Toast::HOLD + Toast::FADE), None);
    }

    #[test]
    fn scale_alpha_scales_only_the_alpha_channel() {
        let src = [10u8, 20, 30, 200];
        assert_eq!(scale_alpha(&src, 0.5), vec![10, 20, 30, 100]);
        assert_eq!(scale_alpha(&src, 0.0)[3], 0);
        assert_eq!(scale_alpha(&src, 1.0), src.to_vec());
        assert_eq!(scale_alpha(&src, 5.0)[3], 200); // clamped to 1.0
    }

    #[test]
    fn esc_quits_unless_the_picker_guard_is_active() {
        let now = Instant::now();
        assert!(esc_quits(None, now)); // no guard -> quits
        assert!(!esc_quits(Some(now + Duration::from_millis(100)), now)); // guarded
        assert!(esc_quits(Some(now), now)); // guard already expired -> quits
    }

    /// #138: only a press winit fabricated on focus gain is dropped. The fabricated *release*
    /// has to keep flowing (it is part of the held-key release net), and a real press is the
    /// user's own and must never be filtered.
    #[test]
    fn only_a_synthetic_press_counts_as_a_focus_replay() {
        assert!(is_focus_replay_press(true, ElementState::Pressed));
        assert!(!is_focus_replay_press(true, ElementState::Released));
        assert!(!is_focus_replay_press(false, ElementState::Pressed));
        assert!(!is_focus_replay_press(false, ElementState::Released));
    }

    /// Recursively snapshot a directory tree for the no-trace before/after diff:
    /// every entry's path, plus each file's `(len, mtime)`. Catches a new file or
    /// directory anywhere under the root, and any change to an existing file.
    fn snapshot_tree(root: &Path) -> Vec<(PathBuf, Option<(u64, std::time::SystemTime)>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Option<(u64, std::time::SystemTime)>)>) {
            let Ok(rd) = fs::read_dir(dir) else {
                return;
            };
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(md) = entry.metadata() else {
                    continue;
                };
                if md.is_dir() {
                    out.push((path.clone(), None));
                    walk(&path, out);
                } else {
                    let mtime = md.modified().unwrap_or(std::time::UNIX_EPOCH);
                    out.push((path, Some((md.len(), mtime))));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, &mut out);
        out.sort();
        out
    }

    /// The app icon is an outline: the desktop shows through the sky inside its frame. Up to
    /// 0.9.0 it had a faint white fill there.
    #[test]
    fn the_app_icon_has_no_fill() {
        const PNG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        const APPIMAGE_PNG: &[u8] =
            include_bytes!("../../../icons/blazeviewer-icon-v3-windows.png");
        const ICO: &[u8] = include_bytes!("../icons/blazeviewer.ico");
        for (name, bytes) in [("window", PNG), ("AppImage", APPIMAGE_PNG), ("ico", ICO)] {
            let icon = decode_bytes(bytes, None, false).expect("the icon decodes");
            let alpha = |x: f32, y: f32| {
                let at = |f: f32, len: u32| (f * len as f32) as usize;
                let pixel = at(y, icon.height) * icon.width as usize + at(x, icon.width);
                icon.pixels[pixel * 4 + 3]
            };
            assert_eq!(
                alpha(0.50, 0.47),
                0,
                "sky inside the frame of the {name} icon"
            );
            assert_eq!(alpha(0.285, 0.54), 255, "sun of the {name} icon");
        }
    }

    /// Privacy guarantee (task #2): viewing photos leaves **no trace on disk**. A
    /// full view session over a sandbox — recursive scan, decode-to-fit (what the
    /// prefetch pool does), and the on-demand EXIF read + file-size stat (the
    /// `Shift+I` panel) — must not create or modify a single file: no thumbnail DB,
    /// no decoded-pixel cache, no recent/MRU list of viewed paths. (The app's own
    /// install footprint — registry associations, config — is explicitly out of
    /// scope per ADR-018; this guards photo-*derived* data only.)
    #[test]
    fn viewing_a_folder_writes_nothing_to_disk() {
        // An isolated sandbox with real images and a subfolder.
        let dir = std::env::temp_dir().join(format!("blaze_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        for rel in ["a.png", "b.png", "sub/c.png", "d.png"] {
            fs::write(dir.join(rel), IMG).expect("seed image");
        }
        // Task #79: video items ride the same guarantee. A loose clip (garbage
        // bytes — the placeholder path must not even read them) and a Live-Photo
        // companion pair (the .mov is hidden by dedup, exactly like the app).
        fs::write(dir.join("clip.mp4"), b"not a real movie").expect("seed video");
        fs::write(dir.join("d.mov"), b"companion motion").expect("seed companion");
        // Task #104: an archive door rides the same guarantee. Garbage bytes for
        // the same reason as the clip — the door path must not even read them, and
        // never extracts to disk (which is what this test can actually prove).
        fs::write(dir.join("album.zip"), b"not a real zip").expect("seed archive");
        // Task #151: a 3D model is an image item whose decoder renders a mesh. Parsing and
        // rendering must leave nothing behind either (no cached render, no scratch file).
        fs::write(
            dir.join("sub/part.stl"),
            b"solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid t\n",
        )
        .expect("seed model");

        let before = snapshot_tree(&dir);

        // The actual disk-touching code the app runs while viewing, through the
        // real source seam: recursive scan → companion dedup → FsSource →
        // decode_item (the pool's step) + the Shift+I panel read (bytes for an
        // image, a stat only for a video or an archive door).
        let paths = scan::dedup_companions(scan_images(&dir, true), None);
        assert_eq!(
            paths.len(),
            7,
            "four images + a 3D model + the loose clip + the archive door; the companion .mov is hidden"
        );
        let source = FsSource::new(paths);
        let fit = FitBox {
            max_width: 64,
            max_height: 64,
        };
        for i in 0..source.len() {
            decode_item(&source, i, Some(fit), false).expect("decode");
            match blaze_app_core::video::item_kind(&source, i) {
                blaze_app_core::video::LibraryItemKind::Image => {
                    let bytes = source.bytes(i).expect("read for exif");
                    let _ = read_exif_fields(&bytes);
                }
                // The panel never RAM-reads a video: file size comes from a stat.
                blaze_app_core::video::LibraryItemKind::Video(_) => {}
                // Nor an archive door (task #104) — same rule, and the seeded
                // `.zip` below is garbage, so a read would not merely be wasteful,
                // it would fail. Note what this arm can and cannot prove: this test
                // asserts nothing is *written*, and reading an archive writes
                // nothing, so a door that read its bytes would still pass here. The
                // read guarantee is pinned by `engine`'s panicking-source tests.
                blaze_app_core::video::LibraryItemKind::Archive(_) => {}
                blaze_app_core::video::LibraryItemKind::PhotoLibrary => {}
                // A track is never read whole either (audio plan §5.5).
                blaze_app_core::video::LibraryItemKind::Audio(_)
                | blaze_app_core::video::LibraryItemKind::Text(_) => {}
            }
            if let Some(p) = source.path(i) {
                let _ = fs::metadata(p).expect("stat");
            }
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "a view session must create or modify no files"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// Privacy (task #79 phase 7): the no-trace guarantee holds through actual video
    /// PLAYBACK, not just viewing — poster + metadata probes, a real producer/session
    /// run, and a seek (which recreates the reader) against a sandboxed copy of the
    /// fixture must create or modify nothing on disk.
    #[cfg(windows)]
    #[test]
    fn playing_a_video_writes_nothing_to_disk() {
        use blaze_app_core::video::{SeekGeneration, VideoSessionId, VideoSessionState};
        use blaze_app_core::video_session::VideoSession;

        let dir = std::env::temp_dir().join(format!("blaze_video_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../blaze-decode/tests/fixtures/video/black_then_color.mp4");
        let clip = dir.join("clip.mp4");
        fs::copy(&fixture, &clip).expect("seed clip");

        let before = snapshot_tree(&dir);

        // Poster + metadata probes (the browse path).
        let _ = blaze_decode::probe_video_stream(&clip).expect("probe");
        let _ = blaze_decode::decode_video_poster(
            &clip,
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("poster");

        // A real playback session: play, seek forward (recreates the reader), play out.
        let sid = VideoSessionId(1);
        let (mut session, io) = VideoSession::new(sid, 64 * 64 * 4);
        let input = blaze_decode::VideoInput::Path(clip.clone());
        std::thread::spawn(move || {
            blaze_decode::run_video_producer(
                &input,
                None,
                sid,
                SeekGeneration::FIRST,
                io.events,
                io.msgs,
                // The smoke exercises the classic RGBA path; the planar (NV12/
                // P010) route has its own coverage (79.10).
                blaze_decode::VideoProducerOptions {
                    planar: false,
                    supports_p010: false,
                    deinterlace: true,
                    decoder: blaze_decode::DecoderPreference::Auto,
                },
            );
        });
        let t0 = Instant::now();
        let mut sought = false;
        loop {
            let now = Instant::now();
            let _ = session.poll(now);
            if !sought && session.position(now) > Duration::from_millis(200) {
                sought = true;
                session.seek_to(Duration::from_millis(600), now, None);
            }
            match session.state() {
                VideoSessionState::Ended => break,
                VideoSessionState::Failed => panic!("playback failed: {:?}", session.error),
                _ => {}
            }
            assert!(
                t0.elapsed() < Duration::from_secs(15),
                "fixture must finish"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        session.stop();
        // Let the retiring reader threads run their course before the diff.
        std::thread::sleep(Duration::from_millis(300));

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "video playback must create or modify no files"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The privacy guarantee extends to archives: opening a `.zip` and viewing its
    /// images must NOT extract it to a temp directory or write anything — entries
    /// are read into RAM only. The sandbox holds just the `.zip`; a full view
    /// session (open → decode every entry → the Shift+I byte read) must leave the
    /// tree byte-for-byte identical.
    #[test]
    fn viewing_a_zip_writes_nothing_to_disk() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("blaze_zip_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        const CLIP: &[u8] =
            include_bytes!("../../blaze-decode/tests/fixtures/video/black_then_color.mp4");
        let zip_path = dir.join("album.zip");
        {
            let f = fs::File::create(&zip_path).expect("create zip");
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for name in ["a.png", "b.png", "sub/c.png"] {
                zw.start_file(name, opts).expect("start entry");
                zw.write_all(IMG).expect("write entry");
            }
            // A video entry too: its poster decodes from in-RAM bytes through the
            // MF byte stream — that path must be as write-free as the image one.
            zw.start_file("sub/clip.mp4", opts).expect("start entry");
            zw.write_all(CLIP).expect("write entry");
            zw.finish().expect("finish zip");
        }

        let before = snapshot_tree(&dir);

        // The disk-touching code the app runs while viewing a zip.
        let resolved = scan::resolve_playlist(
            &Source::Archive(zip_path.clone()),
            &open::Cursor::First,
            scan::Shown::ALL,
        );
        assert_eq!(
            resolved.source.len(),
            4,
            "zip should yield three images + one video"
        );
        let fit = FitBox {
            max_width: 64,
            max_height: 64,
        };
        for i in 0..resolved.source.len() {
            // Images decode; the video entry posters via the in-RAM byte stream.
            decode_item(resolved.source.as_ref(), i, Some(fit), false).expect("decode");
            let bytes = resolved.source.bytes(i).expect("read for exif");
            let _ = read_exif_fields(&bytes);
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a zip must create or modify no files (no extraction to disk)"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// The privacy guarantee holds for 7z too — and this is the one most at risk,
    /// since a 7z is *eagerly decompressed*. It must go to RAM only, never extracted
    /// to a temp directory. Sandbox holds just the `.7z`; a full view session leaves
    /// the tree byte-for-byte identical.
    #[test]
    fn viewing_a_7z_writes_nothing_to_disk() {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter};

        let dir = std::env::temp_dir().join(format!("blaze_7z_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        let z_path = dir.join("album.7z");
        {
            let mut sz = ArchiveWriter::create(&z_path).expect("create 7z");
            for name in ["a.png", "b.png", "sub/c.png"] {
                sz.push_archive_entry(ArchiveEntry::new_file(name), Some(IMG))
                    .expect("push entry");
            }
            sz.finish().expect("finish 7z");
        }

        let before = snapshot_tree(&dir);

        // Eager-open the 7z and view every entry: must not extract to disk. Go straight
        // through `load_seven_z` (the eager decompress-to-RAM step this test guards),
        // bypassing the live RAM-budget pre-flight: this asserts the *no-disk-write*
        // guarantee, not the budget gate (that's `over_budget_7z_is_refused_with_structured_error`).
        // The real `ram_budget()` floors to 0 on a low-memory machine (e.g. an 8 GB VM),
        // which would refuse even this 1 MB archive and flake the test; injecting past it
        // keeps the check deterministic while still exercising the decompress path.
        let resolved = scan::load_seven_z(&z_path, None, &blaze_source::OpenProgress::new(), 0)
            .expect("open 7z");
        assert_eq!(resolved.source.len(), 3, "7z should yield three images");
        let fit = FitBox {
            max_width: 64,
            max_height: 64,
        };
        for i in 0..resolved.source.len() {
            decode_item(resolved.source.as_ref(), i, Some(fit), false).expect("decode");
            let bytes = resolved.source.bytes(i).expect("read for exif");
            let _ = read_exif_fields(&bytes);
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a 7z must create or modify no files (no extraction to disk)"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// The privacy guarantee extends to the tar family (#102), lazy half: a plain
    /// `.tar` is indexed by seeking over headers and every `bytes(i)` is an
    /// open + seek + read — none of which may create or modify anything.
    #[test]
    fn viewing_a_tar_writes_nothing_to_disk() {
        let dir = std::env::temp_dir().join(format!("blaze_tar_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        let tar_path = dir.join("album.tar");
        {
            let f = fs::File::create(&tar_path).expect("create tar");
            let mut tw = tar::Builder::new(f);
            for name in ["a.png", "b.png", "sub/c.png"] {
                let mut h = tar::Header::new_gnu();
                h.set_size(IMG.len() as u64);
                h.set_mode(0o644);
                tw.append_data(&mut h, name, IMG).expect("append entry");
            }
            tw.finish().expect("finish tar");
        }

        let before = snapshot_tree(&dir);

        let resolved = scan::resolve_playlist(
            &Source::Archive(tar_path.clone()),
            &open::Cursor::First,
            scan::Shown::ALL,
        );
        assert_eq!(resolved.source.len(), 3, "tar should yield three images");
        let fit = FitBox {
            max_width: 64,
            max_height: 64,
        };
        for i in 0..resolved.source.len() {
            decode_item(resolved.source.as_ref(), i, Some(fit), false).expect("decode");
            let bytes = resolved.source.bytes(i).expect("read for exif");
            let _ = read_exif_fields(&bytes);
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a tar must create or modify no files (no extraction to disk)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The eager half (#102): a `.tar.gz` is streamed whole into RAM — like the
    /// 7z test, the most at-risk shape. Nothing may land on disk.
    #[test]
    fn viewing_a_tar_gz_writes_nothing_to_disk() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("blaze_tgz_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        let tgz_path = dir.join("album.tar.gz");
        {
            let mut tar_bytes = Vec::new();
            {
                let mut tw = tar::Builder::new(&mut tar_bytes);
                for name in ["a.png", "b.png"] {
                    let mut h = tar::Header::new_gnu();
                    h.set_size(IMG.len() as u64);
                    h.set_mode(0o644);
                    tw.append_data(&mut h, name, IMG).expect("append entry");
                }
                tw.finish().expect("finish tar");
            }
            let f = fs::File::create(&tgz_path).expect("create tgz");
            let mut gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
            gz.write_all(&tar_bytes).expect("compress");
            gz.finish().expect("finish gz");
        }

        let before = snapshot_tree(&dir);

        // Straight into the eager decode-to-RAM step this test guards, with an
        // injected budget so a low-RAM machine's real ram_budget() (which can
        // floor to 0) can't flake the test — same reasoning as the 7z no-trace
        // test going through load_seven_z rather than the pre-flight.
        let src = blaze_source::TarSource::open_compressed(
            &tgz_path,
            blaze_source::ArchiveKind::TarGz,
            scan::is_supported_archive_entry,
            None,
            u64::MAX,
        )
        .expect("open tar.gz");
        let resolved = scan::archive_resolved(&tgz_path, std::sync::Arc::new(src));
        assert_eq!(resolved.source.len(), 2, "tar.gz should yield two images");
        let fit = FitBox {
            max_width: 64,
            max_height: 64,
        };
        for i in 0..resolved.source.len() {
            decode_item(resolved.source.as_ref(), i, Some(fit), false).expect("decode");
            let bytes = resolved.source.bytes(i).expect("read for exif");
            let _ = read_exif_fields(&bytes);
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a tar.gz must create or modify no files (no extraction to disk)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The privacy guarantee extends to RAR (#103): the scan, the solid-group
    /// eager decode, and every lazy per-entry decode are RAM-only. (The fixture
    /// holds text-shaped bytes, so entries are read + CRC-checked rather than
    /// image-decoded — the disk-trace surface is identical.)
    #[test]
    fn viewing_a_rar_writes_nothing_to_disk() {
        const RAR: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/rar/lz_solid.rar");
        let dir = std::env::temp_dir().join(format!("blaze_rar_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        let rar_path = dir.join("album.rar");
        fs::write(&rar_path, RAR).expect("seed rar");
        // A password-protected solid RAR seeded alongside: decryption is RAM-only
        // too (PBKDF2 + AES-CBC), never staging plaintext to disk. Seed both
        // before the snapshot so the only disk activity under test is the decode.
        const ENC_RAR: &[u8] =
            include_bytes!("../../blaze-source/tests/fixtures/rar/encrypted_solid.rar");
        let enc_path = dir.join("locked.rar");
        fs::write(&enc_path, ENC_RAR).expect("seed encrypted rar");

        let before = snapshot_tree(&dir);

        // Straight into the open (solid groups eager-decode here), with an
        // injected budget so a low-RAM machine's real ram_budget() can't flake
        // the test — same reasoning as the 7z and tar.gz no-trace tests.
        let src = blaze_source::RarSource::open(
            &rar_path,
            scan::is_supported_archive_entry,
            None,
            u64::MAX,
            None,
        )
        .expect("open rar");
        let resolved = scan::archive_resolved(&rar_path, std::sync::Arc::new(src));
        assert_eq!(resolved.source.len(), 3, "rar should yield three entries");
        for i in 0..resolved.source.len() {
            let _ = resolved.source.bytes(i).expect("read entry");
        }

        // Decrypt the password-protected archive in the same window.
        let enc = blaze_source::RarSource::open(
            &enc_path,
            scan::is_supported_archive_entry,
            None,
            u64::MAX,
            Some("hunter2"),
        )
        .expect("open encrypted rar");
        for i in 0..enc.len() {
            let _ = enc.bytes(i).expect("decrypt entry");
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a rar must create or modify no files (no extraction to disk)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Privacy guarantee #2 for StuffIt (task #423): listing reads headers, and a fork is unpacked in memory. What was
    /// inside BinHex is held in memory too, and nothing of either is written anywhere.
    #[test]
    fn viewing_a_stuffit_archive_writes_nothing_to_disk() {
        const SIT: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/stuffit/folders.sit");
        const HQX: &[u8] =
            include_bytes!("../../blaze-source/tests/fixtures/stuffit/folders.sit.hqx");
        const WRAPPED: &[u8] =
            include_bytes!("../../blaze-source/tests/fixtures/stuffit/wrapped.sit.bin");
        let dir = std::env::temp_dir().join(format!("blaze_sit_notrace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        let seeded = [
            ("Notebook.sit", SIT),
            ("Notebook.sit.hqx", HQX),
            ("Wrapped.sit", WRAPPED),
        ];
        for (name, bytes) in seeded {
            fs::write(dir.join(name), bytes).expect("seed archive");
        }

        let before = snapshot_tree(&dir);

        for (name, _) in seeded {
            let path = dir.join(name);
            let src = blaze_source::SitSource::open(
                &path,
                scan::is_supported_archive_entry,
                None,
                u64::MAX,
            )
            .expect("open StuffIt");
            let resolved = scan::archive_resolved(&path, std::sync::Arc::new(src));
            assert_eq!(resolved.source.len(), 3, "{name} should yield three pages");
            for i in 0..resolved.source.len() {
                let _ = resolved.source.bytes(i).expect("read entry");
                let _ = resolved
                    .source
                    .bytes_prefix(i, 16)
                    .expect("read its beginning");
            }
        }

        let after = snapshot_tree(&dir);
        assert_eq!(
            before, after,
            "viewing a StuffIt archive must create or modify no files (no extraction to disk)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// An over-budget 7z must be refused with a *structured* [`ArchiveOpenError::TooLarge`],
    /// never a (uncatchable) allocation abort. A real allocation failure can't be
    /// safely injected, and the `PB_ARCHIVE_RAM_BUDGET` env var races parallel tests —
    /// so we drive the refusal deterministically by pre-flighting a real archive
    /// against an injected 1-byte budget ([`seven_z_preflight_within`]). The same
    /// archive must pass under a generous budget, proving the budget is the only gate.
    #[test]
    fn over_budget_7z_is_refused_with_structured_error() {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter};

        let dir = std::env::temp_dir().join(format!("blaze_7z_budget_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir sandbox");
        const IMG: &[u8] = include_bytes!("../icons/blazeviewer.png");
        let z_path = dir.join("album.7z");
        {
            let mut sz = ArchiveWriter::create(&z_path).expect("create 7z");
            sz.push_archive_entry(ArchiveEntry::new_file("a.png"), Some(IMG))
                .expect("push entry");
            sz.finish().expect("finish 7z");
        }

        // The projection is the resident decompressed image bytes the eager open
        // would hold — at least the one image we put in.
        let needed = blaze_source::seven_z_projected_bytes(
            &z_path,
            None,
            blaze_decode::is_supported_extension,
        )
        .expect("project");
        assert!(
            needed >= IMG.len() as u64,
            "projection ({needed}) covers the image ({})",
            IMG.len()
        );

        // A 1-byte budget is below the projection -> instant, structured refusal
        // (not a load attempt, not an abort).
        match scan::seven_z_preflight_within(&z_path, None, 1) {
            Err(archive::ArchiveOpenError::TooLarge { needed: n, budget }) => {
                assert_eq!(budget, 1);
                assert_eq!(n, needed);
            }
            other => panic!("expected TooLarge, got {other:?}"),
        }

        // The same archive fits under a generous budget: the pre-flight is the only gate.
        scan::seven_z_preflight_within(&z_path, None, u64::MAX).expect("fits under a huge budget");

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Typed menu state (`App::menu_state_from`) --------------------------------
    // The pure derivation from live app state to the shell-neutral `contract::MenuState`.
    // The muda-touching `apply_menu_state` diff isn't unit-testable (needs OS handles),
    // but the mapping it depends on is fully covered here.

    /// A neutral baseline for the arguments, so each test varies just one thing.
    fn base_menu_state() -> contract::MenuState {
        AppCore::menu_state_from(
            ScaleMode::Fit,
            false, // info_line
            blaze_app_core::Panels::default(),
            false, // tree_open
            false,
            false,
            false,
            false, // mute_live_audio
            false, // subtitles
            false, // save_rotation_enabled
            false, // reveal_enabled
            false, // file_actions_enabled
            false, // cancel_scan_enabled
            None,
            false,
            None, // displayed_item
            None, // compare_pin
        )
    }

    #[test]
    fn a_press_on_the_picture_gives_the_photo_the_keys_and_one_on_the_toolbar_doesnt() {
        let top = 90.0;
        let egui = PressPane::Egui { right: 600.0 };
        for pane in [PressPane::Native, egui] {
            // The picture.
            assert!(
                press_gives_the_photo_keys(Some((900.0, 400.0)), top, false, pane),
                "{pane:?}"
            );
            // The toolbar's trash button, its empty part, the path in it: all above the picture (Armin, Rowan).
            for x in [30.0, 300.0, 900.0] {
                assert!(
                    !press_gives_the_photo_keys(Some((x, 60.0)), top, false, pane),
                    "{pane:?} {x}"
                );
            }
            // A menu over the picture.
            assert!(
                !press_gives_the_photo_keys(Some((900.0, 400.0)), top, true, pane),
                "{pane:?}"
            );
        }
        // The egui pane is drawn in the window: a press on it is Browse's.
        assert!(!press_gives_the_photo_keys(
            Some((300.0, 400.0)),
            top,
            false,
            egui
        ));
        // No Browse, nothing to take.
        assert!(!press_gives_the_photo_keys(
            Some((900.0, 400.0)),
            top,
            false,
            PressPane::None
        ));
    }

    #[test]
    fn menu_state_maps_every_scale_mode() {
        let scale = |m| {
            AppCore::menu_state_from(
                m,
                false, // info_line
                blaze_app_core::Panels::default(),
                false, // tree_open
                false,
                false,
                false,
                false, // mute_live_audio
                false, // subtitles
                false, // save_rotation_enabled
                false, // reveal_enabled
                false, // file_actions_enabled
                false, // cancel_scan_enabled
                None,
                false,
                None,
                None,
            )
            .scale
        };
        assert_eq!(scale(ScaleMode::Fit), contract::ScaleMode::Fit);
        assert_eq!(scale(ScaleMode::Fill), contract::ScaleMode::Fill);
        assert_eq!(scale(ScaleMode::Original), contract::ScaleMode::Original);
    }

    #[test]
    fn menu_state_maps_the_info_and_panel_checkmarks() {
        use blaze_app_core::{InspectorTab, Panels};
        let state = |line: bool, panels: Panels, tree: bool| {
            AppCore::menu_state_from(
                ScaleMode::Fit,
                line,
                panels,
                tree,
                false,
                false,
                false,
                false, // mute_live_audio
                false, // subtitles
                false, // save_rotation_enabled
                false, // reveal_enabled
                false, // file_actions_enabled
                false, // cancel_scan_enabled
                None,
                false,
                None,
                None,
            )
        };
        // The basic line and the Details tab check independently (task #54 decouple).
        let s = state(true, Panels::default(), false);
        assert!(s.info_basic && !s.info_full);
        let details = Panels {
            inspector: Some(InspectorTab::Details),
            ..Default::default()
        };
        let s = state(true, details, false);
        assert!(
            s.info_basic && s.info_full,
            "both can be checked at once now"
        );
        // Other tabs / Help leave the EXIF checkmark off.
        for panels in [
            Panels {
                inspector: Some(InspectorTab::Text),
                ..Default::default()
            },
            Panels {
                help: true,
                ..Default::default()
            },
        ] {
            assert!(!state(false, panels, false).info_full);
        }
        // Hide Panels: checked while hidden, enabled only with something open
        // (the tree counts).
        let s = state(false, Panels::default(), false);
        assert!(!s.panels_hidden && !s.hide_panels_enabled);
        let s = state(false, Panels::default(), true);
        assert!(s.hide_panels_enabled, "an open tree makes Tab meaningful");
        let hidden = Panels {
            inspector: Some(InspectorTab::Details),
            hidden: true,
            ..Default::default()
        };
        let s = state(false, hidden, false);
        assert!(s.panels_hidden && s.hide_panels_enabled);
        assert!(
            s.info_full,
            "Details stays checked while hidden: hidden != closed"
        );
    }

    #[test]
    fn menu_state_carries_undo_label_and_enabled_together() {
        // `None` on the undo stack → disabled "Undo"; a label → enabled with that title.
        assert_eq!(base_menu_state().undo, None);
        let with_undo = AppCore::menu_state_from(
            ScaleMode::Fit,
            false, // info_line
            blaze_app_core::Panels::default(),
            false, // tree_open
            false,
            false,
            false,
            false, // mute_live_audio
            false, // subtitles
            false, // save_rotation_enabled
            false, // reveal_enabled
            false, // file_actions_enabled
            false, // cancel_scan_enabled
            Some("Undo Save Rotation".to_string()),
            false,
            None,
            None,
        );
        assert_eq!(with_undo.undo.as_deref(), Some("Undo Save Rotation"));
    }

    #[test]
    fn menu_state_passes_through_every_bool_flag() {
        // Each toggle/enabled input lands on its own field (no crossed wires).
        let all_on = AppCore::menu_state_from(
            ScaleMode::Fit,
            false, // info_line
            blaze_app_core::Panels::default(),
            false, // tree_open
            true,  // recursive
            true,  // fullscreen
            true,  // slideshow
            true,  // mute_live_audio
            true,  // subtitles
            true,  // save_rotation_enabled
            true,  // reveal_enabled
            true,  // file_actions_enabled
            true,  // cancel_scan_enabled
            None,
            true,    // native_fullscreen_engaged
            Some(0), // displayed_item
            Some(0), // compare_pin (the displayed photo IS the pin)
        );
        assert!(all_on.recursive);
        assert!(all_on.fullscreen);
        assert!(all_on.slideshow);
        assert!(all_on.mute_live_audio);
        assert!(all_on.subtitles);
        assert!(all_on.save_rotation_enabled);
        assert!(all_on.reveal_enabled && all_on.file_actions_enabled);
        assert!(all_on.cancel_scan_enabled);
        assert!(all_on.native_fullscreen_engaged);
        assert!(all_on.compare_pin_enabled);
        assert!(all_on.compare_pinned_here);
        assert!(all_on.compare_toggle_enabled);

        // The baseline leaves them all off.
        let b = base_menu_state();
        assert!(
            !b.recursive
                && !b.fullscreen
                && !b.slideshow
                && !b.mute_live_audio
                && !b.subtitles
                && !b.save_rotation_enabled
                && !b.reveal_enabled
                && !b.file_actions_enabled
                && !b.cancel_scan_enabled
                && !b.native_fullscreen_engaged
                && !b.compare_pin_enabled
                && !b.compare_pinned_here
                && !b.compare_toggle_enabled
        );
    }

    #[test]
    fn menu_state_derives_the_compare_flags() {
        let state = |displayed: Option<usize>, pin: Option<usize>| {
            AppCore::menu_state_from(
                ScaleMode::Fit,
                false, // info_line
                blaze_app_core::Panels::default(),
                false, // tree_open
                false,
                false,
                false,
                false, // mute_live_audio
                false, // subtitles
                false, // save_rotation_enabled
                false, // reveal_enabled
                false, // file_actions_enabled
                false, // cancel_scan_enabled
                None,
                false,
                displayed,
                pin,
            )
        };
        // Photo shown, no pin: Pin enabled/unchecked, Compare disabled.
        let s = state(Some(3), None);
        assert!(s.compare_pin_enabled && !s.compare_pinned_here && !s.compare_toggle_enabled);
        // Pin elsewhere: both enabled, Pin unchecked.
        let s = state(Some(3), Some(0));
        assert!(s.compare_pin_enabled && !s.compare_pinned_here && s.compare_toggle_enabled);
        // Viewing the pin: Pin checked.
        let s = state(Some(0), Some(0));
        assert!(s.compare_pinned_here);
        // Empty deck: everything off, even with a stale pin index.
        let s = state(None, Some(0));
        assert!(!s.compare_pin_enabled && !s.compare_pinned_here && !s.compare_toggle_enabled);
    }

    #[test]
    fn menu_state_equality_drives_the_no_op_cache() {
        // The diff in `apply_menu_state` relies on `PartialEq`: identical inputs must
        // compare equal (→ no OS call), and any single change must compare unequal.
        let a = base_menu_state();
        let b = base_menu_state();
        assert_eq!(a, b);
        let changed = AppCore::menu_state_from(
            ScaleMode::Fit,
            false, // info_line
            blaze_app_core::Panels::default(),
            false, // tree_open
            false,
            false,
            true,  // slideshow flipped
            false, // mute_live_audio
            false, // subtitles
            false, // save_rotation_enabled
            false, // reveal_enabled
            false, // file_actions_enabled
            false, // cancel_scan_enabled
            None,
            false,
            None,
            None,
        );
        assert_ne!(a, changed);
    }
}

/// The touch gesture recognizer's pure state helpers.
///
/// The recognizer itself lives inline in the winit event loop and isn't reachable from a
/// test, but every decision it makes is a question these three answer — and it has already
/// produced two subtle state bugs (a phantom contact turning a one-finger swipe into a
/// pinch, and a long-press that fired mid-drag), so they earn coverage.
#[cfg(test)]
mod touch_gesture_tests {
    use super::*;

    fn contact(id: u64, x: f64, y: f64) -> TouchPoint {
        TouchPoint {
            id,
            origin: (x, y),
            pos: (x, y),
        }
    }

    fn resting(points: Vec<TouchPoint>, started: Instant) -> TouchState {
        TouchState {
            points,
            started: Some(started),
            ..TouchState::default()
        }
    }

    #[test]
    fn spread_needs_two_contacts() {
        assert_eq!(TouchState::default().spread(), None);
        let one = resting(vec![contact(1, 10.0, 10.0)], Instant::now());
        assert_eq!(one.spread(), None, "one finger can never be a pinch");
    }

    #[test]
    fn spread_is_the_distance_between_the_first_two_contacts() {
        let s = resting(
            vec![contact(1, 0.0, 0.0), contact(2, 3.0, 4.0)],
            Instant::now(),
        );
        assert_eq!(s.spread(), Some(5.0));
    }

    #[test]
    fn spread_ignores_a_third_finger() {
        // Only the first two contacts drive a pinch — a palm landing late must not
        // silently jump the zoom.
        let two = resting(
            vec![contact(1, 0.0, 0.0), contact(2, 3.0, 4.0)],
            Instant::now(),
        );
        let three = resting(
            vec![
                contact(1, 0.0, 0.0),
                contact(2, 3.0, 4.0),
                contact(3, 900.0, 900.0),
            ],
            Instant::now(),
        );
        assert_eq!(two.spread(), three.spread());
    }

    #[test]
    fn midpoint_sits_between_the_first_two_contacts() {
        let s = resting(
            vec![contact(1, 10.0, 20.0), contact(2, 30.0, 60.0)],
            Instant::now(),
        );
        assert_eq!(s.midpoint(), Some((20.0, 40.0)));
        assert_eq!(TouchState::default().midpoint(), None);
    }

    #[test]
    fn long_press_comes_due_one_interval_after_a_single_contact_lands() {
        let t0 = Instant::now();
        let s = resting(vec![contact(1, 5.0, 5.0)], t0);
        assert_eq!(s.long_press_due(), Some(t0 + TOUCH_LONG_PRESS));
    }

    #[test]
    fn long_press_needs_a_contact() {
        let s = TouchState {
            started: Some(Instant::now()),
            ..TouchState::default()
        };
        assert_eq!(s.long_press_due(), None, "nothing is resting on the glass");
    }

    #[test]
    fn moving_past_the_slop_cancels_the_long_press() {
        let mut s = resting(vec![contact(1, 5.0, 5.0)], Instant::now());
        assert!(s.long_press_due().is_some());
        s.slipped = true;
        assert_eq!(
            s.long_press_due(),
            None,
            "a drag must not also open the context menu"
        );
    }

    #[test]
    fn a_second_finger_cancels_the_long_press() {
        let mut s = resting(
            vec![contact(1, 0.0, 0.0), contact(2, 40.0, 0.0)],
            Instant::now(),
        );
        s.multi = true;
        assert_eq!(
            s.long_press_due(),
            None,
            "a pinch must not also open the context menu"
        );
    }

    #[test]
    fn the_long_press_fires_only_once_per_gesture() {
        let mut s = resting(vec![contact(1, 5.0, 5.0)], Instant::now());
        s.long_fired = true;
        assert_eq!(s.long_press_due(), None);
    }

    #[test]
    fn a_panel_owned_contact_never_joins_the_photo_contacts() {
        // The thumbnail-strip regression: a panel contact that leaked into `points` left a
        // phantom finger down, so the next real finger read as a second contact — i.e. a
        // pinch on a one-finger swipe. Panel-owned ids are tracked separately for exactly
        // this reason.
        let mut s = TouchState::default();
        s.overlay_ids.insert(7);
        assert!(s.points.is_empty());
        assert_eq!(
            s.spread(),
            None,
            "a panel-owned contact must not be able to form a pinch"
        );
    }
}

/// Whether the native toolbar stands in for egui's: on Windows, unless `BLAZE_TOOLBAR=egui` (`toolbar_native`).
fn native_toolbar_wanted() -> bool {
    #[cfg(windows)]
    return toolbar_native::wanted();
    #[cfg(not(windows))]
    false
}
