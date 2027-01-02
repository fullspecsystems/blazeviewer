//! Persisted user preferences — a typed model serialized to `settings.toml`.
//!
//! Preferences include one remembered folder for the unpinned picker (ADR-022).
//! Pinning a folder clears that history and disables recording. Loading older
//! settings removes obsolete history once. Viewing and decoding never save it.
//!
//! All I/O is best-effort: a missing / unreadable / malformed file means "use
//! defaults," and a failed write is silently ignored (a preference not sticking must
//! never break viewing). The file is TOML; an older `key = value` `fullscreen` file
//! is a valid TOML subset, so it still loads (its other fields default).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::media::{Media, Types};
use crate::scan::Shown;
use serde::{Deserialize, Serialize};

/// How much browsing a photo library downloads.
pub use crate::library_fetch::Downloads;
use crate::settings_text;

use crate::slideshow;

/// The default scale mode applied to a freshly shown photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScaleModePref {
    #[default]
    Fit,
    Fill,
    Original,
}

/// When to hide an idle pointer over the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorAutoHide {
    Always,
    #[default]
    Playback,
    Never,
}

// Early 0.8 builds stored a boolean. Preserve an explicit opt-out.
fn deserialize_cursor_auto_hide<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<CursorAutoHide, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Mode(CursorAutoHide),
        Legacy(bool),
    }
    Ok(match Value::deserialize(d)? {
        Value::Mode(mode) => mode,
        Value::Legacy(true) => CursorAutoHide::Playback,
        Value::Legacy(false) => CursorAutoHide::Never,
    })
}

/// What a plain (no-modifier) scroll does — a mouse wheel or a precision-trackpad
/// two-finger swipe. The *other* action is always reachable by holding Ctrl, so
/// this only swaps which one is the unmodified default. It governs both pixel-precise
/// swipes (a Mac trackpad, a Windows precision touchpad) and wheel/line scrolling. A photo's
/// choice only: over a ready 3D model a wheel always zooms (`AppCore::scroll`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollAction {
    #[default]
    Pan,
    Zoom,
}

/// The viewer's light/dark preference (task #46): `System` (the default) follows the
/// OS theme live; `Light` / `Dark` pin it. Drives the HUD color scheme
/// (`blaze_hud::hud::Theme`), which letterbox color fills the image view
/// ([`Settings::letterbox_for`]), and the chrome dialogs' theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Something in a text file that Blaze decides by what the file is, until somebody has chosen (task #173).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AsFits {
    #[default]
    Automatic,
    Always,
    Never,
}

impl AsFits {
    pub fn of(on: bool) -> Self {
        match on {
            true => AsFits::Always,
            false => AsFits::Never,
        }
    }

    pub fn or(self, fits: bool) -> bool {
        match self {
            AsFits::Automatic => fits,
            AsFits::Always => true,
            AsFits::Never => false,
        }
    }
}

/// Where the chrome accent color comes from (task: brand-vs-system accent). `System` (the
/// default) follows the OS accent — the user's Windows *Settings ▸ Colors* pick — falling back
/// to the brand when the OS has none (Linux today) or the pick is illegible; `Custom` uses
/// [`Settings::accent_custom`]; `Brand` pins the Blaze Viewer orange. The shell resolves this to a
/// concrete color (with a contrast guard) and pushes it to `blaze_ui::set_accent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccentSource {
    #[default]
    System,
    Custom,
    Brand,
}

/// Horizontal placement of the basic info line (`i`) along the bottom edge
/// (task #54). `Center` (the default) shares the bottom-center with the toast
/// (which stacks above); `Right` shares the corner with the Inspector (which
/// lifts above it); `Left` shares with the folder tree (which caps its height).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InfoLineAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// How the viewer chooses windowed vs. fullscreen at launch.
///
/// `Remember` (the default) restores whatever the window was last in — which is
/// exactly the old behavior, since the runtime fullscreen toggle persists
/// [`Settings::fullscreen`] on every change. `Fullscreen` / `Windowed` pin it.
/// A CLI `--fullscreen` / `--windowed` flag still overrides whatever this says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartupMode {
    Fullscreen,
    Windowed,
    #[default]
    Remember,
}

/// What Esc does in full screen (task #244). In a window it always quits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EscFullscreen {
    Quit,
    #[default]
    Ask,
    Leave,
}

/// The dates going by while someone moves fast through a photo library (tasks #268 and #273). The time
/// is under the date in all of them. The host writes them, because it knows the system's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassingDate {
    Off,
    /// As the system writes a short date, with every part at a fixed width.
    #[default]
    System,
    /// 2019-08-24
    Iso,
    /// Aug 24, 2019
    MonthFirst,
    /// 24 Aug 2019
    DayFirst,
}

/// What Copy puts on the clipboard for a photo (task #107). The original file carries its
/// location, camera details and other metadata, and an app can paste it instead of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyPhoto {
    /// The picture only, and then ask.
    #[default]
    Ask,
    Picture,
    WithFile,
}

/// What's drawn for a song's sound (task #179). The settings form has them by number, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundPicture {
    #[default]
    Waveform,
    Spectrogram,
    /// The waveform, in colors for how high the song sounds (task #301).
    ColoredWaveform,
    /// Nothing, for those who like it plain. The song isn't read for it either.
    None,
}

impl SoundPicture {
    /// In the order that a list shows them, with their names.
    pub const ALL: [(SoundPicture, &'static str); 4] = [
        (SoundPicture::Waveform, "Waveform"),
        (SoundPicture::ColoredWaveform, "Colored waveform"),
        (SoundPicture::Spectrogram, "Spectrogram"),
        (SoundPicture::None, "None"),
    ];

    /// Whether the song's frequencies are needed.
    pub fn needs_frequencies(self) -> bool {
        matches!(self, Self::Spectrogram | Self::ColoredWaveform)
    }
}

/// How ANSI art is drawn (task #173). The settings form has them by number, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsiArtLook {
    /// As the piece's record asks, and without one by its year. The list calls it "Automatic", as the other rows of its tab do (the owner, 2027-01-01).
    #[default]
    AsFile,
    /// A DOS screen: letters 9 pixels wide, and pixels taller than wide.
    Dos,
    /// Letters 8 pixels wide and square pixels, as most pieces since 2000 were drawn for.
    Square,
}

impl AnsiArtLook {
    /// In the order that a list shows them, with their names.
    pub const ALL: [(AnsiArtLook, &'static str); 3] = [
        (AnsiArtLook::AsFile, "Automatic"),
        (AnsiArtLook::Dos, "DOS screen"),
        (AnsiArtLook::Square, "Square pixels"),
    ];
}

/// Which picture of a RAW photo is shown (task #459): the one that was looked at last, for all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawLook {
    /// The one that the camera made and put in the file.
    #[default]
    Preview,
    /// The one that Blaze develops from the sensor's data.
    Developed,
}

/// Which backend generates AI image descriptions (task #44). `Auto` (the default)
/// prefers Apple's on-device Foundation Models when the host reports it available
/// (macOS 27+, Apple Intelligence on), else falls back to a configured local endpoint;
/// `AppleOnDevice` / `LocalEndpoint` pin one explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DescribeBackend {
    #[default]
    Auto,
    AppleOnDevice,
    LocalEndpoint,
}

/// The last windowed-mode geometry: the window's outer (decorated) top-left and its
/// inner (client) size, in physical pixels, in the virtual-desktop coordinate space.
/// Persisted so toggling back to windowed — and the next launch — restore where the
/// user left the window rather than snapping to the OS default corner (#1). Restored
/// only when [`geometry_on_screen`] confirms enough of it still lands on a connected
/// monitor (guards against a saved spot going off-screen after a monitor change).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Upper bound for [`Settings::full_res_radius`] (#106.7). Radius 1 already brushes the
/// ring's VRAM budget at 100 MP (3 × ~400 MB ≈ 1.2 GB), so the knob is deliberately small —
/// the byte budget is the real gate, this just caps how many originals are *requested*.
pub const FULL_RES_RADIUS_MAX: u8 = 3;

/// The range of [`Settings::model_spin_rpm`]: from a turn every four minutes (a slow
/// showcase) to one every three seconds, in [`MODEL_SPIN_RPM_STEP`] steps.
pub const MODEL_SPIN_RPM_MIN: f32 = 0.25;
pub const MODEL_SPIN_RPM_MAX: f32 = 20.0;
pub const MODEL_SPIN_RPM_STEP: f32 = 0.25;
const MODEL_SPIN_RPM_DEFAULT: f32 = 5.0;

/// A spin speed made safe to store: in range and on a [`MODEL_SPIN_RPM_STEP`], with nonsense
/// (NaN, a hand-edited infinity) back to the default. Every path into the setting uses it.
pub fn clamp_spin_rpm(rpm: f32) -> f32 {
    if !rpm.is_finite() {
        return MODEL_SPIN_RPM_DEFAULT;
    }
    ((rpm / MODEL_SPIN_RPM_STEP).round() * MODEL_SPIN_RPM_STEP)
        .clamp(MODEL_SPIN_RPM_MIN, MODEL_SPIN_RPM_MAX)
}

