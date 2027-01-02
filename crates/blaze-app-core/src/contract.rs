//! The `AppCore` ⇄ shell contract — **the live seam** (NS0, ADR-021).
//!
//! ADR-021 inverts ownership on the macOS target: an AppKit/SwiftUI host owns the
//! window + run loop and drives the Rust engine, where today winit *is* the engine.
//! For anything but winit to drive Blaze Viewer, the orchestration layer speaks a
//! **shell-neutral vocabulary**: intent-level events *in* ([`CoreEvent`]), effects
//! the shell must carry out *out* ([`CoreEffect`]), with the existing [`Action`] kept
//! as the single command vocabulary (the plan's explicit rule).
//!
//! This is **wired and load-bearing** now (NS0 5.5/5.6): the winit shell translates its
//! `WindowEvent`s into [`CoreEvent`]s and calls [`AppCore::handle`](crate::AppCore::handle)
//! for keyboard / pointer / the tick loop / dialog outcomes / the archive+scan worker results,
//! and executes the returned [`CoreEffect`]s in its drain. The macOS host will drive the same
//! `handle` + drain the same effects. A few payloads still reference shell/other-crate types and
//! are noted `NS-later`, but the core input + command + open/scan/archive flows all run through
//! this vocabulary today.

use std::path::PathBuf;
use std::time::Instant;

use crate::{Action, ActionKind, BlazeKey, Keymap};
use blaze_core::open::{Cursor, Source};

/// The keyboard modifier flags carried with a key event — the shell-neutral mirror
/// of the four bools the winit handler already tracks. `logo` is the platform
/// "super" key: **Cmd (⌘) on macOS**, the Windows key elsewhere (matching
/// [`KeyChord`](crate::KeyChord)).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Modifiers {
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };

    /// No modifiers held.
    pub const NONE: Modifiers = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
        logo: false,
    };

    /// Resolve a physical key + these modifiers to a [`KeyChord`](crate::KeyChord),
    /// the lookup key the [`Keymap`] is indexed by. The bridge a shell uses to turn
    /// "this key went down with these modifiers" into a keymap query, identically on
    /// every platform.
    pub fn chord_with(self, key: BlazeKey) -> crate::KeyChord {
        crate::KeyChord::new(key, self.ctrl, self.shift, self.alt, self.logo)
    }
}

/// How the image is scaled to the window — the one-of-three View-menu group
/// (`Fit` / `Crop to Fill` / `Original 1:1`), exactly one active at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ScaleMode {
    #[default]
    Fit,
    Fill,
    Original,
}

/// The window presentation mode the shell should apply. `Fullscreen` is the
/// borderless chrome-free "speed mode" (distinct from macOS's native Spaces
/// fullscreen, which the shell tracks separately).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WindowMode {
    #[default]
    Windowed,
    Fullscreen,
}

/// The cursor over the picture. Shells retain the pointer over controls.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CursorKind {
    #[default]
    Default,
    Hidden,
    /// Panning is available (an open hand) — shown when the image is zoomed past the
    /// window so a drag would pan it.
    Grab,
    /// Actively dragging to pan (a closed hand).
    Grabbing,
    /// Over a clickable affordance (e.g. the Cancel-scan chip).
    Pointer,
    /// Over a PDF page's selectable text, or selecting it (an I-beam; task #182).
    Text,
}

/// A scroll delta, carrying the same distinction winit's `MouseScrollDelta` does — the core needs
/// it because a line-precise wheel and a pixel-precise trackpad swipe use different zoom/pan steps.
/// **Pixels**: a trackpad two-finger swipe (tens of pixels per event): a Mac's, or on Windows a
/// precision touchpad's through Direct Manipulation (blaze-app's `touchpad.rs`, task #158).
/// **Lines**: a real mouse wheel (~1 notch), and on Windows an older non-precision touchpad's
/// swipe (winit reports both as lines). Both honor the `Scroll wheel` = Pan/Zoom setting (Ctrl
/// flips it).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ScrollDelta {
    Lines { x: f32, y: f32 },
    Pixels { x: f32, y: f32 },
}

/// Two fingers on a trackpad, for a shell that's told more than how far they go: which [`CoreEvent::Scroll`]s are one movement.
/// Without these, one ends when nothing has come for a moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Touch {
    /// They came down.
    Down,
    /// They left. It may glide on after that.
    Lifted,
    /// It doesn't glide any more, or they left without going anywhere.
    Over,
}

/// Which chrome dialog the shell should present — the shell-neutral mirror of the
/// existing `dialog::DialogKind`. (The *payload* each needs — settings form, error
/// text, progress handles — is `NS-later`: those types still live in the shell.)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind {
    About,
    Settings,
    /// Destructive-action confirm (e.g. delete).
    Confirm,
    /// An error / informational message.
    Message,
    /// Password entry (e.g. an encrypted archive).
    Password,
    /// Ask-about-image text entry (task #44): a multi-line question about the current
    /// photo, answered by the describe backend.
    AskImage,
    /// Indeterminate "opening…" progress.
    Loading,
    /// Determinate folder-scan progress.
    Scanning,
    /// Export mode's **Custom…** size (task #89, rung 2): resize by long edge, width, height
    /// or percentage. The shell pulls its starting values from `AppCore::export_size_dialog`
    /// and answers [`DialogResult::ExportSizeChosen`].
    ExportSize,
    GoToPage,
    /// A date in a photo library (task #267). Only the Mac has those.
    GoToDate,
    /// Which album photos go into (task #258): `AppCore::album_choices`. Only the Mac has those.
    ChooseAlbum,
    /// The name of an album, a new one or one that's there: `AppCore::naming`. Only the Mac has those.
    NameAlbum,
    /// Esc in full screen asks before it quits (task #244).
    QuitPrompt,
    /// Quitting would lose what's selected (task #275).
    LoseSelection,
    /// After copying a photo: include the original file?
    /// ([`crate::frame_capture::COPY_PROMPT`])
    CopyPrompt,
    /// Renaming many files (task #369): `AppCore::rename_view` and what's beside it.
    RenameMany,
    /// The name of the file on screen, for another one: `AppCore::file_to_name` and `name_file`.
    NameFile,
    /// One of them can't be renamed: [`CoreEffect::ShowRenameQuestion`].
    RenameQuestion,
    /// [`CoreEffect::ShowRenameInterrupted`].
    RenameInterrupted,
}

/// The selection, as menus and the Thumbnails panel need it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SelectionState {
    /// How many are selected.
    pub count: usize,
    /// The photo on screen is one of them.
    pub here: bool,
    /// They're listed: the Thumbnails panel shows only those, or Browse does.
    pub only: bool,
    /// Some of them are files, so they can be moved or trashed.
    pub files: bool,
}

