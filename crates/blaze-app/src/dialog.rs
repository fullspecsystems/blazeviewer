//! Our own dialog windows (Settings, About), rendered with **egui** in a second
//! winit window with its own small wgpu surface.
//!
//! Why ours instead of a native dialog: a native Win32 TaskDialog can't show a
//! large custom icon or follow the OS dark theme. egui gives both for free (and
//! ports to macOS later). The dialog only runs while open — off the photo hot path.
//! egui is locked to the OS-resolved light/dark theme at open, and the `pbui`
//! design-system style (tokens + components) is reasserted each frame on top.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_wgpu::wgpu;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Theme, Window, WindowButtons, WindowId};

use blaze_app_core::prompt::{default_instruction, length_preset_index, LENGTH_PRESETS};
use blaze_decode::{decode_named_bytes, FitBox};
use blaze_source::OpenProgress;

use crate::action::Action;
use crate::keymap::{KeyChord, Keymap};
use crate::settings;
use blaze_ui as pbui;

/// Which dialog a [`DialogWindow`] is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    About,
    Settings,
    /// A themed Yes/No confirmation (e.g. permanent delete). The prompt text is
    /// carried on the [`DialogWindow`]; the answer surfaces via
    /// [`DialogWindow::take_confirm_result`].
    Confirm,
    /// The same for several files on their way to the Recycle Bin, where Undo reaches them.
    ConfirmTrash,
    /// What was thrown away in Blaze during this session, deleted for good (task #412): the first line of the text is the
    /// question. Cancel is the default, Return and Esc cancel, and only a click deletes.
    DeleteTrashed,
    /// Whether a file Blaze can't show may open in its usual program (task #411). The text is the question, a newline, the
    /// rest, and then the buttons, each after a unit separator (`\u{1f}`): its Open, if there is one, Show in File
    /// Explorer, and Cancel. The first one goes with Return; the answer is its number ([`DialogWindow::take_choice`]).
    OpenElsewhere,
    /// A one-button informational / error notice (e.g. an archive-open failure):
    /// a warning icon + the body text + a single OK button. The body is carried on
    /// the [`DialogWindow`]; OK / Esc close it (OK surfaces as
    /// [`take_confirm_result`] `Some(true)`). Opened via [`crate::App::open_message`].
    ///
    /// [`take_confirm_result`]: DialogWindow::take_confirm_result
    Message,
    /// Esc in full screen: quit, or leave full screen, with "Remember my choice".
    QuitPrompt,
    /// Quitting would lose what's selected (task #275).
    LoseSelection,
    /// After copying a photo: include the original file?
    CopyPrompt,
    /// An archive password prompt: a lock icon + the prompt, a masked text field,
    /// an optional inline error (after a wrong attempt), and an Unlock/Cancel bar.
    /// Unlock surfaces as [`take_confirm_result`] `Some(true)` with the entered text
    /// available via [`take_submitted_password`]; Cancel / Esc surface `Some(false)`
    /// / close it. Opened via [`crate::App::prompt_archive_password`].
    ///
    /// [`take_confirm_result`]: DialogWindow::take_confirm_result
    /// [`take_submitted_password`]: DialogWindow::take_submitted_password
    Password,
    /// The "Ask about image" prompt (task #44): a sparkles icon + a **multi-line** text
    /// field for a question about the current photo, and an Ask/Cancel bar. Ask surfaces as
    /// [`take_confirm_result`] `Some(true)` with the text via [`take_ask_result`]; the core
    /// runs it through the describe backend. Cancel / Esc close it.
    ///
    /// [`take_confirm_result`]: DialogWindow::take_confirm_result
    /// [`take_ask_result`]: DialogWindow::take_ask_result
    AskImage,
    GoToPage,
    /// An archive-loading progress view: a message, a determinate progress bar driven
    /// by a [`blaze_source::OpenProgress`] handle, the bytes/percent done, and a single
    /// **Cancel** button. Cancel (or Esc) requests cancellation of the in-flight eager
    /// 7z decode. A `Password` dialog turns into this in place once the password is
    /// verified (see [`become_loading`](DialogWindow::become_loading)); the non-password
    /// paths open it fresh.
    Loading,
    /// Export mode's **Custom…** size (task #89, rung 2): a "Resize by" menu (long edge /
    /// width / height / percentage), a number field, the result for this image, and an
    /// OK/Cancel bar. Seeded with [`seed_export_size`](DialogWindow::seed_export_size); OK
    /// surfaces as [`take_confirm_result`](DialogWindow::take_confirm_result) `Some(true)`
    /// with the size via [`take_export_size`](DialogWindow::take_export_size).
    ExportSize,
    /// Renaming many files at once (task #369): [`crate::rename_dialog`], lent to [`render`](DialogWindow::render) by the
    /// shell, which feeds it from the core and carries out what it asks.
    RenameMany,
    /// One of them can't be renamed: Skip This File, Try Again or Stop Renaming, via
    /// [`take_choice`](DialogWindow::take_choice), with "Skip others with the same problem" in
    /// [`remember`](DialogWindow::remember).
    RenameQuestion,
    /// Blaze had stopped in the middle of renaming: Put Old Names Back, Finish Renaming or Leave as It Is.
    RenameInterrupted,
    /// Rename for the file on screen (task #369): its name, selected without its ending, a line for what's wrong with
    /// what's typed, and Rename/Cancel. Rename surfaces as [`take_confirm_result`](DialogWindow::take_confirm_result)
    /// `Some(true)` with the name via [`take_submitted_name`](DialogWindow::take_submitted_name).
    NameFile,
    /// A mapped drive that isn't connected (task #432, Windows), with Connect: [`crate::network_sheet`], seeded with
    /// [`seed_network`](DialogWindow::seed_network). It surfaces as [`take_confirm_result`](DialogWindow::take_confirm_result).
    NetworkDrive,
    /// A field for the address of a folder on another computer (Linux), by the same sheet.
    ConnectServer,
}

impl DialogKind {
    /// Whether the viewer waits for an answer. Settings change what's seen behind them, renaming many files has a window of its own beside the viewer, and while something is
    /// opened or read, somebody may go on looking.
    pub fn asks(self) -> bool {
        !matches!(
            self,
            Self::About | Self::Settings | Self::Loading | Self::RenameMany
        )
    }
}

/// Which section of the Settings dialog is showing. Edits auto-save live across every
/// tab (the bottom bar is just **Done**); tabs only switch what's visible.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum SettingsTab {
    #[default]
    General,
    Display,
    /// How text files look (task #173), if they're part of the library.
    Text,
    Video,
    Ai,
    /// Quick Sort's sixteen destination-folder slots (task #136). Its own tab, matching
    /// the macOS pane: sixteen folder rows are a screen's worth of content, and folding
    /// them into General would blow that tab's height and bury a feature you configure
    /// once then use for hours.
    QuickSort,
    Shortcuts,
}

/// The Test-connection state for the AI tab: the probe runs off-thread so the dialog stays
/// responsive, and the result is shown inline.
#[derive(Default)]
enum ConnTest {
    #[default]
    Idle,
    Testing(std::sync::mpsc::Receiver<blaze_app_core::describe::ProbeReport>),
    /// A finished probe: `ok` colors the line (green/amber/red), `msg` is the summary.
    Done {
        ok: bool,
        msg: String,
    },
}

/// The egui-facing edit state for the Settings form — the same fields as
/// [`settings::Settings`] but in shapes the egui widgets want (a combo index, an
/// `f32` color). Built from the live settings on open ([`SettingsDraft::from_settings`])
/// and folded back live on every edit ([`SettingsDraft::to_settings`]) — auto-save.
struct SettingsDraft {
    /// Display refresh in Hz — caps the max-speed slider (not persisted).
    refresh_hz: u32,
    start_speed: f32,
    ramp_secs: f32,
    max_fps: u32,
    hold_delay_ms: u32,
    /// The dates going by while someone moves fast (task #274).
    passing_date: settings::PassingDate,
    scroll_action: usize, // 0 = Pan, 1 = Zoom (what a plain scroll does)
    recursive: bool,
    show_archives: bool, // list archives as folder doors while browsing (task #104)
    show_audio: bool,    // list audio files while browsing (task #179)
    scale_mode: usize,   // 0 = Fit, 1 = Fill, 2 = Original
    appearance: usize,   // 0 = System, 1 = Light, 2 = Dark (#46)
    accent_source: usize, // 0 = System, 1 = Custom, 2 = Blaze Orange (accent color)
    accent_custom: [u8; 3], // sRGB bytes — the custom accent (egui `color_edit_button_srgb`)
    info_line_align: usize, // 0 = Left, 1 = Center, 2 = Right (task #54)
    // The docked windowed toolbar (task #61).
    show_toolbar: bool,
    // Image-info readout (`i`): the launch default + which fields it lists (task #54).
    show_image_info: bool,
    info_show_folder: bool,
    info_show_filename: bool,
    info_show_resolution: bool,
    info_show_codec: bool,
    // The four colours below are sRGB bytes, as `Settings` stores them, and are edited with
    // `color_edit_button_srgb`. They were once `[f32; 3]` handed to `color_edit_button_rgb`,
    // which reads *linear* RGB: every swatch showed paler than the colour in use, and a picked
    // colour saved darker than it looked. Bytes can't be passed to that widget at all.
    letterbox: [u8; 3],       // the dark-theme fill
    letterbox_light: [u8; 3], // the light-mode fill (#46)
    model_color: [u8; 3],     // 3D models the file leaves uncoloured (task #153)
    model_cut_color: [u8; 3], // an OpenSCAD design's cut faces (task #171)
    model_spin_rpm: f32,      // `P`'s turntable, turns per minute
    panel_opacity: u8,        // 50..100
    startup_mode: usize,      // 0 = Fullscreen, 1 = Windowed, 2 = Remember
    esc_fullscreen: settings::EscFullscreen,
    copy_photo: settings::CopyPhoto,
    deinterlace: bool,
    movie_night_mode: bool,
    sound_picture: settings::SoundPicture,
    continuous_episodes: bool,
    cursor_auto_hide: settings::CursorAutoHide,
    slideshow_interval: f64, // seconds (default slideshow dwell)
    slideshow_motion: bool,
    /// File-picker start: `false` = the current photo's folder, `true` = a pinned folder.
    picker_fixed: bool,
    /// The pinned folder (when `picker_fixed`); `None` until the user chooses one.
    picker_dir: Option<PathBuf>,
    /// Quick Sort's destination slots (task #136). Always `SLOT_COUNT` long — the draft
    /// pads a short saved list, so the tab can index every row without bounds checks.
    quick_sort: Vec<blaze_app_core::quick_sort::QuickSortSlot>,
    // --- AI descriptions (task #44) ---
    describe_endpoint: String,
    describe_model: String,
    /// Empty uses the built-in instruction for the selected response length.
    describe_prompt: String,
    describe_length: usize, // index into LENGTH_PRESETS (Brief / Standard / Detailed)
    describe_auto: bool,
    speak_descriptions: bool,
    // --- Subtitles (task #90.4) ---
    /// The style itself, held as the real [`SubtitleStyle`] rather than flattened into
    /// scalar form fields. The macOS pane needs a flat `SubtitleStyleFfi` because a struct
    /// can't cross the bridge; egui binds the struct directly, so there is nothing to
    /// flatten and no second definition to keep in sync.
    subtitle: blaze_app_core::subtitle::SubtitleStyle,
    /// Settings ▸ Playback ▸ Subtitles ▸ "Always show forced subtitles" (task #99). Behaviour, not
    /// style, so it sits beside `subtitle` rather than inside it.
    forced_subtitles: bool,
    /// Settings ▸ Playback ▸ Subtitles ▸ "Automatic transcription" (task #305). Turning it on turns subtitles on too
    /// (the core's settings path).
    automatic_transcription: bool,
    whisper_only_speech: bool,
    /// The drop shadow, held **apart** from `subtitle.shadow` (which is an `Option`).
    ///
    /// Toggling the shadow off must not throw away the blur/offset/colour you just tuned —
    /// switching it back on to find it reset to defaults reads as the toggle having eaten
    /// your work. So the params live here for the life of the dialog and `shadow_on` is
    /// what folds them into (or out of) the `Option`. Same reason the macOS draft splits
    /// them.
    shadow_on: bool,
    shadow: blaze_app_core::subtitle::Shadow,
    /// Text files (task #173).
    text: crate::text_tab::Look,
}

impl SettingsDraft {
    fn describe_max_tokens(&self) -> u32 {
        LENGTH_PRESETS[self.describe_length.min(LENGTH_PRESETS.len() - 1)]
    }

    /// Build the draft from the persisted model. `refresh_hz` caps the max-speed
    /// slider; an uncapped (`0`) or ≥refresh saved rate shows pinned at the ceiling.
    fn from_settings(s: &settings::Settings, refresh_hz: u32) -> Self {
        let hz = refresh_hz.max(1);
        let max_fps = if s.max_advance_rate == 0 || s.max_advance_rate >= hz {
            hz
        } else {
            s.max_advance_rate
        };
        Self {
            refresh_hz: hz,
            start_speed: s.start_speed,
            ramp_secs: s.ramp_secs,
            scroll_action: match s.scroll_action {
                settings::ScrollAction::Pan => 0,
                settings::ScrollAction::Zoom => 1,
            },
            max_fps,
            hold_delay_ms: s.hold_delay_ms,
            passing_date: s.passing_date,
            recursive: s.recursive,
            show_archives: s.show_archives,
            show_audio: s.show_audio,
            scale_mode: match s.scale_mode {
                settings::ScaleModePref::Fit => 0,
                settings::ScaleModePref::Fill => 1,
                settings::ScaleModePref::Original => 2,
            },
            appearance: match s.appearance_mode {
                settings::AppearanceMode::System => 0,
                settings::AppearanceMode::Light => 1,
                settings::AppearanceMode::Dark => 2,
            },
            accent_source: match s.accent_source {
                settings::AccentSource::System => 0,
                settings::AccentSource::Custom => 1,
                settings::AccentSource::Brand => 2,
            },
            accent_custom: s.accent_custom,
            info_line_align: match s.info_line_align {
                settings::InfoLineAlign::Left => 0,
                settings::InfoLineAlign::Center => 1,
                settings::InfoLineAlign::Right => 2,
            },
            show_toolbar: s.show_toolbar,
            show_image_info: s.show_image_info,
            info_show_folder: s.info_show_folder,
            info_show_filename: s.info_show_filename,
            info_show_resolution: s.info_show_resolution,
            info_show_codec: s.info_show_codec,
            letterbox: s.letterbox,
            letterbox_light: s.letterbox_light,
            model_color: s.model_color,
            model_cut_color: s.model_cut_color,
            model_spin_rpm: s.model_spin_rpm,
            panel_opacity: s.panel_opacity,
            startup_mode: match s.startup_mode {
                settings::StartupMode::Fullscreen => 0,
                settings::StartupMode::Windowed => 1,
                settings::StartupMode::Remember => 2,
            },
            esc_fullscreen: s.esc_fullscreen,
            copy_photo: s.copy_photo,
            slideshow_interval: s.slideshow_interval_secs,
            slideshow_motion: s.slideshow_motion,
            deinterlace: s.deinterlace,
            movie_night_mode: s.movie_night_mode,
            sound_picture: s.sound_picture,
            continuous_episodes: s.continuous_episodes,
            cursor_auto_hide: s.cursor_auto_hide,
            picker_fixed: s.picker_dir.is_some(),
            picker_dir: s.picker_dir.clone(),
            // Pad to the full slot count so the tab can index rows directly; a
            // settings.toml from an older build (or hand-edited) carries fewer.
            quick_sort: blaze_app_core::quick_sort::normalize_slots(s.quick_sort.clone()),
            describe_endpoint: s.describe_endpoint.clone(),
            describe_model: s.describe_model.clone(),
            describe_prompt: s.describe_prompt.clone().unwrap_or_default(),
            describe_length: length_preset_index(s.describe_max_tokens),
            describe_auto: s.describe_auto,
            speak_descriptions: s.speak_descriptions,
            subtitle: s.subtitle_style.clone(),
            forced_subtitles: s.forced_subtitles,
            automatic_transcription: s.automatic_transcription,
            whisper_only_speech: s.whisper_only_speech,
            shadow_on: s.subtitle_style.shadow.is_some(),
            // With no shadow saved, offer the owner-tuned "on" preset — a shadow that
            // switches on invisible reads as a broken toggle.
            shadow: s.subtitle_style.shadow.unwrap_or_default(),
            text: crate::text_tab::Look::of(s),
        }
    }

    /// Fold the edited draft back onto `base`, preserving fields the form doesn't
    /// expose (notably the remembered last fullscreen state). Clamped to valid ranges.
    fn to_settings(&self, base: &settings::Settings) -> settings::Settings {
        let mut s = base.clone();
        s.start_speed = self.start_speed;
        s.ramp_secs = self.ramp_secs;
        // The slider tops out at the refresh rate; that ceiling means "uncapped" (0).
        s.max_advance_rate = if self.max_fps >= self.refresh_hz {
            0
        } else {
            self.max_fps
        };
        s.hold_delay_ms = self.hold_delay_ms;
        s.passing_date = self.passing_date;
        s.scroll_action = match self.scroll_action {
            1 => settings::ScrollAction::Zoom,
            _ => settings::ScrollAction::Pan,
        };
        s.recursive = self.recursive;
        s.show_archives = self.show_archives;
        s.show_audio = self.show_audio;
        s.scale_mode = match self.scale_mode {
            1 => settings::ScaleModePref::Fill,
            2 => settings::ScaleModePref::Original,
            _ => settings::ScaleModePref::Fit,
        };
        s.appearance_mode = match self.appearance {
            1 => settings::AppearanceMode::Light,
            2 => settings::AppearanceMode::Dark,
            _ => settings::AppearanceMode::System,
        };
        s.accent_source = match self.accent_source {
            1 => settings::AccentSource::Custom,
            2 => settings::AccentSource::Brand,
            _ => settings::AccentSource::System,
        };
        s.accent_custom = self.accent_custom;
        s.info_line_align = match self.info_line_align {
            0 => settings::InfoLineAlign::Left,
            1 => settings::InfoLineAlign::Center,
            _ => settings::InfoLineAlign::Right,
        };
        s.show_toolbar = self.show_toolbar;
        s.show_image_info = self.show_image_info;
        s.info_show_folder = self.info_show_folder;
        s.info_show_filename = self.info_show_filename;
        s.info_show_resolution = self.info_show_resolution;
        s.info_show_codec = self.info_show_codec;
        s.letterbox = self.letterbox;
        s.letterbox_light = self.letterbox_light;
        s.model_color = self.model_color;
        s.model_cut_color = self.model_cut_color;
        s.model_spin_rpm = settings::clamp_spin_rpm(self.model_spin_rpm);
        s.panel_opacity = self.panel_opacity;
        s.startup_mode = match self.startup_mode {
            0 => settings::StartupMode::Fullscreen,
            1 => settings::StartupMode::Windowed,
            _ => settings::StartupMode::Remember,
        };
        s.esc_fullscreen = self.esc_fullscreen;
        s.copy_photo = self.copy_photo;
        s.slideshow_interval_secs = self.slideshow_interval;
        s.slideshow_motion = self.slideshow_motion;
        s.deinterlace = self.deinterlace;
        s.movie_night_mode = self.movie_night_mode;
        s.sound_picture = self.sound_picture;
        s.continuous_episodes = self.continuous_episodes;
        s.cursor_auto_hide = self.cursor_auto_hide;
        // Pin a folder only when "a specific folder" is selected *and* one was chosen;
        // otherwise fall back to the current-photo's-folder default.
        s.picker_dir = if self.picker_fixed {
            self.picker_dir.clone()
        } else {
            None
        };
        s.quick_sort = self.quick_sort.clone();
        // This shell shows no Backend picker (it has only the model server), so the saved
        // choice is kept, except a pin to Apple's on-device model: there is none here, and
        // without a control to change it describe would be stuck saying it needs a Mac.
        if s.describe_backend == settings::DescribeBackend::AppleOnDevice {
            s.describe_backend = settings::DescribeBackend::Auto;
        }
        s.describe_endpoint = self.describe_endpoint.trim().to_string();
        s.describe_model = self.describe_model.trim().to_string();
        // Empty custom prompt → None (use the built-in instruction).
        let prompt = self.describe_prompt.trim();
        s.describe_prompt = (!prompt.is_empty()).then(|| prompt.to_string());
        s.describe_max_tokens = self.describe_max_tokens();
        s.describe_auto = self.describe_auto;
        s.speak_descriptions = self.speak_descriptions;
        s.subtitle_style = self.subtitle.clone();
        s.forced_subtitles = self.forced_subtitles;
        s.automatic_transcription = self.automatic_transcription;
        s.whisper_only_speech = self.whisper_only_speech;
        // The toggle owns the `Option`; the params ride along in the draft either way.
        s.subtitle_style.shadow = self.shadow_on.then_some(self.shadow);
        self.text.fold(&mut s);
        s.clamp();
        s
    }

    /// The draft's live style, exactly as the fold will save it — what the preview draws.
    ///
    /// Goes through the same shadow fold as [`Self::to_settings`], so the swatch shows the
    /// shadow toggle honestly instead of drawing whatever `subtitle.shadow` last held.
    fn subtitle_style(&self) -> blaze_app_core::subtitle::SubtitleStyle {
        let mut st = self.subtitle.clone();
        st.shadow = self.shadow_on.then_some(self.shadow);
        st
    }
}

/// The keybinding editor's mutable state, lent to [`settings_ui`] so the inline
/// editor can read/rebind the draft keymap. The actual key *capture* happens in
/// [`DialogWindow::handle_capture_event`] (raw winit events), not in egui — egui only
/// arms a slot and renders the result.
struct KbEdit<'a> {
    /// The draft keymap being edited (a clone of the live one; auto-saved on change).
    keymap: &'a mut Keymap,
    /// The slot awaiting a keypress (`Some((action, slot))`), or `None` when idle.
    capturing: &'a mut Option<(Action, usize)>,
    /// Whether a binding changed this frame (so `render` emits a live keymap edit).
    dirty: &'a mut bool,
    /// A transient note shown atop the section, e.g. "Moved Ctrl+C from Copy".
    note: &'a mut Option<String>,
}

/// The keyboard-shortcut editor's command list — shared with the SwiftUI host's
/// Shortcuts pane so the two editors can't drift (moved to `blaze_app_core::keymap`
/// for NS2.6). Every listed command is rebindable, including ones with no default
/// key (their slots read a dimmed "Set"/"Add" placeholder).
const KB_GROUPS: &[(&str, &[Action])] = blaze_app_core::keymap::EDITOR_GROUPS;

/// Is this physical key a bare modifier? (Capture waits for a "real" key to combine
/// with the held modifiers, rather than committing on the modifier press itself.)
fn is_modifier_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::ControlLeft
            | KeyCode::ControlRight
            | KeyCode::ShiftLeft
            | KeyCode::ShiftRight
            | KeyCode::AltLeft
            | KeyCode::AltRight
            | KeyCode::SuperLeft
            | KeyCode::SuperRight
    )
}