/// All persisted preferences. `#[serde(default)]` makes any missing key fall back to
/// [`Settings::default`], so partial / older files (e.g. one that only set
/// `fullscreen`) load cleanly, and unknown keys are ignored — forward/backward
/// compatible as the schema grows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The last window mode the user was in (borderless fullscreen vs. a window),
    /// updated on every runtime toggle. Backs [`StartupMode::Remember`].
    pub fullscreen: bool,
    /// Whether to start fullscreen, windowed, or restore the last mode (#22).
    pub startup_mode: StartupMode,
    /// What Esc does in full screen.
    pub esc_fullscreen: EscFullscreen,
    /// What Copy puts on the clipboard for a photo.
    pub copy_photo: CopyPhoto,
    /// How much of the Mac's Photos library browsing downloads from iCloud (task #88).
    pub library_downloads: Downloads,
    /// How the dates going by are written while someone moves fast through that library.
    pub passing_date: PassingDate,
    /// Open folders recursively by default (picker / drag-drop / association).
    pub recursive: bool,
    /// Show archives (`.zip`/`.7z`/tar/rar…) as "doors" while browsing a folder (task
    /// #104). Default on — an archive on disk is a browsable item you press `P` to enter.
    /// Turn it off (View ▸ Show Archives, or the checkbox on the "no images" dialog) to
    /// keep archives out of the deck: handy in a folder like Downloads that's full of
    /// archives you don't want to flick through. Never affects opening an archive
    /// explicitly (File ▸ Open) — only whether a scan lists them.
    ///
    /// A preference, not a viewing trace (privacy #2): it records that you'd rather not
    /// see archives, never which folder or which archive.
    pub show_archives: bool,
    /// Show audio files among the photos and videos of a folder (View ▸ Show Audio Files).
    pub show_audio: bool,
    /// The other kinds of files that the viewer passes over, and those that Browse doesn't list (task #290). What Browse doesn't list, the
    /// viewer passes over as well, and its own choice is kept for when the kind is back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub viewer_skips: Vec<Media>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub browse_hides: Vec<Media>,
    /// Code and data show in folders that are mostly text, until somebody has chosen.
    pub code_in_viewer: AsFits,
    pub code_in_browse: AsFits,
    /// Browse lists what Blaze can't show, and files that are only about another one beside them.
    pub browse_others: bool,
    /// Playback ▸ Play Folder (task #179): when a song or recording has played to its end, the next
    /// one in the folder starts. Off unless chosen.
    pub play_folder: bool,
    /// Automatic transcription (task #305): a film or recording is transcribed while it plays without
    /// being asked each time. Off unless chosen; it needs a model (an engine from the host).
    pub automatic_transcription: bool,
    /// Skip music and silence (task #305): Whisper first listens for voices, so it doesn't write words where nobody
    /// speaks. Off unless chosen, since it leaves out singing; songs keep their lyrics either way. Whisper only: Parakeet
    /// doesn't make words up. Windows and Linux (the Mac's own engine has nothing to set); the Mac keeps it in the file.
    pub whisper_only_speech: bool,
    /// The speech model last chosen (task #305), by the name the host knows it by, so a restart keeps it.
    /// `None`, or a model that's gone: the host's first. Kept by the core: a Settings window's copy never
    /// overwrites it ([`AppCore::apply_settings`](crate::app_core_impl::AppCore::apply_settings)). A preference,
    /// not a viewing trace.
    pub speech_model: Option<String>,
    /// Tell the speakers of a recording apart in its transcript (task #307). Off unless chosen; it needs models
    /// that are downloaded then.
    pub tell_speakers_apart: bool,
    /// Hold-to-blaze: starting advance rate in photos/sec — the ramp's floor (#19).
    pub start_speed: f32,
    /// Hold-to-blaze: seconds to ramp from `start_speed` up to the ceiling (#19).
    pub ramp_secs: f32,
    /// Hold-to-blaze ceiling in photos/sec; `0` = uncapped (the display refresh, #20).
    pub max_advance_rate: u32,
    /// Initial delay (ms) before a held nav key begins auto-repeating.
    pub hold_delay_ms: u32,
    /// What a plain scroll (mouse wheel or precision-trackpad two-finger swipe)
    /// does; the other action is always reachable with Ctrl held. Default `Pan`.
    pub scroll_action: ScrollAction,
    /// Default scale mode for a freshly shown photo.
    pub scale_mode: ScaleModePref,
    /// How many neighbours (each side) around the parked photo keep their **full
    /// resolution** resident so a Fit↔1:1 toggle / zoom is an instant rebind instead
    /// of a re-decode (#106.7). `0` = the current photo only; `1` = ±1 (default). Capped
    /// at [`FULL_RES_RADIUS_MAX`]; a slow / low-VRAM box can dial it to 0. Bounded by the
    /// ring's VRAM budget regardless — this only caps how many originals are *requested*.
    pub full_res_radius: u8,
    /// Light/dark preference (task #46): System follows the OS; Light/Dark pin it.
    pub appearance_mode: AppearanceMode,
    /// Where the chrome accent comes from: `System` (follow the OS accent), `Custom`
    /// ([`accent_custom`](Self::accent_custom)), or `Brand` (the Blaze Viewer orange).
    pub accent_source: AccentSource,
    /// The custom accent color (sRGB) used when [`accent_source`](Self::accent_source) is
    /// `Custom`. Defaults to the Windows accent blue — a good, neutral starting point to tweak
    /// from (rather than the brand orange, which the `Brand` option already covers).
    pub accent_custom: [u8; 3],
    /// Where the basic info line (`i`) sits along the bottom edge (task #54).
    /// Default `Center`.
    pub info_line_align: InfoLineAlign,
    /// Whether the info line (`i`) starts shown on a fresh launch — the default state; the `i`
    /// key still toggles it live, and flipping this in Settings applies at once (task #54).
    pub show_image_info: bool,
    /// Transparent toolbar (task #59, macOS): extend the photo under a translucent glass
    /// toolbar so a zoomed/cropped image shows under it (fit mode is unchanged). Default `true`
    /// (the most Mac-like look); a legibility scrim keeps the title readable. Windowed-mode only.
    pub glass_toolbar: bool,
    /// Show the windowed **toolbar** — the docked, mouse-driven strip of nav / view
    /// affordances under the menu bar (task #61, Windows/Linux winit shell). Default `true`
    /// for discoverability; a power user turns it off to reclaim the strip (the keyboard does
    /// everything without it). Windowed-mode only — the fullscreen speed mode is chrome-free.
    /// Applied live. macOS uses its native toolbar (Hide Toolbar), so it ignores this key.
    pub show_toolbar: bool,
    /// Which fields the info line shows: folder, file name, resolution (W×H), codec. Applied
    /// live. Folder is prepended to the file name with a `/` (the relative dir when the scan is
    /// recursive, else the containing folder's name). The line hides if the enabled fields
    /// produce no text (an empty pill reads as a bug).
    pub info_show_folder: bool,
    pub info_show_filename: bool,
    pub info_show_resolution: bool,
    pub info_show_codec: bool,
    /// Letterbox / background fill (sRGB) shown behind a non-filling image, in **dark**
    /// mode (the pre-#46 `letterbox` key, so existing files keep their chosen color).
    pub letterbox: [u8; 3],
    /// The **light**-mode letterbox / background fill (task #46).
    pub letterbox_light: [u8; 3],
    /// How solid the panels, the info line and (on Windows and Linux) the toolbar are, `50`–`100`:
    /// how little of the photo shows through. High, so their text can be read over a white photo
    /// (#325). Windows and Linux went by `info_opacity` up to 0.10, see
    /// [`settings_text`](crate::settings_text).
    pub panel_opacity: u8,
    /// The colour (sRGB) a 3D model is drawn in when its file colours nothing (task #153;
    /// owner decision D3: neutral grey by default, customizable). A 3MF's own filament
    /// colours always win.
    pub model_color: [u8; 3],
    /// The colour (sRGB) of the faces an OpenSCAD design's `difference()` cuts (task #171).
    /// Defaults to OpenSCAD's own green, so a design looks as it does in OpenSCAD's preview.
    pub model_cut_color: [u8; 3],
    /// How fast `P` spins a 3D model, in turns per minute ([`MODEL_SPIN_RPM_MIN`]–
    /// [`MODEL_SPIN_RPM_MAX`]). The default 5 is a turn every 12 seconds.
    pub model_spin_rpm: f32,
    /// Default slideshow interval in seconds — the per-slide dwell a fresh session
    /// starts at (#31). Clamped to the slideshow's own `[MIN, MAX]_INTERVAL`; the
    /// `[` / `]` keys still adjust it live for the session without rewriting this.
    pub slideshow_interval_secs: f64,
    /// Play videos, Live Photos and animated pictures when their slide comes up (#217).
    pub slideshow_motion: bool,
    /// Deinterlace flagged video frames at field rate on the FFmpeg playback path.
    pub deinterlace: bool,
    /// Opt-in dynamic range compression for movie audio processed by Blaze.
    pub movie_night_mode: bool,
    pub sound_picture: SoundPicture,
    /// Continue within a disc's episode group. Never advance into extras.
    pub continuous_episodes: bool,
    /// Idle pointer behavior in windowed and fullscreen viewing.
    #[serde(
        alias = "hide_playback_cursor",
        deserialize_with = "deserialize_cursor_auto_hide"
    )]
    pub cursor_auto_hide: CursorAutoHide,
    /// Last windowed position + size (#1); `None` until the user has been windowed at
    /// least once. Only restored when still on a connected monitor (`geometry_on_screen`).
    pub window: Option<WindowGeometry>,
    /// Where the Open dialog starts. `None` (default) = the current photo's folder;
    /// `Some(dir)` = always start in this folder. This is a **user-chosen preference**
    /// (set deliberately in Settings), not a record of viewed paths — so it stays within
    /// the no-trace boundary. Pinning a folder also stops the OS dialog from surfacing its
    /// own last-folder memory on the next launch.
    pub picker_dir: Option<PathBuf>,
    /// The folder of the most recent folder/file open — the Open dialog's default
    /// start on a fresh launch (nothing open yet), so the picker lands back in your
    /// library. It never auto-opens anything (owner call, 2026-07-03: a bare launch
    /// shows the empty open screen; the brief reopen-last-folder behavior is gone).
    /// Always unset while `picker_dir` is pinned. **A deliberate, owner-approved
    /// exception (2026-07-02) to the no-viewing-trace rule:** one folder path — never
    /// file names — updated only when the opened folder changes, written by the same
    /// explicit open action that loads it (never passively while viewing).
    pub last_folder: Option<PathBuf>,
    /// Play a Live Photo's audio when its motion plays (#38). Muted via `M` / the Image
    /// menu; persisted so the choice sticks. Default on (audio plays).
    pub mute_live_audio: bool,
    /// Show subtitles/captions on a video when a track is available (task #90). Toggled
    /// via `C` / the View menu; persisted so the choice sticks. Default off.
    ///
    /// This is a *preference*, not a viewing trace (privacy #2): it records that the user
    /// likes captions, never which video or which track.
    pub subtitles: bool,
    /// Show a film's **forced** subtitles even when [`subtitles`](Self::subtitles) is off
    /// (task #99). Default **on** — this is what every other player does, and it is what the
    /// forced flag *means*.
    ///
    /// Forced subtitles are the signs and the foreign dialogue the director intends
    /// everyone to read (the Elvish in *Lord of the Rings*); they are part of the film, not
    /// an accessibility aid you switch on. Apple's automatic selection shows them with
    /// captions otherwise off — `AVMediaCharacteristicContainsOnlyForcedSubtitles` exists
    /// for exactly this — as do mpv, VLC, and every Blu-ray player.
    ///
    /// **This reverses the 2026-07-14 "Off means off, no forced exception" rule** (owner,
    /// 2026-07-16: "it should work the way every other movie-playing application works").
    /// The original objection to reversing it was sound — text on screen while the UI says
    /// off, with no way to get true silence — and *this setting is the answer to it*: it is
    /// the escape hatch, and it's the same one Plex and Infuse ship. Turning it off is how
    /// you get a guaranteed-clean picture.
    ///
    /// A preference, not a viewing trace (privacy #2).
    pub forced_subtitles: bool,
    /// Subtitle appearance — the owner's eight axes (task #90.4). Appearance, not a
    /// viewing trace (privacy #2): it records how captions should look, never which
    /// video or which track.
    ///
    /// ⚠ Held **by value**, so it carries its own `#[serde(default)]` — see
    /// [`crate::subtitle::SubtitleStyle`]. `Option<WindowGeometry>` gets away without one
    /// because it is absent-or-whole; a partial `[subtitle_style]` table is normal.
    pub subtitle_style: crate::subtitle::SubtitleStyle,
    /// Which backend generates AI image descriptions (task #44). Default `Auto`.
    pub describe_backend: DescribeBackend,
    /// The OpenAI-compatible endpoint base URL for the `LocalEndpoint` backend
    /// (LM Studio default). Only ever contacted on an explicit describe/ask command
    /// (or opt-in dwell) — never on the view path.
    pub describe_endpoint: String,
    /// Model name to request from the endpoint; empty = the endpoint's loaded model.
    pub describe_model: String,
    /// Describe automatically after the user parks on an image (opt-in — a passive
    /// send must be a deliberate election, since the endpoint could be remote). Default off.
    pub describe_auto: bool,
    /// Speak the description aloud via the platform TTS when it arrives (task #44,
    /// subtask 7). Default off. Toggled from the Image menu.
    pub speak_descriptions: bool,
    /// A custom prompt template. `None` (empty in the UI) uses the built-in
    /// instruction for the selected length. Templates can use `{context}`, `{filename}`,
    /// `{folder}`, `{datetime}`, `{camera}` and `{location}` (see `prompt::build_prompt`).
    pub describe_prompt: Option<String>,
    /// Response budget for both backends. Also selects the built-in prompt. The UI offers presets
    /// (Brief 256 / Standard 512 / Detailed 1024); a hand-set value is honored and snaps
    /// to the nearest preset in the picker. Clamped to a sane range.
    pub describe_max_tokens: u32,
    /// Floating-panel positions (task #54): where the user last dragged each rich
    /// panel, in **logical points**, top-left origin, `None` = the panel's default
    /// home. Written on drag-end (an explicit user gesture) once the presenters land;
    /// clamped back on-screen at restore ([`clamp_panel_pos`]). Layout is app
    /// footprint, not a viewing trace (ADR-018) — open/closed state is deliberately
    /// NOT persisted, so a fresh launch always starts clean.
    pub panel_pos_inspector: Option<(f32, f32)>,
    /// The folder-tree panel's dragged position (see `panel_pos_inspector`).
    pub panel_pos_tree: Option<(f32, f32)>,
    /// The Help panel's dragged position (see `panel_pos_inspector`).
    pub panel_pos_help: Option<(f32, f32)>,
    /// **Quick Sort** destination slots (task #136) — where each digit key files the displayed
    /// photo. Always normalized to [`crate::quick_sort::SLOT_COUNT`] entries on load
    /// ([`Settings::load`]), so a hand-edited file can't make an index go out of range.
    ///
    /// A **user-chosen preference**, deliberately set in Settings — the same category as
    /// [`picker_dir`](Self::picker_dir), not a record of anything viewed (privacy #2). It
    /// records where you'd like photos to go, never which photos went there: no counters, no
    /// history, no destination MRU. Settings ▸ Quick Sort ▸ Clear All empties every slot in one
    /// action ([`crate::quick_sort::cleared_slots`]) for when you'd rather the folder names
    /// weren't on disk at all.
    pub quick_sort: Vec<crate::quick_sort::QuickSortSlot>,
    /// The albums the same keys add to in the Mac's Photos library (task #258), by the library's own
    /// ids. Empty = none. Their names stay in the library.
    pub album_slots: Vec<String>,
    /// Folders somebody has pinned to the sidebar of Browse (task #260), in their order. Only what was pinned on
    /// purpose, and nothing about when it was opened (ADR-026).
    pub pinned_folders: Vec<PathBuf>,
    /// The server and share of each network drive that one of those is on, and of no other (ADR-027).
    pub pinned_shares: Vec<crate::app_core_impl::browse_shares::PinnedShare>,
    /// How large the pictures in Browse are, in points (task #260). `None`: nobody has chosen, so it's the system's usual
    /// size, also when a later version has another idea of that.
    pub browse_list_size: Option<f32>,
    pub browse_grid_size: Option<f32>,
    /// Whether Browse has its column with favorites, pins, drives and folders beside the list (the owner, 2026-12-29).
    pub browse_sidebar: bool,
    /// How wide somebody dragged Browse, and its sidebar within it, in points (Windows and Linux; the Mac keeps its own
    /// beside its columns, as a width on one system says nothing about another). `None`: nobody has, so the usual width.
    pub browse_width: Option<f32>,
    pub browse_sidebar_width: Option<f32>,
    /// Which columns the list shows beside the name, in their order: "modified", "kind" and "size" (Windows). `None`:
    /// nobody has chosen, so the usual ones.
    pub browse_columns: Option<Vec<String>>,
    /// How somebody left Browse, for every folder (task #260): tiles and not a list, and the order of the rows by its name
    /// ("name", "size", "modified", "kind"; anything else is the usual order, folder by folder). Which folder Browse was
    /// in, and what was selected or filtered there, is never kept.
    pub browse_grid: bool,
    /// Whether Browse was open when somebody last opened or closed it. Then it comes back with the first folder that's opened after a
    /// start, and never for a single photo (the owner, 2026-12-29).
    pub browse_open: bool,
    /// How a text file looks (task #173): the font's name, or nothing for the system's own with letters of equal width, and its size in
    /// points.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text_font: String,
    pub text_size: f32,
    pub text_line_numbers: AsFits,
    pub text_wrap: AsFits,
    /// Signs such as `->` drawn as one, if the font can.
    pub text_ligatures: bool,
    /// How ANSI art is drawn: as each file says, or always one way.
    pub ansi_art_look: AnsiArtLook,
    /// Which picture of a RAW photo was looked at last.
    pub raw_look: RawLook,
    /// Browse lists all files, and not only those that Blaze can show (the owner, 2026-12-30).
    pub browse_all_files: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub browse_sort: String,
    pub browse_sort_reversed: bool,
    /// **Export mode's preferences** (task #89, rung 2): format, JPEG quality, PNG
    /// compression, size. Preferences only (privacy #2) — never what was exported or where;
    /// *Strip metadata* is deliberately absent (it starts checked at every entry).
    ///
    /// Read **leniently, field by field** ([`crate::export_panel::lenient_prefs`], review
    /// F16): an unknown format from a later build or a mistyped value falls back alone and
    /// never resets the rest of `settings.toml`.
    #[serde(deserialize_with = "crate::export_panel::lenient_prefs")]
    pub export: crate::export_panel::ExportPrefs,
    /// Some of the file couldn't be used. The core says so once and clears this.
    #[serde(skip)]
    pub load_notice: bool,
}