/// The runtime, app-driven state of the native menu — everything `main.rs` mirrors
/// onto the live `muda` items today (`App::refresh_*` + `ViewChecks`). Emitted as a
/// single [`CoreEffect::SetMenuState`] so a shell (muda now, AppKit later) can keep
/// its check/enabled marks in sync without the core knowing the menu's mechanism.
///
/// Models *semantics*, not menu widgets: the one-of-three scale group is a
/// [`ScaleMode`]; the info/panel toggles are independent booleans (the basic line
/// and the Inspector's Details tab decoupled in task #54) — the shell maps those
/// onto its individual items.
///
/// Not `Copy`: the Edit ▸ Undo label (`undo`) is an owned `String` (it names the specific file,
/// e.g. "Undo Delete a.jpg"), so this clones instead — it's built at most once per menu-state
/// change, never on the photo hot path.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MenuState {
    /// View ▸ scale group (exactly one checked).
    pub scale: ScaleMode,
    /// View ▸ Show Image Info — the ephemeral basic `i` line.
    pub info_basic: bool,
    /// View ▸ Show Detailed Info — the Inspector open on its Details tab (checked
    /// even while `Tab`-hidden: hidden ≠ closed, and Hide Panels explains it).
    pub info_full: bool,
    /// View ▸ Hide Panels — checked while rich panels are `Tab`-hidden (task #54).
    pub panels_hidden: bool,
    /// View ▸ Hide Panels — enabled only with a rich panel open (matches the
    /// `Tab` no-op with nothing to hide).
    pub hide_panels_enabled: bool,
    /// View ▸ Recursive (This Folder).
    pub recursive: bool,
    /// View ▸ Fullscreen (the borderless speed mode checkbox).
    pub fullscreen: bool,
    /// View ▸ Slideshow.
    pub slideshow: bool,
    /// View ▸ Show Toolbar — checked when the docked windowed toolbar is on (#61). A
    /// Windows/Linux-shell setting; macOS ignores it (it has a native toolbar).
    pub show_toolbar: bool,
    /// View ▸ Show Archives — checked when archives show as "doors" while browsing a
    /// folder (task #104), mirroring `settings.show_archives`. Always *enabled*, like Show
    /// Toolbar: a preference the user sets whenever they like, not derived from what's on
    /// screen. Defaulted off by the pure choke point; each shell overrides from settings.
    pub show_archives: bool,
    /// View ▸ Show Audio Files, the same way.
    pub show_audio: bool,
    /// View ▸ Show: the kinds of files that the viewer stops on (task #290), the same way.
    pub viewed: crate::media::Types,
    /// Each folder decides about code and data by itself. Nobody has chosen.
    pub code_by_folder: bool,
    /// Playback ▸ Play Folder (task #179), the same way.
    pub play_folder: bool,
    /// Playback ▸ Mute — checked when music, videos and Live Photos are silent (#38).
    pub mute_live_audio: bool,
    /// View ▸ Subtitles — checked when captions are on (task #90). Always *enabled*,
    /// like Mute: it's a preference the user sets whenever they like,
    /// not a property of what's on screen.
    pub subtitles: bool,
    /// Image ▸ Pin for Compare — enabled with a photo on screen (task #43).
    pub compare_pin_enabled: bool,
    /// Image ▸ Pin for Compare — checked while the current photo IS the pin.
    pub compare_pinned_here: bool,
    /// Image ▸ Compare with Pinned — enabled once a pin exists (the `Y` flip).
    pub compare_toggle_enabled: bool,
    /// File ▸ Save Rotation — enabled only with an unsaved rotation on a writable file.
    pub save_rotation_enabled: bool,
    /// File ▸ Export… — a still image is on screen (`AppCore::can_export`). Like
    /// `space_toggles_video`, `menu_state_from` leaves it false and the shells set it.
    pub export_enabled: bool,
    /// File ▸ Show Last Export in Finder/Explorer (task #89): something was exported this
    /// session.
    pub reveal_last_export_enabled: bool,
    /// File ▸ Show in Finder/Explorer selects an individual file or Blu-ray folder.
    pub reveal_enabled: bool,
    pub go_to_page_enabled: bool,
    /// Quick Sort and Delete apply only to individual files.
    pub file_actions_enabled: bool,
    /// File ▸ Stop Scanning — enabled only while a folder scan is streaming in.
    pub cancel_scan_enabled: bool,
    /// Edit ▸ Select Photo and what can be done with the selection (task #259). The shells set it
    /// from [`AppCore::selection_state`](crate::AppCore::selection_state).
    pub selection: SelectionState,
    /// Edit ▸ Undo — the dynamic title/enabled state mirroring the top of the undo
    /// stack: `None` = nothing to undo (disabled, shown as the bare "Undo"); `Some(label)`
    /// = enabled, the item titled with `label` — which now names the specific file (e.g.
    /// "Undo Delete a.jpg", long names middle-elided). Built by [`crate::undo::UndoAction::menu_label`].
    /// What File > Permanently Delete Trashed Items says, or `None` when there's nothing (task #412).
    pub trashed: Option<String>,
    pub undo: Option<String>,
    /// macOS only: whether native (Spaces) full-screen is engaged, so the shell can
    /// flip the item's "Enter/Exit Full Screen" label. Always `false` on Windows.
    pub native_fullscreen_engaged: bool,
    /// Whether the displayed item has live video playback that owns the Next keys
    /// ([`AppCore::space_toggles_video`](crate::AppCore::space_toggles_video), task #94:
    /// Space pauses and resumes instead of navigating). Two consumers:
    /// * Playback ▸ Skip to Next Item is shown only while it holds (macOS; the menu twin of
    ///   ⇧Space and the scrubber skip button — with no video, Image ▸ Next covers it).
    /// * The menu's shortcut hints for Next and Play/Pause swap
    ///   ([`Keymap::menu_hint`](crate::keymap::Keymap::menu_hint), task #142, every shell).
    ///
    /// Defaulted off by the pure choke point; each shell overrides it from
    /// `space_toggles_video()`.
    pub space_toggles_video: bool,
    /// View ▸ Export Mode — checked while Export mode is on (task #89).
    pub export_mode: bool,
    /// What `[` and `]` do right now, so View ▸ Slideshow Faster / Slower can say it: Export
    /// mode re-means them as the quality step (task #89).
    pub step_keys: StepKeys,
}

/// What the `[` / `]` pair does, for the two View-menu items that carry those keys. Outside
/// Export mode they pace the slideshow; in it they step the format's quality, PNG's
/// compression, or nothing (lossless, TIFF).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StepKeys {
    #[default]
    Slideshow,
    Quality,
    Compression,
    Inert,
}

impl StepKeys {
    /// The two items' titles, `[` first.
    pub fn labels(self) -> (&'static str, &'static str) {
        match self {
            StepKeys::Slideshow => ("Slideshow Faster", "Slideshow Slower"),
            StepKeys::Quality | StepKeys::Inert => ("Lower Quality", "Higher Quality"),
            StepKeys::Compression => ("Compress Faster", "Compress Smaller"),
        }
    }

    /// Whether the two items do anything.
    pub fn enabled(self) -> bool {
        self != StepKeys::Inert
    }

    /// The FFI code (swift-bridge carries no enums): 0 slideshow, 1 quality, 2 compression,
    /// 3 inert.
    pub fn code(self) -> u8 {
        self as u8
    }
}