/// A second OS window rendering an egui dialog (its own wgpu device/surface).
pub struct DialogWindow {
    /// The viewer waits while this asks something. First here, because the fields go in this order, and it has to go before the window.
    waits: Option<crate::waits::Waits>,
    space: Space,
    window: Arc<Window>,
    kind: DialogKind,
    // wgpu (kept alive together; `_instance` must outlive the surface).
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    // egui
    egui_ctx: egui::Context,
    shaped: crate::shaped_text::ShapedText,
    egui_state: egui_winit::State,
    /// What Narrator, NVDA and Orca read of it (task #416).
    access: crate::access::Access,
    egui_renderer: egui_wgpu::Renderer,
    /// Whether this dialog renders in dark mode (resolved once from the OS theme at
    /// open). Reapplied to the design-system style every frame via `pbui::apply_style`.
    dark_ui: bool,
    /// The About card's logo and the pixel width it was drawn at. `None` until the card is
    /// first shown, so the other dialogs never pay for it. Status icons (lock/warning/trash)
    /// are drawn on demand via `blaze_ui::icon`, not stored here.
    about_logo: Option<(u32, egui::TextureHandle)>,
    draft: SettingsDraft,
    /// The live settings the draft folds onto — seeded at open, then advanced every
    /// time a live edit is applied, so the next fold diffs against the applied state
    /// (an idle frame or a load-time echo is a no-op) and unexposed fields survive.
    settings_base: settings::Settings,
    /// A live settings edit produced during a render frame (the folded draft differed
    /// from [`settings_base`]): the auto-saving idiom. Taken by the shell right after
    /// [`render`] and routed as [`contract::DialogResult::SettingsEdited`], which applies
    /// + persists without closing the window — parity with the macOS shell.
    ///
    /// [`settings_base`]: DialogWindow::settings_base
    /// [`render`]: DialogWindow::render
    pending_settings_edit: Option<settings::Settings>,
    /// The draft keymap edited by the inline keybinding editor (a clone of the live
    /// one, seeded at open). Auto-saved: a change is applied + persisted live.
    keymap_draft: Keymap,
    /// Set when a binding changed this frame; `render` drains it into a live keymap
    /// edit (then clears it) so only a real change persists.
    keymap_dirty: bool,
    /// The slot awaiting a keypress for rebinding (`Some((action, slot))`), else idle.
    capturing: Option<(Action, usize)>,
    /// Live modifier state for key capture, tracked from `ModifiersChanged` so a
    /// captured chord matches what the viewer would build.
    cap_ctrl: bool,
    cap_shift: bool,
    cap_alt: bool,
    cap_logo: bool,
    /// A transient note for the keybinding editor (e.g. a "moved from …" message).
    keymap_note: Option<String>,
    /// Quick Sort ▸ Clear All is armed (task #136) — the second step of its two-step
    /// confirm. Dialog-local and transient: it resets whenever Settings is reopened.
    qs_confirm_clear: bool,
    /// General ▸ Reset is asking whether to go ahead. Dialog-local and transient, like
    /// `qs_confirm_clear`: reopening Settings starts unasked.
    reset_confirm: bool,
    /// Which Settings tab (General / Appearance / Text / Video / AI / Quick Sort / Shortcuts) is showing.
    settings_tab: SettingsTab,
    /// The AI tab's Test-connection state (probe runs off the UI thread).
    conn_test: ConnTest,
    /// Models the last probe listed (vision-capable first) — fills the Model picker.
    describe_models: Vec<String>,
    /// The speech models' list (task #305), as the core sees it now; refreshed by the shell before each frame.
    /// Empty: this build has no engines, and the list and the switch aren't shown.
    pub speech_rows: Vec<blaze_app_core::app_core_impl::model_list::ModelRow>,
    /// The Text tab's fonts and its sample.
    text_tab: crate::text_tab::TextTab,
    /// Clicks on that list this frame, for the shell to hand to the core.
    speech_actions: Vec<SpeechAction>,
    /// The Video tab's live subtitle swatch: its uploaded texture plus what it was drawn for,
    /// so an idle frame re-uploads nothing. `None` until the tab is first shown.
    subtitle_preview: Option<PreviewCache>,
    /// A live keymap edit produced during a render frame (a binding actually changed):
    /// rides the same auto-save channel as [`pending_settings_edit`], applied + persisted
    /// without closing the window.
    ///
    /// [`pending_settings_edit`]: DialogWindow::pending_settings_edit
    pending_keymap_edit: Option<Keymap>,
    /// The prompt for a [`DialogKind::Confirm`]/[`Message`]/[`Password`] dialog.
    ///
    /// [`Message`]: DialogKind::Message
    /// [`Password`]: DialogKind::Password
    confirm_msg: String,
    /// The list in a [`DialogKind::DeleteTrashed`] question, read once from the message when it opens.
    rows: Vec<TrashedRow>,
    /// Set when the user answers a Confirm dialog: `Some(true)` = confirmed,
    /// `Some(false)` = cancelled. Polled + cleared by [`take_confirm_result`].
    ///
    /// [`take_confirm_result`]: DialogWindow::take_confirm_result
    confirm_result: Option<bool>,
    /// The masked password field's text (a [`DialogKind::Password`] dialog).
    password_input: String,
    /// An inline error shown under the password field after a wrong attempt
    /// (e.g. "Incorrect password"); `None` on first prompt.
    password_error: Option<String>,
    /// While a submitted password is being validated (the async 7z re-open): the
    /// field + Unlock are disabled and a "Checking…" spinner shows, so a slow
    /// archive doesn't look frozen and the user can't double-submit.
    checking: bool,
    /// The text the user just submitted (Unlock / Enter on a Password dialog), taken
    /// by [`take_submitted_password`] right after the answering frame. A
    /// [`SecretString`](blaze_app_core::SecretString) so it is zeroized on drop and never leaks
    /// through `Debug` (session-archive-password-cache).
    ///
    /// [`take_submitted_password`]: DialogWindow::take_submitted_password
    submitted_password: Option<blaze_app_core::SecretString>,
    /// The "Ask about image" question field's live contents (a [`DialogKind::AskImage`]
    /// dialog); cleared on close so each Ask starts blank.
    ask_input: String,
    page: PagePrompt,
    /// The question the user just submitted (Ask / ⌘Enter), taken by [`take_ask_result`]
    /// during the answering frame. `None` until then.
    ///
    /// [`take_ask_result`]: DialogWindow::take_ask_result
    submitted_ask: Option<String>,
    /// The Custom… size dialog (task #89): its "Resize by", the number field's text, the
    /// image's size (for the result line), and the size the user just confirmed.
    size_by: blaze_app_core::export_panel::SizeBy,
    size_input: String,
    size_dims: Option<(u32, u32)>,
    submitted_size: Option<blaze_app_core::export_panel::SizeChoice>,
    /// One-shot: request keyboard focus for the password field on the next render
    /// (set on open and after a wrong attempt). Done once per request rather than
    /// every frame — re-grabbing focus each frame suppresses the field's Enter-driven
    /// `lost_focus`, which is how submit is detected.
    focus_password: bool,
    /// When egui next wants to be repainted (animations, a combo popup opening, the
    /// "Checking…" spinner). egui is immediate-mode, so a frame only happens when
    /// something asks for it; without honoring this the dialog would freeze between
    /// OS events (a clicked dropdown wouldn't open until you moved the mouse). A
    /// zero-delay request is re-armed immediately in `render`; a timed one is woken
    /// by the main loop via [`repaint_at`](DialogWindow::repaint_at).
    next_repaint: Option<Instant>,
    /// The shared progress + cancel handle for a [`DialogKind::Loading`] view (the eager
    /// 7z decode runs on a worker thread; this dialog reads its `fraction`/bytes to draw
    /// the bar and calls `request_cancel` from the Cancel button / Esc). `None` otherwise.
    progress: Option<OpenProgress>,
    /// The empty-archive notice's "Don't show archives" opt-out (task #104): `None` = no
    /// checkbox (every dialog but the empty-archive Message), `Some(checked)` = show it with
    /// this state. Enabled via [`enable_archive_optout`](DialogWindow::enable_archive_optout).
    archive_optout: Option<bool>,
    /// The last `archive_optout` value the shell observed, so
    /// [`take_hide_archives_change`](DialogWindow::take_hide_archives_change) reports the box
    /// only when it actually changes (the shell re-scans on each real change).
    archive_optout_polled: bool,
    /// A Microsoft Store page for a missing video codec: the Message dialog then offers
    /// "Open Microsoft Store" beside "Not Now" instead of a lone OK. Windows only sets it.
    store_url: Option<String>,
    /// "Remember my choice" on a [`DialogKind::QuitPrompt`].
    pub remember: bool,
    /// The button chosen in a question with more than two, counted from the default one.
    choice: Option<usize>,
    /// The title the window has, for a dialog whose title changes (the rename dialog's file count).
    title: String,
    /// The name typed in [`DialogKind::NameFile`], why it can't be that one (from the core), whether its part before the
    /// ending is still to be selected, and the one that was submitted.
    name_input: String,
    name_error: Option<String>,
    name_select: bool,
    submitted_name: Option<String>,
    /// What a [`DialogKind::NetworkDrive`] or [`DialogKind::ConnectServer`] shows.
    network: Option<crate::network_sheet::Sheet>,
}

/// The title bar's buttons. A dialog that can't be resized has only Close, as Windows' own
/// questions do: a Maximize that does nothing, or a Minimize that hides a question, has no
/// use. Settings can be resized, so it keeps all three. (Windows hides both boxes when
/// neither is allowed, rather than drawing them greyed.)
fn title_buttons(resizable: bool) -> WindowButtons {
    if resizable {
        WindowButtons::all()
    } else {
        WindowButtons::CLOSE
    }
}

/// A dialog window's size in points, whether it can be resized, and its title.
fn geometry(kind: DialogKind) -> (f64, f64, bool, String) {
    match kind {
        DialogKind::About => (ABOUT_SIZE.0, ABOUT_SIZE.1, false, about_title()),
        DialogKind::Settings => (
            560.0,
            660.0,
            true,
            format!("{} Settings", blaze_app_core::APP_NAME),
        ),
        DialogKind::Confirm | DialogKind::ConfirmTrash => {
            (450.0, 172.0, false, "Confirm Delete".to_string())
        }
        DialogKind::DeleteTrashed => (480.0, 215.0, false, "Confirm Delete".to_string()),
        DialogKind::OpenElsewhere => (500.0, 200.0, false, blaze_app_core::APP_NAME.to_string()),
        DialogKind::Message => (470.0, 185.0, false, blaze_app_core::APP_NAME.to_string()),
        DialogKind::QuitPrompt => (450.0, 200.0, false, blaze_app_core::APP_NAME.to_string()),
        DialogKind::LoseSelection => (450.0, 185.0, false, blaze_app_core::APP_NAME.to_string()),
        DialogKind::CopyPrompt => (510.0, 262.0, false, "Copy Photo".to_string()),
        DialogKind::Password => (500.0, 250.0, false, "Password Required".to_string()),
        DialogKind::AskImage => (500.0, 320.0, false, "Ask About Image".to_string()),
        DialogKind::ExportSize => (400.0, 230.0, false, "Custom Size".to_string()),
        DialogKind::GoToPage => (340.0, 154.0, false, "Go to Page".to_string()),
        DialogKind::Loading => (500.0, 210.0, false, "Opening File".to_string()),
        DialogKind::RenameMany => (780.0, 620.0, true, "Rename".to_string()),
        DialogKind::RenameQuestion | DialogKind::RenameInterrupted => {
            (500.0, 240.0, false, blaze_app_core::APP_NAME.to_string())
        }
        DialogKind::NetworkDrive => (470.0, 185.0, false, blaze_app_core::APP_NAME.to_string()),
        DialogKind::ConnectServer => (480.0, 225.0, false, "Connect to Server".to_string()),
        DialogKind::NameFile => (480.0, 200.0, false, "Rename".to_string()), // A touch taller than Loading for the extra current-folder line under the count.
    }
}

/// For `--settings-shot --tab=dialog-<name>`: a small question at its own window's size, to
/// judge that size without a screen. `PB_SHOT_MSG` changes its text.
pub(crate) fn dialog_shot(tab: &str) -> Option<(f64, f64, DialogKind)> {
    let kind = match tab.strip_prefix("dialog-")? {
        "lose-selection" => DialogKind::LoseSelection,
        "quit" => DialogKind::QuitPrompt,
        "confirm" => DialogKind::Confirm,
        "delete-trashed" => DialogKind::DeleteTrashed,
        "open-elsewhere" => DialogKind::OpenElsewhere,
        "rename-question" => DialogKind::RenameQuestion,
        "rename-interrupted" => DialogKind::RenameInterrupted,
        "network-drive" => DialogKind::NetworkDrive,
        "connect-server" => DialogKind::ConnectServer,
        _ => return None,
    };
    let (w, mut h, ..) = geometry(kind);
    if kind == DialogKind::DeleteTrashed {
        h += list_height(SAMPLE_ROWS) + LIST_GAP;
    }
    Some((w, h, kind))
}

/// One line of the list in a [`DialogKind::DeleteTrashed`] question (task #412): what was thrown away, where it was, when and
/// how large.
pub(crate) struct TrashedRow {
    name: String,
    folder: String,
    when: String,
    size: String,
}

/// The lines after the question's words, each after a record separator (`\u{1e}`), their four parts after unit separators
/// (`\u{1f}`): name, folder, when, size.
fn split_rows(message: &str) -> (String, Vec<TrashedRow>) {
    let mut parts = message.split('\u{1e}');
    let head = parts.next().unwrap_or_default().to_string();
    let rows = parts
        .filter_map(|row| {
            let mut f = row.split('\u{1f}').map(str::to_string);
            Some(TrashedRow {
                name: f.next()?,
                folder: f.next()?,
                when: f.next()?,
                size: f.next()?,
            })
        })
        .collect();
    (head, rows)
}

/// Two lines of text each.
const ROW_H: f32 = 42.0;
const LIST_GAP: f64 = 14.0;
/// How many of the rows are in sight: six and a half, so that half of one says there are more.
const IN_SIGHT: f32 = 6.5;
/// Rows in the headless shot of the question.
const SAMPLE_ROWS: usize = 40;

fn list_height(rows: usize) -> f64 {
    f64::from((rows as f32).min(IN_SIGHT) * ROW_H) + 2.0
}

/// The list itself: only the rows in sight are laid out, as there can be thousands. Its content's height, for a test.
fn trashed_list(ui: &mut egui::Ui, p: &pbui::Palette, rows: &[TrashedRow]) -> f32 {
    use egui::text::{LayoutJob, TextFormat, TextWrapping};
    let height = list_height(rows.len()) as f32;
    let frame = egui::Frame::none()
        .stroke(egui::Stroke::new(1.0_f32, p.card_stroke))
        .rounding(6.0);
    frame
        .show(ui, |ui| {
            // Nothing of a row shows outside the frame: the list's clip is its own edge.
            ui.visuals_mut().clip_rect_margin = 0.0;
            // The rows touch: with egui's spacing between them, three rows were taller than the room for three, and the third
            // was cut off with empty space below the list (Armin, Rowan).
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("trashed_list")
                .max_height(height)
                .auto_shrink([false, true])
                .show_rows(ui, ROW_H, rows.len(), |ui, range| {
                    for at in range {
                        let row = &rows[at];
                        let (cell, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), ROW_H),
                            egui::Sense::hover(),
                        );
                        let painter = ui.painter_at(cell);
                        let line = |text: &str, size: f32, color: egui::Color32, width: f32| {
                            let mut job = LayoutJob::single_section(
                                text.to_string(),
                                TextFormat::simple(egui::FontId::proportional(size), color),
                            );
                            job.wrap = TextWrapping::truncate_at_width(width.max(10.0));
                            ui.fonts(|f| f.layout_job(job))
                        };
                        let (pad, gap) = (10.0, 4.0);
                        let when = line(&row.when, 13.0, p.text_secondary, cell.width() * 0.45);
                        let size = line(&row.size, 12.0, p.text_secondary, cell.width() * 0.45);
                        let right = when.size().x.max(size.size().x);
                        let room = cell.width() - right - 3.0 * pad;
                        let name = line(&row.name, 14.0, p.text, room);
                        let folder = line(&row.folder, 12.0, p.text_secondary, room);
                        let top = cell.top() + 4.0;
                        let second = top + name.size().y + gap / 2.0;
                        painter.galley(egui::pos2(cell.left() + pad, top), name, p.text);
                        painter.galley(
                            egui::pos2(cell.left() + pad, second),
                            folder,
                            p.text_secondary,
                        );
                        let x = |w: f32| cell.right() - pad - w;
                        painter.galley(
                            egui::pos2(x(when.size().x), top + 1.0),
                            when,
                            p.text_secondary,
                        );
                        painter.galley(
                            egui::pos2(x(size.size().x), second),
                            size,
                            p.text_secondary,
                        );
                        if at + 1 < rows.len() {
                            let y = cell.bottom() - 0.5;
                            painter.line_segment(
                                [
                                    egui::pos2(cell.left() + pad, y),
                                    egui::pos2(cell.right() - pad, y),
                                ],
                                egui::Stroke::new(1.0_f32, p.card_stroke.gamma_multiply(0.6)),
                            );
                        }
                    }
                })
                .content_size
                .y
        })
        .inner
}

/// Draws what [`dialog_shot`] chose.
pub(crate) fn dialog_shot_body(ctx: &egui::Context, kind: DialogKind) {
    let sample = |text: &str| std::env::var("PB_SHOT_MSG").unwrap_or_else(|_| text.into());
    match kind {
        DialogKind::LoseSelection => {
            let longest = "125 items are checked, 120 of them in other folders or libraries. \
                           If you quit, the checks are lost.";
            lose_selection_dialog(ctx, &sample(longest));
        }
        DialogKind::QuitPrompt => {
            quit_dialog(
                ctx,
                &sample("To leave full screen instead, press F."),
                &mut false,
            );
        }
        DialogKind::RenameQuestion => {
            let (title, text) = blaze_app_core::rename_words::question(
                "Canoe at dawn.jpg",
                "Another program is using it.",
                3,
                9,
                false,
            );
            rename_question(
                ctx,
                &sample(&format!("{title}\n{text}")),
                ["Skip This File", "Try Again", "Stop Renaming"],
                Some(("Skip others with the same problem", &mut false)),
            );
        }
        DialogKind::DeleteTrashed => {
            let longest = "Permanently delete 1,234 items?\nYou moved these items to the Recycle Bin in Blaze Viewer during \
                           this session. They total 123.4 GB. Other items in the Recycle Bin will be left alone. You \
                           can\u{2019}t undo this action.";
            let names = [
                "Canoe at dawn.jpg",
                "IMG_4021.HEIC",
                "Old exports",
                "Scan 0042 (back side, very faded).tif",
            ];
            let rows: Vec<TrashedRow> = (0..SAMPLE_ROWS)
                .map(|n| TrashedRow {
                    name: names[n % names.len()].to_string(),
                    folder: r"D:\Photos\2024\Summer trip to the lake, week two".to_string(),
                    when: [
                        "7:47 PM",
                        "Yesterday, 6:59 PM",
                        "Monday, 5:59 PM",
                        "Dec 21, 6:59 PM",
                    ][n % 4]
                        .to_string(),
                    size: ["2.4 MB", "14.9 MB", "1.2 GB", "880 KB"][n % 4].to_string(),
                })
                .collect();
            delete_trashed_dialog(ctx, &sample(longest), &rows);
        }
        DialogKind::OpenElsewhere => {
            let sample_words = "Open \u{201c}Quarterly figures (final, really final).xlsx\u{201d} in Microsoft Excel?\n\
                                Blaze Viewer can\u{2019}t show this file.\u{1f}Open in Microsoft Excel\u{1f}Show in File \
                                Explorer\u{1f}Cancel";
            elsewhere_dialog(ctx, &sample(sample_words));
        }
        DialogKind::NetworkDrive | DialogKind::ConnectServer => {
            use crate::network_sheet::{About, Sheet};
            let about = match kind {
                DialogKind::ConnectServer => About::Address,
                _ => About::Drive {
                    root: Some("P:\\".into()),
                    at: sample(r"\\attic\photos"),
                },
            };
            Sheet::new(about).ui(ctx);
        }
        DialogKind::RenameInterrupted => {
            let (title, text) = blaze_app_core::rename_words::interrupted(4, 12);
            rename_question(
                ctx,
                &sample(&format!("{title}\n{text}")),
                ["Put Old Names Back", "Finish Renaming", "Leave as It Is"],
                None,
            );
        }
        _ => {
            confirm_dialog(ctx, &sample("Permanently delete \"photo.jpg\"?"), false);
        }
    }
}