impl Default for Settings {
    /// The defaults mirror today's in-code constants, so a fresh install behaves
    /// exactly as before any settings file exists.
    fn default() -> Self {
        Self {
            fullscreen: false,
            startup_mode: StartupMode::Remember,
            esc_fullscreen: EscFullscreen::Ask,
            copy_photo: CopyPhoto::Ask,
            library_downloads: Downloads::Automatic,
            passing_date: PassingDate::System,
            recursive: true,
            show_archives: true, // archives are browsable doors by default (task #104)
            show_audio: true,
            viewer_skips: Vec::new(),
            browse_hides: Vec::new(),
            code_in_viewer: AsFits::Automatic,
            code_in_browse: AsFits::Automatic,
            browse_others: false,
            play_folder: false,
            automatic_transcription: false,
            whisper_only_speech: false,
            speech_model: None,
            tell_speakers_apart: false,
            // A gentle floor that ramps up to the refresh ceiling, so hold-to-blaze
            // shows off its acceleration by default rather than starting at full tilt.
            start_speed: 2.0,    // photos/sec the ramp starts from (#19)
            ramp_secs: 5.0,      // seconds to reach the ceiling (#19)
            max_advance_rate: 0, // uncapped → display refresh is the ceiling (#20)
            hold_delay_ms: 250,  // tap→repeat handoff; 200 made accidental blazing too easy
            scroll_action: ScrollAction::Pan, // scroll pans; Ctrl+scroll zooms
            scale_mode: ScaleModePref::Fit,
            full_res_radius: 1, // ±1 neighbour held at full-res for instant zoom (#106.7)
            appearance_mode: AppearanceMode::System, // follow the OS light/dark theme
            accent_source: AccentSource::System, // follow the OS accent (brand fallback)
            accent_custom: [0x00, 0x78, 0xd4], // Windows accent blue — a good neutral
            // starting point when you switch to Custom
            info_line_align: InfoLineAlign::Center, // bottom-center, stacks with the toast
            show_image_info: false,                 // off until opted in (unchanged launch)
            glass_toolbar: true,                    // transparent toolbar on by default (#59)
            show_toolbar: true,                     // docked toolbar on by default (#61)
            info_show_folder: false,                // opt-in — filename alone by default
            info_show_filename: true,
            info_show_resolution: true,
            info_show_codec: true,
            letterbox: [10, 10, 12],          // blaze_render::LETTERBOX (rgb)
            letterbox_light: [240, 241, 245], // the light-mode analog (#46)
            panel_opacity: 92,                // conservative-high (≈ today's material look)
            model_color: blaze_mesh::DEFAULT_COLOR, // neutral grey (owner D3)
            model_cut_color: blaze_mesh::OPENSCAD_CUT_COLOR, // OpenSCAD's green
            model_spin_rpm: MODEL_SPIN_RPM_DEFAULT, // a turn every 12 s
            slideshow_interval_secs: slideshow::DEFAULT_INTERVAL.as_secs_f64(), // 4.0
            slideshow_motion: false,
            deinterlace: true,
            movie_night_mode: false,
            sound_picture: SoundPicture::Waveform,
            continuous_episodes: false,
            cursor_auto_hide: CursorAutoHide::default(),
            window: None,
            picker_dir: None,       // start in the current photo's folder
            last_folder: None,      // no folder to reopen until the first open
            mute_live_audio: false, // Live Photo audio plays by default (#38)
            subtitles: false,       // captions off until asked for (task #90)
            // On: forced signs are part of the film, not an aid you switch on (task #99).
            forced_subtitles: true,
            subtitle_style: crate::subtitle::SubtitleStyle::default(),
            describe_backend: DescribeBackend::Auto,
            // LM Studio's default; a bare install of Ollama uses :11434 instead.
            describe_endpoint: "http://localhost:1234/v1".to_string(),
            describe_model: String::new(), // the endpoint's loaded model
            describe_auto: false,          // opt-in (privacy: passive send is deliberate)
            speak_descriptions: false,
            describe_prompt: None,     // built-in instruction for this length
            describe_max_tokens: 512,  // "Standard" length preset
            panel_pos_inspector: None, // default homes until the user drags (task #54)
            panel_pos_tree: None,
            panel_pos_help: None,
            // Sixteen empty slots — Quick Sort does nothing until the user points a slot at a
            // folder, so the digit keys stay inert on a fresh install (task #136).
            quick_sort: crate::quick_sort::cleared_slots(),
            album_slots: vec![String::new(); crate::quick_sort::SLOT_COUNT],
            pinned_folders: Vec::new(),
            pinned_shares: Vec::new(),
            browse_list_size: None,
            browse_grid_size: None,
            browse_sidebar: true,
            browse_width: None,
            browse_sidebar_width: None,
            browse_columns: None,
            browse_grid: false,
            browse_open: false,
            text_font: String::new(),
            text_size: crate::text_file::SIZE,
            text_line_numbers: AsFits::Automatic,
            text_wrap: AsFits::Automatic,
            text_ligatures: true,
            ansi_art_look: AnsiArtLook::AsFile,
            raw_look: RawLook::Preview,
            browse_all_files: false,
            browse_sort: String::new(),
            browse_sort_reversed: false,
            export: crate::export_panel::ExportPrefs::default(),
            load_notice: false,
        }
    }
}