/// What the right-click **photo context menu** should offer for the current photo (task
/// #41) — the shell-neutral description the host turns into a native popup (a muda `Menu`
/// now, an `NSMenu` later). The core fills it from live state on right-click; the shell
/// builds + shows the menu. Items whose target doesn't apply are simply omitted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ContextMenuState {
    /// A real photo is displayed (not the empty deck) — the per-photo items are shown. The
    /// core omits the whole menu when this is false, so `true` in practice today.
    pub has_image: bool,
    /// The current photo has a motion component (animated container / Live Photo) → include
    /// the Play/Pause item.
    pub has_motion: bool,
    /// The photo is checked → "Uncheck" (else "Check").
    pub selected: bool,
    /// Show in Finder/Explorer can select the file or Blu-ray folder.
    pub can_reveal: bool,
    /// Quick Sort needs an individual file.
    pub can_modify_file: bool,
    /// Currently in the borderless fullscreen speed mode → the Fullscreen item reads
    /// "Exit Fullscreen" (else "Enter Fullscreen"). Especially useful in fullscreen, where
    /// the menu bar is hidden and the only other way out is a keyboard shortcut.
    pub fullscreen: bool,
    /// A compare pin exists (task #43) → include "Compare with Pinned" (the `Y` flip).
    /// "Pin for Compare" is always offered (it reads "Unpin" when `pinned_here`).
    pub compare_pinned: bool,
    /// The displayed photo IS the pin → the pin item reads "Unpin from Compare".
    pub compare_pinned_here: bool,
    /// The displayed item can be exported (task #89, `AppCore::can_export`: a still, an
    /// archive entry, an animation — not a video or a door) → include "Export as PNG…".
    pub can_export: bool,
    /// A PDF page is displayed: the image copy reads "Copy Page as Image" (task #182).
    pub pdf_page: bool,
    /// Some of the page's text is selected → "Copy Text" leads the menu (task #182).
    pub has_text_selection: bool,
}

/// What to write to the system clipboard — the shell-neutral payload of
/// [`CoreEffect::WriteClipboard`]. The core builds this (decode + rotate is pure data
/// prep); the shell performs the actual platform write (Win32 `CF_DIBV5`/`CF_HDROP`,
/// `NSPasteboard`, or `arboard` text) so the core stays free of clipboard APIs.
#[derive(Clone, Debug)]
pub enum ClipboardPayload {
    /// A decoded RGBA8 image (`w*h*4`), plus the source file to also offer as a
    /// file-drop when one exists on disk (`None` for an archive entry → image-only).
    Image {
        rgba: Vec<u8>,
        w: u32,
        h: u32,
        file: Option<PathBuf>,
        /// Sanitized RGB profile for the pixel buffer. None means sRGB.
        icc: Option<Vec<u8>>,
        /// The animation this is a frame of, as a file, for apps that can show one (task #282).
        animation: Option<(blaze_decode::AnimationKind, Vec<u8>)>,
    },
    /// Plain text — a file path, an archive entry's name, or text recognized in the
    /// photo (task #45). `toast` overrides the shell's default "Copied …" feedback
    /// when the core knows better (e.g. "Copied text + 1 QR code"); `None` keeps the
    /// shell's path-based heuristic.
    Text { text: String, toast: Option<String> },
    /// Files and folders to paste somewhere, here or in Finder and Explorer (task #360). A folder has a slash at its end. `cut`: Paste moves them (Explorer's
    /// Preferred DropEffect). The host says `toast` once they're on the clipboard.
    Files {
        files: Vec<PathBuf>,
        cut: bool,
        toast: String,
    },
}

/// What the user did in a chrome dialog — the shell-neutral result the host hands the core
/// (via [`CoreEvent::DialogResolved`]) after it drives the dialog UI and extracts any payload
/// (the edited settings/keymap, a confirm answer). The core runs the reaction (apply settings,
/// confirm a delete, cancel an in-flight op) and emits the housekeeping effects (close the
/// dialog, cancel the worker). NS0 5.6 — the *results* half of the dialog seam, now core-owned.
/// (The password-submit case still spawns the archive worker, so it stays a shell path for now.)
#[derive(Clone, Debug)]
pub enum DialogResult {
    /// Esc / close button dismissed a dialog of this kind (cancels the matching in-flight op).
    Dismissed(Option<DialogKind>),
    /// Password entry submitted (archive unlock); `None` if extraction failed. The core shows the
    /// "Checking…" state and re-opens the pending archive with the entry (via `BeginArchiveOpen`).
    /// The password is a [`SecretString`](crate::SecretString) (zeroized, redacted `Debug`) so it
    /// never leaks through this `#[derive(Debug)]` enum (session-archive-password-cache).
    PasswordSubmitted(Option<crate::SecretString>),
    /// The password prompt's Cancel — abandon the pending archive.
    PasswordCancelled,
    /// An ask-about-image question was submitted (task #44): run it through the describe
    /// backend for the current photo. Empty/whitespace is ignored by the core.
    AskSubmitted(String),
    /// A live edit from an auto-saving Settings window (both shells — no Save button):
    /// apply + persist the payload immediately, but the window stays open, so no
    /// `CloseDialog` is emitted. The settings payload is boxed: it rides inside
    /// [`CoreEvent`], which travels on every keypress — the rare dialog result pays the
    /// indirection so the hot event stays small (clippy `large_enum_variant`).
    SettingsEdited {
        settings: Option<Box<crate::settings::Settings>>,
        keymap: Option<Keymap>,
    },
    /// Settings dialog's Cancel, or the window closing in an auto-saving shell (where
    /// edits were already applied live, so "cancel" only clears the dialog-open state).
    /// Its Esc goes through [`DialogResult::Dismissed`].
    SettingsCancelled,
    /// The archive "Opening…" dialog's Cancel.
    LoadingCancelled,
    /// The folder "Scanning…" dialog's Cancel.
    ScanningCancelled,
    /// A Confirm dialog answered (`true` = the destructive action was confirmed).
    ConfirmAnswered(bool),
    /// The [`CoreEffect::ShowQuitPrompt`] question answered: quit, or leave full screen.
    /// `remember` makes that what Esc does from now on.
    QuitAnswered {
        quit: bool,
        remember: bool,
    },
    /// The [`DialogKind::ChooseAlbum`] list answered.
    AlbumChosen(crate::library_change::AlbumChosen),
    /// The [`DialogKind::NameAlbum`] question answered.
    AlbumNamed(String),
    /// The [`CoreEffect::ShowLoseSelection`] question answered: `true` = quit.
    LoseSelectionAnswered(bool),
    /// The [`DialogKind::CopyPrompt`] answered: whether Copy includes the original file.
    CopyAnswered {
        with_file: bool,
        remember: bool,
    },
    /// The Custom… size dialog's OK (task #89): the size to export at.
    ExportSizeChosen(crate::export_panel::SizeChoice),
    PageChosen {
        deck: u64,
        page: usize,
    },
    DateChosen {
        deck: u64,
        when: crate::dates::When,
    },
    /// A Message (or any other) dialog's OK / close.
    Closed,
}