impl DialogWindow {
    /// Create and show the dialog window, centered over `parent` (the main viewer
    /// window) when given. `refresh_hz` caps the Settings "max photos/sec" slider;
    /// `settings` + `keymap` seed the Settings form + keybinding editor (ignored by the
    /// other kinds). Returns `None` if window/GPU setup fails (best-effort — a failed
    /// dialog must never take down the viewer).
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        kind: DialogKind,
        event_loop: &ActiveEventLoop,
        refresh_hz: u32,
        message: &str,
        settings: &settings::Settings,
        keymap: &Keymap,
        parent: Option<&Window>,
    ) -> Option<DialogWindow> {
        // Titles are owned: the ones carrying the product name are built from
        // `blaze_app_core::APP_NAME` rather than baked in (task #101).
        let (w, mut h, resizable, title) = geometry(kind);
        let (head, rows) = split_rows(message);
        if kind == DialogKind::DeleteTrashed && !rows.is_empty() {
            h += list_height(rows.len()) + LIST_GAP;
        }
        // Created HIDDEN: we render the first (themed) frame before revealing, so the
        // OS never flashes the default white window before our dark frame lands.
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(w, h))
            .with_resizable(resizable)
            .with_enabled_buttons(title_buttons(resizable))
            // Use the Blaze Viewer icon, not the generic default (the Win32 call below
            // then upgrades it to the .exe's crisp multi-size .ico on Windows).
            .with_window_icon(crate::load_window_icon())
            .with_visible(false);
        // Center over the parent's outer rect (so it lands on the viewer, not the OS
        // cascade position). Falls back to the default position if it can't be read.
        if let Some(p) = parent {
            if let Ok(ppos) = p.outer_position() {
                let psize = p.outer_size();
                let scale = p.scale_factor();
                let (dw, dh) = (w * scale, h * scale);
                let mut x = ppos.x as f64 + (psize.width as f64 - dw) / 2.0;
                let mut y = ppos.y as f64 + (psize.height as f64 - dh) / 2.0;
                // Keep the dialog fully on-screen: centering over a parent that sits at
                // a screen corner would otherwise push it half off the monitor (#4).
                if let Some(mon) = p.current_monitor() {
                    let mp = mon.position();
                    let ms = mon.size();
                    let (cx, cy) = clamp_to_monitor(
                        (x, y),
                        (dw, dh),
                        (mp.x as f64, mp.y as f64, ms.width as f64, ms.height as f64),
                    );
                    x = cx;
                    y = cy;
                }
                attrs = attrs.with_position(PhysicalPosition::new(x, y));
            }
        }
        // The viewer owns its dialogs, as Windows dialogs normally are: an owned window
        // always stays above its owner, so clicking the photo (even in full screen) can't
        // bury Settings or a question behind it, and closing the dialog hands activation,
        // and with it the keyboard, back to the viewer. It also leaves the dialog off the
        // taskbar and hides it with the viewer when that is minimized.
        #[cfg(windows)]
        if let Some(owner) = parent.and_then(crate::hwnd_of) {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_owner_window(owner);
        }
        let window = Arc::new(event_loop.create_window(attrs).ok()?);
        // For screen readers (task #416), before the window is first shown, as AccessKit wants.
        let access = crate::access::Access::new(&window);
        // Match the viewer: point the title-bar / taskbar icon at the exe's multi-size
        // .ico so the small size is its purpose-rendered bitmap, not a crude downscale.
        #[cfg(windows)]
        crate::apply_native_window_icon(&window);
        // Settings opens the system's choice of a folder.
        #[cfg(windows)]
        if let Some(hwnd) = crate::hwnd_of(&window) {
            crate::system_dialog::watch(hwnd);
        }
        let size = window.inner_size();
        // The dialog theme honors the Appearance preference (#46): System follows the
        // OS-resolved window theme (the pre-#46 behavior); Light/Dark pin it — and the
        // pin is pushed onto the window itself so the OS-drawn title bar matches the
        // egui body instead of keeping the desktop's scheme.
        window.set_theme(match settings.appearance_mode {
            settings::AppearanceMode::Light => Some(Theme::Light),
            settings::AppearanceMode::Dark => Some(Theme::Dark),
            settings::AppearanceMode::System => None,
        });
        let dark_ui = match settings.appearance_mode {
            settings::AppearanceMode::Light => false,
            settings::AppearanceMode::Dark => true,
            settings::AppearanceMode::System => window.theme() != Some(Theme::Light),
        };

        // Match the viewer's GPU setup (blaze-render): restrict to `Backends::PRIMARY`
        // (DX12 on Windows / Metal / Vulkan) so we never select the GL *secondary*
        // backend. On a VM the low-power adapter is often a GL compatibility device
        // (e.g. Parallels' "Apple M2 Max (Compat)") whose `request_device` then fails
        // `LimitsExceeded` (it reports `max_compute_workgroups_per_dimension = 0`),
        // which killed the dialog entirely — no window, and the transient GL context
        // corrupted the main DX12 swapchain into a stretched frame. PRIMARY keeps the
        // dialog on the same backend as the viewer (including a `BLAZE_GPU` choice).
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: blaze_render::gpu::backends(),
            ..Default::default()
        });
        let surface = instance.create_surface(window.clone()).ok()?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))?;
        // Request exactly the adapter's own limits — egui needs nothing beyond the
        // defaults, so this can never exceed what the device supports (unlike
        // `DeviceDescriptor::default()`, which demands the full default limit set).
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                required_limits: adapter.limits(),
                ..Default::default()
            },
            None,
        ))
        .ok()?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let egui_ctx = egui::Context::default();
        // Lock egui to the OS-resolved theme (explicit, not `System`) so our custom
        // palette in `pbui::apply_style` isn't re-clobbered by egui's own per-frame
        // light/dark resolution; then install the native UI font + design-system style.
        egui_ctx.set_theme(if dark_ui {
            egui::ThemePreference::Dark
        } else {
            egui::ThemePreference::Light
        });
        pbui::install_fonts(&egui_ctx);
        pbui::apply_style(&egui_ctx, dark_ui);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        let egui_renderer = egui_wgpu::Renderer::new(&device, format, None, 1, false);

        // Seed the fold baseline from the *normalized* round-trip, not the raw settings:
        // `to_settings` trims/clamps, so a non-normalized stored value would otherwise make
        // the first frame's fold differ and spuriously auto-save on mere open. Normalizing
        // the baseline makes "open Settings, change nothing, close" a guaranteed zero-write.
        let draft = SettingsDraft::from_settings(settings, refresh_hz);
        let settings_base = draft.to_settings(settings);

        let mut dlg = DialogWindow {
            waits: None,
            space: Space::default(),
            window,
            kind,
            _instance: instance,
            surface,
            device,
            queue,
            config,
            egui_ctx,
            shaped: Default::default(),
            egui_state,
            access,
            egui_renderer,
            dark_ui,
            about_logo: None,
            draft,
            settings_base,
            pending_settings_edit: None,
            keymap_draft: keymap.clone(),
            keymap_dirty: false,
            capturing: None,
            cap_ctrl: false,
            cap_shift: false,
            cap_alt: false,
            cap_logo: false,
            keymap_note: None,
            settings_tab: SettingsTab::default(),
            qs_confirm_clear: false,
            reset_confirm: false,
            conn_test: ConnTest::default(),
            describe_models: Vec::new(),
            speech_rows: Vec::new(),
            text_tab: Default::default(),
            speech_actions: Vec::new(),
            subtitle_preview: None,
            pending_keymap_edit: None,
            confirm_msg: head,
            rows,
            confirm_result: None,
            password_input: String::new(),
            ask_input: String::new(),
            page: PagePrompt::default(),
            submitted_ask: None,
            size_by: blaze_app_core::export_panel::SizeBy::LongEdge,
            size_input: String::new(),
            size_dims: None,
            submitted_size: None,
            password_error: None,
            checking: false,
            submitted_password: None,
            // Focus the text field on open for the two text-entry dialogs.
            focus_password: matches!(
                kind,
                DialogKind::Password
                    | DialogKind::AskImage
                    | DialogKind::GoToPage
                    | DialogKind::ExportSize
                    | DialogKind::NameFile
            ),
            next_repaint: None,
            progress: None,
            archive_optout: None,
            remember: false,
            choice: None,
            title: String::new(),
            name_input: if kind == DialogKind::NameFile {
                message.to_string()
            } else {
                String::new()
            },
            name_error: None,
            name_select: kind == DialogKind::NameFile,
            network: None,
            submitted_name: None,
            archive_optout_polled: false,
            store_url: None,
        };
        // Prime two hidden frames: the first lets egui apply its base theme, the second
        // paints with our design-system style layered on top — so the window is already
        // correct when revealed (no default-theme flash). No rasterizer: these frames are
        // never seen, and the app's lives behind a `&mut self` we don't have here — the
        // first real frame lends it.
        dlg.render(None, None);
        dlg.render(None, None);
        dlg.window.set_visible(true);
        // Grab keyboard focus so Esc / Enter act on the dialog (not the viewer, which
        // would otherwise treat Esc as quit).
        crate::foreground::bring_forward(&dlg.window, false);
        dlg.window.request_redraw();
        Some(dlg)
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// Its own window, for a question of the system's that belongs to it.
    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<isize> {
        crate::hwnd_of(&self.window)
    }

    pub fn kind(&self) -> DialogKind {
        self.kind
    }

    /// Take the answer to a [`DialogKind::Confirm`] dialog, if the user has answered
    /// this frame: `Some(true)` = confirmed, `Some(false)` = cancelled. `None` until
    /// a button is clicked. The caller closes the dialog and acts on the result.
    pub fn take_confirm_result(&mut self) -> Option<bool> {
        self.confirm_result.take()
    }

    /// Grow the "Don't show archives" opt-out checkbox on this (Message) dialog, unchecked
    /// (task #104). The empty-archive notice calls this so pressing `P` on an archive with
    /// no images offers a one-click way to stop listing archives.
    pub fn enable_archive_optout(&mut self) {
        self.archive_optout = Some(false);
    }

    /// Offer a button on this (Message) dialog that opens `url` in the Microsoft Store,
    /// for a video whose codec Windows lacks.
    pub fn enable_store_link(&mut self, url: &str) {
        self.store_url = Some(url.to_string());
    }

    /// Report the opt-out checkbox's value **when it changed** since the last poll (`Some(v)`),
    /// else `None`. `v == true` means "hide archives". Polled each render frame by the shell,
    /// which applies + persists the preference and re-scans — so the effect lands live, the
    /// moment the box is toggled, regardless of how the dialog is later closed.
    pub fn take_hide_archives_change(&mut self) -> Option<bool> {
        let cur = self.archive_optout?;
        (cur != self.archive_optout_polled).then(|| {
            self.archive_optout_polled = cur;
            cur
        })
    }

    /// Take the password the user just submitted on a [`DialogKind::Password`]
    /// dialog (Unlock / Enter), set during the answering frame. `None` until then.
    /// The caller pairs this with a `take_confirm_result()` of `Some(true)`.
    pub fn take_submitted_password(&mut self) -> Option<blaze_app_core::SecretString> {
        self.submitted_password.take()
    }

    pub fn seed_network(&mut self, sheet: crate::network_sheet::Sheet) {
        self.network = Some(sheet);
    }

    /// The sheet for folders on other computers, to change what it says.
    pub fn network(&mut self) -> Option<&mut crate::network_sheet::Sheet> {
        self.network.as_mut()
    }

    pub fn seed_page(&mut self, deck: u64, count: usize) {
        self.page = PagePrompt {
            deck,
            count,
            input: String::new(),
        };
    }
    pub fn page_result(&self) -> Option<(u64, usize)> {
        Some((self.page.deck, self.page.number()?))
    }

    /// Take the question the user just submitted on a [`DialogKind::AskImage`] dialog
    /// (Ask / ⌘Enter), set during the answering frame. `None` until then. The caller pairs
    /// this with a `take_confirm_result()` of `Some(true)`.
    pub fn take_ask_result(&mut self) -> Option<String> {
        self.submitted_ask.take()
    }

    /// Seed the Custom… size dialog with the core's starting values (the current size, and
    /// the image's size for the result line).
    pub fn seed_export_size(&mut self, d: blaze_app_core::export_panel::SizeDialog) {
        self.size_by = d.by;
        self.size_input = d.value.to_string();
        self.size_dims = d.dims;
        self.request_redraw();
    }

    /// Take the size the user just confirmed on a [`DialogKind::ExportSize`] dialog, set
    /// during the answering frame. `None` until then (or when the entry was out of range).
    pub fn take_export_size(&mut self) -> Option<blaze_app_core::export_panel::SizeChoice> {
        self.submitted_size.take()
    }

    /// Take a live Settings edit produced this render frame (auto-save): the settings
    /// (when the form changed) and/or the keymap (when a binding changed). `None` when
    /// the frame changed nothing. Polled by the shell after every [`render`] and routed
    /// as [`contract::DialogResult::SettingsEdited`] — apply + persist, window stays open.
    ///
    /// [`render`]: DialogWindow::render
    #[allow(clippy::type_complexity)]
    /// Take this frame's clicks on the speech models' list (task #305), for the shell to hand to the core.
    pub fn take_speech_actions(&mut self) -> Vec<SpeechAction> {
        std::mem::take(&mut self.speech_actions)
    }

    /// How texts look may have been changed in the viewer behind this window, such as with Ctrl and the wheel.
    pub fn follow_text(&mut self, now: &settings::Settings) {
        if self.pending_settings_edit.is_none() {
            crate::text_tab::follow(&mut self.draft.text, &mut self.settings_base, now);
        }
    }

    pub fn take_settings_edit(
        &mut self,
    ) -> Option<(Option<Box<settings::Settings>>, Option<Keymap>)> {
        let s = self.pending_settings_edit.take();
        let k = self.pending_keymap_edit.take();
        (s.is_some() || k.is_some()).then(|| (s.map(Box::new), k))
    }

    /// Whether the keybinding editor is waiting for a keypress to bind. While true the
    /// event router feeds key events to [`handle_capture_event`] instead of egui.
    ///
    /// [`handle_capture_event`]: DialogWindow::handle_capture_event
    pub fn capturing_active(&self) -> bool {
        self.capturing.is_some()
    }

    /// Keep the capture modifier state fresh from `ModifiersChanged` (always — even
    /// when not capturing — so an armed slot sees the true modifier state). A no-op
    /// for every other event.
    pub fn note_modifiers(&mut self, event: &WindowEvent) {
        if let WindowEvent::ModifiersChanged(mods) = event {
            self.cap_ctrl = mods.state().control_key();
            self.cap_shift = mods.state().shift_key();
            self.cap_alt = mods.state().alt_key();
            self.cap_logo = mods.state().super_key();
        }
    }

    /// Consume a key event while the keybinding editor is capturing: a non-modifier
    /// key binds the armed slot (stealing the chord from any prior owner), Esc cancels,
    /// a bare modifier or a key release is swallowed (wait for the real key). Returns
    /// whether the event was consumed (so the router skips egui / the Esc-closes path);
    /// non-key events return `false` and fall through to normal handling.
    pub fn handle_capture_event(&mut self, event: &WindowEvent) -> bool {
        let Some((action, slot)) = self.capturing else {
            return false;
        };
        match event {
            WindowEvent::ModifiersChanged(_) => true, // tracked in `note_modifiers`
            WindowEvent::KeyboardInput {
                event:
                    ke @ KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                let code = *code;
                if code == KeyCode::Escape {
                    self.capturing = None; // cancel, leave the binding unchanged
                    return true;
                }
                if is_modifier_key(code) {
                    return true; // wait for a real key to combine with held modifiers
                }
                // Map the winit key into the shell-neutral `BlazeKey` the keymap stores.
                // A physically-unnameable key (e.g. F13) can't form a persistable
                // binding, so stay armed and wait for one the keymap can express.
                let Some(position) = crate::blaze_key_winit::from_winit(code) else {
                    return true;
                };
                // What it records is what works: with Ctrl, the key the letter on it names (task #343).
                let printed = crate::blaze_key_winit::printed(ke);
                let key = blaze_app_core::shortcut_key(position, printed, self.cap_ctrl);
                let chord = KeyChord::new(
                    key,
                    self.cap_ctrl,
                    self.cap_shift,
                    self.cap_alt,
                    self.cap_logo,
                );
                let stolen = self.keymap_draft.set_slot(action, slot, chord);
                self.keymap_dirty = true;
                self.capturing = None;
                self.keymap_note =
                    stolen.map(|a| format!("Moved {chord} from \u{201c}{}\u{201d}", a.label()));
                true
            }
            // Swallow key releases while armed so they don't leak to egui.
            WindowEvent::KeyboardInput { .. } => true,
            _ => false,
        }
    }

    /// Show an inline error under the password field (a wrong attempt), clear the
    /// field, and leave the dialog open + interactive for another try.
    pub fn set_password_error(&mut self, msg: impl Into<String>) {
        // Scrub the rejected attempt rather than just dropping the bytes.
        scrub(&mut self.password_input);
        self.password_error = Some(msg.into());
        self.checking = false;
        self.focus_password = true; // re-focus the cleared field for the next try
    }

    /// Toggle the "Checking…" state while a submitted password is validated (the
    /// field + Unlock are disabled so the slow 7z re-open can't be double-submitted).
    pub fn set_checking(&mut self, on: bool) {
        self.checking = on;
    }

    /// Attach (or clear) the [`OpenProgress`] handle a [`DialogKind::Loading`] view reads
    /// to draw its bar and cancel from. A cheap `Arc` clone shared with the load worker.
    pub fn set_progress(&mut self, progress: Option<OpenProgress>) {
        self.progress = progress;
    }

    /// Turn an open dialog into the loading view **in place** — same OS window and wgpu
    /// surface, no swap/flicker. Used when a verified password promotes the `Password`
    /// dialog to the decode-progress view: it switches the kind, retitles the window,
    /// scrubs the now-finished password field, and attaches the progress handle.
    pub fn become_loading(&mut self, message: &str, progress: OpenProgress) {
        self.kind = DialogKind::Loading;
        self.confirm_msg = message.to_string();
        self.progress = Some(progress);
        self.checking = false;
        scrub(&mut self.password_input);
        self.window.set_title("Opening File");
        self.request_redraw();
    }

    /// The viewer waits for the answer, if this is a question.
    pub fn hold(&mut self, viewer: &Window) {
        self.waits = (self.kind.asks()).then(|| crate::waits::Waits::new(viewer));
    }

    pub fn focus(&self) {
        crate::foreground::bring_forward(&self.window, false);
    }

    /// Show the Quick Sort tab (Configure Slots…), whichever tab was showing.
    pub fn show_quick_sort_tab(&mut self) {
        self.settings_tab = SettingsTab::QuickSort;
        self.request_redraw();
    }

    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Feed a winit event to egui; returns whether egui wants a repaint.
    pub fn on_event(&mut self, event: &WindowEvent) -> bool {
        self.access.on_event(&self.window, event);
        if held_answer(event, typing(self.egui_state.egui_ctx())) {
            return false;
        }
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    physical_key: PhysicalKey::Code(code),
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
        {
            if self.space.waits(self.kind, *code) {
                return false;
            }
        }
        self.egui_state.on_window_event(&self.window, event).repaint
    }

    pub fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Run egui for one frame and present it.
    ///
    /// `raster` is the **app's** subtitle rasterizer, lent for the Settings preview — never
    /// one of this window's own. See [`PreviewCtx`]. `None` while the font worker is still
    /// building it (or for any dialog that isn't Settings).
    /// The name typed in [`DialogKind::NameFile`] when Rename was clicked, once.
    pub fn take_submitted_name(&mut self) -> Option<String> {
        self.submitted_name.take()
    }

    /// Why that name can't be it: the dialog stays, with this under the field.
    pub fn set_name_error(&mut self, why: String) {
        self.name_error = Some(why);
        self.focus_password = true;
        self.request_redraw();
    }

    /// The button chosen in a question with three, once: 0 is the default one.
    pub fn take_choice(&mut self) -> Option<usize> {
        self.choice.take()
    }

    /// `rename`: the rename dialog, which the shell keeps between openings and lends to each frame of one.
    pub fn render(
        &mut self,
        raster: Option<&mut blaze_hud::subtitle::SubtitleRasterizer>,
        rename: Option<&mut crate::rename_dialog::RenameDialog>,
    ) {
        let mut rename = rename;
        // Reassert the design-system style each frame (cheap; off the photo hot path)
        // so it survives egui's own theme bookkeeping.
        pbui::apply_style(&self.egui_ctx, self.dark_ui);
        let mut raw_input = self.egui_state.take_egui_input(&self.window);
        // A question's own window is the one that answers.
        self.access
            .before_frame(&self.egui_ctx, &mut raw_input, false, None);
        let ctx = self.egui_ctx.clone();
        let kind = self.kind;
        let dark_ui = self.dark_ui;
        let about_logo = &mut self.about_logo;
        let msg = self.confirm_msg.clone();
        let rows = &self.rows;
        let pw_error = self.password_error.clone();
        let checking = self.checking;
        let take_focus = self.focus_password;
        let progress = self.progress.clone();
        let draft = &mut self.draft;
        let password_input = &mut self.password_input;
        let ask_input = &mut self.ask_input;
        let page = &mut self.page;
        let size_by = &mut self.size_by;
        let size_input = &mut self.size_input;
        let size_dims = self.size_dims;
        let mut kb = KbEdit {
            keymap: &mut self.keymap_draft,
            capturing: &mut self.capturing,
            dirty: &mut self.keymap_dirty,
            note: &mut self.keymap_note,
        };
        let settings_tab = &mut self.settings_tab;
        let qs_confirm_clear = &mut self.qs_confirm_clear;
        let reset_confirm = &mut self.reset_confirm;
        let conn_test = &mut self.conn_test;
        let describe_models = &mut self.describe_models;
        let speech_rows = &self.speech_rows;
        let text_tab = &mut self.text_tab;
        let speech_actions = &mut self.speech_actions;
        let mut preview = PreviewCtx {
            raster,
            cache: &mut self.subtitle_preview,
        };
        let archive_optout = &mut self.archive_optout;
        let store_url = self.store_url.as_deref();
        let remember = &mut self.remember;
        let mut confirm_click: Option<bool> = None;
        let mut choice: Option<usize> = None;
        let name_input = &mut self.name_input;
        let name_error = &mut self.name_error;
        let name_select = &mut self.name_select;
        let network = &mut self.network;
        let mut full_output = ctx.run(raw_input, |ctx| match kind {
            DialogKind::About => {
                refresh_about_logo(ctx, dark_ui, about_logo);
                let logo = about_logo.as_ref().map(|(_, texture)| texture);
                egui::CentralPanel::default().show(ctx, |ui| about_ui(ui, logo));
            }
            DialogKind::Settings => {
                // Pinned action bar at the bottom, then the scrolling settings page.
                // The lone Done button answers the dialog → the main loop closes it
                // (edits already auto-saved live; see the post-frame fold below).
                confirm_click = settings_button_bar(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::default().fill(ctx.style().visuals.panel_fill))
                    .show(ctx, |ui| {
                        settings_ui(
                            ui,
                            draft,
                            &mut kb,
                            settings_tab,
                            conn_test,
                            describe_models,
                            Speech {
                                rows: speech_rows,
                                actions: &mut *speech_actions,
                            },
                            text_tab,
                            &mut preview,
                            qs_confirm_clear,
                            reset_confirm,
                        )
                    });
            }
            DialogKind::Confirm => {
                confirm_click = confirm_dialog(ctx, &msg, false);
            }
            DialogKind::ConfirmTrash => {
                confirm_click = confirm_dialog(ctx, &msg, true);
            }
            DialogKind::DeleteTrashed => {
                confirm_click = delete_trashed_dialog(ctx, &msg, rows);
            }
            DialogKind::OpenElsewhere => {
                choice = elsewhere_dialog(ctx, &msg);
            }
            DialogKind::Message => {
                confirm_click = message_dialog(ctx, &msg, archive_optout, store_url);
            }
            DialogKind::QuitPrompt => {
                confirm_click = quit_dialog(ctx, &msg, remember);
            }
            DialogKind::LoseSelection => {
                confirm_click = lose_selection_dialog(ctx, &msg);
            }
            DialogKind::CopyPrompt => {
                confirm_click = copy_dialog(ctx, remember);
            }
            DialogKind::Password => {
                confirm_click = password_dialog(
                    ctx,
                    &msg,
                    password_input,
                    pw_error.as_deref(),
                    checking,
                    take_focus,
                );
            }
            DialogKind::AskImage => {
                confirm_click = ask_dialog(ctx, ask_input, take_focus);
            }
            DialogKind::GoToPage => {
                confirm_click = page.show(ctx, take_focus);
            }
            DialogKind::ExportSize => {
                confirm_click = export_size_dialog(ctx, size_by, size_input, size_dims, take_focus);
            }
            DialogKind::Loading => {
                confirm_click = loading_dialog(ctx, &msg, progress.as_ref());
            }
            DialogKind::RenameMany => {
                let p = pbui::Palette::new(dark_ui);
                match rename.as_deref_mut() {
                    Some(rename) => rename.ui(ctx, &p),
                    None => {
                        egui::CentralPanel::default().show(ctx, |_| {});
                    }
                }
            }
            DialogKind::RenameQuestion => {
                choice = rename_question(
                    ctx,
                    &msg,
                    ["Skip This File", "Try Again", "Stop Renaming"],
                    Some(("Skip others with the same problem", &mut *remember)),
                );
            }
            DialogKind::RenameInterrupted => {
                choice = rename_question(
                    ctx,
                    &msg,
                    ["Put Old Names Back", "Finish Renaming", "Leave as It Is"],
                    None,
                );
            }
            DialogKind::NameFile => {
                confirm_click = name_dialog(ctx, name_input, name_error, name_select, take_focus);
            }
            DialogKind::NetworkDrive | DialogKind::ConnectServer => {
                confirm_click = network.as_mut().and_then(|sheet| sheet.ui(ctx));
            }
        });
        if choice.is_some() {
            self.choice = choice;
        }
        // The rename dialog's title says how many files it renames.
        if let Some(title) = rename.as_deref().and_then(|r| r.title()) {
            if title != self.title {
                self.window.set_title(&title);
                self.title = title;
            }
        }
        // How soon egui wants the next frame: 0 = "again now" (a popup opening, the
        // Checking… spinner, an in-progress animation), a finite delay = a timed
        // refresh (a blinking text cursor), MAX = idle. Honored below so the dialog
        // keeps animating without an OS event nudging it.
        let repaint_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        // The focus request (if any) was issued this frame; don't repeat it.
        self.focus_password = false;
        // Settings auto-save: the form edits `draft`/`keymap_draft` live (no Save button).
        // After the frame ran, fold the draft onto the live baseline; a real diff is a live
        // edit the shell routes as `SettingsEdited` (apply + persist, window stays open).
        // An idle frame or the open-time load echo folds equal → no-op, so disk is untouched.
        if kind == DialogKind::Settings {
            let folded = self.draft.to_settings(&self.settings_base);
            if folded != self.settings_base {
                self.settings_base = folded.clone();
                self.pending_settings_edit = Some(folded);
            }
            if self.keymap_dirty {
                self.keymap_dirty = false;
                self.pending_keymap_edit = Some(self.keymap_draft.clone());
            }
        }
        if confirm_click.is_some() {
            self.confirm_result = confirm_click;
            // On Unlock/Enter, snapshot the entered text (as a zeroizing SecretString) for the
            // app to validate.
            if confirm_click == Some(true) && kind == DialogKind::Password {
                self.submitted_password = Some(blaze_app_core::SecretString::new(
                    self.password_input.clone(),
                ));
            }
            // On Ask, snapshot the typed question for the core to run through describe.
            if confirm_click == Some(true) && kind == DialogKind::AskImage {
                self.submitted_ask = Some(self.ask_input.clone());
            }
            // On Rename, the name as typed, for the core to try.
            if confirm_click == Some(true) && kind == DialogKind::NameFile {
                self.submitted_name = Some(self.name_input.clone());
            }
            // On OK, the typed size (out-of-range entries never enable OK).
            if confirm_click == Some(true) && kind == DialogKind::ExportSize {
                self.submitted_size = parse_size(self.size_by, &self.size_input);
            }
            // Settings' "Done" (and Esc/close) just closes — every edit was already applied
            // + persisted live above, so there is nothing to commit on the way out.
        }

        self.shaped.apply(&self.egui_ctx, &mut full_output);
        self.access
            .after_frame(&mut full_output.platform_output, None);
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);
        let paint_jobs = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };
        for (id, delta) in &full_output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("egui"),
            });
        let cmd_bufs = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &paint_jobs,
            &desc,
        );

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(_) => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut rpass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui-dialog"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // egui's CentralPanel fills the window, so this is just a
                            // backstop clear.
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                })
                .forget_lifetime();
            self.egui_renderer.render(&mut rpass, &paint_jobs, &desc);
        }
        self.queue.submit(
            cmd_bufs
                .into_iter()
                .chain(std::iter::once(encoder.finish())),
        );
        frame.present();
        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }

        // Honor egui's repaint request so the dialog animates without an OS event:
        // a zero delay re-arms a redraw immediately (popups, the spinner); a finite
        // delay is parked on `next_repaint` for the main loop to wake on; MAX = idle.
        if repaint_delay.is_zero() {
            self.next_repaint = None;
            self.window.request_redraw();
        } else if repaint_delay < Duration::MAX {
            self.next_repaint = Some(Instant::now() + repaint_delay);
        } else {
            self.next_repaint = None;
        }
    }

    /// When the open dialog next wants to be repainted for a *timed* egui refresh
    /// (e.g. a blinking cursor), so the main loop can schedule a wake. `None` when
    /// idle or when an immediate redraw was already re-armed in [`render`](Self::render).
    pub fn repaint_at(&self) -> Option<Instant> {
        self.next_repaint
    }
}

impl Drop for DialogWindow {
    fn drop(&mut self) {
        // Scrub any entered password from RAM on close (privacy guarantee), covering
        // every teardown path — Cancel, Esc, the window close button, or replacement
        // by another dialog. `password_input` is a plain `String` (scrubbed by hand);
        // `submitted_password` is a `SecretString` that zeroizes when dropped here.
        scrub(&mut self.password_input);
        self.submitted_password = None;
    }
}

/// The About card's logo, in points: the stacked logo at its own 8481 x 3499 proportions.
const ABOUT_LOGO_SIZE: egui::Vec2 = egui::vec2(240.0, 99.0);

/// Draw the stacked logo (mark above wordmark, as on the installer splash) `width` pixels wide.
/// The files are copies of `public/brand/` in the site repo. The lettering comes in a light and
/// a dark version, so the card needs the one that suits its background.
///
/// Drawn with hard edges, `OVERSAMPLE` times larger, and averaged down. Some of the mark's shapes
/// only touch, and softening each shape's edges on its own leaves a hairline of background along
/// the joins.
fn about_logo_image(dark_ui: bool, width: u32) -> Option<egui::ColorImage> {
    const OVERSAMPLE: usize = 6;
    let svg = if dark_ui {
        include_str!("../icons/blaze-viewer-stacked-on-dark.svg")
    } else {
        include_str!("../icons/blaze-viewer-stacked-on-light.svg")
    };
    let svg = svg.replacen("<svg ", "<svg shape-rendering=\"crispEdges\" ", 1);
    let height = (width as f32 * ABOUT_LOGO_SIZE.y / ABOUT_LOGO_SIZE.x).round() as u32;
    let fit = FitBox {
        max_width: width * OVERSAMPLE as u32,
        max_height: height * OVERSAMPLE as u32,
    };
    let large = decode_named_bytes("logo.svg", svg.as_bytes(), Some(fit), false).ok()?;
    let (large_w, large_h) = (large.width as usize, large.height as usize);
    let size = [width as usize, height as usize];
    let mut image = egui::ColorImage::new(size, egui::Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let (left, top) = (i % size[0] * OVERSAMPLE, i / size[0] * OVERSAMPLE);
        let mut sum = [0u32; 4];
        for y in top..top + OVERSAMPLE {
            for x in left..left + OVERSAMPLE {
                // Rounding can leave the large picture a pixel short of the full multiple.
                let at = (y.min(large_h - 1) * large_w + x.min(large_w - 1)) * 4;
                let [r, g, b, a] = [0, 1, 2, 3].map(|c| u32::from(large.pixels[at + c]));
                // Weight colour by coverage, so clear pixels don't darken the edges.
                sum[0] += r * a;
                sum[1] += g * a;
                sum[2] += b * a;
                sum[3] += a;
            }
        }
        if sum[3] > 0 {
            let [r, g, b] = [0, 1, 2].map(|c| (sum[c] / sum[3]) as u8);
            let a = (sum[3] / (OVERSAMPLE * OVERSAMPLE) as u32) as u8;
            *pixel = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        }
    }
    Some(image)
}

/// Keep the About card's logo drawn at the window's own pixel scale, so it stays sharp when the
/// window moves to a display with another scale.
fn refresh_about_logo(
    ctx: &egui::Context,
    dark_ui: bool,
    logo: &mut Option<(u32, egui::TextureHandle)>,
) {
    let width = (ABOUT_LOGO_SIZE.x * ctx.pixels_per_point())
        .round()
        .max(1.0) as u32;
    if logo.as_ref().is_some_and(|(drawn, _)| *drawn == width) {
        return;
    }
    *logo = about_logo_image(dark_ui, width).map(|image| {
        let texture = ctx.load_texture("about-logo", image, egui::TextureOptions::LINEAR);
        (width, texture)
    });
}

/// A friendly name for the CPU architecture this binary was built for, using each
/// platform's conventional label (`ARM64`/`x64`) rather than Rust's target-triple spelling
/// (`aarch64`/`x86_64`). `std::env::consts::ARCH` is a compile-time constant for the *build*
/// target, so this reflects the actual binary — not the host it happens to run on.
fn arch_label() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "ARM64",
        "x86_64" => "x64",
        "x86" => "x86",
        other => other,
    }
}

/// The About window's title. Built at runtime from [`blaze_app_core::APP_NAME`] rather than
/// `const`, so the product name lives in exactly one place (task #101).
fn about_title() -> String {
    format!("About {}", blaze_app_core::APP_NAME)
}

/// The About window's fixed inner size. It does not scroll and cannot be resized, so this
/// has to be big enough for the whole card — and the card's height is **font-metric
/// dependent**, which is why the value is per-platform rather than one number: Linux's
/// bundled fonts have taller line metrics than Windows' Segoe UI and used to clip the
/// bottom rows off a height that looked fine on Windows.
///
/// `about_card_fits_its_window` pins this per platform, so the clipping is caught by
/// `cargo test` on the platform that would suffer it instead of by eye, one OS at a time.
/// Widened from the historical 254px when the bundled-library notices landed: at 254 the card
/// wanted 578px of height, and every pixel past ~380 of width buys nothing (measured — the
/// notice lines stop wrapping there, and 380/420/460 all settle at the same height). So 380
/// is the knee of that curve, not a taste call.
#[cfg(target_os = "windows")]
const ABOUT_SIZE: (f64, f64) = (380.0, 540.0);
/// Linux's bundled fonts run taller than Segoe UI (this is why the height was ever
/// per-platform), so it gets headroom. The exact value is an estimate from the old
/// 383/321 ratio — `about_card_fits_its_window` is the check, and the Linux CI gate runs it.
#[cfg(all(unix, not(target_os = "macos")))]
const ABOUT_SIZE: (f64, f64) = (380.0, 620.0);
/// Unused in practice: macOS ships the SwiftUI shell, whose About is its own. Present so the
/// winit shell still builds there.
#[cfg(target_os = "macos")]
const ABOUT_SIZE: (f64, f64) = (380.0, 540.0);

/// The bundled native libraries **this build actually links**, as
/// `(name, "© holder (License)")`.
///
/// Not courtesy attribution — a licence condition (task #77). LGPL-3.0 §4(c) binds a work
/// that "displays copyright notices during execution" to carry the Library's copyright
/// notice among them, plus a reference to the licence copies; the About card prints a
/// copyright line, so it is that work. LGPL-2.1 §6 asks the same prominent notice for
/// FFmpeg. dav1d is BSD-2-Clause and only needs attribution, but it rides along here for
/// one list rather than two rules.
///
/// Derived from the cargo features on purpose: a hand-kept list drifts, and both directions
/// are a licence problem — naming a library this build never linked is a false statement,
/// omitting one it did link is the violation. The notices are copied from the pinned
/// upstream sources (see `licenses/`), so they match the versions actually shipped.
fn bundled_libraries() -> Vec<(&'static str, &'static str)> {
    vec![
        #[cfg(feature = "libheif")]
        ("libheif", "\u{a9} 2017-2025 Dirk Farin (GNU LGPL v3)"),
        #[cfg(feature = "libheif")]
        (
            "libde265",
            "\u{a9} 2013-2014 struktur AG, Dirk Farin (GNU LGPL v3)",
        ),
        // Linux's libheif opens AVIF with it, so the AppImage carries it too.
        #[cfg(any(feature = "dav1d", all(target_os = "linux", feature = "libheif")))]
        (
            "dav1d",
            "\u{a9} 2018-2025 VideoLAN and dav1d authors (BSD-2-Clause)",
        ),
        // Live Photo also links FFmpeg on its own.
        #[cfg(any(feature = "ffprobe", feature = "ffvideo", feature = "livephoto"))]
        ("FFmpeg", "\u{a9} the FFmpeg developers (GNU LGPL v2.1)"),
        // In every build, as it's what develops RAW photos.
        (
            "rawloader, imagepipe, multicache",
            "\u{a9} Pedro C\u{f4}rte-Real (GNU LGPL v2.1 and v3)",
        ),
    ]
}

/// Where the licence texts sit, relative to what the user sees as "the app". The reference
/// LGPL-3.0 §4(c) requires is a *pointer to the copies*, so this has to name a real path —
/// and the release scripts put them exactly here (`release-windows.ps1`,
/// `build-swift-host.sh`, `release-linux.sh`).
///
/// ⚠ The macOS arm is effectively dead code: the Mac ships the SwiftUI host in `mac/` and
/// never links `blaze-app`. Its live counterpart is `aboutPanelOptions()` in
/// `mac/Sources/BlazeViewerMac/CoreModel.swift`, guarded at bundle time by
/// `scripts/build-swift-host.sh`. Changing the notice here does NOT change what Mac users
/// see — update both.
const LICENSE_DIR_HINT: &str = if cfg!(target_os = "macos") {
    "Full license texts are inside the app bundle, in Contents/Resources/licenses."
} else if cfg!(target_os = "linux") {
    "Full license texts are included with the app, in usr/share/licenses."
} else {
    "Full license texts are in the licenses folder next to the app."
};