/// Take every setting that is the same in `now` and `base` from `theirs`. Groups of settings go
/// one setting at a time, and the Quick Sort folders one folder at a time.
fn keep_theirs(now: &mut toml::Table, base: &toml::Table, theirs: &toml::Table) {
    use toml::Value::{Array, Table};
    let keys: Vec<String> = now.keys().chain(theirs.keys()).cloned().collect();
    for key in keys {
        if now.get(&key) == base.get(&key) {
            match theirs.get(&key) {
                Some(theirs) => now.insert(key, theirs.clone()),
                None => now.remove(&key),
            };
            continue;
        }
        match (now.get_mut(&key), base.get(&key), theirs.get(&key)) {
            (Some(Table(now)), Some(Table(base)), Some(Table(theirs))) => {
                keep_theirs(now, base, theirs);
            }
            (Some(Array(now)), Some(Array(base)), Some(Array(theirs)))
                if matches!(&*key, "quick_sort" | "album_slots")
                    && now.len() == base.len()
                    && now.len() == theirs.len() =>
            {
                for ((now, base), theirs) in now.iter_mut().zip(base).zip(theirs) {
                    if now == base {
                        now.clone_from(theirs);
                    }
                }
            }
            _ => {}
        }
    }
}

fn put(list: &mut Vec<Media>, media: Media, on: bool) {
    list.retain(|m| *m != media);
    if on {
        list.push(media);
        list.sort();
    }
}

/// The settings this process last read from the file or wrote to it.
fn lock_base() -> std::sync::MutexGuard<'static, Option<toml::Table>> {
    static BASE: std::sync::Mutex<Option<toml::Table>> = std::sync::Mutex::new(None);
    BASE.lock().unwrap_or_else(|e| e.into_inner())
}

impl Settings {
    /// What a folder shows besides photos and videos.
    pub fn shown(&self) -> Shown {
        let kinds = Media::ALL
            .into_iter()
            .filter(|m| self.viewer_has(*m) != AsFits::Never);
        Shown {
            kinds: kinds.fold(Types::default(), |all, m| all.with(m, true)),
            code: self.viewer_has(Media::Code),
            others: false,
        }
    }

    /// Whether the viewer stops on files of this kind.
    pub fn viewer_has(&self, media: Media) -> AsFits {
        let listed = self.browse_has(media);
        if listed == AsFits::Never {
            return AsFits::Never;
        }
        match media {
            Media::Other => AsFits::Never,
            Media::Code => self.code_in_viewer,
            Media::Archive => AsFits::of(self.show_archives),
            Media::Audio => AsFits::of(self.show_audio),
            _ => AsFits::of(!self.viewer_skips.contains(&media)),
        }
    }

    /// Whether Browse lists files of this kind, apart from All Files.
    pub fn browse_has(&self, media: Media) -> AsFits {
        match media {
            Media::Other => AsFits::of(self.browse_others),
            Media::Code => self.code_in_browse,
            _ => AsFits::of(!self.browse_hides.contains(&media)),
        }
    }

    /// Let the viewer stop on this kind, or not. What it stops on is listed in Browse, too.
    pub fn set_viewer_has(&mut self, media: Media, on: bool) {
        match media {
            Media::Other => return,
            Media::Code => self.code_in_viewer = AsFits::of(on),
            Media::Archive => self.show_archives = on,
            Media::Audio => self.show_audio = on,
            _ => put(&mut self.viewer_skips, media, !on),
        }
        let listed = self.browse_has(media);
        if on && listed == AsFits::Never || on && media == Media::Code && listed != AsFits::Always {
            self.set_browse_has(media, true);
        }
    }

    /// List this kind in Browse, or not. The viewer's own choice stays as it was, for when it's listed again.
    pub fn set_browse_has(&mut self, media: Media, on: bool) {
        match media {
            Media::Other => self.browse_others = on,
            Media::Code => self.code_in_browse = AsFits::of(on),
            _ => put(&mut self.browse_hides, media, !on),
        }
    }

    /// What Browse lists in a folder. All files means all of them, also archives and songs that are hidden elsewhere.
    pub(crate) fn browse_shown(&self) -> Shown {
        if self.browse_all_files {
            return Shown {
                others: true,
                ..Shown::ALL
            };
        }
        let kinds = Media::ALL
            .into_iter()
            .filter(|m| self.browse_has(*m) != AsFits::Never);
        Shown {
            kinds: kinds.fold(Types::default(), |all, m| all.with(m, true)),
            code: self.code_in_browse,
            others: self.browse_others,
        }
    }

    /// Clamp every field into a sane range (defends against a hand-edited or garbage
    /// file). Non-finite floats reset to their default. Idempotent.
    pub fn clamp(&mut self) {
        // Both settings dialogs clamp their drafts. Even a temporarily
        // inaccessible pin disables history.
        if self.picker_dir.is_some() {
            self.last_folder = None;
        }
        let mut pinned = std::collections::HashSet::new();
        self.pinned_folders
            .retain(|p| p.is_absolute() && pinned.insert(p.clone()));
        // Somebody may have taken a pin out of the file by hand.
        let pins = &self.pinned_folders;
        self.pinned_shares
            .retain(|s| pins.iter().any(|p| p.starts_with(&s.at)));
        for (size, layout) in [
            (&mut self.browse_list_size, crate::browse::Layout::List),
            (&mut self.browse_grid_size, crate::browse::Layout::Grid),
        ] {
            *size = size.and_then(|s| layout.nearest_size(s));
        }
        let d = Settings::default();
        if !self.start_speed.is_finite() {
            self.start_speed = d.start_speed;
        }
        if !self.ramp_secs.is_finite() {
            self.ramp_secs = d.ramp_secs;
        }
        self.start_speed = self.start_speed.clamp(1.0, 60.0);
        self.ramp_secs = self.ramp_secs.clamp(0.0, 30.0);
        self.max_advance_rate = self.max_advance_rate.min(1000);
        self.hold_delay_ms = self.hold_delay_ms.min(2000);
        self.panel_opacity = self.panel_opacity.clamp(50, 100);
        self.text_size = crate::text_file::size_near(self.text_size);
        self.model_spin_rpm = clamp_spin_rpm(self.model_spin_rpm);
        // Keep the response cap sane (a stray 0 would ask for an empty reply; a huge value
        // could stall the panel). Covers the presets 256/512/1024 with headroom.
        self.describe_max_tokens = self.describe_max_tokens.clamp(16, 4096);
        // Delegated, not re-implemented: the style's own bounds are the rasterizer's
        // contract and belong with it. A hand-edited `size_pct = 40` (they meant points)
        // must yield a large subtitle, never a full-screen wall with no way back.
        self.subtitle_style.clamp();
        if !self.slideshow_interval_secs.is_finite() {
            self.slideshow_interval_secs = d.slideshow_interval_secs;
        }
        // Reuse the slideshow's own bounds so this default and the `[`/`]` live adjust
        // share one clamp (`max(0.0)` guards `from_secs_f64` against a negative panic).
        self.slideshow_interval_secs = slideshow::clamp_interval(Duration::from_secs_f64(
            self.slideshow_interval_secs.clamp(0.0, 86_400.0), // a day, which any `Duration` holds
        ))
        .as_secs_f64();
        // Pad/trim the quick-sort slots so every `Action::QuickSort(i)` has somewhere to look.
        // A hand-edited file with three slots (or thirty) must not make an index a panic.
        self.quick_sort = crate::quick_sort::normalize_slots(std::mem::take(&mut self.quick_sort));
        self.album_slots
            .resize(crate::quick_sort::SLOT_COUNT, String::new());
    }