/// An intent-level event delivered *to* the core by the shell. The winit shell would
/// translate `WindowEvent`s into these; the AppKit shell would translate `NSEvent`s /
/// gesture recognizers — the core handles both identically.
#[derive(Clone, Debug)]
pub enum CoreEvent {
    /// A physical key went down (OS auto-repeat reported via `repeat`, which the core
    /// ignores for held actions just like the winit handler does today).
    KeyDown {
        key: BlazeKey,
        mods: Modifiers,
        repeat: bool,
    },
    /// A physical key was released.
    KeyUp { key: BlazeKey },
    /// The window lost focus — the core clears held keys (the focus-loss release net).
    FocusLost,
    /// The OS light/dark theme changed (winit `ThemeChanged` / AppKit
    /// `viewDidChangeEffectiveAppearance`), or its initial value at startup. The core
    /// re-resolves the `Appearance` preference (task #46) and re-themes the HUD +
    /// letterbox when the effective theme actually flipped.
    OsThemeChanged { dark: bool },
    /// A clock tick (held-key pacing / slideshow dwell are evaluated against it).
    Tick(Instant),
    /// The shell is about to draw and wants the core's current frame decision.
    Redraw,
    /// The surface resized (or its backing scale changed): the core updates the viewport + the
    /// fit box, reconfigures the swapchain (`renderer.resize`), rescales the CPU overlays on a
    /// scale change, and debounces a crisp decode-to-fit. The host does its platform-specific
    /// surface bits around this (the macOS EDR re-assert + the redraw) — see the winit shell.
    Resized { width: u32, height: u32, scale: f32 },
    /// Pointer moved (un-hides the cursor; may pan while dragging).
    PointerMoved { x: f32, y: f32 },
    /// Scroll wheel / two-finger scroll — pan or zoom per the `Scroll wheel` setting (Ctrl flips
    /// it), with the line-vs-pixel distinction the core needs for the right step size.
    Scroll(ScrollDelta),
    /// Where a movement of two fingers begins and ends.
    Touch(Touch),
    /// Pinch / magnify gesture (zoom).
    Pinch { delta: f32 },
    /// Trackpad twist (rotate gesture), counterclockwise positive: rolls a 3D model about the
    /// line of sight. Does nothing to a photo.
    Twist { degrees: f32 },
    /// Double-tap / double-click (toggle 1:1 ↔ fit).
    DoubleTap,
    /// A touch pan ended in a flick: keep panning, decaying, until it stops or reaches an
    /// edge. Velocity is physical px/sec. **Touch only** — a trackpad's momentum already
    /// arrives from the OS as more [`CoreEvent::Scroll`], so feeding this from scroll would
    /// decelerate a Mac twice.
    PanFling { vx: f32, vy: f32 },
    /// A pinch was released while still changing scale: keep zooming, decaying, about the
    /// last pointer position (the finger midpoint). `v_log` is in log space — e-folds per
    /// second — because zoom is multiplicative. **Touch only**, and unconventional: see
    /// [`ZoomInertia`](crate::ZoomInertia).
    ZoomFling { v_log: f32 },
    /// Files dropped onto the window.
    DroppedPaths(Vec<PathBuf>),
    /// A menu item was chosen — routed through the same [`Action`] vocabulary as keys.
    MenuAction(Action),
    /// The shortcut editor committed a new keymap (Keymap already lives in the core).
    KeymapSubmitted(Keymap),
    /// A chrome dialog resolved (Save/Cancel/OK/Esc) — the host drove the UI + extracted any
    /// payload; the core runs the reaction + emits the close/cancel effects. NS0 5.6.
    DialogResolved(DialogResult),
    /// The streaming directory-scan worker produced a growing playlist snapshot (NS0 5.6 Step 3).
    /// The host owns the worker thread + generation check; the core filters deleted items, then
    /// bootstraps the playlist on the first non-empty batch (`scan_bootstrapped`) or extends it.
    ScanBatch(crate::scan::Resolved),
    /// The streaming directory scan finished (NS0 5.6 Step 3): the core resumes normal prefetch
    /// and — if nothing was ever shown and the deck is empty — restores the "Press O to open" hint.
    ScanDone,
    /// A background archive open resolved to a non-empty playlist (NS0 5.6 Step 3): the core
    /// installs it (`rebuild_playlist`) and forgets any pending password. The host owns the worker
    /// thread + generation check + closing the progress dialog; the *failure* cases (empty /
    /// password-required / cancelled / error) stay host-side (they drive native dialogs).
    ArchiveResolved(crate::scan::Resolved),
    /// A dialog was cancelled / dismissed.
    CancelDialog,
    // NS-later (payload types still in the shell or other crates):
    //   Started { surface, size, scale, refresh_hz, edr_headroom }  — GPU surface handle
    //   Open(LaunchInput)            — blaze-core::open (ADR-019)
    //   SettingsSubmitted(Settings)  — settings form (shell)
    //   PasswordSubmitted(String)    — paired with the archive open flow
    //   DialogResult(..)             — per-dialog result payloads
}

/// A film of the open photo library that will be wanted soon.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilmAhead {
    pub id: String,
    /// A Live Photo's.
    pub motion: bool,
    /// `false`: only if it's on this Mac already.
    pub may_download: bool,
}