/// The About card: the stacked logo (which carries the name), version, tagline, copyright, link.
fn about_ui(ui: &mut egui::Ui, logo: Option<&egui::TextureHandle>) {
    ui.vertical_centered(|ui| {
        ui.add_space(20.0);
        if let Some(tex) = logo {
            ui.image(egui::load::SizedTexture::new(tex.id(), ABOUT_LOGO_SIZE));
        } else {
            // The logo says the name, so the card must still say it if the logo can't be drawn.
            ui.heading(blaze_app_core::APP_NAME);
        }
        ui.add_space(14.0);
        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
        // The build's git commit (set by build.rs) plus the CPU architecture this binary was
        // built for, so a local build can be traced to its exact commit *and* you can confirm at
        // a glance which arch it is — notably the native Windows ARM64 build vs x64. The commit is
        // absent for a build with no git available (source tarball); the arch always shows.
        ui.add_space(1.0);
        let arch = arch_label();
        let build_line = match option_env!("PB_BUILD_ID") {
            Some(build) => format!("Build {build} \u{00b7} {arch}"),
            None => arch.to_string(),
        };
        ui.label(egui::RichText::new(build_line).size(11.0).weak());
        ui.add_space(10.0);
        ui.label(blaze_app_core::TAGLINE);
        ui.add_space(8.0);
        ui.label("\u{00a9} 2026 FullSpec Systems Inc.");
        ui.add_space(12.0);
        ui.hyperlink_to("blazeviewer.app", "https://blazeviewer.app");

        // The bundled-library notices, directly under our own copyright line — which is what
        // LGPL-3.0 §4(c) asks for ("include the copyright notice for the Library among these
        // notices"). Small and weak so the card still reads as an About rather than a legal
        // page, but present and legible rather than buried.
        let libs = bundled_libraries();
        if !libs.is_empty() {
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Bundled libraries").size(11.5).weak());
            ui.add_space(3.0);
            for (name, notice) in libs {
                ui.label(
                    egui::RichText::new(format!("{name}, {notice}"))
                        .size(10.5)
                        .weak(),
                );
            }
            ui.add_space(5.0);
            ui.label(egui::RichText::new(LICENSE_DIR_HINT).size(10.5).weak());
        }
    });
}

// ── Dialog layout tokens ────────────────────────────────────────────────────
// Only the dialog *scaffold* (the second-window mechanism) lives here; the buttons,
// fields, and icons are **blaze_ui components** (`pbui::{primary,secondary,danger}_button`,
// `pbui::text_field`, `pbui::icon::{lead_row,inline}`) so they match the rest of the app
// and there's nothing to re-maintain. Anatomy of a dialog: a `dialog_frame`-inset
// content panel on top, then a `button_bar` pinned to the bottom holding the blaze_ui
// buttons right-aligned. Roles:
//   * DIALOG_PAD  — uniform content inset; also the gap to every edge + the divider.
//   * MSG_SIZE    — body/message text size.
// Button gaps use `pbui::SPACE_3`; text-field padding `pbui::FIELD_MARGIN`; status
// icons (lock/warning/trash) come tinted + placed from `pbui::icon`.
const DIALOG_PAD: f32 = 22.0;
pub(crate) const MSG_SIZE: f32 = 15.0;
/// Uniform inset of a dialog's bottom action bar — applied equally to the top (the
/// divider), right, and bottom, **and** used as the gap between buttons. This is the one
/// place dialog-button spacing is defined, so buttons always land balanced and no caller
/// hand-spaces them. Sourced from `pbui::GAP` so the button gap, button-bar inset, and
/// the gaps between cards are all the one standard value.
const BTN_BAR_PAD: f32 = pbui::GAP;

/// A panel frame filled to match the window background, inset by `DIALOG_PAD` on
/// all sides. Used for both the content panel and the bottom button bar so their
/// padding lines up.
pub(crate) fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::default()
        .fill(ctx.style().visuals.panel_fill)
        .inner_margin(egui::Margin::same(DIALOG_PAD))
}

/// The shared bottom action bar — the single place dialog buttons get their spacing, so
/// they always land balanced. Buttons are laid out right-to-left (added rightmost-first,
/// so they read `[Primary] [Cancel]` left-to-right) with a uniform [`BTN_BAR_PAD`] inset
/// on the top (the divider), right, and bottom, **and** the same value as the gap between
/// buttons (set via `item_spacing.x`). Callers just add buttons — no manual spacing.
pub(crate) fn button_bar(ctx: &egui::Context, id: &'static str, add: impl FnOnce(&mut egui::Ui)) {
    egui::TopBottomPanel::bottom(id)
        .frame(
            egui::Frame::default()
                .fill(ctx.style().visuals.panel_fill)
                .inner_margin(egui::Margin::same(BTN_BAR_PAD)),
        )
        .show(ctx, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = BTN_BAR_PAD;
                add(ui);
            });
        });
}

/// A themed confirm dialog modelled on Directory Opus's "Confirm File Delete": the
/// prompt + a ⚠ "cannot be undone" line, and a bottom-right button bar with a
/// prominent red Delete (default-focused) and Cancel. Returns `Some(true)` on
/// Delete, `Some(false)` on Cancel, else `None`. (Esc / the window close button also
/// cancel it, from the event router.) The shared `DIALOG_PAD` margin balances the
/// spacing around the text and around the buttons (equal to the divider + edges).
/// A held key never answers a question (Armin: Return held in the File menu reached "Move 3 Files to the Recycle Bin?",
/// and its repeats said yes before anybody had read it). egui takes a repeat as a press, and so is the first press a
/// window sees, even when the key went down elsewhere. So the keys that can answer never reach egui while they repeat: a
/// dialog answers only to a key that went down in it, and one held since before it opened counts once it has been let go.
pub(crate) fn held_answer(event: &WindowEvent, typing: bool) -> bool {
    match event {
        WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    physical_key: PhysicalKey::Code(code),
                    state: ElementState::Pressed,
                    repeat,
                    ..
                },
            ..
        } => held_key(*code, *repeat, typing),
        _ => false,
    }
}

/// Whether a text field has the keyboard, so that Space, letters and digits are typing. Not a focused button: egui's
/// `wants_keyboard_input` says yes for any focus, and the questions focus their Delete button, so a held Space went through
/// and answered them (Armin). A field keeps a text field's state under its id; a button has none.
pub(crate) fn typing(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// Space is the key for the next photo. Somebody who has pressed Shift+Delete without noticing goes on with it, and the question had said yes before they saw it (Armin,
/// 2026-12-31). So before a delete it answers only for those who go through the buttons by key. Return is the default button's, as everywhere.
#[derive(Default)]
struct Space {
    through_the_buttons: bool,
}

impl Space {
    fn waits(&mut self, kind: DialogKind, code: KeyCode) -> bool {
        use KeyCode as K;
        let goes = [
            K::Tab,
            K::ArrowLeft,
            K::ArrowRight,
            K::ArrowUp,
            K::ArrowDown,
        ];
        self.through_the_buttons |= goes.contains(&code);
        let deletes = matches!(kind, DialogKind::Confirm | DialogKind::ConfirmTrash);
        deletes && code == K::Space && !self.through_the_buttons
    }
}

/// Return presses the focused or default button, Space a focused one, and a letter or a digit may answer too. Space,
/// letters and digits still repeat while somebody is typing in a field. Esc only ever cancels, so it may repeat.
fn held_key(code: KeyCode, repeat: bool, typing: bool) -> bool {
    use KeyCode as K;
    if !repeat {
        return false;
    }
    let types = matches!(
        code,
        K::Space
            | K::KeyA
            | K::KeyB
            | K::KeyC
            | K::KeyD
            | K::KeyE
            | K::KeyF
            | K::KeyG
            | K::KeyH
            | K::KeyI
            | K::KeyJ
            | K::KeyK
            | K::KeyL
            | K::KeyM
            | K::KeyN
            | K::KeyO
            | K::KeyP
            | K::KeyQ
            | K::KeyR
            | K::KeyS
            | K::KeyT
            | K::KeyU
            | K::KeyV
            | K::KeyW
            | K::KeyX
            | K::KeyY
            | K::KeyZ
            | K::Digit0
            | K::Digit1
            | K::Digit2
            | K::Digit3
            | K::Digit4
            | K::Digit5
            | K::Digit6
            | K::Digit7
            | K::Digit8
            | K::Digit9
    );
    matches!(code, K::Enter | K::NumpadEnter) || types && !typing
}

fn confirm_dialog(ctx: &egui::Context, message: &str, undoable: bool) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    // Right-to-left: Cancel added first (rightmost), Delete to its left — so the
    // visual order reads [Delete] [Cancel], matching Directory Opus.
    button_bar(ctx, "confirm_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            result = Some(false);
        }
        let resp = match undoable {
            // The button says what the question asks: "Move to Recycle Bin", or "Move to Trash" on Linux.
            true => {
                pbui::primary_button(ui, &p, &format!("Move to {}", blaze_app_core::batch::TRASH))
            }
            false => pbui::danger_button(ui, &p, "Delete"),
        };
        if resp.clicked() {
            result = Some(true);
        }
        // Default focus on Delete (matches Directory Opus): Enter confirms.
        if ui.memory(|m| m.focused().is_none()) {
            resp.request_focus();
        }
    });
    // A Trash lead icon (danger tone) + the prompt and an "undo" warning. The prompt
    // wraps so a long file name can't run off the right edge.
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            pbui::icon::lead_row(
                ui,
                &p,
                pbui::icon::Icon::Trash,
                pbui::icon::Tone::Danger,
                |ui| {
                    // The question, and for the Recycle Bin what Undo brings back after a newline: "it" or "them".
                    let (question, below) = match message.split_once('\n') {
                        Some((question, below)) => (question, below),
                        None if undoable => (message, "Undo brings them back."),
                        None => (message, "This operation cannot be undone."),
                    };
                    ui.add(egui::Label::new(egui::RichText::new(question).size(16.0)).wrap());
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(below).color(p.text_secondary));
                },
            );
        });
    result
}

/// What was thrown away in this session, deleted for good (task #412). `message`: the question, a newline, and the rest.
/// Cancel has the focus, Return cancels too, and Delete Permanently goes only with a click of the mouse: nothing on the
/// keyboard deletes.
fn delete_trashed_dialog(ctx: &egui::Context, message: &str, rows: &[TrashedRow]) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let (title, text) = message.split_once('\n').unwrap_or((message, ""));
    // Right-to-left, like the other questions: [Delete Permanently] [Cancel].
    button_bar(ctx, "delete_trashed_bar", |ui| {
        let cancel = pbui::secondary_button(ui, "Cancel");
        if cancel.clicked() {
            result = Some(false);
        }
        if ui.memory(|m| m.focused().is_none()) {
            cancel.request_focus();
        }
        let delete = pbui::danger_button(ui, &p, "Delete Permanently");
        if delete.clicked_by(egui::PointerButton::Primary) {
            result = Some(true);
        }
    });
    if result.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        result = Some(false);
    }
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            pbui::icon::lead_row(
                ui,
                &p,
                pbui::icon::Icon::Trash,
                pbui::icon::Tone::Danger,
                |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(title).size(16.0)).wrap());
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).color(p.text_secondary)).wrap(),
                    );
                },
            );
            if !rows.is_empty() {
                ui.add_space(LIST_GAP as f32 - 4.0);
                let _ = trashed_list(ui, &p, rows);
            }
        });
    result
}

/// Whether a file Blaze can't show opens in its usual program (task #411): `message` as [`DialogKind::OpenElsewhere`] says.
/// The first button is the default one, at the right, and has the focus.
fn elsewhere_dialog(ctx: &egui::Context, message: &str) -> Option<usize> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let mut parts = message.split('\u{1f}');
    let words = parts.next().unwrap_or_default();
    let buttons: Vec<&str> = parts.collect();
    let (title, text) = words.split_once('\n').unwrap_or((words, ""));
    // Without an Open button it's a program or a script, or there's nothing to open it with.
    let opens = buttons.len() > 2;
    button_bar(ctx, "elsewhere_bar", |ui| {
        let Some((first, rest)) = buttons.split_first() else {
            return;
        };
        let first = pbui::primary_button(ui, &p, first);
        if first.clicked() {
            result = Some(0);
        }
        for (n, label) in rest.iter().enumerate() {
            if pbui::secondary_button(ui, label).clicked() {
                result = Some(n + 1);
            }
        }
        if ui.memory(|m| m.focused().is_none()) {
            first.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            let (icon, tone) = match opens {
                true => (pbui::icon::Icon::Help, pbui::icon::Tone::Accent),
                false => (pbui::icon::Icon::Warning, pbui::icon::Tone::Warning),
            };
            pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(title).size(16.0)).wrap());
                if !text.is_empty() {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).color(p.text_secondary)).wrap(),
                    );
                }
            });
        });
    result
}

/// Esc in full screen (task #244): `Some(true)` to quit, the default, or `Some(false)` to leave
/// full screen. Esc closes the question, in the event router.
fn quit_dialog(ctx: &egui::Context, message: &str, remember: &mut bool) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    // Right-to-left, like the other questions: [Quit] [Leave Full Screen].
    button_bar(ctx, "quit_bar", |ui| {
        if pbui::secondary_button(ui, "Leave Full Screen").clicked() {
            result = Some(false);
        }
        let quit = pbui::primary_button(ui, &p, "Quit");
        if quit.clicked() {
            result = Some(true);
        }
        if ui.memory(|m| m.focused().is_none()) {
            quit.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            let (icon, tone) = (pbui::icon::Icon::Help, pbui::icon::Tone::Accent);
            pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                let title = format!("Quit {}?", blaze_app_core::APP_NAME);
                ui.label(egui::RichText::new(title).size(16.0));
                ui.add_space(6.0);
                ui.add(egui::Label::new(message).wrap());
                ui.add_space(pbui::GAP);
                ui.checkbox(remember, "Remember my choice");
            });
        });
    result
}

/// Rename for the file on screen (task #369): the name, its part before the ending selected at first, as in Browse's row; a
/// line under it says what's wrong with what's typed, from the core's rules while typing and from the core after Rename.
fn name_dialog(
    ctx: &egui::Context,
    input: &mut String,
    error: &mut Option<String>,
    select: &mut bool,
    take_focus: bool,
) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let trouble = blaze_app_core::name_trouble(input);
    let can = trouble.is_none();
    button_bar(ctx, "name_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            result = Some(false);
        }
        let rename = ui
            .add_enabled_ui(can, |ui| pbui::primary_button(ui, &p, "Rename"))
            .inner;
        if rename.clicked() {
            result = Some(true);
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            ui.label(egui::RichText::new("Name").size(MSG_SIZE));
            ui.add_space(8.0);
            let id = egui::Id::new("name_file_field");
            if std::mem::take(select) {
                // The name without its ending is selected, so that typing replaces just that.
                let stem = match input.rfind('.') {
                    Some(dot) if dot > 0 => input[..dot].chars().count(),
                    _ => input.chars().count(),
                };
                let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(stem),
                    )));
                state.store(ctx, id);
            }
            let before = input.clone();
            let resp = ui.add(
                pbui::text_field(ui, input, "")
                    .id(id)
                    .desired_width(f32::INFINITY),
            );
            if take_focus {
                resp.request_focus();
            }
            if *input != before {
                *error = None;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && can {
                result = Some(true);
            }
            // One row, always laid out, so that a message doesn't move anything.
            ui.add_space(8.0);
            let why = error.as_deref().or(trouble);
            ui.colored_label(
                match why {
                    Some(_) => egui::Color32::from_rgb(220, 90, 90),
                    None => egui::Color32::TRANSPARENT,
                },
                why.unwrap_or(" "),
            );
        });
    result
}

/// A question about renaming many files (task #369): its first line is the question, the rest what there is to say about it,
/// with three buttons, the first one the default, and perhaps a box. Returns the button clicked, counted from the first.
fn rename_question(
    ctx: &egui::Context,
    message: &str,
    buttons: [&str; 3],
    check: Option<(&str, &mut bool)>,
) -> Option<usize> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let (title, text) = message.split_once('\n').unwrap_or((message, ""));
    // Right-to-left, like the other questions: the default one at the right.
    button_bar(ctx, "rename_question_bar", |ui| {
        let first = pbui::primary_button(ui, &p, buttons[0]);
        if first.clicked() {
            result = Some(0);
        }
        for (n, label) in buttons.iter().enumerate().skip(1) {
            if pbui::secondary_button(ui, label).clicked() {
                result = Some(n);
            }
        }
        if ui.memory(|m| m.focused().is_none()) {
            first.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            let (icon, tone) = (pbui::icon::Icon::Warning, pbui::icon::Tone::Warning);
            pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                ui.label(egui::RichText::new(title).size(16.0));
                if !text.is_empty() {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(text).wrap());
                }
                if let Some((label, on)) = check {
                    ui.add_space(pbui::GAP);
                    ui.checkbox(on, label);
                }
            });
        });
    result
}

/// Quitting would lose what's selected (task #275): `Some(true)` to quit, or `Some(false)`, the
/// default, to go on browsing. So is Esc.
fn lose_selection_dialog(ctx: &egui::Context, message: &str) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    // Right-to-left: [Quit] [Keep Browsing].
    button_bar(ctx, "lose_selection_bar", |ui| {
        let keep = pbui::primary_button(ui, &p, "Keep Browsing");
        if keep.clicked() {
            result = Some(false);
        }
        if pbui::secondary_button(ui, "Quit").clicked() {
            result = Some(true);
        }
        if ui.memory(|m| m.focused().is_none()) {
            keep.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            let (icon, tone) = (pbui::icon::Icon::Help, pbui::icon::Tone::Accent);
            pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                let title = format!("Quit {}?", blaze_app_core::APP_NAME);
                ui.label(egui::RichText::new(title).size(16.0));
                ui.add_space(6.0);
                ui.add(egui::Label::new(message).wrap());
            });
        });
    result
}

/// After copying a photo (task #107): `Some(true)` to include the original file, or
/// `Some(false)`, the default, for only the picture. Esc leaves the copy as it is.
fn copy_dialog(ctx: &egui::Context, remember: &mut bool) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    // Right-to-left: [Image Only] [Complete Original File].
    button_bar(ctx, "copy_bar", |ui| {
        if pbui::secondary_button(ui, "Complete Original File").clicked() {
            result = Some(true);
        }
        let image = pbui::primary_button(ui, &p, "Image Only");
        if image.clicked() {
            result = Some(false);
        }
        if ui.memory(|m| m.focused().is_none()) {
            image.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            let (icon, tone) = (pbui::icon::Icon::Help, pbui::icon::Tone::Accent);
            pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                let [title, text] = blaze_app_core::frame_capture::COPY_PROMPT;
                ui.label(egui::RichText::new(title).size(16.0));
                ui.add_space(6.0);
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(pbui::GAP);
                ui.checkbox(remember, "Remember my choice");
            });
        });
    result
}

/// A one-button informational / error notice (e.g. an archive-open failure): a lead
/// warning icon + the body text, and a bottom-right OK button (default-focused).
/// Returns `Some(true)` when OK is clicked; Esc / the close button dismiss it via the
/// event router. Shares `DIALOG_PAD` with the confirm dialog for matching margins.
fn message_dialog(
    ctx: &egui::Context,
    message: &str,
    archive_optout: &mut Option<bool>,
    store_url: Option<&str>,
) -> Option<bool> {
    let mut ok = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    button_bar(ctx, "message_bar", |ui| {
        // Right-to-left: with a Store page, [Open Microsoft Store] [Not Now].
        if store_url.is_some() && pbui::secondary_button(ui, "Not Now").clicked() {
            ok = Some(false);
        }
        let label = if store_url.is_some() {
            "Open Microsoft Store"
        } else {
            "OK"
        };
        let resp = pbui::primary_button(ui, &p, label);
        if resp.clicked() {
            #[cfg(windows)]
            if let Some(url) = store_url {
                crate::reveal::open_uri(url);
            }
            ok = Some(true);
        }
        if ui.memory(|m| m.focused().is_none()) {
            resp.request_focus();
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            // A warning lead icon + the message (wraps under itself, the icon staying
            // aligned to the first line — handled by `lead_row`).
            pbui::icon::lead_row(
                ui,
                &p,
                pbui::icon::Icon::Warning,
                pbui::icon::Tone::Warning,
                |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(message).size(MSG_SIZE)).wrap());
                    // The empty-archive notice (task #104) grows a "Don't show archives"
                    // opt-out here, under the message and aligned with it. Toggling it applies
                    // live (the shell polls `take_hide_archives_change` and re-scans), so OK
                    // just closes — the checkbox has already done its work.
                    if let Some(checked) = archive_optout.as_mut() {
                        ui.add_space(pbui::GAP);
                        ui.checkbox(checked, "Don't show archives");
                    }
                },
            );
        });
    ok
}

/// The archive password-entry dialog: a lead lock icon + prompt, a masked
/// single-line field (auto-focused), an optional red error line after a wrong
/// attempt, and an [Unlock] [Cancel] bottom bar. Enter submits, Esc cancels (via
/// the event router). Returns `Some(true)` on Unlock/Enter, `Some(false)` on Cancel.
/// The typed text stays in `input`; the caller reads it via `take_submitted_password`.
/// While `checking`, the field + Unlock are disabled and a spinner shows.
fn password_dialog(
    ctx: &egui::Context,
    prompt: &str,
    input: &mut String,
    error: Option<&str>,
    checking: bool,
    take_focus: bool,
) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    button_bar(ctx, "password_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            result = Some(false);
        }
        // Disabled while the entered password is being validated (the slow 7z re-open).
        let unlock = ui
            .add_enabled_ui(!checking, |ui| pbui::primary_button(ui, &p, "Unlock"))
            .inner;
        if unlock.clicked() {
            result = Some(true);
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            // Lock lead icon in a gutter; the prompt + field + status form the content
            // column to its right (the gutter + vertical centering handled by `lead_row`).
            pbui::icon::lead_row(
                ui,
                &p,
                pbui::icon::Icon::Lock,
                pbui::icon::Tone::Neutral,
                |ui| {
                    // Two-line prompt: "Enter the password for" / the quoted file name.
                    ui.label(egui::RichText::new(prompt).size(MSG_SIZE));
                    ui.add_space(16.0); // breathing room between the prompt and field
                    let field = pbui::text_field(ui, input, "Password")
                        .password(true)
                        .desired_width(f32::INFINITY);
                    let resp = ui.add_enabled(!checking, field);
                    // Focus the field once when requested (dialog opened / after a
                    // wrong attempt) — not every frame, which would re-grab focus on
                    // the same frame Enter releases it and swallow the `lost_focus`
                    // submit signal below.
                    if take_focus && !checking {
                        resp.request_focus();
                    }
                    // egui's singleline surrenders focus on Enter = the submit signal.
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        result = Some(true);
                    }
                    // ONE reserved status row — checking, or an error, or nothing. Two
                    // things depend on it being exactly one row, always laid out:
                    //
                    // * **Always laid out**, so a wrong password does not shove everything
                    //   below it down mid-retry (owner nitpick, 2026-07-20). Same
                    //   reserve-the-row trick the scan pill uses for its sub-folder line.
                    // * **Never two rows.** `set_password_error` clears `checking`, but
                    //   `set_checking(true)` does NOT clear `password_error` — so the ordinary
                    //   retry path (wrong password → error shown → retype → submit) had BOTH
                    //   an error row and a "Checking…" row live at once. In a fixed 500x250
                    //   window with a bottom button bar there is no room for both, and the
                    //   spinner rendered underneath the buttons (owner-reported on Windows
                    //   2026-07-20; the same untraced "bottom-left spinner" the macOS session
                    //   had noticed and not explained).
                    //
                    // The height is pinned to one text line so the row cannot resize as it
                    // changes state — a spinner is not exactly a line of text tall.
                    ui.add_space(12.0);
                    let row_h = ui.text_style_height(&egui::TextStyle::Body);
                    ui.allocate_ui(egui::vec2(ui.available_width(), row_h), |ui| {
                        ui.horizontal(|ui| {
                            if checking {
                                // Checking wins: it is the live state, and the error it may
                                // be retrying is now stale.
                                ui.spinner();
                                ui.add_space(6.0);
                                ui.label("Checking\u{2026}");
                            } else {
                                ui.colored_label(
                                    match error {
                                        Some(_) => egui::Color32::from_rgb(220, 90, 90),
                                        // Transparent, not skipped: it still holds its row.
                                        None => egui::Color32::TRANSPARENT,
                                    },
                                    // Non-empty placeholder so the row has real text height.
                                    error.unwrap_or(" "),
                                );
                            }
                        });
                    });
                },
            );
        });
    result
}

/// The "Ask about image" dialog (task #44): a **multi-line** question field + an Ask/Cancel
/// bar. Plain Enter inserts a newline (it's a real textarea); ⌘/Ctrl+Enter or the Ask button
/// submits. The core runs the question through the describe backend for the current photo.
fn ask_dialog(ctx: &egui::Context, input: &mut String, take_focus: bool) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    button_bar(ctx, "ask_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            result = Some(false);
        }
        let ask = ui
            .add_enabled_ui(!input.trim().is_empty(), |ui| {
                pbui::primary_button(ui, &p, "Ask")
            })
            .inner;
        if ask.clicked() {
            result = Some(true);
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            ui.label(egui::RichText::new("Ask a question about this image:").size(MSG_SIZE));
            ui.add_space(12.0);
            let resp = ui.add(
                egui::TextEdit::multiline(input)
                    .hint_text("e.g. What products are visible? What year does this look like?")
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if take_focus {
                resp.request_focus();
            }
            // ⌘/Ctrl+Enter submits; plain Enter adds a newline (multi-line field).
            let submit_chord = ui.input(|i| {
                i.key_pressed(egui::Key::Enter) && (i.modifiers.command || i.modifiers.ctrl)
            });
            if resp.has_focus() && submit_chord && !input.trim().is_empty() {
                result = Some(true);
            }
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Ctrl+Enter to ask")
                    .size(12.0)
                    .color(p.text_secondary),
            );
        });
    result
}

/// The Custom… size field's value as a size, or `None` when it isn't a whole number in range.
fn parse_size(
    by: blaze_app_core::export_panel::SizeBy,
    input: &str,
) -> Option<blaze_app_core::export_panel::SizeChoice> {
    let v = input.trim().parse::<u32>().ok()?;
    blaze_app_core::export_panel::SizeChoice::custom(by, v)
}