    /// That number key sorts into `folder` from now on, and no other key does (task #286). What it does
    /// with a photo, move or copy, stays as it was.
    pub fn give_folder_key(&mut self, slot: usize, folder: &std::path::Path) {
        self.take_folder_key(folder);
        if let Some(place) = self.quick_sort.get_mut(slot) {
            place.folder = Some(folder.to_path_buf());
            place.label = Default::default(); // that was the other folder's
        }
    }

    pub fn take_folder_key(&mut self, folder: &std::path::Path) {
        let its = |s: &&mut crate::quick_sort::QuickSortSlot| s.folder.as_deref() == Some(folder);
        for old in self.quick_sort.iter_mut().filter(its) {
            old.folder = None;
            old.label = Default::default();
        }
    }

    /// That number key adds to `album` from now on, and no other key does. Empty = to none.
    pub fn give_album_key(&mut self, slot: usize, album: &str) {
        for old in self.album_slots.iter_mut().filter(|a| *a == album) {
            old.clear();
        }
        if let Some(place) = self.album_slots.get_mut(slot) {
            *place = album.to_string();
        }
    }

    /// The letterbox / background fill for a **resolved** dark/light flag (task #46).
    /// The caller resolves [`AppearanceMode`] against the live OS theme first
    /// (`AppCore::effective_dark`); this just picks the matching color.
    pub fn letterbox_for(&self, dark: bool) -> [u8; 3] {
        if dark {
            self.letterbox
        } else {
            self.letterbox_light
        }
    }

    /// The effective "start fullscreen?" decision for this launch, resolving
    /// [`StartupMode::Remember`] against the saved last mode.
    pub fn start_fullscreen(&self) -> bool {
        match self.startup_mode {
            StartupMode::Fullscreen => true,
            StartupMode::Windowed => false,
            StartupMode::Remember => self.fullscreen,
        }
    }

    /// Load the settings, clamped. A missing or unreadable file yields the defaults (never an
    /// error — viewing must work with no config). A value that can't be used costs only itself,
    /// and sets [`load_notice`](Self::load_notice).
    pub fn load() -> Settings {
        let settings = Self::load_file();
        *lock_base() = toml::Table::try_from(&settings).ok();
        settings
    }

    fn load_file() -> Settings {
        Self::from_file(settings_path().map(|p| (p.clone(), text_at(&p))))
    }

    /// `there`: where the file should be, and what's in it, if there's one.
    fn from_file(there: Option<(PathBuf, std::io::Result<Option<String>>)>) -> Settings {
        let (path, text) = match there {
            Some((path, Ok(Some(text)))) => (path, text),
            // Nobody has used Blaze here before, so it shows that it has a file browser (the owner, 2026-12-29). Whoever closes it has said
            // what they want, and whoever comes from an older version finds Blaze as it was.
            Some((_, Ok(None))) => {
                return Self {
                    browse_open: true,
                    ..Self::default()
                }
            }
            _ => return Self::default(),
        };
        let damaged = settings_text::read(&text).is_none();
        let Some(read) = settings_text::read(&text).or_else(|| settings_text::salvage(&text))
        else {
            return Self::default();
        };
        let mut settings = read.settings;
        settings.load_notice = damaged || !read.unusable.is_empty();

        // Older versions wrote both keys. Remove just the obsolete entry so a
        // migration preserves comments, unknown keys and the user's other values.
        // Clamp even if a read-only config prevents replacing the file this time.
        if settings.picker_dir.is_some() && settings.last_folder.is_some() {
            if let Ok(mut doc) = text.parse::<toml_edit::Document>() {
                doc.remove("last_folder");
                crate::config::write_atomic(&path, &doc.to_string());
            }
        }
        settings.clamp();
        settings
    }

    /// Persist preferences atomically, best effort. Never serialize obsolete
    /// history, even if a caller constructed an unclamped settings value.
    ///
    /// Merges into the file on disk rather than replacing it (task #231): a person's
    /// comments, keys this version doesn't know, and unchanged values survive, and a save
    /// that changes nothing writes nothing.
    pub fn save(&self) -> bool {
        let Some(path) = settings_path() else {
            return false;
        };
        // A file that is there but can't be read isn't ours to replace.
        let Ok(existing) = text_at(&path) else {
            return false;
        };
        let damaged = |old: &str| settings_text::read(old).is_none();
        if existing.as_deref().is_some_and(damaged)
            && (cfg!(test) || !crate::config::set_aside(&path))
        {
            return false;
        }
        let mut base = lock_base();
        let saved = match self.merged_body(existing.as_deref(), base.as_ref()) {
            Some(body) => crate::config::write_atomic(&path, &body),
            None => true, // already says this
        };
        if saved {
            *base = toml::Table::try_from(self).ok();
        }
        saved
    }

    /// What to write for these settings over `existing` (the file's text, if any): `None`
    /// when the file already says exactly this. A value this version couldn't use stays in the
    /// file until the user sets that setting to something else. Text that isn't TOML gives a
    /// fresh file.
    ///
    /// Another Blaze window can have saved since. A setting that's still as it was in `base`,
    /// what this window last read or wrote, stays the way the file has it.
    fn merged_body(&self, existing: Option<&str>, base: Option<&toml::Table>) -> Option<String> {
        let clean;
        let settings = if self.picker_dir.is_some() && self.last_folder.is_some() {
            clean = Self {
                last_folder: None,
                ..self.clone()
            };
            &clean
        } else {
            self
        };
        let fresh = toml::to_string_pretty(settings).ok()?;
        if let Some((old, read)) = existing.and_then(|old| Some((old, settings_text::read(old)?))) {
            let mut loaded = read.settings;
            loaded.clamp();
            let loaded = toml::Table::try_from(&loaded).ok()?;
            let mut now = toml::Table::try_from(settings).ok()?;
            if let Some(base) = base {
                keep_theirs(&mut now, base, &loaded);
                if now.contains_key("picker_dir") {
                    now.remove("last_folder"); // pinned in the other window (ADR-022)
                }
            }
            let mut keep = unknown_keys(read.table);
            for path in read.unusable {
                if value_at(&loaded, &path) == value_at(&now, &path) {
                    remove_at(&mut now, &path);
                    keep.push(path);
                }
            }
            let now = toml::to_string_pretty(&now).ok()?;
            let keep = |path: &str| keep.iter().any(|k| k == path);
            let defaults = toml::to_string_pretty(&Settings::default()).ok();
            if let Some(merged) = crate::config::merge_toml(old, &now, defaults.as_deref(), &keep) {
                return (merged != old).then_some(merged);
            }
        }
        Some(format!(
            "# {} settings (preferences only, never viewing data)\n{fresh}",
            crate::APP_NAME
        ))
    }
}

/// The dotted paths of keys in a settings file that [`Settings`] doesn't read (a newer
/// version's, or a person's own).
fn unknown_keys(table: toml::Table) -> Vec<String> {
    let mut unknown = Vec::new();
    let note = |path: serde_ignored::Path| unknown.push(path.to_string());
    let _ = serde_ignored::deserialize::<_, _, Settings>(toml::Value::Table(table), note);
    unknown
}

fn value_at<'a>(table: &'a toml::Table, path: &str) -> Option<&'a toml::Value> {
    match path.split_once('.') {
        Some((first, rest)) => value_at(table.get(first)?.as_table()?, rest),
        None => table.get(path),
    }
}

fn remove_at(table: &mut toml::Table, path: &str) {
    match path.split_once('.') {
        Some((first, rest)) => {
            if let Some(toml::Value::Table(inner)) = table.get_mut(first) {
                remove_at(inner, rest);
            }
        }
        None => {
            table.remove(path);
        }
    }
}