/// An effect the core asks the shell to carry out. The core never touches the window,
/// menu, dialogs, or panels directly — it returns these and the shell (on its main
/// thread/actor) executes them.
#[derive(Clone, Debug)]
pub enum CoreEffect {
    /// Request a redraw on the next opportunity.
    RequestRender,
    /// Set when the core next wants to be ticked: `Some(at)` → wake at that instant (held-key
    /// pacing / slideshow dwell / the animation's next-frame deadline), `None` → go idle until
    /// the next real event. Emitted by the `Tick` handler; the host takes the min of this and any
    /// host-side wake (e.g. the winit shell's dialog-repaint deadline) for its control-flow.
    SetWake(Option<Instant>),
    /// Set the window title.
    SetTitle(String),
    /// Set the pointer cursor.
    SetCursor(CursorKind),
    /// Switch window presentation mode.
    SetWindowMode(WindowMode),
    /// Hide the window (Esc teardown step, before exit).
    HideWindow,
    /// A file has gone to the Trash, or with `undone` has come back. The Mac has a sound for each. Windows and Linux have none.
    TrashSound { undone: bool },
    /// Quit the application (clean teardown — privacy #6).
    Quit,
    /// Open the native file picker (images + archives filter) at `start_dir`. The shell
    /// runs the modal panel and re-enters the core with the picked paths.
    OpenFilePanel { start_dir: PathBuf },
    /// Open the native folder picker at `start_dir`.
    OpenFolderPanel { start_dir: PathBuf },
    /// Let the system connect to a folder on another computer (task #432). Who signs in there and with what stays between it and the system.
    ConnectToServer,
    /// Run the native **save** dialog for an export (task #89): start in `start_dir`, offer
    /// `suggested_name`, and allow only `extension`'s file type (`"png"` / `"jpg"`, no dot).
    /// The shell answers via `AppCore::save_panel_resolved` with the same `request_id`
    /// (`None`/empty = cancelled). OS recent-file history must be suppressed where the
    /// platform allows (export-plan.md § 3.6).
    ShowSavePanel {
        request_id: u64,
        start_dir: PathBuf,
        suggested_name: String,
        extension: &'static str,
    },
    /// Start opening an archive off the event loop (NS0 5.6 Step 3): the host spawns the worker
    /// (a `.zip` is synchronous; a `.7z` decompresses on a thread after a RAM pre-flight), holds
    /// the progress-dialog handle + generation, and feeds the result back as `ArchiveResolved` (or
    /// drives the failure dialogs). `password` is `Some` only on a re-open with an entered password.
    /// Open the Mac's Photos library, after asking for access if nobody has yet (task #88). The
    /// host answers with `AppCore::open_library`.
    OpenPhotosLibrary,
    /// Show a photo of the open library in Apple's Photos (task #88).
    ShowInPhotos(String),
    BeginArchiveOpen {
        path: PathBuf,
        /// A [`SecretString`](crate::SecretString) (zeroized, redacted `Debug`) so the password
        /// never leaks through this `#[derive(Debug)]` enum (session-archive-password-cache).
        password: Option<crate::SecretString>,
    },
    /// Start scanning a folder off the event loop (NS0 5.6 Step 3): the host spawns the streaming
    /// walk worker, holds its handle + generation + progress dialog, and feeds snapshots back as
    /// `ScanBatch` / `ScanDone`.
    BeginDirScan {
        source: Source,
        cursor: Cursor,
        /// Only an explicit open requested while unpinned may update picker history.
        remember_folder: bool,
    },
    /// Present a chrome dialog (payload is `NS-later`; see [`DialogKind`]).
    ShowDialog(DialogKind),
    /// Present the permanent-delete confirmation for `name` (NS0 5.6 / #131 A.3). Unlike the
    /// generic payload-free [`ShowDialog(Confirm)`](Self::ShowDialog) — whose handler only
    /// forwards the *kind* — this **snapshots the file name** into the effect, so the shell
    /// renders "Permanently delete '{name}'?" without an order-sensitive side channel or a stale
    /// re-read. The core has already armed `pending_confirm_delete`; the shell's Yes answer
    /// routes back through `ConfirmAnswered(true)` to the core `do_delete(.., true)` as before.
    ShowDeleteConfirm {
        name: String,
        /// It's about several: `name` says how many ("3 photos") and isn't a file's name.
        many: bool,
        /// Only to the Trash, from where Undo brings them back. Otherwise it's for good.
        to_trash: bool,
        /// They were to go to the Trash, and it won't take them or there's none. The question says so, as nobody has asked for more than that:
        /// [`not_to_trash`](crate::batch::not_to_trash) has the words.
        no_trash: bool,
    },
    /// Somebody has opened a file in Browse that Blaze can't show (task #411). Ask the system which program opens a name with this ending, **without touching
    /// the file**, then [`AppCore::elsewhere_question`](crate::AppCore::elsewhere_question) for the words, and show it with its buttons. The answer goes to
    /// [`AppCore::elsewhere_answer`](crate::AppCore::elsewhere_answer).
    AskOpenElsewhere(PathBuf),
    /// Open it with the program that was named in that question, and with no other.
    OpenElsewhere(PathBuf),
    /// What was thrown away in this session is to go for good (task #412). `title` is the question, and `text` goes below it. Buttons: Cancel, the default, and Delete
    /// Permanently. The answer comes back as for [`ShowDeleteConfirm`](Self::ShowDeleteConfirm).
    ShowDeleteTrashed { title: String, text: String },
    /// While many files are renamed (task #369), one can't be. Buttons: Skip This File, the default, Try Again and Stop Renaming, with a box "Skip others
    /// with the same problem". The answer goes to [`AppCore::rename_answer`](crate::AppCore::rename_answer), and the renaming waits for it.
    ShowRenameQuestion { title: String, text: String },
    /// Blaze or the computer had stopped in the middle of a renaming. Buttons: Put Old Names Back, the default, Finish Renaming and Leave as It Is. The
    /// answer goes to [`AppCore::rename_after_crash`](crate::AppCore::rename_after_crash).
    ShowRenameInterrupted { title: String, text: String },
    /// Esc in full screen: ask "Quit Blaze Viewer?" with `message` under it, a "Remember my
    /// choice" checkbox, and the buttons Leave Full Screen and Quit, the default. Esc on the
    /// question closes it and changes nothing.
    ShowQuitPrompt { message: String },
    /// Ask "Quit Blaze Viewer?" with `message` under it, and the buttons Keep Browsing, the default,
    /// and Quit. Esc is Keep Browsing. Nothing to do when that question is already on screen.
    ShowLoseSelection { message: String },
    /// Leave the Mac's own full screen, which the host controls.
    LeaveNativeFullscreen,
    /// A video failed because Windows lacks the codec, and a Microsoft Store extension
    /// adds it. The shell explains `message` and offers a button that opens `store_url`
    /// (an `ms-windows-store:` link). Only the Windows Media Foundation route emits it.
    OfferCodecExtension { message: String, store_url: String },
    /// Close the open dialog.
    CloseDialog,
    /// Put the open password dialog into its "Checking…" state (while the just-entered password is
    /// validated — a zip is synchronous, a 7z re-opens off-thread). NS0 5.6. No-op if not a password
    /// dialog.
    SetDialogChecking,
    /// Cancel the in-flight directory scan (request the worker stop + drop its handle). Emitted
    /// when the Scanning dialog is dismissed / cancelled. No-op if no scan is running. NS0 5.6.
    CancelScan,
    /// Cancel the in-flight archive open (request the worker stop; the poll frees it). Emitted
    /// when a dialog dismiss / the Loading-cancel abandons an open. No-op if none. NS0 5.6.
    CancelArchiveLoad,
    /// Sync the native menu's check/enabled marks.
    SetMenuState(MenuState),
    /// A **natively-presented** rich panel's visibility or content changed (task #54,
    /// mac-first): a marker telling the host to re-pull the panel model (`help_rows` /
    /// `help_visible`, etc.) and update its native view. Emitted only when the host has
    /// declared it presents that panel natively (so the core suppressed the panel's HUD
    /// rasterization); the winit shell, which keeps the HUD panels, never sees it.
    PanelsChanged,
    /// Surface a user-facing error (message dialog / toast).
    ReportError(String),
    /// Write an image or text payload to the system clipboard (an explicit user Copy /
    /// Copy File Path command — never the view path). The shell does the platform write
    /// and surfaces the success/failure toast.
    WriteClipboard(ClipboardPayload),
    /// Bring the clipboard's files to `AppCore::browse_paste`, with a slash at the end of a folder. `moving` is Option-Command-V. Files that
    /// were cut are moved, too.
    PasteFiles { moving: bool },
    /// Speak this text aloud (task #159, the "Speak descriptions" setting): what the Describe
    /// tab shows for the parked photo, already cleaned for a voice (`describe::speakable`).
    /// It replaces anything still being spoken. Shells use the OS's own on-device voice
    /// (macOS: `AVSpeechSynthesizer`, or a VoiceOver announcement while VoiceOver runs;
    /// Windows: SAPI). Linux has no speech: a no-op, and the setting is hidden there.
    Speak(String),
    /// Stop speaking at once (navigation, a held nav key, the Describe tab closing, or the
    /// setting turned off). Harmless when nothing is playing.
    StopSpeech,
    /// Reveal a file or disc folder in the OS file manager — open its parent and select it
    /// (macOS `NSWorkspace`/`open -R`, Windows `explorer /select`, Linux best-effort
    /// `xdg-open <dir>`). An explicit user command on a path already being viewed: it only
    /// launches the file manager, never reads pixels or writes a trace (privacy #2, same
    /// category as Copy File Path). The shell handles the platform-specific launch.
    RevealPath(PathBuf),
    /// Show the right-click **photo context menu** at the cursor (task #41). The core emits
    /// this on a secondary-click over a photo, carrying the item description; the shell builds
    /// a native popup from it (a muda `Menu` at the cursor now, an `NSMenu` later) whose clicks
    /// arrive as `MenuAction`s on the shared dispatch path — no parallel wiring.
    ShowContextMenu(ContextMenuState),
    /// Start (or restart) the Live Photo's audio — its companion `.mov` track — at `at_secs`,
    /// replacing any currently-playing clip. The shell owns the `AVAudioPlayer` handle (an ObjC
    /// object that can't live in the platform-neutral core); the core only decides *when* audio
    /// should play and from *where* (task #38). A no-op on non-macOS (the stub player).
    StartLiveAudio { path: PathBuf, at_secs: f64 },
    /// Stop and drop the Live Photo audio (navigate away / pause-to-step / mute / finish).
    StopLiveAudio,
    /// Pause the playing Live Photo audio, leaving it resumable at the same position.
    PauseLiveAudio,
    /// Resume the paused Live Photo audio.
    ResumeLiveAudio,
    /// Open the **video item's** audio track, PAUSED, for the playing `VideoSession`
    /// (task #79 phase 5). The shell owns the platform player (WinRT `MediaPlayer`)
    /// and reports its clock back ~4×/s via `AppCore::video_audio_clock` — the audio
    /// side of the core⇄shell clock bridge. `muted` applies the user's mute state at
    /// open (the clock still runs muted, so A/V sync is mute-independent). `input`
    /// is the same container the video producer reads: a path for a loose file, or
    /// an archive entry's `Arc`-shared in-RAM bytes (one copy feeds both pipelines).
    StartVideoAudio {
        initial_track: Option<blaze_decode::TrackLocator>,
        input: crate::video::VideoInput,
        session_id: crate::video::VideoSessionId,
        muted: bool,
    },
    /// Open a **track** for playback (task #179, audio plan §8.1): paused and prerolled at
    /// `start`, on the restricted input only. Pause, resume, seek, mute and stop are the
    /// video-audio effects below, with the same session id, and the clock comes back through
    /// `AppCore::video_audio_clock`; the length through `AppCore::audio_track_duration`.
    /// `gain` is the movie volume, already 0 when `muted`.
    StartAudio {
        session_id: crate::video::VideoSessionId,
        input: blaze_decode::AudioInput,
        muted: bool,
        gain: f32,
        start: std::time::Duration,
    },
    /// Switch the playing video's audio to picker row `row` (task #99) — `A` / `Shift+A`.
    ///
    /// The core decides WHICH row and stops there: it cannot perform the switch. The player
    /// lives in the shell, the two macOS routes reach a track by different locators (a
    /// container stream index vs. a serialized AVMediaSelectionOption), and the switch can
    /// be refused. The shell does it and reports back via `AppCore::audio_track_switched`,
    /// which is the same path the Playback ▸ Audio menu takes — so a key and a click cannot
    /// drift apart.
    SelectAudioTrack { row: usize },
    /// Drop the video audio player (session ended / stopped / navigated away).
    StopVideoAudio,
    /// Pause the video audio (session paused or rebuffering — freeze together).
    PauseVideoAudio,
    /// Seek the video audio to `position` (task #79 phase 6). The ack is implicit:
    /// the clock bridge ignores samples until one reports a position near the
    /// target, so a stale pre-seek sample can never re-anchor the session.
    SeekVideoAudio { position: std::time::Duration },
    /// Start/resume the video audio (session entered `Playing` — resume together).
    ResumeVideoAudio,
    /// Play faster or slower from here on, whatever plays: a film, its sound or a song (task #201).
    /// Comes after the effect that starts a player, which starts at 1.
    SetPlaybackSpeed(f32),
    /// Mute/unmute the video audio in place (the mute toggle while a video plays).
    SetVideoAudioMuted(bool),
    // ── macOS native video (task 79.9) ───────────────────────────────────────
    // On macOS the whole media pipeline is the shell's native `AVPlayer` +
    // `AVPlayerLayer` (system decode/color/HDR/audio/timing/seeking) — NOT the
    // Windows/Linux `VideoSession` + its separate audio player (the effects
    // above). These command that player; `AppCore` keeps only a passive
    // `NativeVideoProxy` mirror (see `video_native`). Every command carries a
    // `session_id` so a stale player is ignored; seeks carry a `generation` token
    // so a superseded seek's async completion can't affect the current session.
    // AVPlayer is the single timing authority — the core issues no position, only
    // relative/fractional intent it resolves against its own clock.
    /// Open `path` in the native player for `session_id`, honoring `muted`. The
    /// shell opens paused, prerolls, reveals the layer on the first displayable
    /// frame, then plays (so audio never leads the picture over the poster).
    PlayVideo {
        path: PathBuf,
        session_id: crate::video::VideoSessionId,
        muted: bool,
        /// Session-only resume position in seconds (task #94.2): the shell seeks
        /// the player here before revealing/playing. `0.0` = play from the start.
        start_secs: f64,
    },
    /// Play a video from **in-RAM bytes** — an archive (ZIP/7z) entry, which has no file
    /// URL (task #30 macOS parity). The container bytes are stashed for the shell to pull
    /// (`AppCore::take_pending_video_bytes`), then served to `AVPlayer` through a custom
    /// resource loader — never extracted to disk (privacy #2). `name` carries the entry's
    /// real extension so the shell can resolve the content type.
    PlayVideoBytes {
        name: String,
        session_id: crate::video::VideoSessionId,
        muted: bool,
        /// Session-only resume position in seconds (task #94.2); see [`Self::PlayVideo`].
        start_secs: f64,
    },
    /// Play a video of the open photo library, or with `motion` the film of a Live Photo (task #88).
    /// There's no file: the shell asks Photos for `id`, which may take a while or fail, and says so
    /// through `native_video_failed`. A [`Self::StopVideo`] calls that off as well.
    /// How far the slide on screen is, when that has changed other than by the time that has passed.
    SlideProgress(Option<crate::slide_motion::Progress>),
    /// The next slide's, or none any more. It's got ready, and only shown when it's played.
    PrepareLibraryVideo(Option<FilmAhead>),
    PlayLibraryVideo {
        /// `false`: only if it's on this Mac already.
        may_download: bool,
        id: String,
        motion: bool,
        session_id: crate::video::VideoSessionId,
        muted: bool,
        /// See [`Self::PlayVideo`].
        start_secs: f64,
    },
    /// Open a video in the macOS **sample-buffer presenter** (video-overhaul Phase 3):
    /// FFmpeg (in Rust) demuxes the container AVFoundation can't open (MKV/WebM), Swift
    /// wraps the compressed packets into `CMSampleBuffer`s and hands decode to
    /// VideoToolbox via an `AVSampleBufferDisplayLayer` — the DoVi/HDR end-state for the
    /// containers the plain `AVPlayer` route (`PlayVideo`) can't demux. `input` is stashed
    /// FFI-side (like [`Self::StartVideoAudio`]) for the host to open the demuxer off the
    /// main actor via `open_stashed_demux(session_id)`; the shell reveals on the first
    /// displayable frame and reports state back through the shared `native_video_*`
    /// callbacks (so the core reuses the `Native` proxy). A classified open/decode failure
    /// falls back to the Session route, exactly as the `AVPlayer` route does (level 2).
    PlaySampleBuffer {
        input: crate::video::VideoInput,
        session_id: crate::video::VideoSessionId,
        muted: bool,
        /// Session-only resume position in seconds (task #94.2); see [`Self::PlayVideo`].
        start_secs: f64,
    },
    /// Ask the shell to generate a **poster** frame for a macOS archive (ZIP/7z) video
    /// (task #30). The core stashed the entry's in-RAM bytes for the shell to pull
    /// (`AppCore::take_pending_poster_bytes`); the shell grabs a frame via
    /// `AVAssetImageGenerator` off the same resource loader and returns the pixels through
    /// `AppCore::video_poster_ready`, which feeds them into the resident ring. `max_edge`
    /// caps the poster's long edge to the decode-fit target. RAM-only (privacy #2).
    RequestVideoPoster {
        request_id: u64,
        item: usize,
        name: String,
        max_edge: u32,
    },
    /// Get the frame at `at_secs` out of the native player, for a description (task #295). A photo
    /// library's video has no file that the core could read it from. The shell answers with
    /// `AppCore::library_frame_ready`, without pixels when it can't.
    GrabVideoFrame {
        request_id: u64,
        session_id: crate::video::VideoSessionId,
        at_secs: f64,
        /// The longest edge that's of any use.
        max_edge: u32,
    },
    /// Pause the native player (`P` while playing; rebuffer never applies — the
    /// system player owns buffering).
    PauseVideo {
        session_id: crate::video::VideoSessionId,
    },
    /// Resume the native player (`P` while paused).
    ResumeVideo {
        session_id: crate::video::VideoSessionId,
    },
    /// Seek by a signed delta from the player's current time (the ±2 s / Shift
    /// ±10 s arrow-seek + hold-scrub). The core owns the delta magnitude; the
    /// shell resolves it against `AVPlayer`'s clock and clamps to the seekable
    /// range. `generation` supersedes any older in-flight seek.
    SeekVideoBy {
        session_id: crate::video::VideoSessionId,
        generation: crate::video::SeekGeneration,
        delta_ms: i64,
    },
    /// Absolute position on the playback clock (e.g. an authored chapter). Same
    /// generation contract as [`SeekVideoBy`](Self::SeekVideoBy).
    SeekVideoTo {
        session_id: crate::video::VideoSessionId,
        generation: crate::video::SeekGeneration,
        position: std::time::Duration,
    },
    /// Frame-step while paused (native `AVPlayerItem.step(byCount:)`; the shell
    /// honors `canStepForward`/`canStepBackward` and no-ops when unsupported).
    StepVideo {
        session_id: crate::video::VideoSessionId,
        forward: bool,
    },
    /// Mute/unmute the native player in place.
    SetVideoMuted {
        session_id: crate::video::VideoSessionId,
        muted: bool,
    },
    /// Tear down the native player (navigate away / delete / stop / failure). The
    /// shell hides + detaches the layer and cancels all observers; stale callbacks
    /// are rejected by `session_id`.
    StopVideo {
        session_id: crate::video::VideoSessionId,
    },
    /// Run a platform command in the host. Quit tears down the window,
    /// Documentation opens the system browser, and ToggleToolbar changes the
    /// docked Windows/Linux toolbar and reserves its space in the viewport.
    ShellFlowAction(Action),
    // NS-later (payload types still in the shell or other crates):
    //   UpdateDialog(DialogUpdate)        — progress ticks into an open dialog
    //   ShowNativeAbout(AboutInfo)         — the standard NSApplication about panel
}