/// Export mode's **Custom…** size (task #89, rung 2): "Resize by" (long edge / width /
/// height / percentage), a number field, and the result for this image as you type. Enter
/// or OK confirms; Esc / Cancel close. The egui twin of `ExportSizeSheetView` on macOS.
fn export_size_dialog(
    ctx: &egui::Context,
    by: &mut blaze_app_core::export_panel::SizeBy,
    input: &mut String,
    dims: Option<(u32, u32)>,
    take_focus: bool,
) -> Option<bool> {
    use blaze_app_core::export_panel::{SizeBy, SizeDialog};
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let valid = parse_size(*by, input).is_some();
    button_bar(ctx, "export_size_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            result = Some(false);
        }
        let ok = ui
            .add_enabled_ui(valid, |ui| pbui::primary_button(ui, &p, "OK"))
            .inner;
        if ok.clicked() {
            result = Some(true);
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Resize by").size(MSG_SIZE));
                ui.add_space(8.0);
                egui::ComboBox::from_id_salt("export_size_by")
                    .selected_text(by.label())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        for b in SizeBy::ALL {
                            ui.selectable_value(by, b, b.label());
                        }
                    });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let resp = ui.add(
                    pbui::text_field(
                        ui,
                        input,
                        if *by == SizeBy::Percent { "50" } else { "2048" },
                    )
                    .desired_width(110.0),
                );
                if take_focus {
                    resp.request_focus();
                }
                // egui's singleline surrenders focus on Enter = the submit signal.
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && valid {
                    result = Some(true);
                }
                ui.label(egui::RichText::new(by.unit()).color(p.text_secondary));
            });
            ui.add_space(10.0);
            let readout = match input.trim().parse::<u32>() {
                Ok(v) => SizeDialog::readout(*by, v, dims),
                Err(_) if *by == SizeBy::Percent => "Enter a percentage from 1 to 100.".into(),
                Err(_) => "Enter a size in pixels.".into(),
            };
            ui.label(
                egui::RichText::new(readout)
                    .size(13.0)
                    .color(p.text_secondary),
            );
        });
    result
}

/// The archive-loading view: a message (the file being opened), a determinate progress
/// bar with a `NN%  X / Y` caption, and a single bottom-right **Cancel** button. Cancel
/// requests cancellation of the in-flight eager 7z decode and answers `Some(false)` so
/// the main loop tidies up; Esc does the same via the event router. The dialog repaints
/// itself each frame (`progress_row`) so the bar tracks the worker without an OS nudge.
fn loading_dialog(
    ctx: &egui::Context,
    message: &str,
    progress: Option<&OpenProgress>,
) -> Option<bool> {
    let mut result = None;
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    button_bar(ctx, "loading_bar", |ui| {
        if pbui::secondary_button(ui, "Cancel").clicked() {
            if let Some(pr) = progress {
                pr.request_cancel();
            }
            result = Some(false);
        }
    });
    egui::CentralPanel::default()
        .frame(dialog_frame(ctx))
        .show(ctx, |ui| {
            ui.label(egui::RichText::new(message).size(MSG_SIZE));
            ui.add_space(18.0);
            match progress {
                Some(pr) => progress_row(ui, &p, pr),
                // No handle yet (the first priming frames before the worker is attached):
                // a plain spinner stand-in.
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.add_space(6.0);
                        ui.label("Preparing\u{2026}");
                    });
                }
            }
        });
    result
}

/// The progress bar plus its `NN%  done / total` caption, requesting a repaint each
/// frame so the bar advances as the worker thread bumps the shared counter (egui is
/// immediate-mode — without this the bar would only move on an OS event).
fn progress_row(ui: &mut egui::Ui, p: &pbui::Palette, progress: &OpenProgress) {
    ui.ctx().request_repaint();
    let frac = progress.fraction();
    pbui::progress_bar(ui, p, frac);
    ui.add_space(8.0);
    let (done, total) = (progress.done(), progress.total());
    let caption = if total > 0 {
        format!(
            "{}%   {} / {}",
            (frac * 100.0).round() as u32,
            crate::archive::human_gb(done),
            crate::archive::human_gb(total)
        )
    } else {
        "Preparing\u{2026}".to_string()
    };
    ui.label(
        egui::RichText::new(caption)
            .size(12.5)
            .color(p.text_secondary),
    );
}

/// Open the OS "default apps" settings so the user can make Blaze Viewer the default
/// photo viewer. Windows doesn't let an app set itself as default programmatically
/// (the user must confirm in Settings), so we deep-link — to Blaze Viewer's own page
/// where the registration allows (see `default_app`). Best-effort, and a no-op on
/// other platforms for now.
fn open_default_apps() {
    crate::default_app::open_default_apps();
}

/// Best-effort scrub of a secret String's bytes in place (overwrite with NUL, which
/// stays valid UTF-8), then clear it — so an entered password isn't left lying in
/// the field's buffer. Matches the RAM-only / no-trace stance for secrets.
fn scrub(s: &mut String) {
    // SAFETY: writing NUL bytes keeps the buffer valid UTF-8.
    unsafe {
        for b in s.as_bytes_mut() {
            *b = 0;
        }
    }
    s.clear();
}

/// The pinned bottom action bar for the Settings dialog: a single right-aligned
/// accent **Done** button. Returns `Some(true)` when clicked, else `None`. The form
/// auto-saves — every edit is applied + persisted live via [`DialogWindow::take_settings_edit`]
/// as it happens — so Done (and Esc / close) only close the window; there is nothing to
/// commit or revert.
fn settings_button_bar(ctx: &egui::Context) -> Option<bool> {
    let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
    let mut result = None;
    // Auto-saving form (like macOS): every edit already applied + persisted live, so the
    // bar is a single **Done** that just closes. No Save (nothing to commit) and no Cancel
    // (nothing to revert). Same shared bar as every other dialog — uniform inset + gap.
    button_bar(ctx, "settings_bar", |ui| {
        if pbui::primary_button(ui, &p, "Done").clicked() {
            result = Some(true);
        }
    });
    result
}

/// The Settings form, laid out as Windows-11-style **grouped setting cards** — related
/// settings share one card under a semibold heading (far less scrolling than a card per
/// setting). Built on the `pbui` design system. The controls edit `d`, a draft built
/// from the live settings on open; each change is folded back + applied live (auto-save)
/// via [`SettingsDraft::to_settings`] — no Save button.
#[allow(clippy::too_many_arguments)]
fn settings_ui(
    ui: &mut egui::Ui,
    d: &mut SettingsDraft,
    kb: &mut KbEdit,
    tab: &mut SettingsTab,
    conn_test: &mut ConnTest,
    models: &mut Vec<String>,
    speech: Speech,
    text: &mut crate::text_tab::TextTab,
    preview: &mut PreviewCtx,
    qs_confirm_clear: &mut bool,
    reset_confirm: &mut bool,
) {
    let p = pbui::Palette::new(ui.visuals().dark_mode);

    // Key capture belongs to the Shortcuts tab only; leaving it cancels any armed slot.
    if *tab != SettingsTab::Shortcuts {
        *kb.capturing = None;
    }

    // Pinned tab strip, then the scrolling content for the active tab. Edits on any
    // tab auto-save live; the bottom bar is just Done.
    settings_tab_bar(ui, tab);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::none()
                .inner_margin(egui::Margin {
                    left: pbui::PAGE_MARGIN,
                    right: pbui::PAGE_MARGIN,
                    top: pbui::SPACE_4,
                    bottom: pbui::SPACE_6,
                })
                .show(ui, |ui| {
                    // Explicit vertical spacing only (the gap between cards is uniform).
                    ui.spacing_mut().item_spacing.y = 0.0;
                    match *tab {
                        SettingsTab::General => general_tab(ui, &p, d, reset_confirm),
                        SettingsTab::Display => display_tab(ui, &p, d),
                        SettingsTab::Text => crate::text_tab::ui(ui, &p, &mut d.text, text),
                        SettingsTab::Video => video_tab(ui, &p, d, preview, speech),
                        SettingsTab::Ai => ai_tab(ui, &p, d, conn_test, models),
                        SettingsTab::QuickSort => {
                            quick_sort_tab(ui, &p, d, kb.keymap, qs_confirm_clear)
                        }
                        SettingsTab::Shortcuts => keybindings_ui(ui, &p, kb),
                    }
                });
        });
}

/// Dev-only (`--settings-shot`): render one Settings tab (the pinned tab strip + its card
/// stack) into `ui` for a headless PNG preview — screen capture is unreliable on this host
/// (TCC + borderless Metal), so this is the Settings equivalent of `--egui-shot`. Mirrors
/// [`settings_body`] with a default draft and no window chrome. Keep
/// `--tab=subtitles` working for existing screenshot scripts. `--tab=about` draws the About card.
pub(crate) fn settings_shot_body(ui: &mut egui::Ui, dark: bool, tab_name: &str) {
    if tab_name == "about" {
        let mut logo = None;
        refresh_about_logo(ui.ctx(), dark, &mut logo);
        about_ui(ui, logo.as_ref().map(|(_, texture)| texture));
        return;
    }
    let p = pbui::Palette::new(dark);
    let mut draft = SettingsDraft::from_settings(&settings::Settings::default(), 120);
    let mut tab = match tab_name {
        "appearance" => SettingsTab::Display,
        "text" => SettingsTab::Text,
        "shortcuts" => SettingsTab::Shortcuts,
        "video" | "subtitles" | "transcription" => SettingsTab::Video,
        "quicksort" => SettingsTab::QuickSort,
        _ => SettingsTab::General,
    };
    settings_tab_bar(ui, &mut tab);
    egui::Frame::none()
        .inner_margin(egui::Margin {
            left: pbui::PAGE_MARGIN,
            right: pbui::PAGE_MARGIN,
            top: pbui::SPACE_4,
            bottom: pbui::SPACE_6,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            match tab {
                SettingsTab::Display => display_tab(ui, &p, &mut draft),
                SettingsTab::Text => {
                    crate::text_tab::ui(ui, &p, &mut draft.text, &mut Default::default());
                }
                SettingsTab::Video => {
                    // Render the real subtitle preview in the developer screenshot.
                    let mut raster = blaze_hud::subtitle::SubtitleRasterizer::new();
                    let mut preview = PreviewCtx {
                        raster: Some(&mut raster),
                        cache: &mut None,
                    };
                    // `--tab=transcription`: the models' list too, with Parakeet in use and Turbo coming.
                    let sample = sample_speech_rows(tab_name == "transcription");
                    let mut none = Vec::new();
                    let speech = Speech {
                        rows: &sample,
                        actions: &mut none,
                    };
                    video_tab(ui, &p, &mut draft, &mut preview, speech);
                }
                SettingsTab::Shortcuts => {
                    // A default keymap shows both bound chords and the empty "Set"/"Add"
                    // placeholder slots (some actions have no default binding).
                    let mut keymap = crate::keymap::Keymap::defaults();
                    let mut capturing = None;
                    let mut dirty = false;
                    let mut note = None;
                    let mut kb = KbEdit {
                        keymap: &mut keymap,
                        capturing: &mut capturing,
                        dirty: &mut dirty,
                        note: &mut note,
                    };
                    keybindings_ui(ui, &p, &mut kb);
                }
                SettingsTab::QuickSort => {
                    // Two slots seeded so the shot shows a configured row (chord, name,
                    // mode, a real path) beside the empty ones — the interesting case.
                    let keymap = crate::keymap::Keymap::defaults();
                    draft.quick_sort[0] = blaze_app_core::quick_sort::QuickSortSlot {
                        folder: Some(std::path::PathBuf::from(r"D:\Media\Pictures\Portraits")),
                        label: "Portraits".to_string(),
                        mode: blaze_app_core::quick_sort::SortMode::Move,
                    };
                    draft.quick_sort[1] = blaze_app_core::quick_sort::QuickSortSlot {
                        folder: Some(std::path::PathBuf::from(
                            r"\\server\Media\Pictures\2026\Keepers\Selects",
                        )),
                        label: "Keepers".to_string(),
                        mode: blaze_app_core::quick_sort::SortMode::Copy,
                    };
                    // Armed, so the shot previews the confirm row — the branch with three
                    // widgets to center, which is the one worth eyeballing.
                    let mut confirming = std::env::var("PB_SHOT_QS_CONFIRM").is_ok();
                    quick_sort_tab(ui, &p, &mut draft, &keymap, &mut confirming);
                }
                _ => {
                    // `PB_SHOT_RESET_CONFIRM` previews the Reset question, as above, with some
                    // setup in place so it has something to name.
                    let mut confirming = std::env::var("PB_SHOT_RESET_CONFIRM").is_ok();
                    if confirming {
                        for slot in draft.quick_sort.iter_mut().take(3) {
                            slot.folder = Some(std::path::PathBuf::from(r"D:\Sorted"));
                        }
                        draft.describe_model = "llava".to_string();
                        draft.subtitle.size_pct *= 1.5;
                    }
                    general_tab(ui, &p, &mut draft, &mut confirming)
                }
            }
        });
}

/// The pinned tab strip atop the Settings dialog. A [`pbui::tab_bar`] pivot: the labels
/// are inset to the page margin so they line up with the cards below, while its hairline
/// (and the active tab's accent underline) span the full width.
fn settings_tab_bar(ui: &mut egui::Ui, current: &mut SettingsTab) {
    ui.add_space(pbui::SPACE_3);
    let mut tabs = vec![
        (
            SettingsTab::General,
            "General",
            Some(pbui::icon::Icon::Sliders),
        ),
        (
            SettingsTab::Display,
            "Appearance",
            Some(pbui::icon::Icon::Brush),
        ),
        (SettingsTab::Text, "Text", Some(pbui::icon::Icon::FileLines)),
        (SettingsTab::Video, "Playback", Some(pbui::icon::Icon::Film)),
        (SettingsTab::Ai, "AI", Some(pbui::icon::Icon::Sparkles)),
        (
            SettingsTab::QuickSort,
            "Quick Sort",
            Some(pbui::icon::Icon::FolderArrowDown),
        ),
        (
            SettingsTab::Shortcuts,
            "Shortcuts",
            Some(pbui::icon::Icon::Keyboard),
        ),
    ];
    if !blaze_app_core::text_file::enabled() {
        tabs.retain(|(tab, ..)| *tab != SettingsTab::Text);
    }
    pbui::tab_bar(
        ui,
        &pbui::Palette::new(ui.visuals().dark_mode),
        current,
        pbui::PAGE_MARGIN,
        &tabs,
    );
}

/// The **Quick Sort** tab (task #136): the sixteen destination-folder slots, mirroring the
/// macOS pane so the two shells configure the same feature the same way.
///
/// Each slot renders on **two lines** — identity (chord, name, mode) over destination. One
/// line does not fit: the Settings window is 560px and a destination path is arbitrarily
/// long, so a single row squeezes the path to a stub like `C:\Users\j…nknown`, which is
/// exactly the part you must read to know the slot points where you think. Giving the path
/// its own full-width line buys that back.
///
/// Chords come from the **live keymap**, never from the slot index: they are remappable in
/// Settings ▸ Shortcuts, and a hardcoded "1"–"7" here would quietly lie after a remap.
fn quick_sort_tab(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    d: &mut SettingsDraft,
    keymap: &Keymap,
    confirming_clear: &mut bool,
) {
    use blaze_app_core::quick_sort::{SortMode, SLOT_COUNT};

    // Two lines, not one wrapped paragraph: they say different things — what the keys do,
    // and what comes along for the ride.
    pbui::card(ui, p, |ui| {
        ui.label(
            egui::RichText::new(
                "Press a slot's key while viewing a photo to file it into that folder.",
            )
            .color(p.text_secondary),
        );
        ui.label(
            egui::RichText::new(
                "Sidecar files (.xmp, .txt, .json) come along, and Undo puts everything back.",
            )
            .color(p.text_secondary),
        );
    });
    ui.add_space(pbui::GAP);

    pbui::group_card(ui, p, Some("Slots"), |ui| {
        // The live chord for a slot's action, or a quiet placeholder for those that have none out of the box.
        let chord_of = |slot: usize| {
            keymap
                .slot(Action::QuickSort(slot as u8), 0)
                .map(|c| c.to_string())
                .unwrap_or_else(|| "\u{2014}".to_string())
        };
        let chord_font = egui::FontId::new(13.0, egui::FontFamily::Name(pbui::SEMIBOLD.into()));
        // As wide as the widest chord ("Shift+1" and the like since 0.12), for every row: each label's own width put the
        // name fields at different places (Rowan).
        let column = (0..SLOT_COUNT)
            .map(|slot| {
                ui.painter()
                    .layout_no_wrap(chord_of(slot), chord_font.clone(), p.text_secondary)
                    .size()
                    .x
            })
            .fold(62.0_f32, |a, w| a.max(w + 8.0));
        for slot in 0..SLOT_COUNT {
            let chord = chord_of(slot);
            let s = &mut d.quick_sort[slot];

            ui.horizontal(|ui| {
                // Left-aligned in a fixed column: the chord doubles as the slot's index,
                // so it wants to start on the same x as the destination path below it —
                // centered in its column it floated between the two, belonging to
                // neither. The width fits the longest default chord ("Shift+1"), so the
                // name fields still all begin at one x.
                ui.allocate_ui_with_layout(
                    egui::vec2(column, pbui::CONTROL_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // The whole column, whatever this chord's width.
                        ui.set_min_width(column);
                        ui.label(
                            egui::RichText::new(&chord)
                                .font(egui::FontId::new(
                                    13.0,
                                    egui::FontFamily::Name(pbui::SEMIBOLD.into()),
                                ))
                                .color(p.text_secondary),
                        );
                    },
                );
                // The blaze-ui field, not a bare TextEdit: the component carries FIELD_MARGIN,
                // which is what makes it exactly CONTROL_H and so the same height as the
                // Move/Copy combo beside it. A hand-rolled TextEdit sizes to its font and
                // sat visibly taller — the drift CONTROL_H exists to prevent.
                ui.add_sized(
                    [150.0, pbui::CONTROL_H],
                    pbui::text_field(ui, &mut s.label, "Name"),
                );
                let mut copy = s.mode == SortMode::Copy;
                egui::ComboBox::from_id_salt(("qs_mode", slot))
                    .selected_text(if copy { "Copy" } else { "Move" })
                    .width(84.0)
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, ui.visuals().dark_mode);
                        ui.selectable_value(&mut copy, false, "Move");
                        ui.selectable_value(&mut copy, true, "Copy");
                    });
                s.mode = if copy { SortMode::Copy } else { SortMode::Move };
            });

            // Destination line. The full path, elided in the MIDDLE — the tail (the actual
            // destination folder) is the part that identifies the slot, so a tail-truncating
            // ellipsis would hide the only bit worth reading.
            // Path reads first (it is the content); the controls that change it are
            // right-aligned, so every row's buttons line up down the pane.
            // Allocated to exactly one control row: a bare `with_layout` here takes the
            // whole remaining height of the card and leaves a chasm between the two lines.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), pbui::CONTROL_H),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if pbui::secondary_button(ui, "Choose\u{2026}").clicked() {
                        if let Some(dir) = crate::save_dialog::pick_folder(s.folder.as_deref()) {
                            // Seed the name from the folder when the user hasn't typed
                            // one. The pill has always fallen back to the folder name, but
                            // leaving the field blank read as "this didn't take" — and a
                            // visible default is also something to edit rather than
                            // compose from nothing. Never overwrites a name already set.
                            if s.label.trim().is_empty() {
                                if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                                    s.label = name.to_string();
                                }
                            }
                            s.folder = Some(dir);
                        }
                    }
                    if s.folder.is_some()
                        && pbui::icon_button(ui, p, pbui::icon::Icon::Xmark, "Clear this folder")
                            .clicked()
                    {
                        s.folder = None;
                    }
                    // The path fills what's left, left-aligned: right-aligned against the
                    // buttons, the placeholder floated in the middle of the row with a gap
                    // either side and read as stray text rather than a field's value.
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let shown = match &s.folder {
                            Some(f) => elide_middle(&f.display().to_string(), 46),
                            None => "No folder chosen".to_string(),
                        };
                        let color = if s.folder.is_some() {
                            p.text
                        } else {
                            p.text_secondary
                        };
                        ui.add(
                            egui::Label::new(egui::RichText::new(shown).size(12.5).color(color))
                                .truncate(),
                        );
                    });
                },
            );
            if slot + 1 < SLOT_COUNT {
                ui.add_space(pbui::SPACE_3);
            }
        }
    });

    ui.add_space(pbui::GAP);
    pbui::card(ui, p, |ui| {
        // Two-step rather than a modal: a confirmation dialog for a config reset would be
        // heavier than the thing it guards, but sixteen configured folders is real work to
        // lose to a stray click.
        if *confirming_clear {
            // egui has no "center this row", so measure the content and lead with half
            // the slack. The two buttons are `BUTTON_W` by construction; only the prompt
            // has to be measured.
            let prompt = "Clear all 16 destinations?";
            let prompt_w = ui
                .painter()
                .layout_no_wrap(
                    prompt.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x;
            let gap = ui.spacing().item_spacing.x;
            let total = prompt_w + gap + pbui::BUTTON_W + gap + pbui::BUTTON_W;
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - total) * 0.5).max(0.0));
                ui.label(egui::RichText::new(prompt).color(p.text_secondary));
                if pbui::secondary_button(ui, "Cancel").clicked() {
                    *confirming_clear = false;
                }
                if pbui::danger_button(ui, p, "Clear All").clicked() {
                    for s in &mut d.quick_sort {
                        *s = Default::default();
                    }
                    *confirming_clear = false;
                }
            });
        } else {
            // One widget, so egui's own centering is enough here.
            ui.vertical_centered(|ui| {
                if pbui::secondary_button(ui, "Clear All Destinations\u{2026}").clicked() {
                    *confirming_clear = true;
                }
            });
        }
    });
}

/// Elide the **middle** of `s` so both ends stay readable — for a path, whose head names
/// the volume and whose tail names the destination; a tail-cutting ellipsis would hide the
/// half that identifies it.
fn elide_middle(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1);
    let head = keep / 2;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('\u{2026}');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// The **AI** tab (task #44): the model server (endpoint + model), the prompt, and the
/// auto-describe / speak toggles, plus a Test-connection probe. Off by default and
/// entirely local unless the user points it at a server (privacy #2 / ADR-018).
fn ai_tab(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    d: &mut SettingsDraft,
    conn_test: &mut ConnTest,
    models: &mut Vec<String>,
) {
    // No Backend picker here: the only backend this shell has is the model server. The core's
    // Auto / Apple on-device / Local endpoint choice is about the Mac's on-device model, and
    // with no host model Auto *is* the endpoint (`describer_from_settings`). If Windows ever
    // gains an on-device model behind `AppCore::host_describer`, the picker comes back.
    pbui::group_card(ui, p, Some("Image Descriptions"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Endpoint URL",
            Some("OpenAI-compatible server: LM Studio, Ollama, or llama.cpp."),
            |ui| {
                ui.add(
                    pbui::text_field(ui, &mut d.describe_endpoint, "http://localhost:1234/v1")
                        .desired_width(230.0),
                );
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Model",
            Some("Blank = the server's loaded model. Pick from the list after Test."),
            |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        pbui::text_field(ui, &mut d.describe_model, "(loaded model)")
                            .desired_width(150.0),
                    );
                    // The picker fills from the last probe; picking sets the field.
                    let current = if d.describe_model.is_empty() {
                        "(loaded model)".to_string()
                    } else {
                        d.describe_model.clone()
                    };
                    egui::ComboBox::from_id_salt("describe_model_pick")
                        .selected_text(current)
                        .width(72.0)
                        .show_ui(ui, |ui| {
                            pbui::apply_to_ui(ui, p.dark);
                            ui.selectable_value(
                                &mut d.describe_model,
                                String::new(),
                                "(loaded model)",
                            );
                            for m in models.iter() {
                                // Mark the vision-capable ones — the usable choices.
                                let label = if blaze_app_core::describe::looks_like_vision_model(m)
                                {
                                    format!("{m}  ◆ vision")
                                } else {
                                    m.clone()
                                };
                                ui.selectable_value(&mut d.describe_model, m.clone(), label);
                            }
                            if models.is_empty() {
                                ui.label(
                                    egui::RichText::new("Run Test to list models")
                                        .color(p.text_secondary)
                                        .size(12.0),
                                );
                            }
                        });
                });
            },
        );
        pbui::card_row(ui, p, None, "Connection", None, |ui| {
            if pbui::secondary_button(ui, "Test & list models").clicked() {
                start_conn_test(conn_test, &d.describe_endpoint);
            }
        });
        render_conn_test(ui, p, conn_test, models);
        pbui::card_row(
            ui,
            p,
            None,
            "Response length",
            Some("How much the model writes about each image."),
            |ui| {
                egui::ComboBox::from_id_salt("describe_length")
                    .width(140.0)
                    .selected_text(["Brief", "Standard", "Detailed"][d.describe_length.min(2)])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.describe_length, 0, "Brief");
                        ui.selectable_value(&mut d.describe_length, 1, "Standard");
                        ui.selectable_value(&mut d.describe_length, 2, "Detailed");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Auto-describe while open",
            Some("With the description panel up, describe each image you view."),
            |ui| {
                pbui::toggle(ui, p, &mut d.describe_auto);
            },
        );
        // Linux has no speech backend (task #159), so the setting isn't offered there.
        if cfg!(not(target_os = "linux")) {
            pbui::card_row(
                ui,
                p,
                None,
                "Speak descriptions",
                Some("Read the description aloud with the system voice."),
                |ui| {
                    pbui::toggle(ui, p, &mut d.speak_descriptions);
                },
            );
        }
    });
    ui.add_space(pbui::SECTION_GAP);

    // Custom prompt — full-width multiline (the built-in instruction is the placeholder).
    pbui::group_card(ui, p, Some("Prompt"), |ui| {
        let placeholder = default_instruction(d.describe_max_tokens());
        ui.add(
            egui::TextEdit::multiline(&mut d.describe_prompt)
                .hint_text(placeholder)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(pbui::SPACE_2);
        ui.label(
            egui::RichText::new(
                "Leave blank to use the prompt for the selected response length. \
                 Custom prompts can use {filename} {folder} {datetime} {camera} {location} {context}. \
                 Summaries of text files don't use this prompt.",
            )
            .color(p.text_secondary)
            .size(12.5),
        );
    });
    ui.add_space(pbui::GAP);

    // Privacy note (ADR-018): the honest caveat — images go to the configured endpoint.
    ui.label(
        egui::RichText::new(
            "Images are sent to the model server you set above, so keep it local (this \
             computer or your own network) and one you trust. With auto-describe on, each \
             photo is sent automatically. Unless you write your own prompt, the names of the \
             file and its folder, the date, the camera and the location go with it. A text \
             file is sent only when you ask for its summary, with its name, and no more than \
             its first 4,000 letters. Online services may keep all of this and use it to train.",
        )
        .color(p.text_secondary)
        .size(12.5),
    );
}

/// Kick the Test-connection probe on a worker thread (keeps the dialog responsive) and
/// park the receiver in `conn_test`; [`render_conn_test`] polls it.
fn start_conn_test(conn_test: &mut ConnTest, endpoint: &str) {
    let (tx, rx) = std::sync::mpsc::channel();
    let url = endpoint.trim().to_string();
    std::thread::spawn(move || {
        let _ = tx.send(blaze_app_core::describe::probe_report(&url));
    });
    *conn_test = ConnTest::Testing(rx);
}