/// The file's text, `None` if there is no file. Stray bytes that aren't UTF-8 are replaced, so
/// they cost at most the line they are on.
pub(crate) fn text_at(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn settings_path() -> Option<PathBuf> {
    // The per-user config dir now lives in `blaze-app-core` (shared with the keymap
    // loader); settings.toml sits beside keymap.toml in it.
    crate::config_dir().map(|d| d.join("settings.toml"))
}

/// Minimum overlap (physical px) a restored window must share with a single monitor
/// to count as visible — enough of the window, including its title bar, to see and
/// grab. Below this the saved spot is treated as off-screen and the default is used.
pub const MIN_VISIBLE_W: u32 = 200;
pub const MIN_VISIBLE_H: u32 = 80;

/// Whether `geom` overlaps some monitor by at least `min_w`×`min_h` physical px, so a
/// restored window lands where the user can actually see and drag it. Each monitor is
/// `(x, y, w, h)` in the same physical-pixel virtual-desktop space as `geom`. Pure (no
/// winit types) so the off-screen guard is unit-testable. Requiring the overlap with a
/// *single* monitor (not the union) keeps a grabbable chunk on one screen rather than
/// scattered slivers across several.
pub fn geometry_on_screen(
    geom: WindowGeometry,
    monitors: &[(i32, i32, u32, u32)],
    min_w: u32,
    min_h: u32,
) -> bool {
    let gx1 = geom.x.saturating_add(geom.w as i32);
    let gy1 = geom.y.saturating_add(geom.h as i32);
    monitors.iter().any(|&(mx, my, mw, mh)| {
        let mx1 = mx.saturating_add(mw as i32);
        let my1 = my.saturating_add(mh as i32);
        let ox = (gx1.min(mx1) - geom.x.max(mx)).max(0);
        let oy = (gy1.min(my1) - geom.y.max(my)).max(0);
        ox as u32 >= min_w && oy as u32 >= min_h
    })
}

/// Clamp a persisted floating-panel position so the whole panel stays inside the
/// window (task #54): a spot saved on a bigger window / different backing scale must
/// come back grabbable, never off-screen. All values are logical points, top-left
/// origin; `panel` is the panel's current size, `win` the window's client size. A
/// panel larger than the window pins to the top-left (the title bar stays reachable).
/// Pure and total, so restore-time safety is unit-testable.
pub fn clamp_panel_pos(pos: (f32, f32), panel: (f32, f32), win: (f32, f32)) -> (f32, f32) {
    // A hand-edited/garbage coordinate (NaN/∞) resets to the origin, like
    // `Settings::clamp` does for other non-finite floats.
    let sane = |v: f32| if v.is_finite() { v } else { 0.0 };
    let max_x = (win.0 - panel.0).max(0.0);
    let max_y = (win.1 - panel.1).max(0.0);
    (sane(pos.0).clamp(0.0, max_x), sane(pos.1).clamp(0.0, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Settings {
        fn file_body(&self, existing: Option<&str>) -> Option<String> {
            self.merged_body(existing, None)
        }
    }

    /// A settings file a person has edited: comments, a key from a newer version, an unknown
    /// table and an unknown key inside a known table (task #231).
    fn hand_edited() -> String {
        let base = toml::to_string_pretty(&Settings::default()).unwrap();
        format!(
            "# my notes about these settings\nfuture_key = \"newer version\" # keep me\n{base}\n[unknown_table]\nanything = 1\n"
        )
        .replacen("[subtitle_style]\n", "[subtitle_style]\nexperimental = true\n", 1)
    }

    /// A short hand-made file stays short: a save adds only what differs from the defaults.
    /// Two windows, each with its own copy of the settings.
    /// Browse is open for somebody new, and stays as it was for everybody else.
    #[test]
    fn a_new_installation_begins_with_browse() {
        let from = |there| Settings::from_file(Some((PathBuf::from("settings.toml"), there)));
        let new = from(Ok(None));
        assert!(new.browse_open);
        let mut otherwise = new.clone();
        otherwise.browse_open = false;
        assert_eq!(otherwise, Settings::default(), "and nothing else differs");
        // From an older version, from this one, broken, and there but not to be read.
        assert!(!from(Ok(Some("recursive = false\n".into()))).browse_open);
        assert!(!from(Ok(Some("browse_open = false\n".into()))).browse_open);
        assert!(from(Ok(Some("browse_open = true\n".into()))).browse_open);
        assert!(!from(Ok(Some("= = =".into()))).browse_open);
        assert!(!from(Err(std::io::ErrorKind::PermissionDenied.into())).browse_open);
        // The first thing that's saved says it, so the second start is like the first.
        let text = new.merged_body(None, None).unwrap();
        assert!(from(Ok(Some(text))).browse_open);
    }

    #[test]
    fn a_window_saves_only_what_it_changed() {
        let before = Settings {
            last_folder: Some("/Private".into()),
            ..Settings::default()
        };
        let file = before.file_body(None).unwrap();
        let base = toml::Table::try_from(&before).unwrap();
        // The other window pins the picker, which forgets the folder.
        let pinned = Settings {
            picker_dir: Some("/Pinned".into()),
            last_folder: None,
            ..before.clone()
        };
        let file = pinned.merged_body(Some(&file), Some(&base)).unwrap();
        // This one changes something else.
        let mut ours = before.clone();
        ours.describe_max_tokens = 1024;
        let file = ours.merged_body(Some(&file), Some(&base)).unwrap();
        let now: Settings = toml::from_str(&file).unwrap();
        assert_eq!(now.picker_dir, Some("/Pinned".into()));
        assert_eq!(now.last_folder, None);
        assert_eq!(now.describe_max_tokens, 1024);
        // Opening a folder here doesn't bring the history back either.
        let base = toml::Table::try_from(&ours).unwrap();
        ours.last_folder = Some("/Other".into());
        assert_eq!(ours.merged_body(Some(&file), Some(&base)), None);
        // Two windows change two Quick Sort folders: both changes stay.
        let mut one = Settings::default();
        one.clamp();
        one.quick_sort[0].folder = Some("/Keepers".into());
        one.quick_sort[0].mode = crate::quick_sort::SortMode::Move;
        let base = toml::Table::try_from(&one).unwrap();
        let sorts = one.file_body(None).unwrap();
        let mut two = one.clone();
        one.quick_sort[0].mode = crate::quick_sort::SortMode::Copy;
        one.subtitle_style.size_pct += 0.01;
        two.quick_sort[1].folder = Some("/Rejects".into());
        two.subtitle_style.opacity = 0.5;
        let sorts = one.merged_body(Some(&sorts), Some(&base)).unwrap();
        let sorts = two.merged_body(Some(&sorts), Some(&base)).unwrap();
        let both: Settings = toml::from_str(&sorts).unwrap();
        assert_eq!(both.quick_sort[0], one.quick_sort[0]);
        assert_eq!(both.quick_sort[1], two.quick_sort[1]);
        assert_eq!(both.subtitle_style.size_pct, one.subtitle_style.size_pct);
        assert_eq!(both.subtitle_style.opacity, 0.5);
        // Unpinning here is a change, and counts.
        let base = toml::Table::try_from(&now).unwrap();
        let unpinned = Settings {
            picker_dir: None,
            ..now
        };
        let file = unpinned.merged_body(Some(&file), Some(&base)).unwrap();
        assert!(!file.contains("/Pinned"));
    }

    #[test]
    fn a_short_file_gets_only_the_changed_key() {
        let text = "# mine\nstart_speed = 12.0 # quick\n";
        let mut s: Settings = toml::from_str(text).unwrap();
        assert_eq!(s.file_body(Some(text)), None, "nothing changed");
        s.show_toolbar = !Settings::default().show_toolbar;
        let out = s.file_body(Some(text)).unwrap();
        assert_eq!(
            out,
            format!("{text}show_toolbar = {}\n", s.show_toolbar),
            "one line added"
        );
    }

    /// Early 0.8 builds wrote `hide_playback_cursor = false`. A save moves the opt-out to
    /// its current name and drops the old one: keeping both would make serde refuse the
    /// file (a duplicate field) and every setting would fall back to its default.
    #[test]
    fn a_save_moves_the_old_cursor_key_to_its_new_name() {
        let text = "# mine\nhide_playback_cursor = false\n";
        let s: Settings = toml::from_str(text).unwrap();
        assert_eq!(s.cursor_auto_hide, CursorAutoHide::Never);
        let out = s.file_body(Some(text)).expect("the old name is replaced");
        assert!(!out.contains("hide_playback_cursor"), "{out}");
        assert!(out.contains("cursor_auto_hide = \"never\""), "{out}");
        let back: Settings = toml::from_str(&out).expect("still loads");
        assert_eq!(back.cursor_auto_hide, CursorAutoHide::Never);
    }

    /// The see-through setting Windows and Linux had before (#325) comes along once. Setting the new
    /// one back to its default afterwards holds, as nothing of the old one is left in the file.
    /// The check and the eye of each kind of file (task #290).
    #[test]
    fn what_browse_doesnt_list_the_viewer_passes_over() {
        use AsFits::{Always, Automatic, Never};
        let mut s = Settings::default();
        for media in Media::ALL {
            let viewer = match media {
                Media::Other => Never,
                Media::Code => Automatic,
                _ => Always,
            };
            assert_eq!(s.viewer_has(media), viewer, "{media:?}");
        }
        // Its eye closes with the check, and opens with it again.
        s.set_browse_has(Media::Video, false);
        assert_eq!(
            (s.browse_has(Media::Video), s.viewer_has(Media::Video)),
            (Never, Never)
        );
        s.set_browse_has(Media::Video, true);
        assert_eq!(s.viewer_has(Media::Video), Always);
        // One that was closed by itself stays closed.
        s.set_viewer_has(Media::Archive, false);
        s.set_browse_has(Media::Archive, false);
        s.set_browse_has(Media::Archive, true);
        assert_eq!(
            (s.browse_has(Media::Archive), s.viewer_has(Media::Archive)),
            (Always, Never)
        );
        assert!(!s.show_archives);
        // Opening the eye of a kind that isn't listed lists it.
        s.set_browse_has(Media::Model, false);
        s.set_viewer_has(Media::Model, true);
        assert_eq!(
            (s.browse_has(Media::Model), s.viewer_has(Media::Model)),
            (Always, Always)
        );
        // Code follows the folder until somebody has chosen.
        s.set_viewer_has(Media::Code, true);
        assert_eq!(
            (s.browse_has(Media::Code), s.viewer_has(Media::Code)),
            (Always, Always)
        );
        s.set_browse_has(Media::Code, false);
        assert_eq!(s.viewer_has(Media::Code), Never);
        assert_eq!(s.shown().code, Never);
        // What can't be shown has no eye.
        s.set_viewer_has(Media::Other, true);
        assert_eq!(s.viewer_has(Media::Other), Never);
        let text = toml::to_string(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
    }

    #[test]
    fn the_old_panel_opacity_is_gone_after_a_save() {
        let old = "# mine\nfullscreen = true\ninfo_opacity = 88\n";
        let mut s = settings_text::read(old).unwrap().settings;
        let mac = cfg!(target_os = "macos");
        assert_eq!(s.panel_opacity, if mac { 92 } else { 88 });
        let base = toml::Table::try_from(&s).unwrap();
        s.panel_opacity = 92;
        let file = s.merged_body(Some(old), Some(&base)).unwrap();
        assert!(
            !file.contains("info_opacity") && file.contains("# mine"),
            "{file}"
        );
        assert_eq!(
            settings_text::read(&file).unwrap().settings.panel_opacity,
            92
        );
    }

    #[test]
    fn saving_unchanged_settings_writes_nothing() {
        let text = hand_edited();
        let loaded: Settings = toml::from_str(&text).unwrap();
        assert_eq!(
            loaded.file_body(Some(&text)),
            None,
            "the file already says this"
        );
    }

    #[test]
    fn a_save_keeps_comments_and_unknown_keys_and_changes_only_the_value() {
        let text = hand_edited();
        let mut s: Settings = toml::from_str(&text).unwrap();
        s.mute_live_audio = !s.mute_live_audio;
        let out = s.file_body(Some(&text)).expect("a change is written");
        assert!(
            out.starts_with("# my notes about these settings\n"),
            "{out}"
        );
        assert!(out.contains("future_key = \"newer version\" # keep me"));
        assert!(out.contains("[unknown_table]\nanything = 1"));
        assert!(out.contains("experimental = true"));
        let back: Settings = toml::from_str(&out).unwrap();
        assert_eq!(back, s, "and it reads back as the saved settings");
        let changed: Vec<_> = text
            .lines()
            .zip(out.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(changed.len(), 1, "one line differs: {changed:?}");
    }

    #[test]
    fn pinning_a_folder_removes_last_folder_from_the_file() {
        let mut s = Settings {
            last_folder: Some(PathBuf::from("C:/Photos")),
            ..Settings::default()
        };
        let text = s.file_body(None).unwrap();
        assert!(text.contains("last_folder"));
        s.picker_dir = Some(PathBuf::from("D:/Pinned"));
        let out = s.file_body(Some(&text)).unwrap();
        assert!(!out.contains("last_folder"), "{out}");
        assert!(out.contains("picker_dir"));
    }

    #[test]
    fn a_first_run_or_a_damaged_file_gets_a_fresh_file() {
        let s = Settings::default();
        let fresh = s.file_body(None).unwrap();
        assert!(fresh.starts_with("# "), "the header comment");
        assert_eq!(s.file_body(Some("start_speed = = 1\n[")).unwrap(), fresh);
    }

    /// Values from a newer version stay in the file until the user changes that setting here.
    #[test]
    fn a_value_it_could_not_use_survives_a_save() {
        let newer = "describe_backend = \"cloud\" # new in 2.0\npicker_dir = \"/Pinned\"\n\n[subtitle_style]\nsize_pct = \"huge\"\n\n[[quick_sort]]\nfolder = \"/Shared\"\nmode = \"link\"\n";
        let mut s = settings_text::read(newer).unwrap().settings;
        s.clamp();
        assert_eq!(s.file_body(Some(newer)), None, "nothing changed");
        s.movie_night_mode = true;
        let saved = s.file_body(Some(newer)).unwrap();
        for kept in [
            "\"cloud\" # new in 2.0",
            "\"/Pinned\"",
            "\"huge\"",
            "\"link\"",
        ] {
            assert!(saved.contains(kept), "{kept} in {saved}");
        }
        assert!(saved.contains("movie_night_mode = true"));
        s.describe_backend = DescribeBackend::LocalEndpoint;
        s.quick_sort[1].folder = Some(PathBuf::from("/Mine"));
        let saved = s.file_body(Some(&saved)).unwrap();
        assert!(saved.contains("describe_backend = \"local_endpoint\" # new in 2.0"));
        assert!(
            saved.contains("/Mine") && !saved.contains("\"link\""),
            "{saved}"
        );
        assert!(saved.contains("\"huge\""));
    }

    #[test]
    fn continuous_episodes_is_opt_in_and_survives_restart() {
        let mut s: Settings = toml::from_str("").unwrap();
        assert!(!s.continuous_episodes);
        s.continuous_episodes = true;
        let saved = toml::to_string_pretty(&s).unwrap();
        assert!(
            toml::from_str::<Settings>(&saved)
                .unwrap()
                .continuous_episodes
        );
    }

    #[test]
    fn movie_night_mode_is_opt_in_and_round_trips() {
        let mut s: Settings = toml::from_str("").unwrap();
        assert!(!s.movie_night_mode);
        s.movie_night_mode = true;
        let loaded: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert!(loaded.movie_night_mode);
    }

    #[test]
    fn deinterlace_defaults_to_auto_and_preserves_off() {
        let mut s: Settings = toml::from_str("").unwrap();
        assert!(s.deinterlace);
        s.deinterlace = false;
        let saved = toml::to_string_pretty(&s).unwrap();
        assert!(!toml::from_str::<Settings>(&saved).unwrap().deinterlace);
    }

    #[test]
    fn cursor_modes_round_trip_and_preserve_the_old_opt_out() {
        for (source, expected) in [
            ("", "playback"),
            ("hide_playback_cursor = true", "playback"),
            ("hide_playback_cursor = false", "never"),
            ("cursor_auto_hide = 'always'", "always"),
            ("cursor_auto_hide = 'playback'", "playback"),
            ("cursor_auto_hide = 'never'", "never"),
        ] {
            let settings: Settings = toml::from_str(source).unwrap();
            let text = toml::to_string_pretty(&settings).unwrap();
            assert_eq!(
                text.parse::<toml::Table>().unwrap()["cursor_auto_hide"].as_str(),
                Some(expected),
                "{source}"
            );
            assert!(!text.contains("hide_playback_cursor"));
            assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        }
    }

    #[test]
    fn default_round_trips_through_toml() {
        let s = Settings::default();
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn ansi_arts_look_is_as_the_file_says_until_chosen() {
        let d = Settings::default();
        assert_eq!(d.ansi_art_look, AnsiArtLook::AsFile);
        // The default is written like any other, and a file without the key has it.
        let text = toml::to_string(&d).unwrap();
        assert!(text.contains("ansi_art_look = \"as_file\""), "{text}");
        let s: Settings = toml::from_str("text_size = 14\n").unwrap();
        assert_eq!(s.ansi_art_look, AnsiArtLook::AsFile);
        for (look, word) in [(AnsiArtLook::Dos, "dos"), (AnsiArtLook::Square, "square")] {
            let s: Settings = toml::from_str(&format!("ansi_art_look = \"{word}\"\n")).unwrap();
            assert_eq!(s.ansi_art_look, look);
            let again: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
            assert_eq!(again.ansi_art_look, look);
        }
        let names: Vec<&str> = AnsiArtLook::ALL.iter().map(|(_, name)| *name).collect();
        assert_eq!(names, ["Automatic", "DOS screen", "Square pixels"]);
    }

    #[test]
    fn model_look_defaults_round_trips_and_clamps() {
        let d = Settings::default();
        assert_eq!(d.model_color, blaze_mesh::DEFAULT_COLOR);
        assert_eq!(d.model_cut_color, blaze_mesh::OPENSCAD_CUT_COLOR);
        let s: Settings = toml::from_str("model_cut_color = [200, 0, 0]\n").unwrap();
        assert_eq!(s.model_cut_color, [200, 0, 0]);
        assert_eq!(d.model_spin_rpm, 5.0);
        let s: Settings =
            toml::from_str("model_color = [10, 20, 30]\nmodel_spin_rpm = 0.75\n").unwrap();
        assert_eq!((s.model_color, s.model_spin_rpm), ([10, 20, 30], 0.75));
        // A whole number in the file reads as a speed too.
        let s: Settings = toml::from_str("model_spin_rpm = 7\n").unwrap();
        assert_eq!(s.model_spin_rpm, 7.0);
        let mut s: Settings = toml::from_str("model_spin_rpm = 0\n").unwrap();
        s.clamp();
        assert_eq!(s.model_spin_rpm, MODEL_SPIN_RPM_MIN);
        s.model_spin_rpm = 250.0;
        s.clamp();
        assert_eq!(s.model_spin_rpm, MODEL_SPIN_RPM_MAX);
        assert_eq!(clamp_spin_rpm(0.6), 0.5, "onto a quarter step");
        assert_eq!(clamp_spin_rpm(f32::NAN), 5.0);
    }

    #[test]
    fn panel_positions_round_trip_and_default_to_none() {
        let mut s = Settings::default();
        assert_eq!(s.panel_pos_inspector, None);
        s.panel_pos_inspector = Some((120.5, 40.0));
        s.panel_pos_tree = Some((0.0, 0.0));
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.panel_pos_inspector, Some((120.5, 40.0)));
        assert_eq!(back.panel_pos_tree, Some((0.0, 0.0)));
        assert_eq!(back.panel_pos_help, None);
    }

    #[test]
    fn clamp_panel_pos_keeps_the_panel_inside_the_window() {
        // In-bounds passes through untouched.
        assert_eq!(
            clamp_panel_pos((100.0, 50.0), (300.0, 200.0), (1000.0, 800.0)),
            (100.0, 50.0)
        );
        // Saved on a bigger window: pulled back so the whole panel fits.
        assert_eq!(
            clamp_panel_pos((900.0, 700.0), (300.0, 200.0), (1000.0, 800.0)),
            (700.0, 600.0)
        );
        // Negative (dragged off the top-left on some setups): pinned to origin.
        assert_eq!(
            clamp_panel_pos((-50.0, -10.0), (300.0, 200.0), (1000.0, 800.0)),
            (0.0, 0.0)
        );
        // Panel larger than the window: top-left, title bar reachable.
        assert_eq!(
            clamp_panel_pos((100.0, 100.0), (2000.0, 900.0), (1000.0, 800.0)),
            (0.0, 0.0)
        );
        // Garbage coordinates reset to the origin instead of poisoning the layout.
        assert_eq!(
            clamp_panel_pos((f32::NAN, f32::INFINITY), (300.0, 200.0), (1000.0, 800.0)),
            (0.0, 0.0)
        );
    }

    #[test]
    fn missing_keys_fall_back_to_defaults() {
        // Only `fullscreen` set; everything else defaults.
        let s: Settings = toml::from_str("fullscreen = true\n").unwrap();
        assert!(s.fullscreen);
        assert_eq!(s.start_speed, Settings::default().start_speed);
        assert_eq!(s.scale_mode, ScaleModePref::Fit);
        assert_eq!(s.panel_opacity, 92);
    }

    #[test]
    fn old_key_value_fullscreen_file_still_loads() {
        // The previous format was a `key = value` subset of TOML.
        let s = toml::from_str::<Settings>("fullscreen = false\n").unwrap();
        assert!(!s.fullscreen);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let s: Settings =
            toml::from_str("fullscreen = true\nlegacy_option = 42\n").expect("ignore unknown");
        assert!(s.fullscreen);
    }

    #[test]
    fn scale_mode_round_trips_each_variant() {
        for (text, mode) in [
            ("scale_mode = \"fit\"", ScaleModePref::Fit),
            ("scale_mode = \"fill\"", ScaleModePref::Fill),
            ("scale_mode = \"original\"", ScaleModePref::Original),
        ] {
            assert_eq!(toml::from_str::<Settings>(text).unwrap().scale_mode, mode);
        }
    }

    #[test]
    fn clamp_bounds_out_of_range_values() {
        let mut s = Settings {
            start_speed: 1000.0,
            ramp_secs: -5.0,
            max_advance_rate: 99_999,
            hold_delay_ms: 60_000,
            panel_opacity: 200,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(s.start_speed, 60.0);
        assert_eq!(s.ramp_secs, 0.0);
        assert_eq!(s.max_advance_rate, 1000);
        assert_eq!(s.hold_delay_ms, 2000);
        assert_eq!(s.panel_opacity, 100);
    }

    #[test]
    fn clamp_resets_non_finite_floats() {
        let mut s = Settings {
            start_speed: f32::NAN,
            ramp_secs: f32::INFINITY,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(s.start_speed, Settings::default().start_speed);
        assert_eq!(s.ramp_secs, Settings::default().ramp_secs);
    }

    #[test]
    fn slideshow_interval_defaults_when_missing() {
        // A file that doesn't mention slideshow gets the shared default (4.0s).
        let s: Settings = toml::from_str("fullscreen = true\n").unwrap();
        assert_eq!(
            s.slideshow_interval_secs,
            slideshow::DEFAULT_INTERVAL.as_secs_f64()
        );
    }

    #[test]
    fn slideshow_interval_clamps_to_the_shared_bounds() {
        let lo = slideshow::MIN_INTERVAL.as_secs_f64();
        let hi = slideshow::MAX_INTERVAL.as_secs_f64();

        let mut s = Settings {
            slideshow_interval_secs: 9999.0,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(s.slideshow_interval_secs, hi);

        let mut s = Settings {
            slideshow_interval_secs: -5.0,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(s.slideshow_interval_secs, lo);

        // More than any `Duration` holds.
        let mut huge = Settings {
            slideshow_interval_secs: 1e30,
            ..Settings::default()
        };
        huge.clamp();
        assert_eq!(
            huge.slideshow_interval_secs,
            slideshow::clamp_interval(Duration::MAX).as_secs_f64()
        );
        // Non-finite resets to the default rather than panicking in `from_secs_f64`.
        let mut s = Settings {
            slideshow_interval_secs: f64::NAN,
            ..Settings::default()
        };
        s.clamp();
        assert_eq!(
            s.slideshow_interval_secs,
            slideshow::DEFAULT_INTERVAL.as_secs_f64()
        );
    }

    #[test]
    fn startup_mode_defaults_to_remember_and_resolves_to_last() {
        // An old file with only `fullscreen` (no startup_mode) keeps the old
        // "remember the last mode" behavior.
        let s = toml::from_str::<Settings>("fullscreen = true\n").unwrap();
        assert_eq!(s.startup_mode, StartupMode::Remember);
        assert!(
            s.start_fullscreen(),
            "Remember resolves to the saved fullscreen"
        );

        let s = toml::from_str::<Settings>("fullscreen = false\n").unwrap();
        assert!(!s.start_fullscreen());
    }

    #[test]
    fn startup_mode_pins_override_the_saved_last_mode() {
        // Fullscreen / Windowed ignore the remembered `fullscreen` bool entirely.
        let s = Settings {
            startup_mode: StartupMode::Fullscreen,
            fullscreen: false,
            ..Settings::default()
        };
        assert!(s.start_fullscreen());

        let s = Settings {
            startup_mode: StartupMode::Windowed,
            fullscreen: true,
            ..Settings::default()
        };
        assert!(!s.start_fullscreen());
    }

    #[test]
    fn startup_mode_round_trips_each_variant() {
        for (text, mode) in [
            ("startup_mode = \"fullscreen\"", StartupMode::Fullscreen),
            ("startup_mode = \"windowed\"", StartupMode::Windowed),
            ("startup_mode = \"remember\"", StartupMode::Remember),
        ] {
            assert_eq!(toml::from_str::<Settings>(text).unwrap().startup_mode, mode);
        }
    }

    #[test]
    fn appearance_mode_round_trips_and_defaults_to_system() {
        // Absent in old files → System (follow the OS, the pre-#46 behavior).
        let s: Settings = toml::from_str("fullscreen = true\n").unwrap();
        assert_eq!(s.appearance_mode, AppearanceMode::System);

        for (text, mode) in [
            ("appearance_mode = \"system\"", AppearanceMode::System),
            ("appearance_mode = \"light\"", AppearanceMode::Light),
            ("appearance_mode = \"dark\"", AppearanceMode::Dark),
        ] {
            assert_eq!(
                toml::from_str::<Settings>(text).unwrap().appearance_mode,
                mode
            );
        }
    }

    #[test]
    fn letterbox_for_picks_the_theme_matching_fill() {
        let s = Settings {
            letterbox: [1, 2, 3],
            letterbox_light: [201, 202, 203],
            ..Settings::default()
        };
        assert_eq!(s.letterbox_for(true), [1, 2, 3]);
        assert_eq!(s.letterbox_for(false), [201, 202, 203]);

        // An old file (no letterbox_light) still gets the light default.
        let s: Settings = toml::from_str("letterbox = [9, 9, 9]\n").unwrap();
        assert_eq!(s.letterbox_for(true), [9, 9, 9]);
        assert_eq!(s.letterbox_for(false), Settings::default().letterbox_light);
    }

    #[test]
    fn malformed_toml_is_not_accepted() {
        // `load()` would fall back to defaults; the parse itself must error.
        assert!(toml::from_str::<Settings>("this is = = not valid").is_err());
    }

    #[test]
    fn a_pinned_picker_forgets_history_even_if_the_pin_is_offline() {
        let mut settings = Settings {
            last_folder: Some("old".into()),
            ..Default::default()
        };
        settings.clamp();
        assert_eq!(
            settings.last_folder.as_deref(),
            Some(std::path::Path::new("old"))
        );
        settings.picker_dir = Some("offline".into());
        settings.clamp();
        assert_eq!(settings.last_folder, None);
        settings.picker_dir = None;
        settings.clamp();
        assert_eq!(settings.last_folder, None);
    }

    #[test]
    fn picker_dir_round_trips_and_defaults_to_none() {
        // Absent in old files → None (start in the current photo's folder).
        let s: Settings = toml::from_str("fullscreen = true\n").unwrap();
        assert_eq!(s.picker_dir, None);

        // A pinned folder round-trips through TOML.
        let s = Settings {
            picker_dir: Some(PathBuf::from("/home/jd/Pictures")),
            ..Settings::default()
        };
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(s.picker_dir, back.picker_dir);
    }

    #[test]
    fn window_geometry_round_trips_and_defaults_to_none() {
        // Absent in old files → None (no window restore, falls back to the default spot).
        let s: Settings = toml::from_str("fullscreen = true\n").unwrap();
        assert_eq!(s.window, None);

        // Present → restored exactly.
        let s = Settings {
            window: Some(WindowGeometry {
                x: -100,
                y: 40,
                w: 1280,
                h: 800,
            }),
            ..Settings::default()
        };
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(s.window, back.window);
    }

    /// A primary monitor at the origin plus a second one to its left (negative x), the
    /// classic dual-monitor layout the off-screen guard has to get right.
    const MONS: &[(i32, i32, u32, u32)] = &[(0, 0, 1920, 1080), (-1920, 0, 1920, 1080)];

    fn geom(x: i32, y: i32) -> WindowGeometry {
        WindowGeometry {
            x,
            y,
            w: 1280,
            h: 800,
        }
    }

    #[test]
    fn geometry_on_screen_accepts_a_fully_visible_window() {
        assert!(geometry_on_screen(
            geom(100, 100),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
        // Fully on the left (negative-x) monitor counts too.
        assert!(geometry_on_screen(
            geom(-1800, 100),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
    }

    #[test]
    fn geometry_on_screen_rejects_a_fully_off_screen_window() {
        // Far to the right of every monitor (e.g. the second display was unplugged).
        assert!(!geometry_on_screen(
            geom(10_000, 100),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
        // Above every monitor.
        assert!(!geometry_on_screen(
            geom(100, -5_000),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
        // No monitors at all → never visible.
        assert!(!geometry_on_screen(
            geom(0, 0),
            &[],
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
    }

    #[test]
    fn geometry_on_screen_thresholds_a_sliver() {
        // Window pushed right so only 150px overlap the primary monitor — below the
        // 200px minimum, so it's treated as off-screen (not enough to grab).
        assert!(!geometry_on_screen(
            geom(1920 - 150, 100),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
        // Pull it back so 300px overlap — comfortably grabbable.
        assert!(geometry_on_screen(
            geom(1920 - 300, 100),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
    }

    #[test]
    fn geometry_on_screen_requires_a_visible_title_bar_strip() {
        // Dropped almost entirely below the monitor: only 40px of height remain on
        // screen, under the 80px minimum, so the title bar isn't reachable → rejected.
        assert!(!geometry_on_screen(
            geom(100, 1080 - 40),
            MONS,
            MIN_VISIBLE_W,
            MIN_VISIBLE_H
        ));
    }

    #[test]
    fn a_folder_has_one_key_and_a_key_has_one_folder() {
        use crate::quick_sort::SortMode;
        let mut s = Settings::default();
        let folder = |s: &Settings, i: usize| s.quick_sort[i].folder.clone();
        s.give_folder_key(1, Path::new("/Keepers"));
        s.quick_sort[1].label = "Best".into();
        s.quick_sort[3].mode = SortMode::Copy;
        // To another key: the first one is free again, and the new one goes on copying.
        s.give_folder_key(3, Path::new("/Keepers"));
        assert_eq!(
            (folder(&s, 1), folder(&s, 3)),
            (None, Some("/Keepers".into()))
        );
        assert!(s.quick_sort[1].label.is_empty());
        assert_eq!(s.quick_sort[3].mode, SortMode::Copy);
        // Another folder takes it over, without the name someone gave the old one.
        s.quick_sort[3].label = "Best".into();
        s.give_folder_key(3, Path::new("/Rejects"));
        assert_eq!(s.quick_sort[3].display_label(), "Rejects");
        s.take_folder_key(Path::new("/Rejects"));
        s.give_folder_key(99, Path::new("/Rejects"));
        assert!(s.quick_sort.iter().all(|s| s.folder.is_none()));
    }
}