/// The core's decision for a physical key-down, routed by the resolved [`Action`]'s
/// [`ActionKind`]. The pure output of [`resolve_key_down`]: the shell *executes* it (run
/// the command, begin hold-to-blaze, or start tracking a held key), but the decision itself
/// is shell-neutral — winit and AppKit resolve a key identically.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyResolution {
    /// No binding (or an ignored OS auto-repeat) — do nothing.
    Ignore,
    /// Run a one-shot command now (rotate, copy, toggle a panel, open Settings, …).
    OneShot(Action),
    /// Begin hold-to-blaze navigation: fire once now, then repeat while the key is held.
    NavStart(Action),
    /// Begin tracking a continuous held action (pan/zoom, applied each frame).
    HeldStart(Action),
    /// Begin an animation frame-step: step one frame now, then repeat while held to
    /// scrub through the frames (`,` / `.`).
    FrameStepStart(Action),
    /// Step once now, then repeat on an accelerating schedule while held: the slideshow
    /// interval `[` / `]` (task #140).
    RepeatStart(Action),
}

/// Resolve a physical key-down against the loaded keymap — the pure heart of the input
/// path, identical on every shell (the winit handler and the future AppKit one both call
/// this). Encapsulates two input-layer policies so no shell has to re-implement them:
///
/// - **OS auto-repeat is ignored** (`repeat == true` → [`KeyResolution::Ignore`]) so a
///   held key can't queue duplicate dispatches; held actions drive their own repeat from
///   the frame loop, and nav its hold-to-blaze.
/// - **An unbound chord resolves to `Ignore`** — including a Cmd/⌘ chord with no binding,
///   so holding ⌘ never falls through to a bare-key action (the [`Modifiers::logo`] rule).
pub fn resolve_key_down(
    keymap: &Keymap,
    key: BlazeKey,
    mods: Modifiers,
    repeat: bool,
) -> KeyResolution {
    let action = keymap.action_for(&mods.chord_with(key));
    // With Command or Ctrl it's a step for each press, and for each repeat by the system. macOS says nothing when a key is let go of that was pressed with Command,
    // and a photo that goes on being zoomed until then would never stop.
    if let Some(zoom @ (Action::ZoomIn | Action::ZoomOut)) =
        action.filter(|_| mods.ctrl || mods.logo)
    {
        return KeyResolution::OneShot(zoom);
    }
    if repeat {
        return KeyResolution::Ignore;
    }
    match action {
        None => KeyResolution::Ignore,
        Some(action) => match action.kind() {
            ActionKind::OneShot => KeyResolution::OneShot(action),
            ActionKind::Nav => KeyResolution::NavStart(action),
            ActionKind::Held => KeyResolution::HeldStart(action),
            ActionKind::FrameStep => KeyResolution::FrameStepStart(action),
            ActionKind::Repeat => KeyResolution::RepeatStart(action),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_default_is_none() {
        assert_eq!(Modifiers::default(), Modifiers::NONE);
    }

    #[test]
    fn modifiers_build_the_same_chord_the_keymap_is_indexed_by() {
        // The bridge a shell uses: (key, mods) → KeyChord must equal a directly-built
        // chord, so a keymap lookup resolves identically however the chord was formed.
        let mods = Modifiers {
            ctrl: true,
            shift: true,
            alt: false,
            logo: false,
        };
        let via_mods = mods.chord_with(BlazeKey::KeyR);
        let direct = crate::KeyChord::new(BlazeKey::KeyR, true, true, false, false);
        assert_eq!(via_mods, direct);

        // And that chord resolves through the real default keymap (Shift+Ctrl... here
        // Ctrl+Shift+R is unbound by default; use a known one instead).
        let copy = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        }
        .chord_with(BlazeKey::KeyC);
        assert_eq!(Keymap::defaults().action_for(&copy), Some(Action::Copy));
    }

    #[test]
    fn logo_chord_is_distinct_from_a_ctrl_chord() {
        // Guards the Cmd-vs-Ctrl distinction at the contract layer: ⌘C and Ctrl+C are
        // different chords, so a Mac ⌘ shortcut can't fall through to a Ctrl action.
        let cmd_c = Modifiers {
            logo: true,
            ..Modifiers::NONE
        }
        .chord_with(BlazeKey::KeyC);
        let ctrl_c = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        }
        .chord_with(BlazeKey::KeyC);
        assert_ne!(cmd_c, ctrl_c);
        assert_eq!(Keymap::defaults().action_for(&ctrl_c), Some(Action::Copy));
        assert_eq!(Keymap::defaults().action_for(&cmd_c), None);
    }

    #[test]
    fn menu_state_default_is_the_launch_state() {
        // Fresh launch: nothing pending, fit mode, no overlays — mirrors how the menu
        // handles start (Save Rotation / Stop Scanning / Undo all disabled).
        let m = MenuState::default();
        assert_eq!(m.scale, ScaleMode::Fit);
        assert!(!m.info_basic && !m.info_full);
        assert!(!m.panels_hidden && !m.hide_panels_enabled);
        assert!(!m.recursive && !m.fullscreen && !m.slideshow);
        assert!(!m.save_rotation_enabled && !m.cancel_scan_enabled && !m.reveal_enabled);
        assert_eq!(m.undo, None);
        assert!(!m.native_fullscreen_engaged);
    }

    #[test]
    fn resolve_key_down_routes_each_action_kind() {
        let km = Keymap::defaults();
        let m = Modifiers::NONE;
        // Nav: Space → Next, started as hold-to-blaze.
        assert_eq!(
            resolve_key_down(&km, BlazeKey::Space, m, false),
            KeyResolution::NavStart(Action::Next),
        );
        // Held: Left → PanLeft, tracked continuously.
        assert_eq!(
            resolve_key_down(&km, BlazeKey::ArrowLeft, m, false),
            KeyResolution::HeldStart(Action::PanLeft),
        );
        // One-shot: Ctrl+C → Copy, run now.
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            resolve_key_down(&km, BlazeKey::KeyC, ctrl, false),
            KeyResolution::OneShot(Action::Copy),
        );
        // FrameStep: `.` → FrameNext, scrubbing one animation frame per press/repeat.
        assert_eq!(
            resolve_key_down(&km, BlazeKey::Period, m, false),
            KeyResolution::FrameStepStart(Action::FrameNext),
        );
        // Repeat: `[` / `]` → the slideshow interval, stepping on press then accelerating.
        assert_eq!(
            resolve_key_down(&km, BlazeKey::BracketLeft, m, false),
            KeyResolution::RepeatStart(Action::SlideshowFaster),
        );
        assert_eq!(
            resolve_key_down(&km, BlazeKey::BracketRight, m, false),
            KeyResolution::RepeatStart(Action::SlideshowSlower),
        );
    }

    #[test]
    fn zoom_with_command_or_ctrl_goes_in_steps() {
        let km = Keymap::defaults();
        let mac = cfg!(target_os = "macos");
        let with = Modifiers {
            ctrl: !mac,
            logo: mac,
            ..Modifiers::NONE
        };
        for (key, zoom) in [
            (BlazeKey::Equal, Action::ZoomIn),
            (BlazeKey::Minus, Action::ZoomOut),
        ] {
            for repeat in [false, true] {
                let step = KeyResolution::OneShot(zoom);
                assert_eq!(resolve_key_down(&km, key, with, repeat), step);
            }
            let held = KeyResolution::HeldStart(zoom);
            assert_eq!(resolve_key_down(&km, key, Modifiers::NONE, false), held);
            assert_eq!(
                resolve_key_down(&km, key, Modifiers::NONE, true),
                KeyResolution::Ignore
            );
        }
    }

    #[test]
    fn resolve_key_down_ignores_unbound_and_repeats() {
        let km = Keymap::defaults();
        // Unbound bare key (J has no default binding; D is now Describe).
        assert_eq!(
            resolve_key_down(&km, BlazeKey::KeyJ, Modifiers::NONE, false),
            KeyResolution::Ignore,
        );
        // OS auto-repeat is ignored even for a bound key (held actions self-repeat).
        assert_eq!(
            resolve_key_down(&km, BlazeKey::Space, Modifiers::NONE, true),
            KeyResolution::Ignore,
        );
    }

    #[test]
    fn resolve_key_down_never_lets_a_cmd_chord_fall_through_to_a_bare_key() {
        // The ⌘ guarantee at the input seam: ⌘S is unbound in the default keymap (Save
        // lives on the menu's ⌘S), so it resolves to Ignore — it must NOT fire bare `S`
        // (Slideshow). Same for ⌘O vs bare O.
        let km = Keymap::defaults();
        let cmd = Modifiers {
            logo: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            resolve_key_down(&km, BlazeKey::KeyS, cmd, false),
            KeyResolution::Ignore,
        );
        assert_eq!(
            resolve_key_down(&km, BlazeKey::KeyS, Modifiers::NONE, false),
            KeyResolution::OneShot(Action::SlideshowToggle),
        );
        assert_eq!(
            resolve_key_down(&km, BlazeKey::KeyO, cmd, false),
            KeyResolution::Ignore,
        );
    }

    #[test]
    fn events_and_effects_carry_the_shared_action_vocabulary() {
        // Smoke test that the vocabulary composes: a menu action arrives as a CoreEvent
        // and a menu-state sync leaves as a CoreEffect, both shell-neutral.
        let ev = CoreEvent::MenuAction(Action::Next);
        match ev {
            CoreEvent::MenuAction(a) => assert_eq!(a, Action::Next),
            _ => unreachable!(),
        }
        assert_eq!(StepKeys::default(), StepKeys::Slideshow);
        assert_eq!(StepKeys::Compression.code(), 2);
        assert!(!StepKeys::Inert.enabled());
        let eff = CoreEffect::SetMenuState(MenuState {
            slideshow: true,
            ..MenuState::default()
        });
        match eff {
            CoreEffect::SetMenuState(m) => assert!(m.slideshow),
            _ => unreachable!(),
        }
    }
}