/// Poll + render the Test-connection status line — the core's shared summary
/// (`describe::probe_report`: reachability, model count, the vision-model check, and the
/// URL actually used when a missing `/v1` was added). It also fills `models`
/// (vision-first) for the Model picker, as the Mac's does.
fn render_conn_test(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    conn_test: &mut ConnTest,
    models: &mut Vec<String>,
) {
    // Poll a running probe without holding the borrow across the reassignment.
    let landed = if let ConnTest::Testing(rx) = conn_test {
        match rx.try_recv() {
            Ok(result) => Some(Some(result)),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ui.ctx().request_repaint(); // keep the frame loop polling
                None
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
        }
    } else {
        None
    };
    if let Some(outcome) = landed {
        *conn_test = match outcome {
            Some(report) => {
                *models = report.models;
                ConnTest::Done {
                    ok: report.ok,
                    msg: report.message,
                }
            }
            None => ConnTest::Done {
                ok: false,
                msg: "Test failed.".to_string(),
            },
        };
    }
    match conn_test {
        ConnTest::Idle => {}
        ConnTest::Testing(_) => {
            ui.label(
                egui::RichText::new("Testing…")
                    .color(p.text_secondary)
                    .size(12.5),
            );
        }
        ConnTest::Done { ok, msg } => {
            let color = if *ok { p.accent } else { p.danger };
            ui.label(egui::RichText::new(msg.as_str()).color(color).size(12.5));
        }
    }
}

/// The **General** tab: hold-to-blaze tuning, startup defaults, and system actions.
fn general_tab(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    d: &mut SettingsDraft,
    reset_confirm: &mut bool,
) {
    let cap = d.refresh_hz;
    pbui::group_card(ui, p, Some("Navigation Feel"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Start speed",
            Some("Images per second when you first hold a key"),
            |ui| {
                pbui::slider(ui, &mut d.start_speed, 1.0..=30.0, "/s");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Ramp-up time",
            Some("Seconds to accelerate from start speed to max"),
            |ui| {
                pbui::slider(ui, &mut d.ramp_secs, 0.5..=10.0, " s");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Max speed",
            Some("Upper limit while holding (capped at the refresh rate)"),
            |ui| {
                pbui::slider(ui, &mut d.max_fps, 1..=cap, "/s");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Hold delay",
            Some("Pause before a held key starts repeating"),
            |ui| {
                pbui::slider(ui, &mut d.hold_delay_ms, 0..=1000, " ms");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Dates while moving fast",
            Some("When a photo was taken, or its file was last changed."),
            |ui| {
                use settings::PassingDate::{DayFirst, Iso, MonthFirst, Off, System};
                let label = |style| match style {
                    Off => "Off".to_owned(),
                    System => format!(
                        "System format ({})",
                        crate::passing::format(System).example()
                    ),
                    other => crate::passing::format(other).example(),
                };
                egui::ComboBox::from_id_salt("passing_date")
                    .width(190.0)
                    .selected_text(label(d.passing_date))
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        for style in [Off, System, Iso, MonthFirst, DayFirst] {
                            ui.selectable_value(&mut d.passing_date, style, label(style));
                        }
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Scroll wheel",
            Some("Scroll & two-finger swipe mode. Hold Ctrl to switch modes."),
            |ui| {
                egui::ComboBox::from_id_salt("scroll_action")
                    .width(150.0)
                    .selected_text(["Pan", "Zoom"][d.scroll_action.min(1)])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.scroll_action, 0, "Pan");
                        ui.selectable_value(&mut d.scroll_action, 1, "Zoom");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Hide idle pointer",
            Some(
                "Hide the pointer after three seconds over the picture. Move it to show it again.",
            ),
            |ui| {
                use settings::CursorAutoHide::{Always, Never, Playback};
                let label = |mode| match mode {
                    Always => "Always",
                    Playback => "Videos and slideshows",
                    Never => "Never",
                };
                egui::ComboBox::from_id_salt("cursor_auto_hide")
                    .width(190.0)
                    .selected_text(label(d.cursor_auto_hide))
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        for mode in [Always, Playback, Never] {
                            ui.selectable_value(&mut d.cursor_auto_hide, mode, label(mode));
                        }
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Slideshow interval",
            Some("Seconds each image shows. The [ and ] keys adjust it live."),
            |ui| {
                pbui::slider_stepped(ui, &mut d.slideshow_interval, 0.1..=60.0, 0.1, 1, "s");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Play videos and Live Photos in slideshows",
            Some("A video plays to its end. Space goes on to the next photo."),
            |ui| {
                pbui::toggle(ui, p, &mut d.slideshow_motion);
            },
        );
    });
    ui.add_space(pbui::SECTION_GAP);

    pbui::group_card(ui, p, Some("Startup"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Window mode",
            Some("How the window opens at launch"),
            |ui| {
                egui::ComboBox::from_id_salt("startup_mode")
                    .width(150.0)
                    .selected_text(["Fullscreen", "Windowed", "Remember last"][d.startup_mode])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.startup_mode, 0, "Fullscreen");
                        ui.selectable_value(&mut d.startup_mode, 1, "Windowed");
                        ui.selectable_value(&mut d.startup_mode, 2, "Remember last");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Esc in full screen",
            Some("In a window, Esc always quits."),
            |ui| {
                use settings::EscFullscreen as Esc;
                let label = |esc: Esc| match esc {
                    Esc::Quit => "Quit Blaze",
                    Esc::Ask => "Ask first",
                    Esc::Leave => "Leave full screen",
                };
                egui::ComboBox::from_id_salt("esc_fullscreen")
                    .width(190.0) // as wide as Copying a photo's, below it
                    .selected_text(label(d.esc_fullscreen))
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        for esc in [Esc::Quit, Esc::Ask, Esc::Leave] {
                            ui.selectable_value(&mut d.esc_fullscreen, esc, label(esc));
                        }
                    });
            },
        );
        if blaze_app_core::frame_capture::CAN_COPY_FILE {
            pbui::card_row(
                ui,
                p,
                None,
                "Copying a photo",
                Some("The original file can include its location and camera details."),
                |ui| {
                    use settings::CopyPhoto as Copy;
                    let label = |copy: Copy| match copy {
                        Copy::Ask => "Ask first",
                        Copy::Picture => "Image only",
                        Copy::WithFile => "Complete original file",
                    };
                    egui::ComboBox::from_id_salt("copy_photo")
                        .width(190.0)
                        .selected_text(label(d.copy_photo))
                        .show_ui(ui, |ui| {
                            pbui::apply_to_ui(ui, p.dark);
                            for copy in [Copy::Ask, Copy::Picture, Copy::WithFile] {
                                ui.selectable_value(&mut d.copy_photo, copy, label(copy));
                            }
                        });
                },
            );
        }
        pbui::card_row(
            ui,
            p,
            None,
            "Open new folders recursively",
            Some("Default for newly opened folders. The View menu toggles the current one."),
            |ui| {
                pbui::toggle_with_label(ui, p, &mut d.recursive);
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Show archives",
            Some("List archives (zip, 7z, rar, tar) as files you can open while browsing. The View menu toggles it too."),
            |ui| {
                pbui::toggle_with_label(ui, p, &mut d.show_archives);
            },
        );
        // Only while audio is switched on (task #179).
        if blaze_app_core::audio::enabled() {
            pbui::card_row(
                ui,
                p,
                None,
                "Show audio files",
                Some("List audio files while browsing, to play with P. The View menu toggles it too."),
                |ui| {
                    pbui::toggle_with_label(ui, p, &mut d.show_audio);
                },
            );
        }
    });
    ui.add_space(pbui::SECTION_GAP);

    pbui::group_card(ui, p, Some("File Picker"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Open in",
            Some("Choosing a specific folder clears the last folder Blaze remembered and stops it from saving new ones."),
            |ui| {
                egui::ComboBox::from_id_salt("picker_mode")
                    .width(190.0)
                    .selected_text(if d.picker_fixed {
                        "A specific folder"
                    } else {
                        "Current image\u{2019}s folder"
                    })
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(
                            &mut d.picker_fixed,
                            false,
                            "Current image\u{2019}s folder",
                        );
                        ui.selectable_value(&mut d.picker_fixed, true, "A specific folder");
                    });
            },
        );
        if d.picker_fixed {
            let path_label = d
                .picker_dir
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "No folder chosen yet".to_string());
            pbui::card_row(ui, p, None, "Folder", Some(path_label.as_str()), |ui| {
                if pbui::secondary_button(ui, "Choose\u{2026}").clicked() {
                    if let Some(dir) = crate::save_dialog::pick_folder(d.picker_dir.as_deref()) {
                        d.picker_dir = Some(dir);
                    }
                }
            });
        }
        ui.hyperlink_to(
            "Where the file picker starts ↗",
            blaze_app_core::documentation::FILE_PICKER,
        );
    });
    ui.add_space(pbui::SECTION_GAP);

    pbui::group_card(ui, p, Some("System"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Default image viewer",
            Some("Opens the app's page in Windows Default apps"),
            |ui| {
                if pbui::secondary_button(ui, "Set default\u{2026}").clicked() {
                    open_default_apps();
                }
            },
        );
        // Reset… just asked: the keyboard moves to the question's Cancel, the safe answer.
        // The button it was on is now disabled, and egui's Tab order would otherwise send it
        // back round the whole page before it reached the question.
        let mut asked = false;
        pbui::card_row(
            ui,
            p,
            None,
            "Reset settings",
            Some("Restore every setting to its default"),
            |ui| {
                ui.add_enabled_ui(!*reset_confirm, |ui| {
                    if pbui::secondary_button(ui, "Reset\u{2026}").clicked() {
                        apply_reset_step(ResetStep::Ask, d, reset_confirm);
                        asked = true;
                    }
                });
            },
        );
        // Ask first, inline like Quick Sort's Clear All, and name the setup that took real
        // work to build: a reset can't be undone.
        if *reset_confirm {
            ui.add_space(pbui::SPACE_3);
            ui.label(egui::RichText::new(reset_question(d)).color(p.text_secondary));
            ui.add_space(pbui::SPACE_3);
            let mut step = None;
            // Right-aligned [Cancel] [Reset], laid out left to right so Tab goes from Cancel,
            // where the keyboard lands, to Reset. Both buttons are `BUTTON_W` wide.
            ui.horizontal(|ui| {
                let gap = ui.spacing().item_spacing.x;
                ui.add_space((ui.available_width() - 2.0 * pbui::BUTTON_W - gap).max(0.0));
                let cancel = pbui::secondary_button(ui, "Cancel");
                if asked {
                    cancel.request_focus();
                    // The question opens below the last row, out of view.
                    cancel.scroll_to_me(Some(egui::Align::Center));
                }
                if cancel.clicked() {
                    step = Some(ResetStep::Cancel);
                }
                if pbui::danger_button(ui, p, "Reset").clicked() {
                    step = Some(ResetStep::Confirm);
                }
            });
            if let Some(step) = step {
                apply_reset_step(step, d, reset_confirm);
            }
        }
    });
}

/// A step of General ▸ Reset's two-step question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResetStep {
    /// The first click: ask, and change nothing yet.
    Ask,
    Cancel,
    /// The answer to the question: restore the defaults.
    Confirm,
}

/// Apply one step of the Reset question to the draft. Only `Confirm` touches the settings:
/// it repopulates the form with the defaults, and the post-frame fold sees the diff and
/// applies + persists it live, same as any other edit. Shortcuts have their own reset.
fn apply_reset_step(step: ResetStep, d: &mut SettingsDraft, confirming: &mut bool) {
    match step {
        ResetStep::Ask => *confirming = true,
        ResetStep::Cancel => *confirming = false,
        ResetStep::Confirm => {
            let hz = d.refresh_hz;
            *d = SettingsDraft::from_settings(&settings::Settings::default(), hz);
            *confirming = false;
        }
    }
}

/// The Reset question, naming what a reset would erase beyond ordinary preferences:
/// Quick Sort folders, the AI setup and a customized subtitle style.
fn reset_question(d: &SettingsDraft) -> String {
    let defaults = SettingsDraft::from_settings(&settings::Settings::default(), d.refresh_hz);
    let mut lost = Vec::new();
    let folders = d.quick_sort.iter().filter(|s| s.is_configured()).count();
    match folders {
        0 => {}
        1 => lost.push("your Quick Sort folder".to_string()),
        n => lost.push(format!("your {n} Quick Sort folders")),
    }
    if d.describe_endpoint.trim() != defaults.describe_endpoint.trim()
        || d.describe_model != defaults.describe_model
        || d.describe_prompt != defaults.describe_prompt
    {
        lost.push("your AI setup".to_string());
    }
    if d.subtitle_style() != defaults.subtitle_style() {
        lost.push("your subtitle style".to_string());
    }
    let list = match lost.as_slice() {
        [] => return "Reset every setting to its default? This can't be undone.".to_string(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    format!("Reset every setting to its default? This also clears {list}, and can't be undone.")
}

/// The live swatch's cached texture and the exact inputs it was drawn for.
///
/// Without this the preview would re-rasterize, re-composite, and re-upload a
/// ~840×300 RGBA image on **every** egui frame, including the idle ones — for a picture
/// that only changes when a control moves.
struct PreviewCache {
    tex: egui::TextureHandle,
    /// Everything `render_preview` reads. A change in any of it invalidates the texture;
    /// `SubtitleStyle: PartialEq` is what makes that a one-line compare.
    key: (blaze_app_core::subtitle::SubtitleStyle, u32, u32, [u8; 3]),
}

/// What the Video tab needs to draw its subtitle swatch.
///
/// ⚠ `raster` is **borrowed from the app's one and only `SubtitleRasterizer`** — never a
/// second one. `FontSystem::new()` is 261 ms and ~1114 faces held for the life of the
/// process; standing one up here would pay that twice and hold two copies of every font so
/// that a settings window could draw a thumbnail. `None` = the worker hasn't finished
/// building it yet, which is a placeholder, not an error.
struct PreviewCtx<'a> {
    raster: Option<&'a mut blaze_hud::subtitle::SubtitleRasterizer>,
    cache: &'a mut Option<PreviewCache>,
}

/// Video playback and subtitle settings, with a live preview.
///
/// The macOS pane (`VideoPane.swift`) is the reference; this mirrors its grouping,
/// bounds, and copy so the two shells teach the same thing. Two deliberate differences:
/// the style binds as a struct rather than a flattened FFI form, and there is no debounce —
/// egui folds the draft after the frame and only writes on a real diff, so a slider drag is
/// already coalesced by the existing auto-save path.
///
/// ## The units, and why they are not what is stored
///
/// - **Size** and **Vertical** are % of the *viewport*, never points: a subtitle sized in
///   points reads differently on a 1× ultrawide and a 2× 4K.
/// - **Outline**, **Blur**, and the shadow **offsets** are px on the `REFERENCE_FONT_PX`
///   scale — stored as a fraction of the real text size (so decoration holds its
///   proportions when you resize the text) but shown as the px they'd be at the default
///   size, because "0.06" is not a quantity anyone can picture.
///
/// Every scaled control writes back **only on `.changed()`**. Round-tripping a fraction
/// through `×100` and `÷100` is not bit-exact (`0.04` comes back `0.040000001`), and the
/// settings fold saves on any diff — so writing back unconditionally would spew a config
/// write every frame the tab was merely *open*.
/// The rows `--settings-shot --tab=transcription` shows: the catalog, one in use and one downloading.
fn sample_speech_rows(wanted: bool) -> Vec<blaze_app_core::app_core_impl::model_list::ModelRow> {
    use blaze_app_core::app_core_impl::model_list::{ModelRow, ModelState};
    use blaze_app_core::transcription::catalog::SPEECH_MODELS;
    if !wanted {
        return Vec::new();
    }
    let states = [ModelState::InUse, ModelState::Fetching(0.37)];
    SPEECH_MODELS
        .iter()
        .zip(states)
        .map(|(m, state)| ModelRow {
            name: m.name,
            about: m.about,
            credit: m.credit,
            size: m.size(),
            gpu: m.gpu,
            whisper: m.component.id.starts_with("whisper"),
            state,
        })
        .collect()
}

/// The speech models' list and what was clicked in it, lent to the Settings page for a frame.
pub(crate) struct Speech<'a> {
    rows: &'a [blaze_app_core::app_core_impl::model_list::ModelRow],
    actions: &'a mut Vec<SpeechAction>,
}

/// A click in the speech models' list, for the shell to hand to the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechAction {
    Download(usize),
    Cancel(usize),
    Remove(usize),
    Choose(usize),
}

/// Settings ▸ Playback ▸ Transcription Models (task #305), as in the mockup JD approved on 2026-12-26: each model
/// with what it's good at and its size, and Download, Cancel, Use or Remove; a download's progress under it.
fn speech_models_card(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    speech: Speech,
    only_speech: &mut bool,
) {
    use blaze_app_core::app_core_impl::model_list::ModelState;
    let mb = |bytes: u64| format!("{} MB", (bytes as f64 / 1e6).round() as u64);
    pbui::group_card(ui, p, Some("Transcription Models"), |ui| {
        for (i, row) in speech.rows.iter().enumerate() {
            let title = match row.state {
                ModelState::InUse => format!("{} · in use", row.name),
                _ => row.name.to_string(),
            };
            let desc = match &row.state {
                ModelState::Fetching(done) => format!(
                    "Downloading from Hugging Face… {} of {}",
                    mb((done * row.size as f64) as u64),
                    mb(row.size)
                ),
                ModelState::Failed(why) => format!("{why}."),
                _ => format!("{} {}", row.about, mb(row.size)),
            };
            pbui::card_row(ui, p, None, &title, Some(&desc), |ui| {
                let (label, action) = match row.state {
                    ModelState::Missing => ("Download", SpeechAction::Download(i)),
                    ModelState::Failed(_) => ("Try Again", SpeechAction::Download(i)),
                    ModelState::Fetching(_) => ("Cancel", SpeechAction::Cancel(i)),
                    ModelState::InUse => ("Remove", SpeechAction::Remove(i)),
                    ModelState::Here => ("Use", SpeechAction::Choose(i)),
                };
                if matches!(row.state, ModelState::Here)
                    && pbui::secondary_button(ui, "Remove").clicked()
                {
                    speech.actions.push(SpeechAction::Remove(i));
                }
                // One that will be tried again can be called off, too.
                if matches!(row.state, ModelState::Failed(_))
                    && pbui::secondary_button(ui, "Cancel").clicked()
                {
                    speech.actions.push(SpeechAction::Cancel(i));
                }
                if pbui::secondary_button(ui, label).clicked() {
                    speech.actions.push(action);
                }
            });
            if let ModelState::Fetching(done) = row.state {
                pbui::progress_bar(ui, p, done as f32);
            }
        }
        // Whisper's own setting, once a Whisper model is here (Parakeet makes nothing up; JD's wording, 2026-12-27).
        let whisper_here = (speech.rows.iter())
            .any(|r| r.whisper && matches!(r.state, ModelState::Here | ModelState::InUse));
        if whisper_here {
            pbui::card_row(
                ui,
                p,
                None,
                "Skip music and silence",
                Some("Stops Whisper from writing words where nobody speaks. Songs keep their lyrics; singing in videos and podcasts may be left out."),
                |ui| pbui::toggle(ui, p, only_speech),
            );
        }
    });
    ui.add_space(pbui::SPACE_2);
    let small = |ui: &mut egui::Ui, text: &str| {
        ui.label(egui::RichText::new(text).size(12.5).color(p.text_secondary));
    };
    small(
        ui,
        "Models download from Hugging Face only when you click Download, and are checked before they're used. Speech is recognized on this computer: the sound and the words are never sent anywhere.",
    );
    let credits: Vec<&str> = speech.rows.iter().map(|r| r.credit).collect();
    small(ui, &format!("{}.", credits.join(". ")));
}

fn video_tab(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    d: &mut SettingsDraft,
    preview: &mut PreviewCtx,
    speech: Speech,
) {
    use blaze_app_core::subtitle as sub;

    #[cfg(any(feature = "ffvideo", windows))]
    {
        pbui::group_card(ui, p, Some("Video"), |ui| {
            #[cfg(any(feature = "ffvideo", feature = "ffprobe"))]
            pbui::card_row(
                ui,
                p,
                None,
                if cfg!(windows) {
                    "Deinterlace DVDs and MPEG videos automatically"
                } else {
                    "Deinterlace video automatically"
                },
                Some("Smooth motion in interlaced footage. Reopen the video to apply changes."),
                |ui| {
                    pbui::toggle(ui, p, &mut d.deinterlace);
                },
            );
            pbui::card_row(
                ui, p, None,
                "Night mode",
                Some("Boost quiet scenes and soften loud ones as the movie plays. Leave off for the original dynamics. Reopen the video to apply changes."),
                |ui| {pbui::toggle(ui,p,&mut d.movie_night_mode);},
            );
            #[cfg(any(feature = "ffvideo", feature = "ffprobe"))]
            pbui::card_row(
                ui,
                p,
                None,
                "Play the next episode automatically",
                Some("Continue through episodes on a DVD or Blu-ray. Stop before extras."),
                |ui| {
                    pbui::toggle(ui, p, &mut d.continuous_episodes);
                },
            );
        });
        ui.add_space(pbui::SECTION_GAP);
    }

    #[cfg(feature = "ffprobe")]
    if blaze_app_core::audio::enabled() {
        pbui::group_card(ui, p, Some("Audio"), |ui| {
            pbui::card_row(
                    ui,
                    p,
                    None,
                    "Show audio as",
                    Some("A waveform shows how loud it is over time. Colors, or a spectrogram, show low and high tones, too."),
                    |ui| {
                        let all = settings::SoundPicture::ALL;
                        let chosen = all.iter().find(|(shown, _)| *shown == d.sound_picture);
                        egui::ComboBox::from_id_salt("sound_picture")
                            .width(150.0)
                            .selected_text(chosen.map_or("", |(_, name)| name))
                            .show_ui(ui, |ui| {
                                pbui::apply_to_ui(ui, p.dark);
                                for (shown, name) in all {
                                    ui.selectable_value(&mut d.sound_picture, shown, name);
                                }
                            });
                    },
                );
        });
        ui.add_space(pbui::SECTION_GAP);
    }

    pbui::group_card(ui, p, Some("Subtitles"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Always show forced subtitles",
            // Plain and simple, no em-dashes (the house copy style). Says what it does, not
            // what a "forced track" is.
            Some("Show signs and foreign dialogue even when subtitles are off"),
            |ui| pbui::toggle(ui, p, &mut d.forced_subtitles),
        );
        if !speech.rows.is_empty() {
            pbui::card_row(
                ui,
                p,
                None,
                "Automatic transcription",
                Some("Subtitles from what's said, for videos without their own, podcasts and other long recordings. Turned on here, subtitles come on too."),
                |ui| pbui::toggle(ui, p, &mut d.automatic_transcription),
            );
            ui.hyperlink_to(
                "How automatic subtitles work ↗",
                blaze_app_core::documentation::SUBTITLES,
            );
        }
    });
    ui.add_space(pbui::SECTION_GAP);
    if !speech.rows.is_empty() {
        speech_models_card(ui, p, speech, &mut d.whisper_only_speech);
        ui.add_space(pbui::SECTION_GAP);
    }

    subtitle_preview_swatch(ui, p, d, preview);

    pbui::group_card(ui, p, Some("Subtitle Appearance"), |ui| {
        pbui::card_row(ui, p, None, "Font", Some("System uses the OS sans"), |ui| {
            // The stored value is a font *name*, so growing this shortlist into a full
            // picker later never invalidates a saved setting.
            let current = d.subtitle.font().unwrap_or("System").to_string();
            egui::ComboBox::from_id_salt("subtitle_font")
                .width(150.0)
                .selected_text(current)
                .show_ui(ui, |ui| {
                    pbui::apply_to_ui(ui, p.dark);
                    let mut pick = d.subtitle.font_family.clone().unwrap_or_default();
                    let changed = ui
                        .selectable_value(&mut pick, String::new(), "System")
                        .changed()
                        | sub::FONT_CHOICES
                            .iter()
                            .map(|f| ui.selectable_value(&mut pick, f.to_string(), *f).changed())
                            .fold(false, |a, b| a | b);
                    if changed {
                        // Empty = the system sans, exactly as an absent config key is.
                        d.subtitle.font_family = (!pick.is_empty()).then_some(pick);
                    }
                });
        });
        pbui::card_row(
            ui,
            p,
            None,
            "Text size",
            Some("Percent of screen height"),
            |ui| {
                let mut v = d.subtitle.size_pct * 100.0;
                if pbui::slider_stepped(ui, &mut v, 1.0..=sub::MAX_SIZE_PCT * 100.0, 0.1, 1, "%")
                    .changed()
                {
                    d.subtitle.size_pct = v / 100.0;
                }
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Picture size",
            Some("Scale Blu-ray and DVD subtitles up to the width of the video"),
            |ui| {
                let mut v = d.subtitle.picture_scale * 100.0;
                if pbui::slider_stepped(
                    ui,
                    &mut v,
                    sub::MIN_PICTURE_SCALE * 100.0..=sub::MAX_PICTURE_SCALE * 100.0,
                    1.0,
                    0,
                    "%",
                )
                .changed()
                {
                    d.subtitle.picture_scale = v / 100.0;
                }
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Opacity",
            // The master opacity — the whole subtitle faded as one object. Fading only the
            // glyphs would make them translucent onto their own outline, which shows
            // straight through, so the text never gets closer to the picture (owner).
            Some("Fades the whole subtitle, including its outline and background"),
            |ui| {
                let mut v = d.subtitle.opacity * 100.0;
                if pbui::slider_stepped(ui, &mut v, 0.0..=100.0, 1.0, 0, "%").changed() {
                    d.subtitle.opacity = v / 100.0;
                }
            },
        );
    });

    ui.add_space(pbui::SECTION_GAP);

    pbui::group_card(ui, p, Some("Legibility"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Outline",
            Some("A dark edge around the letters, so they read over a bright picture"),
            |ui| {
                let mut px = sub::ratio_to_px(d.subtitle.outline_ratio);
                // 0–4 px, notched: the owner's ask, and 99% of people want that range.
                if pbui::slider_stepped(ui, &mut px, 0.0..=4.0, 0.25, 2, " px").changed() {
                    d.subtitle.outline_ratio = sub::px_to_ratio(px);
                }
            },
        );
        pbui::card_row(ui, p, None, "Outline opacity", None, |ui| {
            ui.add_enabled_ui(d.subtitle.outline_ratio > 0.0, |ui| {
                alpha_slider(ui, &mut d.subtitle.outline_color);
            });
        });
        pbui::card_row(
            ui,
            p,
            None,
            "Background",
            // Alpha 0 IS the off switch: one control, so no toggle can disagree with the
            // colour it guards. On the Mac this was a real bug — a hue picked inside the
            // colour popover never raised the alpha, so Background did nothing at all.
            Some("A box behind the text. Zero turns it off"),
            |ui| {
                alpha_slider(ui, &mut d.subtitle.background);
            },
        );
        pbui::card_row(ui, p, None, "Drop shadow", None, |ui| {
            pbui::toggle(ui, p, &mut d.shadow_on);
        });
        if d.shadow_on {
            pbui::card_row(ui, p, None, "Blur", None, |ui| {
                let mut px = sub::ratio_to_px(d.shadow.blur_ratio);
                let max = sub::ratio_to_px(sub::MAX_SHADOW_BLUR_RATIO);
                if pbui::slider_stepped(ui, &mut px, 0.0..=max, 0.5, 1, " px").changed() {
                    d.shadow.blur_ratio = sub::px_to_ratio(px);
                }
            });
            let max_off = sub::ratio_to_px(sub::MAX_SHADOW_OFFSET_RATIO);
            pbui::card_row(ui, p, None, "Offset X", None, |ui| {
                let mut px = sub::ratio_to_px(d.shadow.dx_ratio);
                if pbui::slider_stepped(ui, &mut px, -max_off..=max_off, 0.5, 1, " px").changed() {
                    d.shadow.dx_ratio = sub::px_to_ratio(px);
                }
            });
            pbui::card_row(ui, p, None, "Offset Y", None, |ui| {
                let mut px = sub::ratio_to_px(d.shadow.dy_ratio);
                if pbui::slider_stepped(ui, &mut px, -max_off..=max_off, 0.5, 1, " px").changed() {
                    d.shadow.dy_ratio = sub::px_to_ratio(px);
                }
            });
            pbui::card_row(ui, p, None, "Shadow opacity", None, |ui| {
                alpha_slider(ui, &mut d.shadow.color);
            });
        }
    });

    ui.add_space(pbui::SECTION_GAP);

    pbui::group_card(ui, p, Some("Position"), |ui| {
        pbui::card_row(ui, p, None, "Vertical", Some(vertical_hint(d)), |ui| {
            let mut v = d.subtitle.vertical_offset_pct * 100.0;
            if pbui::slider_stepped(ui, &mut v, -50.0..=90.0, 1.0, 0, "%").changed() {
                d.subtitle.vertical_offset_pct = v / 100.0;
            }
        });
    });

    ui.add_space(pbui::SECTION_GAP);

    // Colours live here and opacities do not (owner): the hue is a once-a-year decision,
    // the opacity is the one you actually reach for.
    pbui::group_card(ui, p, Some("Layout and Color"), |ui| {
        pbui::card_row(ui, p, None, "Text color", None, |ui| {
            rgb_of_rgba(ui, &mut d.subtitle.color);
        });
        pbui::card_row(ui, p, None, "Outline color", None, |ui| {
            rgb_of_rgba(ui, &mut d.subtitle.outline_color);
        });
        pbui::card_row(ui, p, None, "Shadow color", None, |ui| {
            rgb_of_rgba(ui, &mut d.shadow.color);
        });
        pbui::card_row(ui, p, None, "Background color", None, |ui| {
            rgb_of_rgba(ui, &mut d.subtitle.background);
        });
        pbui::card_row(
            ui,
            p,
            None,
            "Max width",
            Some("How far a line runs before it wraps, as a percent of screen width"),
            |ui| {
                let mut v = d.subtitle.max_line_pct * 100.0;
                if pbui::slider_stepped(ui, &mut v, 20.0..=100.0, 1.0, 0, "%").changed() {
                    d.subtitle.max_line_pct = v / 100.0;
                }
            },
        );
        pbui::card_row(ui, p, None, "Line spacing", None, |ui| {
            pbui::slider_stepped(
                ui,
                &mut d.subtitle.line_spacing,
                0.8..=sub::MAX_LINE_SPACING,
                0.05,
                2,
                "x",
            );
        });
    });

    ui.add_space(pbui::GAP);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if pbui::secondary_button(ui, "Reset Subtitle Style").clicked() {
            let def = sub::SubtitleStyle::default();
            d.shadow_on = def.shadow.is_some();
            d.shadow = def.shadow.unwrap_or_default();
            d.subtitle = def;
        }
    });
}

/// The signed vertical offset is the setting almost no player gets right, and a bare number
/// cannot explain it. The preview shows it; this says which way is which.
fn vertical_hint(d: &SettingsDraft) -> &'static str {
    if d.subtitle.vertical_offset_pct < -0.001 {
        "Below the picture, in the letterbox bar"
    } else if d.subtitle.vertical_offset_pct > 0.001 {
        "Inside the picture, above its bottom edge"
    } else {
        "On the picture's bottom edge"
    }
}

/// An 0–100% slider over an `[u8; 4]`'s **alpha**, leaving the hue alone.
///
/// The split is what lets opacity sit on the surface (where people reach for it) while the
/// colour lives in its own card, without the two ever disagreeing about one `[u8; 4]`.
fn alpha_slider(ui: &mut egui::Ui, rgba: &mut [u8; 4]) -> egui::Response {
    let mut pct = (rgba[3] as f32 / 255.0 * 100.0).round();
    let r = pbui::slider_stepped(ui, &mut pct, 0.0..=100.0, 1.0, 0, "%");
    if r.changed() {
        rgba[3] = (pct / 100.0 * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    r
}

/// A colour button over an `[u8; 4]`'s **RGB**, leaving the alpha (the opacity slider's
/// business) alone.
fn rgb_of_rgba(ui: &mut egui::Ui, rgba: &mut [u8; 4]) -> egui::Response {
    let mut rgb = [rgba[0], rgba[1], rgba[2]];
    let r = ui.color_edit_button_srgb(&mut rgb);
    if r.changed() {
        rgba[0..3].copy_from_slice(&rgb);
    }
    r
}

/// The live swatch — the reason this tab is usable at all.
///
/// Drawn by `blaze_app_core::subtitle_preview`, which calls **the same rasterizer, the same
/// `to_params`, and the same `place()`** the real overlay does. There is no second
/// implementation to drift: if the preview and a film ever disagree, that is a bug in one
/// shared function rather than a difference of opinion between two.
///
/// It has a **real letterbox**, so dragging Vertical negative visibly walks the text down
/// into the black bar — the owner's headline ask, and unjudgeable from a number.
fn subtitle_preview_swatch(
    ui: &mut egui::Ui,
    p: &pbui::Palette,
    d: &SettingsDraft,
    preview: &mut PreviewCtx,
) {
    // Short and full-width, per the owner. `render_preview` resolves the style against a
    // virtual 16:9 frame and shows that frame's bottom, so a short swatch does NOT shrink
    // the sample text — see its docs.
    let h_pt = 150.0;
    let scale = ui.ctx().pixels_per_point().max(0.01);
    // ⚠ `available_width()` is NOT a safe texture dimension. egui's first frame reports a
    // default `screen_rect` before the real one arrives, so this can be absurd (measured:
    // 4944 pt → a 9888 px texture) or even infinite — and egui *panics* on a side past the
    // GPU's limit rather than clamping. Cap it at what the device can actually hold; the
    // settled frame re-renders at the true width, so the only cost is one wasted upload on
    // a warm-up frame.
    let max_side = ui.ctx().input(|i| i.max_texture_side) as f32;
    let w_pt = ui.available_width().min(max_side / scale).max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w_pt, h_pt), egui::Sense::hover());
    let round = egui::Rounding::same(pbui::RADIUS_CARD);

    let Some(raster) = preview.raster.as_deref_mut() else {
        // `FontSystem::new()` is 261 ms on a worker. Say so, rather than flashing an empty
        // frame that reads as "the preview is broken".
        ui.painter().rect_filled(rect, round, p.card);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Loading fonts…",
            egui::FontId::proportional(13.0),
            p.text_secondary,
        );
        // Nothing else re-renders when the worker lands, so ask for another frame — on the
        // Mac this exact gap left the spinner spinning forever until you nudged a slider.
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        return;
    };

    // PHYSICAL px: rasterize at the size it is shown at and never let egui scale it up.
    // This project's known sharp edge is exactly that (a 1× ultrawide beside 2× panels).
    let (w, h) = (
        (w_pt * scale).round().clamp(1.0, max_side) as u32,
        (h_pt * scale).round().clamp(1.0, max_side) as u32,
    );
    // The user's *real* letterbox for this theme, so the bars match what they will actually
    // see behind a film rather than an invented black.
    let lb = if p.dark {
        d.letterbox
    } else {
        d.letterbox_light
    };
    let key = (d.subtitle_style(), w, h, lb);
    if preview.cache.as_ref().map(|c| &c.key) != Some(&key) {
        let rgba = blaze_app_core::subtitle_preview::render_preview(raster, &key.0, w, h, lb);
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let tex = ui
            .ctx()
            .load_texture("subtitle-preview", img, egui::TextureOptions::LINEAR);
        *preview.cache = Some(PreviewCache { tex, key });
    }
    if let Some(c) = preview.cache.as_ref() {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().add(egui::Shape::mesh({
            let mut m = egui::Mesh::with_texture(c.tex.id());
            m.add_rect_with_uv(rect, uv, egui::Color32::WHITE);
            m
        }));
    }
    // The swatch reads as a card, so the heading below it gets the same `SECTION_GAP` every
    // other heading-after-a-card gets. (`settings_ui` zeroes `item_spacing.y` — every gap on
    // a settings page is explicit, so an omitted one is flush, not merely tight.)
    ui.add_space(pbui::SECTION_GAP);
}

/// The **Display** tab: how a photo is framed and how the overlays look.
fn display_tab(ui: &mut egui::Ui, p: &pbui::Palette, d: &mut SettingsDraft) {
    pbui::group_card(ui, p, Some("Appearance"), |ui| {
        pbui::card_row(
            ui,
            p,
            None,
            "Theme",
            Some("HUD and background colors; System follows the OS"),
            |ui| {
                egui::ComboBox::from_id_salt("appearance_mode")
                    .width(150.0)
                    .selected_text(["System", "Light", "Dark"][d.appearance])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.appearance, 0, "System");
                        ui.selectable_value(&mut d.appearance, 1, "Light");
                        ui.selectable_value(&mut d.appearance, 2, "Dark");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Accent color",
            Some("Buttons, tabs, and highlights; System follows your OS accent"),
            |ui| {
                egui::ComboBox::from_id_salt("accent_source")
                    .width(150.0)
                    .selected_text(["System", "Custom", "Blaze Orange"][d.accent_source])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.accent_source, 0, "System");
                        ui.selectable_value(&mut d.accent_source, 1, "Custom");
                        ui.selectable_value(&mut d.accent_source, 2, "Blaze Orange");
                    });
            },
        );
        // The custom-color picker only when Custom is chosen (otherwise it's inert).
        if d.accent_source == 1 {
            pbui::card_row(
                ui,
                p,
                None,
                "Custom accent color",
                Some("Pick any color; it is kept readable against the panels"),
                |ui| {
                    ui.color_edit_button_srgb(&mut d.accent_custom);
                },
            );
        }
        pbui::card_row(
            ui,
            p,
            None,
            "Default scale mode",
            Some("How an image fits the window"),
            |ui| {
                egui::ComboBox::from_id_salt("scale_mode")
                    .width(150.0)
                    .selected_text(["Fit", "Crop to Fill", "Original"][d.scale_mode])
                    .show_ui(ui, |ui| {
                        // The popup is a top-level Area; re-assert our theme so options
                        // match the dialog (defensive — the ctx style already matches here).
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.scale_mode, 0, "Fit");
                        ui.selectable_value(&mut d.scale_mode, 1, "Crop to Fill");
                        ui.selectable_value(&mut d.scale_mode, 2, "Original");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Letterbox color (dark)",
            Some("Fills the screen around an image in the dark theme"),
            |ui| {
                ui.color_edit_button_srgb(&mut d.letterbox);
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Letterbox color (light)",
            Some("Fills the screen around an image in the light theme"),
            |ui| {
                ui.color_edit_button_srgb(&mut d.letterbox_light);
            },
        );
        // The 3D model look (task #153), under the background colours like the macOS pane.
        pbui::card_row(
            ui,
            p,
            None,
            "3D model color",
            Some("For models whose file doesn't color them; a 3MF's own colors win"),
            |ui| {
                ui.color_edit_button_srgb(&mut d.model_color);
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "OpenSCAD cut color",
            Some("The surfaces a difference() cuts into an OpenSCAD design"),
            |ui| {
                ui.color_edit_button_srgb(&mut d.model_cut_color);
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "3D model spin speed",
            Some("How fast P turns a model, in turns per minute"),
            |ui| {
                pbui::slider_stepped(
                    ui,
                    &mut d.model_spin_rpm,
                    settings::MODEL_SPIN_RPM_MIN..=settings::MODEL_SPIN_RPM_MAX,
                    f64::from(settings::MODEL_SPIN_RPM_STEP),
                    2,
                    " rpm",
                );
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Panel opacity",
            Some("How solid the panels and the toolbar look over an image"),
            |ui| {
                pbui::slider(ui, &mut d.panel_opacity, 50..=100, "%");
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "File info position",
            Some("Where the one-line info readout (I) sits along the bottom"),
            |ui| {
                egui::ComboBox::from_id_salt("info_line_align")
                    .width(150.0)
                    .selected_text(["Left", "Center", "Right"][d.info_line_align])
                    .show_ui(ui, |ui| {
                        pbui::apply_to_ui(ui, p.dark);
                        ui.selectable_value(&mut d.info_line_align, 0, "Left");
                        ui.selectable_value(&mut d.info_line_align, 1, "Center");
                        ui.selectable_value(&mut d.info_line_align, 2, "Right");
                    });
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Show toolbar",
            Some("A row of buttons under the menu for mouse control (the keyboard does it all without it)"),
            |ui| {
                pbui::toggle(ui, p, &mut d.show_toolbar);
            },
        );
        pbui::card_row(
            ui,
            p,
            None,
            "Show image info by default",
            Some("Whether the one-line readout starts shown on launch (I still toggles it)"),
            |ui| {
                pbui::toggle(ui, p, &mut d.show_image_info);
            },
        );
        pbui::card_row(ui, p, None, "Show folder", None, |ui| {
            pbui::toggle(ui, p, &mut d.info_show_folder);
        });
        pbui::card_row(ui, p, None, "Show filename", None, |ui| {
            pbui::toggle(ui, p, &mut d.info_show_filename);
        });
        pbui::card_row(ui, p, None, "Show resolution", None, |ui| {
            pbui::toggle(ui, p, &mut d.info_show_resolution);
        });
        pbui::card_row(ui, p, None, "Show codec", None, |ui| {
            pbui::toggle(ui, p, &mut d.info_show_codec);
        });
    });
}

/// The inline keyboard-shortcut editor: grouped cards (matching the menu), each
/// command with a Primary and Secondary chord slot. Clicking a slot arms key capture
/// (handled outside egui in [`DialogWindow::handle_capture_event`]); the actual edits
/// land on the draft keymap in `kb` and auto-save live (a changed binding is applied +
/// persisted the same frame).
fn keybindings_ui(ui: &mut egui::Ui, p: &pbui::Palette, kb: &mut KbEdit) {
    // A capture prompt while a slot is armed, else a transient "moved from …" note.
    if kb.capturing.is_some() {
        ui.label(egui::RichText::new("Press a key to bind it. Esc cancels.").color(p.accent));
        ui.add_space(pbui::SPACE_2);
    } else if let Some(note) = kb.note.clone() {
        ui.label(egui::RichText::new(note).color(p.text_secondary));
        ui.add_space(pbui::SPACE_2);
    }

    for &(title, actions) in KB_GROUPS {
        pbui::group_card(ui, p, Some(title), |ui| {
            for &action in actions {
                pbui::card_row(ui, p, None, action.label(), None, |ui| {
                    ui.horizontal(|ui| {
                        chord_slot(ui, p, kb, action, 0);
                        ui.add_space(pbui::SPACE_2);
                        chord_slot(ui, p, kb, action, 1);
                    });
                });
            }
        });
        ui.add_space(pbui::SECTION_GAP);
    }

    if pbui::secondary_button(ui, "Reset shortcuts to defaults").clicked() {
        kb.keymap.reset_to_defaults();
        *kb.dirty = true;
        *kb.capturing = None;
        *kb.note = None;
    }
}

/// One chord slot (primary or secondary) for a command. Idle: a button showing the
/// bound chord, or a dimmed "Set"/"Add" placeholder when empty — clicking it arms capture. Armed: a
/// "Press a key…" prompt plus a Clear button that removes the binding.
fn chord_slot(ui: &mut egui::Ui, p: &pbui::Palette, kb: &mut KbEdit, action: Action, slot: usize) {
    if *kb.capturing == Some((action, slot)) {
        ui.label(egui::RichText::new("Press a key\u{2026}").color(p.accent));
        if pbui::secondary_button(ui, "Clear").clicked() {
            kb.keymap.clear_slot(action, slot);
            *kb.dirty = true;
            *kb.capturing = None;
            *kb.note = None;
        }
        return;
    }
    // A bound slot shows its chord in the normal button style; an empty slot shows a dimmed
    // "Set"/"Add" placeholder (no ellipsis) so it reads as "nothing here yet, click to bind".
    let clicked = match kb.keymap.slot(action, slot) {
        Some(c) => pbui::key_field(ui, p, &c.word_label(), false),
        None => pbui::key_field(ui, p, if slot == 0 { "Set" } else { "Add" }, true),
    }
    .clicked();
    if clicked {
        *kb.capturing = Some((action, slot));
        *kb.note = None;
    }
}

/// Clamp a dialog's top-left `pos` so its `size` (`w`,`h`) rect stays fully inside the
/// monitor rect `mon` (`x`,`y`,`w`,`h`), all physical px. A dialog centered over a
/// parent window at a screen corner would otherwise spill off the monitor edge (#4).
/// If the dialog is larger than the monitor it's pinned to the monitor's top-left.
fn clamp_to_monitor(pos: (f64, f64), size: (f64, f64), mon: (f64, f64, f64, f64)) -> (f64, f64) {
    let (x, y) = pos;
    let (w, h) = size;
    let (mx, my, mw, mh) = mon;
    let cx = if w >= mw {
        mx
    } else {
        x.clamp(mx, mx + mw - w)
    };
    let cy = if h >= mh {
        my
    } else {
        y.clamp(my, my + mh - h)
    };
    (cx, cy)
}

#[cfg(test)]
mod tests {
    use super::SettingsDraft;
    use super::{apply_reset_step, clamp_to_monitor, reset_question, settings, ResetStep};

    fn customized_draft() -> SettingsDraft {
        let mut d = SettingsDraft::from_settings(&settings::Settings::default(), 120);
        for slot in d.quick_sort.iter_mut().take(3) {
            slot.folder = Some(std::path::PathBuf::from(r"D:\Sorted"));
        }
        d.describe_endpoint = "http://localhost:11434".to_string();
        d.describe_model = "llava".to_string();
        d.subtitle.size_pct *= 2.0;
        d
    }

    /// The first click on Reset only asks. Nothing changes until the answer is Reset,
    /// and Cancel leaves everything as it was.
    #[test]
    fn reset_asks_before_it_erases_anything() {
        let mut d = customized_draft();
        let mut confirming = false;

        apply_reset_step(ResetStep::Ask, &mut d, &mut confirming);
        assert!(confirming, "the first click asks");
        assert_eq!(d.quick_sort.iter().filter(|s| s.is_configured()).count(), 3);
        assert_eq!(d.describe_model, "llava");

        apply_reset_step(ResetStep::Cancel, &mut d, &mut confirming);
        assert!(!confirming);
        assert_eq!(d.quick_sort.iter().filter(|s| s.is_configured()).count(), 3);

        apply_reset_step(ResetStep::Ask, &mut d, &mut confirming);
        apply_reset_step(ResetStep::Confirm, &mut d, &mut confirming);
        assert!(!confirming);
        assert_eq!(d.quick_sort.iter().filter(|s| s.is_configured()).count(), 0);
        let defaults = SettingsDraft::from_settings(&settings::Settings::default(), 120);
        assert_eq!(d.describe_model, defaults.describe_model);
        assert_eq!(d.subtitle_style(), defaults.subtitle_style());
    }

    /// A fixed-size dialog offers only Close; Settings, which resizes, keeps all three.
    #[test]
    fn only_a_resizable_dialog_can_be_maximized() {
        use winit::window::WindowButtons;
        assert_eq!(super::title_buttons(false), WindowButtons::CLOSE);
        assert_eq!(super::title_buttons(true), WindowButtons::all());
    }

    /// From the keyboard: Space on Reset… asks, and a second Space answers Cancel, because
    /// the question takes the focus. Nothing is erased. Drives the real General tab headless.
    #[test]
    fn the_reset_question_takes_the_keyboard_and_space_cancels() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        let p = blaze_ui::Palette::new(true);
        let mut d = customized_draft();
        let mut confirming = false;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 2600.0));
        let frame = |events: Vec<egui::Event>, d: &mut SettingsDraft, c: &mut bool| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| super::general_tab(ui, &p, d, c));
            });
            out.shapes.into_iter().find_map(|s| match s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Reset\u{2026}" => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        let at = frame(vec![], &mut d, &mut confirming).expect("Reset\u{2026} is drawn");
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(at)], &mut d, &mut confirming);
        frame(vec![press(true)], &mut d, &mut confirming);
        frame(vec![press(false)], &mut d, &mut confirming);
        assert!(confirming, "the click asks");
        frame(vec![], &mut d, &mut confirming);
        assert!(
            ctx.memory(|m| m.focused().is_some()),
            "the question has the focus"
        );

        let space = |pressed| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(vec![space(true)], &mut d, &mut confirming);
        frame(vec![space(false)], &mut d, &mut confirming);
        assert!(!confirming, "Space answers Cancel");
        assert_eq!(d.quick_sort.iter().filter(|s| s.is_configured()).count(), 3);
        assert_eq!(d.describe_model, "llava");

        // Ask again; Tab moves from Cancel to Reset, and Space there resets.
        frame(vec![egui::Event::PointerMoved(at)], &mut d, &mut confirming);
        frame(vec![press(true)], &mut d, &mut confirming);
        frame(vec![press(false)], &mut d, &mut confirming);
        frame(vec![], &mut d, &mut confirming);
        let tab = |pressed| egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(vec![tab(true)], &mut d, &mut confirming);
        frame(vec![tab(false)], &mut d, &mut confirming);
        frame(vec![space(true)], &mut d, &mut confirming);
        frame(vec![space(false)], &mut d, &mut confirming);
        assert!(!confirming, "answered");
        assert_eq!(
            d.quick_sort.iter().filter(|s| s.is_configured()).count(),
            0,
            "reset"
        );
    }

    /// Reset… is the last row of a long page, so its question opens below what's visible. The
    /// page scrolls until both answers show.
    #[test]
    fn the_reset_question_scrolls_into_view() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        let p = blaze_ui::Palette::new(true);
        let (mut d, mut confirming) = (customized_draft(), false);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 600.0));
        let mut time = 0.0;
        // Where a button's label is, once drawn inside the window.
        let mut frame = |events: Vec<egui::Event>, label: &str| {
            time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events,
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| super::general_tab(ui, &p, &mut d, &mut confirming));
                });
            });
            out.shapes.into_iter().find_map(|s| match s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    let at = t.pos + t.galley.rect.center().to_vec2();
                    screen.shrink(8.0).contains(at).then_some(at)
                }
                _ => None,
            })
        };
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -9000.0),
            modifiers: Default::default(),
        };
        let over = egui::Event::PointerMoved(screen.center());
        frame(vec![over, wheel], "");
        for _ in 0..90 {
            frame(vec![], "");
        }
        let at = frame(vec![], "Reset\u{2026}").expect("scrolled to the last row");
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(at)], "");
        frame(vec![press(true)], "");
        frame(vec![press(false)], "");
        for _ in 0..90 {
            frame(vec![], "");
        }
        for answer in ["Cancel", "Reset"] {
            assert!(frame(vec![], answer).is_some(), "{answer} is in view");
        }
    }

    /// The question names the setup a reset would erase, and only what is actually set up.
    #[test]
    fn the_reset_question_names_what_would_be_lost() {
        let d = customized_draft();
        let q = reset_question(&d);
        assert!(q.contains("your 3 Quick Sort folders"), "{q}");
        assert!(q.contains("your AI setup"), "{q}");
        assert!(q.contains("and your subtitle style"), "{q}");

        let plain = SettingsDraft::from_settings(&settings::Settings::default(), 120);
        let q = reset_question(&plain);
        assert!(
            !q.contains("Quick Sort") && !q.contains("AI") && !q.contains("subtitle"),
            "{q}"
        );
    }

    // Auto-save invariant #1 (privacy-critical): opening Settings and changing nothing must
    // write nothing. The dialog seeds its fold baseline from the *normalized* round-trip, so
    // even a non-normalized stored value (an untrimmed endpoint, an over-range advance rate)
    // folds equal on the first frame → no `SettingsEdited`, no `settings.toml` write.
    #[test]
    fn opening_settings_with_no_change_is_a_noop() {
        let s = settings::Settings {
            describe_endpoint: "  http://localhost:11434  ".to_string(), // to_settings trims
            max_advance_rate: 100_000, // clamps to "uncapped" (0) against any real refresh
            ..settings::Settings::default()
        };
        let hz = 120;
        let draft = SettingsDraft::from_settings(&s, hz);
        let base = draft.to_settings(&s); // what DialogWindow stores as `settings_base`
                                          // The first render frame re-folds the same (unedited) draft against `base`:
        assert_eq!(
            draft.to_settings(&base),
            base,
            "opening Settings with no change must not differ from the baseline"
        );
    }

    // Auto-save invariant #2: a genuine edit is detected against the normalized baseline, so
    // it *does* emit a live `SettingsEdited`.
    #[test]
    fn an_edit_is_detected_against_the_baseline() {
        let s = settings::Settings::default();
        let hz = 120;
        let mut draft = SettingsDraft::from_settings(&s, hz);
        let base = draft.to_settings(&s);
        draft.recursive = !draft.recursive; // as a toggle click would
        assert_ne!(
            draft.to_settings(&base),
            base,
            "a real edit must differ from the baseline (emits SettingsEdited)"
        );
    }

    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    #[test]
    fn video_settings_group_playback_and_subtitles_outside_general() {
        let labels = |tab| {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            blaze_ui::apply_style(&ctx, true);
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560.0, 2600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| super::settings_shot_body(ui, true, tab));
                },
            );
            output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let general = labels("general");
        assert!(general.contains("Slideshow interval"));
        assert!(!general.contains("Deinterlace"));
        assert!(!general.contains("Night mode"));
        let video = labels("video");
        assert!(
            video.contains("Playback")
                && video.contains("Deinterlace")
                && video.contains("Night mode"),
            "{video}"
        );
        assert!(video.contains("Subtitles") && video.contains("Always show forced subtitles"));
        assert!(video.contains("Picture size"));
        assert!(video.contains("Subtitle Appearance"));
        assert!(!video.contains("Slideshow interval"));
    }

    #[test]
    fn video_playback_settings_round_trip() {
        let base = settings::Settings::default();
        let mut draft = SettingsDraft::from_settings(&base, 120);
        assert!(draft.deinterlace);
        assert!(!draft.movie_night_mode);
        draft.movie_night_mode = true;
        assert!(!draft.continuous_episodes && !draft.slideshow_motion);
        draft.continuous_episodes = true;
        draft.slideshow_motion = true;
        draft.deinterlace = false;
        let saved = draft.to_settings(&base);
        assert!(!saved.deinterlace);
        assert!(saved.continuous_episodes && saved.slideshow_motion);
        assert!(SettingsDraft::from_settings(&saved, 120).movie_night_mode);
        assert!(!SettingsDraft::from_settings(&saved, 120).deinterlace);
    }

    #[test]
    fn cursor_modes_survive_editing_the_draft() {
        use settings::CursorAutoHide::{Always, Never, Playback};
        let s = settings::Settings::default();
        let mut draft = SettingsDraft::from_settings(&s, 120);
        assert_eq!(draft.cursor_auto_hide, Playback);
        for mode in [Always, Never, Playback] {
            draft.cursor_auto_hide = mode;
            let saved = draft.to_settings(&s);
            assert_eq!(saved.cursor_auto_hide, mode);
            draft = SettingsDraft::from_settings(&saved, 120);
            assert_eq!(draft.cursor_auto_hide, mode);
        }
    }

    // This shell has no Backend picker: a saved choice rides through untouched, except a pin
    // to Apple's on-device model, which can't work here and would have no control to undo it.
    #[test]
    fn the_saved_backend_is_kept_but_an_apple_pin_becomes_auto() {
        use settings::DescribeBackend::{AppleOnDevice, Auto, LocalEndpoint};
        for (saved, folded) in [
            (Auto, Auto),
            (LocalEndpoint, LocalEndpoint),
            (AppleOnDevice, Auto),
        ] {
            let s = settings::Settings {
                describe_backend: saved,
                ..settings::Settings::default()
            };
            let draft = SettingsDraft::from_settings(&s, 120);
            assert_eq!(draft.to_settings(&s).describe_backend, folded, "{saved:?}");
        }
    }

    // The colour rows edit the sRGB bytes Settings stores, untouched in both directions. (They
    // once went through egui's linear-RGB widget: swatches showed paler, picks saved darker.)
    #[test]
    fn colours_ride_through_the_draft_as_their_srgb_bytes() {
        let s = settings::Settings {
            letterbox: [10, 10, 12],
            letterbox_light: [240, 241, 245],
            model_color: [200, 204, 210],
            model_cut_color: [157, 203, 81],
            ..settings::Settings::default()
        };
        let d = SettingsDraft::from_settings(&s, 120);
        assert_eq!(
            d.model_cut_color,
            [157, 203, 81],
            "OpenSCAD's #9dcb51, as stored"
        );
        let back = d.to_settings(&s);
        assert_eq!(
            [
                back.letterbox,
                back.letterbox_light,
                back.model_color,
                back.model_cut_color
            ],
            [
                s.letterbox,
                s.letterbox_light,
                s.model_color,
                s.model_cut_color
            ]
        );
    }

    // A 1920×1080 monitor at the origin.
    const MON: (f64, f64, f64, f64) = (0.0, 0.0, 1920.0, 1080.0);

    #[test]
    fn already_on_screen_is_unchanged() {
        let (x, y) = clamp_to_monitor((100.0, 100.0), (560.0, 660.0), MON);
        assert_eq!((x, y), (100.0, 100.0));
    }

    #[test]
    fn off_the_right_and_bottom_is_pulled_back_fully_on() {
        // Centered over a parent at the bottom-right corner pushes it past both edges.
        let (x, y) = clamp_to_monitor((1800.0, 900.0), (560.0, 660.0), MON);
        assert_eq!(x, 1920.0 - 560.0); // flush to the right edge, fully visible
        assert_eq!(y, 1080.0 - 660.0); // flush to the bottom edge, fully visible
    }

    #[test]
    fn off_the_top_left_is_pushed_in() {
        let (x, y) = clamp_to_monitor((-300.0, -200.0), (560.0, 660.0), MON);
        assert_eq!((x, y), (0.0, 0.0));
    }

    #[test]
    fn respects_a_monitor_at_a_negative_origin() {
        // A left-hand second monitor at negative x: clamping must use its own bounds.
        let mon = (-1920.0, 0.0, 1920.0, 1080.0);
        let (x, y) = clamp_to_monitor((-100.0, 50.0), (560.0, 660.0), mon);
        assert_eq!(x, -560.0); // flush to that monitor's right edge (x = 0 - 560)
        assert_eq!(y, 50.0);
    }

    #[test]
    fn dialog_larger_than_monitor_pins_to_top_left() {
        let (x, y) = clamp_to_monitor((50.0, 50.0), (4000.0, 4000.0), MON);
        assert_eq!((x, y), (0.0, 0.0));
    }
}

/// The About card is a **fixed-size, non-scrolling** window whose height depends on font
/// metrics, so "does it still fit?" is a real question with a platform-specific answer. It
/// used to be answered by eye, one OS at a time — which is how Linux ended up clipped at the
/// Windows-tuned 321px.
///
/// It matters more than cosmetics now: the card carries the bundled-library copyright
/// notices LGPL-3.0 §4(c) requires, and a notice clipped off the bottom of a window that
/// cannot scroll is not a notice.
#[cfg(test)]
mod about_layout_tests {
    use super::*;

    /// Rename for the file on screen: its name is selected without the ending, a name that can't be says why and can't be
    /// chosen, and Return renames with a good one (task #369).
    #[test]
    fn the_name_is_selected_without_its_ending_and_checked() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        let (mut input, mut error, mut select) = ("Trip 01.jpg".to_string(), None, true);
        let run =
            |input: &mut String, error: &mut Option<String>, select: &mut bool, events, focus| {
                let raw = egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 200.0),
                    )),
                    ..Default::default()
                };
                let mut out = None;
                let _ = ctx.run(raw, |ctx| {
                    out = name_dialog(ctx, input, error, select, focus)
                });
                out
            };
        assert_eq!(
            run(&mut input, &mut error, &mut select, Vec::new(), true),
            None
        );
        let _ = run(&mut input, &mut error, &mut select, Vec::new(), false);
        let id = egui::Id::new("name_file_field");
        let range =
            egui::text_edit::TextEditState::load(&ctx, id).and_then(|s| s.cursor.char_range());
        let ends = range.map(|r| {
            (
                r.primary.index.min(r.secondary.index),
                r.primary.index.max(r.secondary.index),
            )
        });
        assert_eq!(ends, Some((0, 7)), "\"Trip 01\" is selected, not \".jpg\"");
        // Typing replaces it.
        let typed = vec![egui::Event::Text("Lake?".into())];
        let _ = run(&mut input, &mut error, &mut select, typed, false);
        assert_eq!(input, "Lake?.jpg");
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        if cfg!(windows) {
            assert!(blaze_app_core::name_trouble(&input).is_some());
            let out = run(
                &mut input,
                &mut error,
                &mut select,
                vec![enter.clone()],
                false,
            );
            assert_eq!(out, None, "a name Windows refuses can't be chosen");
            let _ = run(&mut input, &mut error, &mut select, Vec::new(), true);
        }
        input = "Lake.jpg".into();
        let _ = run(&mut input, &mut error, &mut select, Vec::new(), true);
        let out = run(&mut input, &mut error, &mut select, vec![enter], false);
        assert_eq!(out, Some(true), "Return renames");
    }

    /// Lay the card out exactly as `DialogWindow` does — same width, same CentralPanel, same
    /// fonts — and report the height it wants.
    fn about_card_height() -> f32 {
        let ctx = egui::Context::default();
        pbui::install_fonts(&ctx);
        pbui::apply_style(&ctx, true);
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                // Height is deliberately unbounded here: we want the height the card *wants*,
                // not the one the window forces. Width is the real one, since it drives wrap.
                egui::vec2(ABOUT_SIZE.0 as f32, 4000.0),
            )),
            ..Default::default()
        };
        let mut used = 0.0f32;
        let mut build = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| {
                // No logo: the texture needs a GPU. The name stands in for it, and the caller
                // below adds the logo's fixed height.
                //
                // Measured through `scope`, not `ui.min_rect()`: a CentralPanel's Ui reports
                // the whole panel, so min_rect here would just echo the screen_rect we passed
                // in (4000px) rather than the card's own height.
                used = ui.scope(|ui| about_ui(ui, None)).response.rect.height();
            });
        };
        // One warm-up frame: the first run lays out against a default screen_rect, so wrapped
        // text has not settled at the real width yet.
        let _ = ctx.run(raw(), &mut build);
        let _ = ctx.run(raw(), &mut build);
        used
    }

    #[test]
    fn about_card_fits_its_window() {
        let used = about_card_height();
        // Add the logo's height. The heading that stands in for it here isn't in the real
        // card, so this asks for a little more than it needs.
        let needed = f64::from(used) + f64::from(ABOUT_LOGO_SIZE.y);
        assert!(
            needed <= ABOUT_SIZE.1,
            "the About card wants {needed:.0}px but its window is only {:.0}px tall, so the \
             bottom rows clip — and those rows are the bundled-library copyright notices \
             LGPL-3.0 §4(c) requires (task #77). Raise ABOUT_SIZE for this platform.",
            ABOUT_SIZE.1
        );
    }

    /// The pixel at `(x, y)` of the logo, as fractions of its size.
    fn logo_pixel(image: &egui::ColorImage, x: f32, y: f32) -> egui::Color32 {
        let [w, h] = image.size;
        image[((x * w as f32) as usize, (y * h as f32) as usize)]
    }

    /// The logo is an outline: the window shows through the sky inside its frame. The card used
    /// to show the app icon, which has a faint white fill there.
    #[test]
    fn the_about_logo_has_no_fill_inside_its_frame() {
        for dark_ui in [true, false] {
            let logo = about_logo_image(dark_ui, 720).expect("the logo draws");
            assert_eq!(logo.size, [720, 297], "drawn at the logo's proportions");
            assert_eq!(
                logo_pixel(&logo, 0.5015, 0.2675).a(),
                0,
                "sky, dark {dark_ui}"
            );
            assert_eq!(
                logo_pixel(&logo, 0.4534, 0.3073).a(),
                255,
                "sun, dark {dark_ui}"
            );
        }
    }

    /// The mountains, the frame and the flames only touch, so softening each shape's edges on its
    /// own leaves a hairline of background along the joins.
    #[test]
    fn the_about_logo_has_no_hairline_between_its_shapes() {
        for width in [240, 360, 600] {
            let logo = about_logo_image(true, width).expect("the logo draws");
            let down = (420..550).map(|y| (0.506, y as f32 / 1000.0)); // mountains to frame
            let across = (593..606).map(|x| (x as f32 / 1000.0, 0.39)); // frame to flames
            let faintest = down.chain(across).map(|(x, y)| logo_pixel(&logo, x, y).a());
            assert_eq!(faintest.min(), Some(255), "at {width} px");
        }
    }

    /// "Viewer" is light on a dark card and dark on a light one.
    #[test]
    fn the_about_logo_lettering_suits_the_theme() {
        for dark_ui in [true, false] {
            let logo = about_logo_image(dark_ui, 720).expect("the logo draws");
            let [w, h] = logo.size;
            let lettering: Vec<u32> = (h * 3 / 4..h)
                .flat_map(|y| (w * 11 / 20..w).map(move |x| (x, y)))
                .map(|at| logo[at])
                .filter(|p| p.a() == 255)
                .map(|p| u32::from(p.g()))
                .collect();
            assert!(lettering.len() > 1000, "found the lettering");
            let mean = lettering.iter().sum::<u32>() / lettering.len() as u32;
            assert_eq!(mean > 128, dark_ui, "mean green {mean}, dark {dark_ui}");
        }
    }

    /// The notices are the point of the section, so assert they are actually rendered rather
    /// than merely that something fits. A build linking libheif must say so, by name.
    #[test]
    #[cfg(feature = "libheif")]
    fn the_card_names_libheif_and_its_license() {
        let libs = bundled_libraries();
        let heif = libs.iter().find(|(n, _)| *n == "libheif");
        assert!(heif.is_some(), "a libheif build must name libheif in About");
        let (_, notice) = heif.unwrap();
        assert!(
            notice.contains("Dirk Farin") && notice.contains("LGPL"),
            "the notice must carry the copyright holder and the license: got {notice:?}"
        );
        // What scripts/release-linux.sh puts in the AppImage.
        #[cfg(target_os = "linux")]
        for name in ["libde265", "dav1d"] {
            assert!(libs.iter().any(|(n, _)| *n == name), "{name}");
        }
    }
}

#[derive(Default)]
struct PagePrompt {
    deck: u64,
    count: usize,
    input: String,
}
impl PagePrompt {
    fn number(&self) -> Option<usize> {
        self.input
            .trim()
            .parse()
            .ok()
            .filter(|n| (1..=self.count).contains(n))
    }
    fn show(&mut self, ctx: &egui::Context, focus: bool) -> Option<bool> {
        let mut result = None;
        let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
        button_bar(ctx, "page_bar", |ui| {
            if pbui::secondary_button(ui, "Cancel").clicked() {
                result = Some(false);
            }
            if ui
                .add_enabled_ui(self.number().is_some(), |ui| {
                    pbui::primary_button(ui, &p, "Go")
                })
                .inner
                .clicked()
            {
                result = Some(true);
            }
        });
        egui::CentralPanel::default()
            .frame(dialog_frame(ctx))
            .show(ctx, |ui| {
                ui.label(format!("Page number (1–{})", self.count));
                let resp = ui.add(
                    pbui::text_field(ui, &mut self.input, "Page number")
                        .desired_width(ui.available_width()),
                );
                if focus {
                    resp.request_focus();
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if self.number().is_some() {
                        result = Some(true);
                    } else {
                        resp.request_focus();
                    }
                }
            });
        result
    }
}

/// When something was thrown away, for the list of a [`DialogKind::DeleteTrashed`] question (task #412), as the Mac says it:
/// the time today, "Yesterday, 6:59 PM", the weekday within the week, then the month and the day, and in another year the
/// whole short date. Windows writes the parts in the user's own formats.
pub(crate) fn when_words(when: std::time::SystemTime, now: std::time::SystemTime) -> String {
    let secs = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    };
    let local = |utc: i64| utc + blaze_app_core::dates::local_offset(utc);
    let (then, today) = (local(secs(when)), local(secs(now)));
    let day = |s: i64| s.div_euclid(86_400);
    let (y, m, d) = civil(day(then));
    let (this_year, ..) = civil(day(today));
    let back = day(today) - day(then);
    let clock = then.rem_euclid(86_400);
    let parts = Parts {
        year: y,
        month: m,
        day: d,
        weekday: (day(then) + 4).rem_euclid(7), // 1 January 1970 was a Thursday
        hour: clock / 3600,
        minute: clock % 3600 / 60,
    };
    let time = parts.time();
    match back {
        0 => time,
        1 => format!("Yesterday, {time}"),
        2..=6 => format!("{}, {time}", parts.weekday_name()),
        _ if y == this_year => format!("{}, {time}", parts.month_day()),
        _ => format!("{}, {time}", parts.short_date()),
    }
}

/// The year, month and day that many days after 1970 began (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, day) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let d = day - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(m <= 2), m, d)
}

/// A local date and time, in parts. Weekday 0 is Sunday.
struct Parts {
    year: i64,
    month: i64,
    day: i64,
    weekday: i64,
    hour: i64,
    minute: i64,
}

#[cfg(windows)]
impl Parts {
    fn system(&self) -> windows::Win32::Foundation::SYSTEMTIME {
        windows::Win32::Foundation::SYSTEMTIME {
            wYear: self.year as u16,
            wMonth: self.month as u16,
            wDayOfWeek: self.weekday as u16,
            wDay: self.day as u16,
            wHour: self.hour as u16,
            wMinute: self.minute as u16,
            ..Default::default()
        }
    }

    /// The user's own way of writing a date: `flags`, or a pattern such as `dddd`.
    fn date(&self, flags: u32, pattern: Option<&str>) -> String {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
        let pattern = pattern.map(HSTRING::from);
        let pattern = pattern
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
        let mut buf = [0u16; 80];
        // SAFETY: a filled-in date, an optional pattern ending in a nul, and a buffer of its length.
        let n = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                ENUM_DATE_FORMATS_FLAGS(flags),
                Some(&self.system()),
                pattern,
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
    }

    fn time(&self) -> String {
        use windows::core::PCWSTR;
        use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
        let mut buf = [0u16; 64];
        // SAFETY: a filled-in time and a buffer of its length.
        let n = unsafe {
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_NOSECONDS,
                Some(&self.system()),
                PCWSTR::null(),
                Some(&mut buf),
            )
        };
        String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
    }

    fn weekday_name(&self) -> String {
        self.date(0, Some("dddd"))
    }

    fn month_day(&self) -> String {
        const DATE_MONTHDAY: u32 = 0x80;
        self.date(DATE_MONTHDAY, None)
    }

    fn short_date(&self) -> String {
        const DATE_SHORTDATE: u32 = 0x1;
        self.date(DATE_SHORTDATE, None)
    }
}

#[cfg(not(windows))]
impl Parts {
    fn time(&self) -> String {
        let hour = match self.hour % 12 {
            0 => 12,
            h => h,
        };
        let half = if self.hour < 12 { "AM" } else { "PM" };
        format!("{hour}:{:02} {half}", self.minute)
    }

    fn weekday_name(&self) -> String {
        const DAYS: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        DAYS[self.weekday as usize].to_string()
    }

    fn month_day(&self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {}", MONTHS[(self.month - 1) as usize], self.day)
    }

    fn short_date(&self) -> String {
        format!("{}/{}/{}", self.month, self.day, self.year)
    }
}

#[cfg(test)]
mod when_tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    /// Today the time alone, then yesterday, a weekday, a month and day, and a whole date in another year.
    #[test]
    fn when_says_how_long_ago_as_the_mac_does() {
        // Noon local time, so that the hours below stay on their days whatever the zone.
        let utc = 1_767_182_400; // 2025-12-31 12:00 UTC
        let noon = utc - blaze_app_core::dates::local_offset(utc);
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(noon as u64);
        let ago = |days: u64| now - Duration::from_secs(days * 86_400);
        let today = when_words(ago(0), now);
        assert!(!today.contains(','), "{today}");
        assert!(when_words(ago(1), now).starts_with("Yesterday, "));
        let weekday = when_words(ago(2), now);
        assert!(
            weekday.contains(", ") && !weekday.starts_with("Yesterday"),
            "{weekday}"
        );
        let earlier = when_words(ago(20), now);
        let older = when_words(ago(400), now);
        assert!(
            earlier.contains(", ") && older.contains(", "),
            "{earlier} / {older}"
        );
        assert_ne!(earlier.split(", ").next(), older.split(", ").next());
    }
}

#[cfg(test)]
mod trashed_list_tests {
    use super::{list_height, split_rows, trashed_list};

    /// With up to six rows the list is as high as its rows, with none cut off (Armin: with three, the third was cut off and
    /// space was left below the list).
    #[test]
    fn every_row_of_a_short_list_is_whole() {
        for n in 1..=6 {
            let message: String =
                std::iter::once("Delete these?".to_string())
                    .chain((0..n).map(|i| {
                        format!("\u{1e}photo {i}.jpg\u{1f}Trip\u{1f}10:4{i} AM\u{1f}2 MB")
                    }))
                    .collect();
            let (_, rows) = split_rows(&message);
            assert_eq!(rows.len(), n);
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let mut content = 0.0;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    content = trashed_list(ui, &blaze_ui::Palette::new(true), &rows);
                });
            });
            let room = list_height(n) as f32 - 2.0;
            assert!(content <= room + 0.5, "{n} rows: {content} high in {room}");
        }
    }
}

#[cfg(test)]
mod access_tests {
    use super::confirm_dialog;
    use egui::accesskit::Role;

    /// What Narrator, NVDA and Orca find in the question before something is deleted for good (task #416): its two buttons,
    /// the question and what follows it, and the focus on the default button. Nothing at all was there before.
    #[test]
    fn a_screen_reader_finds_the_delete_questions_buttons_and_words() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut update = None;
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 220.0),
                )),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                let _ = confirm_dialog(ctx, "Delete 3 files permanently?", false);
            });
            update = out.platform_output.accesskit_update.or(update);
        }
        let update = update.expect("a tree while a screen reader is there");
        let said = |n: &egui::accesskit::Node| {
            [n.name(), n.value()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let button = |name: &str| {
            update
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Role::Button && said(n) == name)
                .map(|(id, _)| *id)
        };
        let cancel = button("Cancel").expect("Cancel is a button");
        let delete = button("Delete").expect("Delete is a button");
        assert_ne!(cancel, delete);
        let words: Vec<String> = update.nodes.iter().map(|(_, n)| said(n)).collect();
        for want in [
            "Delete 3 files permanently?",
            "This operation cannot be undone.",
        ] {
            assert!(words.iter().any(|w| w == want), "{want:?} in {words:?}");
        }
        assert_eq!(update.focus, delete, "the default button has the focus");
    }

    struct Nobody;
    impl accesskit_consumer::TreeChangeHandler for Nobody {
        fn node_added(&mut self, _: &accesskit_consumer::Node) {}
        fn node_updated(&mut self, _: &accesskit_consumer::Node, _: &accesskit_consumer::Node) {}
        fn focus_moved(
            &mut self,
            _: Option<&accesskit_consumer::Node>,
            _: Option<&accesskit_consumer::Node>,
        ) {
        }
        fn node_removed(&mut self, _: &accesskit_consumer::Node) {}
    }

    /// From every page of Settings to every other, with the library behind it that ended Blaze at a click on Shortcuts (Dowd, 2026-12-31). No control may be another
    /// row's on the next page. `blaze_ui::access` would catch it, but then a screen reader starts at the top again.
    #[test]
    fn every_settings_page_may_follow_every_other() {
        use super::*;
        const TABS: [SettingsTab; 7] = [
            SettingsTab::General,
            SettingsTab::Display,
            SettingsTab::Text,
            SettingsTab::Video,
            SettingsTab::Ai,
            SettingsTab::QuickSort,
            SettingsTab::Shortcuts,
        ];
        let ctx = egui::Context::default();
        pbui::install_fonts(&ctx);
        pbui::apply_style(&ctx, true);
        ctx.enable_accesskit();
        let mut draft = SettingsDraft::from_settings(&settings::Settings::default(), 120);
        let mut keymap = Keymap::defaults();
        let (mut capturing, mut dirty, mut note) = (None, false, None);
        let mut raster = blaze_hud::subtitle::SubtitleRasterizer::new();
        let mut text = Default::default();
        let mut parents = pbui::access::Parents::default();
        let mut tree: Option<accesskit_consumer::Tree> = None;
        let mut went = 0;
        for from in 0..TABS.len() {
            for to in 0..TABS.len() {
                for (page, height) in [(from, 720.0), (to, 720.0), (to, 5000.0)] {
                    for _ in 0..2 {
                        let raw = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(560.0, height),
                            )),
                            ..Default::default()
                        };
                        let out = ctx.run(raw, |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                settings_ui(
                                    ui,
                                    &mut draft,
                                    &mut KbEdit {
                                        keymap: &mut keymap,
                                        capturing: &mut capturing,
                                        dirty: &mut dirty,
                                        note: &mut note,
                                    },
                                    &mut TABS[page].clone(),
                                    &mut ConnTest::Idle,
                                    &mut Vec::new(),
                                    Speech {
                                        rows: &sample_speech_rows(true),
                                        actions: &mut Vec::new(),
                                    },
                                    &mut text,
                                    &mut PreviewCtx {
                                        raster: Some(&mut raster),
                                        cache: &mut None,
                                    },
                                    &mut false,
                                    &mut false,
                                );
                            });
                        });
                        let update = out.platform_output.accesskit_update.expect("a tree");
                        assert!(!parents.moved(&update), "page {from} to {to}, at {page}");
                        match tree.as_mut() {
                            Some(tree) => tree.update_and_process_changes(update, &mut Nobody),
                            None => tree = Some(accesskit_consumer::Tree::new(update, true)),
                        }
                        went += 1;
                    }
                }
            }
        }
        assert_eq!(went, 7 * 7 * 6);
    }

    /// Without a screen reader, egui builds no tree: it costs nothing.
    #[test]
    fn without_a_screen_reader_nothing_is_built() {
        let ctx = egui::Context::default();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            let _ = confirm_dialog(ctx, "Delete 3 files permanently?", false);
        });
        assert!(out.platform_output.accesskit_update.is_none());
    }
}

#[cfg(test)]
mod held_key_tests {
    use super::{held_key, DialogKind, Space};
    use winit::keyboard::KeyCode as K;

    #[test]
    fn space_deletes_nothing_before_somebody_goes_through_the_buttons() {
        for kind in [DialogKind::Confirm, DialogKind::ConfirmTrash] {
            let mut space = Space::default();
            assert!(space.waits(kind, K::Space) && space.waits(kind, K::Space));
            assert!(!space.waits(kind, K::Enter) && !space.waits(kind, K::Escape));
            assert!(!space.waits(kind, K::Tab));
            assert!(!space.waits(kind, K::Space), "now it's the button's");
        }
        assert!(!Space::default().waits(DialogKind::Message, K::Space));
        assert!(!Space::default().waits(DialogKind::NameFile, K::Space));
    }

    /// Those that show something, or are about more than the photo on screen, leave the viewer alone.
    #[test]
    fn questions_ask_and_settings_dont() {
        use DialogKind::*;
        for kind in [Confirm, ConfirmTrash, DeleteTrashed, Message, QuitPrompt] {
            assert!(kind.asks());
        }
        for kind in [About, Settings, Loading, RenameMany] {
            assert!(!kind.asks());
        }
    }

    /// A question's first Return can come as a repeat, the key having gone down elsewhere and being held: it doesn't
    /// answer. Nor does a repeat after a fresh press somewhere else. A fresh press does.
    #[test]
    fn a_held_key_never_answers_a_question() {
        for key in [
            K::Enter,
            K::NumpadEnter,
            K::Space,
            K::KeyY,
            K::KeyD,
            K::Digit1,
        ] {
            assert!(held_key(key, true, false), "{key:?} held");
            assert!(!held_key(key, false, false), "{key:?} pressed");
        }
        // In a field, Space and letters repeat as typing does; Return still never answers.
        assert!(!held_key(K::Space, true, true));
        assert!(!held_key(K::KeyY, true, true));
        assert!(held_key(K::Enter, true, true));
        // Esc only ever cancels, and arrows and Tab move between buttons.
        for key in [K::Escape, K::Tab, K::ArrowLeft] {
            assert!(!held_key(key, true, false), "{key:?}");
        }
    }

    /// The delete question itself, through egui, with its Delete button focused as it opens (Armin: a held Space answered
    /// it, because a focused button counted as typing). The keys come as the window would pass them on: a repeat only if
    /// `held_key` lets it through, with `typing` found out from egui, not told. 40 repeats of Space or Return held since
    /// before leave it unanswered; let go and pressed again, it's yes. In a text field Space still types.
    #[test]
    fn a_held_key_never_answers_the_delete_question() {
        use super::{confirm_dialog, typing};
        for (code, key) in [(K::Space, egui::Key::Space), (K::Enter, egui::Key::Enter)] {
            let ctx = egui::Context::default();
            let answer = std::cell::Cell::new(None);
            let frame = |events: Vec<egui::Event>| {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 220.0),
                    )),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(raw, |ctx| {
                    if let Some(a) = confirm_dialog(ctx, "Delete 3 files permanently?", false) {
                        answer.set(Some(a));
                    }
                });
            };
            let press = |repeat: bool| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat,
                modifiers: egui::Modifiers::NONE,
            };
            frame(Vec::new());
            frame(Vec::new());
            assert!(
                ctx.memory(|m| m.focused()).is_some(),
                "Delete has the focus"
            );
            assert!(!typing(&ctx), "a focused button isn't typing");
            // Held since before it opened: the window sees only repeats. Each goes to egui only if it isn't held back.
            for _ in 0..40 {
                let passes = !held_key(code, true, typing(&ctx));
                frame(if passes {
                    vec![press(true)]
                } else {
                    Vec::new()
                });
            }
            assert_eq!(answer.get(), None, "{key:?} held answered the question");
            // Let go, and pressed again in the question: yes.
            let up = egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![up]);
            assert!(!held_key(code, false, typing(&ctx)));
            frame(vec![press(false)]);
            assert_eq!(answer.get(), Some(true), "{key:?} pressed");
        }
        // A text field with the keyboard is typing, so Space and letters may repeat there.
        let ctx = egui::Context::default();
        let mut text = String::new();
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let field = ui.text_edit_singleline(&mut text);
                    field.request_focus();
                });
            });
        }
        assert!(typing(&ctx));
        assert!(!held_key(K::Space, true, typing(&ctx)));
    }
}
